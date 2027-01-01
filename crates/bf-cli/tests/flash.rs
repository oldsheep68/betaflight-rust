// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Vergleich der Befehle `flash_info`, `flash_erase`, `flash_read`, `flash_scan`
//! und `flash_write` mit dem C-Original.
//!
//! Die Befehlszeile des laufenden C-Originals (bf_fc) bietet diese Befehle
//! nicht an: Dort ist USE_FLASH_CHIP nicht gesetzt. Die Bibliothek bf_spi
//! enthält die Flash-Treiber und flashfs, aber nicht cli.c. Darum arbeitet der
//! Speicher hier über das Flash-Modell aus bf-oracle-fc/src/spi.rs mit den
//! echten C-Funktionen (flashGetGeometry, flashPartition*, flashfs*), und der
//! erwartete Text wird im Test aus cli.c gebildet — die Fundstelle steht bei
//! jeder Bildung dabei. `atoi` ist selbst in tests/section.rs gegen C geprüft.

use bf_cli::flash::{
    cmd_flash_erase, cmd_flash_info, cmd_flash_read, cmd_flash_scan, cmd_flash_write, FlashStore,
    Geometry,
};
use bf_cli::print::Out;
use bf_cli::section::atoi;
use bf_oracle_fc::spi::{CGeometry, CSpi, Chip, NorChip, SimSpi};
use std::cell::RefCell;
use std::ffi::{c_char, CStr};

/// C: `flashPartition_t` (src/main/drivers/flash/flash.h:88).
#[repr(C)]
struct CPartition {
    type_: u8,
    start: u16,
    end: u16,
}

/// C: `FLASH_PARTITION_TYPE_FLASHFS` (src/main/drivers/flash/flash.h:101).
const PARTITION_FLASHFS: u8 = 2;

struct Capture {
    bytes: Vec<u8>,
}

impl Capture {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.bytes.push(b);
    }
    fn flush(&mut self) {}
}

/// Der Speicher an den echten C-Treibern: jede Abfrage geht an bf_spi.
/// Ohne DMA laufen die Rückrufe synchron, wie die Warteschleifen es brauchen.
struct Store<C: Chip> {
    c: RefCell<CSpi<C>>,
}

impl<C: Chip> Store<C> {
    fn new(chip: C) -> Self {
        Self {
            c: RefCell::new(CSpi::new(SimSpi::new(chip, false))),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut CSpi<C>) -> R) -> R {
        f(&mut self.c.borrow_mut())
    }

    /// Lässt die Uhr der Simulation weiterlaufen (C: `delay`).
    fn advance_ms(&self, ms: u32) {
        self.with(|c| c.sim.now_us += u64::from(ms) * 1000);
    }

    fn flash_init(&self) -> bool {
        self.with(|c| c.flash_init())
    }

    /// C: `flashfsInit` (src/main/io/flashfs.c:689).
    fn flashfs_init(&self) {
        self.with(|c| unsafe { c.call::<extern "C" fn()>("flashfsInit")() })
    }

    /// C: `flashPartitionSet` (src/main/drivers/flash/flash.c:746).
    fn partition_set(&self, type_: u8, start: u32, end: u32) {
        self.with(|c| unsafe {
            c.call::<extern "C" fn(u8, u32, u32)>("flashPartitionSet")(type_, start, end)
        })
    }

    /// C: `flashPageProgram` über die Hilfsfunktion des Shims.
    fn program_page(&self, address: u32, data: &'static [u8]) -> u32 {
        self.with(|c| c.flash_program(address, data, &[]))
    }

    /// C: `flashGetGeometry` (src/main/drivers/flash/flash.c:634).
    fn geometry_raw(&self) -> CGeometry {
        self.with(|c| c.flash_geometry())
    }

