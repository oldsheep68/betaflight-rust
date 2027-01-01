// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Der Zeiger einer Datei: springen, lesen, schreiben, ohne je zu warten. Was nicht sofort
//! geht (Sektor noch nicht im Zwischenspeicher, nächster Cluster noch nicht lesbar), läuft als
//! Operation an der Datei weiter, die der Aufrufer mit [`Fs::seek_continue`] und
//! [`Fs::append_continue`] fortsetzt. Gelesen und geschrieben wird immer in den Sektor am
//! Zeiger, den [`Fs::retain_for_read`] beziehungsweise [`Fs::lock_for_write`] im
//! Zwischenspeicher halten.

use crate::{mode, want, Card, Fs, Kind, Op, Opened, Step, Wait, BLOCK};

/// Von wo aus gesprungen wird. C: `afatfsSeek_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whence {
    /// C: `AFATFS_SEEK_SET`, ab Dateianfang
    Set,
    /// C: `AFATFS_SEEK_CUR`, ab dem Zeiger
    Current,
    /// C: `AFATFS_SEEK_END`, ab dem Dateiende
    End,
}

impl<C: Card> Fs<C> {
    /// Hält den Sektor am Zeiger zum Lesen im Zwischenspeicher und liefert seinen Platz.
    /// `None`: der Zwischenspeicher ist beschäftigt oder der Zeiger steht am Ende des
    /// belegten Platzes. C: src/main/io/asyncfatfs/asyncfatfs.c:1842
    /// `afatfs_fileRetainCursorSectorForRead`
    pub fn retain_for_read(&mut self, file: usize) -> Option<usize> {
        let physical = self.cursor_sector(file);
        /* If we've already got a locked sector then we can assume that was the same one that's at the cursor (because
         * this cache is invalidated when crossing a sector boundary)
         */
        if let Some(index) = self.files.get(file).and_then(|f| f.retained) {
            let index = usize::from(index);
            let same = self.cache.get(index).is_some_and(|d| d.sector == physical);
            if !self.ensure(same) {
                return None;
            }
            return Some(index);
        }
        if self.at_end(file) {
            return None;
        }
        // We never read the root sector using files; C ignoriert die Rückgabe dieses Asserts
        self.ensure(physical > 0);
        let index = self.sector(physical, want::READ | want::RETAIN, 0).ok()?;
        if let Some(f) = self.files.get_mut(file) {
            f.retained = Some(index as u8);
        }
        Some(index)
    }

    /// Sperrt den Sektor am Zeiger zum Schreiben im Zwischenspeicher und liefert seinen Platz.
    /// `None`: der Zwischenspeicher ist beschäftigt, dann später erneut versuchen. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1887 `afatfs_fileLockCursorSectorForWrite`
    pub fn lock_for_write(&mut self, file: usize) -> Option<usize> {
        // Do we already have a sector locked in our cache at the cursor position?
        if let Some(index) = self.files.get(file).and_then(|f| f.locked) {
            let index = usize::from(index);
            let physical = self.cursor_sector(file);
            let same = self.cache.get(index).is_some_and(|d| d.sector == physical);
            if !self.ensure(same) {
                return None;
            }
            return Some(index);
        }
        // Find / allocate a sector and lock it in the cache so we can rely on it sticking around
        // Are we at the start of an empty file or the end of a non-empty file? If so we need to add a cluster
        if self.at_end(file) && self.append(file) != Ok(()) {
            // The extension of the file is in progress so please call us again later to try again
            return None;
        }
        let physical = self.cursor_sector(file);
        let f = self.files.get(file)?;
        let mut flags = want::WRITE | want::LOCK;
        let in_sector = f.cursor % BLOCK as u32;
        let start_of_sector = f.cursor & !(BLOCK as u32 - 1);
        /*
         * If there is data before the write point in this sector, or there could be data after the write-point
         * then we need to have the original contents of the sector in the cache for us to merge into
         */
        // C-FIX(F-125): C vergleicht das Ende des Sektors; endet die Datei in diesem Sektor,
        // gingen die Bytes hinter dem Schreibzugriff verloren.
        if in_sector > 0 || start_of_sector < f.size {
            flags |= want::READ;
        }
        // In contiguous append mode, we'll pre-erase the whole supercluster
        let erase =
            if f.mode & (mode::APPEND | mode::CONTIGUOUS) == (mode::APPEND | mode::CONTIGUOUS) {
                let in_supercluster = f.cursor & self.volume.super_bytes().wrapping_sub(1);
                self.volume
                    .entries_per_sector()
                    .wrapping_mul(self.volume.sectors_per_cluster)
                    .wrapping_sub(in_supercluster / BLOCK as u32)
            } else {
                0
            };
        let index = self.sector(physical, flags, erase).ok()?;
        if let Some(f) = self.files.get_mut(file) {
            f.locked = Some(index as u8);
        }
        Some(index)
    }

