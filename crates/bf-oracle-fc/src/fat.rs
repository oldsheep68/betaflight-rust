// SPDX-License-Identifier: GPL-3.0-or-later
//! Simulierte Speicherkarte und das Dateisystem des C-Originals (shim-fat/fat.c). Rust und C arbeiten je an einer
//! eigenen, gleich eingerichteten [`Disk`]; verglichen werden Befehle, Zustand und Inhalt der Karte.

use crate::{dlclose, dlsym, load};
use bf_hal_api::sdcard::{Card, CardStatus, Completion, BLOCK};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// Ein Befehl an die Karte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Read(u32),
    Begin(u32, u32),
    Write(u32),
}

/// Speicherkarte im Arbeitsspeicher. Nie beschriebene Sektoren lesen sich als 0. Gleicher Startwert und gleiche
/// Befehle ergeben gleiches Verhalten.
#[derive(Clone)]
pub struct Disk {
    pub sectors: BTreeMap<u32, [u8; BLOCK]>,
    pub total: u32,
    pub log: Vec<Cmd>,
    /// So viele Aufrufe von `poll` dauert ein Vorgang höchstens (zufällig ab 0)
    pub max_delay: u32,
    /// Von 1000 Vorgängen misslingen so viele
    pub failures: u32,
    rng: u32,
    running: Option<(Completion, u32)>,
    done: Option<Completion>,
    data: [u8; BLOCK],
}

impl Disk {
    pub fn new(total: u32, seed: u32) -> Self {
        Self {
            sectors: BTreeMap::new(),
            total,
            log: Vec::new(),
            max_delay: 0,
            failures: 0,
            rng: seed.max(1),
            running: None,
            done: None,
            data: [0; BLOCK],
        }
    }
    pub fn sector(&self, n: u32) -> [u8; BLOCK] {
        self.sectors.get(&n).copied().unwrap_or([0; BLOCK])
    }
    /// xorshift32
    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }
    fn unlucky(&mut self) -> bool {
        self.failures > 0 && self.random() % 1000 < self.failures
    }
    fn start(&mut self, write: bool, sector: u32) {
        let ok = !self.unlucky();
        let delay = match self.max_delay {
            0 => 0,
            n => self.random() % (n + 1),
        };
        self.running = Some((Completion { write, sector, ok }, delay));
    }
}

impl Card for Disk {
    fn poll(&mut self) -> bool {
        match &mut self.running {
            Some((_, wait)) if *wait > 0 => *wait -= 1,
            Some((done, _)) => {
                if !done.write && done.ok {
                    self.data = self
                        .sectors
                        .get(&done.sector)
                        .copied()
                        .unwrap_or([0; BLOCK]);
                }
                self.done = Some(*done);
                self.running = None;
            }
            None => {}
        }
        self.running.is_none()
    }
    fn completion(&mut self) -> Option<Completion> {
        self.done.take()
    }
    fn block(&self) -> &[u8; BLOCK] {
        &self.data
    }
    fn read(&mut self, sector: u32) -> bool {
        assert!(sector < self.total, "Lesen hinter dem Ende: {sector}");
        if self.running.is_some() {
            return false;
        }
        self.log.push(Cmd::Read(sector));
        self.start(false, sector);
        true
    }
    fn begin_write(&mut self, sector: u32, count: u32) -> CardStatus {
        if self.running.is_some() {
            return CardStatus::Busy;
        }
        self.log.push(Cmd::Begin(sector, count));
        CardStatus::Done
    }
    fn write(&mut self, sector: u32, data: &[u8; BLOCK]) -> CardStatus {
        assert!(sector < self.total, "Schreiben hinter das Ende: {sector}");
        if self.running.is_some() {
            return CardStatus::Busy;
        }
        self.log.push(Cmd::Write(sector));
        if self.unlucky() {
            return CardStatus::Failed;
        }
        self.start(true, sector);
        if self.running.is_some_and(|(c, _)| c.ok) {
            self.sectors.insert(sector, *data);
        }
        CardStatus::InProgress
    }
    fn is_working(&self) -> bool {
        true
    }
    fn blocks(&self) -> u32 {
        self.total
    }
}

