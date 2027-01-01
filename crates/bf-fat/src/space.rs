// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Platz für eine Datei schaffen und ihren Ordnereintrag nachführen: einen einzelnen Cluster
//! an die Kette hängen oder, bei fortlaufenden Dateien, einen ganzen Supercluster aus dem
//! freien Bereich `FREESPAC.E` nehmen. Wie überall hier wartet kein Aufruf: Was nicht sofort
//! geht, läuft mit dem nächsten Aufruf über [`Fs::append_continue`] weiter.

use crate::format;
use crate::table::{Fill, Search};
use crate::{
    mode, want, AppendCluster, AppendPhase, AppendSuper, Card, Fs, Kind, Op, Step, SuperPhase,
    Wait, FREE,
};

/// C: `FAT_DELETED_FILE_MARKER`, fat_standard.h:51
const DELETED_MARKER: u8 = 0xE5;

/// Wie ein Ordnereintrag gespeichert wird. C: `afatfsSaveDirectoryEntryMode_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Save {
    /// Belegter Platz statt der tatsächlichen Länge, damit bei Stromausfall das Ende lesbar bleibt
    Normal,
    /// Die tatsächliche Länge, beim Schliessen
    ForClose,
    /// Eintrag als gelöscht markieren, danach wie `ForClose`
    Deleted,
}

impl<C: Card> Fs<C> {
    /// Bringt die Länge auf den Stand des Zeigers. C: src/main/io/asyncfatfs/asyncfatfs.c:1198
    /// `afatfs_fileUpdateFilesize`
    pub fn update_size(&mut self, file: usize) {
        let Some(f) = self.files.get_mut(file) else {
            return;
        };
        f.size = f.size.max(f.cursor);
    }

    /// Gibt den zum Schreiben gesperrten und den zum Lesen gehaltenen Platz im Zwischenspeicher
    /// frei. C: src/main/io/asyncfatfs/asyncfatfs.c:1203 `afatfs_fileUnlockCacheSector`
    pub fn unlock(&mut self, file: usize) {
        let Some(f) = self.files.get_mut(file) else {
            return;
        };
        if let Some(index) = f.locked.take() {
            if let Some(descriptor) = self.cache.get_mut(usize::from(index)) {
                descriptor.locked = false;
            }
        }
        if let Some(index) = f.retained.take() {
            if let Some(descriptor) = self.cache.get_mut(usize::from(index)) {
                // C: MAX(retainCount - 1, 0), das Bitfeld läuft nicht unter 0
                descriptor.retain = descriptor.retain.saturating_sub(1);
            }
        }
    }

    /// Der nächste Cluster der Datei; bei einer fortlaufenden Datei 0, sobald der freie Bereich
    /// beginnt. C: src/main/io/asyncfatfs/asyncfatfs.c:1339 `afatfs_fileGetNextCluster`
    pub fn next_of(&mut self, file: usize, cluster: u32) -> Step<u32> {
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        if f.mode & mode::CONTIGUOUS != 0 {
            let free_start = self.files[FREE].first;
            let next = cluster.wrapping_add(1);
            // C: afatfs_assert(currentCluster + 1 <= freeFileStart), die Rückgabe wird dort
            // ignoriert, die Folgen (Fehler, Zustand) bleiben.
            self.ensure(next <= free_start);
            // Liegt der nächste Cluster schon im freien Bereich, ist die Datei zu Ende
            Ok(if next == free_start { 0 } else { next })
        } else {
            self.next_cluster(cluster)
        }
    }

    /// Sektor auf der Karte, auf dem der Zeiger steht. C: src/main/io/asyncfatfs/asyncfatfs.c:909
    /// `afatfs_fileGetCursorPhysicalSector`
    pub fn cursor_sector(&self, file: usize) -> u32 {
        let Some(f) = self.files.get(file) else {
            return 0;
        };
        if f.kind == Kind::Fat16Root {
            // Der Stammordner bei FAT16 liegt ausserhalb der Cluster, direkt hinter den FATs
            self.volume.root_start().wrapping_add(f.cursor / 512)
        } else {
            let in_cluster = self.volume.sector_in_cluster(f.cursor);
            self.volume.cluster_sector(f.cluster, in_cluster)
        }
    }

