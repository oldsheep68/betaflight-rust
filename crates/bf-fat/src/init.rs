// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Start des Dateisystems, der freie Bereich `FREESPAC.E` und der regelmässige Aufruf:
//! die Karte erkennen, den grössten freien Bereich suchen und mit `FREESPAC.E` belegen und
//! alle wartenden Vorgänge weiterführen. Wie überall hier wartet kein Aufruf: Was nicht
//! sofort geht, läuft mit dem nächsten [`Fs::poll`] weiter.

use crate::format::{self, Volume};
use crate::space::Save;
use crate::table::{Fill, Search};
use crate::{
    mode, want, Card, Error, File, FreeSearch, Fs, Init, Kind, Op, Opened, Slot, State, Step, Wait,
    BLOCK, CACHE, CWD, FREE, OPEN,
};

/// So viele Cluster bleiben beim Belegen des freien Bereichs unbelegt.
/// C: `AFATFS_FREEFILE_LEAVE_CLUSTERS`, asyncfatfs.c:120
const FREE_LEAVE_CLUSTERS: u32 = 100;
/// Dateiname des freien Bereichs. C: `AFATFS_FREESPACE_FILENAME`, asyncfatfs.c:123
const FREE_NAME: &str = "FREESPAC.E";
/// Grösste Dateilänge in Bytes. C: `FAT_MAXIMUM_FILESIZE`, fat_standard.h:38
const MAX_FILESIZE: u32 = 0xFFFF_FFFF;

impl<C: Card> Fs<C> {
    /// Regelmässig aufrufen. Bringt die Karte voran, schreibt geänderte Sektoren und führt
    /// je nach Zustand die Initialisierung oder die wartenden Dateioperationen weiter.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:3571 `afatfs_poll`
    pub fn poll(&mut self) {
        // Nur weitermachen, wenn die Karte steckt und bereit ist
        if self.poll_card() {
            self.flush();
            match self.state {
                State::Initialization => self.init_continue(),
                State::Ready => self.operations_poll(),
                _ => {}
            }
        }
    }

    /// Führt die wartende Operation eines Griffs weiter. Griffe ohne Datei und `Op::Locked`
    /// tun nichts. C: src/main/io/asyncfatfs/asyncfatfs.c:3247
    /// `afatfs_fileOperationContinue`
    pub fn proceed(&mut self, file: usize) {
        let Some(f) = self.files.get(file) else {
            return;
        };
        if f.kind == Kind::None {
            return;
        }
        match f.op {
            Op::Create { .. } => self.create_continue(file),
            Op::Seek { .. } => {
                self.seek_continue(file);
            }
            Op::Close => self.close_continue(file),
            Op::Truncate { .. } => {
                let _ = self.truncate_continue(file);
            }
            Op::Unlink(_) => self.unlink_continue(file),
            Op::AppendSuper(_) | Op::AppendCluster(_) => {
                let _ = self.append_continue(file);
            }
            Op::Extend(_) => {
                let _ = self.extend_continue(file);
            }
            Op::None | Op::Locked => {}
        }
    }

    /// Führt die wartenden Operationen aller Griffe weiter, zuerst am aktuellen Ordner, dann
    /// an den offenen Dateien. C: src/main/io/asyncfatfs/asyncfatfs.c:3291
    /// `afatfs_fileOperationsPoll`
    fn operations_poll(&mut self) {
        self.proceed(CWD);
        for file in 0..OPEN {
            self.proceed(file);
        }
    }

    /// Platz für fortlaufende Dateien in Bytes. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3309 `afatfs_getContiguousFreeSpace`
    pub fn free_space(&self) -> u32 {
        self.files.get(FREE).map_or(0, |f| f.size)
    }

    /// Räumt das Dateisystem ab und gibt die Karte frei. `false`: später nochmals aufrufen.
    /// `dirty`: ohne zu speichern abbrechen. Bei Erfolg ist alles ausser `card` und `stamp`
    /// auf den Anfang zurückgesetzt (in C das `memset` über das ganze `afatfs`).
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:3663 `afatfs_destroy`
    pub fn destroy(&mut self, dirty: bool) -> bool {
        // Nur ausführlich aufräumen, wenn das Dateisystem vernünftig aussieht
        if !dirty && self.state == State::Ready {
            let mut open = 0;
            for file in 0..OPEN {
                if self.files.get(file).is_some_and(|f| f.kind != Kind::None) {
                    self.close(file);
                    // Das Schliessen kann noch nicht fertig sein, der Griff zählt als offen
                    open += 1;
                }
            }
            if self.files.get(FREE).is_some_and(|f| f.kind != Kind::None) {
                self.close(FREE);
                open += 1;
            }
            if self.files.get(CWD).is_some_and(|f| f.kind != Kind::None) {
                self.close(CWD);
                open += 1;
            }
            self.poll();
            if !self.flush() {
                return false;
            }
            if self.flushing {
                return false;
            }
            if open > 0 {
                return false;
            }
        }
        // Alles auf null wie in C, nur Karte und Zeitstempel bleiben erhalten
        self.state = State::Unknown;
        self.init = Init::ReadMbr;
        self.error = Error::None;
        self.full = false;
        self.partition = 0;
        self.volume = Volume::NONE;
        self.last_allocated = 0;
        self.data = [[0; BLOCK]; CACHE];
        self.cache = [Slot::default(); CACHE];
        self.timer = 0;
        self.dirty = 0;
        self.flushing = false;
        self.files = [File::EMPTY; OPEN + 2];
        true
    }

