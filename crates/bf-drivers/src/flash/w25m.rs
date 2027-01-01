// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/flash/flash_w25m.c
//! Gestapelte Flash-Bausteine (W25M512, W25M02G): zwei gleiche Bausteine in einem Gehäuse,
//! der Befehl 0xC2 wählt den aktiven.
//!
//! C-FIX(F-059): In C hängen Meldung, Zustand, Seitengrenze und `flush` am äusseren Gerät
//! statt je Baustein; die Meldung kommt nie an, `is_ready` meldet zu früh „bereit",
//! Schreibvorgänge laufen über das Seitenende, und beim W25M02G geht die letzte angefangene
//! Seite verloren. Hier gilt alles je Baustein.

use super::{m25p16::M25p16, w25n::W25n, FlashChip, FlashType, Geometry};
use bf_hal_api::spi::SpiDevice;

/// C: `W25M_INSTRUCTION_SOFTWARE_DIE_SELECT`
const SOFTWARE_DIE_SELECT: u8 = 0xC2;

/// C: `JEDEC_ID_WINBOND_W25M512` (Gehäuse)
const JEDEC_W25M512: u32 = 0xEF7119;
/// C: `JEDEC_ID_WINBOND_W25M02G` (Gehäuse)
const JEDEC_W25M02G: u32 = 0xEFAB21;
/// C: `JEDEC_ID_WINBOND_W25Q256` (Baustein im W25M512)
const JEDEC_W25Q256: u32 = 0xEF4019;
/// C: `JEDEC_ID_WINBOND_W25N01GV` (Baustein im W25M02G)
const JEDEC_W25N01GV: u32 = 0xEFAA21;

/// Zwei gleiche Bausteine in einem Gehäuse.
pub struct W25m<D: FlashChip> {
    geometry: Geometry,
    dies: [D; 2],
    /// Grösse eines Bausteins in Bytes (C: `dieSize`)
    die_size: u32,
    /// Zuletzt gewählter Baustein; `None` entspricht C's `activeDie = -1`
    active_die: Option<usize>,
    /// C-FIX(F-059): letzter beschriebener Baustein (C: `currentWriteDie`)
    current_write_die: usize,
}

impl W25m<M25p16> {
    /// W25M512: zwei W25Q256 (NOR) in einem Gehäuse.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:125 (w25m_identify, Fall W25M512)
    pub fn w25m512() -> Option<Self> {
        let die0 = M25p16::identify(JEDEC_W25Q256)?;
        let die1 = M25p16::identify(JEDEC_W25Q256)?;
        let g = *die0.geometry();
        let geometry = Geometry {
            sectors: g.sectors * 2,
            page_size: g.page_size,
            sector_size: g.sector_size,
            total_size: g.total_size * 2,
            pages_per_sector: g.pages_per_sector,
            flash_type: FlashType::Nor,
            jedec_id: JEDEC_W25M512,
        };
        Some(Self {
            geometry,
            dies: [die0, die1],
            die_size: g.total_size,
            active_die: None,
            current_write_die: 0,
        })
    }
}

impl W25m<W25n> {
    /// W25M02G: zwei W25N01GV (NAND) in einem Gehäuse.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:145 (w25m_identify, Fall W25M02G)
    pub fn w25m02g() -> Option<Self> {
        let die0 = W25n::identify(JEDEC_W25N01GV)?;
        let die1 = W25n::identify(JEDEC_W25N01GV)?;
        let g = *die0.geometry();
        let geometry = Geometry {
            sectors: g.sectors * 2,
            page_size: g.page_size,
            sector_size: g.sector_size,
            total_size: g.total_size * 2,
            pages_per_sector: g.pages_per_sector,
            flash_type: FlashType::Nand,
            jedec_id: JEDEC_W25M02G,
        };
        Some(Self {
            geometry,
            dies: [die0, die1],
            die_size: g.total_size,
            active_die: None,
            current_write_die: 0,
        })
    }
}

impl<D: FlashChip> W25m<D> {
    /// Wählt den Baustein `die`, falls er nicht schon aktiv ist.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:48 (w25m_dieSelect)
    fn die_select<B: SpiDevice>(&mut self, bus: &mut B, die: usize) {
        if die >= self.dies.len() || self.active_die == Some(die) {
            return;
        }
        // Ensure any prior DMA has completed before continuing
        bus.wait();
        bus.transfer(&[&[SOFTWARE_DIE_SELECT, die as u8]], &mut []);
        // Block pending completion of SPI access, but the erase will be ongoing
        self.active_die = Some(die);
    }
}

impl<D: FlashChip> FlashChip for W25m<D> {
    /// C: src/main/drivers/flash/flash_w25m.c:263 (w25m_getGeometry)
    fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// Bei NAND reserviert C die Blöcke am Ende des ersten Bausteins für defekte Blöcke
    /// und benutzt nur dessen nutzbare Sektoren; bei NOR alle.
    ///
    /// C: `W25N_BB_MANAGEMENT_START_BLOCK`, flash_w25n.c:39
    fn usable_sectors(&self) -> u16 {
        match self.geometry.flash_type {
            FlashType::Nand => self.dies.first().map_or(0, |d| d.usable_sectors()),
            _ => self.geometry.sectors,
        }
    }

