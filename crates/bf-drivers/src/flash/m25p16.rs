// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash_m25p16.c
//! NOR-Flash am SPI: M25P16, W25Q… und viele ähnliche.

use super::{FlashChip, FlashType, Geometry};
use bf_hal_api::spi::SpiDevice;

const READ_BYTES: u8 = 0x03;
const READ_STATUS_REG: u8 = 0x05;
const WRITE_ENABLE: u8 = 0x06;
const PAGE_PROGRAM: u8 = 0x02;
const SECTOR_ERASE: u8 = 0xD8;
const BULK_ERASE: u8 = 0xC7;
const ENTER_4BYTE_ADDRESS_MODE: u8 = 0xB7;

const WRITE_IN_PROGRESS: u8 = 0x01;
const PAGE_SIZE: u16 = 256;
/// Darüber braucht die Adresse vier Bytes.
const LARGE: u32 = 16 * 1024 * 1024;

/// C-FIX(F-057): C wartet ohne Ende auf einen Baustein, der nie fertig wird. Ein Sektor braucht höchstens 3 s.
const TIMEOUT_MS: u32 = 5000;

/// Kennung, höchster Takt, höchster Takt beim Lesen (MHz), Sektoren, Seiten je Sektor
///
/// C: `m25p16FlashConfig`, flash_m25p16.c:71; die zweite Zeile zu 0xC22018 ist gleich und entfällt
type Chip = (u32, u8, u8, u16, u16);
#[rustfmt::skip]
const CHIPS: &[Chip] = &[
    (0xC22016, 86, 33, 64, 256),
    (0xC22017, 86, 33, 128, 256),
    (0xC22018, 120, 50, 256, 256),
    (0xC22019, 80, 50, 512, 256),
    (0x202015, 25, 20, 32, 256),
    (0x20BA17, 108, 54, 128, 256),
    (0x20BA18, 108, 54, 256, 256),
    (0xEF4014, 104, 50, 16, 256),
    (0xEF4015, 104, 50, 32, 256),
    (0xEF3016, 133, 50, 64, 256),
    (0xEF4016, 133, 50, 64, 256),
    (0xEF4017, 133, 50, 128, 256),
    (0xEF7017, 133, 50, 128, 256),
    (0xEF6017, 104, 50, 128, 256),
    (0xEF8017, 104, 50, 128, 256),
    (0xEF4018, 104, 50, 256, 256),
    (0xEF4020, 133, 50, 1024, 256),
    (0x852018, 133, 80, 256, 256),
    (0x5E4018, 104, 50, 256, 256),
    (0xEF7018, 66, 50, 256, 256),
    (0xEF4019, 133, 50, 512, 256),
    (0x016017, 133, 50, 128, 256),
    (0x016018, 133, 50, 256, 256),
    (0x012018, 104, 50, 256, 256),
    (0xE04016, 133, 50, 1024, 16),
    (0x684017, 108, 54, 128, 256),
    (0x206019, 166, 80, 8192, 16),
    (0xC84015, 104, 50, 32, 256),
    (0xBA6016, 104, 50, 64, 256),
    (0xC84018, 104, 80, 4096, 16),
    (0x684018, 104, 50, 256, 256),
    (0xA14017, 80, 66, 128, 256),
    (0xA14018, 80, 50, 256, 256),
    (0xA14019, 80, 50, 512, 256),
    (0x0B4018, 96, 80, 256, 256),
    (0xC46014, 104, 104, 16, 256),
    (0xC46015, 104, 104, 32, 256),
    (0xC46016, 90, 90, 64, 256),
    (0x1C7117, 104, 50, 128, 256),
    (0x1C7118, 104, 50, 256, 256),
    (0xC44019, 104, 50, 512, 256),
    (0xA16018, 104, 50, 256, 256),
];

pub struct M25p16 {
    geometry: Geometry,
    max_clock_hz: u32,
    max_read_clock_hz: u32,
    /// Nach Schreiben oder Löschen könnte der Baustein noch arbeiten; sonst entfällt die Abfrage.
    could_be_busy: bool,
    /// Bytes des begonnenen Schreibens
    writing: Option<u32>,
}