    /// Beginnt neu, etwa mit einer anderen Karte. Setzt nur Zustand, Phase und den zuletzt
    /// belegten Cluster wie [`Fs::new`], alles andere bleibt wie es ist.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:3644 `afatfs_init`
    pub fn restart(&mut self) {
        self.state = State::Initialization;
        self.init = Init::ReadMbr;
        self.last_allocated = format::FIRST_CLUSTER;
    }

    /// Ein Durchgang der Initialisierung. Die Stellen, an denen C mit `break` bis zum
    /// nächsten Aufruf wartet, kehren hier zurück; wo C mit `goto doMore` weitermacht,
    /// läuft die Schleife weiter. C: src/main/io/asyncfatfs/asyncfatfs.c:3441
    /// `afatfs_initContinue`
    fn init_continue(&mut self) {
        loop {
            match self.init {
                Init::ReadMbr => {
                    if let Ok(slot) = self.sector(0, want::READ | want::DISCARDABLE, 0) {
                        if let Some(start) = format::partition_start(&self.data[slot]) {
                            self.partition = start;
                            self.init = Init::ReadVolume;
                            continue; // goto doMore
                        }
                        self.error = Error::BadMbr;
                        self.state = State::Fatal;
                    }
                    return;
                }
                Init::ReadVolume => {
                    if let Ok(slot) = self.sector(self.partition, want::READ | want::DISCARDABLE, 0)
                    {
                        if let Some(volume) = Volume::parse(&self.data[slot], self.partition) {
                            self.volume = volume;
                            // Den Stammordner öffnen
                            self.chdir(None);
                            self.init = Init::CreateFree;
                        } else {
                            self.error = Error::BadFilesystemHeader;
                            self.state = State::Fatal;
                        }
                    }
                    // C wartet hier auch nach Erfolg bis zum nächsten Aufruf
                    return;
                }
                Init::CreateFree => {
                    self.init = Init::CreatingFree;
                    self.create(
                        FREE,
                        FREE_NAME,
                        format::attrib::SYSTEM | format::attrib::READ_ONLY,
                        mode::CREATE | mode::RETAIN_DIRECTORY,
                    );
                    // Der Rückruf kann schon innerhalb von `create` gelaufen sein
                    self.free_file_created();
                    return;
                }
                Init::CreatingFree => {
                    self.proceed(FREE);
                    self.free_file_created();
                    return;
                }
                Init::Search(mut search) => {
                    match self.search_continue(&mut search) {
                        Ok(()) => {
                            // C setzt die Phase zuerst auf den Ordnereintrag
                            self.init = Init::SaveEntry;
                            let entries = self.volume.entries_per_sector();
                            if search.best_length > FREE_LEAVE_CLUSTERS + 1 {
                                let mut length = search.best_length - FREE_LEAVE_CLUSTERS;
                                /* So dass der freie Bereich nie leer wird, soll er eine
                                 * nicht ganzzahlige Zahl von Superclustern belegen: seine
                                 * Länge mod der Clusterzahl eines Superclusters soll 1 sein. */
                                length = ((length - 1) & !(entries - 1)) + 1;
                                // Etwas Vernünftiges übrig?
                                if length > entries {
                                    let start = search.best_start;
                                    // Zeigt 1 über den letzten Cluster des freien Bereichs hinaus
                                    let end = start.wrapping_add(length);
                                    // C: afatfs_assert(endCluster < numClusters + 2), die
                                    // Folgen (Fehler, Zustand) bleiben, der Lauf geht weiter
                                    self.ensure(end < self.volume.end());
                                    let cluster_bytes = self.volume.cluster_bytes();
                                    if let Some(free) = self.files.get_mut(FREE) {
                                        free.first = start;
                                        free.size = length.wrapping_mul(cluster_bytes);
                                        free.allocated = free.size;
                                    }
                                    self.init = Init::UpdateFat { start, end };
                                }
                            }
                            continue; // goto doMore
                        }
                        // Bei `Failed` bleibt C in dieser Phase stehen, ebenso Rust
                        Err(Wait::Busy) | Err(Wait::Failed) => {
                            self.init = Init::Search(search);
                            return;
                        }
                    }
                }
                Init::UpdateFat { mut start, end } => {
                    match self.fill(Fill::Terminated, &mut start, end) {
                        Ok(()) => {
                            self.init = Init::SaveEntry;
                            continue; // goto doMore
                        }
                        Err(Wait::Failed) => {
                            self.init = Init::UpdateFat { start, end };
                            self.error = Error::Generic;
                            self.state = State::Fatal;
                            return;
                        }
                        Err(Wait::Busy) => {
                            self.init = Init::UpdateFat { start, end };
                            return;
                        }
                    }
                }
                Init::SaveEntry => match self.save_entry(FREE, Save::Normal) {
                    Ok(()) => {
                        self.init = Init::Done;
                        continue; // goto doMore
                    }
                    Err(Wait::Failed) => {
                        self.error = Error::Generic;
                        self.state = State::Fatal;
                        return;
                    }
                    Err(Wait::Busy) => return,
                },
                Init::Done => {
                    self.state = State::Ready;
                    return;
                }
            }
        }
    }

