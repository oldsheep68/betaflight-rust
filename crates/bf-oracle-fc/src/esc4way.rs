// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüfstand für die ESC-Durchleitung: Motorleitungen mit nachgebildeten Bootloadern (BLHeli, SimonK), der Rechner am
//! anderen Ende und dazu der C-Code. Rust und C arbeiten je an einem gleich eingerichteten [`Bench`]; verglichen werden
//! jede Flanke mit ihrer Zeit, alle Antworten und die Speicher der Regler.
//!
//! Die Uhr läuft bei jeder Abfrage (`micros`, `millis`) um 1 µs und mit `delay_us` um die Wartezeit weiter, sonst nie.

use crate::{dlclose, dlsym, load};
use bf_hal_api::esc::EscLine;
use bf_hal_api::serial::Serial;
use std::collections::VecDeque;
use std::ffi::{c_void, CString};

/// Dauer eines Bits beim BLHeli-Bootloader
const BIT_US: u64 = 52;

/// Störung einer Antwort; jede empfangene Anfrage verbraucht einen Eintrag aus [`SimEsc::faults`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Keine Antwort
    Silent,
    /// Antwort beginnt erst nach dieser Zeit statt nach 200 µs
    Late(u32),
    /// Falsche Prüfsumme (nur Antworten mit Prüfsumme)
    BadChecksum,
    /// Dieser Status statt „in Ordnung"
    Status(u8),
    /// Antwort endet nach so vielen Bytes
    Cut(usize),
    /// So viele Bytes zu viel in der Antwort, mit passender Länge und Prüfsumme (nur SimonK)
    Extra(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bootloader {
    /// Niemand antwortet
    Missing,
    /// Kennung: 0xE801..=0xF8FF Silabs, 0x9307 / 0x930A / 0x930F / 0x940B Atmel, 0xNN06 ARM
    Blheli(u16),
    /// SimonK mit dem Protokoll STK500v2; Kennung wie bei Atmel
    Simonk(u16),
}

/// Ein Regler am Bootloader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimEsc {
    pub kind: Bootloader,
    pub flash: Vec<u8>,
    pub eeprom: Vec<u8>,
    pub faults: VecDeque<Fault>,
    /// Gültig empfangene Anfragen (ohne Prüfsumme)
    pub requests: Vec<Vec<u8>>,
    connected: bool,
    address: usize,
    /// Bytes, die als Nächstes in den Puffer gehören
    announced: Option<usize>,
    buffer: Vec<u8>,
}

fn crc_a001(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, &b| {
        (0..8).fold(crc ^ u16::from(b), |c, _| {
            if c & 1 != 0 {
                c >> 1 ^ 0xA001
            } else {
                c >> 1
            }
        })
    })
}

impl SimEsc {
    /// Speicher mit wiedererkennbarem Muster
    pub fn new(kind: Bootloader) -> Self {
        Self {
            kind,
            flash: (0..0x1_0000u32).map(|i| (i ^ i >> 8) as u8).collect(),
            eeprom: (0..0x1_0000u32).map(|i| (i * 7 + 3) as u8).collect(),
            faults: VecDeque::new(),
            requests: Vec::new(),
            connected: false,
            address: 0,
            announced: None,
            buffer: Vec::new(),
        }
    }

    fn store(memory: &mut [u8], address: &mut usize, data: &[u8]) {
        for &b in data {
            memory[*address & 0xFFFF] = b;
            *address += 1;
        }
    }

    fn fetch(memory: &[u8], address: &mut usize, len: usize) -> Vec<u8> {
        let data = (0..len).map(|i| memory[(*address + i) & 0xFFFF]).collect();
        *address += len;
        data
    }

