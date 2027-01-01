// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash.c
//! Erkennen des Flash-Speichers am SPI und Einrichtung des Treibers in der Reihenfolge
//! von `flashSpiInit` und `flashDeviceInit`. Der Aufrufer besitzt den Baustein und reicht
//! ihm den Bus bei jedem Aufruf weiter.

use super::fm25v02a::Fm25v02a;
use super::m25p16::M25p16;
use super::w25m::W25m;
use super::w25n::W25n;
use super::{FlashChip, Geometry};
use bf_hal_api::spi::SpiDevice;

/// Höchster Takt für die Suche (C: `FLASH_MAX_SPI_INIT_CLK`)
const FLASH_MAX_SPI_INIT_CLK: u32 = 5_000_000;

/// Befehl, der die Kennung liefert (C: `FLASH_INSTRUCTION_RDID`)
const FLASH_INSTRUCTION_RDID: u8 = 0x9F;

/// Länge der vollständigen Kennung des F-RAM (C: `FM25V02A_DEVICE_ID_LENGTH`)
const FM25V02A_DEVICE_ID_LENGTH: usize = 9;

/// Kennung des Gehäuses W25M512 (C: `JEDEC_ID_WINBOND_W25M512`)
const JEDEC_ID_WINBOND_W25M512: u32 = 0xEF7119;
/// Kennung des Gehäuses W25M02G (C: `JEDEC_ID_WINBOND_W25M02G`)
const JEDEC_ID_WINBOND_W25M02G: u32 = 0xEFAB21;

/// Ein erkannter Speicherbaustein mit seinem Treiber (C: `flashDevice` mit seiner `vTable`).
pub enum Flash {
    /// C: `m25p16_vTable`
    M25p16(M25p16),
    /// C: `fm25v02a_vTable`
    Fm25v02a(Fm25v02a),
    /// C: `w25m_vTable` mit zwei NOR-Bausteinen
    W25m512(W25m<M25p16>),
    /// C: `w25n_vTable`
    W25n(W25n),
    /// C: `w25m_vTable` mit zwei NAND-Bausteinen
    W25m02g(W25m<W25n>),
}

impl FlashChip for Flash {
    /// C: `flashGetGeometry` (flash.c:635)
    fn geometry(&self) -> &Geometry {
        match self {
            Self::M25p16(d) => d.geometry(),
            Self::Fm25v02a(d) => d.geometry(),
            Self::W25m512(d) => d.geometry(),
            Self::W25n(d) => d.geometry(),
            Self::W25m02g(d) => d.geometry(),
        }
    }

    /// C: `flashGetGeometry` mit der Partition für defekte Blöcke (flash.c:635)
    fn usable_sectors(&self) -> u16 {
        match self {
            Self::M25p16(d) => d.usable_sectors(),
            Self::Fm25v02a(d) => d.usable_sectors(),
            Self::W25m512(d) => d.usable_sectors(),
            Self::W25n(d) => d.usable_sectors(),
            Self::W25m02g(d) => d.usable_sectors(),
        }
    }

    /// C: `flashDevice.vTable->configure` (flash.c:483)
    fn configure<B: SpiDevice>(&mut self, bus: &mut B) {
        match self {
            Self::M25p16(d) => d.configure(bus),
            Self::Fm25v02a(d) => d.configure(bus),
            Self::W25m512(d) => d.configure(bus),
            Self::W25n(d) => d.configure(bus),
            Self::W25m02g(d) => d.configure(bus),
        }
    }

    /// C: `flashIsReady` (flash.c:494)
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        match self {
            Self::M25p16(d) => d.is_ready(bus),
            Self::Fm25v02a(d) => d.is_ready(bus),
            Self::W25m512(d) => d.is_ready(bus),
            Self::W25n(d) => d.is_ready(bus),
            Self::W25m02g(d) => d.is_ready(bus),
        }
    }

    /// C: `flashWaitForReady` (flash.c:499)
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        match self {
            Self::M25p16(d) => d.wait_ready(bus),
            Self::Fm25v02a(d) => d.wait_ready(bus),
            Self::W25m512(d) => d.wait_ready(bus),
            Self::W25n(d) => d.wait_ready(bus),
            Self::W25m02g(d) => d.wait_ready(bus),
        }
    }

    /// C: `flashEraseSector` (flash.c:552)
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32) {
        match self {
            Self::M25p16(d) => d.erase_sector(bus, address),
            Self::Fm25v02a(d) => d.erase_sector(bus, address),
            Self::W25m512(d) => d.erase_sector(bus, address),
            Self::W25n(d) => d.erase_sector(bus, address),
            Self::W25m02g(d) => d.erase_sector(bus, address),
        }
    }

    /// C: `flashEraseCompletely` (flash.c:562)
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        match self {
            Self::M25p16(d) => d.erase_all(bus),
            Self::Fm25v02a(d) => d.erase_all(bus),
            Self::W25m512(d) => d.erase_all(bus),
            Self::W25n(d) => d.erase_all(bus),
            Self::W25m02g(d) => d.erase_all(bus),
        }
    }

    /// C: `flashPageProgramBegin`/`flashPageProgramContinue` (flash.c:571)
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        match self {
            Self::M25p16(d) => d.program(bus, address, parts),
            Self::Fm25v02a(d) => d.program(bus, address, parts),
            Self::W25m512(d) => d.program(bus, address, parts),
            Self::W25n(d) => d.program(bus, address, parts),
            Self::W25m02g(d) => d.program(bus, address, parts),
        }
    }

    /// C: Rückruf `flashDevice.callback(flashDevice.bytesWritten)` (flash.c:568)
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32> {
        match self {
            Self::M25p16(d) => d.written(bus),
            Self::Fm25v02a(d) => d.written(bus),
            Self::W25m512(d) => d.written(bus),
            Self::W25n(d) => d.written(bus),
            Self::W25m02g(d) => d.written(bus),
        }
    }

    /// C: `flashFlush` (flash.c:622)
    fn flush<B: SpiDevice>(&mut self, bus: &mut B) {
        match self {
            Self::M25p16(d) => d.flush(bus),
            Self::Fm25v02a(d) => d.flush(bus),
            Self::W25m512(d) => d.flush(bus),
            Self::W25n(d) => d.flush(bus),
            Self::W25m02g(d) => d.flush(bus),
        }
    }

    /// C: `flashReadBytes` (flash.c:616)
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        match self {
            Self::M25p16(d) => d.read(bus, address, buf),
            Self::Fm25v02a(d) => d.read(bus, address, buf),
            Self::W25m512(d) => d.read(bus, address, buf),
            Self::W25n(d) => d.read(bus, address, buf),
            Self::W25m02g(d) => d.read(bus, address, buf),
        }
    }
}

