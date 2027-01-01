// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash_w25n.c
//! NAND-Flash mit Seitenpuffer: W25N01, W25N02, MX35LF2.
//!
//! Schreiben läuft in drei Schritten (C: Kommentar über `w25n_pageProgram`): Daten in den
//! Seitenpuffer laden, Schreibfreigabe, Seite mit `PROGRAM_EXECUTE` schreiben. Erreicht das
//! Laden das Seitenende, hängt in C die Ausführung als `segmentsFlash` an derselben
//! Segmentliste; hier merkt es das Feld `page_end`, und [`W25n::finish`] holt sie nach, sobald
//! der Bus frei ist.

use super::{FlashChip, FlashType, Geometry};
use bf_hal_api::spi::{SpiDevice, MAX_WRITE};

// Befehle
const DEVICE_RESET: u8 = 0xFF;
const WRITE_ENABLE: u8 = 0x06;
const BLOCK_ERASE: u8 = 0xD8;
const PROGRAM_DATA_LOAD: u8 = 0x02;
const RANDOM_PROGRAM_DATA_LOAD: u8 = 0x84;
const PROGRAM_EXECUTE: u8 = 0x10;
const PAGE_DATA_READ: u8 = 0x13;
const READ_DATA: u8 = 0x03;

// Adressen der Konfigurations- und Statusregister
const PROT_REG: u8 = 0xA0;
const CONF_REG: u8 = 0xB0;
const STAT_REG: u8 = 0xC0;

// Bits im Konfigurationsregister 2 (CONF_REG)
const CONFIG_ECC_ENABLE: u8 = 1 << 4;
// Bits im Statusregister 3 (STAT_REG)
const STATUS_FLAG_ECC_MASK: u8 = (1 << 5) | (1 << 4);
const STATUS_FLAG_BUSY: u8 = 1 << 0;

// Fristwerte in ms (C: W25N_TIMEOUT_*, höchster Wert aller Bausteine der Tabelle)
const TIMEOUT_PAGE_READ_MS: u32 = 2;
const TIMEOUT_PAGE_PROGRAM_MS: u32 = 2;
const TIMEOUT_BLOCK_ERASE_MS: u32 = 15;
const TIMEOUT_RESET_MS: u32 = 2;

/// Grenze für das Statusabfragen in den Segmentlisten, das in C ohne Frist wiederholt
/// (`w25n_callbackReady`). Wie F-057 beim NOR-Flash endet das Warten nach 5 s.
const POLL_TIMEOUT_MS: u32 = 5000;

/// Kennung, höchster Lesetakt (MHz), Sektoren, Seiten je Sektor, Seitengrösse,
/// Reserveblöcke, Statusregister lesen, Statusregister schreiben, Pufferlesemodus, Dummy-Byte
///
/// C: `w25nFlashConfig`, flash_w25n.c:131
type Chip = (u32, u32, u16, u16, u16, u16, u8, u8, u8, bool);
#[rustfmt::skip]
const CHIPS: &[Chip] = &[
    // Winbond W25N01GV
    (0xEFAA21, 100, 1024, 64, 2048, 20, 0x05, 0x01, 0x02, true),
    // Winbond W25N02KV
    (0xEFAA22, 100, 2048, 64, 2048, 20, 0x05, 0x01, 0x02, true),
    // Macronix MX35LF2GE4AD
    (0xC22603, 80, 2048, 64, 2048, 40, 0x0F, 0x1F, 0x00, false),
];

