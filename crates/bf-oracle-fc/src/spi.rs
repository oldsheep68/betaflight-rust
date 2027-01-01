// SPDX-License-Identifier: GPL-3.0-or-later
//! Simulierte Bausteine am SPI (NOR- und NAND-Flash, OSD), dazu die C-Treiber für Flash, Flash-Dateisystem und OSD.
//! Rust- und C-Treiber arbeiten je an einem gleich eingerichteten [`SimSpi`]; verglichen werden Protokoll und Speicher.

use crate::{dlclose, dlsym, load};
use bf_hal_api::spi::{SpiDevice, MAX_WRITE};
use std::collections::BTreeMap;
use std::ffi::{c_void, CString};

/// Ein Vorgang auf der Leitung.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpiOp {
    Clock(u32),
    /// Alle Bytes einer CS-Phase zum Baustein; während des Lesens 0
    Phase(Vec<u8>),
    DelayUs(u32),
}

/// Ein Baustein. `exchange` bekommt eine ganze CS-Phase und liefert gleich viele Bytes.
pub trait Chip {
    fn exchange(&mut self, now_us: u64, tx: &[u8]) -> Vec<u8>;
}

/// SPI-Bus mit einem Baustein. Mit `dma` bleibt ein begonnener Vorgang liegen, bis `complete` oder `wait` ihn beendet.
pub struct SimSpi<C: Chip> {
    pub log: Vec<SpiOp>,
    pub chip: C,
    pub dma: bool,
    pub now_us: u64,
    /// So weit läuft die Uhr bei jedem Lesen von `now_us()` weiter (Zeitgrenzen im OSD-Treiber).
    pub tick_us: u32,
    pending: Option<Vec<u8>>,
    /// Abfragen seit dem Beginn; nach `max_polls` endet der Vorgang von selbst, damit Warteschleifen enden.
    polls: u32,
    /// Üblich 100 wie in shim-spi/bus.c. Fragt der Rust-Code öfter ab als C, hier hochsetzen.
    pub max_polls: u32,
}

impl<C: Chip> SimSpi<C> {
    pub fn new(chip: C, dma: bool) -> Self {
        Self {
            log: Vec::new(),
            chip,
            dma,
            now_us: 1_000_000,
            tick_us: 0,
            pending: None,
            polls: 0,
            max_polls: 100,
        }
    }

    /// Beendet den mit `start_write` begonnenen Vorgang, wie der DMA-Interrupt.
    pub fn complete(&mut self) {
        if let Some(tx) = self.pending.take() {
            self.phase(tx);
        }
    }

    fn phase(&mut self, tx: Vec<u8>) -> Vec<u8> {
        assert!(!tx.is_empty(), "leere CS-Phase");
        self.now_us += 1 + tx.len() as u64 / 2;
        let rx = self.chip.exchange(self.now_us, &tx);
        assert_eq!(rx.len(), tx.len());
        self.log.push(SpiOp::Phase(tx));
        rx
    }
}

impl<C: Chip> SpiDevice for SimSpi<C> {
    fn set_max_clock(&mut self, hz: u32) {
        self.log.push(SpiOp::Clock(hz));
    }
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) {
        self.complete();
        let mut all = tx.concat();
        let sent = all.len();
        all.resize(sent + rx.len(), 0);
        rx.copy_from_slice(&self.phase(all)[sent..]);
    }
    fn start_write(&mut self, tx: &[&[u8]]) {
        self.complete();
        let all = tx.concat();
        assert!(all.len() <= MAX_WRITE, "{} Bytes in start_write", all.len());
        if self.dma {
            self.pending = Some(all);
            self.polls = 0;
        } else {
            self.phase(all);
        }
    }
    fn busy(&mut self) -> bool {
        if self.pending.is_some() {
            self.polls += 1;
            if self.polls > self.max_polls {
                self.complete();
            }
        }
        self.pending.is_some()
    }
    fn wait(&mut self) {
        self.complete();
    }
    fn has_dma(&self) -> bool {
        self.dma
    }
    fn delay_us(&mut self, us: u32) {
        self.log.push(SpiOp::DelayUs(us));
        self.now_us += u64::from(us);
    }
    fn now_ms(&mut self) -> u32 {
        (self.now_us / 1000) as u32
    }
    fn now_us(&mut self) -> u32 {
        self.now_us += u64::from(self.tick_us);
        self.now_us as u32
    }
}