    /// Antwort des BLHeli-Bootloaders: Bytes und zusätzliche Arbeitszeit
    fn blheli(&mut self, id: u16, rx: &[u8], fault: Fault) -> Option<(Vec<u8>, u64)> {
        let status = |ok: u8| match fault {
            Fault::Status(s) => s,
            _ => ok,
        };
        if rx.windows(6).any(|w| w == b"BLHeli") {
            self.requests.push(rx.to_vec());
            self.connected = true;
            self.announced = None;
            let [hi, lo] = id.to_be_bytes();
            return Some((vec![b'4', b'7', b'1', b'c', hi, lo, 6, 4, status(0x30)], 0));
        }
        if !self.connected || rx.len() < 3 {
            return None;
        }
        let (body, crc) = rx.split_at(rx.len() - 2);
        if crc_a001(body).to_le_bytes() != crc {
            self.announced = None;
            return Some((vec![0xC2], 0));
        }
        self.requests.push(body.to_vec());
        if let Some(len) = self.announced.take() {
            if len != body.len() {
                return Some((vec![0xC2], 0));
            }
            self.buffer = body.to_vec();
            return Some((vec![status(0x30)], 0));
        }
        let arm = id & 0xFF == 0x06;
        let atmel = matches!(id, 0x9307 | 0x930A | 0x930F | 0x940B);
        let count = |n: u8| if n == 0 { 256 } else { usize::from(n) };
        let mut read = None;
        let mut time = 0;
        match *body {
            [0, 0] => {
                self.connected = false;
                return None;
            }
            [0xFD, 0] => return Some((vec![status(0xC1)], 0)),
            [0xFF, 0, hi, lo] => self.address = usize::from(u16::from_be_bytes([hi, lo])),
            [0xFE, 0, hi, lo] => {
                self.announced = Some(usize::from(u16::from_be_bytes([hi, lo])));
                // „Puffer folgt" bestätigt der Bootloader nicht
                return matches!(fault, Fault::Status(_)).then(|| (vec![status(0)], 0));
            }
            [1, 1] => {
                Self::store(&mut self.flash, &mut self.address, &self.buffer);
                time = 5_000;
            }
            [2, 1] => {
                let page = if arm { 1024 } else { 512 };
                let start = self.address / page * page;
                self.flash[start..start + page].fill(0xFF);
                time = 30_000;
            }
            [3, n] if !atmel => {
                read = Some(Self::fetch(&self.flash, &mut self.address, count(n)));
            }
            [7, n] if atmel => {
                read = Some(Self::fetch(&self.flash, &mut self.address, count(n)));
            }
            [4, 1] if arm => {
                let at = self.address & 0xFFFF;
                let end = (at + self.buffer.len()).min(0x1_0000);
                if self.flash[at..end] != self.buffer[..] {
                    return Some((vec![status(0xC0)], 0));
                }
            }
            [4, n] if atmel => {
                read = Some(Self::fetch(&self.eeprom, &mut self.address, count(n)));
            }
            [5, 1] if atmel => {
                Self::store(&mut self.eeprom, &mut self.address, &self.buffer);
                time = 40_000;
            }
            _ => return Some((vec![0xC1], 0)),
        }
        let mut answer = read.unwrap_or_default();
        if !answer.is_empty() {
            let mut crc = crc_a001(&answer);
            if fault == Fault::BadChecksum {
                crc ^= 0x0100;
            }
            answer.extend(crc.to_le_bytes());
        }
        answer.push(status(0x30));
        Some((answer, time))
    }

