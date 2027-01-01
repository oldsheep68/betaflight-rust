// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Ketten in der FAT: den nächsten Cluster lesen und setzen, nach freien und belegten Clustern
//! suchen und ganze Ketten auf einmal schreiben. Kein Aufruf wartet: Was nicht sofort geht,
//! läuft mit dem nächsten Aufruf weiter, `cluster` und `start` behalten dabei den erreichten Stand.

use crate::format::{self, FatKind};
use crate::{want, Card, Fs, Step, Wait, FREE};

/// Wonach die Suche sucht. C: `afatfsClusterSearchCondition_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    /// Freier Cluster am Anfang eines FAT-Sektors. C: `CLUSTER_SEARCH_FREE_AT_BEGINNING_OF_FAT_SECTOR`
    FreeAtSectorStart,
    /// Freier Cluster. C: `CLUSTER_SEARCH_FREE`
    Free,
    /// Belegter Cluster. C: `CLUSTER_SEARCH_OCCUPIED`
    Occupied,
}

/// Womit `fill` die Einträge schreibt. C: `afatfsFATPattern_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Kette ohne Ende. C: `AFATFS_FAT_PATTERN_UNTERMINATED_CHAIN`
    Open,
    /// Kette mit Ende-Kennung im letzten Eintrag. C: `AFATFS_FAT_PATTERN_TERMINATED_CHAIN`
    Terminated,
    /// Einträge als frei markieren. C: `AFATFS_FAT_PATTERN_FREE`
    Free,
}

impl<C: Card> Fs<C> {
    /// Der nächste Cluster der Kette. C: src/main/io/asyncfatfs/asyncfatfs.c:1140 `afatfs_FATGetNextCluster(0, …)`
    pub fn next_cluster(&mut self, cluster: u32) -> Step<u32> {
        let (fat_sector, entry_index) = self.volume.fat_position(cluster);
        let physical = self.volume.fat_sector(fat_sector);
        let slot = self.sector(physical, want::READ, 0)?;
        Ok(self.volume.entry(&self.data[slot], entry_index))
    }

    /// Setzt den Nachfolger eines Clusters. C: src/main/io/asyncfatfs/asyncfatfs.c:1168 `afatfs_FATSetNextCluster`
    pub fn set_next(&mut self, cluster: u32, next: u32) -> Step {
        let (fat_sector, entry_index) = self.volume.fat_position(cluster);
        let physical = self.volume.fat_sector(fat_sector);
        let slot = self.sector(physical, want::READ | want::WRITE, 0)?;
        self.volume
            .set_entry(&mut self.data[slot], entry_index, next);
        Ok(())
    }

    /// Sucht ab `cluster` (einschließlich) den ersten Cluster, der zu `search` passt, vor `limit`.
    /// `Ok(true)`: gefunden, `Ok(false)`: nichts vor `limit`, `cluster` ist dann `limit`.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:1214 `afatfs_findClusterWithCondition`,
    /// `AFATFS_FIND_CLUSTER_FATAL` ist `Err(Wait::Failed)`
    pub fn find_cluster(&mut self, search: Search, cluster: &mut u32, limit: u32) -> Step<bool> {
        let entries = self.volume.entries_per_sector();
        let looking_for_free = matches!(search, Search::FreeAtSectorStart | Search::Free);
        let jump = match search {
            Search::FreeAtSectorStart => entries,
            Search::Free | Search::Occupied => 1,
        };
        // Stelle in der FAT, ab der gesucht wird
        let (mut fat_sector, mut entry_index) = self.volume.fat_position(*cluster);
        if search == Search::FreeAtSectorStart && !self.ensure(entry_index == 0) {
            // C: afatfs_assert(fatSectorEntryIndex == 0), der Aufruf muss sektorbündig beginnen
            return Err(Wait::Failed);
        }

        while *cluster < limit {
            // Im freien Bereich gibt es keine freien Cluster, ihn überspringen
            let (free_first, free_size) = (self.files[FREE].first, self.files[FREE].size);
            if free_size > 0 && *cluster == free_first {
                let bytes = self.volume.cluster_bytes();
                let skip = free_size
                    .wrapping_add(bytes)
                    .wrapping_sub(1)
                    .checked_div(bytes)
                    .unwrap_or(0);
                *cluster = cluster.wrapping_add(skip);
                // Ausrichtung erhalten
                *cluster = format::round_up(*cluster, jump);
                // C-FIX(F-112): Nach dem Überspringen Sektor und Eintrag neu aus `cluster` berechnen
                let position = self.volume.fat_position(*cluster);
                fat_sector = position.0;
                entry_index = position.1;
                continue;
            }

            let physical = self.volume.fat_sector(fat_sector);
            // `Busy` ist C `AFATFS_OPERATION_IN_PROGRESS`, `Failed` `AFATFS_OPERATION_FAILURE`
            // (dort `AFATFS_FIND_CLUSTER_FATAL`)
            let slot = self.sector(physical, want::READ | want::DISCARDABLE, 0)?;

            loop {
                let number = match self.volume.kind {
                    FatKind::Fat16 | FatKind::Fat32 => {
                        self.volume.entry(&self.data[slot], entry_index)
                    }
                    // C: default im Switch über den Dateisystemtyp
                    _ => return Err(Wait::Failed),
                };
                if (number == 0) == looking_for_free {
                    // Der letzte FAT-Sektor kann weniger Einträge haben, darum den Cluster
                    // hier gegen das Limit prüfen, bevor ein Erfolg gemeldet wird
                    if *cluster < limit {
                        return Ok(true);
                    }
                    *cluster = limit;
                    return Ok(false);
                }
                *cluster = cluster.wrapping_add(jump);
                entry_index = entry_index.wrapping_add(jump);
                if entry_index >= entries {
                    break;
                }
            }
            // Nächster FAT-Sektor
            fat_sector = fat_sector.wrapping_add(1);
            entry_index = 0;
        }

        // Alle Cluster vor dem Limit angesehen, keiner passte
        *cluster = limit;
        Ok(false)
    }

