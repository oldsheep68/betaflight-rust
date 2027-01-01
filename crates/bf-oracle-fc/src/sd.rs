// SPDX-License-Identifier: GPL-3.0-or-later
//! Speicherkarte am SPI, Byte für Byte simuliert, und der C-Treiber dazu (shim-fat/sd.c). Rust und C arbeiten je an
//! einer eigenen, gleich eingerichteten [`SdCard`]; verglichen werden alle Bytes auf der Leitung.

use crate::{dlclose, dlsym, load};
use bf_hal_api::sdcard::{CardBus, CardStatus, Completion, BLOCK};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_int, c_void, CString};

/// Was auf der Leitung geschieht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    Clock(u32),
    /// CS tief oder hoch, nur bei einem Wechsel
    Select(bool),
    /// Gesendetes und empfangenes Byte
    Byte(u8, u8),
    DelayUs(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Command,
    /// Wartet auf das Startzeichen; `multi`: CMD25
    Token {
        multi: bool,
    },
    Data {
        multi: bool,
    },
}

/// Die Karte samt Bus und Uhr. Jedes Byte dauert 1 µs.
#[derive(Clone)]
pub struct SdCard {
    pub log: Vec<Wire>,
    pub blocks: BTreeMap<u32, [u8; BLOCK]>,
    pub now_us: u64,
    pub inserted: bool,
    /// 1: alte Karte, kennt CMD8 nicht; 2
    pub version: u8,
    /// Adressen in Blöcken statt Bytes (SDHC, SDXC)
    pub high_capacity: bool,
    pub cid: [u8; 16],
    pub csd: [u8; 16],
    /// So lange dauert die Einrichtung nach dem ersten ACMD41
    pub init_ms: u32,
    pub read_us: u64,
    pub write_us: u64,
    /// Leere Bytes vor jeder Antwort, bis 7 erlaubt
    pub gap: usize,
    /// Die nächsten so vielen Blöcke lehnt die Karte ab (CRC-Fehler)
    pub reject_writes: u32,
    /// Die nächsten so vielen Lesebefehle enden mit einem Fehlerzeichen statt Daten
    pub fail_reads: u32,
    /// Die Karte bleibt beschäftigt
    pub stuck: bool,
    /// Antwortet auf nichts
    pub mute: bool,
    /// Kommandos in der Reihenfolge: Nummer und Argument
    pub commands: Vec<(u8, u32)>,
    select: bool,
    command: Vec<u8>,
    out: VecDeque<u8>,
    later: Option<(u64, Vec<u8>)>,
    mode: Mode,
    data: Vec<u8>,
    answer: Option<u8>,
    address: u32,
    busy_until: u64,
    app: bool,
    idle: bool,
    ready_at: Option<u64>,
    /// Begonnenes Senden eines Blocks, nur für Rust; endet mit [`SdCard::complete`]
    pending: Option<Vec<u8>>,
}