/// Speicherseiten; nie beschriebene lesen sich als 0xFF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages {
    size: usize,
    pages: BTreeMap<u32, Vec<u8>>,
}

impl Pages {
    fn new(size: usize) -> Self {
        Self {
            size,
            pages: BTreeMap::new(),
        }
    }
    pub fn get(&self, page: u32) -> Vec<u8> {
        self.pages
            .get(&page)
            .cloned()
            .unwrap_or_else(|| vec![0xFF; self.size])
    }
    /// Bits lassen sich nur löschen.
    fn program(&mut self, page: u32, at: usize, data: &[u8]) {
        let size = self.size;
        let p = self.pages.entry(page).or_insert_with(|| vec![0xFF; size]);
        for (i, b) in data.iter().enumerate() {
            p[(at + i) % size] &= b; // bricht wie im Baustein am Seitenende um
        }
    }
    fn erase(&mut self, first: u32, count: u32) {
        self.pages
            .retain(|p, _| !(first..first + count).contains(p));
    }
    pub fn read(&self, address: u64, len: usize) -> Vec<u8> {
        (address..address + len as u64)
            .map(|a| {
                let page = (a / self.size as u64) as u32;
                self.pages
                    .get(&page)
                    .map_or(0xFF, |p| p[(a % self.size as u64) as usize])
            })
            .collect()
    }
}

/// NOR-Flash (M25P16, W25Q…). Befehle während einer laufenden Arbeit und Schreiben ohne Freigabe wirken wie im
/// Baustein nicht; `ignored` zählt sie.
#[derive(Clone, Debug)]
pub struct NorChip {
    /// Antwort auf RDID (0x9F), danach 0
    pub id: Vec<u8>,
    pub mem: Pages,
    pub total: u64,
    pub pages_per_sector: u32,
    pub program_us: u64,
    pub erase_us: u64,
    pub ignored: usize,
    /// Antwortet nie „fertig", wie ein defekter Baustein
    pub stuck: bool,
    write_enabled: bool,
    long: bool,
    busy_until: u64,
}

impl NorChip {
    pub fn new(jedec: u32, sectors: u32, pages_per_sector: u32) -> Self {
        Self {
            id: jedec.to_be_bytes()[1..].to_vec(),
            mem: Pages::new(256),
            total: u64::from(sectors) * u64::from(pages_per_sector) * 256,
            pages_per_sector,
            program_us: 700,
            erase_us: 3_000,
            ignored: 0,
            stuck: false,
            write_enabled: false,
            long: false,
            busy_until: 0,
        }
    }
    /// Der Baustein arbeitet zum Zeitpunkt `now` noch.
    pub fn is_busy(&self, now: u64) -> bool {
        self.stuck || now < self.busy_until
    }
    fn address(&self, tx: &[u8]) -> (u64, usize) {
        let n = if self.long { 4 } else { 3 };
        let a = tx[1..=n].iter().fold(0u64, |a, b| a << 8 | u64::from(*b));
        (a % self.total, n + 1)
    }
    fn may_write(&mut self) -> bool {
        let ok = std::mem::take(&mut self.write_enabled);
        self.ignored += usize::from(!ok);
        ok
    }
}