    /// Antwort des SimonK-Bootloaders (STK500v2) samt Vorspann
    fn simonk(&mut self, id: u16, rx: &[u8], fault: Fault) -> Option<(Vec<u8>, u64)> {
        let packet = rx.strip_prefix(&[0xFF, 0xFF, 0x7F])?;
        let [0x1B, seq, hi, lo, 0x0E, body @ .., _] = packet else {
            return None;
        };
        let good = packet.iter().fold(0, |a, b| a ^ b) == 0;
        if !good || body.len() != usize::from(u16::from_be_bytes([*hi, *lo])) {
            return None;
        }
        self.requests.push(body.to_vec());
        let mut data = Vec::new();
        let mut time = 0;
        match *body {
            [0x01] => data = b"\x08AVRISP_2".to_vec(),
            [0x06, _, _, hi, lo] => self.address = usize::from(u16::from_be_bytes([hi, lo])),
            [0x1D, 4, 4, 0, cmd, 0, n, 0] => {
                let [hi, lo] = id.to_be_bytes();
                data = vec![0, cmd, 0, if n == 1 { hi } else { lo }, 0];
            }
            [0x12, ..] if body.len() == 7 => {
                self.flash.fill(0xFF);
                time = 20_000;
            }
            [0x14, hi, lo, 0xA0] => {
                let len = usize::from(u16::from_be_bytes([hi, lo]));
                data = Self::fetch(&self.flash, &mut self.address, len);
            }
            [0x16, hi, lo, 0xA0] => {
                let len = usize::from(u16::from_be_bytes([hi, lo]));
                data = Self::fetch(&self.eeprom, &mut self.address, len);
            }
            [cmd @ (0x13 | 0x15), hi, lo, 0, 0, 0, 0, 0, 0, 0, ref bytes @ ..]
                if bytes.len() == usize::from(u16::from_be_bytes([hi, lo])) =>
            {
                let memory = if cmd == 0x13 {
                    &mut self.flash
                } else {
                    &mut self.eeprom
                };
                Self::store(memory, &mut self.address, bytes);
                time = if cmd == 0x13 { 4_000 } else { 50_000 };
            }
            _ => return None,
        }
        if let Fault::Extra(n) = fault {
            data.extend((0..n).map(|i| 0xA5 ^ i as u8));
        }
        let status = match fault {
            Fault::Status(s) => s,
            _ => 0,
        };
        let [hi, lo] = ((data.len() + 2) as u16).to_be_bytes();
        let mut answer = vec![0x1B, *seq, hi, lo, 0x0E, body[0], status];
        answer.extend(data);
        let sum = answer.iter().fold(0, |a, b| a ^ b);
        answer.push(sum ^ u8::from(fault == Fault::BadChecksum));
        answer.splice(0..0, [0xFF, 0xFF, 0x7F]);
        Some((answer, time))
    }
}

/// Ein Vorgang auf einer Motorleitung oder an der Leuchte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    Level { esc: u8, high: bool },
    Output { esc: u8, on: bool },
    Led(bool),
}

/// Alle Motorleitungen mit Uhr.
pub struct Line {
    pub now_us: u64,
    pub escs: Vec<SimEsc>,
    /// Zeit und Vorgang
    pub log: Vec<(u64, LineOp)>,
    output: Vec<bool>,
    level: Vec<bool>,
    /// Flanken des Flugcontrollers seit dem Umschalten auf Ausgang
    sent: Vec<Vec<(u64, bool)>>,
    /// Flanken der Antwort und wie viele davon schon vorbei sind
    answer: Vec<(Vec<(u64, bool)>, usize)>,
}

impl Line {
    fn new(start_us: u64, escs: Vec<SimEsc>) -> Self {
        let n = escs.len();
        Self {
            now_us: start_us,
            escs,
            log: Vec::new(),
            output: vec![false; n],
            level: vec![true; n],
            sent: vec![Vec::new(); n],
            answer: vec![(Vec::new(), 0); n],
        }
    }

    fn uart_bytes(edges: &[(u64, bool)]) -> Vec<u8> {
        let at = |t: u64| {
            edges
                .iter()
                .take_while(|e| e.0 <= t)
                .last()
                .is_none_or(|e| e.1)
        };
        let mut bytes = Vec::new();
        let mut from = 0;
        while let Some(&(start, _)) = edges.iter().find(|e| e.0 >= from && !e.1) {
            let bit = |n: u64| at(start + n * BIT_US + BIT_US / 2);
            if bit(0) || !bit(9) {
                break; // kein Startbit oder kein Stoppbit
            }
            bytes.push((0..8).fold(0, |b, n| b | u8::from(bit(n + 1)) << n));
            from = start + 9 * BIT_US + BIT_US / 2;
        }
        bytes
    }

    fn uart_wave(start: u64, bytes: &[u8]) -> Vec<(u64, bool)> {
        let mut wave = Vec::new();
        for (i, b) in bytes.iter().enumerate() {
            let t = start + i as u64 * 10 * BIT_US;
            wave.push((t, false));
            for n in 0..8 {
                wave.push((t + (n + 1) * BIT_US, b >> n & 1 != 0));
            }
            wave.push((t + 9 * BIT_US, true));
        }
        wave
    }

    /// 1: 64 µs hoch, 64 µs tief; 0: zweimal 32 µs hoch, 32 µs tief
    fn stk_bytes(edges: &[(u64, bool)]) -> Vec<u8> {
        let mut bits = Vec::new();
        let mut half = false;
        for pair in edges.windows(2) {
            let [(up, true), (down, false)] = *pair else {
                continue;
            };
            if down - up > 48 {
                bits.push(true);
                half = false;
            } else if half {
                bits.push(false);
                half = false;
            } else {
                half = true;
            }
        }
        bits.chunks_exact(8)
            .map(|c| (0..8).fold(0, |b, n| b | u8::from(c[n]) << n))
            .collect()
    }