impl SdCard {
    /// SDHC-Karte mit `n` mal 512 kB
    pub fn new(n: u32) -> Self {
        let mut csd = [0; 16];
        csd[0] = 0x40;
        let size = n - 1;
        csd[7] = (size >> 16) as u8 & 0x3F;
        csd[8] = (size >> 8) as u8;
        csd[9] = size as u8;
        csd[15] = 1;
        Self {
            log: Vec::new(),
            blocks: BTreeMap::new(),
            now_us: 500_000,
            inserted: true,
            version: 2,
            high_capacity: true,
            cid: *b"\x03SDSU08G\x80\x12\x34\x56\x78\x01\x0A\x01",
            csd,
            init_ms: 50,
            read_us: 300,
            write_us: 800,
            gap: 1,
            reject_writes: 0,
            fail_reads: 0,
            stuck: false,
            mute: false,
            commands: Vec::new(),
            select: false,
            command: Vec::new(),
            out: VecDeque::new(),
            later: None,
            mode: Mode::Command,
            data: Vec::new(),
            answer: None,
            address: 0,
            busy_until: 0,
            app: false,
            idle: true,
            ready_at: None,
            pending: None,
        }
    }
    pub fn block(&self, n: u32) -> [u8; BLOCK] {
        self.blocks.get(&n).copied().unwrap_or([0; BLOCK])
    }
    /// Beendet das Senden eines Blocks, wie der DMA-Interrupt. In C [`CSd::complete`].
    pub fn complete(&mut self) {
        if let Some(all) = self.pending.take() {
            self.cs(true);
            for b in all {
                self.exchange(b);
            }
        }
    }
    fn cs(&mut self, low: bool) {
        if self.select != low {
            self.select = low;
            self.log.push(Wire::Select(low));
            self.command.clear();
            if !low {
                self.out.clear();
            }
        }
    }
    fn exchange(&mut self, tx: u8) -> u8 {
        let rx = if self.select && !self.mute {
            self.step(tx)
        } else {
            0xFF
        };
        self.now_us += 1;
        self.log.push(Wire::Byte(tx, rx));
        rx
    }
    fn step(&mut self, tx: u8) -> u8 {
        // Das Urteil über einen Block kommt noch vor dem Beschäftigtsein
        if let Some(a) = self.answer.take() {
            return a;
        }
        if self.stuck || self.now_us < self.busy_until {
            return 0;
        }
        match self.mode {
            Mode::Data { multi } => {
                self.data.push(tx);
                if self.data.len() == BLOCK + 2 {
                    let ok = self.reject_writes == 0;
                    self.reject_writes = self.reject_writes.saturating_sub(1);
                    self.answer = Some(if ok { 0xE5 } else { 0xEB });
                    if ok {
                        let mut b = [0; BLOCK];
                        b.copy_from_slice(&self.data[..BLOCK]);
                        self.blocks.insert(self.address, b);
                        self.address += 1;
                        self.busy_until = self.now_us + 2 + self.write_us;
                    }
                    self.mode = if multi {
                        Mode::Token { multi }
                    } else {
                        Mode::Command
                    };
                    return 0xFF;
                }
                return 0xFF;
            }
            Mode::Token { multi } => match (tx, multi) {
                (0xFE, false) | (0xFC, true) => {
                    self.mode = Mode::Data { multi };
                    self.data.clear();
                    return 0xFF;
                }
                (0xFD, true) => {
                    self.mode = Mode::Command;
                    // ohne Schreibzeit ist die Karte sofort fertig
                    self.busy_until = self.now_us + self.write_us / 2;
                    return 0xFF;
                }
                _ => {}
            },
            Mode::Command => {}
        }
        if self.out.is_empty() {
            let now = self.now_us;
            if let Some((_, data)) = self.later.take_if(|(at, _)| *at <= now) {
                self.out.extend(data);
            }
        }
        if !self.command.is_empty() || (tx & 0xC0 == 0x40 && self.out.is_empty()) {
            self.command.push(tx);
            if self.command.len() == 6 {
                self.execute();
            }
            return 0xFF;
        }
        self.out.pop_front().unwrap_or(0xFF)
    }
    fn execute(&mut self) {
        let c = std::mem::take(&mut self.command);
        let number = c[0] & 0x3F;
        let arg = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
        self.commands.push((number, arg));
        let app = std::mem::take(&mut self.app);
        self.mode = Mode::Command;
        self.later = None;
        let r1 = u8::from(self.idle);
        let sector = if self.high_capacity { arg } else { arg / 512 };
        let mut data = None;
        let mut wait = 20;
        let answer: Vec<u8> = match number {
            0 => {
                self.idle = true;
                self.ready_at = None;
                vec![1]
            }
            8 if self.version == 2 => vec![r1, 0, 0, 1, arg as u8],
            55 => {
                self.app = true;
                vec![r1]
            }
            41 if app => {
                let at = *self
                    .ready_at
                    .get_or_insert(self.now_us + u64::from(self.init_ms) * 1000);
                self.idle = self.now_us < at;
                vec![u8::from(self.idle)]
            }
            23 if app => vec![r1],
            58 => {
                let ccs = if self.high_capacity { 0xC0 } else { 0x80 };
                vec![r1, ccs, 0xFF, 0x80, 0]
            }
            9 => {
                data = Some(self.csd.to_vec());
                vec![r1]
            }
            10 => {
                data = Some(self.cid.to_vec());
                vec![r1]
            }
            16 => vec![r1],
            17 => {
                wait = self.read_us;
                if self.fail_reads > 0 {
                    self.fail_reads -= 1;
                    self.later = Some((self.now_us + wait, vec![0x08]));
                } else {
                    data = Some(self.block(sector).to_vec());
                }
                vec![r1]
            }
            24 | 25 => {
                self.address = sector;
                self.mode = Mode::Token {
                    multi: number == 25,
                };
                vec![r1]
            }
            _ => vec![r1 | 4],
        };
        self.out.clear();
        self.out.extend(std::iter::repeat_n(0xFF, self.gap));
        self.out.extend(answer);
        if let Some(d) = data {
            // CSD und CID kommen nach höchstens 8 Bytes
            let at = if number == 17 { self.now_us + wait } else { 0 };
            let mut all = vec![0xFE];
            all.extend(d);
            all.extend([0x12, 0x34]);
            self.later = Some((at, all));
        }
    }
}