    /// Schreibt die Einträge von `start` bis `end` (exklusive) mit dem Muster `fill`.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:1378 `afatfs_FATFillWithPattern`
    pub fn fill(&mut self, fill: Fill, start: &mut u32, end: u32) -> Step {
        let entries = self.volume.entries_per_sector();
        // Stelle des ersten Clusters in der FAT
        let (fat_sector, mut first_entry) = self.volume.fat_position(*start);
        let mut physical = self.volume.fat_sector(fat_sector);
        // Wie viele aufeinanderfolgende FAT-Sektoren überschrieben werden
        let mut erase = end
            .wrapping_sub(*start)
            .wrapping_add(first_entry)
            .wrapping_add(entries)
            .wrapping_sub(1)
            / entries;

        while *start < end {
            // Letzter Eintrag, der in diesem Sektor geschrieben wird (exklusive)
            let last_entry = first_entry
                .wrapping_add(end.wrapping_sub(*start))
                .min(entries);
            let mut flags = want::WRITE | want::DISCARDABLE;
            if first_entry > 0 || last_entry < entries {
                // Der ganze Sektor wird nicht überschrieben, also den vorhandenen Inhalt lesen
                flags |= want::READ;
            }
            let slot = self.sector(physical, flags, erase)?;

            match fill {
                Fill::Open | Fill::Terminated => {
                    // Alle "nächster Cluster"-Zeiger schreiben
                    let mut next = start.wrapping_add(1);
                    let mut index = first_entry;
                    while index < last_entry {
                        self.volume.set_entry(&mut self.data[slot], index, next);
                        next = next.wrapping_add(1);
                        index = index.wrapping_add(1);
                    }
                    *start = start.wrapping_add(last_entry.wrapping_sub(first_entry));
                    if fill == Fill::Terminated && *start == end {
                        // Kette vollendet: der letzte geschriebene Eintrag wird die Ende-Kennung
                        let marker = if self.volume.kind == FatKind::Fat16 {
                            0xFFFF
                        } else {
                            0xFFFF_FFFF
                        };
                        self.volume.set_entry(
                            &mut self.data[slot],
                            last_entry.wrapping_sub(1),
                            marker,
                        );
                    }
                }
                Fill::Free => {
                    let mut index = first_entry;
                    while index < last_entry {
                        self.volume.set_entry(&mut self.data[slot], index, 0);
                        index = index.wrapping_add(1);
                    }
                    *start = start.wrapping_add(last_entry.wrapping_sub(first_entry));
                }
            }

            physical = physical.wrapping_add(1);
            erase = erase.wrapping_sub(1);
            first_entry = 0;
        }
        Ok(())
    }
}