    fn stk_wave(start: u64, bytes: &[u8]) -> Vec<(u64, bool)> {
        let mut t = start;
        let mut wave = Vec::new();
        for n in 0..bytes.len() * 8 {
            let one = bytes[n / 8] >> (n % 8) & 1 != 0;
            let (pulses, len) = if one { (1, 64) } else { (2, 32) };
            for _ in 0..pulses {
                wave.push((t, true));
                wave.push((t + len, false));
                t += 2 * len;
            }
        }
        wave.push((t, true));
        wave
    }

    fn deliver(&mut self, esc: usize) {
        let edges = std::mem::take(&mut self.sent[esc]);
        let sim = &mut self.escs[esc];
        // Länger als 100 ms tief: Der Regler startet neu
        let low = edges
            .windows(2)
            .any(|p| !p[0].1 && p[1].1 && p[1].0 - p[0].0 > 100_000);
        if low {
            sim.connected = false;
            return;
        }
        if edges.is_empty() {
            return;
        }
        let bytes = match sim.kind {
            Bootloader::Missing => return,
            Bootloader::Blheli(_) => Self::uart_bytes(&edges),
            Bootloader::Simonk(_) => Self::stk_bytes(&edges),
        };
        let before = sim.requests.len();
        let fault = sim.faults.front().copied().unwrap_or(Fault::None);
        let answer = match sim.kind {
            Bootloader::Blheli(id) => sim.blheli(id, &bytes, fault),
            Bootloader::Simonk(id) => sim.simonk(id, &bytes, fault),
            Bootloader::Missing => None,
        };
        if sim.requests.len() != before {
            sim.faults.pop_front();
        }
        let Some((mut answer, time)) = answer else {
            return;
        };
        let delay = match fault {
            Fault::Silent => return,
            Fault::Late(us) => u64::from(us),
            _ => 200,
        };
        if let Fault::Cut(n) = fault {
            answer.truncate(n);
        }
        let start = self.now_us + delay + time;
        let wave = match sim.kind {
            Bootloader::Simonk(_) => Self::stk_wave(start, &answer),
            _ => Self::uart_wave(start, &answer),
        };
        self.answer[esc] = (wave, 0);
    }
}

impl EscLine for Line {
    fn micros(&mut self) -> u32 {
        self.now_us += 1;
        self.now_us as u32
    }
    fn millis(&mut self) -> u32 {
        self.now_us += 1;
        (self.now_us / 1000) as u32
    }
    fn delay_us(&mut self, us: u32) {
        self.now_us += u64::from(us);
    }
    fn is_high(&mut self, esc: u8) -> bool {
        let e = usize::from(esc);
        if self.output[e] {
            return self.level[e];
        }
        let (wave, next) = &mut self.answer[e];
        while wave.get(*next).is_some_and(|w| w.0 <= self.now_us) {
            *next += 1;
        }
        next.checked_sub(1).is_none_or(|i| wave[i].1)
    }
    fn set(&mut self, esc: u8, high: bool) {
        self.log.push((self.now_us, LineOp::Level { esc, high }));
        let e = usize::from(esc);
        self.level[e] = high;
        if self.output[e] {
            self.sent[e].push((self.now_us, high));
        }
    }
    fn set_output(&mut self, esc: u8, on: bool) {
        self.log.push((self.now_us, LineOp::Output { esc, on }));
        let e = usize::from(esc);
        let was = std::mem::replace(&mut self.output[e], on);
        if on && !was {
            self.answer[e] = (Vec::new(), 0);
            self.sent[e] = vec![(self.now_us, self.level[e])];
        } else if was && !on {
            self.deliver(e);
        }
    }
    fn led(&mut self, on: bool) {
        self.log.push((self.now_us, LineOp::Led(on)));
    }
}

/// Eine Antwort des Flugcontrollers an den Rechner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub cmd: u8,
    pub address: u16,
    pub data: Vec<u8>,
    pub ack: u8,
}

fn crc_xmodem(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, &b| {
        (0..8).fold(crc ^ u16::from(b) << 8, |c, _| {
            if c & 0x8000 != 0 {
                c << 1 ^ 0x1021
            } else {
                c << 1
            }
        })
    })
}

