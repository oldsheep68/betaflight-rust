// SPDX-License-Identifier: GPL-3.0-or-later
//! Rust und C im Gleichschritt: Beide arbeiten an einer eigenen, gleichen Karte.
//! Ablauf eines Tests: `Pair::ready` oder `Pair::new`, dann jeden Schritt auf beiden Seiten und `check`.
#![allow(dead_code, unused_imports)]

pub use bf_fat::*;
pub use bf_oracle::Rng;
pub use bf_oracle_fc::fat::{CFat, CFinder, Cmd, Disk, Format, Found};
use format::FatKind;

pub const F32: Format = Format {
    fat32: true,
    sectors_per_cluster: 1,
    clusters: 66_000,
};
pub const F16: Format = Format {
    fat32: false,
    sectors_per_cluster: 4,
    clusters: 8_000,
};
/// Üblich bei Karten ab 4 GB: 64 Sektoren je Cluster
pub const F32_BIG: Format = Format {
    fat32: true,
    sectors_per_cluster: 64,
    clusters: 70_000,
};

pub struct Pair {
    pub c: CFat,
    pub r: Fs<Disk>,
    pub format: Format,
}

/// Status in C: 0 läuft, 1 fertig, 2 misslungen
pub fn status<T>(s: &Step<T>) -> i32 {
    match s {
        Err(Wait::Busy) => 0,
        Ok(_) => 1,
        Err(Wait::Failed) => 2,
    }
}

impl Pair {
    /// Beide Seiten vor dem ersten Schritt (`afatfs_init`)
    pub fn new(format: Format, disk: &Disk) -> Self {
        Self {
            c: CFat::new(disk.clone()),
            r: Fs::new(disk.clone()),
            format,
        }
    }
    /// C startet das Dateisystem bis `READY` (samt `FREESPAC.E`), danach übernimmt Rust Zustand und Karte.
    pub fn ready(format: Format, disk: &Disk) -> Self {
        let mut p = Self::new(format, disk);
        for _ in 0..1_000_000 {
            if p.c.get("state", 0) == 3 && p.c.get("dirty", 0) == 0 && p.c.synced() {
                p.take_over();
                return p;
            }
            p.c.poll();
        }
        panic!("C wird nicht bereit");
    }
    /// Rust übernimmt den ganzen Zustand und die Karte von C. In C darf keine Datei beschäftigt sein.
    pub fn take_over(&mut self) {
        self.c.disk_mut().log.clear();
        self.r.card = self.c.disk().clone();
        let state = self.c.dump();
        let mut it = state.iter();
        visit(&mut self.r, &mut |name, index, _| {
            let (n, i, v) = it.next().expect("Feld");
            assert_eq!((n.as_str(), *i), (name, index), "Reihenfolge");
            *v
        });
        assert!(it.next().is_none(), "übrige Felder");
        for i in 0..CACHE {
            self.r.data[i] = *self.c.data(i);
        }
        self.r.init = Init::Done;
    }
    /// Zustand, Zwischenspeicher und Befehle an die Karte gleich
    pub fn check(&mut self, what: &str) {
        let state = self.c.dump();
        let mut it = state.iter();
        let mut wrong = Vec::new();
        visit(&mut self.r, &mut |name, index, value| {
            match it.next() {
                Some((n, i, v)) if (n.as_str(), *i) == (name, index) => {
                    if *v != value {
                        wrong.push(format!("{name}[{index}]: C {v}, Rust {value}"));
                    }
                }
                other => wrong.push(format!("{name}[{index}]: C hat {other:?}")),
            }
            value
        });
        let same = self
            .c
            .disk()
            .log
            .iter()
            .zip(&self.r.card.log)
            .take_while(|(a, b)| a == b)
            .count();
        assert!(
            self.c.disk().log.len() == same && self.r.card.log.len() == same,
            "{what}: Befehl {same} an die Karte: C {:?}, Rust {:?}; {wrong:?}",
            self.c.disk().log.get(same),
            self.r.card.log.get(same)
        );
        assert!(wrong.is_empty(), "{what}: {wrong:?}");
        for i in 0..CACHE {
            if !matches!(self.r.cache[i].state, Block::Empty | Block::Reading) {
                assert!(
                    self.r.data[i] == *self.c.data(i),
                    "{what}: Inhalt von Platz {i}"
                );
            }
        }
    }
    /// Karten gleich, Dateien und FAT in Ordnung; liefert die Dateien
    pub fn check_disks(&self, what: &str) -> Vec<Found> {
        assert!(
            self.c.disk().sectors == self.r.card.sectors,
            "{what}: Karten verschieden"
        );
        self.format
            .check(&self.r.card)
            .unwrap_or_else(|e| panic!("{what}: {e}"))
    }
}