    /// C: `flashTypeGetName` (src/main/drivers/flash/flash.c:644).
    fn type_name(&self, flash_type: u8) -> &'static str {
        self.with(|c| {
            let p = unsafe {
                c.call::<extern "C" fn(u8) -> *const c_char>("flashTypeGetName")(flash_type)
            };
            assert!(!p.is_null(), "flashTypeGetName");
            let name = unsafe { CStr::from_ptr(p) }
                .to_str()
                .expect("Name ist ASCII");
            Box::leak(name.to_owned().into_boxed_str())
        })
    }

    /// C: `flashPartitionFindByIndex` mit `flashPartitionGetTypeName`
    /// (src/main/drivers/flash/flash.c:738 und 772).
    fn partition_raw(&self, index: u8) -> Option<(&'static str, u32, u32)> {
        self.with(|c| {
            let p = unsafe {
                c.call::<extern "C" fn(u8) -> *const CPartition>("flashPartitionFindByIndex")(index)
            };
            if p.is_null() {
                return None;
            }
            let part = unsafe { &*p };
            let np = unsafe {
                c.call::<extern "C" fn(u8) -> *const c_char>("flashPartitionGetTypeName")(
                    part.type_,
                )
            };
            assert!(!np.is_null(), "flashPartitionGetTypeName");
            let name = unsafe { CStr::from_ptr(np) }
                .to_str()
                .expect("Name ist ASCII");
            let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
            Some((name, u32::from(part.start), u32::from(part.end)))
        })
    }

    /// C: `flashPartitionFindByType(FLASH_PARTITION_TYPE_FLASHFS)` und
    /// `FLASH_PARTITION_SECTOR_COUNT` (src/main/drivers/flash/flash.h:94).
    /// Ohne Partition würde C hier einen Nullzeiger dereferenzieren; der
    /// Befehl fragt die Sektorzahl nur bei vorhandener Geometrie ab.
    fn log_sectors_raw(&self) -> u32 {
        self.with(|c| {
            let p = unsafe {
                c.call::<extern "C" fn(u8) -> *mut CPartition>("flashPartitionFindByType")(
                    PARTITION_FLASHFS,
                )
            };
            if p.is_null() {
                return 0;
            }
            let part = unsafe { &*p };
            u32::from(part.end) + 1 - u32::from(part.start)
        })
    }

    /// C: `flashfsIsSupported` (src/main/io/flashfs.c:228).
    fn supported_raw(&self) -> bool {
        self.with(|c| unsafe { c.call::<extern "C" fn() -> bool>("flashfsIsSupported")() })
    }

    /// C: `flashfsGetOffset` (src/main/io/flashfs.c:387).
    fn used_raw(&self) -> u32 {
        self.with(|c| unsafe { c.call::<extern "C" fn() -> u32>("flashfsGetOffset")() })
    }

    /// C: `flashfsIsReady` (src/main/io/flashfs.c:221).
    fn ready_raw(&self) -> bool {
        self.with(|c| unsafe { c.call::<extern "C" fn() -> bool>("flashfsIsReady")() })
    }

    /// C: `flashfsEraseCompletely` (src/main/io/flashfs.c:168).
    fn erase_all_raw(&self) {
        self.with(|c| unsafe { c.call::<extern "C" fn()>("flashfsEraseCompletely")() })
    }

    /// C: `flashfsEraseAsync` (src/main/io/flashfs.c:461).
    fn erase_step_raw(&self) {
        self.with(|c| unsafe { c.call::<extern "C" fn()>("flashfsEraseAsync")() })
    }

    /// C: `flashfsReadAbs` (src/main/io/flashfs.c:573).
    fn read_raw(&self, address: u32, buf: &mut [u8]) -> usize {
        self.with(|c| {
            let n = unsafe {
                c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                    address,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            };
            assert!(n >= 0, "flashfsReadAbs liefert nie negativ");
            n as usize
        })
    }

    /// C: `flashfsSeekAbs`, `flashfsWrite(…, true)`, `flashfsFlushSync`
    /// (src/main/io/flashfs.c:489, 529 und 436).
    fn write_raw(&self, address: u32, data: &[u8]) {
        self.with(|c| unsafe {
            c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(address);
            c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data.as_ptr(),
                data.len() as u32,
                true,
            );
            c.call::<extern "C" fn()>("flashfsFlushSync")();
        })
    }

    /// C: `flashfsVerifyEntireFlash` (src/main/io/flashfs.c:707).
    fn verify_raw(&self) -> bool {
        self.with(|c| unsafe { c.call::<extern "C" fn() -> bool>("flashfsVerifyEntireFlash")() })
    }
}

impl<C: Chip> FlashStore for Store<C> {
    fn geometry(&self) -> Option<Geometry> {
        let g = self.geometry_raw();
        if g.total_size == 0 {
            return None;
        }
        Some(Geometry {
            type_name: self.type_name(g.flash_type),
            sectors: g.sectors,
            sector_size: g.sector_size,
            pages_per_sector: g.pages_per_sector,
            page_size: g.page_size,
            total_size: g.total_size,
            jedec_id: g.jedec_id,
        })
    }

    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)> {
        self.partition_raw(index as u8)
    }

    fn supported(&self) -> bool {
        self.supported_raw()
    }

    fn used(&self) -> u32 {
        self.used_raw()
    }

    fn log_sectors(&self) -> u32 {
        self.log_sectors_raw()
    }

    fn ready(&mut self) -> bool {
        self.ready_raw()
    }

    fn erase_all(&mut self) {
        self.erase_all_raw()
    }

    fn erase_step(&mut self) {
        self.erase_step_raw()
    }

    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        self.read_raw(address, buf)
    }

    fn write(&mut self, address: u32, data: &[u8]) {
        self.write_raw(address, data)
    }

    fn verify(&mut self) -> bool {
        self.verify_raw()
    }
}

