// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Dateien und Ordner öffnen, anlegen, schliessen, kürzen und löschen sowie den aktuellen
//! Ordner wechseln. Wie überall hier wartet kein Aufruf: Was nicht sofort geht, läuft als
//! Operation an der Datei weiter, die der Aufrufer mit [`Fs::create_continue`],
//! [`Fs::close_continue`], [`Fs::truncate_continue`] und [`Fs::unlink_continue`] fortsetzt.

use crate::cursor::Whence;
use crate::format::{self, FatKind};
use crate::space::Save;
use crate::table::Fill;
use crate::{
    mode, want, Card, CreatePhase, EntryPos, File, Fs, Kind, Op, Opened, Step, Truncate,
    TruncatePhase, Wait, CWD, FREE, OPEN,
};

/// Was die Create-Maschine nach einem Schritt mit `op` machen soll.
enum CreateResult {
    /// `op` mit der neuen Phase zurückschreiben und weitermachen
    Next(CreatePhase),
    /// `op` mit derselben Phase zurückschreiben und auf den nächsten Aufruf warten
    Wait,
    /// Fertig: `op` ist schon aufgeräumt (Erfolg oder Fehlschlag)
    Done,
    /// `op` nicht anfassen: `seek_forward` oder `truncate` hat es neu gesetzt
    Replaced,
}