pub struct W25n {
    geometry: Geometry,
    max_read_clock_hz: u32,
    /// Reserveblöcke für defekte Blöcke am Ende (C: `bbReplacementBlocks`)
    bb_replacement_blocks: u16,
    /// Befehl zum Lesen des Statusregisters, je Baustein 0x05 oder 0x0F (C: `g_readStatusReg`)
    read_status_reg: u8,
    /// Befehl zum Schreiben des Statusregisters, je Baustein 0x01 oder 0x1F (C: `g_writeStatusReg`)
    write_status_reg: u8,
    /// Pufferlesemodus für das Konfigurationsregister (C: `bufReadModeSet`)
    buf_read_mode_set: u8,
    /// Vor der Seitenadresse ein leeres Byte (C: `g_isUseDummyByte`)
    use_dummy_byte: bool,
    /// Nach Schreiben oder Löschen könnte der Baustein noch arbeiten (C: `couldBeBusy`)
    could_be_busy: bool,
    /// Frist für [`FlashChip::wait_ready`] in ms (C: `timeoutAt`); 0 heisst sofort aufgeben
    timeout_at: u32,
    /// Anfang der angefangenen Seite (C: `programStartAddress`)
    program_start_address: u32,
    /// Ladeadresse im Seitenpuffer (C: `programLoadAddress`)
    program_load_address: u32,
    /// Der Seitenpuffer enthält noch nicht geschriebene Daten (C: `bufferDirty`)
    buffer_dirty: bool,
    /// Seite im Puffer des Bausteins, `u32::MAX`: keine (C: `currentPage`)
    current_page: u32,
    /// Seite, die nach Erreichen des Seitenendes geschrieben werden muss. In C hängt das als
    /// `segmentsFlash` an derselben Segmentliste wie das Laden.
    page_end: Option<u32>,
    /// Bytes des begonnenen Schreibens, gemeldet über [`FlashChip::written`]
    writing: Option<u32>,
}

impl W25n {
    /// `jedec_id`: Bytes 1 bis 3 der Antwort auf 0x9F (Byte 0 ist leer).
    ///
    /// C: src/main/drivers/flash/flash_w25n.c:340 (w25n_identify)
    pub fn identify(jedec_id: u32) -> Option<Self> {
        let &(
            id,
            clock_mhz,
            sectors,
            pages_per_sector,
            page_size,
            bb,
            read_reg,
            write_reg,
            buf_mode,
            dummy,
        ) = CHIPS.iter().find(|c| c.0 == jedec_id)?;
        let sector_size = u32::from(pages_per_sector) * u32::from(page_size);
        Some(Self {
            geometry: Geometry {
                sectors,
                page_size,
                sector_size,
                total_size: sector_size * u32::from(sectors),
                pages_per_sector,
                flash_type: FlashType::Nand,
                jedec_id: id,
            },
            max_read_clock_hz: clock_mhz * 1_000_000,
            bb_replacement_blocks: bb,
            read_status_reg: read_reg,
            write_status_reg: write_reg,
            buf_read_mode_set: buf_mode,
            use_dummy_byte: dummy,
            // C: "Just for luck we'll assume the chip could be busy even though it isn't specced to be"
            could_be_busy: true,
            timeout_at: 0,
            program_start_address: 0,
            program_load_address: 0,
            buffer_dirty: false,
            current_page: u32::MAX,
            page_end: None,
            writing: None,
        })
    }

    /// C: `W25N_PAGE_SIZE`
    fn page_size(&self) -> u32 {
        u32::from(self.geometry.page_size)
    }

    /// C: `W25N_LINEAR_TO_PAGE`
    fn to_page(&self, address: u32) -> u32 {
        address / self.page_size()
    }

    /// C: `W25N_LINEAR_TO_COLUMN`
    fn to_column(&self, address: u32) -> u32 {
        address % self.page_size()
    }

    /// Befehl mit Seitenadresse aus drei Bytes; bei `use_dummy_byte` ist das erste leer.
    ///
    /// C: src/main/drivers/flash/flash_w25n.c:178 (w25n_performCommandWithPageAddress)
    fn page_command(&self, command: u8, page: u32) -> [u8; 4] {
        let dummy = if self.use_dummy_byte {
            0
        } else {
            (page >> 16) as u8
        };
        [command, dummy, (page >> 8) as u8, page as u8]
    }