/// `w25m_identify` (flash_w25m.c:118): Der Switch erkennt beide Gehäuse-Kennungen,
/// darum wird hier jede der beiden gefunden, egal an welcher Suchstelle sie steht.
/// C wählt die Bausteine schon beim Erkennen; die Konstruktoren haben keinen Bus,
/// darum holt `configure` die Wahl in derselben Reihenfolge der Phasen nach.
fn w25m(jedec_id: u32) -> Option<Flash> {
    match jedec_id {
        JEDEC_ID_WINBOND_W25M512 => W25m::w25m512().map(Flash::W25m512),
        JEDEC_ID_WINBOND_W25M02G => W25m::w25m02g().map(Flash::W25m02g),
        _ => None,
    }
}

/// Sucht den Baustein am Bus und richtet ihn ein. `None`: kein Baustein oder nach der
/// Einrichtung keine nutzbare Grösse.
///
/// C: src/main/drivers/flash/flash.c:330 (flashSpiInit) und flash.c:444 (flashDeviceInit)
pub fn detect<B: SpiDevice>(bus: &mut B) -> Option<Flash> {
    // Maximum speed for standard READ command is 20mHz, other commands tolerate 25mHz
    bus.set_max_clock(FLASH_MAX_SPI_INIT_CLK);

    // short delay required after initialisation of SPI device instance.
    bus.delay_ms(50);

    // Some newer chips require one dummy byte to be read; we can read
    // 4 bytes for these chips while retaining backward compatibility.
    let mut read_id_response = [0u8; 4];
    bus.transfer(&[&[FLASH_INSTRUCTION_RDID]], &mut read_id_response);

    // Manufacturer, memory type, and capacity
    let mut jedec_id = u32::from_be_bytes([
        0,
        read_id_response[0],
        read_id_response[1],
        read_id_response[2],
    ]);

    let mut detected: Option<Flash> = None;

    // FM25V02A places its manufacturer in JEDEC bank 7, so its first six
    // RDID bytes are continuation code 0x7F.  Read and verify the complete
    // nine-byte ID only when the short probe has that prefix.  Matching only
    // 0x7F7F7F would alias every compatible bank-7 F-RAM.
    if read_id_response.iter().all(|&b| b == 0x7F) {
        let mut fram_device_id = [0u8; FM25V02A_DEVICE_ID_LENGTH];
        bus.transfer(&[&[FLASH_INSTRUCTION_RDID]], &mut fram_device_id);
        if let Some(fram) = Fm25v02a::identify(&fram_device_id) {
            // C: jedecID = flashDevice.geometry.jedecId (flash.c:389)
            jedec_id = fram.geometry().jedec_id;
            detected = Some(Flash::Fm25v02a(fram));
        }
    }

    if detected.is_none() {
        // C: m25p16_identify (flash.c:395)
        detected = M25p16::identify(jedec_id).map(Flash::M25p16);
    }

    if detected.is_none() {
        // C: erstes w25m_identify mit den Bytes 0 bis 2 (flash.c:401)
        detected = w25m(jedec_id);
    }

    if detected.is_none() {
        // Newer chips (flash.c:407)
        jedec_id = u32::from_be_bytes([
            0,
            read_id_response[1],
            read_id_response[2],
            read_id_response[3],
        ]);
    }

    if detected.is_none() {
        // C: w25n_identify (flash.c:412)
        detected = W25n::identify(jedec_id).map(Flash::W25n);
    }

    if detected.is_none() {
        // C: zweites w25m_identify mit den Bytes 1 bis 3 (flash.c:418)
        detected = w25m(jedec_id);
    }

    // C: flashDevice.geometry.jedecId = jedecID (flash.c:430); die Treiber tragen die
    // Kennung der erfolgreichen Suche schon in ihrer Geometrie.
    let mut flash = detected?;

    // C: flashDeviceInit ruft configure und meldet den Baustein nur mit nutzbarer
    // Grösse (flash.c:483 und flash.c:491).
    flash.configure(bus);
    (flash.geometry().total_size > 0).then_some(flash)
}
