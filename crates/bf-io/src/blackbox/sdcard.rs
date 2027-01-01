// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox_io.c
//! Flugschreiber auf der Speicherkarte: Aufzeichnungen als `LOGS/LOG00001.BFL` und so
//! weiter. Wie in C wartet kein Aufruf; was nicht sofort geht, läuft mit dem nächsten
//! [`Fs::poll`](bf_fat::Fs::poll) weiter. Die Rückrufe von `afatfs_mkdir` und `afatfs_fopen`
//! entfallen: [`SdLog::settle`] holt ihren Abschluss zu Beginn jedes Aufrufs nach, der ihn
//! sehen muss.

use bf_fat::{format, Card, EntryPos, Fs, Opened, State};

use super::encoding::Sink;
use super::{Budget, Device};

/// C: `LOGFILE_PREFIX` (src/main/blackbox/blackbox_io.c:92)
const PREFIX: &[u8; 3] = b"LOG";
/// C: `LOGFILE_SUFFIX` (src/main/blackbox/blackbox_io.c:93)
const SUFFIX: &[u8; 3] = b"BFL";

/// Die Zustände der Maschine. C: die Aufzählung in `blackboxSDCard`
/// (src/main/blackbox/blackbox_io.c:83-89)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    /// C: `BLACKBOX_SDCARD_INITIAL`
    Initial,
    /// C: `BLACKBOX_SDCARD_WAITING`
    Waiting,
    /// C: `BLACKBOX_SDCARD_ENUMERATE_FILES`
    EnumerateFiles,
    /// C: `BLACKBOX_SDCARD_CHANGE_INTO_LOG_DIRECTORY`
    ChangeIntoLogDirectory,
    /// C: `BLACKBOX_SDCARD_READY_TO_CREATE_LOG`
    ReadyToCreateLog,
    /// C: `BLACKBOX_SDCARD_READY_TO_LOG`
    ReadyToLog,
}

/// Worauf der Zustand `Waiting` wartet. In C steht das im Rückruf, der hier entfällt;
/// der Griff ist die Nummer, die `mkdir` beziehungsweise `open` sofort lieferte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Waiting {
    #[default]
    None,
    /// C: Rückruf `blackboxLogDirCreated`, Griff des Ordners
    Directory(usize),
    /// C: Rückruf `blackboxLogFileCreated`, Griff der Datei
    File(usize),
}

/// Was zwischen den Aufrufen bleibt. C: `blackboxSDCard`
/// (src/main/blackbox/blackbox_io.c:77-94)
#[derive(Clone, Copy, Debug, Default)]
pub struct SdLogState {
    /// Griff der Logdatei, `None` wie NULL. C: `blackboxSDCard.logFile`
    log_file: Option<usize>,
    /// Griff des Ordners `LOGS`, `None` wie NULL. C: `blackboxSDCard.logDirectory`
    log_directory: Option<usize>,
    /// Sucher im Ordner. C: `blackboxSDCard.logDirectoryFinder`
    finder: EntryPos,
    /// Höchste vergebene Nummer. C: `blackboxSDCard.largestLogFileNumber`
    largest: i32,
    /// C: `blackboxSDCard.state`
    phase: Phase,
    /// Worauf `Waiting` wartet; in C steht das im Rückruf
    waiting: Waiting,
}

impl SdLogState {
    /// Nummer der letzten Logdatei. C: `blackboxGetLogNumber`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:706-707)
    pub fn log_number(&self) -> i32 {
        self.largest
    }

    /// Nummer der laufenden Aufzeichnung. C: `blackboxGetLogFileNo`
    /// (src/main/blackbox/blackbox_io.c:824-835), dort nur 8 Bits.
    /// C-FIX(F-115): die Nummer als `i32`, `None` statt -1.
    pub fn current_log(&self) -> Option<i32> {
        (self.phase == Phase::ReadyToLog).then_some(self.largest)
    }
}

