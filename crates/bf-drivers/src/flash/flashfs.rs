// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/flashfs.c
//! Dateisystem des Flugschreibers auf einem Flash-Baustein: fortlaufendes Schreiben, Lesen
//! und Löschen wie in C. Alle `static`-Variablen des Moduls sind Felder von [`FlashFs`].
//! Die Meldung des Treibers nach einem Schreiben holt [`FlashFs::poll`] über
//! [`FlashChip::written`] ein; in C ruft dafür der DMA-Interrupt `flashfsWriteCallback`.
//! Jede Funktion, die den Bus bekommt, ruft zuerst `poll` auf.

use super::{limit_to_page, FlashChip, FlashType};
use bf_hal_api::spi::SpiDevice;

/// C: `FLASHFS_WRITE_BUFFER_SIZE`, io/flashfs.h:27
const BUFFER_SIZE: usize = 128;
/// C: `FLASHFS_WRITE_BUFFER_USABLE`, io/flashfs.h:28
const BUFFER_USABLE: u32 = BUFFER_SIZE as u32 - 1;
/// C: `FLASHFS_WRITE_BUFFER_AUTO_FLUSH_LEN`, io/flashfs.h:31
const AUTO_FLUSH_LEN: u32 = 64;

/// C: `FREE_BLOCK_SIZE` in flashfsIdentifyStartOfFreeSpace, io/flashfs.c:593
const FREE_BLOCK_SIZE: u32 = 2048;
/// C: `FREE_BLOCK_TEST_SIZE_BYTES`, io/flashfs.c:597
const FREE_BLOCK_TEST_BYTES: usize = 16;

/// Frist für das Warten auf den Baustein. C-FIX(F-057): C wartet in
/// `while (!flashIsReady())` ohne Ende; hier endet das Warten nach 5 s (wie F-057 beim
/// NOR-Treiber).
const WAIT_TIMEOUT_MS: u32 = 5000;

/// C: `flashfsState_e`, io/flashfs.c:52
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Erasing,
}

/// C: LED1_TOGGLE und LED1_OFF in flashfsEraseAsync, io/flashfs.c:461
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EraseLed {
    Unchanged,
    Toggle,
    Off,
}

/// C: die `static`-Variablen aus io/flashfs.c:57-90; die Partition beginnt bei Sektor 0 und
/// umfasst `usable_sectors()` Sektoren.
pub struct FlashFs<F: FlashChip> {
    chip: F,
    /// C: `flashfsSize`
    size: u32,
    /// C: `flashfsState`
    state: State,
    /// C: `eraseSectorCurrent`
    erase_sector_current: u16,
    /// C: `eraseOperationIsChipErase`
    erase_operation_is_chip_erase: bool,
    /// C: `flashWriteBuffer`
    buffer: [u8; BUFFER_SIZE],
    /// C: `bufferHead`
    buffer_head: u8,
    /// C: `bufferTail`
    buffer_tail: u8,
    /// C: `dataWritten`
    data_written: bool,
    /// C: `tailAddress`
    tail_address: u32,
}

impl<F: FlashChip> FlashFs<F> {
    /// C: src/main/io/flashfs.c:689 (flashfsInit)
    pub fn new<B: SpiDevice>(chip: F, bus: &mut B) -> Self {
        // C: flashfsSize = FLASH_PARTITION_SECTOR_COUNT(flashPartition) * sectorSize;
        // die Partition beginnt bei Sektor 0 und umfasst die nutzbaren Sektoren.
        let size = u32::from(chip.usable_sectors()) * chip.geometry().sector_size;
        let mut fs = Self {
            chip,
            size,
            state: State::Idle,
            erase_sector_current: 0,
            erase_operation_is_chip_erase: false,
            buffer: [0; BUFFER_SIZE],
            buffer_head: 0,
            buffer_tail: 0,
            data_written: true,
            tail_address: 0,
        };
        if fs.size > 0 {
            // C: ohne Partition kehrt flashfsInit vorher zurück (flashfsSize bleibt 0)
            let start = fs.find_free_space(bus);
            fs.seek_abs(bus, start);
        }
        fs
    }

    pub fn chip(&self) -> &F {
        &self.chip
    }

    /// C: src/main/io/flashfs.c:233 (flashfsGetSize)
    pub fn size(&self) -> u32 {
        self.size
    }

    /// C: src/main/io/flashfs.c:228 (flashfsIsSupported)
    pub fn is_supported(&self) -> bool {
        self.size > 0
    }