/// Rahmen vom Rechner zum Flugcontroller. `data` hat 1 bis 256 Bytes.
pub fn frame(cmd: u8, address: u16, data: &[u8]) -> Vec<u8> {
    let [hi, lo] = address.to_be_bytes();
    let mut f = vec![0x2F, cmd, hi, lo, data.len() as u8];
    f.extend(data);
    f.extend(crc_xmodem(&f).to_be_bytes());
    f
}

/// Der Rechner: schickt `input` und danach endlos „Verlassen" (0x34), damit jeder Ablauf endet.
pub struct Host {
    pub input: VecDeque<u8>,
    pub output: Vec<u8>,
}

impl Host {
    fn next(&mut self) -> u8 {
        if self.input.is_empty() {
            self.input.extend(frame(0x34, 0, &[0]));
        }
        self.input.pop_front().unwrap_or(0)
    }

    /// Zerlegt die Ausgabe; prüft Rahmen und Prüfsummen.
    pub fn answers(&self) -> Vec<Answer> {
        let mut rest = &self.output[..];
        let mut list = Vec::new();
        while !rest.is_empty() {
            let len = match rest[4] {
                0 => 256,
                n => usize::from(n),
            };
            let (f, tail) = rest.split_at(len + 8);
            assert_eq!(f[0], 0x2E, "Rahmenanfang");
            assert_eq!(crc_xmodem(&f[..len + 6]).to_be_bytes(), f[len + 6..]);
            list.push(Answer {
                cmd: f[1],
                address: u16::from_be_bytes([f[2], f[3]]),
                data: f[5..5 + len].to_vec(),
                ack: f[5 + len],
            });
            rest = tail;
        }
        list
    }
}

impl Serial for Host {
    fn read(&mut self) -> Option<u8> {
        Some(self.next())
    }
    fn available(&self) -> usize {
        self.input.len().max(1)
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.output.extend(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        self.output.extend(data);
    }
    fn tx_free(&self) -> usize {
        64
    }
    fn is_drained(&self) -> bool {
        true
    }
    fn is_connected(&self) -> bool {
        true
    }
}

/// Prüfstand für eine Seite. Rust: `process(&mut bench.host, &mut bench.line, …)`; C: [`CEsc`].
pub struct Bench {
    pub line: Line,
    pub host: Host,
}

impl Bench {
    pub fn new(start_us: u64, escs: Vec<SimEsc>, input: &[u8]) -> Self {
        Self {
            line: Line::new(start_us, escs),
            host: Host {
                input: input.iter().copied().collect(),
                output: Vec::new(),
            },
        }
    }