/// `atoi` auf die fünf Zeichen der Nummer im Dateinamen: führende Leerzeichen
/// überspringen, ein Vorzeichen, dann Ziffern bis zum ersten anderen Zeichen; ohne
/// Ziffer 0. C: `atoi(logSequenceNumberString)` in `blackboxSDCardBeginLog`
/// (src/main/blackbox/blackbox_io.c:555)
fn atoi5(digits: &[u8]) -> i32 {
    let mut at = 0;
    while let Some(c) = digits.get(at) {
        if !matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            break;
        }
        at += 1;
    }
    let mut sign = 1i32;
    match digits.get(at) {
        Some(b'-') => {
            sign = -1;
            at += 1;
        }
        Some(b'+') => at += 1,
        _ => {}
    }
    let mut value = 0i32;
    while let Some(c) = digits.get(at) {
        if !c.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(c - b'0'));
        at += 1;
    }
    sign.wrapping_mul(value)
}

/// Zweig `BLACKBOX_DEVICE_SDCARD` in blackbox_io.c
pub struct SdLog<'a, C: Card> {
    fs: &'a mut Fs<C>,
    state: &'a mut SdLogState,
}

impl<'a, C: Card> SdLog<'a, C> {
    /// Der Aufrufer besitzt das Dateisystem und den Zustand.
    /// C: Zweig `BLACKBOX_DEVICE_SDCARD` in blackbox_io.c
    pub fn new(fs: &'a mut Fs<C>, state: &'a mut SdLogState) -> Self {
        Self { fs, state }
    }

    /// C: `isBlackboxDeviceWorking`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:683-684)
    pub fn is_working(&self) -> bool {
        self.fs.card.is_working() && self.fs.state == State::Ready
    }

    /// Stand des Öffnens am Griff `n`. C: der Rückruf von `afatfs_mkdir`/`afatfs_fopen`
    fn opened(&self, n: usize) -> Opened {
        self.fs.files.get(n).map_or(Opened::No, |f| f.opened)
    }

    /// Holt den Abschluss einer wartenden Operation nach. C bekommt ihn als Rückruf
    /// während `afatfs_poll`, also vor dem nächsten Aufruf — auch dann, wenn etwa
    /// `end_log` den Zustand inzwischen weitergestellt hat; der Rückruf überschreibt
    /// ihn in C trotzdem (blackbox_io.c:477, 491). Hier geschieht das zu Beginn des
    /// nächsten Aufrufs, der den Zustand liest.
    fn settle(&mut self) {
        match self.state.waiting {
            Waiting::Directory(n) => match self.opened(n) {
                Opened::Pending => {}
                Opened::Yes => self.log_dir_created(Some(n)),
                Opened::No => self.log_dir_created(None),
            },
            Waiting::File(n) => match self.opened(n) {
                Opened::Pending => {}
                Opened::Yes => self.log_file_created(Some(n)),
                Opened::No => self.log_file_created(None),
            },
            Waiting::None => {}
        }
    }

    /// C: `blackboxLogDirCreated` (src/main/blackbox/blackbox_io.c:477-489)
    fn log_dir_created(&mut self, directory: Option<usize>) {
        match directory {
            Some(n) => {
                self.state.log_directory = Some(n);
                // C ruft `afatfs_findFirst` schon im Rückruf auf; das ändert keine
                // Befehle an die Karte, der Sprung auf 0 geht immer sofort
                self.fs.find_first(n, &mut self.state.finder);
                self.state.phase = Phase::EnumerateFiles;
            }
            None => {
                // Retry
                self.state.phase = Phase::Initial;
            }
        }
        self.state.waiting = Waiting::None;
    }