impl<C: Card> Fs<C> {
    /// Nummer der Datei, `None`: alle in Gebrauch. Das Ergebnis steht später in
    /// `files[n].opened`. C: src/main/io/asyncfatfs/asyncfatfs.c:3034 `afatfs_fopen`
    pub fn open(&mut self, name: &str, mode: &str) -> Option<usize> {
        let bytes = mode.as_bytes();
        let mut file_mode = match bytes.first() {
            Some(b'r') => mode::READ,
            Some(b'w') => mode::WRITE | mode::CREATE,
            Some(b'a') => mode::APPEND | mode::CREATE,
            _ => 0,
        };
        match bytes.get(1) {
            Some(b'+') => {
                file_mode |= mode::READ;
                if file_mode == mode::READ {
                    file_mode |= mode::WRITE;
                }
            }
            Some(b's') => {
                file_mode |= mode::CONTIGUOUS | mode::RETAIN_DIRECTORY;
            }
            _ => {}
        }
        let file = self.allocate_handle()?;
        self.create(file, name, format::attrib::ARCHIVE, file_mode);
        Some(file)
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:2953 `afatfs_mkdir`
    pub fn mkdir(&mut self, name: &str) -> Option<usize> {
        let file = self.allocate_handle()?;
        self.create(
            file,
            name,
            format::attrib::DIRECTORY,
            mode::CREATE | mode::READ | mode::WRITE,
        );
        Some(file)
    }

    /// Sucht einen freien Griff. C: src/main/io/asyncfatfs/asyncfatfs.c:2417
    /// `afatfs_allocateFileHandle`
    fn allocate_handle(&self) -> Option<usize> {
        (0..OPEN).find(|&i| self.files[i].kind == Kind::None)
    }

    /// Stellt das Anlegen einer Datei oder des Ordners "." ein und führt den ersten Schritt
    /// aus. C: src/main/io/asyncfatfs/asyncfatfs.c:2831 `afatfs_createFile`
    pub fn create(&mut self, file: usize, name: &str, attrib: u8, mode: u8) {
        if self.files.get(file).is_none() {
            return;
        }
        let phase = if name == "." {
            // Den aktuellen Ordner öffnen: die Details sind schon bekannt
            let cwd = self.files[CWD];
            let Some(f) = self.files.get_mut(file) else {
                return;
            };
            *f = File::EMPTY;
            f.mode = mode;
            f.first = cwd.first;
            f.allocated = cwd.allocated;
            f.size = cwd.size;
            f.attrib = cwd.attrib;
            f.kind = cwd.kind;
            CreatePhase::Success
        } else {
            let Some(f) = self.files.get_mut(file) else {
                return;
            };
            *f = File::EMPTY;
            f.mode = mode;
            f.attrib = attrib;
            f.kind = if attrib & format::attrib::DIRECTORY != 0 {
                Kind::Directory
            } else {
                Kind::Normal
            };
            CreatePhase::Initial
        };
        let fat_name = format::short_name(name);
        let Some(f) = self.files.get_mut(file) else {
            return;
        };
        f.op = Op::Create {
            phase,
            name: fat_name,
        };
        self.create_continue(file);
    }

    /// Setzt `Op::Create` fort. Der Sucher ist wie in C `files[file].entry`: herauskopieren,
    /// nach jedem Aufruf zurückschreiben, auch bei `Busy`. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2589 `afatfs_createFileContinue`
    pub fn create_continue(&mut self, file: usize) {
        loop {
            let Some(f) = self.files.get(file) else {
                return;
            };
            let Op::Create { phase, name } = f.op else {
                return;
            };
            let mut finder = f.entry;

            let result = match phase {
                CreatePhase::Initial => {
                    self.find_first(CWD, &mut finder);
                    CreateResult::Next(CreatePhase::FindFile)
                }
                CreatePhase::FindFile => self.create_find(file, &name, &mut finder),
                CreatePhase::CreateNew => self.create_new(file, &name, &mut finder),
                CreatePhase::Success => self.create_success(file),
                CreatePhase::Failure => {
                    /* Wie in C: der Griff wird frei (`kind` auf None), aber `op` bleibt
                     * stehen; C räumt es erst beim nächsten `afatfs_initFileHandle` auf. */
                    if let Some(f) = self.files.get_mut(file) {
                        f.kind = Kind::None;
                        f.opened = Opened::No;
                    }
                    CreateResult::Done
                }
            };

            match result {
                CreateResult::Next(next) => {
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = finder;
                        f.op = Op::Create { phase: next, name };
                    }
                    // Mit der neuen Phase weitermachen
                }
                CreateResult::Wait => {
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = finder;
                        f.op = Op::Create { phase, name };
                    }
                    return;
                }
                CreateResult::Done | CreateResult::Replaced => return,
            }
        }
    }

    /// Die Suche in `FindFile`: den Ordner nach dem Namen durchsuchen. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2605 (Zweig `AFATFS_CREATEFILE_PHASE_FIND_FILE`)
    fn create_find(&mut self, file: usize, name: &[u8; 11], finder: &mut EntryPos) -> CreateResult {
        loop {
            match self.find_next(CWD, finder) {
                Ok(Some((platz, anfang))) => {
                    // Den Sucher sofort zurückschreiben, wie in C in `directoryEntryPos`
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = *finder;
                    }
                    let Some(entry) = self
                        .data
                        .get(platz)
                        .and_then(|s| s.get(anfang..anfang + 32))
                    else {
                        // Läge der Bereich ausserhalb, läse C über den Sektor hinaus
                        self.find_last(CWD);
                        return CreateResult::Next(CreatePhase::Failure);
                    };
                    if format::is_terminator(entry) {
                        self.find_last(CWD);
                        let can_create = self
                            .files
                            .get(file)
                            .is_some_and(|f| f.mode & mode::CREATE != 0);
                        if can_create {
                            self.find_first(CWD, finder);
                            return CreateResult::Next(CreatePhase::CreateNew);
                        }
                        return CreateResult::Next(CreatePhase::Failure);
                    }
                    if entry[11] & format::attrib::VOLUME_ID != 0 {
                        // Volumenkennung überspringen und weitersuchen
                        continue;
                    }
                    if entry[..11] == name[..] {
                        // Gefunden; Datei nicht als Ordner oder Ordner nicht als Datei öffnen
                        let attrib = entry[11];
                        let file_attrib = self.files.get(file).map_or(0, |f| f.attrib);
                        if (attrib ^ file_attrib) & format::attrib::DIRECTORY != 0 {
                            self.find_last(CWD);
                            return CreateResult::Next(CreatePhase::Failure);
                        }
                        // C: `afatfs_fileLoadDirectoryEntry`
                        let first = format::first_cluster(entry);
                        let size = format::size(entry);
                        let cluster_bytes = self.volume.cluster_bytes();
                        self.find_last(CWD);
                        if let Some(f) = self.files.get_mut(file) {
                            f.first = first;
                            f.size = size;
                            f.allocated = format::round_up(size, cluster_bytes);
                            f.attrib = attrib;
                        }
                        return CreateResult::Next(CreatePhase::Success);
                    }
                    // Name passt nicht, weitersuchen
                }
                Ok(None) => {
                    // Ende des Ordners, wie der Terminator
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = *finder;
                    }
                    self.find_last(CWD);
                    let can_create = self
                        .files
                        .get(file)
                        .is_some_and(|f| f.mode & mode::CREATE != 0);
                    if can_create {
                        self.find_first(CWD, finder);
                        return CreateResult::Next(CreatePhase::CreateNew);
                    }
                    return CreateResult::Next(CreatePhase::Failure);
                }
                Err(Wait::Busy) => {
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = *finder;
                    }
                    return CreateResult::Wait;
                }
                Err(Wait::Failed) => {
                    if let Some(f) = self.files.get_mut(file) {
                        f.entry = *finder;
                    }
                    self.find_last(CWD);
                    return CreateResult::Next(CreatePhase::Failure);
                }
            }
        }
    }

    /// Einen neuen Ordnereintrag vergeben und mit Name, Attribut und Zeitstempel füllen. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2643 (Zweig `AFATFS_CREATEFILE_PHASE_CREATE_NEW_FILE`)
    fn create_new(&mut self, file: usize, name: &[u8; 11], finder: &mut EntryPos) -> CreateResult {
        match self.allocate_entry(CWD, finder) {
            Ok((platz, anfang)) => {
                if let Some(f) = self.files.get_mut(file) {
                    f.entry = *finder;
                }
                let attrib = self.files.get(file).map_or(0, |f| f.attrib);
                let entry = format::new_entry(name, attrib, self.stamp);
                let Some(to) = self
                    .data
                    .get_mut(platz)
                    .and_then(|s| s.get_mut(anfang..anfang + 32))
                else {
                    // Läge der Bereich ausserhalb, schriebe C über den Sektor hinaus
                    return CreateResult::Next(CreatePhase::Failure);
                };
                to.copy_from_slice(&entry);
                CreateResult::Next(CreatePhase::Success)
            }
            Err(Wait::Busy) => {
                if let Some(f) = self.files.get_mut(file) {
                    f.entry = *finder;
                }
                CreateResult::Wait
            }
            Err(Wait::Failed) => {
                if let Some(f) = self.files.get_mut(file) {
                    f.entry = *finder;
                }
                CreateResult::Next(CreatePhase::Failure)
            }
        }
    }

    /// Der Abschluss des Öffnens. Bleibt die Datei hier wegen eines wartenden Ordnersektors
    /// oder besetzten freien Bereichs stehen, versucht der nächste Aufruf alles von vorn,
    /// auch `seek(0, Set)`. C: src/main/io/asyncfatfs/asyncfatfs.c:2692
    /// (Zweig `AFATFS_CREATEFILE_PHASE_SUCCESS`)
    fn create_success(&mut self, file: usize) -> CreateResult {
        let Some(f) = self.files.get(file) else {
            return CreateResult::Done;
        };
        // Den Ordnersektor dauerhaft im Zwischenspeicher halten (für fortlaufende Dateien)
        if f.mode & mode::RETAIN_DIRECTORY != 0 {
            let sector = f.entry.sector;
            if self.sector(sector, want::READ | want::RETAIN, 0).is_err() {
                // Noch nicht lesbar; beim nächsten Aufruf von vorn
                return CreateResult::Wait;
            }
        }
        // An den Anfang springen; geht sofort, wie in C
        let _ = self.seek(file, 0, Whence::Set);
        let Some(f) = self.files.get(file) else {
            return CreateResult::Done;
        };
        if f.cluster == 0 {
            // Leere Datei
            if f.mode & mode::CONTIGUOUS != 0 {
                if self.files[FREE].is_busy() {
                    // Der freie Bereich ist besetzt, später erneut versuchen
                    return CreateResult::Wait;
                }
                self.files[FREE].op = Op::Locked;
            }
        } else {
            // Der vorhandene Inhalt ist nicht garantiert fortlaufend
            if let Some(f) = self.files.get_mut(file) {
                f.mode &= !mode::CONTIGUOUS;
            }
            let Some(f) = self.files.get(file) else {
                return CreateResult::Done;
            };
            if f.mode & mode::APPEND != 0 {
                // An das Ende springen; das ersetzt die Create-Operation. Vorher `op`
                // auf None, danach darf es nicht überschrieben werden.
                let size = f.size;
                if let Some(f) = self.files.get_mut(file) {
                    f.op = Op::None;
                }
                let _ = self.seek_forward(file, size, true);
                return CreateResult::Replaced;
            }
            if f.mode == (mode::CREATE | mode::WRITE) {
                // Nur schreiben: die Datei kürzen; das ersetzt die Create-Operation
                if let Some(f) = self.files.get_mut(file) {
                    f.op = Op::None;
                }
                self.truncate(file, true);
                return CreateResult::Replaced;
            }
        }
        // Fertig geöffnet
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::None;
            f.opened = Opened::Yes;
        }
        CreateResult::Done
    }

    /// Wechselt den aktuellen Ordner. `None`: Stammordner. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2973 `afatfs_chdir`
    pub fn chdir(&mut self, folder: Option<usize>) -> bool {
        if self.files[CWD].is_busy() {
            return false;
        }
        match folder {
            Some(n) => {
                let Some(f) = self.files.get(n) else {
                    return false;
                };
                if f.is_busy() {
                    return false;
                }
                // Die ganze Datei kopieren
                self.files[CWD] = *f;
                true
            }
            None => {
                self.files[CWD] = File::EMPTY;
                self.files[CWD].mode = mode::READ | mode::WRITE;
                self.files[CWD].kind = if self.volume.kind == FatKind::Fat16 {
                    Kind::Fat16Root
                } else {
                    Kind::Directory
                };
                self.files[CWD].first = self.volume.root_cluster;
                self.files[CWD].attrib = format::attrib::DIRECTORY;
                // Stammordner haben keinen eigenen Eintrag
                self.files[CWD].entry.sector = 0;
                let _ = self.seek(CWD, 0, Whence::Set);
                true
            }
        }
    }

    /// `true`: angenommen oder nichts zu tun. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2920 `afatfs_fclose`
    pub fn close(&mut self, file: usize) -> bool {
        let Some(f) = self.files.get(file) else {
            return true;
        };
        if f.kind == Kind::None {
            return true;
        }
        if f.is_busy() {
            return false;
        }
        self.update_size(file);
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::Close;
        }
        self.close_continue(file);
        true
    }

    /// Setzt `Op::Close` fort. C: src/main/io/asyncfatfs/asyncfatfs.c:2874
    /// `afatfs_fcloseContinue`
    pub fn close_continue(&mut self, file: usize) {
        /*
         * Ordner führen ihren Eintrag nicht nach, und wer nur gelesen hat, hat ihn auch
         * nicht geändert.
         */
        let needs_save = {
            let Some(f) = self.files.get(file) else {
                return;
            };
            f.kind != Kind::Directory
                && f.kind != Kind::Fat16Root
                && f.mode & (mode::APPEND | mode::WRITE) != 0
        };
        if needs_save && self.save_entry(file, Save::ForClose) != Ok(()) {
            // Später erneut versuchen; `op` bleibt Close
            return;
        }
        let Some(f) = self.files.get(file) else {
            return;
        };
        // Die Reservierung auf den Ordnersektor freigeben
        if f.mode & mode::RETAIN_DIRECTORY != 0 {
            let sector = f.entry.sector;
            if let Some(index) = self.cached(sector) {
                let descriptor = &mut self.cache[index];
                // C: MAX(retainCount - 1, 0)
                descriptor.retain = descriptor.retain.saturating_sub(1);
            }
        }
        // Sperren auf den Sektor am Zeiger freigeben
        self.unlock(file);
        let Some(f) = self.files.get(file) else {
            return;
        };
        // Den exklusiven Zugriff auf den freien Bereich freigeben
        if f.mode & mode::CONTIGUOUS != 0 {
            self.ensure(self.files[FREE].op == Op::Locked);
            self.files[FREE].op = Op::None;
        }
        if let Some(f) = self.files.get_mut(file) {
            f.kind = Kind::None;
            f.op = Op::None;
        }
    }

    /// Stellt das Kürzen der Datei auf 0 Bytes ein. `opening`: am Ende gilt die Datei als
    /// geöffnet (in C der Rückruf von `afatfs_fopen`). C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2542 `afatfs_ftruncate`
    pub fn truncate(&mut self, file: usize, opening: bool) -> bool {
        let Some(f) = self.files.get(file) else {
            return false;
        };
        if f.is_busy() {
            return false;
        }
        let start = f.first;
        let end = if f.mode & mode::CONTIGUOUS != 0 {
            // Fortlaufende Datei: sie endet, wo der freie Bereich beginnt
            self.files[FREE].first
        } else {
            0
        };
        let state = Truncate {
            start,
            current: start,
            end,
            phase: TruncatePhase::UpdateDirectory,
        };
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::Truncate { state, opening };
            // Die Clusterkette fällt sofort aus dem Ordnereintrag heraus
            f.first = 0;
            f.size = 0;
            f.allocated = 0;
        }
        let _ = self.seek(file, 0, Whence::Set);
        true
    }

    /// Ein Durchgang der Kürzungs-Maschine; `op` der Datei bleibt unverändert, darum
    /// schreiben die Aufrufer den Zustand zurück. `mark_deleted`: den Eintrag als gelöscht
    /// speichern. C: src/main/io/asyncfatfs/asyncfatfs.c:2435 `afatfs_ftruncateContinue`
    fn truncate_step(&mut self, file: usize, state: &mut Truncate, mark_deleted: bool) -> Step {
        loop {
            match state.phase {
                TruncatePhase::UpdateDirectory => {
                    let save = if mark_deleted {
                        Save::Deleted
                    } else {
                        Save::Normal
                    };
                    match self.save_entry(file, save) {
                        Ok(()) => {
                            // C-FIX(F-111): war die Datei leer, bleibt die FAT unverändert
                            if state.start == 0 {
                                state.phase = TruncatePhase::Success;
                            } else if state.end != 0 {
                                state.phase = TruncatePhase::EraseContiguous;
                            } else {
                                state.phase = TruncatePhase::EraseChain;
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
                TruncatePhase::EraseContiguous => {
                    // Die Cluster als offene Kette zurück in den freien Bereich legen
                    match self.fill(Fill::Open, &mut state.current, state.end) {
                        Ok(()) => state.phase = TruncatePhase::PrependToFree,
                        Err(e) => return Err(e),
                    }
                }
                TruncatePhase::PrependToFree => {
                    /* Note, it's okay to run this code several times */
                    let old_free_start = self.files[FREE].first;
                    self.files[FREE].first = state.start;
                    let grow = old_free_start
                        .wrapping_sub(state.start)
                        .wrapping_mul(self.volume.cluster_bytes());
                    self.files[FREE].size = self.files[FREE].size.wrapping_add(grow);
                    self.files[FREE].allocated = self.files[FREE].allocated.wrapping_add(grow);
                    match self.save_entry(FREE, Save::Normal) {
                        Ok(()) => state.phase = TruncatePhase::Success,
                        Err(e) => return Err(e),
                    }
                }
                TruncatePhase::EraseChain => {
                    while !self.volume.is_end(state.current) {
                        // C kehrt hier sofort zurück, ohne `op` aufzuräumen
                        let next = self.next_cluster(state.current)?;
                        // Wie oben: sofort zurück, `op` bleibt stehen
                        self.set_next(state.current, 0)?;
                        state.current = next;
                        // Suchen nach freien Clustern sollen von diesem freien Cluster wissen
                        self.last_allocated =
                            self.last_allocated.min(state.current.wrapping_sub(1));
                    }
                    state.phase = TruncatePhase::Success;
                }
                TruncatePhase::Success => return Ok(()),
            }
        }
    }

    /// Setzt `Op::Truncate` fort. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2435 `afatfs_ftruncateContinue(file, false)`
    pub fn truncate_continue(&mut self, file: usize) -> Step {
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        let Op::Truncate { mut state, opening } = f.op else {
            // C ruft diese Funktion nur bei `AFATFS_FILE_OPERATION_TRUNCATE` auf
            return Err(Wait::Failed);
        };
        let step = self.truncate_step(file, &mut state, false);
        let Some(f) = self.files.get_mut(file) else {
            return Err(Wait::Failed);
        };
        match step {
            Err(Wait::Busy) => {
                f.op = Op::Truncate { state, opening };
            }
            Err(Wait::Failed) => {
                /* C räumt `op` unten auf, ausser die Kette konnte nicht gelesen oder
                 * geschrieben werden; dort kehrt C sofort zurück und lässt `op` stehen. */
                if state.phase == TruncatePhase::EraseChain {
                    f.op = Op::Truncate { state, opening };
                } else {
                    f.op = Op::None;
                }
            }
            Ok(()) => {
                f.op = Op::None;
                // Statt des Rückrufs: war `opening` gesetzt, gilt die Datei jetzt als geöffnet
                if opening {
                    f.opened = Opened::Yes;
                }
            }
        }
        step
    }

    /// Löscht und schliesst die Datei. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2789 `afatfs_funlink`
    pub fn unlink(&mut self, file: usize) -> bool {
        let Some(f) = self.files.get(file) else {
            return true;
        };
        if f.kind == Kind::None {
            return true;
        }
        /*
         * Intern ein unlink als ftruncate(), Eintrag als gelöscht markieren, dann fclose().
         */
        if !self.truncate(file, false) {
            return false;
        }
        /*
         * Die Unlink-Operation hat ihr eigenes callback-Feld, damit die Kürzung nicht
         * vorzeitig zurückruft; hier steht stattdessen der Zustand in `Op::Unlink`.
         */
        let Some(f) = self.files.get(file) else {
            return true;
        };
        let Op::Truncate { state, .. } = f.op else {
            return true;
        };
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::Unlink(state);
        }
        true
    }

    /// Setzt `Op::Unlink` fort. C: src/main/io/asyncfatfs/asyncfatfs.c:2773
    /// `afatfs_funlinkContinue`
    pub fn unlink_continue(&mut self, file: usize) {
        let Some(f) = self.files.get(file) else {
            return;
        };
        let Op::Unlink(mut state) = f.op else {
            // C ruft diese Funktion nur bei `AFATFS_FILE_OPERATION_UNLINK` auf
            return;
        };
        let step = self.truncate_step(file, &mut state, true);
        match step {
            Err(Wait::Busy) => {
                if let Some(f) = self.files.get_mut(file) {
                    f.op = Op::Unlink(state);
                }
            }
            Err(Wait::Failed) => {
                /* In C ist die Operation UNLINK, nicht TRUNCATE; die Kürzungs-Maschine
                 * räumt sie darum nie auf, auch nicht bei einem Fehler. */
                if let Some(f) = self.files.get_mut(file) {
                    f.op = Op::Unlink(state);
                }
            }
            Ok(()) => {
                // Die Kürzung ist fertig, jetzt den Griff schliessen
                if let Some(f) = self.files.get_mut(file) {
                    f.op = Op::None;
                }
                self.close(file);
            }
        }
    }
}
