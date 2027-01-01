// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/flashfs.c und
// src/main/drivers/flash/flash.c
//! Verbindung zwischen einem erkannten Flash-Baustein und der App:
//! [`LogFlash`] legt das Dateisystem [`FlashFs`] über den Baustein und
//! erfüllt damit [`DataFlash`], die Schnittstelle, über die Betaflight App
//! (MSP) und Befehlszeile (`bf_cli::flash`) mit dem echten Speicher
//! arbeiten. Das Einsetzen in die Firmware macht eine spätere Aufgabe.

use crate::dataflash::DataFlash;
use bf_cli::flash::Geometry;
use bf_drivers::flash::flashfs::FlashFs;
use bf_drivers::flash::{FlashChip, FlashType};
use bf_hal_api::spi::SpiDevice;

/// Frist für das Warten auf das Löschen in [`DataFlash::verify`].
/// C wartet in `flashfsVerifyEntireFlash` ohne Ende
/// (`while (!flashfsIsReady())`, flashfs.c:711); wie bei F-057 endet das
/// Warten hier nach 400 s mit `false`.
const VERIFY_ERASE_TIMEOUT_MS: u32 = 400_000;

/// Bytes je Prüfszeile in [`DataFlash::verify`].
/// C: `bufferSize` in flashfsVerifyEntireFlash (flashfs.c:720).
const VERIFY_LINE_LEN: usize = 32;

/// Datenspeicher der Aufzeichnung auf einem echten Baustein:
/// das Dateisystem und der Bus, an dem der Baustein hängt.
///
/// C: `flashfs*` (src/main/io/flashfs.c) über `flashDevice`
/// (src/main/drivers/flash/flash.c).
pub struct LogFlash<F: FlashChip, B: SpiDevice> {
    fs: FlashFs<F>,
    bus: B,
}

impl<F: FlashChip, B: SpiDevice> LogFlash<F, B> {
    /// `chip` kommt aus `detect` und ist eingerichtet.
    ///
    /// C: `flashfsInit` (src/main/io/flashfs.c:689)
    pub fn new(chip: F, bus: B) -> Self {
        let mut bus = bus;
        let fs = FlashFs::new(chip, &mut bus);
        Self { fs, bus }
    }

    /// Dateisystem und Bus, für die Aufzeichnung.
    pub fn fs(&mut self) -> (&mut FlashFs<F>, &mut B) {
        (&mut self.fs, &mut self.bus)
    }
}

impl<F: FlashChip, B: SpiDevice> DataFlash for LogFlash<F, B> {
    /// C: `flashfsIsSupported` (src/main/io/flashfs.c:233)
    fn supported(&self) -> bool {
        self.fs.is_supported()
    }

    /// C: `flashfsIsReady` (src/main/io/flashfs.c:221)
    fn ready(&mut self) -> bool {
        self.fs.is_ready(&mut self.bus)
    }

    /// Sektoren der Partition FLASHFS: die nutzbaren Sektoren ab 0.
    /// C: `FLASH_PARTITION_SECTOR_COUNT` (src/main/io/flashfs.c, flash.h)
    fn sectors(&self) -> u32 {
        u32::from(self.fs.chip().usable_sectors())
    }

    /// C: `flashfsGetSize` (src/main/io/flashfs.c:238)
    fn size(&self) -> u32 {
        self.fs.size()
    }

    /// C: `flashfsGetOffset` (src/main/io/flashfs.c:387)
    fn offset(&self) -> u32 {
        self.fs.offset()
    }

