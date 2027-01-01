// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash_fm25v02a.c
//! F-RAM FM25V02A am SPI: schreibt sofort, ohne Löschen.

use super::{FlashChip, FlashType, Geometry};
use bf_hal_api::spi::SpiDevice;

const WRITE_ENABLE: u8 = 0x06;
const READ_STATUS: u8 = 0x05;
const WRITE_STATUS: u8 = 0x01;
const READ: u8 = 0x03;
const WRITE: u8 = 0x02;

const STATUS_BLOCK_PROTECT_MASK: u8 = 0x0C;
const STATUS_WRITE_PROTECT_ENABLE: u8 = 0x80;
const STATUS_PROTECTION_MASK: u8 = STATUS_BLOCK_PROTECT_MASK | STATUS_WRITE_PROTECT_ENABLE;

/// 25 MHz sind über den gesamten Betriebsbereich von 2,0 V bis 3,6 V zulässig.
const MAX_SPI_CLK_HZ: u32 = 25_000_000;

const ERASE_CHUNK_SIZE: usize = 128;
const DEVICE_ID_LENGTH: usize = 9;
const TOTAL_SIZE: u32 = 32 * 1024;
const LOGICAL_PAGE_SIZE: u16 = 256;
const LOGICAL_SECTOR_SIZE: u32 = 2048;
const ERASE_CHUNKS_PER_SECTOR: usize = (LOGICAL_SECTOR_SIZE as usize) / ERASE_CHUNK_SIZE;

/// Herstellerkennung der ersten acht Bytes (C: `manufacturerId`)
const MANUFACTURER_ID: [u8; 8] = [0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0xC2, 0x22];

pub struct Fm25v02a {
    geometry: Geometry,
    /// Bytes des begonnenen Schreibens
    writing: Option<u32>,
}

impl Fm25v02a {
    /// `device_id`: die neun Bytes der Antwort auf 0x9F.
    ///
    /// C: src/main/drivers/flash/flash_fm25v02a.c:112 (fm25v02a_identify)
    pub fn identify(device_id: &[u8; DEVICE_ID_LENGTH]) -> Option<Self> {
        if device_id[..8] != MANUFACTURER_ID {
            return None;
        }
        // 0x08 ist der Standard-Temperaturbereich, 0x48 der erweiterte.
        let last = device_id[8];
        if last != 0x08 && last != 0x48 {
            return None;
        }

        /*
         * F-RAM hat keine physischen Löschsektoren oder Programmierseiten. Die logische
         * Geometrie hält die Partition- und FlashFS-APIs nutzbar; der Treiber erzwingt
         * die logische Seitengrenze nicht beim Schreiben und emuliert Löschen durch
         * Schreiben von 0xFF nur in den angefragten logischen Sektor.
         */
        Some(Self {
            geometry: Geometry {
                sectors: (TOTAL_SIZE / LOGICAL_SECTOR_SIZE) as u16,
                page_size: LOGICAL_PAGE_SIZE,
                sector_size: LOGICAL_SECTOR_SIZE,
                total_size: TOTAL_SIZE,
                pages_per_sector: (LOGICAL_SECTOR_SIZE / u32::from(LOGICAL_PAGE_SIZE)) as u16,
                flash_type: FlashType::Fram,
                jedec_id: (0xC2 << 16) | (0x22 << 8) | u32::from(last),
            },
            writing: None,
        })
    }