impl Chip for NorChip {
    fn exchange(&mut self, now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        let busy = self.is_busy(now);
        if busy && tx[0] != 0x05 {
            self.ignored += 1;
            return rx;
        }
        match tx[0] {
            0x05 => rx[1..].fill(u8::from(busy) | u8::from(self.write_enabled) << 1),
            0x9F => {
                for (r, i) in rx[1..].iter_mut().zip(&self.id) {
                    *r = *i;
                }
            }
            0x06 => self.write_enabled = true,
            0x04 => self.write_enabled = false,
            0xB7 => self.long = true,
            0x03 => {
                let (a, n) = self.address(tx);
                let data = self.mem.read(a, tx.len() - n);
                rx[n..].copy_from_slice(&data);
            }
            0x02 if self.may_write() => {
                let (a, n) = self.address(tx);
                self.mem
                    .program((a / 256) as u32, (a % 256) as usize, &tx[n..]);
                self.busy_until = now + self.program_us;
            }
            0xD8 if self.may_write() => {
                let (a, _) = self.address(tx);
                let page = (a / 256) as u32;
                self.mem
                    .erase(page - page % self.pages_per_sector, self.pages_per_sector);
                self.busy_until = now + self.erase_us;
            }
            0xC7 if self.may_write() => {
                self.mem.pages.clear();
                self.busy_until = now + self.erase_us;
            }
            _ => {}
        }
        rx
    }
}

/// NAND-Flash (W25N…, MX35LF…) mit Seitenpuffer. Statusregister lesen mit 0x05 oder 0x0F, schreiben mit 0x01 oder 0x1F.
#[derive(Clone, Debug)]
pub struct NandChip {
    /// Antwort auf RDID; W25N: erst ein leeres Byte
    pub id: Vec<u8>,
    pub mem: Pages,
    pub program_us: u64,
    pub erase_us: u64,
    pub read_us: u64,
    pub ignored: usize,
    pub stuck: bool,
    /// Bits 4 und 5 im Statusregister nach dem Lesen einer Seite: 0 gut, 1 korrigiert, 2 und 3 nicht lesbar
    pub ecc: u8,
    pub protect: u8,
    pub config: u8,
    buffer: Vec<u8>,
    write_enabled: bool,
    busy_until: u64,
}

impl NandChip {
    pub fn new(id: &[u8]) -> Self {
        Self {
            id: id.to_vec(),
            mem: Pages::new(2048),
            program_us: 250,
            erase_us: 2_000,
            read_us: 60,
            ignored: 0,
            stuck: false,
            ecc: 0,
            protect: 0x7C,
            config: 0x18,
            buffer: vec![0xFF; 2048],
            write_enabled: false,
            busy_until: 0,
        }
    }
    fn page(tx: &[u8]) -> u32 {
        tx[1..4].iter().fold(0, |a, b| a << 8 | u32::from(*b))
    }
    fn column(tx: &[u8]) -> usize {
        usize::from(tx[1]) << 8 | usize::from(tx[2])
    }
    fn may_write(&mut self) -> bool {
        let ok = std::mem::take(&mut self.write_enabled) && self.protect & 0x7C == 0;
        self.ignored += usize::from(!ok);
        ok
    }
}

impl Chip for NandChip {
    fn exchange(&mut self, now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        let busy = self.stuck || now < self.busy_until;
        if busy && !matches!(tx[0], 0x05 | 0x0F) {
            self.ignored += 1;
            return rx;
        }
        match tx[0] {
            0x05 | 0x0F if tx.len() > 2 => {
                let v = match tx[1] {
                    0xA0 => self.protect,
                    0xB0 => self.config,
                    _ => u8::from(busy) | u8::from(self.write_enabled) << 1 | (self.ecc & 3) << 4,
                };
                rx[2..].fill(v);
            }
            0x01 | 0x1F if tx.len() > 2 => match tx[1] {
                0xA0 => self.protect = tx[2],
                0xB0 => self.config = tx[2],
                _ => {}
            },
            0x9F => {
                for (r, i) in rx[1..].iter_mut().zip(&self.id) {
                    *r = *i;
                }
            }
            0xFF => {
                self.write_enabled = false;
                self.busy_until = now + 500;
            }
            0x06 => self.write_enabled = true,
            0x04 => self.write_enabled = false,
            0x02 | 0x84 => {
                if tx[0] == 0x02 {
                    self.buffer.fill(0xFF);
                }
                let at = Self::column(tx);
                for (i, b) in tx[3..].iter().enumerate() {
                    if let Some(p) = self.buffer.get_mut(at + i) {
                        *p = *b;
                    }
                }
            }
            0x10 if self.may_write() => {
                let buffer = self.buffer.clone();
                self.mem.program(Self::page(tx), 0, &buffer);
                self.busy_until = now + self.program_us;
            }
            0xD8 if self.may_write() => {
                let page = Self::page(tx);
                self.mem.erase(page - page % 64, 64);
                self.busy_until = now + self.erase_us;
            }
            0x13 => {
                self.buffer = self.mem.get(Self::page(tx));
                self.busy_until = now + self.read_us;
            }
            0x03 => {
                let at = Self::column(tx);
                for (i, r) in rx.iter_mut().skip(4).enumerate() {
                    *r = self.buffer.get(at + i).copied().unwrap_or(0);
                }
            }
            _ => {}
        }
        rx
    }
}

