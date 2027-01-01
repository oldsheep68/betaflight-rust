// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Ordner durchsuchen und verlängern: die Einträge der Reihe nach liefern ([`Fs::find_next`]),
//! einen freien Platz für einen neuen Eintrag finden ([`Fs::allocate_entry`]) und den Ordner um
//! einen Cluster verlängern ([`Fs::extend`]). Wie überall hier wartet kein Aufruf: Was nicht
//! sofort geht, läuft als Operation an der Datei weiter, die der Aufrufer mit
//! [`Fs::extend_continue`] fortsetzt.

use crate::cursor::Whence;
use crate::format;
use crate::{want, Card, EntryPos, Extend, ExtendPhase, Fs, Kind, Op, Step, Wait, BLOCK};

impl<C: Card> Fs<C> {
    /// Stellt den Finder auf den Anfang des Ordners, so dass der erste Aufruf von
    /// [`Fs::find_next`] den ersten Eintrag liefert. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2234 `afatfs_findFirst`
    pub fn find_first(&mut self, folder: usize, finder: &mut EntryPos) {
        // C ignoriert den Rückgabewert von afatfs_fseek; der Sprung auf 0 geht immer sofort
        let _ = self.seek(folder, 0, Whence::Set);
        finder.index = -1;
    }

    /// Rückt den Finder um einen Eintrag vor. `Ok(Some((platz, anfang)))`: der Eintrag steht in
    /// `data[platz][anfang..anfang + 32]`; `Ok(None)`: Ende des Ordners. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2188 `afatfs_findNext`
    pub fn find_next(
        &mut self,
        folder: usize,
        finder: &mut EntryPos,
    ) -> Step<Option<(usize, usize)>> {
        if finder.index == format::ENTRIES - 1 {
            // Letzter Eintrag des Sektors: um einen Sektor springen und dort beim ersten
            // Eintrag weitermachen
            if self.seek_atomic(folder, BLOCK as i32) {
                finder.index = -1;
            } else {
                return Err(Wait::Busy);
            }
        }
        if let Some(platz) = self.retain_for_read(folder) {
            finder.index = finder.index.wrapping_add(1);
            // C rechnet `sector + entryIndex`; liegt der Index ausserhalb des Sektors, läse C
            // über den Sektor hinaus (undefiniert), hier bricht die Suche mit Fehler ab
            let anfang = i32::from(finder.index).wrapping_mul(32);
            if anfang < 0 || anfang + 32 > BLOCK as i32 {
                return Err(Wait::Failed);
            }
            finder.sector = self.cursor_sector(folder);
            Ok(Some((platz, anfang as usize)))
        } else if self.at_end(folder) {
            Ok(None)
        } else {
            Err(Wait::Busy)
        }
    }

    /// Gibt die Suche frei; mehrfacher Aufruf schadet nicht. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2225 `afatfs_findLast`
    pub fn find_last(&mut self, folder: usize) {
        self.unlock(folder);
    }

    /// Stellt das Verlängern des Ordners um einen Cluster ein und führt den ersten Schritt aus.
    /// `parent` ist der Cluster des übergeordneten Ordners, 0 für den Stammordner (in C ein
    /// NULL-Zeiger). Der Zeiger muss am Ende des Ordners stehen. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2341 `afatfs_extendSubdirectory`
    pub fn extend(&mut self, folder: usize, parent: u32) -> Step {
        let Some(f) = self.files.get(folder) else {
            return Err(Wait::Failed);
        };
        // FAT16-Stammordner können nicht verlängert werden, eine laufende Operation auch nicht
        if f.kind == Kind::Fat16Root || f.is_busy() {
            return Err(Wait::Failed);
        }
        let state = Extend {
            append: self.new_append(f.previous),
            phase: ExtendPhase::AddCluster,
            parent,
        };
        let Some(f) = self.files.get_mut(folder) else {
            return Err(Wait::Failed);
        };
        f.op = Op::Extend(state);
        self.extend_continue(folder)
    }

    /// Setzt `Op::Extend` fort und räumt `op` auf, sobald die Verlängerung fertig ist. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2240 `afatfs_extendSubdirectoryContinue`
    pub fn extend_continue(&mut self, folder: usize) -> Step {
        let Some(f) = self.files.get(folder) else {
            return Err(Wait::Failed);
        };
        let Op::Extend(mut state) = f.op else {
            // C ruft diese Funktion nur bei AFATFS_FILE_OPERATION_EXTEND_SUBDIRECTORY auf
            return Err(Wait::Failed);
        };
        let step = self.extend_step(folder, &mut state);
        /* Wie in T-1646 wird der Zustand herauskopiert und bei Busy zurückgeschrieben. Schlägt
         * `sector` mitten im Schreiben mit Failed fehl, liefert C Failed, ohne `op` zu ändern;
         * erreicht die Maschine Erfolg oder Fehler, räumt C `op` auf.
         */
        let Some(f) = self.files.get_mut(folder) else {
            return Err(Wait::Failed);
        };
        f.op = match (step, state.phase) {
            (Err(Wait::Busy), _) => Op::Extend(state),
            (Err(Wait::Failed), ExtendPhase::WriteSectors) => Op::Extend(state),
            _ => Op::None,
        };
        step
    }

