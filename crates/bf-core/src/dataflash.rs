// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/flashfs.c und
// src/main/drivers/flash/flash.h
//! Datenspeicher der Aufzeichnung in `bf-core`.
//!
//! [`DataFlash`] ist die Schnittstelle, die die Firmware für den Speicher
//! bereitstellt; sie vereinigt, was [`LogStore`] (MSP-Übersicht und -Lesen,
//! `bf_io::blackbox::download`) und [`FlashStore`] (CLI-Befehle,
//! `bf_cli::flash`) zusammen brauchen, jede Methode genau einmal. Die
//! kleinen Adapter [`LogStoreAdapter`] und [`FlashStoreAdapter`] erfüllen
//! die beiden Traits damit. `None` in `App::data_flash` verhält sich wie
//! ein Board ohne Chip ([`NoFlash`]).

use crate::app::App;
use bf_cli::flash::{FlashStore, Geometry};
use bf_io::blackbox::download::LogStore;

/// Datenspeicher der Aufzeichnung, wie ihn die Firmware bereitstellt.
///
/// C: `flashfs*` (src/main/io/flashfs.c) und `flashGeometry_t` /
/// `flashPartition_t` (src/main/drivers/flash/flash.h).
pub trait DataFlash {
    /// C: `flashfsIsSupported` (`flashfs.c:233`).
    fn supported(&self) -> bool;
    /// C: `flashfsIsReady` (`flashfs.c:221`).
    fn ready(&mut self) -> bool;
    /// Sektoren der Partition FLASHFS.
    /// C: `FLASH_PARTITION_SECTOR_COUNT` (`flashfs.c`, `flash.h`).
    fn sectors(&self) -> u32;
    /// C: `flashfsGetSize` (`flashfs.c:238`).
    fn size(&self) -> u32;
    /// C: `flashfsGetOffset` (`flashfs.c`): belegte Bytes auf dem Volume.
    fn offset(&self) -> u32;
    /// C: `flashfsReadAbs`; gelesene Bytes, höchstens `buf.len()`.
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize;
    /// C: `flashGetGeometry` mit `flashTypeGetName`; `None`: kein Chip
    /// erkannt (C: `totalSize` 0).
    fn geometry(&self) -> Option<Geometry>;
    /// Name, erster und letzter Sektor; `None` hinter der letzten
    /// Partition. Der Name ist wie in C mit Leerzeichen aufgefüllt.
    /// C: `flashPartitionFindByIndex` mit `flashPartitionGetTypeName`.
    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)>;
    /// C: `flashfsEraseCompletely` (`flashfs.c:168`): Löschen starten.
    fn erase_all(&mut self);
    /// C: `flashfsEraseAsync` (`flashfs.c:461`): ein Schritt des Löschens.
    fn erase_step(&mut self);
    /// C: `flashfsSeekAbs`, `flashfsWrite(…, true)`, `flashfsFlushSync`.
    fn write(&mut self, address: u32, data: &[u8]);
    /// C: `flashfsVerifyEntireFlash`.
    fn verify(&mut self) -> bool;
}

/// Ersatz für ein Board ohne Chip: `None` in `App::data_flash` verhält
/// sich über diesen Speicher wie im Original, in dem `flashfsIsSupported`
/// falsch ist (Übersicht mit lauter Nullen, `flash_info` meldet
/// «Flash not available (no flash chip detected)»).
pub struct NoFlash;

impl DataFlash for NoFlash {
    fn supported(&self) -> bool {
        false
    }

    fn ready(&mut self) -> bool {
        // C: `flashfsIsReady` ist ohne `flashfsIsSupported` falsch.
        false
    }

    fn sectors(&self) -> u32 {
        0
    }

    fn size(&self) -> u32 {
        0
    }

    fn offset(&self) -> u32 {
        0
    }

    fn read(&mut self, _address: u32, _buf: &mut [u8]) -> usize {
        0
    }

    fn geometry(&self) -> Option<Geometry> {
        None
    }

    fn partition(&self, _index: usize) -> Option<(&'static str, u32, u32)> {
        None
    }

    fn erase_all(&mut self) {}

    fn erase_step(&mut self) {}

    fn write(&mut self, _address: u32, _data: &[u8]) {}

    fn verify(&mut self) -> bool {
        false
    }
}

/// Erfüllt [`LogStore`] über [`DataFlash`] (C: `flashfs*` in `msp.c`).
pub struct LogStoreAdapter<'a>(pub &'a mut dyn DataFlash);

impl LogStore for LogStoreAdapter<'_> {
    fn supported(&self) -> bool {
        self.0.supported()
    }

    fn ready(&mut self) -> bool {
        self.0.ready()
    }

    fn sectors(&self) -> u32 {
        self.0.sectors()
    }

    fn size(&self) -> u32 {
        self.0.size()
    }

    fn offset(&self) -> u32 {
        self.0.offset()
    }

    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        self.0.read(address, buf)
    }
}

/// Erfüllt [`FlashStore`] über [`DataFlash`] (C: `flashfs*`/`flash*` in
/// `cli.c`).
pub struct FlashStoreAdapter<'a>(pub &'a mut dyn DataFlash);

impl FlashStore for FlashStoreAdapter<'_> {
    fn geometry(&self) -> Option<Geometry> {
        self.0.geometry()
    }

    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)> {
        self.0.partition(index)
    }

    fn supported(&self) -> bool {
        self.0.supported()
    }

    fn used(&self) -> u32 {
        self.0.offset()
    }

    fn log_sectors(&self) -> u32 {
        self.0.sectors()
    }

    fn ready(&mut self) -> bool {
        self.0.ready()
    }

    fn erase_all(&mut self) {
        self.0.erase_all()
    }

    fn erase_step(&mut self) {
        self.0.erase_step()
    }

    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        self.0.read(address, buf)
    }

    fn write(&mut self, address: u32, data: &[u8]) {
        self.0.write(address, data)
    }

    fn verify(&mut self) -> bool {
        self.0.verify()
    }
}

/// Führt `f` mit einem [`LogStore`] über dem Datenspeicher der App aus;
/// `None` verhält sich wie ein Board ohne Chip ([`NoFlash`]). Die
/// Closure bekommt den Adapter konkret, weil `bf_io::blackbox::download`
/// `impl LogStore` statt `dyn LogStore` erwartet.
pub fn with_log_store<R>(app: &mut App, f: impl FnOnce(&mut LogStoreAdapter<'_>) -> R) -> R {
    match app.data_flash.as_deref_mut() {
        Some(df) => f(&mut LogStoreAdapter(df)),
        None => {
            let mut no = NoFlash;
            f(&mut LogStoreAdapter(&mut no))
        }
    }
}

/// Führt `f` mit einem [`FlashStore`] über dem Datenspeicher der App aus;
/// `None` verhält sich wie ein Board ohne Chip ([`NoFlash`]).
pub fn with_flash_store<R>(app: &mut App, f: impl FnOnce(&mut dyn FlashStore) -> R) -> R {
    match app.data_flash.as_deref_mut() {
        Some(df) => f(&mut FlashStoreAdapter(df)),
        None => {
            let mut no = NoFlash;
            f(&mut FlashStoreAdapter(&mut no))
        }
    }
}
