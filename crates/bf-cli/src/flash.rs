// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `flash_info`, `flash_erase`, `flash_read`, `flash_scan` und `flash_write`:
//! Auskunft über den Datenspeicher der Aufzeichnung und Zugriff auf seine Rohbytes.
//!
//! `bf-cli` hängt nicht von `bf-drivers` ab; [`FlashStore`] beschreibt, was die
//! Befehle vom Speicher brauchen. Das Löschen blockiert nicht: [`EraseProgress`]
//! ersetzt die Warteschleife mit `delay(100)` des Originals.
//!
//! Die Argumente kommen aus der Shell als druckbare ASCII-Zeichen
//! (`shell.rs`), darin endet ein C-String nie vorzeitig an einer Null;
//! `text.len()` entspricht damit `strlen(text)`.

use crate::print::{print_error_line, print_line, print_linefeed, Out};
use crate::section::{atoi, count_error, printf_line};

/// C: `FLASH_MAX_PARTITIONS` (src/main/drivers/flash/flash.h:105):
/// Zahl der Partitionstypen, zugleich obere Grenze der Partitionstabelle.
const FLASH_MAX_PARTITIONS: usize = 6;

/// C: `flashGeometry_t` zusammen mit `flashTypeGetName`
/// (src/main/drivers/flash/flash.h:44, src/main/drivers/flash/flash.c:644).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// C: `flashTypeGetName(layout->flashType)`: "NOR", "NAND", "FRAM" oder "UNKNOWN".
    pub type_name: &'static str,
    /// C: `sectors`
    pub sectors: u16,
    /// C: `sectorSize`
    pub sector_size: u32,
    /// C: `pagesPerSector`
    pub pages_per_sector: u16,
    /// C: `pageSize`
    pub page_size: u16,
    /// C: `totalSize`
    pub total_size: u32,
    /// C: `jedecId`
    pub jedec_id: u32,
}

/// Was die Befehle vom Datenspeicher brauchen. C: `flashGeometry_t`, `flashfs*`
/// (src/main/drivers/flash/flash.h, src/main/io/flashfs.c).
pub trait FlashStore {
    /// `None`: kein Chip erkannt (C: `totalSize` 0).
    fn geometry(&self) -> Option<Geometry>;
    /// Name, erster und letzter Sektor; `None` hinter der letzten Partition.
    /// Der Name ist wie in C mit Leerzeichen aufgefüllt (`"FLASHFS  "`).
    /// C: `flashPartitionFindByIndex` mit `flashPartitionGetTypeName`.
    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)>;
    /// C: `flashfsIsSupported`
    fn supported(&self) -> bool;
    /// C: `flashfsGetOffset`
    fn used(&self) -> u32;
    /// Sektoren der Partition FLASHFS. Wird nur bei vorhandener Geometrie
    /// gefragt; C dereferenziert die Partition dort ohne Prüfung.
    fn log_sectors(&self) -> u32;
    /// C: `flashfsIsReady`
    fn ready(&mut self) -> bool;
    /// C: `flashfsEraseCompletely`
    fn erase_all(&mut self);
    /// C: `flashfsEraseAsync`
    fn erase_step(&mut self);
    /// C: `flashfsReadAbs`: liest höchstens so viele Bytes, wie der Puffer fasst.
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize;
    /// C: `flashfsSeekAbs`, `flashfsWrite(…, true)`, `flashfsFlushSync`
    fn write(&mut self, address: u32, data: &[u8]);
    /// C: `flashfsVerifyEntireFlash`
    fn verify(&mut self) -> bool;
}

/// C: `cliFlashInfo` (src/main/cli/cli.c:3329).
#[inline(never)]
pub fn cmd_flash_info(store: &mut dyn FlashStore, out: &mut dyn Out, _name: &str, _args: &str) {
    let Some(layout) = store.geometry() else {
        print_line(out, "Flash not available (no flash chip detected)");
        return;
    };
    if layout.total_size == 0 {
        print_line(out, "Flash not available (no flash chip detected)");
        return;
    }
    printf_line(
        out,
        format_args!(
            "Flash type={}, sectors={}, sectorSize={}, pagesPerSector={}, pageSize={}, totalSize={} JEDEC ID=0x{:08x}",
            layout.type_name,
            layout.sectors,
            layout.sector_size,
            layout.pages_per_sector,
            layout.page_size,
            layout.total_size,
            layout.jedec_id
        ),
    );
    for index in 0..FLASH_MAX_PARTITIONS {
        if index == 0 {
            print_line(out, "Partitions:");
        }
        let Some((name, first, last)) = store.partition(index) else {
            break;
        };
        printf_line(
            out,
            format_args!("  {}: {} {} {}", index, name, first, last),
        );
    }
    // C: #ifdef USE_FLASHFS (src/main/cli/cli.c:3357): Bei totalSize > 0 legt
    // flashConfigurePartitions die Partition FLASHFS immer an.
    printf_line(
        out,
        format_args!(
            "FlashFS size={}, usedSize={}",
            store.log_sectors().wrapping_mul(layout.sector_size),
            store.used()
        ),
    );
}

