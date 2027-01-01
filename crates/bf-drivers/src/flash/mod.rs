// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash.h und flash_impl.h
//! Flash-Speicher für den Flugschreiber. Jeder Baustein ist ein [`FlashChip`]; den Bus bekommt er bei jedem Aufruf.

pub mod detect;
pub mod flashfs;
pub mod fm25v02a;
pub mod m25p16;
pub mod w25m;
pub mod w25n;

use bf_hal_api::spi::SpiDevice;

/// C: `flashType_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlashType {
    #[default]
    Nor,
    Nand,
    Fram,
}

/// C: `flashGeometry_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    pub sectors: u16,
    pub page_size: u16,
    pub sector_size: u32,
    pub total_size: u32,
    pub pages_per_sector: u16,
    pub flash_type: FlashType,
    pub jedec_id: u32,
}

/// Ein Speicherbaustein, C: `flashVTable_t`.
///
/// Schreiben läuft im Hintergrund: [`FlashChip::program`] beginnt, [`FlashChip::written`] meldet genau einmal das
/// Ende. In C ruft dafür der DMA-Interrupt einen Rückruf auf. Alle Wartezeiten sind begrenzt (F-057).
pub trait FlashChip {
    fn geometry(&self) -> &Geometry;

    /// Sektoren ab 0, die der Flugschreiber benutzen darf. Bei NAND liegt dahinter die Reserve für defekte Blöcke.
    fn usable_sectors(&self) -> u16 {
        self.geometry().sectors
    }

    /// Takt, Schutzbits und Adressbreite einstellen, einmal nach dem Erkennen.
    fn configure<B: SpiDevice>(&mut self, bus: &mut B);

    /// Der Baustein nimmt Befehle an. `false` auch, solange noch gesendet wird.
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool;

    /// Wartet, bis der Baustein bereit ist. `false`: Frist abgelaufen.
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool;

    /// Beginnt den Sektor zu löschen, in dem `address` liegt.
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32);

    /// Beginnt den ganzen Baustein zu löschen.
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B);

    /// Beginnt ein oder zwei Stücke ab `address` zu schreiben. Sie müssen in eine Seite passen, dafür sorgt der
    /// Aufrufer ([`limit_to_page`]). Vorher muss [`FlashChip::written`] das vorige Ende gemeldet haben. Liefert die angenommenen Bytes; 0: nichts begonnen, `written` meldet dann nichts.
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32;

    /// Das begonnene Schreiben ist gesendet: einmal `Some(Bytes)`, sonst `None`.
    ///
    /// C: `fdevice->callback(fdevice->bytesWritten)`
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32>;

    /// Schreibt gepufferte Daten einer angefangenen Seite (nur NAND).
    fn flush<B: SpiDevice>(&mut self, _bus: &mut B) {}

    /// Liest ab `address`. Liefert die gelesenen Bytes, bei NAND höchstens bis zum Seitenende.
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize;
}

/// Kürzt die Stücke so, dass sie die Seite (FRAM: den Speicher) nicht verlassen.
///
/// C: src/main/drivers/flash/flash.c:576 (flashPageProgramContinue)
pub fn limit_to_page<'a>(g: &Geometry, address: u32, parts: [&'a [u8]; 2]) -> [&'a [u8]; 2] {
    let room = match g.flash_type {
        FlashType::Fram => g.total_size.saturating_sub(address),
        _ => match address.checked_rem(u32::from(g.page_size)) {
            Some(used) => u32::from(g.page_size) - used,
            None => 0,
        },
    } as usize;
    let [a, b] = parts;
    let a = a.get(..room).unwrap_or(a);
    let rest = room - a.len();
    [a, b.get(..rest).unwrap_or(b)]
}