    /// Der Rückruf `afatfs_freeFileCreated`: nach `create` und nach `proceed(FREE)` in der
    /// Phase `CreatingFree` prüfen, ob `files[FREE].opened` jetzt `Yes` oder `No` ist, und
    /// sofort das tun, was der Rückruf tut. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3406 `afatfs_freeFileCreated`
    fn free_file_created(&mut self) {
        let Some(f) = self.files.get(FREE) else {
            return;
        };
        match f.opened {
            Opened::Yes => {
                if f.size > 0 {
                    // Der freie Bereich hatte schon Platz, die Initialisierung ist fertig
                    self.init = Init::Done;
                } else {
                    // Cluster für den freien Bereich suchen
                    self.init = Init::Search(self.search_begin());
                }
            }
            Opened::No => {
                // Kein Platz für den Ordnereintrag
                self.error = Error::Generic;
                self.state = State::Fatal;
            }
            Opened::Pending => {}
        }
    }

    /// Anfangszustand für die Suche nach dem grössten zusammenhängenden freien Block, dessen
    /// FAT-Sektoren selbst ganz frei sind. Der erste FAT-Sektor hat zwei reservierte
    /// Einträge, darum beginnt die Suche am nächsten.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:3318
    /// `afatfs_findLargestContiguousFreeBlockBegin`
    fn search_begin(&self) -> FreeSearch {
        let start = self.volume.entries_per_sector();
        FreeSearch {
            start,
            end: start,
            best_start: 0,
            best_length: 0,
            growing: false,
        }
    }

    /// Ein Durchgang der Suche nach dem grössten freien Block; der Zustand wird herauskopiert
    /// und bei `Busy` vom Aufrufer zurückgeschrieben. `Ok(())`: die Suche ist fertig und
    /// `search` enthält den besten Bereich. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3336
    /// `afatfs_findLargestContiguousFreeBlockContinue`
    fn search_continue(&mut self, search: &mut FreeSearch) -> Step {
        let entries = self.volume.entries_per_sector();
        loop {
            if !search.growing {
                // Den ersten freien Cluster finden
                match self.find_cluster(
                    Search::FreeAtSectorStart,
                    &mut search.start,
                    self.volume.end(),
                ) {
                    Ok(true) => {
                        search.end = search.start.wrapping_add(1);
                        search.growing = true;
                    }
                    // Den ganzen Datenträger durchsucht, keine Löcher mehr
                    Ok(false) => return Ok(()),
                    Err(Wait::Failed) => return Err(Wait::Failed),
                    Err(Wait::Busy) => return Err(Wait::Busy),
                }
            } else {
                // Den ersten belegten Cluster nach dem Anfang des Lochs finden. Nicht über
                // das Ende des Datenträgers hinaus suchen und nicht so, dass die Dateilänge
                // des freien Bereichs die grösste Dateilänge überschreiten würde; C rechnet
                // die Grenze mit 64 Bit
                let limit = (u64::from(search.start)
                    + u64::from(MAX_FILESIZE) / u64::from(self.volume.cluster_bytes()))
                .min(u64::from(self.volume.end())) as u32;
                match self.find_cluster(Search::Occupied, &mut search.end, limit) {
                    Ok(found) => {
                        // Belegt gefunden oder Grenze erreicht: das Loch ist zu Ende
                        let gap = search.end.wrapping_sub(search.start);
                        if gap > search.best_length {
                            search.best_start = search.start;
                            search.best_length = gap;
                        }
                        if !found {
                            // Das ist das grösste Loch, das es geben kann
                            return Ok(());
                        }
                        // Neue Suche nach einem neuen Loch
                        search.start = format::round_up(search.end.wrapping_add(1), entries);
                        search.growing = false;
                    }
                    Err(Wait::Failed) => return Err(Wait::Failed),
                    Err(Wait::Busy) => return Err(Wait::Busy),
                }
            }
        }
    }
}