/// Winbond W25Q64 (0xEF4017): 128 Sektoren zu 256 Seiten à 256 Byte = 8 MiB
/// (src/main/drivers/flash/flash_m25p16.c:112).
fn w25q64() -> NorChip {
    NorChip::new(0xEF4017, 128, 256)
}

/// Winbond W25Q256 (0xEF4019): 512 Sektoren zu 256 Seiten = 32 MiB
/// (flash_m25p16.c:124). Kurze Lösch- und Schreibzeiten halten die
/// Statusabfragen der C-Treiber klein.
fn w25q256() -> NorChip {
    let mut chip = NorChip::new(0xEF4019, 512, 256);
    chip.program_us = 40;
    chip.erase_us = 40;
    chip
}

/// BergMicro W25Q32 (0xE04016): 1024 Sektoren zu 16 Seiten à 256 Byte,
/// also 4 KiB je Sektor (flash_m25p16.c:149).
fn w25q32_small_sector() -> NorChip {
    let mut chip = NorChip::new(0xE04016, 1024, 16);
    chip.program_us = 40;
    chip.erase_us = 40;
    chip
}

/// Store mit erkannttem Chip und eingerichtetem flashfs.
fn store_with(chip: NorChip) -> Store<NorChip> {
    let store = Store::new(chip);
    assert!(store.flash_init(), "Chip wurde erkannt");
    store.flashfs_init();
    store
}

/// Store ohne erkannten Chip: diese Kennung kennt kein Treiber.
fn store_without_chip() -> Store<NorChip> {
    let store = Store::new(NorChip::new(0x123456, 128, 256));
    assert!(!store.flash_init(), "unbekannte Kennung");
    store.flashfs_init();
    store
}

/// Store mit auf einen Sektor verkürzter Partition FLASHFS (4 KiB).
fn small_store() -> Store<NorChip> {
    let store = Store::new(w25q32_small_sector());
    assert!(store.flash_init(), "Chip wurde erkannt");
    store.partition_set(PARTITION_FLASHFS, 0, 0);
    store.flashfs_init();
    store
}

/// Muster, mit dem `full_store` den Speicher füllt.
static PAGE: [u8; 256] = [0x5A; 256];

/// Store dessen Partition FLASHFS ganz beschrieben ist.
fn full_store() -> Store<NorChip> {
    let store = small_store();
    for page in 0..16u32 {
        assert_eq!(store.program_page(page * 256, &PAGE), 256, "Seite {page}");
    }
    // flashfsInit sucht den freien Platz neu: keiner ist mehr frei.
    store.flashfs_init();
    store
}

/// Store für die Löschtests: W25Q256 mit auf `sectors` Sektoren verkürzter
/// Partition FLASHFS (512: die ganze Partition, also Chip-Erase).
fn erase_store(sectors: u32, erase_us: u64) -> Store<NorChip> {
    let mut chip = w25q256();
    chip.erase_us = erase_us;
    let store = Store::new(chip);
    assert!(store.flash_init(), "Chip wurde erkannt");
    if sectors < 512 {
        store.partition_set(PARTITION_FLASHFS, 0, sectors - 1);
    }
    store.flashfs_init();
    store
}

fn run_info(store: &mut Store<NorChip>) -> Vec<u8> {
    let mut out = Capture::new();
    cmd_flash_info(store, &mut out, "flash_info", "");
    out.bytes
}

fn run_read(store: &mut Store<NorChip>, args: &str) -> Vec<u8> {
    let mut out = Capture::new();
    cmd_flash_read(store, &mut out, "flash_read", args);
    out.bytes
}

fn run_write(store: &mut Store<NorChip>, args: &str) -> Vec<u8> {
    let mut out = Capture::new();
    cmd_flash_write(store, &mut out, "flash_write", args);
    out.bytes
}