/// Aufbau einer frisch formatierten Karte.
#[derive(Clone, Copy, Debug)]
pub struct Format {
    pub fat32: bool,
    /// Zweierpotenz bis 128
    pub sectors_per_cluster: u32,
    /// FAT16: 4085 bis 65524, FAT32: ab 65525
    pub clusters: u32,
}

/// Erster Sektor der Partition
pub const PARTITION: u32 = 64;
const RESERVED: u32 = 32;

impl Format {
    /// Einträge je Sektor der FAT, zugleich Cluster je Supercluster
    pub fn entries(&self) -> u32 {
        if self.fat32 {
            128
        } else {
            256
        }
    }
    pub fn fat_sectors(&self) -> u32 {
        (self.clusters + 2).div_ceil(self.entries())
    }
    fn root_sectors(&self) -> u32 {
        if self.fat32 {
            0
        } else {
            32
        }
    }
    pub fn fat_start(&self) -> u32 {
        PARTITION + RESERVED
    }
    pub fn data_start(&self) -> u32 {
        self.fat_start() + 2 * self.fat_sectors() + self.root_sectors()
    }
    pub fn cluster_bytes(&self) -> u32 {
        self.sectors_per_cluster * 512
    }
    pub fn cluster_sector(&self, cluster: u32) -> u32 {
        self.data_start() + (cluster - 2) * self.sectors_per_cluster
    }
    pub fn mbr(&self) -> [u8; BLOCK] {
        let mut s = [0; BLOCK];
        s[446 + 4] = if self.fat32 { 0x0C } else { 0x06 };
        s[446 + 8..][..4].copy_from_slice(&PARTITION.to_le_bytes());
        s[446 + 12..][..4].copy_from_slice(&(self.total() - PARTITION).to_le_bytes());
        s[510..].copy_from_slice(&[0x55, 0xAA]);
        s
    }
    pub fn volume(&self) -> [u8; BLOCK] {
        let mut s = [0; BLOCK];
        s[..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        s[3..11].copy_from_slice(b"BFTEST  ");
        s[11..13].copy_from_slice(&512u16.to_le_bytes());
        s[13] = self.sectors_per_cluster as u8;
        s[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
        s[16] = 2;
        s[17..19].copy_from_slice(&(self.root_sectors() as u16 * 16).to_le_bytes());
        s[21] = 0xF8;
        s[28..32].copy_from_slice(&PARTITION.to_le_bytes());
        s[32..36].copy_from_slice(&(self.total() - PARTITION).to_le_bytes());
        if self.fat32 {
            s[36..40].copy_from_slice(&self.fat_sectors().to_le_bytes());
            s[44..48].copy_from_slice(&2u32.to_le_bytes());
            s[66] = 0x29;
            s[82..90].copy_from_slice(b"FAT32   ");
        } else {
            s[22..24].copy_from_slice(&(self.fat_sectors() as u16).to_le_bytes());
            s[38] = 0x29;
            s[54..62].copy_from_slice(b"FAT16   ");
        }
        s[510..].copy_from_slice(&[0x55, 0xAA]);
        s
    }
    pub fn total(&self) -> u32 {
        self.data_start() + self.clusters * self.sectors_per_cluster
    }
    /// Leere Karte. Der Stammordner von FAT32 liegt in Cluster 2.
    pub fn disk(&self, seed: u32) -> Disk {
        let mut d = Disk::new(self.total(), seed);
        d.sectors.insert(0, self.mbr());
        d.sectors.insert(PARTITION, self.volume());
        self.set(&mut d, 0, 0x0FFF_FFF8);
        self.set(&mut d, 1, 0x0FFF_FFFF);
        if self.fat32 {
            self.set(&mut d, 2, 0x0FFF_FFFF);
        }
        d
    }
    /// Eintrag der FAT, bei FAT32 ohne die oberen vier Bits
    pub fn get(&self, d: &Disk, cluster: u32) -> u32 {
        let s = d.sector(self.fat_start() + cluster / self.entries());
        let i = (cluster % self.entries()) as usize;
        if self.fat32 {
            u32::from_le_bytes([s[i * 4], s[i * 4 + 1], s[i * 4 + 2], s[i * 4 + 3]]) & 0x0FFF_FFFF
        } else {
            u32::from(u16::from_le_bytes([s[i * 2], s[i * 2 + 1]]))
        }
    }
    pub fn set(&self, d: &mut Disk, cluster: u32, value: u32) {
        let n = self.fat_start() + cluster / self.entries();
        let mut s = d.sector(n);
        let i = (cluster % self.entries()) as usize;
        if self.fat32 {
            s[i * 4..][..4].copy_from_slice(&value.to_le_bytes());
        } else {
            s[i * 2..][..2].copy_from_slice(&(value as u16).to_le_bytes());
        }
        d.sectors.insert(n, s);
    }
    pub fn is_end(&self, value: u32) -> bool {
        value >= if self.fat32 { 0x0FFF_FFF8 } else { 0xFFF8 }
    }
    /// Legt im Stammordner eine Datei über die Cluster `first..end` an (Name in der Form `DATA    BIN`).
    pub fn occupy(&self, d: &mut Disk, name: &[u8; 11], first: u32, end: u32) {
        for c in first..end {
            self.set(d, c, if c + 1 == end { 0x0FFF_FFFF } else { c + 1 });
        }
        let root = if self.fat32 {
            self.cluster_sector(2)
        } else {
            self.data_start() - 32
        };
        let mut s = d.sector(root);
        let e = s
            .chunks_mut(32)
            .find(|e| e[0] == 0)
            .expect("Platz im Stammordner");
        e[..11].copy_from_slice(name);
        e[11] = 0x20;
        e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        e[28..32].copy_from_slice(&((end - first) * self.cluster_bytes()).to_le_bytes());
        d.sectors.insert(root, s);
    }
    /// Alle Cluster einer Kette. Fehler: Kreis, freier oder ungültiger Cluster
    pub fn chain(&self, d: &Disk, first: u32) -> Result<Vec<u32>, String> {
        let mut all = Vec::new();
        let mut c = first;
        while c != 0 && !self.is_end(c) {
            if c < 2 || c >= self.clusters + 2 || all.len() > self.clusters as usize {
                return Err(format!("Kette ab {first}: ungültig bei {c}"));
            }
            all.push(c);
            c = self.get(d, c);
            if c == 0 {
                return Err(format!("Kette ab {first}: endet in freiem Cluster"));
            }
        }
        Ok(all)
    }
    /// Prüft die ganze Karte unabhängig von beiden Umsetzungen: Ketten gültig, kein Cluster doppelt, Längen passen.
    /// Liefert die Dateien mit Pfad (`LOGS/LOG00001.BFL`).
    pub fn check(&self, d: &Disk) -> Result<Vec<Found>, String> {
        if !self.is_end(self.get(d, 0)) || !self.is_end(self.get(d, 1)) {
            return Err("die ersten zwei Einträge der FAT sind zerstört".into());
        }
        let mut owner = BTreeMap::new();
        let mut found = Vec::new();
        let mut folders = vec![(String::new(), if self.fat32 { 2 } else { 0 })];
        while let Some((path, first)) = folders.pop() {
            let clusters = self.chain(d, first)?;
            for c in &clusters {
                if let Some(other) = owner.insert(*c, path.clone()) {
                    return Err(format!("Cluster {c} gehört zu {other} und {path}"));
                }
            }
            let mut sectors: Vec<u32> = clusters
                .iter()
                .flat_map(|c| {
                    let s = self.cluster_sector(*c);
                    s..s + self.sectors_per_cluster
                })
                .collect();
            if !self.fat32 && path.is_empty() {
                sectors = (self.data_start() - 32..self.data_start()).collect();
            }
            'folder: for n in sectors {
                for e in d.sector(n).chunks(32) {
                    match e[0] {
                        0 => break 'folder,
                        0xE5 | b'.' => continue,
                        _ => {}
                    }
                    if e[11] & 0x08 != 0 {
                        continue;
                    }
                    let base = String::from_utf8_lossy(&e[..8]).trim_end().to_string();
                    let ext = String::from_utf8_lossy(&e[8..11]).trim_end().to_string();
                    let mut name = format!("{path}{base}");
                    if !ext.is_empty() {
                        name = format!("{name}.{ext}");
                    }
                    let first = u32::from(u16::from_le_bytes([e[20], e[21]])) << 16
                        | u32::from(u16::from_le_bytes([e[26], e[27]]));
                    let size = u32::from_le_bytes([e[28], e[29], e[30], e[31]]);
                    if e[11] & 0x10 != 0 {
                        if first != 0 {
                            folders.push((format!("{name}/"), first));
                        }
                        continue;
                    }
                    let clusters = self.chain(d, first)?;
                    for c in &clusters {
                        if let Some(other) = owner.insert(*c, name.clone()) {
                            return Err(format!("Cluster {c} gehört zu {other} und {name}"));
                        }
                    }
                    if u64::from(size) > clusters.len() as u64 * u64::from(self.cluster_bytes()) {
                        return Err(format!("{name}: {size} Bytes, {} Cluster", clusters.len()));
                    }
                    let raw: [u8; 32] = std::array::from_fn(|i| e[i]);
                    found.push(Found {
                        name,
                        size,
                        clusters,
                        entry: raw,
                    });
                }
            }
        }
        Ok(found)
    }
    pub fn content(&self, d: &Disk, f: &Found) -> Vec<u8> {
        let mut all = Vec::new();
        for c in &f.clusters {
            let s = self.cluster_sector(*c);
            for n in s..s + self.sectors_per_cluster {
                if all.len() >= f.size as usize {
                    break;
                }
                all.extend(d.sector(n));
            }
        }
        all.truncate(f.size as usize);
        all
    }
}

/// Eine Datei auf der Karte, siehe [`Format::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub size: u32,
    pub clusters: Vec<u32>,
    pub entry: [u8; 32],
}