    /// Sektor innerhalb des Clusters, auf dem der Zeiger steht. C: `sector` aus
    /// src/main/io/asyncfatfs/asyncfatfs.c:922 `afatfs_fileGetCursorClusterAndSector`
    pub fn cursor_place(&self, file: usize) -> u32 {
        let Some(f) = self.files.get(file) else {
            return 0;
        };
        if f.kind == Kind::Fat16Root {
            f.cursor / 512
        } else {
            self.volume.sector_in_cluster(f.cursor)
        }
    }

    /// Steht der Zeiger am Ende des belegten Platzes? C: src/main/io/asyncfatfs/asyncfatfs.c:1827
    /// `afatfs_isEndOfAllocatedFile`
    pub fn at_end(&self, file: usize) -> bool {
        let Some(f) = self.files.get(file) else {
            // Wie eine Datei ohne Cluster: nichts belegt, also am Ende
            return true;
        };
        if f.kind == Kind::Fat16Root {
            f.cursor >= 512u32.wrapping_mul(self.volume.root_sectors)
        } else {
            f.cluster == 0 || self.volume.is_end(f.cluster)
        }
    }

    /// Schreibt Länge und ersten Cluster in den Ordnereintrag der Datei, beim Löschen auch das
    /// erste Byte des Namens. C: src/main/io/asyncfatfs/asyncfatfs.c:1479 `afatfs_saveDirectoryEntry`
    pub fn save_entry(&mut self, file: usize, save: Save) -> Step {
        let Some(f) = self.files.get(file).copied() else {
            return Err(Wait::Failed);
        };
        if f.entry.sector == 0 {
            // Stammordner haben keinen eigenen Eintrag
            return Ok(());
        }
        let slot = self.sector(f.entry.sector, want::READ | want::WRITE, 0)?;
        // C: afatfs_assert(file->directoryEntryPos.entryIndex >= 0)
        if !self.ensure(f.entry.index >= 0) {
            return Err(Wait::Failed);
        }
        let at = f.entry.index as usize * 32;
        let Some(entry) = self.data[slot].get_mut(at..at + 32) else {
            // C schreibt hier über den Sektor hinaus (undefiniert); das wird nicht nachgebaut
            return Err(Wait::Failed);
        };
        match save {
            Save::Normal => {
                // Die Länge wird übertrieben, damit bei Stromausfall das Ende lesbar bleibt und
                // der Eintrag beim Schreiben nicht zu oft aktualisiert werden muss
                format::set_size(entry, f.allocated);
            }
            Save::Deleted => {
                if let Some(name) = entry.first_mut() {
                    *name = DELETED_MARKER;
                }
                format::set_size(entry, f.size);
            }
            Save::ForClose => {
                // Beim Schliessen kommt die tatsächliche Länge in den Eintrag
                format::set_size(entry, f.size);
            }
        }
        // Ordner speichern ihre Länge nicht im Eintrag
        if f.kind == Kind::Directory {
            format::set_size(entry, 0);
        }
        format::set_first_cluster(entry, f.first);
        Ok(())
    }

    /// Anfangszustand für das Anhängen eines einzelnen Clusters. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1629 `afatfs_appendRegularFreeClusterInitOperationState`
    pub fn new_append(&self, previous: u32) -> AppendCluster {
        AppendCluster {
            previous,
            search: self.last_allocated,
            // C: PHASE_INITIAL und PHASE_FIND_FREESPACE haben beide den Wert 0
            phase: AppendPhase::FindFreeSpace,
        }
    }