/// Treibt die Rust-Warteschleife so, wie der Aufrufer in bf-core es täte:
/// alle 100 ms ein Schritt.
fn run_erase(store: &mut Store<NorChip>) -> Vec<u8> {
    let mut out = Capture::new();
    let Some(mut progress) = cmd_flash_erase(store, &mut out, "flash_erase", "") else {
        return out.bytes;
    };
    let mut now_ms = 0u32;
    let mut guard = 0;
    loop {
        if progress.step(store, now_ms, &mut out) {
            break;
        }
        now_ms += 100;
        store.advance_ms(100);
        guard += 1;
        assert!(guard < 100_000, "Rust-Warteschleife endet nicht");
    }
    out.bytes
}

/// C: `cliFlashInfo` (src/main/cli/cli.c:3329-3365) als Text gebildet.
fn expected_info(store: &Store<NorChip>) -> Vec<u8> {
    let mut out = Vec::new();
    let g = store.geometry_raw();
    if g.total_size == 0 {
        // cli.c:3334-3337
        out.extend_from_slice(b"Flash not available (no flash chip detected)\r\n");
        return out;
    }
    // cli.c:3339-3342
    out.extend_from_slice(
        format!(
            "Flash type={}, sectors={}, sectorSize={}, pagesPerSector={}, pageSize={}, totalSize={} JEDEC ID=0x{:08x}\r\n",
            store.type_name(g.flash_type),
            g.sectors,
            g.sector_size,
            g.pages_per_sector,
            g.page_size,
            g.total_size,
            g.jedec_id
        )
        .as_bytes(),
    );
    // cli.c:3344-3353; FLASH_MAX_PARTITIONS ist 6 (flash.h:105).
    for index in 0..6u8 {
        if index == 0 {
            out.extend_from_slice(b"Partitions:\r\n");
        }
        match store.partition_raw(index) {
            Some((name, first, last)) => out.extend_from_slice(
                format!("  {}: {} {} {}\r\n", index, name, first, last).as_bytes(),
            ),
            None => break,
        }
    }
    // cli.c:3357-3363 (#ifdef USE_FLASHFS)
    out.extend_from_slice(
        format!(
            "FlashFS size={}, usedSize={}\r\n",
            store.log_sectors_raw().wrapping_mul(g.sector_size),
            store.used_raw()
        )
        .as_bytes(),
    );
    out
}