/// C: `afatfsFinder_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CFinder {
    pub sector: u32,
    pub index: i16,
}

#[repr(C)]
struct Ops {
    poll: extern "C" fn(*mut c_void) -> bool,
    completion: extern "C" fn(*mut c_void, *mut u32, *mut bool) -> c_int,
    block: extern "C" fn(*mut c_void, *mut u8),
    read: extern "C" fn(*mut c_void, u32) -> bool,
    begin: extern "C" fn(*mut c_void, u32, u32) -> c_int,
    write: extern "C" fn(*mut c_void, u32, *const u8) -> c_int,
}

fn disk<'a>(ctx: *mut c_void) -> &'a mut Disk {
    // SAFETY: `CFat::new` übergibt die Adresse der Karte in der Box; C ruft nur während eines Aufrufs zurück.
    unsafe { &mut *ctx.cast::<Disk>() }
}
extern "C" fn poll(ctx: *mut c_void) -> bool {
    disk(ctx).poll()
}
extern "C" fn completion(ctx: *mut c_void, sector: *mut u32, ok: *mut bool) -> c_int {
    let Some(c) = disk(ctx).completion() else {
        return 0;
    };
    // SAFETY: Zeiger auf lokale Variablen in `sdcard_poll`.
    unsafe {
        *sector = c.sector;
        *ok = c.ok;
    }
    1 + c_int::from(c.write)
}
extern "C" fn block(ctx: *mut c_void, to: *mut u8) {
    // SAFETY: `to` zeigt auf einen Sektor im Zwischenspeicher von C.
    unsafe { std::ptr::copy_nonoverlapping(disk(ctx).data.as_ptr(), to, BLOCK) }
}
extern "C" fn read(ctx: *mut c_void, sector: u32) -> bool {
    disk(ctx).read(sector)
}
extern "C" fn begin(ctx: *mut c_void, sector: u32, count: u32) -> c_int {
    disk(ctx).begin_write(sector, count) as c_int
}
extern "C" fn write(ctx: *mut c_void, sector: u32, data: *const u8) -> c_int {
    // SAFETY: `data` zeigt auf einen Sektor im Zwischenspeicher von C.
    let data = unsafe { &*data.cast::<[u8; BLOCK]>() };
    disk(ctx).write(sector, data) as c_int
}