    /// C: src/main/drivers/flash/flash_w25n.c:155 (w25n_performOneByteCommand)
    fn one_byte_command<B: SpiDevice>(&mut self, bus: &mut B, command: u8) {
        bus.transfer(&[&[command]], &mut []);
    }

    /// C: src/main/drivers/flash/flash_w25n.c:212 (w25n_readRegister)
    fn read_register<B: SpiDevice>(&mut self, bus: &mut B, reg: u8) -> u8 {
        let mut value = [0u8; 1];
        bus.transfer(&[&[self.read_status_reg, reg]], &mut value);
        value[0]
    }

    /// C: src/main/drivers/flash/flash_w25n.c:249 (w25n_writeRegister)
    fn write_register<B: SpiDevice>(&mut self, bus: &mut B, reg: u8, data: u8) {
        bus.transfer(&[&[self.write_status_reg, reg, data]], &mut []);
    }

    /// C: src/main/drivers/flash/flash_w25n.c:146 (w25n_setTimeout)
    fn set_timeout<B: SpiDevice>(&mut self, bus: &mut B, timeout_ms: u32) {
        self.timeout_at = bus.now_ms().wrapping_add(timeout_ms);
    }

    /// Fragt den Status ab, bis der Baustein bereit ist. Entspricht den Segmentlisten mit
    /// `w25n_callbackReady`, die in C ohne Frist wiederholen; hier endet das Abfragen nach
    /// 5 s (C-FIX, wie F-057).
    ///
    /// C: src/main/drivers/flash/flash_w25n.c:551 (w25n_callbackReady)
    fn poll_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        let start = bus.now_ms();
        loop {
            let status = self.read_register(bus, STAT_REG);
            self.could_be_busy = status & STATUS_FLAG_BUSY != 0;
            if !self.could_be_busy {
                return true;
            }
            if bus.now_ms().wrapping_sub(start) >= POLL_TIMEOUT_MS {
                return false;
            }
        }
    }

    /// C: src/main/drivers/flash/flash_w25n.c:331 (w25n_writeEnable)
    fn write_enable<B: SpiDevice>(&mut self, bus: &mut B) {
        self.one_byte_command(bus, WRITE_ENABLE);
        // Es wird gleich geschrieben, der Baustein könnte also gleich arbeiten
        self.could_be_busy = true;
    }

    /// C: src/main/drivers/flash/flash_w25n.c:277 (w25n_deviceReset)
    fn device_reset<B: SpiDevice>(&mut self, bus: &mut B) {
        self.one_byte_command(bus, DEVICE_RESET);
        self.set_timeout(bus, TIMEOUT_RESET_MS);
        // Rückgabe wie in C nicht beachtet
        self.wait_ready(bus);
        // Kein Schutz, WP-E aus; WP-E verhindert die Nutzung von IO2
        self.write_register(bus, PROT_REG, 0);
        // Gepufferter Lesemodus (BUF = 1), ECC eingeschaltet (ECC = 1)
        let config = CONFIG_ECC_ENABLE | (self.buf_read_mode_set << 2);
        self.write_register(bus, CONF_REG, config);
    }

    /// C: src/main/drivers/flash/flash_w25n.c:506 (w25n_programExecute)
    fn program_execute<B: SpiDevice>(&mut self, bus: &mut B, page: u32) {
        self.wait_ready(bus); // Rückgabe wie in C nicht beachtet
        let cmd = self.page_command(PROGRAM_EXECUTE, page);
        bus.transfer(&[&cmd], &mut []);
        self.set_timeout(bus, TIMEOUT_PAGE_PROGRAM_MS);
    }

    /// Schreibt die Seite, deren Laden das Seitenende erreicht hat, sobald der Bus frei ist.
    /// In C hängt das als `segmentsFlash` (Status abfragen, WRITE ENABLE, `PROGRAM_EXECUTE`)
    /// an derselben Segmentliste wie das Laden.
    ///
    /// C: src/main/drivers/flash/flash_w25n.c:678 (w25n_pageProgramContinue, `segmentsFlash`)
    fn finish<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        let Some(page) = self.page_end else {
            return true;
        };
        if bus.busy() {
            return false;
        }
        if !self.poll_ready(bus) {
            // Die Seite bleibt vorgemerkt, ein späterer Aufruf versucht es erneut
            return false;
        }
        self.page_end = None;
        self.write_enable(bus);
        let cmd = self.page_command(PROGRAM_EXECUTE, page);
        bus.transfer(&[&cmd], &mut []);
        true
    }
}