/// C: `cliFlashRead` (src/main/cli/cli.c:3435-3466) als Text gebildet.
fn expected_read(store: &Store<NorChip>, name: &str, args: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut address = atoi(args) as u32;
    let Some(at) = args.find(' ') else {
        // cli.c:3440-3442 mit cliShowInvalidArgumentCountError (cli.c:1155)
        out.extend_from_slice(
            format!("###ERROR IN {name}: INVALID ARGUMENT COUNT###\r\n").as_bytes(),
        );
        return out;
    };
    let mut length = atoi(&args[at..]) as u32;
    // cli.c:3446
    out.extend_from_slice(format!("Reading {length} bytes at {address}:\r\n").as_bytes());
    let mut buffer = [0u8; 32];
    while length > 0 {
        let want = if length < 32 { length as usize } else { 32 };
        let read = store.read_raw(address, &mut buffer[..want]);
        out.extend_from_slice(&buffer[..read]);
        length = length.saturating_sub(read as u32);
        address = address.wrapping_add(read as u32);
        if read == 0 {
            // cli.c:3460-3463
            break;
        }
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// C: `cliFlashWrite` (src/main/cli/cli.c:3418-3433) als Text gebildet.
fn expected_write(name: &str, args: &str) -> Vec<u8> {
    let address = atoi(args) as u32;
    match args.find(' ') {
        // cli.c:3422-3424
        None => format!("###ERROR IN {name}: INVALID ARGUMENT COUNT###\r\n").into_bytes(),
        // cli.c:3425-3431 mit skipSpace (cli.c:1136)
        Some(at) => {
            let text = args[at + 1..].trim_start_matches(' ');
            format!("Wrote {} bytes at {}.\r\n", text.len(), address).into_bytes()
        }
    }
}

/// C: `cliFlashVerify` (src/main/cli/cli.c:3406-3416) als Text gebildet.
fn expected_scan(store: &Store<NorChip>, name: &str) -> Vec<u8> {
    let mut out = b"Verifying\r\n".to_vec();
    if store.verify_raw() {
        out.extend_from_slice(b"Success\r\n");
    } else {
        out.extend_from_slice(format!("###ERROR IN {name}: Failed###\r\n").as_bytes());
    }
    out
}

/// C: `cliFlashErase` (src/main/cli/cli.c:3368-3404) inklusive Warteschleife
/// als Text gebildet.
fn expected_erase(store: &Store<NorChip>) -> Vec<u8> {
    let mut out = Vec::new();
    if !store.supported_raw() {
        // cli.c:3373-3375: ohne FlashFS kehrt C ohne Ausgabe zurück.
        return out;
    }
    out.extend_from_slice(b"Erasing, please wait ... \r\n");
    store.erase_all_raw();
    let mut i = 0u32;
    let mut guard = 0;
    while !store.ready_raw() {
        store.erase_step_raw();
        out.push(b'.');
        // cli.c:3392-3395: `if (i++ > 120) { i = 0; cliPrintLinefeed(); }`
        let previous = i;
        i = i.wrapping_add(1);
        if previous > 120 {
            i = 0;
            out.extend_from_slice(b"\r\n");
        }
        store.advance_ms(100); // cli.c:3399: delay(100)
        guard += 1;
        assert!(guard < 100_000, "C-Warteschleife endet nicht");
    }
    // cli.c:3400-3402: beeper ohne Text, dann Zeilenende und "Done."
    out.extend_from_slice(b"\r\nDone.\r\n");
    out
}

/// Speicher ohne C-Anbindung für die Fälle, die das C-Modell nicht hergibt:
/// `flash_write` mit Text ohne Chip stürzt im Original ab und `flash_scan`
/// ohne Chip hängt in der Löschschleife (Befunde, siehe Bericht).
#[derive(Default)]
struct FakeStore {
    supported: bool,
    ready_after_steps: u32,
    steps: u32,
    verify_result: bool,
    written: Vec<(u32, Vec<u8>)>,
}

impl FlashStore for FakeStore {
    fn geometry(&self) -> Option<Geometry> {
        None
    }
    fn partition(&self, _index: usize) -> Option<(&'static str, u32, u32)> {
        None
    }
    fn supported(&self) -> bool {
        self.supported
    }
    fn used(&self) -> u32 {
        0
    }
    fn log_sectors(&self) -> u32 {
        0
    }
    fn ready(&mut self) -> bool {
        self.steps >= self.ready_after_steps
    }
    fn erase_all(&mut self) {
        self.steps = 0;
    }
    fn erase_step(&mut self) {
        self.steps += 1;
    }
    fn read(&mut self, _address: u32, _buf: &mut [u8]) -> usize {
        0
    }
    fn write(&mut self, address: u32, data: &[u8]) {
        self.written.push((address, data.to_vec()));
    }
    fn verify(&mut self) -> bool {
        self.verify_result
    }
}

#[test]
fn info_without_chip() {
    let mut store = store_without_chip();
    let out = run_info(&mut store);
    assert_eq!(out, expected_info(&store));
    assert_eq!(
        out.as_slice(),
        b"Flash not available (no flash chip detected)\r\n"
    );
}

#[test]
fn info_empty_chip() {
    let mut store = store_with(w25q64());
    let out = run_info(&mut store);
    assert_eq!(out, expected_info(&store));
    // Gegenprobe auf den literalen Text; die Werte stehen in flash_m25p16.c:112.
    assert_eq!(
        out.as_slice(),
        b"Flash type=NOR, sectors=128, sectorSize=65536, pagesPerSector=256, pageSize=256, totalSize=8388608 JEDEC ID=0x00ef4017\r\nPartitions:\r\n  0: FLASHFS   0 127\r\nFlashFS size=8388608, usedSize=0\r\n"
    );
}

#[test]
fn info_partially_written() {
    let mut store = store_with(w25q64());
    run_write(&mut store, "0 Betaflight");
    let out = run_info(&mut store);
    assert_eq!(out, expected_info(&store));
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("FlashFS size=8388608, usedSize=10\r\n"),
        "{text}"
    );
}

#[test]
fn info_full_chip() {
    let mut store = full_store();
    let out = run_info(&mut store);
    assert_eq!(out, expected_info(&store));
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("FlashFS size=4096, usedSize=4096\r\n"),
        "{text}"
    );
}

#[test]
fn read_without_chip() {
    let mut store = store_without_chip();
    let out = run_read(&mut store, "0 32");
    assert_eq!(out, expected_read(&store, "flash_read", "0 32"));
    // flashfsReadLength liefert ohne Speicher 0 (src/main/io/flashfs.h:32).
    assert_eq!(out.as_slice(), b"Reading 32 bytes at 0:\r\n\r\n");
}