    /// C: `flashfsReadAbs` (src/main/io/flashfs.c:573). Bei NAND endet das
    /// Lesen an der Seitengrenze; das bleibt so, die Aufrufer lesen weiter.
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        self.fs.read_abs(&mut self.bus, address, buf)
    }

    /// C: `flashGetGeometry` (src/main/drivers/flash/flash.c:635) mit
    /// `flashTypeGetName` (flash.c:644); `None`, wenn `totalSize` 0 ist.
    /// Die Geometrie meldet alle Sektoren, nicht nur die nutzbaren.
    fn geometry(&self) -> Option<Geometry> {
        let g = self.fs.chip().geometry();
        if g.total_size == 0 {
            return None;
        }
        // C: `flashTypeGetName`; der Fall "UNKNOWN" ist hier nicht
        // erreichbar, weil `FlashType` nur die drei Fälle kennt.
        let type_name = match g.flash_type {
            FlashType::Nor => "NOR",
            FlashType::Nand => "NAND",
            FlashType::Fram => "FRAM",
        };
        Some(Geometry {
            type_name,
            sectors: g.sectors,
            sector_size: g.sector_size,
            pages_per_sector: g.pages_per_sector,
            page_size: g.page_size,
            total_size: g.total_size,
            jedec_id: g.jedec_id,
        })
    }

    /// C: `flashPartitionFindByIndex` (src/main/drivers/flash/flash.c:737)
    /// mit `flashPartitionGetTypeName` (flash.c:772): genau eine Partition
    /// `"FLASHFS  "` über die nutzbaren Sektoren ab 0, letzter Sektor
    /// inklusiv; hinter der letzten Partition `None`. Weitere Partitionen
    /// gibt es auf unseren Boards nicht (C: `flashConfigurePartitions`,
    /// flash.c:671).
    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)> {
        if index != 0 {
            return None;
        }
        let usable = u32::from(self.fs.chip().usable_sectors());
        if usable == 0 {
            return None;
        }
        Some(("FLASHFS  ", 0, usable - 1))
    }

    /// C: `flashfsEraseCompletely` (src/main/io/flashfs.c:168)
    fn erase_all(&mut self) {
        self.fs.erase_all(&mut self.bus);
    }

    /// C: `flashfsEraseAsync` (src/main/io/flashfs.c:461)
    fn erase_step(&mut self) {
        self.fs.erase_async(&mut self.bus);
    }

    /// C: `flashfsSeekAbs` (flashfs.c:489), `flashfsWrite(…, true)`
    /// (flashfs.c:529), `flashfsFlushSync` (flashfs.c:436)
    fn write(&mut self, address: u32, data: &[u8]) {
        self.fs.seek_abs(&mut self.bus, address);
        self.fs.write(&mut self.bus, data, true);
        self.fs.flush_sync(&mut self.bus);
    }

    /// C: `flashfsVerifyEntireFlash` (src/main/io/flashfs.c:707): ganzen
    /// Speicher löschen, mit `%08x >> **0123456789ABCDEF**` je 32 Byte
    /// beschreiben, `close`, zurücklesen und vergleichen. Die LED
    /// (`LED0_TOGGLE`) entfällt.
    fn verify(&mut self) -> bool {
        self.fs.erase_all(&mut self.bus);
        // C: `while (!flashfsIsReady()) { flashfsEraseAsync(); delay(100); }`
        // (flashfs.c:711) wartet ohne Ende; hier endet das Warten nach
        // 400 s mit `false` (siehe VERIFY_ERASE_TIMEOUT_MS).
        let start = self.bus.now_ms();
        loop {
            if self.fs.is_ready(&mut self.bus) {
                break;
            }
            if self.bus.now_ms().wrapping_sub(start) >= VERIFY_ERASE_TIMEOUT_MS {
                return false;
            }
            self.fs.erase_async(&mut self.bus);
            self.bus.delay_ms(100);
        }

        self.fs.seek_abs(&mut self.bus, 0);
        let test_limit = self.fs.size();

        let mut line = [0u8; VERIFY_LINE_LEN];
        let mut address = 0u32;
        while address < test_limit {
            verify_line(address, &mut line);
            self.fs.write(&mut self.bus, &line, true);
            // Don't overwrite the buffer if the FLASH is busy writing
            self.fs.flush_sync(&mut self.bus);
            address = address.wrapping_add(VERIFY_LINE_LEN as u32);
        }
        self.fs.close(&mut self.bus);

        self.fs.seek_abs(&mut self.bus, 0);

        let mut failures = 0u32;
        let mut address = 0u32;
        while address < test_limit {
            verify_line(address, &mut line);
            // C: memset(buffer, 0, sizeof(buffer))
            let mut buffer = [0u8; VERIFY_LINE_LEN];
            let bytes_read = self.fs.read_abs(&mut self.bus, address, &mut buffer);
            // C: strncmp(buffer, expectedBuffer, bufferSize) != 0 oder
            // bytesRead != bufferSize; da die Zeile kein Nullbyte enthält,
            // ist der Vergleich ganzer 32 Byte gleichwertig.
            if bytes_read != VERIFY_LINE_LEN || buffer != line {
                failures = failures.wrapping_add(1);
            }
            address = address.wrapping_add(VERIFY_LINE_LEN as u32);
        }
        failures == 0
    }
}

/// Baut die Prüfszeile `%08x >> **0123456789ABCDEF**` ohne `format!`.
///
/// C: `tfp_sprintf(buffer, "%08x >> **0123456789ABCDEF**", address)` in
/// flashfsVerifyEntireFlash (src/main/io/flashfs.c:725 und :741)
fn verify_line(address: u32, out: &mut [u8; VERIFY_LINE_LEN]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, slot) in out.iter_mut().take(8).enumerate() {
        // Durch die Maske ist der Index kleiner als 16.
        *slot = HEX[((address >> (28 - 4 * i as u32)) & 0xF) as usize];
    }
    out[8..].copy_from_slice(b" >> **0123456789ABCDEF**");
}