impl M25p16 {
    /// `jedec_id`: die ersten drei Bytes der Antwort auf 0x9F.
    ///
    /// C: src/main/drivers/flash/flash_m25p16.c:266 (m25p16_identify)
    pub fn identify(jedec_id: u32) -> Option<Self> {
        let &(_, clock, read_clock, sectors, pages) = CHIPS.iter().find(|c| c.0 == jedec_id)?;
        let sector_size = u32::from(pages) * u32::from(PAGE_SIZE);
        Some(Self {
            geometry: Geometry {
                sectors,
                page_size: PAGE_SIZE,
                sector_size,
                total_size: sector_size * u32::from(sectors),
                pages_per_sector: pages,
                flash_type: FlashType::Nor,
                jedec_id,
            },
            max_clock_hz: u32::from(clock) * 1_000_000,
            max_read_clock_hz: u32::from(read_clock) * 1_000_000,
            could_be_busy: true,
            writing: None,
        })
    }

    fn is_large(&self) -> bool {
        self.geometry.total_size > LARGE
    }

    /// Befehl mit Adresse; die Länge ist 4 oder 5.
    ///
    /// C: src/main/drivers/flash/flash_m25p16.c:337 (m25p16_setCommandAddress)
    fn command(&self, code: u8, address: u32) -> ([u8; 5], usize) {
        let [a3, a2, a1, a0] = address.to_be_bytes();
        if self.is_large() {
            ([code, a3, a2, a1, a0], 5)
        } else {
            ([code, a2, a1, a0, 0], 4)
        }
    }

    /// Fragt den Status in jedem Fall ab, wie die Segmentlisten in C.
    ///
    /// C: src/main/drivers/flash/flash_m25p16.c:377 (m25p16_callbackReady)
    fn poll_until_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        let start = bus.now_ms();
        loop {
            let mut status = [0u8; 1];
            bus.transfer(&[&[READ_STATUS_REG]], &mut status);
            self.could_be_busy = status[0] & WRITE_IN_PROGRESS != 0;
            if !self.could_be_busy {
                return true;
            }
            if bus.now_ms().wrapping_sub(start) >= TIMEOUT_MS {
                return false;
            }
        }
    }

    fn write_enable<B: SpiDevice>(&mut self, bus: &mut B) {
        bus.transfer(&[&[WRITE_ENABLE]], &mut []);
        self.could_be_busy = true;
    }
}

impl FlashChip for M25p16 {
    fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:308
    fn configure<B: SpiDevice>(&mut self, bus: &mut B) {
        bus.set_max_clock(self.max_read_clock_hz);
        if self.is_large() {
            bus.transfer(&[&[ENTER_4BYTE_ADDRESS_MODE]], &mut []);
        }
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:234
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        if bus.busy() {
            return false;
        }
        if !self.could_be_busy {
            return true;
        }
        let mut status = [0u8; 1];
        bus.transfer(&[&[READ_STATUS_REG]], &mut status);
        self.could_be_busy = status[0] & WRITE_IN_PROGRESS != 0;
        !self.could_be_busy
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:254
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        bus.wait();
        !self.could_be_busy || self.poll_until_ready(bus)
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:397
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32) {
        bus.wait();
        if !self.poll_until_ready(bus) {
            return;
        }
        self.write_enable(bus);
        let (cmd, n) = self.command(SECTOR_ERASE, address);
        bus.transfer(&[&cmd[..n]], &mut []);
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:434
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        bus.wait();
        if !self.poll_until_ready(bus) {
            return;
        }
        self.write_enable(bus);
        bus.transfer(&[&[BULK_ERASE]], &mut []);
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:472 (m25p16_pageProgramContinue)
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        if !self.wait_ready(bus) {
            return 0;
        }
        self.write_enable(bus);
        let (cmd, n) = self.command(PAGE_PROGRAM, address);
        bus.start_write(&[&cmd[..n], parts[0], parts[1]]);
        let bytes = (parts[0].len() + parts[1].len()) as u32;
        self.writing = Some(bytes);
        bytes
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:361 (m25p16_callbackWriteComplete)
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32> {
        if bus.busy() {
            return None;
        }
        self.writing.take()
    }

    /// C: src/main/drivers/flash/flash_m25p16.c:632
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        bus.wait();
        bus.set_max_clock(self.max_read_clock_hz);
        let ready = self.wait_ready(bus);
        if ready {
            let (cmd, n) = self.command(READ_BYTES, address);
            bus.transfer(&[&cmd[..n]], buf);
        }
        bus.set_max_clock(self.max_clock_hz);
        if ready {
            buf.len()
        } else {
            0
        }
    }
}
