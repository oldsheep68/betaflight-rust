// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Zwischenspeicher für Sektoren: Sektoren im Arbeitsspeicher halten, lesen lassen und geänderte in der
//! richtigen Reihenfolge schreiben. Kein Aufruf wartet auf die Karte; was nicht sofort geht, läuft über
//! [`Fs::poll_card`] weiter.

use crate::Fs;
use crate::{want, Block, Card, CardStatus, Step, Wait, BLOCK, CACHE};

/// Ab so vielen aufeinanderfolgenden Blöcken kündigt das Schreiben das Löschen an.
/// C: src/main/io/asyncfatfs/asyncfatfs.c:80 `AFATFS_MIN_MULTIPLE_BLOCK_WRITE_COUNT`
const MIN_MULTIPLE_BLOCK_WRITE_COUNT: u32 = 4;
/// `retainCount` ist in C ein Bitfeld von 6 Bits und läuft über.
const RETAIN_MASK: u8 = 0x3F;

impl<C: Card> Fs<C> {
    /// Bringt die Karte voran und verarbeitet, was fertig wurde. `true`: Die Karte nimmt Befehle an.
    /// C: sdcard_poll mit afatfs_sdcardReadComplete und afatfs_sdcardWriteComplete,
    /// src/main/io/asyncfatfs/asyncfatfs.c:660 und :686
    pub fn poll_card(&mut self) -> bool {
        let ready = self.card.poll();
        if let Some(done) = self.card.completion() {
            if done.write {
                self.flushing = false;
                for i in 0..CACHE {
                    if self.cache[i].sector == done.sector && self.cache[i].state == Block::Writing
                    {
                        // Wer nach Beginn des Schreibens weiter geändert hat, bleibt geändert, denn diese
                        // Änderungen sind möglicherweise nicht mehr auf die Karte gekommen.
                        if done.ok {
                            self.cache[i].state = Block::InSync;
                        } else {
                            // Schreiben misslungen, Platz wieder als geändert markieren
                            self.cache[i].state = Block::Dirty;
                            self.dirty = self.dirty.wrapping_add(1);
                        }
                        break;
                    }
                }
            } else {
                for i in 0..CACHE {
                    if self.cache[i].state != Block::Empty && self.cache[i].sector == done.sector {
                        if done.ok {
                            // Der Vergleich der Pufferadresse aus C entfällt.
                            self.ensure(self.cache[i].state == Block::Reading);
                            self.data[i] = *self.card.block();
                            self.cache[i].state = Block::InSync;
                        } else {
                            // Lesen misslungen: Platz leeren, wer ihn angefragt hat, fragt später erneut
                            self.cache[i].state = Block::Empty;
                        }
                        break;
                    }
                }
            }
        }
        ready
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:633 `afatfs_cacheSectorMarkDirty`
    pub fn mark_dirty(&mut self, slot: usize) {
        let Some(descriptor) = self.cache.get_mut(slot) else {
            return;
        };
        if descriptor.state != Block::Dirty {
            self.timer = self.timer.wrapping_add(1);
            descriptor.written = self.timer;
            descriptor.state = Block::Dirty;
            self.dirty = self.dirty.wrapping_add(1);
        }
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:764 `afatfs_findCacheSector`
    pub fn cached(&self, sector: u32) -> Option<usize> {
        self.cache.iter().position(|d| d.sector == sector)
    }

    /// Platz des Sektors in `self.data`; `want`: Bits aus `want::…`.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:947 `afatfs_cacheSector`
    pub fn sector(&mut self, sector: u32, want: u8, erase: u32) -> Step<usize> {
        // In den MBR wird nie geschrieben, ein Versuch dafür ist ein Fehler des Dateisystems
        if !self.ensure(want & want::WRITE == 0 || sector != 0) {
            return Err(Wait::Failed);
        }

        let Some(index) = self.allocate(sector) else {
            // Nicht genug freier Zwischenspeicher, später erneut versuchen
            return Err(Wait::Busy);
        };

        match self.cache[index].state {
            Block::Reading => return Err(Wait::Busy),
            Block::Empty => {
                if want & want::READ != 0 {
                    if self.card.read(sector) {
                        self.cache[index].state = Block::Reading;
                    }
                    return Err(Wait::Busy);
                }
                // Nur wer den Sektor zuerst zwischenspeichert, entscheidet über diese Felder:
                self.cache[index].discardable = want & want::DISCARDABLE != 0;
                // Vorab löschen lohnt sich nicht für kurze Folgen
                let erase = if erase < MIN_MULTIPLE_BLOCK_WRITE_COUNT {
                    0
                } else {
                    // Eine längere Kette schneidet C still auf 16 Bit ab
                    erase.min(u32::from(u16::MAX))
                };
                self.cache[index].erase = erase as u16;
            }
            // Wie in C fällt der leere Platz hier hinein und wird mitgeschrieben
            Block::Writing | Block::InSync => {}
            Block::Dirty => return self.sector_hand_out(index, want),
        }

        if want & want::WRITE != 0 {
            self.mark_dirty(index);
        }
        self.sector_hand_out(index, want)
    }

    /// Sperren und Halten anwenden und den Platz herausgeben. C: Schluss von `afatfs_cacheSector`,
    /// src/main/io/asyncfatfs/asyncfatfs.c:1000
    fn sector_hand_out(&mut self, index: usize, want: u8) -> Step<usize> {
        if want & want::LOCK != 0 {
            self.cache[index].locked = true;
        }
        if want & want::RETAIN != 0 {
            self.cache[index].retain = self.cache[index].retain.wrapping_add(1) & RETAIN_MASK;
        }
        Ok(index)
    }

    /// Sucht oder wählt einen Platz für den Sektor. C: src/main/io/asyncfatfs/asyncfatfs.c:786
    /// `afatfs_allocateCacheSector`
    fn allocate(&mut self, sector: u32) -> Option<usize> {
        // Während des Starts ist die Grösse noch unbekannt, dann entfällt die Prüfung
        let end = self.volume.data_start.wrapping_add(
            self.volume
                .clusters
                .wrapping_mul(self.volume.sectors_per_cluster),
        );
        if !self.ensure(self.volume.clusters == 0 || sector < end) {
            return None;
        }

        let mut empty = None;
        let mut discardable = None;
        let mut oldest_used = u32::MAX;
        let mut oldest = None;

        for i in 0..CACHE {
            if self.cache[i].sector == sector {
                // Ein leerer Platz mit dieser Nummer gilt als nicht belegt und wird neu eingerichtet
                if self.cache[i].state == Block::Empty {
                    empty = Some(i);
                    break;
                }
                // Zugriffszeit hochzählen
                self.timer = self.timer.wrapping_add(1);
                self.cache[i].used = self.timer;
                return Some(i);
            }
            match self.cache[i].state {
                Block::Empty => empty = Some(i),
                Block::InSync => {
                    // Synchrone Plätze können verdrängt werden, gesperrte und gehaltene nicht
                    let descriptor = &self.cache[i];
                    if !descriptor.locked && descriptor.retain == 0 {
                        if descriptor.discardable {
                            discardable = Some(i);
                        } else if descriptor.used < oldest_used {
                            // Älter als der bisher ausgewählte, diesen verdrängen wir lieber
                            oldest_used = descriptor.used;
                            oldest = Some(i);
                        }
                    }
                }
                _ => {}
            }
        }

        let index = empty.or(discardable).or(oldest)?;
        self.init_slot(index, sector);
        Some(index)
    }

    /// Richtet einen Platz neu ein. C: src/main/io/asyncfatfs/asyncfatfs.c:642 `afatfs_cacheSectorInit`;
    /// `locked` ist dort an dieser Stelle immer `false`.
    fn init_slot(&mut self, index: usize, sector: u32) {
        self.timer = self.timer.wrapping_add(1);
        let timer = self.timer;
        let descriptor = &mut self.cache[index];
        descriptor.sector = sector;
        descriptor.used = timer;
        descriptor.written = timer;
        descriptor.erase = 0;
        descriptor.state = Block::Empty;
        descriptor.locked = false;
        descriptor.retain = 0;
        descriptor.discardable = false;
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:860 `afatfs_flush`
    pub fn flush(&mut self) -> bool {
        if self.dirty > 0 {
            // Ältesten schreibbaren Platz suchen
            let mut earliest_time = u32::MAX;
            let mut earliest = None;
            for i in 0..CACHE {
                let descriptor = &self.cache[i];
                if descriptor.state == Block::Dirty
                    && !descriptor.locked
                    && (earliest.is_none() || descriptor.written < earliest_time)
                {
                    earliest = Some(i);
                    earliest_time = descriptor.written;
                }
            }
            if let Some(index) = earliest {
                self.flush_sector(index);
                // Das Schreiben dauert, also später wiederkommen
                return false;
            }
        }
        true
    }

    /// Schreib einen geänderten Platz auf die Karte. C: src/main/io/asyncfatfs/asyncfatfs.c:717
    /// `afatfs_cacheFlushSector`
    fn flush_sector(&mut self, index: usize) {
        let descriptor = self.cache[index];
        if descriptor.erase != 0 {
            // Das Ergebnis wird wie in C nicht beachtet
            self.card
                .begin_write(descriptor.sector, u32::from(descriptor.erase));
        }
        match self.card.write(descriptor.sector, &self.data[index]) {
            CardStatus::InProgress => {
                // Die Karte meldet sich später mit dem Abschluss
                self.dirty = self.dirty.wrapping_sub(1);
                self.cache[index].state = Block::Writing;
                self.flushing = true;
            }
            CardStatus::Done => {
                // Puffer ist schon übertragen
                self.dirty = self.dirty.wrapping_sub(1);
                self.cache[index].state = Block::InSync;
            }
            CardStatus::Busy | CardStatus::Failed => {}
        }
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:749 `afatfs_sectorCacheInSync`
    pub fn synced(&self) -> bool {
        !self
            .cache
            .iter()
            .any(|d| d.state == Block::Writing || (d.state == Block::Dirty && !d.locked))
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:3729 `afatfs_getFreeBufferSpace`
    pub fn free_buffer_space(&self) -> u32 {
        self.cache.iter().fold(0, |free, d| {
            if !d.locked && matches!(d.state, Block::Empty | Block::InSync) {
                free + BLOCK as u32
            } else {
                free
            }
        })
    }
}