#[test]
fn read_missing_argument() {
    let mut store = store_with(w25q64());
    for args in ["", "0", "123"] {
        let out = run_read(&mut store, args);
        assert_eq!(
            out,
            expected_read(&store, "flash_read", args),
            "Args: {args:?}"
        );
        assert_eq!(
            out.as_slice(),
            b"###ERROR IN flash_read: INVALID ARGUMENT COUNT###\r\n"
        );
    }
}

#[test]
fn read_empty_chip() {
    let mut store = store_with(w25q64());
    // 40 Bytes in zwei Blöcken (32 + 8), lauter 0xFF.
    let out = run_read(&mut store, "0 40");
    assert_eq!(out, expected_read(&store, "flash_read", "0 40"));
    let mut expected = b"Reading 40 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(&[0xFF; 40]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(out, expected);
}

#[test]
fn read_partially_written() {
    let mut store = store_with(w25q64());
    run_write(&mut store, "0 Betaflight");
    let out = run_read(&mut store, "0 20");
    assert_eq!(out, expected_read(&store, "flash_read", "0 20"));
    let mut expected = b"Reading 20 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(b"Betaflight");
    expected.extend_from_slice(&[0xFF; 10]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(out, expected);
}

#[test]
fn read_full_chip() {
    let mut store = full_store();
    for args in ["0 16", "4080 32", "4096 8", "5000 8", "4090 32"] {
        let out = run_read(&mut store, args);
        assert_eq!(
            out,
            expected_read(&store, "flash_read", args),
            "Args: {args:?}"
        );
    }
    // Am Ende und dahinter liest C nichts mehr (flashfsReadLength, flashfs.h:32).
    assert_eq!(
        run_read(&mut store, "4096 8").as_slice(),
        b"Reading 8 bytes at 4096:\r\n\r\n"
    );
    assert_eq!(
        run_read(&mut store, "5000 8").as_slice(),
        b"Reading 8 bytes at 5000:\r\n\r\n"
    );
    // 4090 32: nur 6 Bytes bis zum Ende, dann bricht C ab.
    let out = run_read(&mut store, "4090 32");
    let mut expected = b"Reading 32 bytes at 4090:\r\n".to_vec();
    expected.extend_from_slice(&PAGE[..6]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(out, expected);
}

/// Rohbytes inklusive Null und Werten über 127 in der ersten Seite.
static RAW: [u8; 256] = {
    let mut b = [0xA5; 256];
    b[0] = 0x00;
    b[1] = 0x80;
    b[2] = 0xFF;
    b[3] = 0x7F;
    b
};

#[test]
fn read_raw_bytes() {
    let mut store = small_store();
    assert_eq!(store.program_page(0, &RAW), 256);
    let out = run_read(&mut store, "0 8");
    assert_eq!(out, expected_read(&store, "flash_read", "0 8"));
    let mut expected = b"Reading 8 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(&RAW[..8]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(out, expected);
}

#[test]
fn read_wrong_length() {
    let mut store = small_store();
    // Länge 0: die Schleife läuft nicht, nur Zeile und Zeilenende.
    assert_eq!(
        run_read(&mut store, "5 0").as_slice(),
        b"Reading 0 bytes at 5:\r\n\r\n"
    );
    // Negative Länge wird wie in C zu u32 und liest bis zum Ende des Speichers.
    let out = run_read(&mut store, "0 -5");
    assert_eq!(out, expected_read(&store, "flash_read", "0 -5"));
    assert_eq!(
        out.len(),
        b"Reading 4294967291 bytes at 0:\r\n".len() + 4096 + 2
    );
    // Negative Adresse: hinter dem Speicher, also nichts.
    assert_eq!(
        run_read(&mut store, "-1 32").as_slice(),
        b"Reading 32 bytes at 4294967295:\r\n\r\n"
    );
}

#[test]
fn write_missing_argument() {
    let mut store = store_with(w25q64());
    for args in ["", "123", "0x10"] {
        let out = run_write(&mut store, args);
        assert_eq!(out, expected_write("flash_write", args), "Args: {args:?}");
        assert_eq!(
            out.as_slice(),
            b"###ERROR IN flash_write: INVALID ARGUMENT COUNT###\r\n"
        );
    }
}

#[test]
fn write_then_read_back() {
    let mut store = store_with(w25q64());
    // Mehrere Leerzeichen: skipSpace überspringt sie alle (cli.c:1136).
    let out = run_write(&mut store, "5   spaced out");
    assert_eq!(out, expected_write("flash_write", "5   spaced out"));
    assert_eq!(out.as_slice(), b"Wrote 10 bytes at 5.\r\n");
    let back = run_read(&mut store, "5 10");
    assert_eq!(back, expected_read(&store, "flash_read", "5 10"));
    let mut expected = b"Reading 10 bytes at 5:\r\n".to_vec();
    expected.extend_from_slice(b"spaced out");
    expected.extend_from_slice(b"\r\n");
    assert_eq!(back, expected);
}

#[test]
fn write_on_full_chip() {
    let mut store = full_store();
    // NOR kennt nur das Löschen von Bits: das Muster bleibt erhalten (C rechnet
    // genauso, der Vergleich oben bildet das Original nach).
    let out = run_write(&mut store, "0 AB");
    assert_eq!(out, expected_write("flash_write", "0 AB"));
    assert_eq!(out.as_slice(), b"Wrote 2 bytes at 0.\r\n");
    let back = run_read(&mut store, "0 4");
    assert_eq!(back, expected_read(&store, "flash_read", "0 4"));
}

#[test]
fn write_at_end_and_negative_address() {
    let mut store = small_store();
    // Hinter dem Ende verwirft C die Daten (flashfsIsEOF), meldet aber voll.
    let out = run_write(&mut store, "70000 hi");
    assert_eq!(out, expected_write("flash_write", "70000 hi"));
    assert_eq!(out.as_slice(), b"Wrote 2 bytes at 70000.\r\n");
    // Negative Adresse wird wie in C zu u32.
    let out = run_write(&mut store, "-1 hi");
    assert_eq!(out, expected_write("flash_write", "-1 hi"));
    assert_eq!(out.as_slice(), b"Wrote 2 bytes at 4294967295.\r\n");
    // Beschrieben wurde nichts.
    let back = run_read(&mut store, "0 8");
    assert_eq!(back, expected_read(&store, "flash_read", "0 8"));
    let mut expected = b"Reading 8 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(&[0xFF; 8]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(back, expected);
}

#[test]
fn write_without_chip() {
    // Leerer Text: auch ohne Chip läuft C durch, es gibt nichts zu schreiben.
    let mut store = store_without_chip();
    let out = run_write(&mut store, "5 ");
    assert_eq!(out, expected_write("flash_write", "5 "));
    assert_eq!(out.as_slice(), b"Wrote 0 bytes at 5.\r\n");
    // Mit Text stürzt das Original ab: flashfsFlushSync wartet in
    // flashfsWriteBuffers auf flashIsReady, das den Nullzeiger vTable
    // dereferenziert (src/main/drivers/flash/flash.c:494) — Befund, siehe
    // Bericht. Die CLI-Schicht prüft wie in C nicht und reicht durch.
    let mut fake = FakeStore::default();
    let mut out = Capture::new();
    cmd_flash_write(&mut fake, &mut out, "flash_write", "5 abc");
    assert_eq!(out.bytes.as_slice(), b"Wrote 3 bytes at 5.\r\n");
    assert_eq!(fake.written, vec![(5u32, b"abc".to_vec())]);
}

#[test]
fn scan_empty_chip() {
    let mut store = small_store();
    let mut out = Capture::new();
    cmd_flash_scan(&mut store, &mut out, "flash_scan", "");
    assert_eq!(out.bytes, expected_scan(&store, "flash_scan"));
    assert_eq!(out.bytes.as_slice(), b"Verifying\r\nSuccess\r\n");
}

#[test]
fn scan_full_chip() {
    let mut store = full_store();
    let mut out = Capture::new();
    cmd_flash_scan(&mut store, &mut out, "flash_scan", "");
    assert_eq!(out.bytes, expected_scan(&store, "flash_scan"));
    assert_eq!(out.bytes.as_slice(), b"Verifying\r\nSuccess\r\n");
}

#[test]
fn scan_failure() {
    // Das C-Modell lässt keinen Fehlschlag zu, ohne in der Löschschleife von
    // flashfsVerifyEntireFlash zu hängen; der Fehlerzweig wird an der Attrappe
    // geprüft (cli.c:3412-3414).
    let mut fake = FakeStore {
        verify_result: false,
        ..FakeStore::default()
    };
    let mut out = Capture::new();
    cmd_flash_scan(&mut fake, &mut out, "flash_scan", "");
    assert_eq!(
        out.bytes.as_slice(),
        b"Verifying\r\n###ERROR IN flash_scan: Failed###\r\n"
    );
}

#[test]
fn erase_without_chip() {
    let mut store = store_without_chip();
    let out = run_erase(&mut store);
    assert_eq!(out, expected_erase(&store));
    assert!(
        out.is_empty(),
        "C kehrt ohne Ausgabe zurück (cli.c:3373-3375)"
    );
}

#[test]
fn erase_1_step() {
    // Chip-Erase, das sofort fertig ist: ein Punkt, dann Zeilenende und Done.
    let mut rust = erase_store(512, 0);
    let c = erase_store(512, 0);
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    assert_eq!(
        out.as_slice(),
        b"Erasing, please wait ... \r\n.\r\nDone.\r\n"
    );
}

#[test]
fn erase_121_steps() {
    // 120 Sektoren, sektorweise: 121 Punkte, noch kein Umbruch.
    let mut rust = erase_store(120, 40);
    let c = erase_store(120, 40);
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    let mut expected = b"Erasing, please wait ... \r\n".to_vec();
    expected.extend_from_slice(&[b'.'; 121]);
    expected.extend_from_slice(b"\r\nDone.\r\n");
    assert_eq!(out, expected);
}

#[test]
fn erase_122_steps() {
    // 121 Sektoren: nach dem 122. Punkt bricht C die Zeile um (cli.c:3392),
    // das Ende setzt ein weiteres Zeilenende — eine Leerzeile bleibt.
    let mut rust = erase_store(121, 40);
    let c = erase_store(121, 40);
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    let mut expected = b"Erasing, please wait ... \r\n".to_vec();
    expected.extend_from_slice(&[b'.'; 122]);
    expected.extend_from_slice(b"\r\n\r\nDone.\r\n");
    assert_eq!(out, expected);
}

#[test]
fn erase_300_steps() {
    // 299 Sektoren: 122 + 122 + 56 Punkte auf drei Zeilen.
    let mut rust = erase_store(299, 40);
    let c = erase_store(299, 40);
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    let mut expected = b"Erasing, please wait ... \r\n".to_vec();
    expected.extend_from_slice(&[b'.'; 122]);
    expected.extend_from_slice(b"\r\n");
    expected.extend_from_slice(&[b'.'; 122]);
    expected.extend_from_slice(b"\r\n");
    expected.extend_from_slice(&[b'.'; 56]);
    expected.extend_from_slice(b"\r\nDone.\r\n");
    assert_eq!(out, expected);
}

#[test]
fn erase_throttle() {
    // Höchstens alle 100 ms ein Schritt (C: delay(100) in der Schleife).
    let mut fake = FakeStore {
        supported: true,
        ready_after_steps: 2,
        ..FakeStore::default()
    };
    let mut out = Capture::new();
    let mut progress = cmd_flash_erase(&mut fake, &mut out, "flash_erase", "").expect("FlashFS");
    assert!(!progress.step(&mut fake, 0, &mut out));
    assert_eq!(fake.steps, 1);
    // Innerhalb von 100 ms passiert nichts.
    assert!(!progress.step(&mut fake, 50, &mut out));
    assert!(!progress.step(&mut fake, 99, &mut out));
    assert_eq!(fake.steps, 1);
    assert_eq!(out.bytes.as_slice(), b"Erasing, please wait ... \r\n.");
    assert!(!progress.step(&mut fake, 100, &mut out));
    assert_eq!(fake.steps, 2);
    assert!(progress.step(&mut fake, 200, &mut out));
    assert_eq!(
        out.bytes.as_slice(),
        b"Erasing, please wait ... \r\n..\r\nDone.\r\n"
    );
    // Ist es fertig, bleibt es fertig.
    assert!(progress.step(&mut fake, 300, &mut out));
}

#[test]
fn erase_clears_written() {
    let mut rust = store_with(w25q64());
    let mut c = store_with(w25q64());
    run_write(&mut rust, "0 Betaflight");
    run_write(&mut c, "0 Betaflight");
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    // Danach ist der Speicher leer.
    let back = run_read(&mut rust, "0 10");
    assert_eq!(back, expected_read(&rust, "flash_read", "0 10"));
    let mut expected = b"Reading 10 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(&[0xFF; 10]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(back, expected);
}

#[test]
fn erase_full_chip() {
    let mut rust = full_store();
    let c = full_store();
    let out = run_erase(&mut rust);
    assert_eq!(out, expected_erase(&c));
    let back = run_read(&mut rust, "0 16");
    assert_eq!(back, expected_read(&rust, "flash_read", "0 16"));
    let mut expected = b"Reading 16 bytes at 0:\r\n".to_vec();
    expected.extend_from_slice(&[0xFF; 16]);
    expected.extend_from_slice(b"\r\n");
    assert_eq!(back, expected);
}