    /// Springt um `offset` Bytes, soweit das ohne Warten geht. `false`: der Sprung muss als
    /// Operation weiterlaufen oder ist unmöglich. Beim Verlassen des Sektors hebt die Funktion
    /// die Sperren auf, auch wenn sie danach `false` liefert. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:1967 `afatfs_fseekAtomic`
    pub fn seek_atomic(&mut self, file: usize, offset: i32) -> bool {
        let Some(f) = self.files.get(file) else {
            return false;
        };
        // Seeks within a sector
        let new_sector_offset = (offset as u32).wrapping_add(f.cursor % BLOCK as u32);
        // i.e. newSectorOffset is non-negative and smaller than AFATFS_SECTOR_SIZE, we're staying within the same sector
        if new_sector_offset < BLOCK as u32 {
            if let Some(f) = self.files.get_mut(file) {
                f.cursor = f.cursor.wrapping_add(offset as u32);
            }
            return true;
        }
        // We're seeking outside the sector so unlock it if we were holding it
        self.unlock(file);
        let Some(f) = self.files.get(file) else {
            return false;
        };
        // FAT16 root directories are made up of contiguous sectors rather than clusters
        if f.kind == Kind::Fat16Root {
            if let Some(f) = self.files.get_mut(file) {
                f.cursor = f.cursor.wrapping_add(offset as u32);
            }
            return true;
        }
        let cluster_bytes = self.volume.cluster_bytes();
        let offset_in_cluster = self.volume.byte_in_cluster(f.cursor);
        let new_offset_in_cluster = offset_in_cluster.wrapping_add(offset as u32);
        if offset > cluster_bytes as i32 || offset < -(offset_in_cluster as i32) {
            return false;
        }
        let mut offset = offset;
        // Are we seeking outside the cluster? If so we'll need to find out the next cluster number
        if new_offset_in_cluster >= cluster_bytes {
            match self.next_of(file, f.cluster) {
                Ok(next) => {
                    // Seek to the beginning of the next cluster
                    let bytes_to_seek = cluster_bytes.wrapping_sub(offset_in_cluster);
                    if let Some(f) = self.files.get_mut(file) {
                        f.previous = f.cluster;
                        f.cluster = next;
                        f.cursor = f.cursor.wrapping_add(bytes_to_seek);
                    }
                    offset = offset.wrapping_sub(bytes_to_seek as i32);
                }
                // Try again later
                Err(_) => return false,
            }
        }
        // If we didn't already hit the end of the file, add any remaining offset needed inside the cluster
        if !self.at_end(file) {
            if let Some(f) = self.files.get_mut(file) {
                f.cursor = f.cursor.wrapping_add(offset as u32);
            }
        }
        true
    }