/// F-RAM FM25V02A: schreibt sofort, ohne Löschen.
#[derive(Clone, Debug)]
pub struct FramChip {
    /// Neun Bytes Kennung
    pub id: Vec<u8>,
    pub mem: Vec<u8>,
    /// Bits 2 und 3 sperren den Speicher, Bit 7 das Register
    pub status: u8,
    /// Das Statusregister lässt sich nicht ändern (WP-Pin)
    pub locked: bool,
    pub ignored: usize,
    write_enabled: bool,
}

impl FramChip {
    pub fn new() -> Self {
        Self {
            id: vec![0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0xC2, 0x22, 0x08],
            mem: vec![0; 32768],
            status: 0,
            locked: false,
            ignored: 0,
            write_enabled: false,
        }
    }
    fn at(tx: &[u8]) -> usize {
        (usize::from(tx[1]) << 8 | usize::from(tx[2])) % 32768
    }
}

impl Default for FramChip {
    fn default() -> Self {
        Self::new()
    }
}

impl Chip for FramChip {
    fn exchange(&mut self, _now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        match tx[0] {
            0x9F => {
                for (r, i) in rx[1..].iter_mut().zip(&self.id) {
                    *r = *i;
                }
            }
            0x05 => rx[1..].fill(self.status | u8::from(self.write_enabled) << 1),
            0x06 => self.write_enabled = true,
            0x01 | 0x02 if !std::mem::take(&mut self.write_enabled) => self.ignored += 1,
            0x01 if !self.locked => self.status = tx[1] & 0x8C,
            0x02 if self.status & 0x0C == 0 => {
                for (i, b) in tx[3..].iter().enumerate() {
                    self.mem[(Self::at(tx) + i) % 32768] = *b;
                }
            }
            0x03 => {
                for (i, r) in rx.iter_mut().skip(3).enumerate() {
                    *r = self.mem[(Self::at(tx) + i) % 32768];
                }
            }
            _ => {}
        }
        rx
    }
}

/// Zwei gleiche Bausteine in einem Gehäuse (W25M…); 0xC2 wählt einen, der andere arbeitet weiter.
#[derive(Clone, Debug)]
pub struct DieChip<C> {
    pub id: Vec<u8>,
    pub dies: [C; 2],
    pub active: usize,
}

impl<C: Clone> DieChip<C> {
    pub fn new(id: &[u8], die: C) -> Self {
        Self {
            id: id.to_vec(),
            dies: [die.clone(), die],
            active: 0,
        }
    }
}

impl<C: Chip> Chip for DieChip<C> {
    fn exchange(&mut self, now: u64, tx: &[u8]) -> Vec<u8> {
        match tx {
            [0xC2, die] => {
                self.active = usize::from(*die) & 1;
                vec![0; 2]
            }
            [0x9F, ..] => {
                let mut rx = vec![0; tx.len()];
                for (r, i) in rx[1..].iter_mut().zip(&self.id) {
                    *r = *i;
                }
                rx
            }
            _ => self.dies[self.active].exchange(now, tx),
        }
    }
}

/// OSD-Baustein MAX7456 oder AT7456E: Register, Anzeige- und Zeichenspeicher.
#[derive(Clone, Debug)]
pub struct OsdChip {
    /// AT7456E: Bit 6 in CMAL lässt sich schreiben.
    pub at: bool,
    /// Statusregister, Bit 0 PAL, 1 NTSC, 2 kein Signal
    pub stat: u8,
    pub regs: [u8; 32],
    /// Zeichen auf dem Bildschirm
    pub screen: Vec<u8>,
    /// Zeichenspeicher: 256 Zeichen zu 64 Bytes, benutzt sind 54
    pub font: Vec<u8>,
    shadow: [u8; 64],
    /// Fortlaufendes Schreiben (DMM Bit 0) läuft, jedes Byte ist ein Zeichen.
    auto: bool,
    nvr_until: u64,
    reset_until: u64,
}