/// Zustand der Warteschleife von `cliFlashErase`. C: die lokalen Variablen
/// `i` und die Schleife in src/main/cli/cli.c:3368.
pub struct EraseProgress {
    /// C: `i`: Zahl der Punkte auf der aktuellen Zeile.
    dots: u32,
    /// Zeitpunkt des letzten Schritts; `None`, solange noch keiner lief.
    last_ms: Option<u32>,
    done: bool,
}

impl EraseProgress {
    /// C: `cliFlashErase` (src/main/cli/cli.c:3368) bis zum Eintritt in die
    /// Warteschleife. `None`: kein FlashFS — C kehrt ohne jede Ausgabe zurück.
    pub fn start(store: &mut dyn FlashStore, out: &mut dyn Out) -> Option<Self> {
        if !store.supported() {
            return None;
        }
        // C: #ifndef MINIMAL_CLI
        print_line(out, "Erasing, please wait ... ");
        out.flush();
        store.erase_all();
        Some(Self {
            dots: 0,
            last_ms: None,
            done: false,
        })
    }

    /// Ein Durchlauf der Warteschleife aus C. Wie das `delay(100)` dort läuft
    /// höchstens alle 100 ms einer, der erste sofort. `true`: fertig — den
    /// Signalton (`beeper(BEEPER_BLACKBOX_ERASE)`) gibt der Aufrufer aus.
    pub fn step(&mut self, store: &mut dyn FlashStore, now_ms: u32, out: &mut dyn Out) -> bool {
        if self.done {
            return true;
        }
        if let Some(last) = self.last_ms {
            if now_ms.wrapping_sub(last) < 100 {
                return false;
            }
        }
        self.last_ms = Some(now_ms);
        if store.ready() {
            print_linefeed(out);
            print_line(out, "Done.");
            self.done = true;
            return true;
        }
        store.erase_step();
        out.put(b'.');
        // C: `if (i++ > 120) { i = 0; cliPrintLinefeed(); }`
        let previous = self.dots;
        self.dots = self.dots.wrapping_add(1);
        if previous > 120 {
            self.dots = 0;
            print_linefeed(out);
        }
        out.flush();
        false
    }
}

/// C: `cliFlashErase` (src/main/cli/cli.c:3368). Startet das Löschen und gibt
/// den Zustand für die Warteschleife zurück; `None`, wenn kein FlashFS
/// vorhanden ist (C kehrt dann still zurück).
#[inline(never)]
pub fn cmd_flash_erase(
    store: &mut dyn FlashStore,
    out: &mut dyn Out,
    _name: &str,
    _args: &str,
) -> Option<EraseProgress> {
    EraseProgress::start(store, out)
}

/// C: `cliFlashVerify` (src/main/cli/cli.c:3406), Befehl `flash_scan`.
#[inline(never)]
pub fn cmd_flash_scan(store: &mut dyn FlashStore, out: &mut dyn Out, name: &str, _args: &str) {
    print_line(out, "Verifying");
    if store.verify() {
        print_line(out, "Success");
    } else {
        print_error_line(out, name, "Failed");
    }
}

/// C: `cliFlashWrite` (src/main/cli/cli.c:3418).
#[inline(never)]
pub fn cmd_flash_write(store: &mut dyn FlashStore, out: &mut dyn Out, name: &str, args: &str) {
    // C: `atoi(cmdline)` auf der ganzen Zeile, als uint32_t.
    let address = atoi(args) as u32;
    // C: `strchr(cmdline, ' ')` und `skipSpace(text + 1)` (src/main/cli/cli.c:1136):
    // skipSpace überspringt nur Leerzeichen.
    let Some(at) = args.find(' ') else {
        count_error(out, name);
        return;
    };
    let text = args
        .get(at + 1..)
        .unwrap_or_default()
        .trim_start_matches(' ');
    store.write(address, text.as_bytes());
    printf_line(
        out,
        format_args!("Wrote {} bytes at {}.", text.len(), address),
    );
}

/// C: `cliFlashRead` (src/main/cli/cli.c:3435).
#[inline(never)]
pub fn cmd_flash_read(store: &mut dyn FlashStore, out: &mut dyn Out, name: &str, args: &str) {
    let mut address = atoi(args) as u32;
    // C: `strchr(cmdline, ' ')` — der Zeiger steht auf dem Leerzeichen, `atoi`
    // überspringt es.
    let Some(at) = args.find(' ') else {
        count_error(out, name);
        return;
    };
    let mut length = atoi(args.get(at..).unwrap_or_default()) as u32;
    printf_line(
        out,
        format_args!("Reading {} bytes at {}:", length, address),
    );
    let mut buffer = [0u8; 32];
    while length > 0 {
        // C: `length < sizeof(buffer) ? length : sizeof(buffer)`
        let want = if length < buffer.len() as u32 {
            length as usize
        } else {
            buffer.len()
        };
        // Vertrag von FlashStore::read: höchstens `want` Bytes. Die Begrenzung
        // auf die Puffergrösse verhindert jeden Zugriff ausserhalb.
        let read = store.read(address, &mut buffer[..want]).min(want);
        for &byte in buffer[..read].iter() {
            out.put(byte);
        }
        length = length.saturating_sub(read as u32);
        address = address.wrapping_add(read as u32);
        if read == 0 {
            // C: Ende des Speichers oder etwas Fatales.
            break;
        }
    }
    print_linefeed(out);
}