    /// Ein Durchgang des Anhängens eines einzelnen Clusters; `op` der Datei bleibt unverändert,
    /// darum ruft [`Fs::append_continue`] diese Funktion und schreibt den Zustand zurück. Auch
    /// für neue Ordner (T-1650). C: src/main/io/asyncfatfs/asyncfatfs.c:1545
    /// `afatfs_appendRegularFreeClusterContinue`
    pub fn append_step(&mut self, file: usize, state: &mut AppendCluster) -> Step {
        if self.files.get(file).is_none() {
            return Err(Wait::Failed);
        }
        loop {
            match state.phase {
                AppendPhase::FindFreeSpace => {
                    match self.find_cluster(Search::Free, &mut state.search, self.volume.end()) {
                        Ok(true) => {
                            self.last_allocated = state.search;
                            let Some(f) = self.files.get_mut(file) else {
                                return Err(Wait::Failed);
                            };
                            // Der Cluster steht schon zum Schreiben bereit, bevor die FAT
                            // nachgeführt ist
                            f.cluster = state.search;
                            f.allocated = f.allocated.wrapping_add(self.volume.cluster_bytes());
                            if state.previous == 0 {
                                // Neuer erster Cluster der Datei
                                f.first = state.search;
                            }
                            state.phase = AppendPhase::Terminate;
                        }
                        // Nichts gefunden oder fataler Fehler: die Phase Failure meldet es
                        Ok(false) | Err(Wait::Failed) => {
                            state.phase = AppendPhase::Failure;
                        }
                        Err(Wait::Busy) => return Err(Wait::Busy),
                    }
                }
                AppendPhase::Terminate => {
                    // Den neuen Cluster als Ende der Kette eintragen
                    match self.set_next(state.search, 0xFFFF_FFFF) {
                        Ok(()) => {
                            state.phase = if state.previous != 0 {
                                AppendPhase::Link
                            } else {
                                AppendPhase::UpdateDirectory
                            };
                        }
                        // C: Schlägt ein Eintrag in der FAT fehl, bleibt die Phase stehen und
                        // der Rückgabewert ist «in Bearbeitung»
                        Err(_) => return Err(Wait::Busy),
                    }
                }
                AppendPhase::Link => {
                    // Den neuen Cluster an die bisherige Kette hängen
                    match self.set_next(state.previous, state.search) {
                        Ok(()) => state.phase = AppendPhase::UpdateDirectory,
                        Err(_) => return Err(Wait::Busy),
                    }
                }
                AppendPhase::UpdateDirectory => match self.save_entry(file, Save::Normal) {
                    Ok(()) => state.phase = AppendPhase::Complete,
                    Err(_) => return Err(Wait::Busy),
                },
                AppendPhase::Complete => return Ok(()),
                AppendPhase::Failure => {
                    self.full = true;
                    return Err(Wait::Failed);
                }
            }
        }
    }

    /// Ein Durchgang des Anhängens eines Superclusters an eine fortlaufende Datei. Jeder
    /// Fehlschlag wird gemeldet, im Gegensatz zu [`Fs::append_step`]. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1687 `afatfs_appendSuperclusterContinue`
    fn super_step(&mut self, file: usize, state: &mut AppendSuper) -> Step {
        loop {
            match state.phase {
                SuperPhase::Init => {
                    let entries = self.volume.entries_per_sector();
                    let super_bytes = self.volume.super_bytes();
                    // Die Datei nimmt den ersten Supercluster des freien Bereichs und kann
                    // schon dorthin schreiben, bevor FAT und Ordner nachgeführt sind
                    let stolen = self.files[FREE].first;
                    let Some(f) = self.files.get_mut(file) else {
                        return Err(Wait::Failed);
                    };
                    f.cluster = stolen;
                    f.allocated = f.allocated.wrapping_add(super_bytes);
                    // Den ersten Supercluster aus dem freien Bereich entfernen. Wird er dabei
                    // leer, bleibt sein erster Cluster trotzdem stehen, damit `next_of` das
                    // Ende einer fortlaufenden Datei erkennt (C: Kommentar ebenda).
                    let free = &mut self.files[FREE];
                    free.first = free.first.wrapping_add(entries);
                    free.size = free.size.wrapping_sub(super_bytes);
                    free.allocated = free.allocated.wrapping_sub(super_bytes);
                    state.start = stolen;
                    state.end = stolen.wrapping_add(entries);
                    if state.previous == 0 {
                        // Neuer erster Cluster der Datei, der Ordnereintrag wird nachgeführt
                        let Some(f) = self.files.get_mut(file) else {
                            return Err(Wait::Failed);
                        };
                        f.first = stolen;
                    } else {
                        // Der bisher letzte Supercluster soll nicht mehr enden, seine
                        // FAT-Einträge werden mitgeschrieben
                        state.start = state.start.wrapping_sub(entries);
                    }
                    state.phase = SuperPhase::UpdateFreeDirectory;
                }
                SuperPhase::UpdateFreeDirectory => {
                    // Zuerst den Eintrag des freien Bereichs ändern, damit sich die Dateien
                    // nicht kreuzverlinken (C: Kommentar ebenda)
                    match self.save_entry(FREE, Save::Normal) {
                        Ok(()) => state.phase = SuperPhase::UpdateFat,
                        Err(e) => return Err(e),
                    }
                }
                SuperPhase::UpdateFat => {
                    // Die Cluster fortlaufend verketten und am Ende eine Ende-Kennung setzen
                    match self.fill(Fill::Terminated, &mut state.start, state.end) {
                        Ok(()) => state.phase = SuperPhase::UpdateDirectory,
                        Err(e) => return Err(e),
                    }
                }
                SuperPhase::UpdateDirectory => {
                    // Länge und ersten Cluster im Ordnereintrag der Datei nachführen
                    return self.save_entry(file, Save::Normal);
                }
            }
        }
    }