    /// C wählt beim Erkennen beide Bausteine nacheinander; die Konstruktoren haben keinen
    /// Bus, darum holt `configure` das nach: zuerst 0 und 1 wählen, dann wie
    /// `w25m_configure` 0 wählen, einrichten, 1 wählen, einrichten.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:173 (w25m_configure)
    fn configure<B: SpiDevice>(&mut self, bus: &mut B) {
        self.die_select(bus, 0);
        self.die_select(bus, 1);
        self.die_select(bus, 0);
        if let Some(die) = self.dies.get_mut(0) {
            die.configure(bus);
        }
        self.die_select(bus, 1);
        if let Some(die) = self.dies.get_mut(1) {
            die.configure(bus);
        }
    }

    /// C-FIX(F-059): C fragt nur die inneren Bausteine ab, deren `couldBeBusy` gesetzt ist,
    /// und meldet zu früh „bereit". Hier werden beide Bausteine geprüft.
    /// Solange noch gesendet wird, liefert `is_ready` `false`, ohne umzuschalten.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:77 (w25m_isReady)
    fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        if bus.busy() {
            return false;
        }
        for idx in 0..self.dies.len() {
            self.die_select(bus, idx);
            let ready = match self.dies.get_mut(idx) {
                Some(die) => die.is_ready(bus),
                None => return false,
            };
            if !ready {
                return false;
            }
        }
        true
    }

    /// C: src/main/drivers/flash/flash_w25m.c:93 (w25m_waitForReady)
    fn wait_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        for idx in 0..self.dies.len() {
            self.die_select(bus, idx);
            let ok = match self.dies.get_mut(idx) {
                Some(die) => die.wait_ready(bus),
                None => return false,
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// C: src/main/drivers/flash/flash_w25m.c:181 (w25m_eraseSector)
    fn erase_sector<B: SpiDevice>(&mut self, bus: &mut B, address: u32) {
        let idx = (address / self.die_size) as usize;
        let die_address = address % self.die_size;
        self.die_select(bus, idx);
        if let Some(die) = self.dies.get_mut(idx) {
            die.erase_sector(bus, die_address);
        }
    }

    /// C: src/main/drivers/flash/flash_w25m.c:190 (w25m_eraseCompletely)
    fn erase_all<B: SpiDevice>(&mut self, bus: &mut B) {
        for idx in 0..self.dies.len() {
            self.die_select(bus, idx);
            if let Some(die) = self.dies.get_mut(idx) {
                die.erase_all(bus);
            }
        }
    }

    /// C-FIX(F-059): C übergibt die ganze Adresse an den Baustreiber; hier wird sie in den
    /// Baustein umgerechnet. Der zuletzt beschriebene Baustein wird für `written` und
    /// `flush` gemerkt.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:200 (w25m_pageProgramBegin)
    fn program<B: SpiDevice>(&mut self, bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        let idx = (address / self.die_size) as usize;
        let die_address = address % self.die_size;
        self.die_select(bus, idx);
        let Some(die) = self.dies.get_mut(idx) else {
            return 0;
        };
        let n = die.program(bus, die_address, parts);
        if n > 0 {
            self.current_write_die = idx;
        }
        n
    }

    /// C-FIX(F-059): C fragt das äussere Gerät, eingetragen ist die Meldung am inneren
    /// Baustein; hier fragt `written` den zuletzt beschriebenen Baustein.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:209 (w25m_pageProgramContinue)
    fn written<B: SpiDevice>(&mut self, bus: &mut B) -> Option<u32> {
        self.dies.get_mut(self.current_write_die)?.written(bus)
    }

    /// C-FIX(F-059): In C fehlt `flush` in der Funktionstabelle des gestapelten Bausteins;
    /// hier gilt es je Baustein und fragt den zuletzt beschriebenen.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:217 (w25m_pageProgramFinish)
    fn flush<B: SpiDevice>(&mut self, bus: &mut B) {
        if let Some(die) = self.dies.get_mut(self.current_write_die) {
            die.flush(bus);
        }
    }

    /// Teilt das Lesen an der Bausteingrenze und liest weiter, bis alles gelesen ist oder
    /// ein Baustein 0 liefert. Ein Baustreiber darf weniger liefern als angefragt
    /// (w25n_readBytes begrenzt jeden Transfer auf die umschliessende NAND-Seite), darum
    /// wird um die gemeldete Zahl weitergerückt, nicht um die angefragte.
    ///
    /// C: src/main/drivers/flash/flash_w25m.c:233 (w25m_readBytes)
    fn read<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        let mut bytes_read = 0;
        let mut address = address;
        while bytes_read < buf.len() {
            let idx = (address / self.die_size) as usize;
            if idx >= self.dies.len() {
                break;
            }
            let die_address = address % self.die_size;
            let tlen = (buf.len() - bytes_read).min((self.die_size - die_address) as usize);
            self.die_select(bus, idx);
            let Some(target) = buf.get_mut(bytes_read..bytes_read + tlen) else {
                break;
            };
            let Some(die) = self.dies.get_mut(idx) else {
                break;
            };
            let rbytes = die.read(bus, die_address, target);
            if rbytes == 0 {
                break;
            }
            address += rbytes as u32;
            bytes_read += rbytes;
        }
        bytes_read
    }
}