    /// Ein Durchgang der Verlängerungs-Maschine; `op` der Datei bleibt unverändert, darum
    /// schreibt [`Fs::extend_continue`] den Zustand zurück. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2240 `afatfs_extendSubdirectoryContinue`
    fn extend_step(&mut self, folder: usize, state: &mut Extend) -> Step {
        loop {
            match state.phase {
                ExtendPhase::AddCluster => {
                    // Den Cluster anhängen; der Zustand liegt in C am Anfang von
                    // extendSubdirectory, hier im Feld `append`
                    match self.append_step(folder, &mut state.append) {
                        Ok(()) => state.phase = ExtendPhase::WriteSectors,
                        Err(Wait::Failed) => state.phase = ExtendPhase::Failure,
                        Err(Wait::Busy) => return Err(Wait::Busy),
                    }
                }
                ExtendPhase::WriteSectors => {
                    // Den neuen Cluster sektorweise mit Nullen füllen. Bleibt die Arbeit in der
                    // Mitte stehen, macht der nächste Aufruf beim Zeiger weiter, darum werden
                    // Sektor im Cluster und physischer Sektor bei jedem Eintritt neu bestimmt
                    let mut sector_in_cluster = self.cursor_place(folder);
                    let mut physical = self.cursor_sector(folder);
                    loop {
                        // C liefert den Status, ohne `op` zu ändern
                        let slot = self.sector(physical, want::WRITE, 0)?;
                        self.data[slot] = [0; BLOCK];
                        // Im ersten Sektor eines Ordners mit eigenem Eintrag stehen "." und "..";
                        // sie haben nur Name, Attribut und Cluster
                        let (eigen, null, first) = match self.files.get(folder) {
                            Some(f) => (f.entry.sector != 0, f.cursor == 0, f.first),
                            None => return Err(Wait::Failed),
                        };
                        if eigen && null {
                            let sector = &mut self.data[slot];
                            let dot = &mut sector[0..32];
                            dot[..11].fill(b' ');
                            dot[0] = b'.';
                            format::set_first_cluster(dot, first);
                            dot[11] = format::attrib::DIRECTORY;
                            let dotdot = &mut sector[32..64];
                            dotdot[..11].fill(b' ');
                            dotdot[0] = b'.';
                            dotdot[1] = b'.';
                            format::set_first_cluster(dotdot, state.parent);
                            dotdot[11] = format::attrib::DIRECTORY;
                        }
                        if sector_in_cluster < self.volume.sectors_per_cluster.wrapping_sub(1) {
                            // Nächster Sektor; C prüft den Sprung mit afatfs_assert ab und
                            // macht trotz eines Fehlschlags weiter
                            let ok = self.seek_atomic(folder, BLOCK as i32);
                            self.ensure(ok);
                            sector_in_cluster = sector_in_cluster.wrapping_add(1);
                            physical = physical.wrapping_add(1);
                        } else {
                            break;
                        }
                    }
                    // Zurück an den Anfang des Clusters springen
                    let back = (BLOCK as i32)
                        .wrapping_mul((self.volume.sectors_per_cluster as i32).wrapping_sub(1))
                        .wrapping_neg();
                    let ok = self.seek_atomic(folder, back);
                    self.ensure(ok);
                    state.phase = ExtendPhase::Success;
                }
                ExtendPhase::Success => {
                    // Der Rückruf ist in C immer NULL und entfällt
                    return Ok(());
                }
                ExtendPhase::Failure => return Err(Wait::Failed),
            }
        }
    }

    /// Sucht einen freien Platz für einen neuen Eintrag, markiert ihn als geändert und gibt ihn
    /// frei. Vor dem ersten Aufruf [`Fs::find_first`] aufrufen. `Ok((platz, anfang))`: der
    /// Eintrag steht in `data[platz][anfang..anfang + 32]`. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2380 `afatfs_allocateDirectoryEntry`
    pub fn allocate_entry(&mut self, folder: usize, finder: &mut EntryPos) -> Step<(usize, usize)> {
        let Some(f) = self.files.get(folder) else {
            return Err(Wait::Failed);
        };
        if f.is_busy() {
            return Err(Wait::Busy);
        }
        loop {
            let (platz, anfang) = match self.find_next(folder, finder) {
                Ok(Some(pos)) => pos,
                Ok(None) => {
                    // Am Ende des Ordners: um einen Cluster verlängern (in C mit NULL als
                    // übergeordneter Ordner) und dort weitersuchen
                    match self.extend(folder, 0) {
                        Ok(()) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            };
            let frei = match self
                .data
                .get(platz)
                .and_then(|s| s.get(anfang..anfang + 32))
            {
                Some(entry) => format::is_deleted(entry) || format::is_terminator(entry),
                // Läge der Bereich ausserhalb, läse C über den Sektor hinaus (undefiniert)
                None => return Err(Wait::Failed),
            };
            if frei {
                self.mark_dirty(platz);
                // C gibt den Sektor danach mit afatfs_findLast wieder frei
                self.find_last(folder);
                return Ok((platz, anfang));
            }
        }
    }
}