impl CardBus for SdCard {
    fn set_max_clock(&mut self, hz: u32) {
        self.log.push(Wire::Clock(hz));
    }
    fn idle_clocks(&mut self, bytes: usize) {
        self.cs(false);
        for _ in 0..bytes {
            self.exchange(0xFF);
        }
    }
    fn write(&mut self, data: &[u8]) {
        self.complete();
        self.cs(true);
        for b in data {
            self.exchange(*b);
        }
    }
    fn read(&mut self, data: &mut [u8]) {
        self.complete();
        self.cs(true);
        for b in data {
            *b = self.exchange(0xFF);
        }
    }
    fn start_block(&mut self, token: u8, data: &[u8; BLOCK]) {
        self.complete();
        self.pending = Some([&[0xFF, token], &data[..]].concat());
    }
    fn busy(&mut self) -> bool {
        self.pending.is_some()
    }
    fn release(&mut self) {
        self.complete();
        self.log.push(Wire::DelayUs(10));
        self.now_us += 10;
        self.cs(false);
    }
    fn inserted(&self) -> bool {
        self.inserted
    }
    fn now_ms(&self) -> u32 {
        (self.now_us / 1000) as u32
    }
    fn delay_ms(&mut self, ms: u32) {
        self.log.push(Wire::DelayUs(ms * 1000));
        self.now_us += u64::from(ms) * 1000;
    }
}

#[repr(C)]
struct Ops {
    exchange: extern "C" fn(*mut c_void, u8) -> u8,
    select: extern "C" fn(*mut c_void, bool),
    clock: extern "C" fn(*mut c_void, u32),
    delay: extern "C" fn(*mut c_void, u32),
    millis: extern "C" fn(*mut c_void) -> u32,
    inserted: extern "C" fn(*mut c_void) -> bool,
}
fn card<'a>(ctx: *mut c_void) -> &'a mut SdCard {
    // SAFETY: `CSd::new` übergibt die Adresse der Karte in der Box; C ruft nur während eines Aufrufs zurück.
    unsafe { &mut *ctx.cast::<SdCard>() }
}
extern "C" fn exchange(ctx: *mut c_void, tx: u8) -> u8 {
    card(ctx).exchange(tx)
}
extern "C" fn select(ctx: *mut c_void, low: bool) {
    card(ctx).cs(low);
}
extern "C" fn clock(ctx: *mut c_void, hz: u32) {
    card(ctx).set_max_clock(hz);
}
extern "C" fn delay(ctx: *mut c_void, us: u32) {
    let c = card(ctx);
    c.log.push(Wire::DelayUs(us));
    c.now_us += u64::from(us);
}
extern "C" fn millis(ctx: *mut c_void) -> u32 {
    card(ctx).now_ms()
}
extern "C" fn inserted(ctx: *mut c_void) -> bool {
    card(ctx).inserted
}

/// Angaben der Karte. C: `sdcardMetadata_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CInfo {
    pub blocks: u32,
    pub oem: u16,
    pub manufacturer: u8,
    pub product: [u8; 5],
    pub serial: u32,
    pub revision_major: u8,
    pub revision_minor: u8,
    pub year: u16,
    pub month: u8,
}

/// Der C-Treiber mit eigener Karte.
pub struct CSd {
    handle: *mut c_void,
    card: Box<SdCard>,
}

/// Zustand des C-Treibers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CState {
    /// C: `sdcardState_e`: 0 keine Karte, 1 Reset, 2 Einrichtung, 3 wartet auf CID, 4 bereit, 5 liest, 6 sendet,
    /// 7 wartet auf das Schreiben, 8 mehrere Blöcke, 9 beendet mehrere Blöcke
    pub state: u32,
    pub failures: u32,
    pub version: u32,
    pub high_capacity: bool,
    pub blocks: u32,
    pub multi_remain: u32,
    /// `sdcard_isInserted() && sdcard_isFunctional()`
    pub working: bool,
}