impl OsdChip {
    pub fn new() -> Self {
        let mut regs = [0; 32];
        regs[0x0C] = 0x1B; // OSDM
        Self {
            at: false,
            stat: 1,
            regs,
            screen: vec![0; 512],
            font: vec![0; 256 * 64],
            shadow: [0; 64],
            auto: false,
            nvr_until: 0,
            reset_until: 0,
        }
    }
    fn position(&self) -> usize {
        usize::from(self.regs[5] & 1) << 8 | usize::from(self.regs[6])
    }
    fn put(&mut self, c: u8) {
        let at = self.position();
        self.screen[at] = c;
        if self.regs[4] & 1 != 0 {
            let next = (at + 1) % 512;
            self.regs[5] = (next >> 8) as u8;
            self.regs[6] = next as u8;
        }
    }
    fn write(&mut self, now: u64, reg: u8, value: u8) {
        let r = usize::from(reg & 0x1F);
        self.regs[r] = match r {
            0x0A if !self.at => value & 0x3F,
            _ => value,
        };
        match r {
            0x00 if value & 2 != 0 => {
                let osdm = self.regs[0x0C];
                self.regs = [0; 32];
                self.regs[0x0C] = osdm;
                self.regs[0] = 2;
                self.reset_until = now + 100;
                self.auto = false;
            }
            0x04 => self.auto = value & 1 != 0,
            0x07 => self.put(value),
            0x08 if value & 0xF0 == 0xA0 && self.regs[0] & 8 == 0 => {
                let at = usize::from(self.regs[9]) * 64;
                self.font[at..at + 64].copy_from_slice(&self.shadow);
                self.nvr_until = now + 12_000;
            }
            0x0B => self.shadow[usize::from(self.regs[0x0A] & 0x3F)] = value,
            _ => {}
        }
    }
    fn read(&self, now: u64, reg: u8) -> u8 {
        match reg & 0x7F {
            0x20 => self.stat | u8::from(now < self.nvr_until) << 5,
            0x00 if now >= self.reset_until => self.regs[0] & !2,
            r => self.regs.get(usize::from(r)).copied().unwrap_or(0),
        }
    }
}

impl Default for OsdChip {
    fn default() -> Self {
        Self::new()
    }
}

impl Chip for OsdChip {
    fn exchange(&mut self, now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        let mut i = 0;
        while i < tx.len() {
            if self.auto {
                // 0xFF beendet das fortlaufende Schreiben, auch als Wert nach DMDI
                match tx[i] {
                    0xFF => {
                        self.auto = false;
                        self.regs[4] &= !1;
                        i += 1;
                    }
                    0x07 => {
                        if let Some(&c) = tx.get(i + 1) {
                            if c == 0xFF {
                                self.auto = false;
                                self.regs[4] &= !1;
                            } else {
                                self.put(c);
                            }
                        }
                        i += 2;
                    }
                    reg => {
                        if let Some(&v) = tx.get(i + 1) {
                            self.write(now, reg, v);
                        }
                        i += 2;
                    }
                }
            } else {
                if let Some(&v) = tx.get(i + 1) {
                    if tx[i] & 0x80 != 0 {
                        rx[i + 1] = self.read(now, tx[i]);
                    } else {
                        self.write(now, tx[i], v);
                    }
                }
                i += 2;
            }
        }
        rx
    }
}

#[repr(C)]
struct Ops {
    exchange: extern "C" fn(*mut c_void, *const u8, *mut u8, u32),
    clock: extern "C" fn(*mut c_void, u32),
    delay_us: extern "C" fn(*mut c_void, u32),
    micros: extern "C" fn(*mut c_void) -> u32,
    millis: extern "C" fn(*mut c_void) -> u32,
}