    /// Setzt einen wartenden Sprung (`Op::Seek`) fort. `true`: der Sprung ist fertig, `false`:
    /// später erneut aufrufen. C: src/main/io/asyncfatfs/asyncfatfs.c:2030
    /// `afatfs_fseekInternalContinue`
    pub fn seek_continue(&mut self, file: usize) -> bool {
        let Some(f) = self.files.get(file) else {
            return false;
        };
        let Op::Seek {
            mut offset,
            opening,
        } = f.op
        else {
            // C ruft diese Funktion nur bei `AFATFS_FILE_OPERATION_SEEK` auf
            return true;
        };
        let cluster_bytes = self.volume.cluster_bytes();
        let mut cluster = f.cluster;
        let mut offset_in_cluster = self.volume.byte_in_cluster(f.cursor);
        // Keep advancing the cursor cluster forwards to consume seekOffset
        while offset_in_cluster.wrapping_add(offset) >= cluster_bytes && !self.at_end(file) {
            match self.next_of(file, cluster) {
                Ok(next) => {
                    // Seek to the beginning of the next cluster
                    let bytes_to_seek = cluster_bytes.wrapping_sub(offset_in_cluster);
                    offset = offset.wrapping_sub(bytes_to_seek);
                    offset_in_cluster = 0;
                    if let Some(f) = self.files.get_mut(file) {
                        f.previous = cluster;
                        f.cluster = next;
                        f.cursor = f.cursor.wrapping_add(bytes_to_seek);
                    }
                    cluster = next;
                }
                // Try again later; der erreichte Stand bleibt in `op` erhalten
                Err(_) => {
                    if let Some(f) = self.files.get_mut(file) {
                        f.op = Op::Seek { offset, opening };
                    }
                    return false;
                }
            }
        }
        // If we didn't already hit the end of the file, add any remaining offset needed inside the cluster
        if !self.at_end(file) {
            if let Some(f) = self.files.get_mut(file) {
                f.cursor = f.cursor.wrapping_add(offset);
            }
        }
        self.update_size(file);
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::None;
            // Statt des Rückrufs: war `opening` gesetzt, gilt die Datei jetzt als geöffnet
            if opening {
                f.opened = Opened::Yes;
            }
        }
        true
    }

    /// Springt vorwärts um `offset` Bytes. Geht das nicht sofort, wird der Sprung als `Op::Seek`
    /// eingereiht und `Err(Wait::Busy)` geliefert; `Err(Wait::Failed)`, wenn die Datei schon
    /// beschäftigt ist. `opening`: danach gilt die Datei als geöffnet (in C der Rückruf). C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2087 `afatfs_fseekInternal`
    pub fn seek_forward(&mut self, file: usize, offset: u32, opening: bool) -> Step {
        // See if we can seek without queuing an operation; Abstände ab 2 GB werden durch `as i32`
        // negativ und laufen wie in C über die Operation
        if self.seek_atomic(file, offset as i32) {
            if opening {
                if let Some(f) = self.files.get_mut(file) {
                    f.opened = Opened::Yes;
                }
            }
            return Ok(());
        }
        // Our operation must queue
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        if f.is_busy() {
            return Err(Wait::Failed);
        }
        if let Some(f) = self.files.get_mut(file) {
            f.op = Op::Seek { offset, opening };
        }
        Err(Wait::Busy)
    }

    /// Springt ab `whence` um `offset` Bytes wie C's fseek(). C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:2124 `afatfs_fseek`
    pub fn seek(&mut self, file: usize, offset: i32, whence: Whence) -> Step {
        // We need an up-to-date logical filesize so we can clamp seeks to the EOF
        self.update_size(file);
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        let mut offset = offset;
        match whence {
            Whence::Current => {
                if offset >= 0 {
                    // Only forwards seeks are supported by this routine.
                    // C-FIX(F-114): der Abstand ab dem Zeiger, nicht die Stelle ab Dateianfang
                    let target = f.cursor.wrapping_add(offset as u32).min(f.size);
                    return self.seek_forward(file, target.wrapping_sub(f.cursor), false);
                }
                // Convert a backwards relative seek into a SEEK_SET. TODO considerable room for improvement if within the same cluster
                offset = offset.wrapping_add(f.cursor as i32);
            }
            Whence::End => {
                // Are we already at the right position?
                if f.size.wrapping_add(offset as u32) == f.cursor {
                    return Ok(());
                }
                // Convert into a SEEK_SET
                offset = offset.wrapping_add(f.size as i32);
            }
            Whence::Set => {}
        }
        // Now we have a SEEK_SET with a positive offset. Begin by seeking to the start of the file
        self.unlock(file);
        if let Some(f) = self.files.get_mut(file) {
            f.previous = 0;
            f.cluster = f.first;
            f.cursor = 0;
        }
        // Then seek forwards by the offset
        let Some(f) = self.files.get(file) else {
            return Err(Wait::Failed);
        };
        self.seek_forward(file, (offset as u32).min(f.size), false)
    }

    /// Byte-Offset des Zeigers ab Dateianfang. `None`: die Datei ist beschäftigt, später erneut
    /// versuchen. C: src/main/io/asyncfatfs/asyncfatfs.c:2170 `afatfs_ftell`
    pub fn tell(&self, file: usize) -> Option<u32> {
        let f = self.files.get(file)?;
        if f.is_busy() {
            None
        } else {
            Some(f.cursor)
        }
    }

    /// Steht der Zeiger am Ende der Datei? C: src/main/io/asyncfatfs/asyncfatfs.c:3239
    /// `afatfs_feof`
    pub fn eof(&self, file: usize) -> bool {
        match self.files.get(file) {
            Some(f) => f.cursor >= f.size,
            // Wie eine Datei ohne Inhalt: nichts mehr zu lesen
            None => true,
        }
    }

    /// Schreibt ab dem Zeiger und liefert die Zahl der angenommenen Bytes. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3111 `afatfs_fwrite`
    pub fn write(&mut self, file: usize, data: &[u8]) -> usize {
        let Some(f) = self.files.get(file) else {
            return 0;
        };
        if f.mode & (mode::APPEND | mode::WRITE) == 0 {
            return 0;
        }
        if f.is_busy() {
            // There might be a seek pending
            return 0;
        }
        let mut in_sector = (f.cursor % BLOCK as u32) as usize;
        let mut written = 0;
        let mut rest = data;
        while !rest.is_empty() {
            let n = (BLOCK - in_sector).min(rest.len());
            let Some(slot) = self.lock_for_write(file) else {
                // Cache is currently busy
                break;
            };
            let Some(to) = self
                .data
                .get_mut(slot)
                .and_then(|s| s.get_mut(in_sector..in_sector + n))
            else {
                // Läge der Bereich ausserhalb, schriebe C über den Sektor hinaus (undefiniert)
                break;
            };
            to.copy_from_slice(&rest[..n]);
            // Die Zahl der Bytes zählt vor dem Sprung
            written += n;
            /*
             * If the seek doesn't complete immediately then we'll break and wait for that seek to complete by waiting
             * for the file to be non-busy on entry again. Nur `Busy` bricht ab, `Failed` nicht.
             */
            if let Err(Wait::Busy) = self.seek_forward(file, n as u32, false) {
                break;
            }
            rest = &rest[n..];
            in_sector = 0;
        }
        written
    }

    /// Liest ab dem Zeiger und liefert die Zahl der gelesenen Bytes. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3178 `afatfs_fread`
    pub fn read(&mut self, file: usize, data: &mut [u8]) -> usize {
        let Some(f) = self.files.get(file) else {
            return 0;
        };
        if f.mode & mode::READ == 0 {
            return 0;
        }
        if f.is_busy() {
            // There might be a seek pending
            return 0;
        }
        /*
         * If we've just previously fwritten() to extend the file, the logical filesize will be out of date and the
         * cursor will appear to be beyond the end of the file (but actually it's precisely at the end of the file,
         * because if we had seeked backwards to where we could read something with fseek(), we would have updated the
         * filesize).
         */
        if f.cursor >= f.size {
            return 0;
        }
        let mut len = f.size.wrapping_sub(f.cursor).min(data.len() as u32) as usize;
        let mut read_bytes = 0;
        let mut in_sector = (f.cursor % BLOCK as u32) as usize;
        while len > 0 {
            let n = (BLOCK - in_sector).min(len);
            let Some(slot) = self.retain_for_read(file) else {
                // Cache is currently busy
                return read_bytes;
            };
            let Some(from) = self
                .data
                .get(slot)
                .and_then(|s| s.get(in_sector..in_sector + n))
            else {
                // Läge der Bereich ausserhalb, läse C über den Sektor hinaus (undefiniert)
                return read_bytes;
            };
            let Some(to) = data.get_mut(read_bytes..read_bytes + n) else {
                return read_bytes;
            };
            to.copy_from_slice(from);
            read_bytes += n;
            // Wie beim Schreiben bricht nur `Busy` ab, `Failed` nicht
            if let Err(Wait::Busy) = self.seek_forward(file, n as u32, false) {
                break;
            }
            len -= n;
            in_sector = 0;
        }
        read_bytes
    }

    /// Schreibt ein einzelnes Byte. Passt es in den schon gesperrten Sektor, geschieht das
    /// direkt, ausser beim letzten Byte des Sektors; sonst über [`Fs::write`]. C:
    /// src/main/io/asyncfatfs/asyncfatfs.c:3081 `afatfs_fputc`
    pub fn put(&mut self, file: usize, byte: u8) {
        let Some(f) = self.files.get(file) else {
            return;
        };
        let in_sector = (f.cursor % BLOCK as u32) as usize;
        /* If we've already locked the current sector in the cache, and we won't be completing the sector, we won't
         * be caching/uncaching/seeking, so we can just run this simpler fast case.
         */
        if in_sector != BLOCK - 1 {
            if let Some(index) = f.locked {
                if let Some(to) = self
                    .data
                    .get_mut(usize::from(index))
                    .and_then(|s| s.get_mut(in_sector))
                {
                    *to = byte;
                    if let Some(f) = self.files.get_mut(file) {
                        f.cursor = f.cursor.wrapping_add(1);
                    }
                    return;
                }
            }
        }
        // Slow path
        self.write(file, &[byte]);
    }
}