impl CSd {
    /// Richtet den Treiber ein (`sdcard_init`).
    pub fn new(card: SdCard) -> Self {
        let mut c = Self {
            handle: load(concat!(env!("OUT_DIR"), "/bf_sd.so")),
            card: Box::new(card),
        };
        let ops = Ops {
            exchange,
            select,
            clock,
            delay,
            millis,
            inserted,
        };
        let ctx: *mut SdCard = &mut *c.card;
        // SAFETY: Signatur wie in shim-fat/sd.c; die Box lebt so lange wie die Bibliothek.
        unsafe { c.sym::<extern "C" fn(*mut c_void, *const Ops)>("bf_sd_start")(ctx.cast(), &ops) };
        c
    }
    /// # Safety
    /// `T` muss der Funktionstyp von `name` sein.
    unsafe fn sym<T: Copy>(&self, name: &str) -> T {
        let c = CString::new(name).expect("Name");
        let p = dlsym(self.handle, c.as_ptr());
        assert!(!p.is_null(), "{name} fehlt");
        std::mem::transmute_copy(&p)
    }
    pub fn card(&self) -> &SdCard {
        &self.card
    }
    pub fn card_mut(&mut self) -> &mut SdCard {
        &mut self.card
    }
    pub fn poll(&self) -> bool {
        // SAFETY: Signatur wie in shim-fat/sd.c.
        unsafe { self.sym::<extern "C" fn() -> bool>("bf_sd_poll")() }
    }
    /// Beendet das Senden eines Blocks, wie der DMA-Interrupt
    pub fn complete(&self) {
        // SAFETY: Signatur wie in shim-fat/sd.c.
        unsafe { self.sym::<extern "C" fn()>("bf_sd_complete")() }
    }
    pub fn completion(&self) -> Option<Completion> {
        let (mut sector, mut ok) = (0, false);
        // SAFETY: Signatur wie in shim-fat/sd.c.
        let kind = unsafe {
            self.sym::<extern "C" fn(*mut u32, *mut bool) -> c_int>("bf_sd_done")(
                &mut sector,
                &mut ok,
            )
        };
        (kind != 0).then_some(Completion {
            write: kind == 2,
            sector,
            ok,
        })
    }
    pub fn block(&self) -> [u8; BLOCK] {
        // SAFETY: Signatur wie in shim-fat/sd.c; der Puffer hat 512 Bytes.
        unsafe { *self.sym::<extern "C" fn() -> *const [u8; BLOCK]>("bf_sd_block")() }
    }
    pub fn read(&self, sector: u32) -> bool {
        // SAFETY: Signatur wie in shim-fat/sd.c.
        unsafe { self.sym::<extern "C" fn(u32) -> bool>("bf_sd_read")(sector) }
    }
    pub fn begin_write(&self, sector: u32, count: u32) -> CardStatus {
        // SAFETY: Signatur wie in shim-fat/sd.c.
        status(unsafe {
            self.sym::<extern "C" fn(u32, u32) -> c_int>("bf_sd_begin")(sector, count)
        })
    }
    pub fn write(&self, sector: u32, data: &[u8; BLOCK]) -> CardStatus {
        // SAFETY: Signatur wie in shim-fat/sd.c.
        status(unsafe {
            self.sym::<extern "C" fn(u32, *const u8) -> c_int>("bf_sd_write")(sector, data.as_ptr())
        })
    }
    pub fn info(&self) -> CInfo {
        let mut v = CInfo::default();
        // SAFETY: Signatur und Aufbau wie in shim-fat/sd.c und drivers/sdcard.h.
        unsafe { self.sym::<extern "C" fn(*mut CInfo)>("bf_sd_info")(&mut v) };
        v
    }
    pub fn state(&self) -> CState {
        let mut v = [0u32; 7];
        // SAFETY: Signatur wie in shim-fat/sd.c.
        unsafe { self.sym::<extern "C" fn(*mut u32)>("bf_sd_state")(v.as_mut_ptr()) };
        CState {
            state: v[0],
            failures: v[1],
            version: v[2],
            high_capacity: v[3] != 0,
            blocks: v[4],
            multi_remain: v[5],
            working: v[6] != 0,
        }
    }
}

fn status(v: c_int) -> CardStatus {
    match v {
        0 => CardStatus::InProgress,
        1 => CardStatus::Busy,
        2 => CardStatus::Done,
        _ => CardStatus::Failed,
    }
}

impl Drop for CSd {
    fn drop(&mut self) {
        // SAFETY: Handle aus load, danach nicht mehr benutzt.
        unsafe { dlclose(self.handle) };
    }
}