    /// Setzt `Op::AppendCluster` oder `Op::AppendSuper` der Datei fort und räumt `op` am Ende
    /// auf. C: die passenden Zweige von src/main/io/asyncfatfs/asyncfatfs.c:3247
    /// `afatfs_fileOperationContinue`
    pub fn append_continue(&mut self, file: usize) -> Step {
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        match f.op {
            Op::AppendCluster(state) => {
                let mut state = state;
                let step = self.append_step(file, &mut state);
                self.finish_append(file, Op::AppendCluster(state), step)
            }
            Op::AppendSuper(state) => {
                let mut state = state;
                let step = self.super_step(file, &mut state);
                self.finish_append(file, Op::AppendSuper(state), step)
            }
            // Andere Operationen haben eigene Fortsetzungen (T-1648, T-1650, T-1652); C ruft
            // dort in `afatfs_fileOperationContinue` die jeweilige Funktion.
            _ => Err(Wait::Failed),
        }
    }

    /// Schreibt bei `Busy` den neuen Zustand als `op` zurück, sonst räumt `op` auf. Nur `op`
    /// wird angefasst, denn der Schritt hat inzwischen andere Felder der Datei geändert.
    /// C: Schluss von `afatfs_appendRegularFreeClusterContinue` und
    /// `afatfs_appendSuperclusterContinue`
    fn finish_append(&mut self, file: usize, op: Op, step: Step) -> Step {
        let Some(f) = self.files.get_mut(file) else {
            return Err(Wait::Failed);
        };
        f.op = match step {
            Err(Wait::Busy) => op,
            _ => Op::None,
        };
        step
    }

    /// Hängt einen freien Cluster an die Datei, bei fortlaufenden Dateien einen ganzen
    /// Supercluster aus dem freien Bereich. C: src/main/io/asyncfatfs/asyncfatfs.c:1806
    /// `afatfs_appendFreeCluster`
    pub fn append(&mut self, file: usize) -> Step {
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        if f.mode & mode::CONTIGUOUS != 0 {
            self.append_super(file)
        } else {
            self.append_regular(file)
        }
    }

    /// Stellt das Anhängen eines einzelnen Clusters ein. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1650 `afatfs_appendRegularFreeCluster`
    fn append_regular(&mut self, file: usize) -> Step {
        let Some(f) = self.files.get(file).copied() else {
            return Err(Wait::Failed);
        };
        if matches!(f.op, Op::AppendCluster(_)) {
            return Err(Wait::Busy);
        }
        if self.full || f.is_busy() {
            return Err(Wait::Failed);
        }
        let state = self.new_append(f.previous);
        let Some(f) = self.files.get_mut(file) else {
            return Err(Wait::Failed);
        };
        f.op = Op::AppendCluster(state);
        self.append_continue(file)
    }

    /// Stellt das Anhängen eines Superclusters ein. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1775 `afatfs_appendSupercluster`
    fn append_super(&mut self, file: usize) -> Step {
        let super_bytes = self.volume.super_bytes();
        let Some(f) = self.files.get(file).copied() else {
            return Err(Wait::Failed);
        };
        if matches!(f.op, Op::AppendSuper(_)) {
            return Err(Wait::Busy);
        }
        if self.files[FREE].size < super_bytes {
            self.full = true;
        }
        if self.full || f.is_busy() {
            return Err(Wait::Failed);
        }
        // `start` und `end` setzt erst die Phase Init, bevor sie gelesen werden
        let state = AppendSuper {
            previous: f.previous,
            start: 0,
            end: 0,
            phase: SuperPhase::Init,
        };
        let Some(f) = self.files.get_mut(file) else {
            return Err(Wait::Failed);
        };
        f.op = Op::AppendSuper(state);
        self.append_continue(file)
    }
}