    /// C: `blackboxLogFileCreated` (src/main/blackbox/blackbox_io.c:491-503)
    fn log_file_created(&mut self, file: Option<usize>) {
        match file {
            Some(n) => {
                self.state.log_file = Some(n);
                self.state.largest = self.state.largest.wrapping_add(1);
                self.state.phase = Phase::ReadyToLog;
            }
            None => {
                // Retry
                self.state.phase = Phase::ReadyToCreateLog;
            }
        }
        self.state.waiting = Waiting::None;
    }

    /// C: `blackboxCreateLogFile` (src/main/blackbox/blackbox_io.c:505-520)
    fn create_log_file(&mut self) {
        let mut remainder = self.state.largest.wrapping_add(1);
        let mut filename = *b"LOG00000.BFL";
        for digit in filename[3..8].iter_mut().rev() {
            *digit = (remainder % 10) as u8 + b'0';
            remainder /= 10;
        }
        let name = core::str::from_utf8(&filename).unwrap_or("");
        self.state.phase = Phase::Waiting;
        match self.fs.open(name, "as") {
            Some(n) => self.state.waiting = Waiting::File(n),
            // Kein freier Griff: wie ein Rückruf ohne Datei, neuer Versuch beim
            // nächsten Aufruf
            None => self.log_file_created(None),
        }
    }
}

impl<C: Card> Sink for SdLog<'_, C> {
    /// C: `blackboxWrite`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:126-128); ohne offene Datei geht das Byte
    /// verloren (in C wäre das ein NULL-Zugriff)
    fn write(&mut self, byte: u8) {
        if let Some(file) = self.state.log_file {
            self.fs.put(file, byte);
        }
    }
}