    /// C: src/main/io/flashfs.c:221 (flashfsIsReady)
    pub fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        self.poll(bus);
        self.is_supported() && self.state == State::Idle && self.chip.is_ready(bus)
    }

    /// C: src/main/io/flashfs.c:660 (flashfsIsEOF)
    pub fn is_eof(&self) -> bool {
        self.tail_address >= self.size
    }

    /// C: src/main/io/flashfs.c:387 (flashfsGetOffset)
    pub fn offset(&self) -> u32 {
        // Dirty Daten im Puffer zählen zum Offset dazu
        self.tail_address.wrapping_add(self.transmit_buffer_used())
    }

    /// C: src/main/io/flashfs.c:257 (flashfsGetWriteBufferFreeSpace)
    pub fn free_space_in_buffer(&self) -> u32 {
        BUFFER_USABLE.wrapping_sub(self.transmit_buffer_used())
    }

    /// C: src/main/io/flashfs.c:294 (flashfsWriteCallback): Übernahme einer fertigen
    /// Meldung des Treibers. Jede Funktion mit `bus` ruft das zuerst auf.
    pub fn poll<B: SpiDevice>(&mut self, bus: &mut B) {
        if let Some(written) = self.chip.written(bus) {
            // Den Cursor im Dateisystem um die geschriebenen Bytes weitersetzen
            self.tail_address = self.tail_address.wrapping_add(written);
            self.advance_tail_in_buffer(written);
            self.data_written = true;
        }
    }

    /// C: src/main/io/flashfs.c:499 (flashfsWriteByte)
    pub fn write_byte<B: SpiDevice>(&mut self, bus: &mut B, byte: u8) {
        self.poll(bus);
        let head = usize::from(self.buffer_head);
        if let Some(slot) = self.buffer.get_mut(head) {
            *slot = byte;
        }
        self.buffer_head = if head + 1 >= BUFFER_SIZE {
            0
        } else {
            (head + 1) as u8
        };
        // Läuft der Puffer über, überholt bufferHead bufferTail wie in C; Daten gehen still verloren.
        if self.transmit_buffer_used() >= AUTO_FLUSH_LEN && self.data_written {
            // C: flashfsFlushAsync(false). Der Puffer ist hier nicht leer und über der
            // Flussschwelle; ist die letzte Vorlage noch unbestätigt, kehrt C davor
            // zurück. Das force-Argument hätte an dieser Stelle keine Wirkung.
            self.write_buffers(bus, false);
        }
    }

    /// C: src/main/io/flashfs.c:529 (flashfsWrite)
    pub fn write<B: SpiDevice>(&mut self, bus: &mut B, data: &[u8], sync: bool) {
        self.poll(bus);
        // Die Daten des Aufrufers werden gepuffert, statt sofort zu schreiben
        for &byte in data {
            self.write_byte(bus, byte);
        }
        /* Ein asynchrones Schreiben kann noch laufen; dann ist bufferTail noch nicht
         * weitergesetzt und die Bytes, auf die er zeigt, wurden dem Baustein schon
         * vorgelegt. Erneutes Vorlegen würde beide Abschlüsse doppelt zählen. Darum
         * bricht flashfsWrite hier wie flashfsFlushAsync ab oder wartet auf die Meldung.
         */
        if sync {
            // C-FIX(F-057): C wartet hier ohne Ende (`while (!flashfsNewData())`).
            // bus.wait() beendet den laufenden Vorgang, poll übernimmt seine Meldung;
            // ein zusätzliches Warten auf den Baustein würde Phasen senden, die C hier
            // nicht sendet. Blieb die Meldung aus, endet der Aufruf ohne zu schreiben.
            bus.wait();
            self.poll(bus);
            if !self.data_written {
                return;
            }
        } else if !self.data_written {
            return;
        }
        // Erreicht das Schreiben die Flussschwelle, jetzt zum Baustein durchreichen
        if self.transmit_buffer_used() >= AUTO_FLUSH_LEN {
            self.write_buffers(bus, sync);
        }
    }

    /// C: src/main/io/flashfs.c:405 (flashfsFlushAsync)
    pub fn flush_async<B: SpiDevice>(&mut self, bus: &mut B, force: bool) -> bool {
        self.poll(bus);
        if self.buffer_is_empty() {
            return true; // Nichts zu flush
        }
        if !self.data_written {
            return false; // Die letzte Vorlage läuft noch
        }
        let buffered = self.transmit_buffer_used();
        if force || buffered >= AUTO_FLUSH_LEN {
            self.write_buffers(bus, false);
        }
        self.buffer_is_empty()
    }

    /// C: src/main/io/flashfs.c:436 (flashfsFlushSync)
    pub fn flush_sync<B: SpiDevice>(&mut self, bus: &mut B) {
        self.poll(bus);
        if self.buffer_is_empty() {
            return; // Nichts zu flush
        }
        // C-FIX(F-057): C wartet ohne Ende auf die Bestätigung (`while (!flashfsNewData())`),
        // damit dieselben Bytes nicht zweimal vorgelegt werden. Hier endet das Warten mit
        // dem Vorgang; blieb die Meldung aus, bleiben die Daten im Puffer.
        bus.wait();
        self.poll(bus);
        if !self.data_written {
            return;
        }
        if !self.buffer_is_empty() {
            self.write_buffers(bus, true);
        }
        // C-FIX(F-057): statt `while (!flashIsReady())` mit Frist auf den Baustein warten
        self.wait_until_ready(bus);
    }

    /// C: src/main/io/flashfs.c:489 (flashfsSeekAbs)
    pub fn seek_abs<B: SpiDevice>(&mut self, bus: &mut B, offset: u32) {
        self.poll(bus);
        self.flush_sync(bus);
        self.tail_address = offset;
    }

    /// C: src/main/io/flashfs.c:573 (flashfsReadAbs)
    pub fn read_abs<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        self.poll(bus);
        let len = read_length(self.size, address, buf.len());
        if len == 0 {
            return 0;
        }
        // Das Lesen kann Daten im Puffer überdecken, darum zuerst synchron flush
        self.flush_sync(bus);
        let Some(target) = buf.get_mut(..len) else {
            return 0;
        };
        self.chip.read(bus, address, target)
    }

    /// C: src/main/io/flashfs.c:168 (flashfsEraseCompletely)
    pub fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        // C-FIX(F-058): erst auf den laufenden Vorgang warten, sonst geht seine Meldung
        // verloren (C setzt dafür den Rückruf auf NULL).
        bus.wait();
        self.poll(bus);
        if u32::from(self.chip.geometry().sectors) > 0 && self.size > 0 {
            // Nur wenn eine einzige FLASHFS-Partition den ganzen NOR-Speicher füllt,
            // wird auf einmal gelöscht; sonst sektorweise in erase_async.
            let full_erase = self.chip.geometry().flash_type == FlashType::Nor
                && self.chip.usable_sectors() == self.chip.geometry().sectors;
            if full_erase {
                self.chip.erase_all(bus);
                self.erase_operation_is_chip_erase = true;
                self.state = State::Erasing;
            } else {
                // Asynchrones Löschen aller Sektoren beginnend bei Sektor 0
                self.erase_sector_current = 0;
                self.erase_operation_is_chip_erase = false;
                self.state = State::Erasing;
            }
        }
        self.clear_buffer();
        self.tail_address = 0;
    }

    /// C: src/main/io/flashfs.c:196 (flashfsEraseRange). Start und Ende müssen auf
    /// Sektorgrenzen liegen oder werden nach außen auf Sektorgrenzen gerundet.
    pub fn erase_range<B: SpiDevice>(&mut self, bus: &mut B, start: u32, end: u32) {
        // C-FIX(F-058): erst auf den laufenden Vorgang warten (siehe erase_all)
        bus.wait();
        self.poll(bus);
        let sector_size = self.chip.geometry().sector_size;
        if sector_size == 0 {
            return;
        }
        // Den Anfang abrunden, das Ende aufrunden
        let start_sector = start / sector_size;
        let mut end_sector = end / sector_size;
        if !end.is_multiple_of(sector_size) {
            end_sector = end_sector.wrapping_add(1);
        }
        let mut sector = start_sector;
        while sector < end_sector {
            let address = sector.wrapping_mul(sector_size);
            self.chip.erase_sector(bus, address);
            // C: flashEraseSector wartet danach auf den Baustein (flashWaitForReadyOrFail)
            self.chip.wait_ready(bus);
            sector = sector.wrapping_add(1);
        }
    }

    /// C: src/main/io/flashfs.c:461 (flashfsEraseAsync)
    pub fn erase_async<B: SpiDevice>(&mut self, bus: &mut B) -> EraseLed {
        self.poll(bus);
        if self.state != State::Erasing {
            return EraseLed::Unchanged;
        }
        if self.erase_operation_is_chip_erase {
            // C: flashIsReadyOrFail; beim NOR-Flash bleibt timeoutAt immer 0 (F-057),
            // darum entspricht das flashIsReady.
            if self.chip.is_ready(bus) {
                self.erase_operation_is_chip_erase = false;
                self.state = State::Idle;
                return EraseLed::Off;
            }
            return EraseLed::Unchanged;
        }
        if self.chip.is_ready(bus) {
            // Letzter Sektor der Partition: nutzbare Sektoren ab 0
            let end_sector = self.chip.usable_sectors().saturating_sub(1);
            if self.erase_sector_current <= end_sector {
                let address =
                    u32::from(self.erase_sector_current) * self.chip.geometry().sector_size;
                self.chip.erase_sector(bus, address);
                // C: flashEraseSector wartet danach auf den Baustein
                self.chip.wait_ready(bus);
                self.erase_sector_current = self.erase_sector_current.wrapping_add(1);
                return EraseLed::Toggle;
            }
            // Fertig gelöscht
            self.state = State::Idle;
            return EraseLed::Off;
        }
        EraseLed::Unchanged
    }

    /// C: src/main/io/flashfs.c:589 (flashfsIdentifyStartOfFreeSpace)
    pub fn find_free_space<B: SpiDevice>(&mut self, bus: &mut B) -> u32 {
        self.poll(bus);
        /* Den Anfang des freien Speicherbereichs durch Binärsuche über die Blockanfänge
         * finden: Ein gelöschter Block besteht aus lauter 1-Bits, was in sinnvollen
         * Daten so gut wie nie vorkommt.
         */
        let mut left: u32 = 0; // Kleinster Blockindex im Suchbereich
        let mut right: u32 = self.size / FREE_BLOCK_SIZE; // Einer über dem größten
        let mut result = right;
        let mut test = [0u8; FREE_BLOCK_TEST_BYTES];
        while left < right {
            let mid = (left + right) / 2;
            let n = self
                .chip
                .read(bus, mid.wrapping_mul(FREE_BLOCK_SIZE), &mut test);
            if n < FREE_BLOCK_TEST_BYTES {
                // Unerwarteter Zeitüberschreitung am Baustein: früh abbrechen
                break;
            }
            // Gelöscht heißt: alle vier uint32_t sind 0xFFFFFFFF, also alle Bytes 0xFF
            let block_erased = test.iter().all(|&b| b == 0xFF);
            if block_erased {
                // Dieser gelöschte Block kann der linkeste sein, Suche links weiter
                result = mid;
                right = mid;
            } else {
                left = mid + 1;
            }
        }
        result.wrapping_mul(FREE_BLOCK_SIZE)
    }

    /// C: src/main/io/flashfs.c:665 (flashfsClose)
    pub fn close<B: SpiDevice>(&mut self, bus: &mut B) {
        self.poll(bus);
        if self.chip.geometry().flash_type == FlashType::Nand {
            // C: flashFlush schreibt die angefangene Seite des Bausteins und wartet danach
            self.chip.flush(bus);
            self.chip.wait_ready(bus);
            // tailAddress auf die nächste Seitengrenze vorrücken
            let page_size = u32::from(self.chip.geometry().page_size);
            self.tail_address = self.tail_address.wrapping_add(page_size.wrapping_sub(1))
                & !page_size.wrapping_sub(1);
        }
        // Jedes Log soll auf einer 2K-Grenze beginnen
        self.tail_address = self.tail_address.wrapping_add(2047) & !2047;
    }

    /// C-FIX(F-057): ersetzt `while (!flashIsReady())`. `bus.wait()` beendet einen laufenden
    /// Vorgang und `poll` übernimmt seine Meldung; danach wird wie in C auf den Baustein
    /// gewartet, allerdings mit Frist statt ohne Ende. Für gesunde Bausteine ist die Folge
    /// der Statusabfragen wie in C. `false`: Frist abgelaufen.
    fn wait_until_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        bus.wait();
        self.poll(bus);
        let start = bus.now_ms();
        while !self.chip.is_ready(bus) {
            if bus.now_ms().wrapping_sub(start) >= WAIT_TIMEOUT_MS {
                return false;
            }
        }
        true
    }

    /// C: src/main/io/flashfs.c:153 (flashfsClearBuffer)
    fn clear_buffer(&mut self) {
        self.buffer_tail = 0;
        self.buffer_head = 0;
    }

    /// C: src/main/io/flashfs.c:158 (flashfsBufferIsEmpty)
    fn buffer_is_empty(&self) -> bool {
        self.buffer_tail == self.buffer_head
    }

    /// C: src/main/io/flashfs.c:238 (flashfsTransmitBufferUsed)
    fn transmit_buffer_used(&self) -> u32 {
        let (head, tail) = (u32::from(self.buffer_head), u32::from(self.buffer_tail));
        if head >= tail {
            head - tail
        } else {
            BUFFER_SIZE as u32 - tail + head
        }
    }

    /// C: src/main/io/flashfs.c:265 (flashfsAdvanceTailInBuffer)
    fn advance_tail_in_buffer(&mut self, delta: u32) {
        // C: bufferTail += delta (uint8_t, also mod 256), dann einmal umbrechen bei
        // 128. Beides zusammen ist (bufferTail + delta) mod 128 – für jedes delta.
        self.buffer_tail =
            (u32::from(self.buffer_tail).wrapping_add(delta) % BUFFER_SIZE as u32) as u8;
    }

    /// C: src/main/io/flashfs.c:306 (flashfsWriteBuffers) mit den Stücken aus
    /// flashfsGetDirtyDataBuffers (io/flashfs.c:354). Schreiben zum aktuellen Schwanz;
    /// im synchronen Fall wird auf Bereitschaft gewartet, im asynchronen bei Beschäftigt
    /// abgebrochen. Wie in C wertet kein Aufrufer eine Rückgabe aus.
    fn write_buffers<B: SpiDevice>(&mut self, bus: &mut B, sync: bool) {
        // Ist sync true, blockiere bis der Baustein bereit ist, sonst abbrechen bei Beschäftigt
        if sync {
            // C-FIX(F-057): C wartet hier ohne Ende (`while (!flashIsReady())`)
            if !self.wait_until_ready(bus) {
                return; // Daten bleiben im Puffer
            }
        } else if !self.chip.is_ready(bus) {
            return;
        }
        // Schon am Ende? Abbrechen.
        if self.is_eof() {
            return;
        }
        // Die Aufrufer sorgen für einen nicht leeren Puffer; der Wächter hält
        // head == tail (leer) von den Stücken fern.
        if self.buffer_is_empty() {
            return;
        }
        // Die zwei Stücke des Ringpuffers wie flashfsGetDirtyDataBuffers: erst bis zum
        // Pufferende (oder bis zum Kopf), dann der Rest ab Pufferanfang.
        let tail = usize::from(self.buffer_tail);
        let used = self.transmit_buffer_used() as usize;
        let first_len = used.min(BUFFER_SIZE - tail);
        let parts: [&[u8]; 2] = match (
            self.buffer.get(tail..tail + first_len),
            self.buffer.get(..used - first_len),
        ) {
            (Some(first), Some(second)) => [first, second],
            _ => return,
        };
        /* flashPageProgramBegin(tailAddress, flashfsWriteCallback): die Adresse geht an
         * program, die Meldung kommt über written herein. DataWritten wird gelöscht,
         * solange ein Schreiben läuft.
         */
        self.data_written = false;
        // Wie flashPageProgramContinue auf die Seite kürzen
        let parts = limit_to_page(self.chip.geometry(), self.tail_address, parts);
        if parts[0].is_empty() && parts[1].is_empty() {
            // Wie flashPageProgramContinue: nichts zu schreiben, der Treiber bleibt unberührt
            self.data_written = true;
            return;
        }
        let written = self.chip.program(bus, self.tail_address, parts);
        if written == 0 {
            /* Ein Treiber, der nichts angenommen hat, ruft den Abschluss nicht auf;
             * die Verriegelung wird hier gelöst, die Puffer bleiben dirty.
             */
            self.data_written = true;
        }
        // Ohne DMA läuft der Abschluss wie in C schon innerhalb des Aufrufs (der
        // Interrupt kommt synchron); mit DMA ist der Bus noch beschäftigt und das
        // bleibt ein No-op, bis poll die Meldung später übernimmt.
        self.poll(bus);
    }
}

/// C: src/main/io/flashfs.h:34 (flashfsReadLength)
fn read_length(volume_size: u32, address: u32, requested: usize) -> usize {
    // C: ab dem Volumenende 0, sonst das Minimum aus Rest und Wunschlänge. Beides
    // zusammen ist ein einziges Minimum, denn saturating_sub liefert ab dem Ende 0.
    let remaining = volume_size.saturating_sub(address);
    remaining.min(u32::try_from(requested).unwrap_or(u32::MAX)) as usize
}