/// SAFETY für alle Rückrufe: `CSpi::call` setzt den Zeiger für die Dauer des C-Aufrufs aus `&mut SimSpi<C>`.
fn sim<'a, C: Chip>(p: *mut c_void) -> &'a mut SimSpi<C> {
    unsafe { &mut *p.cast() }
}
extern "C" fn exchange<C: Chip>(p: *mut c_void, tx: *const u8, rx: *mut u8, len: u32) {
    // SAFETY: C übergibt zwei Puffer dieser Länge.
    let (tx, rx) = unsafe {
        (
            std::slice::from_raw_parts(tx, len as usize),
            std::slice::from_raw_parts_mut(rx, len as usize),
        )
    };
    rx.copy_from_slice(&sim::<C>(p).phase(tx.to_vec()));
}
extern "C" fn clock<C: Chip>(p: *mut c_void, hz: u32) {
    sim::<C>(p).set_max_clock(hz);
}
extern "C" fn delay_us<C: Chip>(p: *mut c_void, us: u32) {
    sim::<C>(p).delay_us(us);
}
extern "C" fn micros<C: Chip>(p: *mut c_void) -> u32 {
    sim::<C>(p).now_us()
}
extern "C" fn millis<C: Chip>(p: *mut c_void) -> u32 {
    sim::<C>(p).now_ms()
}

/// Kenndaten eines Speichers, wie `flashGeometry_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CGeometry {
    pub sectors: u16,
    pub page_size: u16,
    pub sector_size: u32,
    pub total_size: u32,
    pub pages_per_sector: u16,
    /// 0 NOR, 1 NAND, 2 FRAM
    pub flash_type: u8,
    pub jedec_id: u32,
    pub max_read_clock_hz: u32,
    pub replacement_blocks: i32,
    pub buffer_read_mode: u8,
}

/// Die C-Seite mit eigenem Zustand und eigenem Bus. Mit `sim.dma` laufen Rückrufe erst bei [`CSpi::complete`] oder
/// wenn C selbst wartet.
pub struct CSpi<C: Chip> {
    handle: *mut c_void,
    pub sim: SimSpi<C>,
}

impl<C: Chip> CSpi<C> {
    pub fn new(sim: SimSpi<C>) -> Self {
        let c = Self {
            handle: load(concat!(env!("OUT_DIR"), "/bf_spi.so")),
            sim,
        };
        let ops = Ops {
            exchange: exchange::<C>,
            clock: clock::<C>,
            delay_us: delay_us::<C>,
            micros: micros::<C>,
            millis: millis::<C>,
        };
        // SAFETY: Signatur aus shim-spi/bus.c; C kopiert die Tabelle.
        unsafe { c.func::<extern "C" fn(*const Ops, bool)>("bf_spi_init")(&ops, c.sim.dma) };
        c
    }

    /// # Safety
    /// `F` muss die Signatur der C-Funktion haben.
    unsafe fn func<F: Copy>(&self, name: &str) -> F {
        let c = CString::new(name).expect("Name");
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        // SAFETY: Handle ist gültig; Typ vom Aufrufer zugesichert.
        unsafe {
            let p = dlsym(self.handle, c.as_ptr());
            assert!(!p.is_null(), "fehlt: {name}");
            std::mem::transmute_copy(&p)
        }
    }

    /// Eine Funktion des C-Originals aus `drivers/flash/flash.h`, `io/flashfs.h` oder `drivers/max7456.h`, auch
    /// `static`. Nur sofort aufrufen, nicht aufheben: Der Bus der Simulation gilt nur bis zum nächsten Zugriff.
    ///
    /// # Safety
    /// `F` muss genau die Signatur der C-Funktion haben.
    pub unsafe fn call<F: Copy>(&mut self, name: &str) -> F {
        let ctx: *mut SimSpi<C> = &mut self.sim;
        // SAFETY: Signatur aus shim-spi/bus.c, zweite vom Aufrufer zugesichert.
        unsafe {
            self.func::<extern "C" fn(*mut c_void)>("bf_spi_ctx")(ctx.cast());
            self.func(name)
        }
    }