impl FlashChip for W25n {
    fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// Sektoren ab 0 ohne die Reserve für defekte Blöcke am Ende.
    ///
    /// C: `W25N_BB_MANAGEMENT_START_BLOCK`, flash_w25n.c:39
    fn usable_sectors(&self) -> u16 {
        self.geometry.sectors - (self.bb_replacement_blocks + 1)
    }

    /// C: src/main/drivers/flash/flash_w25n.c:386 (w25n_configure)
    fn configure<B: SpiDevice>(&mut self, bus: &mut B) {
        self.device_reset(bus);
        // Takt einstellen für 8-kHz-Logging mit SPI
        bus.set_max_clock(self.max_read_clock_hz);
    }

    /// C: src/main/drivers/flash/flash_w25n.c:297 (w25n_isReady)
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        // Solange auf den Abschluss von DMA gewartet wird, ist SPI busy
        if bus.busy() {
            return false;
        }
        self.finish(bus);
        // Unabhängig von could_be_busy den Status abfragen
        self.could_be_busy = (self.read_register(bus, STAT_REG) & STATUS_FLAG_BUSY) != 0;
        !self.could_be_busy
    }

    /// C: src/main/drivers/flash/flash_w25n.c:314 (w25n_waitForReady)
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        self.finish(bus);
        while !self.is_ready(bus) {
            let now = bus.now_ms();
            if now.wrapping_sub(self.timeout_at) as i32 >= 0 {
                return false;
            }
        }
        self.timeout_at = 0;
        true
    }

    /// C: src/main/drivers/flash/flash_w25n.c:418 (w25n_eraseSector)
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32) {
        self.finish(bus);
        self.wait_ready(bus); // Rückgabe wie in C nicht beachtet
        self.write_enable(bus);
        let cmd = self.page_command(BLOCK_ERASE, self.to_page(address));
        bus.transfer(&[&cmd], &mut []);
        self.set_timeout(bus, TIMEOUT_BLOCK_ERASE_MS);
    }

    /// C: src/main/drivers/flash/flash_w25n.c:434 (w25n_eraseCompletely)
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        // Der W25N01G kennt kein Löschen des ganzen Bausteins; sektorweise löschen.
        for block in 0..u32::from(self.geometry.sectors) {
            self.erase_sector(bus, block * self.geometry.sector_size);
        }
    }

    /// C: src/main/drivers/flash/flash_w25n.c:678 (w25n_pageProgramContinue, Zweig ohne USE_QUADSPI)
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        self.finish(bus);
        // Wie in C nur das erste Stück; das zweite entfällt dort ebenfalls (C-Fund).
        let data = parts[0];
        if data.is_empty() {
            return 0;
        }
        bus.wait();
        if self.could_be_busy && !self.poll_ready(bus) {
            return 0;
        }
        self.write_enable(bus);
        let column = if self.buffer_dirty {
            // Angefangene Seite: an der Ladeadresse weitermachen, die neue Adresse entfällt
            self.to_column(self.program_load_address)
        } else {
            self.program_start_address = address;
            self.program_load_address = address;
            self.to_column(address)
        };
        let mut opcode = if self.buffer_dirty {
            RANDOM_PROGRAM_DATA_LOAD
        } else {
            PROGRAM_DATA_LOAD
        };
        // Laden mit start_write; in C sind Befehl und Daten eine CS-Phase. Grössere Stücke
        // passen nicht in einen Vorgang (MAX_WRITE) und werden stückweise an die neue
        // Spalte geladen, wie weitere Aufrufe in C.
        for (i, chunk) in data.chunks(MAX_WRITE - 3).enumerate() {
            let at = column + (i * (MAX_WRITE - 3)) as u32;
            let cmd = [opcode, (at >> 8) as u8, at as u8];
            bus.start_write(&[&cmd, chunk]);
            opcode = RANDOM_PROGRAM_DATA_LOAD;
        }
        self.buffer_dirty = true;
        self.program_load_address += data.len() as u32;
        let bytes = data.len() as u32;
        self.writing = Some(bytes);
        if self.to_column(self.program_load_address) == 0 {
            // Seitenende erreicht: die Seite muss danach geschrieben werden. In C hängt
            // `segmentsFlash` an derselben Liste; hier merkt es `page_end`, `finish` holt
            // es nach, sobald der Bus frei ist.
            self.current_page = self.to_page(self.program_start_address);
            self.page_end = Some(self.current_page);
            self.buffer_dirty = false;
            self.program_start_address = self.program_load_address;
        }
        bytes
    }

    /// C: src/main/drivers/flash/flash_w25n.c:665 (w25n_callbackWriteComplete)
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32> {
        if !self.finish(bus) {
            return None;
        }
        if bus.busy() {
            return None;
        }
        self.writing.take()
    }

    /// C: src/main/drivers/flash/flash_w25n.c:817 (w25n_flush)
    fn flush<B: SpiDevice>(&mut self, bus: &mut B) {
        self.finish(bus);
        if self.buffer_dirty {
            // Seite als aktuell merken, damit ein folgendes Lesen die geschriebenen Daten sieht
            self.current_page = self.to_page(self.program_start_address);
            self.program_execute(bus, self.current_page);
            self.buffer_dirty = false;
        }
    }

    /// C: src/main/drivers/flash/flash_w25n.c:854 (w25n_readBytes)
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        self.finish(bus);
        let target_page = self.to_page(address);
        // Da vor dem Schreiben gepuffert wird, muss vor dem Lesen die Seite geschrieben werden
        let was_dirty = self.buffer_dirty;
        self.flush(bus);
        let page_change = self.current_page != target_page;
        if was_dirty || page_change {
            // War der Puffer beschrieben, frisch geschriebene Daten erneut lesen, inklusive
            // der Ergebnisse etwaiger Schreibfehler
            if !self.wait_ready(bus) {
                return 0;
            }
            self.current_page = u32::MAX;
            let cmd = self.page_command(PAGE_DATA_READ, target_page);
            bus.transfer(&[&cmd], &mut []);
            self.set_timeout(bus, TIMEOUT_PAGE_READ_MS);
            if !self.wait_ready(bus) {
                return 0;
            }
            self.current_page = target_page;
        }
        let column = self.to_column(address) as usize;
        let room = self.geometry.page_size as usize - column;
        let n = buf.len().min(room);
        // Statusabfrage wie das erste Segment der C-Liste (w25n_callbackReady)
        if !self.poll_ready(bus) {
            return 0;
        }
        let cmd = [READ_DATA, (column >> 8) as u8, column as u8, 0];
        let Some(target) = buf.get_mut(..n) else {
            return 0;
        };
        bus.transfer(&[&cmd], target);
        // XXX Don't need this? (C)
        self.set_timeout(bus, TIMEOUT_PAGE_READ_MS);
        if !self.wait_ready(bus) {
            return 0;
        }
        // ECC prüfen
        let status = self.read_register(bus, STAT_REG);
        let ecc = (status & STATUS_FLAG_ECC_MASK) >> 4;
        if ecc >= 2 {
            // Nicht korrigierbarer ECC-Fehler in einer oder mehreren Seiten (C: Fälle 2 und 3):
            // Baustein zurücksetzen, die Daten werden trotzdem geliefert
            self.device_reset(bus);
        }
        n
    }
}