fn number(v: Option<u8>) -> u32 {
    v.map_or(u32::MAX, u32::from)
}
fn slot(v: u32) -> Option<u8> {
    u8::try_from(v).ok()
}

/// Geht alle verglichenen Felder in der Reihenfolge von `bf_fat_dump` durch. `f` bekommt den Wert und liefert den
/// neuen.
pub fn visit(fs: &mut Fs<Disk>, f: &mut dyn FnMut(&str, i32, u32) -> u32) {
    fs.state = [
        State::Unknown,
        State::Fatal,
        State::Initialization,
        State::Ready,
    ][f("state", 0, fs.state as u32) as usize];
    fs.error = [
        Error::None,
        Error::Generic,
        Error::BadMbr,
        Error::BadFilesystemHeader,
    ][f("error", 0, fs.error as u32) as usize];
    fs.full = f("full", 0, u32::from(fs.full)) != 0;
    fs.partition = f("partition", 0, fs.partition);
    let v = &mut fs.volume;
    v.kind = [
        FatKind::Invalid,
        FatKind::Fat12,
        FatKind::Fat16,
        FatKind::Fat32,
    ][f("volume.kind", 0, v.kind as u32) as usize];
    v.fat_start = f("volume.fat_start", 0, v.fat_start);
    v.fat_sectors = f("volume.fat_sectors", 0, v.fat_sectors);
    v.clusters = f("volume.clusters", 0, v.clusters);
    v.data_start = f("volume.data_start", 0, v.data_start);
    v.sectors_per_cluster = f("volume.sectors_per_cluster", 0, v.sectors_per_cluster);
    v.root_cluster = f("volume.root_cluster", 0, v.root_cluster);
    v.root_sectors = f("volume.root_sectors", 0, v.root_sectors);
    fs.last_allocated = f("last_allocated", 0, fs.last_allocated);
    fs.timer = f("timer", 0, fs.timer);
    fs.dirty = f("dirty", 0, fs.dirty);
    fs.flushing = f("flushing", 0, u32::from(fs.flushing)) != 0;
    for (i, s) in fs.cache.iter_mut().enumerate() {
        let i = i as i32;
        s.sector = f("cache.sector", i, s.sector);
        s.written = f("cache.written", i, s.written);
        s.used = f("cache.used", i, s.used);
        s.erase = f("cache.erase", i, u32::from(s.erase)) as u16;
        s.state = [
            Block::Empty,
            Block::InSync,
            Block::Reading,
            Block::Writing,
            Block::Dirty,
        ][f("cache.state", i, s.state as u32) as usize];
        s.locked = f("cache.locked", i, u32::from(s.locked)) != 0;
        s.retain = f("cache.retain", i, u32::from(s.retain)) as u8;
        s.discardable = f("cache.discardable", i, u32::from(s.discardable)) != 0;
    }
    for (i, x) in fs.files.iter_mut().enumerate() {
        let i = i as i32;
        let kinds = [Kind::None, Kind::Normal, Kind::Fat16Root, Kind::Directory];
        x.kind = kinds[f("file.kind", i, x.kind as u32) as usize];
        if x.kind == Kind::None {
            continue;
        }
        x.cursor = f("file.cursor", i, x.cursor);
        x.size = f("file.size", i, x.size);
        x.allocated = f("file.allocated", i, x.allocated);
        x.cluster = f("file.cluster", i, x.cluster);
        x.previous = f("file.previous", i, x.previous);
        x.mode = f("file.mode", i, u32::from(x.mode)) as u8;
        x.attrib = f("file.attrib", i, u32::from(x.attrib)) as u8;
        x.locked = slot(f("file.locked", i, number(x.locked)));
        x.retained = slot(f("file.retained", i, number(x.retained)));
        x.entry.sector = f("file.entry_sector", i, x.entry.sector);
        x.entry.index = f("file.entry_index", i, i32::from(x.entry.index) as u32) as i16;
        x.first = f("file.first", i, x.first);
        let op = match x.op {
            Op::None => 0,
            Op::Create { .. } => 1,
            Op::Seek { .. } => 2,
            Op::Close => 3,
            Op::Truncate { .. } => 4,
            Op::Unlink(_) => 5,
            Op::AppendSuper(_) => 6,
            Op::Locked => 7,
            Op::AppendCluster(_) => 8,
            Op::Extend(_) => 9,
        };
        match f("file.op", i, op) {
            new if new == op => {}
            0 => x.op = Op::None,
            7 => x.op = Op::Locked,
            busy => panic!("Datei {i} ist beschäftigt ({busy})"),
        }
    }
}