    /// Befehl mit Adresse; die Adresse passt in 15 Bit (C: nur Bits 0-14).
    ///
    /// C: src/main/drivers/flash/flash_fm25v02a.c:63 (fm25v02a_setCommandAddress)
    fn command_address(command: u8, address: u32) -> [u8; 3] {
        [
            command,
            ((address >> 8) & 0x7F) as u8,
            (address & 0xFF) as u8,
        ]
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:74 (fm25v02a_readStatus)
    fn read_status<B: SpiDevice>(&mut self, bus: &mut B) -> u8 {
        let mut response = [0u8; 1];
        bus.transfer(&[&[READ_STATUS]], &mut response);
        response[0]
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:83 (fm25v02a_writeStatus)
    fn write_status<B: SpiDevice>(&mut self, bus: &mut B, status: u8) {
        bus.transfer(&[&[WRITE_ENABLE]], &mut []);
        bus.transfer(&[&[WRITE_STATUS, status]], &mut []);
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:288 (fm25v02a_fillWithErasedValue)
    fn fill_with_erased_value<B: SpiDevice>(&mut self, bus: &mut B, address: u32, length: u32) {
        if address >= self.geometry.total_size {
            return;
        }
        let length = length.min(self.geometry.total_size - address);
        if length == 0 {
            return;
        }

        bus.wait();
        // WRITE ENABLE als eigene CS-Phase
        bus.transfer(&[&[WRITE_ENABLE]], &mut []);

        let cmd = Self::command_address(WRITE, address);
        let erased = [0xFF; ERASE_CHUNK_SIZE];
        let chunk_count = (length as usize).div_ceil(ERASE_CHUNK_SIZE);

        // Befehl plus Verweise auf denselben 0xFF-Puffer, in einer einzigen CS-Phase
        let mut parts: [&[u8]; 1 + ERASE_CHUNKS_PER_SECTOR] =
            [&erased; 1 + ERASE_CHUNKS_PER_SECTOR];
        parts[0] = &cmd;
        let mut remaining = length as usize;
        for i in 0..chunk_count {
            let size = remaining.min(ERASE_CHUNK_SIZE);
            parts[i + 1] = &erased[..size];
            remaining -= size;
        }

        bus.transfer(&parts[..chunk_count + 1], &mut []);
        bus.wait();
    }
}

impl FlashChip for Fm25v02a {
    fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:141 (fm25v02a_configure)
    fn configure<B: SpiDevice>(&mut self, bus: &mut B) {
        bus.set_max_clock(MAX_SPI_CLK_HZ);

        /*
         * BP0, BP1 und WPEN sind nichtflüchtig. Alle drei löschen, wenn möglich,
         * damit das Statusregister wartbar bleibt. WPEN steuert nur, ob der WP-Pin
         * das Statusregister schützt; es schützt nicht das Array.
         * Speicher nur dann nicht anbieten, wenn die array-schützenden BP-Bits bleiben.
         */
        let status = self.read_status(bus);
        if status & STATUS_PROTECTION_MASK != 0 {
            self.write_status(bus, 0);
            let status = self.read_status(bus);
            if status & STATUS_BLOCK_PROTECT_MASK != 0 {
                self.geometry.sectors = 0;
                self.geometry.total_size = 0;
            }
        }
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:163 (fm25v02a_isReady)
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        // F-RAM-Schreibvorgänge sind mit Busgeschwindigkeit fertig; nur eine aktive SPI-Übertragung belegt.
        !bus.busy()
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:169 (fm25v02a_waitForReady)
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        bus.wait();
        true
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:337 (fm25v02a_eraseSector)
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32) {
        let address = address - address % LOGICAL_SECTOR_SIZE;
        self.fill_with_erased_value(bus, address, LOGICAL_SECTOR_SIZE);
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:343 (fm25v02a_eraseCompletely)
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        let mut address = 0;
        while address < self.geometry.total_size {
            self.fill_with_erased_value(bus, address, LOGICAL_SECTOR_SIZE);
            address += LOGICAL_SECTOR_SIZE;
        }
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:191 (fm25v02a_pageProgramContinue)
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        if address >= self.geometry.total_size {
            return 0;
        }

        let remaining = self.geometry.total_size - address;
        let first_size = (parts[0].len() as u32).min(remaining);
        let remaining = remaining - first_size;
        let second_size = (parts[1].len() as u32).min(remaining);
        if first_size == 0 && second_size == 0 {
            return 0;
        }

        bus.wait();
        // WRITE ENABLE als eigene CS-Phase
        bus.transfer(&[&[WRITE_ENABLE]], &mut []);

        let cmd = Self::command_address(WRITE, address);
        let Some(p0) = parts[0].get(..first_size as usize) else {
            return 0;
        };
        let Some(p1) = parts[1].get(..second_size as usize) else {
            return 0;
        };
        bus.start_write(&[&cmd, p0, p1]);

        let bytes = first_size + second_size;
        self.writing = Some(bytes);
        bytes
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:177 (fm25v02a_programComplete)
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32> {
        if bus.busy() {
            return None;
        }
        self.writing.take()
    }

    /// C: src/main/drivers/flash/flash_fm25v02a.c:352 (fm25v02a_readBytes)
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        if address >= self.geometry.total_size {
            return 0;
        }
        let length = buf.len().min((self.geometry.total_size - address) as usize);
        if length == 0 {
            return 0;
        }

        bus.wait();
        let cmd = Self::command_address(READ, address);
        let Some(target) = buf.get_mut(..length) else {
            return 0;
        };
        bus.transfer(&[&cmd], target);
        bus.wait();
        length
    }
}