    /// Beendet den laufenden Vorgang samt Rückrufen, wie der DMA-Interrupt.
    pub fn complete(&mut self) {
        // SAFETY: Signatur aus shim-spi/bus.c.
        unsafe { self.call::<extern "C" fn()>("bf_spi_complete")() }
    }

    /// Zahl der Aufrufe von `failureMode`
    pub fn failures(&mut self) -> i32 {
        // SAFETY: Signatur aus shim-spi/bus.c.
        unsafe { self.call::<extern "C" fn() -> i32>("bf_failures")() }
    }

    // Flash-Speicher (flash.c)
    pub fn flash_init(&mut self) -> bool {
        // SAFETY: Signatur aus shim-spi/bus.c.
        unsafe { self.call::<extern "C" fn() -> bool>("bf_flash_init")() }
    }
    pub fn flash_geometry(&mut self) -> CGeometry {
        // SAFETY: Aufbau wie flashGeometry_t; der Zeiger ist nie NULL.
        unsafe { *self.call::<extern "C" fn() -> *const CGeometry>("flashGetGeometry")() }
    }
    pub fn flash_is_ready(&mut self) -> bool {
        // SAFETY: Signatur aus flash.h.
        unsafe { self.call::<extern "C" fn() -> bool>("flashIsReady")() }
    }
    pub fn flash_erase_sector(&mut self, address: u32) {
        // SAFETY: Signatur aus flash.h.
        unsafe { self.call::<extern "C" fn(u32)>("flashEraseSector")(address) }
    }
    pub fn flash_erase_all(&mut self) {
        // SAFETY: Signatur aus flash.h.
        unsafe { self.call::<extern "C" fn()>("flashEraseCompletely")() }
    }
    /// Schreibt ein oder zwei Stücke in eine Seite; liefert die angenommene Zahl.
    /// Mit DMA kopiert C die Daten nicht: Sie müssen bis [`CSpi::complete`] leben, daher `'static`.
    pub fn flash_program(&mut self, address: u32, a: &'static [u8], b: &'static [u8]) -> u32 {
        type F = extern "C" fn(u32, *const u8, u32, *const u8, u32) -> u32;
        // SAFETY: Signatur aus shim-spi/bus.c, die Daten leben lange genug.
        unsafe {
            self.call::<F>("bf_flash_program")(
                address,
                a.as_ptr(),
                a.len() as u32,
                b.as_ptr(),
                b.len() as u32,
            )
        }
    }
    /// Summe der gemeldeten Bytes und Zahl der Rückrufe seit dem Anfang
    pub fn flash_written(&mut self) -> (u32, u32) {
        let (mut bytes, mut count) = (0, 0);
        // SAFETY: Signatur aus shim-spi/bus.c.
        unsafe {
            self.call::<extern "C" fn(*mut u32, *mut u32)>("bf_flash_written")(
                &mut bytes, &mut count,
            )
        };
        (bytes, count)
    }
    pub fn flash_flush(&mut self) {
        // SAFETY: Signatur aus flash.h.
        unsafe { self.call::<extern "C" fn()>("flashFlush")() }
    }
    pub fn flash_read(&mut self, address: u32, buf: &mut [u8]) -> i32 {
        // SAFETY: Signatur aus flash.h, Puffer mit dieser Länge.
        unsafe {
            self.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashReadBytes")(
                address,
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        }
    }

    /// OSD einrichten: Takt (0 halb, 1 normal, 2 doppelt), Bildnorm (0 Auto, 1 PAL, 2 NTSC), Verschiebung.
    /// Ergebnis wie `max7456InitStatus_e`.
    pub fn osd_init(&mut self, clock: u8, video: u8, h: i8, v: i8) -> i32 {
        // SAFETY: Signatur aus shim-spi/bus.c.
        unsafe {
            self.call::<extern "C" fn(u8, u8, i8, i8) -> i32>("bf_max_init")(clock, video, h, v)
        }
    }
}

impl<C: Chip> Drop for CSpi<C> {
    fn drop(&mut self) {
        // SAFETY: Handle stammt von dlopen und wird danach nicht mehr benutzt.
        unsafe { dlclose(self.handle) };
    }
}