    /// Bricht bei der ersten Abweichung ab: Flanken mit Zeit, Speicher der Regler, Antworten an den Rechner.
    pub fn assert_same(&self, c: &Bench) {
        let (r, l) = (&self.line, &c.line);
        for (i, (a, b)) in r.log.iter().zip(&l.log).enumerate() {
            assert_eq!(a, b, "Vorgang {i} (links Rust, rechts C)");
        }
        assert_eq!(r.log.len(), l.log.len(), "Zahl der Vorgänge");
        for (i, (a, b)) in r.escs.iter().zip(&l.escs).enumerate() {
            assert!(a == b, "Regler {i}: Speicher oder Anfragen verschieden");
        }
        assert_eq!(self.host.output, c.host.output, "Antworten");
        assert_eq!(r.now_us, l.now_us, "Zeit am Ende");
    }
}

#[repr(C)]
struct Ops {
    micros: extern "C" fn(*mut c_void) -> u32,
    millis: extern "C" fn(*mut c_void) -> u32,
    delay_us: extern "C" fn(*mut c_void, u32),
    is_high: extern "C" fn(*mut c_void, u8) -> bool,
    set: extern "C" fn(*mut c_void, u8, bool),
    set_output: extern "C" fn(*mut c_void, u8, bool),
    led: extern "C" fn(*mut c_void, bool),
    available: extern "C" fn(*mut c_void) -> u32,
    read: extern "C" fn(*mut c_void) -> u8,
    write: extern "C" fn(*mut c_void, u8),
}

/// SAFETY für alle Rückrufe: [`CEsc::func`] setzt den Zeiger vor jedem C-Aufruf aus `&mut Bench`.
fn bench<'a>(p: *mut c_void) -> &'a mut Bench {
    unsafe { &mut *p.cast() }
}
extern "C" fn micros(p: *mut c_void) -> u32 {
    bench(p).line.micros()
}
extern "C" fn millis(p: *mut c_void) -> u32 {
    bench(p).line.millis()
}
extern "C" fn delay_us(p: *mut c_void, us: u32) {
    bench(p).line.delay_us(us);
}
extern "C" fn is_high(p: *mut c_void, esc: u8) -> bool {
    bench(p).line.is_high(esc)
}
extern "C" fn set(p: *mut c_void, esc: u8, high: bool) {
    bench(p).line.set(esc, high);
}
extern "C" fn set_output(p: *mut c_void, esc: u8, on: bool) {
    bench(p).line.set_output(esc, on);
}
extern "C" fn led(p: *mut c_void, on: bool) {
    bench(p).line.led(on);
}
extern "C" fn available(_: *mut c_void) -> u32 {
    1
}
extern "C" fn read(p: *mut c_void) -> u8 {
    bench(p).host.next()
}
extern "C" fn write(p: *mut c_void, b: u8) {
    bench(p).host.output.push(b);
}

/// Einzelne Vorgänge der beiden Bootloadertreiber in C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscCall {
    /// `BL_ConnectEx`
    Connect,
    /// `BL_SendCMDKeepAlive`
    KeepAlive,
    /// `BL_SendCMDRunRestartBootloader`
    Restart,
    /// `BL_ReadFlash` mit der Betriebsart (`imSIL_BLB` 1, `imATM_BLB` 2, `imARM_BLB` 4)
    ReadFlash(u8),
    ReadEeprom,
    PageErase,
    WriteFlash,
    WriteEeprom,
    /// `BL_VerifyFlash`, liefert den Status
    Verify,
    StkSignOn,
    /// `Stk_ConnectEx`
    StkConnect,
    StkChipErase,
    StkReadFlash,
    StkReadEeprom,
    StkWriteFlash,
    StkWriteEeprom,
}

/// C: `ioMem_t`
#[repr(C)]
struct IoMem {
    num_bytes: u8,
    addr_h: u8,
    addr_l: u8,
    ptr: *mut u8,
}

/// Die C-Seite mit eigenem Zustand und eigenem Prüfstand.
pub struct CEsc {
    handle: *mut c_void,
    pub bench: Box<Bench>,
    /// Die letzte Antwort schrieb über die 256 Bytes des Puffers hinaus.
    pub overrun: bool,
}

impl CEsc {
    /// `simonk`: mit SimonK-Bootloader übersetzt, sonst nur BLHeli
    pub fn new(bench: Bench, simonk: bool) -> Self {
        let mut c = Self {
            handle: load(if simonk {
                concat!(env!("OUT_DIR"), "/bf_4way.so")
            } else {
                concat!(env!("OUT_DIR"), "/bf_4way_blheli.so")
            }),
            bench: Box::new(bench),
            overrun: false,
        };
        let ops = Ops {
            micros,
            millis,
            delay_us,
            is_high,
            set,
            set_output,
            led,
            available,
            read,
            write,
        };
        let motors = c.bench.line.escs.len() as u32;
        let ctx: *mut Bench = &mut *c.bench;
        type F = extern "C" fn(*const Ops, *mut c_void, u32);
        // SAFETY: Signatur aus shim-4way/line.c; C kopiert die Tabelle.
        unsafe { c.func::<F>("bf_4way_begin")(&ops, ctx.cast(), motors) };
        c
    }

    fn symbol(&self, name: &str) -> *mut c_void {
        let n = CString::new(name).expect("Name");
        // SAFETY: Handle ist gültig.
        let p = unsafe { dlsym(self.handle, n.as_ptr()) };
        assert!(!p.is_null(), "fehlt: {name}");
        p
    }

    /// # Safety
    /// `F` muss die Signatur der C-Funktion haben.
    unsafe fn func<F: Copy>(&mut self, name: &str) -> F {
        let ctx: *mut Bench = &mut *self.bench;
        let set = self.symbol("bf_4way_ctx");
        let p = self.symbol(name);
        // SAFETY: erste Signatur aus shim-4way/line.c, zweite vom Aufrufer zugesichert.
        unsafe {
            std::mem::transmute::<*mut c_void, extern "C" fn(*mut c_void)>(set)(ctx.cast());
            assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
            std::mem::transmute_copy(&p)
        }
    }