/// Das C-Dateisystem mit eigener Karte. Dateien nach Nummern: 0 bis 2 offene, 3 aktueller Ordner, 4 freier Bereich.
pub struct CFat {
    handle: *mut c_void,
    disk: Box<Disk>,
}

macro_rules! calls {
    ($($(#[$doc:meta])* $name:ident = $sym:literal ( $($a:ident : $t:ty),* ) $(-> $r:ty)?;)*) => {
        impl CFat {
            $($(#[$doc])* #[allow(clippy::too_many_arguments)] pub fn $name(&self, $($a: $t),*) $(-> $r)? {
                // SAFETY: Signatur wie in shim-fat/fat.c.
                unsafe { self.sym::<extern "C" fn($($t),*) $(-> $r)?>($sym)($($a),*) }
            })*
        }
    };
}

calls! {
    /// C: `afatfs_poll`
    poll = "afatfs_poll"();
    /// C: `afatfs_flush`
    flush = "afatfs_flush"() -> bool;
    /// C: `afatfs_destroy`
    destroy = "afatfs_destroy"(dirty: bool) -> bool;
    /// C: `afatfs_sectorCacheInSync`
    synced = "afatfs_sectorCacheInSync"() -> bool;
    /// C: `blackboxDeviceOpen`, der Flugschreiber schreibt auf die Karte
    log_open = "blackboxDeviceOpen"() -> bool;
    log_begin = "blackboxDeviceBeginLog"() -> bool;
    log_end = "blackboxDeviceEndLog"(retain: bool) -> bool;
    log_put = "blackboxWrite"(byte: u8);
    log_flush = "blackboxDeviceFlushForce"() -> bool;
    log_flush_complete = "blackboxDeviceFlushForceComplete"() -> bool;
    log_full = "isBlackboxDeviceFull"() -> bool;
    log_working = "isBlackboxDeviceWorking"() -> bool;
    /// Höchste Nummer einer Logdatei
    log_number = "blackboxGetLogNumber"() -> i32;
    /// C: `afatfs_getFreeBufferSpace`
    free_buffer = "afatfs_getFreeBufferSpace"() -> u32;
    /// C: `afatfs_getContiguousFreeSpace`
    free_space = "afatfs_getContiguousFreeSpace"() -> u32;
    /// Setzt die Uhr; Jahr 0: Uhrzeit unbekannt
    clock = "bf_fat_clock"(year: u16, month: u8, day: u8, hours: u8, minutes: u8, seconds: u8);
    /// 0 offen, 1 gelungen, 2 misslungen
    opened = "bf_fat_opened"(file: i32) -> i32;
    /// `None`-Ordner: -1
    chdir = "bf_fat_chdir"(folder: i32) -> bool;
    close = "bf_fat_close"(file: i32) -> bool;
    unlink = "bf_fat_unlink"(file: i32) -> bool;
    truncate = "bf_fat_truncate"(file: i32) -> bool;
    put = "bf_fat_put"(file: i32, c: u8);
    eof = "bf_fat_eof"(file: i32) -> bool;
    /// `whence`: 0 Anfang, 1 Zeiger, 2 Ende. Status: 0 läuft, 1 fertig, 2 misslungen
    seek = "bf_fat_seek"(file: i32, offset: i32, whence: i32) -> i32;
    /// -1: beschäftigt
    tell = "bf_fat_tell"(file: i32) -> i64;
    find_last = "bf_fat_find_last"(folder: i32);
    /// `sdcard_poll` samt Rückruf
    poll_card = "bf_fat_poll_card"() -> bool;
    /// Löst Sperre und Halten eines Platzes, damit der Test weiterkommt
    release = "bf_fat_sector_release"(index: i32);
    /// C: `afatfs_FATSetNextCluster`
    set_next = "bf_fat_set_next"(cluster: u32, next: u32) -> i32;
    /// C: `afatfs_saveDirectoryEntry`; 0 normal, 1 zum Schliessen, 2 gelöscht
    save_entry = "bf_fat_save_entry"(file: i32, mode: i32) -> i32;
    /// C: `afatfs_appendFreeCluster`
    append = "bf_fat_append"(file: i32) -> i32;
    /// C: `afatfs_isEndOfAllocatedFile`
    at_end = "bf_fat_at_end"(file: i32) -> bool;
    /// C: `afatfs_fileGetCursorPhysicalSector`
    cursor_sector = "bf_fat_cursor_sector"(file: i32) -> u32;
    /// C: `afatfs_fseekAtomic`
    seek_atomic = "bf_fat_seek_atomic"(file: i32, offset: i32) -> bool;
    /// C: `afatfs_fileUnlockCacheSector`
    unlock = "bf_fat_unlock"(file: i32);
    /// C: `afatfs_extendSubdirectory`; -1: kein übergeordneter Ordner
    extend = "bf_fat_extend"(folder: i32, parent: i32) -> i32;
    /// C: `afatfs_fileOperationContinue`
    proceed = "bf_fat_continue"(file: i32);
    /// Richtet einen Griff ein (`type`: 1 Datei, 2 Stammordner FAT16, 3 Ordner), Zeiger am Anfang
    set_file = "bf_fat_set_file"(file: i32, kind: i32, mode: u8, first: u32, size: u32, entry_sector: u32, entry_index: i32);
}

impl CFat {
    /// Startet das Dateisystem auf dieser Karte (`afatfs_init`). F-111 und F-112 sind behoben wie in Rust.
    pub fn new(disk: Disk) -> Self {
        Self::load(disk, concat!(env!("OUT_DIR"), "/bf_fat.so"))
    }
    /// Unverändertes C, um die Fehler zu zeigen
    pub fn original(disk: Disk) -> Self {
        Self::load(disk, concat!(env!("OUT_DIR"), "/bf_fat_orig.so"))
    }
    fn load(disk: Disk, so: &str) -> Self {
        let mut c = Self {
            handle: load(so),
            disk: Box::new(disk),
        };
        let ops = Ops {
            poll,
            completion,
            block,
            read,
            begin,
            write,
        };
        let ctx: *mut Disk = &mut *c.disk;
        // SAFETY: Signatur wie in shim-fat/fat.c; die Box lebt so lange wie die Bibliothek.
        unsafe {
            c.sym::<extern "C" fn(*mut c_void, *const Ops)>("bf_fat_start")(ctx.cast(), &ops)
        };
        c
    }
    /// # Safety
    /// `T` muss der Funktionstyp von `name` sein.
    unsafe fn sym<T: Copy>(&self, name: &str) -> T {
        let c = CString::new(name).expect("Name");
        let p = dlsym(self.handle, c.as_ptr());
        assert!(!p.is_null(), "{name} fehlt");
        std::mem::transmute_copy(&p)
    }
    pub fn disk(&self) -> &Disk {
        &self.disk
    }
    pub fn disk_mut(&mut self) -> &mut Disk {
        &mut self.disk
    }
    /// Nummer der Datei, -1: kein Griff frei. Ergebnis mit [`CFat::opened`]
    pub fn open(&self, name: &str, mode: &str) -> i32 {
        let (name, mode) = (
            CString::new(name).expect("Name"),
            CString::new(mode).expect("Modus"),
        );
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(*const c_char, *const c_char) -> i32>("bf_fat_open")(
                name.as_ptr(),
                mode.as_ptr(),
            )
        }
    }
    pub fn mkdir(&self, name: &str) -> i32 {
        let name = CString::new(name).expect("Name");
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe { self.sym::<extern "C" fn(*const c_char) -> i32>("bf_fat_mkdir")(name.as_ptr()) }
    }
    pub fn write(&self, file: i32, data: &[u8]) -> u32 {
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(i32, *const u8, u32) -> u32>("bf_fat_write")(
                file,
                data.as_ptr(),
                data.len() as u32,
            )
        }
    }
    pub fn read(&self, file: i32, len: usize) -> Vec<u8> {
        let mut data = vec![0; len];
        // SAFETY: Signatur wie in shim-fat/fat.c.
        let n = unsafe {
            self.sym::<extern "C" fn(i32, *mut u8, u32) -> u32>("bf_fat_read")(
                file,
                data.as_mut_ptr(),
                len as u32,
            )
        };
        data.truncate(n as usize);
        data
    }
    pub fn find_first(&self, folder: i32) -> CFinder {
        let mut f = CFinder::default();
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(i32, *mut CFinder)>("bf_fat_find_first")(folder, &mut f)
        };
        f
    }
    /// Status und Eintrag; `(1, None)`: Ende des Ordners
    pub fn find_next(&self, folder: i32, f: &mut CFinder) -> (i32, Option<[u8; 32]>) {
        let (mut entry, mut some) = ([0; 32], 0);
        // SAFETY: Signatur wie in shim-fat/fat.c.
        let status = unsafe {
            self.sym::<extern "C" fn(i32, *mut CFinder, *mut u8, *mut c_int) -> i32>(
                "bf_fat_find_next",
            )(folder, f, entry.as_mut_ptr(), &mut some)
        };
        (status, (some != 0).then_some(entry))
    }
    /// C: `afatfs_allocateDirectoryEntry`
    pub fn allocate_entry(&self, folder: i32, f: &mut CFinder) -> i32 {
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(i32, *mut CFinder) -> i32>("bf_fat_allocate_entry")(folder, f)
        }
    }
    /// C: `fat_convertFilenameToFATStyle`
    pub fn short_name(&self, name: &str) -> [u8; 11] {
        let (name, mut to) = (CString::new(name).expect("Name"), [0; 11]);
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(*const c_char, *mut u8)>("bf_fat_name")(
                name.as_ptr(),
                to.as_mut_ptr(),
            )
        };
        to
    }
    /// C: `afatfs_parseMBR`; der Anfang der Partition steht danach in `dump` unter `partition`
    pub fn parse_mbr(&self, s: &[u8; BLOCK]) -> bool {
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe { self.sym::<extern "C" fn(*const u8) -> bool>("bf_fat_parse_mbr")(s.as_ptr()) }
    }
    /// C: `afatfs_parseVolumeID`; Ergebnis in `dump` unter `volume.…`
    pub fn parse_volume(&self, s: &[u8; BLOCK]) -> bool {
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe { self.sym::<extern "C" fn(*const u8) -> bool>("bf_fat_parse_volume")(s.as_ptr()) }
    }
    /// C: `afatfs_cacheSector`; Status und Platz im Zwischenspeicher
    pub fn sector(&self, sector: u32, want: u8, erase: u32) -> (i32, i32) {
        let mut index = 0;
        // SAFETY: Signatur wie in shim-fat/fat.c.
        let status = unsafe {
            self.sym::<extern "C" fn(u32, u8, u32, *mut c_int) -> i32>("bf_fat_sector")(
                sector, want, erase, &mut index,
            )
        };
        (status, index)
    }
    pub fn data(&mut self, index: usize) -> &mut [u8; BLOCK] {
        // SAFETY: Signatur wie in shim-fat/fat.c; der Zwischenspeicher hat 11 Plätze.
        unsafe {
            &mut *self.sym::<extern "C" fn(i32) -> *mut [u8; BLOCK]>("bf_fat_data")(index as i32)
        }
    }
    fn step(
        &self,
        name: &str,
        value: &mut u32,
        call: impl Fn(*mut c_void, *mut u32) -> i32,
    ) -> i32 {
        let c = CString::new(name).expect("Name");
        // SAFETY: Name aus dieser Datei.
        let p = unsafe { dlsym(self.handle, c.as_ptr()) };
        assert!(!p.is_null(), "{name} fehlt");
        call(p, value)
    }
    /// C: `afatfs_FATGetNextCluster`
    pub fn next_cluster(&self, cluster: u32, next: &mut u32) -> i32 {
        self.step("bf_fat_next_cluster", next, |f, v| {
            // SAFETY: Signatur wie in shim-fat/fat.c.
            unsafe {
                std::mem::transmute::<*mut c_void, extern "C" fn(u32, *mut u32) -> i32>(f)(
                    cluster, v,
                )
            }
        })
    }
    /// C: `afatfs_fileGetNextCluster`
    pub fn file_next(&self, file: i32, cluster: u32, next: &mut u32) -> i32 {
        self.step("bf_fat_file_next", next, |f, v| {
            // SAFETY: Signatur wie in shim-fat/fat.c.
            unsafe {
                std::mem::transmute::<*mut c_void, extern "C" fn(i32, u32, *mut u32) -> i32>(f)(
                    file, cluster, v,
                )
            }
        })
    }
    /// C: `afatfs_findClusterWithCondition`. `condition`: 0 frei am Anfang eines Sektors, 1 frei, 2 belegt.
    /// Ergebnis: 0 läuft, 1 gefunden, 2 unmöglich, 3 nichts gefunden
    pub fn find_cluster(&self, condition: i32, cluster: &mut u32, limit: u32) -> i32 {
        self.step("bf_fat_find_cluster", cluster, |f, v| {
            // SAFETY: Signatur wie in shim-fat/fat.c.
            unsafe {
                std::mem::transmute::<*mut c_void, extern "C" fn(i32, *mut u32, u32) -> i32>(f)(
                    condition, v, limit,
                )
            }
        })
    }
    /// C: `afatfs_FATFillWithPattern`. `pattern`: 0 Kette ohne Ende, 1 mit Ende, 2 frei
    pub fn fill(&self, pattern: i32, start: &mut u32, end: u32) -> i32 {
        self.step("bf_fat_fill", start, |f, v| {
            // SAFETY: Signatur wie in shim-fat/fat.c.
            unsafe {
                std::mem::transmute::<*mut c_void, extern "C" fn(i32, *mut u32, u32) -> i32>(f)(
                    pattern, v, end,
                )
            }
        })
    }
    /// Der ganze Zustand: Name, Nummer des Platzes oder der Datei, Wert. Felder geschlossener Dateien fehlen.
    pub fn dump(&self) -> Vec<(String, i32, u32)> {
        extern "C" fn emit(to: *mut c_void, name: *const c_char, index: c_int, value: u32) {
            // SAFETY: `to` ist der Vektor unten, `name` ein Text im C-Code.
            unsafe {
                let name = CStr::from_ptr(name).to_str().expect("Name").to_string();
                (*to.cast::<Vec<(String, i32, u32)>>()).push((name, index, value));
            }
        }
        type Emit = extern "C" fn(*mut c_void, *const c_char, c_int, u32);
        let mut all: Vec<(String, i32, u32)> = Vec::new();
        // SAFETY: Signatur wie in shim-fat/fat.c.
        unsafe {
            self.sym::<extern "C" fn(Emit, *mut c_void)>("bf_fat_dump")(emit, (&raw mut all).cast())
        };
        all
    }
    /// Ein Wert aus [`CFat::dump`]
    pub fn get(&self, name: &str, index: i32) -> u32 {
        self.dump()
            .iter()
            .find(|(n, i, _)| n == name && *i == index)
            .unwrap_or_else(|| panic!("{name} {index} fehlt"))
            .2
    }
}

impl Drop for CFat {
    fn drop(&mut self) {
        // SAFETY: Handle aus load, danach nicht mehr benutzt.
        unsafe { dlclose(self.handle) };
    }
}