impl<C: Card> Device for SdLog<'_, C> {
    /// C: `blackboxDeviceOpen`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:381-392)
    fn open(&mut self) -> bool {
        !matches!(self.fs.state, State::Fatal | State::Unknown) && !self.fs.full
    }

    /// C: `blackboxSDCardBeginLog` (src/main/blackbox/blackbox_io.c:526-591).
    /// Die Rückrufe bekommt C während `afatfs_poll`; [`SdLog::settle`] holt sie zu
    /// Beginn nach, das ist derselbe Zeitpunkt.
    fn begin_log(&mut self) -> bool {
        'doMore: loop {
            self.settle();
            match self.state.phase {
                Phase::Initial => {
                    if self.fs.state == State::Ready {
                        self.state.phase = Phase::Waiting;
                        match self.fs.mkdir("logs") {
                            Some(n) => self.state.waiting = Waiting::Directory(n),
                            // Kein freier Griff: wie ein Rückruf ohne Ordner
                            None => self.log_dir_created(None),
                        }
                    }
                    break 'doMore;
                }
                Phase::Waiting => break 'doMore,
                Phase::EnumerateFiles => {
                    let Some(dir) = self.state.log_directory else {
                        break 'doMore;
                    };
                    loop {
                        match self.fs.find_next(dir, &mut self.state.finder) {
                            Ok(Some((platz, anfang))) => {
                                // Den Eintrag auf den Stack kopieren, wie C ihn aus dem
                                // Sektor liest
                                let mut entry = [0u8; 32];
                                let Some(from) = self
                                    .fs
                                    .data
                                    .get(platz)
                                    .and_then(|s| s.get(anfang..anfang + 32))
                                else {
                                    // Läge der Bereich ausserhalb, läse C über den Sektor
                                    // hinaus (undefiniert); hier bricht die Suche ab
                                    break;
                                };
                                entry.copy_from_slice(from);
                                if format::is_terminator(&entry) {
                                    // Alle Dateien geprüft, jetzt eine neue anlegen
                                    self.fs.find_last(dir);
                                    self.state.phase = Phase::ChangeIntoLogDirectory;
                                    continue 'doMore;
                                }
                                // Ist das eine Logdatei? C: strncmp auf Prefix und Suffix
                                // (src/main/blackbox/blackbox_io.c:548-555)
                                if entry[..3] == *PREFIX && entry[8..11] == *SUFFIX {
                                    let number = atoi5(&entry[3..8]);
                                    self.state.largest = self.state.largest.max(number);
                                }
                            }
                            Ok(None) => {
                                // Ende des Ordners, wie der Terminator
                                self.fs.find_last(dir);
                                self.state.phase = Phase::ChangeIntoLogDirectory;
                                continue 'doMore;
                            }
                            Err(_) => break,
                        }
                    }
                    break 'doMore;
                }
                Phase::ChangeIntoLogDirectory => {
                    let Some(dir) = self.state.log_directory else {
                        break 'doMore;
                    };
                    if self.fs.chdir(Some(dir)) {
                        // Den Griff auf den Ordner brauchen wir nicht mehr; C ignoriert
                        // die Rückgabe von `afatfs_fclose`
                        self.fs.close(dir);
                        self.state.log_directory = None;
                        self.state.phase = Phase::ReadyToCreateLog;
                        continue 'doMore;
                    }
                    break 'doMore;
                }
                Phase::ReadyToCreateLog => {
                    self.create_log_file();
                    break 'doMore;
                }
                Phase::ReadyToLog => return true,
            }
        }
        false
    }

    /// C: `blackboxDeviceEndLog`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:630-642)
    fn end_log(&mut self, retain: bool) -> bool {
        // Wie in `begin_log` zuerst den Abschluss einer wartenden Operation nachholen:
        // C bekommt ihn als Rückruf während des letzten `afatfs_poll`, also bevor
        // `blackboxDeviceEndLog` `logFile` liest und den Zustand weiterstellt
        self.settle();
        // So lange wiederholen, bis das Schliessen eingereiht ist; ohne offene
        // Datei wie C mit NULL: nichts zu tun
        let queued = match self.state.log_file {
            Some(file) if retain => self.fs.close(file),
            Some(file) => self.fs.unlink(file),
            None => true,
        };
        if queued {
            // Nicht auf das Ende warten, es ist eingereiht und wird irgendwann fertig
            self.state.log_file = None;
            self.state.phase = Phase::ReadyToCreateLog;
            true
        } else {
            false
        }
    }

    /// C: `blackboxDeviceClose`, Standardzweig (src/main/blackbox/blackbox_io.c:442-474):
    /// für die Speicherkarte gibt es nichts zu tun
    fn close(&mut self) {}

    /// C: `blackboxDeviceFlush`, Standardzweig (src/main/blackbox/blackbox_io.c:222-247):
    /// die Karte schreibt von selbst
    fn flush(&mut self) {}

    /// C: `blackboxDeviceFlushForce`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:263-270)
    /// Die Karte schreibt von selbst, aber erst der Aufruf zeigt, ob es fertig ist
    fn flush_force(&mut self) -> bool {
        self.fs.flush()
    }

    /// C: `blackboxDeviceFlushForceComplete`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:287-293)
    fn flush_complete(&mut self) -> bool {
        if self.fs.synced() {
            true
        } else {
            self.fs.flush();
            false
        }
    }

    /// C: `isBlackboxDeviceFull`, Zweig `BLACKBOX_DEVICE_SDCARD`
    /// (src/main/blackbox/blackbox_io.c:667-668)
    fn is_full(&self) -> bool {
        self.fs.full
    }

    /// C: `afatfs_getFreeBufferSpace` in `blackboxReplenishHeaderBudget`
    /// (src/main/blackbox/blackbox_io.c:739-740)
    fn free_space(&mut self) -> i32 {
        self.fs.free_buffer_space() as i32
    }

    /// C: `BLACKBOX_TARGET_HEADER_BUDGET_PER_ITERATION` in `blackboxDeviceOpen`
    /// (src/main/blackbox/blackbox_io.c:390-391)
    fn header_bytes_per_iteration(&self) -> u8 {
        Budget::PER_ITERATION as u8
    }
}