    /// Ganzer Ablauf `esc4wayProcess` bis zum Befehl „Verlassen".
    pub fn run(&mut self) {
        // SAFETY: Signatur aus shim-4way/line.c.
        let released = unsafe { self.func::<extern "C" fn() -> bool>("bf_4way_run")() };
        assert!(released, "C gibt die Motoren wieder frei");
    }

    /// Ein einzelner Vorgang am Regler `esc`. `info` ist `DeviceInfo` (Byte 0 ungleich 0: verbunden).
    /// Rückgabe wie in C: 0 oder 1, bei [`EscCall::Verify`] der Status.
    pub fn call(
        &mut self,
        what: EscCall,
        esc: u8,
        info: &mut [u8; 4],
        address: u16,
        len: u8,
        buf: &mut [u8; 256],
    ) -> u8 {
        const GUARD: u8 = 0x6B;
        let mut memory = [GUARD; 1024];
        memory[..256].copy_from_slice(buf);
        let [addr_h, addr_l] = address.to_be_bytes();
        let mut io = IoMem {
            num_bytes: len,
            addr_h,
            addr_l,
            ptr: memory.as_mut_ptr(),
        };
        let device = self.symbol("DeviceInfo").cast::<[u8; 4]>();
        // SAFETY: `selected_esc` ist ein u8, `DeviceInfo` vier Bytes (serial_4way.c); die Signaturen stehen in
        // serial_4way_avrootloader.h und serial_4way_stk500v2.h. Der Puffer fasst die längste Antwort (511 Bytes).
        let result = unsafe {
            *self.symbol("selected_esc").cast::<u8>() = esc;
            *device = *info;
            type Plain = extern "C" fn() -> u8;
            type Info = extern "C" fn(*mut [u8; 4]) -> u8;
            type Mem = extern "C" fn(*mut IoMem) -> u8;
            match what {
                EscCall::Connect => self.func::<Info>("BL_ConnectEx")(device),
                EscCall::KeepAlive => self.func::<Plain>("BL_SendCMDKeepAlive")(),
                EscCall::Restart => {
                    type F = extern "C" fn(*mut [u8; 4]);
                    self.func::<F>("BL_SendCMDRunRestartBootloader")(device);
                    1
                }
                EscCall::ReadFlash(mode) => {
                    type F = extern "C" fn(u8, *mut IoMem) -> u8;
                    self.func::<F>("BL_ReadFlash")(mode, &mut io)
                }
                EscCall::ReadEeprom => self.func::<Mem>("BL_ReadEEprom")(&mut io),
                EscCall::PageErase => self.func::<Mem>("BL_PageErase")(&mut io),
                EscCall::WriteFlash => self.func::<Mem>("BL_WriteFlash")(&mut io),
                EscCall::WriteEeprom => self.func::<Mem>("BL_WriteEEprom")(&mut io),
                EscCall::Verify => self.func::<Mem>("BL_VerifyFlash")(&mut io),
                EscCall::StkSignOn => self.func::<Plain>("Stk_SignOn")(),
                EscCall::StkConnect => self.func::<Info>("Stk_ConnectEx")(device),
                EscCall::StkChipErase => self.func::<Plain>("Stk_Chip_Erase")(),
                EscCall::StkReadFlash => self.func::<Mem>("Stk_ReadFlash")(&mut io),
                EscCall::StkReadEeprom => self.func::<Mem>("Stk_ReadEEprom")(&mut io),
                EscCall::StkWriteFlash => self.func::<Mem>("Stk_WriteFlash")(&mut io),
                EscCall::StkWriteEeprom => self.func::<Mem>("Stk_WriteEEprom")(&mut io),
            }
        };
        // SAFETY: wie oben.
        *info = unsafe { *device };
        buf.copy_from_slice(&memory[..256]);
        self.overrun = memory[256..].iter().any(|&b| b != GUARD);
        result
    }
}

impl Drop for CEsc {
    fn drop(&mut self) {
        // SAFETY: Handle stammt aus `load`.
        unsafe { dlclose(self.handle) };
    }
}
