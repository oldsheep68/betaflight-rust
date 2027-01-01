// SPDX-License-Identifier: GPL-3.0-or-later
//! Simulierter Baustein mit Registern an I2C oder SPI, dazu die C-Treiber für Barometer, Kompass und Gyro.
//! Rust- und C-Treiber arbeiten je mit einem gleich eingerichteten [`SimChip`]; verglichen wird das Protokoll.

use crate::{dlclose, dlsym, load};
use bf_hal_api::bus::SensorBus;
use bf_hal_api::device::{BusKind, DeviceBus};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void, CString};

/// Ein Vorgang, Registeradresse wie auf der Leitung (SPI lesen: mit 0x80).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusOp {
    Clock(u32),
    ReleaseCs,
    /// I2C-Adresse (SPI: 0), Register, Wert
    Write(u8, u8, u8),
    StartWrite(u8, u8, u8),
    /// I2C-Adresse (SPI: 0), Register, Anzahl
    Read(u8, u8, usize),
    StartRead(u8, u8, usize),
    DelayUs(u32),
    /// Weiteres Byte derselben Übertragung nach `Write` (nur Gyrotreiber)
    WriteNext(u8),
    /// CS von Hand gesetzt (nur Gyrotreiber)
    Cs(bool),
}

/// Der Baustein. Einrichten mit `set`, `answer`, `on_write`, `fail`, `busy_polls`.
#[derive(Clone, Debug)]
pub struct SimChip {
    pub log: Vec<BusOp>,
    /// Antwortet nur unter dieser I2C-Adresse; `None`: unter jeder
    pub only_address: Option<u8>,
    /// So oft meldet `busy` nach jedem begonnenen Vorgang `true` (nur I2C).
    pub busy_polls: u32,
    /// Nummern der Busvorgänge ab 0, die fehlschlagen: blockierende und `Start…` liefern `false`.
    pub fail: Vec<usize>,
    /// Nummern der Lesevorgänge, die beginnen, aber mit `error` enden (nur I2C).
    pub fail_late: Vec<usize>,
    /// Bytes ohne Bedeutung vor den Daten (BMP388 an SPI: 1)
    pub dummy: usize,
    pub now_us: u32,
    /// Register hinter einem Adressfenster (ICM-456xx, ICM-56686): Zwei Bytes ab 0x7C wählen die Adresse, ein drittes
    /// schreibt; Lesen von 0x7E liefert den Wert. Einschalten mit `Some`.
    pub indirect: Option<HashMap<u16, u8>>,
    /// Adressen hinter dem Fenster, die das Schreiben überhören
    pub indirect_stuck: Vec<u16>,
    window: u16,
    kind: BusKind,
    address: u8,
    regs: HashMap<u8, u8>,
    answers: HashMap<u8, VecDeque<Vec<u8>>>,
    rules: Vec<(u8, u8, u8, Vec<u8>)>,
    count: usize,
    polls: u32,
    pending: Option<Vec<u8>>,
    error: bool,
}

impl SimChip {
    pub fn new(kind: BusKind) -> Self {
        Self {
            log: Vec::new(),
            only_address: None,
            busy_polls: 1,
            fail: Vec::new(),
            fail_late: Vec::new(),
            dummy: 0,
            now_us: 1_000_000,
            indirect: None,
            indirect_stuck: Vec::new(),
            window: 0,
            kind,
            address: 0,
            regs: HashMap::new(),
            answers: HashMap::new(),
            rules: Vec::new(),
            count: 0,
            polls: 0,
            pending: None,
            error: false,
        }
    }

    /// Belegt Register ab `reg`. Nie belegte liefern 0.
    pub fn set(&mut self, reg: u8, data: &[u8]) {
        for (i, b) in data.iter().enumerate() {
            self.regs.insert(reg.wrapping_add(i as u8), *b);
        }
    }

    /// Der nächste Lesezugriff ab genau `reg` liefert diese Bytes, danach gelten wieder die Register.
    /// Mehrere Antworten kommen nacheinander.
    pub fn answer(&mut self, reg: u8, data: &[u8]) {
        self.answers
            .entry(reg)
            .or_default()
            .push_back(data.to_vec());
    }

    /// Wird `value` nach `reg` geschrieben, erhalten die Register ab `then` diese Bytes.
    pub fn on_write(&mut self, reg: u8, value: u8, then: u8, data: &[u8]) {
        self.rules.push((reg, value, then, data.to_vec()));
    }

    /// Zuletzt geschriebener oder gesetzter Wert.
    pub fn get(&self, reg: u8) -> u8 {
        self.regs.get(&reg).copied().unwrap_or(0)
    }

    /// Zahl der Busvorgänge bisher, Grundlage für `fail` und `fail_late`.
    pub fn transfers(&self) -> usize {
        self.count
    }

    fn begin(&mut self) -> Option<usize> {
        let n = self.count;
        self.count += 1;
        self.now_us = self.now_us.wrapping_add(100);
        let there =
            self.kind == BusKind::Spi || self.only_address.is_none_or(|a| a == self.address);
        (there && !self.fail.contains(&n) && self.polls == 0 && self.pending.is_none()).then_some(n)
    }

    /// Register wie im Baustein: An SPI gehören Lese- und Mehrfachbit nicht zur Adresse.
    fn resolve(&self, wire: u8) -> u8 {
        let known = |r: &u8| self.regs.contains_key(r) || self.answers.contains_key(r);
        match self.kind {
            BusKind::I2c => wire,
            BusKind::Spi => [wire, wire & 0x7F, wire & 0x3F]
                .into_iter()
                .find(known)
                .unwrap_or(wire & 0x7F),
        }
    }

    fn data(&mut self, wire: u8, len: usize) -> Vec<u8> {
        let reg = self.resolve(wire);
        if let (Some(map), 0x7E) = (&self.indirect, reg) {
            let value = map.get(&self.window).copied().unwrap_or(0);
            self.regs.insert(reg, value);
        }
        let mut out = vec![0xEE; self.dummy.min(len)];
        let once = self.answers.get_mut(&reg).and_then(VecDeque::pop_front);
        for i in 0..len - out.len() {
            let stored = self.get(reg.wrapping_add(i as u8));
            out.push(
                once.as_ref()
                    .and_then(|a| a.get(i))
                    .copied()
                    .unwrap_or(stored),
            );
        }
        out
    }

    fn store(&mut self, wire: u8, value: u8) {
        let reg = self.resolve(wire);
        self.regs.insert(reg, value);
        for (r, v, then, data) in self.rules.clone() {
            if (r == wire || r == reg) && v == value {
                self.set(then, &data);
            }
        }
    }

    fn addr(&self) -> u8 {
        match self.kind {
            BusKind::I2c => self.address,
            BusKind::Spi => 0,
        }
    }
}

impl DeviceBus for SimChip {
    fn kind(&self) -> BusKind {
        self.kind
    }
    fn address(&self) -> u8 {
        self.addr()
    }
    fn set_address(&mut self, address: u8) {
        self.address = address;
    }
    fn set_max_clock(&mut self, hz: u32) {
        assert_eq!(self.kind, BusKind::Spi, "SPI-Takt an I2C");
        self.log.push(BusOp::Clock(hz));
    }
    fn release_cs(&mut self) {
        assert_eq!(self.kind, BusKind::Spi, "CS an I2C");
        self.log.push(BusOp::ReleaseCs);
    }
    fn raw_write_reg(&mut self, reg: u8, value: u8) -> bool {
        self.log.push(BusOp::Write(self.addr(), reg, value));
        let ok = self.begin().is_some();
        if ok {
            self.store(reg, value);
        }
        ok
    }
    fn raw_read_regs(&mut self, reg: u8, buf: &mut [u8]) -> bool {
        self.log.push(BusOp::Read(self.addr(), reg, buf.len()));
        let ok = self.begin().is_some();
        if ok {
            buf.copy_from_slice(&self.data(reg, buf.len()));
        }
        ok
    }
    fn raw_start_write(&mut self, reg: u8, value: u8) -> bool {
        self.log.push(BusOp::StartWrite(self.addr(), reg, value));
        let ok = self.begin().is_some();
        if ok {
            self.store(reg, value);
            self.error = false;
            self.polls = if self.kind == BusKind::I2c {
                self.busy_polls
            } else {
                0
            };
        }
        ok
    }
    fn raw_start_read(&mut self, reg: u8, len: u8) -> bool {
        self.log
            .push(BusOp::StartRead(self.addr(), reg, len.into()));
        let Some(n) = self.begin() else { return false };
        let data = self.data(reg, len.into());
        self.error = self.kind == BusKind::I2c && self.fail_late.contains(&n);
        self.pending = (!self.error).then_some(data);
        self.polls = if self.kind == BusKind::I2c {
            self.busy_polls
        } else {
            0
        };
        true
    }
    fn busy(&mut self, error: &mut bool) -> bool {
        if self.kind == BusKind::Spi {
            return false;
        }
        if self.polls > 0 {
            self.polls -= 1;
            return true;
        }
        *error = self.error;
        false
    }
    fn finish_read(&mut self, buf: &mut [u8]) -> bool {
        if self.polls > 0 {
            return false;
        }
        match self.pending.take() {
            Some(data) => {
                assert_eq!(buf.len(), data.len(), "andere Länge als bei start_read");
                buf.copy_from_slice(&data);
                true
            }
            None => false,
        }
    }
    fn delay_us(&mut self, us: u32) {
        self.log.push(BusOp::DelayUs(us));
        self.now_us = self.now_us.wrapping_add(us);
    }
    fn now_ms(&mut self) -> u32 {
        self.now_us / 1000
    }
}

/// Für die Gyrotreiber. Fehler meldet dieser Bus nicht: Ein misslungenes Lesen liefert 0.
impl SensorBus for SimChip {
    fn set_max_clock(&mut self, hz: u32) {
        self.log.push(BusOp::Clock(hz));
    }
    fn write_reg(&mut self, reg: u8, value: u8) {
        self.raw_write_reg(reg, value);
    }
    fn write_regs(&mut self, reg: u8, data: &[u8]) {
        let Some((first, rest)) = data.split_first() else {
            return;
        };
        if let (Some(map), 0x7C, [lo, value @ ..]) = (&mut self.indirect, reg, rest) {
            self.window = u16::from_be_bytes([*first, *lo]);
            if let ([v], false) = (value, self.indirect_stuck.contains(&self.window)) {
                map.insert(self.window, *v);
            }
        }
        self.raw_write_reg(reg, *first);
        for (i, v) in rest.iter().enumerate() {
            self.log.push(BusOp::WriteNext(*v));
            self.store(reg.wrapping_add(i as u8 + 1), *v);
        }
    }
    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) {
        buf.fill(0);
        self.raw_read_regs(reg | 0x80, buf);
    }
    fn set_cs(&mut self, high: bool) {
        self.log.push(BusOp::Cs(high));
    }
    fn delay_us(&mut self, us: u32) {
        DeviceBus::delay_us(self, us);
    }
}

#[repr(C)]
struct Ops {
    write: extern "C" fn(*mut SimChip, u8, u8, u8, bool) -> bool,
    read: extern "C" fn(*mut SimChip, u8, u8, *mut u8, u32) -> bool,
    start_read: extern "C" fn(*mut SimChip, u8, u8, u32) -> bool,
    busy: extern "C" fn(*mut SimChip, *mut bool) -> bool,
    finish_read: extern "C" fn(*mut SimChip, *mut u8) -> bool,
    clock: extern "C" fn(*mut SimChip, u32),
    release: extern "C" fn(*mut SimChip),
    delay_us: extern "C" fn(*mut SimChip, u32),
    micros: extern "C" fn(*mut SimChip) -> u32,
    write_next: extern "C" fn(*mut SimChip, u8, *const u8, u32),
    cs: extern "C" fn(*mut SimChip, bool),
}

/// SAFETY für alle Funktionen unten: `CDevice::enter` setzt den Zeiger für die Dauer des C-Aufrufs aus `&mut SimChip`.
fn chip<'a>(p: *mut SimChip) -> &'a mut SimChip {
    unsafe { &mut *p }
}
extern "C" fn write(p: *mut SimChip, addr: u8, reg: u8, value: u8, start: bool) -> bool {
    let c = chip(p);
    c.address = addr;
    if start {
        c.raw_start_write(reg, value)
    } else {
        c.raw_write_reg(reg, value)
    }
}
extern "C" fn read(p: *mut SimChip, addr: u8, reg: u8, data: *mut u8, len: u32) -> bool {
    let c = chip(p);
    c.address = addr;
    // SAFETY: C übergibt einen Puffer dieser Länge.
    c.raw_read_regs(reg, unsafe {
        std::slice::from_raw_parts_mut(data, len as usize)
    })
}
extern "C" fn start_read(p: *mut SimChip, addr: u8, reg: u8, len: u32) -> bool {
    let c = chip(p);
    c.address = addr;
    c.raw_start_read(reg, len as u8)
}
extern "C" fn busy(p: *mut SimChip, error: *mut bool) -> bool {
    // SAFETY: C übergibt immer eine gültige Variable.
    chip(p).busy(unsafe { &mut *error })
}
extern "C" fn finish_read(p: *mut SimChip, data: *mut u8) -> bool {
    let c = chip(p);
    let Some(len) = c.pending.as_ref().map(Vec::len) else {
        return false;
    };
    // SAFETY: Puffer aus dem zugehörigen `start_read`.
    c.finish_read(unsafe { std::slice::from_raw_parts_mut(data, len) })
}
extern "C" fn clock(p: *mut SimChip, hz: u32) {
    DeviceBus::set_max_clock(chip(p), hz);
}
extern "C" fn release(p: *mut SimChip) {
    chip(p).release_cs();
}
extern "C" fn delay_us(p: *mut SimChip, us: u32) {
    DeviceBus::delay_us(chip(p), us);
}
extern "C" fn micros(p: *mut SimChip) -> u32 {
    chip(p).now_us
}

extern "C" fn write_next(p: *mut SimChip, reg: u8, data: *const u8, len: u32) {
    // SAFETY: C übergibt einen Puffer dieser Länge.
    let data = unsafe { std::slice::from_raw_parts(data, len as usize) };
    chip(p).write_regs(reg, data);
}
extern "C" fn cs(p: *mut SimChip, high: bool) {
    chip(p).set_cs(high);
}

/// Kennwerte nach dem Einrichten eines Gyros in C.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGyroInfo {
    /// °/s je Rohwert
    pub scale: f32,
    /// Temperatur = Rohwert * `temp_scale` + `temp_zero`; beide 0: der Treiber liest keine
    pub temp_scale: f32,
    pub temp_zero: f32,
    pub gyro_rate_hz: u16,
    pub acc_rate_hz: u16,
    pub acc_1g: u16,
}

/// Ein C-Treiber mit eigenem Zustand. `name` wie die Datei ohne Vorsilbe: `"bmp280"`, `"ist8310"`; BMP5xx: `"bmp5xx"`,
/// QMC5883: `"qmc5883l"` und `"qmc5883p"`.
pub struct CDevice {
    handle: *mut c_void,
    name: CString,
}

impl CDevice {
    pub fn new(name: &str, kind: BusKind) -> Self {
        let d = Self {
            handle: load(concat!(env!("OUT_DIR"), "/bf_dev.so")),
            name: CString::new(name).expect("Name"),
        };
        let ops = Ops {
            write,
            read,
            start_read,
            busy,
            finish_read,
            clock,
            release,
            delay_us,
            micros,
            write_next,
            cs,
        };
        // SAFETY: Signatur aus shim-dev/bus.c; C kopiert die Tabelle.
        unsafe {
            d.func::<extern "C" fn(*const Ops, bool)>("bf_dev_init")(&ops, kind == BusKind::Spi)
        };
        d
    }

    /// # Safety
    /// `F` muss die Signatur aus shim-dev/bus.c haben.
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

    fn enter<F: Copy>(&self, chip: &mut SimChip, name: &str) -> F {
        // SAFETY: Signaturen aus shim-dev/bus.c.
        unsafe {
            self.func::<extern "C" fn(*mut SimChip)>("bf_dev_ctx")(chip);
            self.func::<F>(name)
        }
    }

    /// Meldet, ob der Bus beschäftigt ist, wie `baroUpdate` und `compassUpdate` vor jedem Schritt.
    pub fn busy(&self, chip: &mut SimChip) -> bool {
        self.enter::<extern "C" fn() -> bool>(chip, "bf_busy")()
    }

    pub fn baro_detect(&self, chip: &mut SimChip) -> bool {
        self.enter::<extern "C" fn(u8)>(chip, "bf_dev_address_set")(chip.address);
        let found = self.enter::<extern "C" fn(*const c_char) -> bool>(chip, "bf_baro_detect")(
            self.name.as_ptr(),
        );
        chip.address = self.enter::<extern "C" fn(bool) -> u8>(chip, "bf_dev_address")(false);
        found
    }
    /// `combined_read`, `ut_delay`, `up_delay`
    pub fn baro_info(&self) -> (bool, u32, u32) {
        let (mut c, mut ut, mut up) = (false, 0, 0);
        // SAFETY: Signatur aus shim-dev/bus.c.
        unsafe {
            self.func::<extern "C" fn(*mut bool, *mut u32, *mut u32)>("bf_baro_info")(
                &mut c, &mut ut, &mut up,
            )
        };
        (c, ut, up)
    }
    /// 0 start_ut, 1 read_ut, 2 get_ut, 3 start_up, 4 read_up, 5 get_up
    pub fn baro_step(&self, chip: &mut SimChip, step: u32) -> bool {
        self.enter::<extern "C" fn(u32) -> bool>(chip, "bf_baro_step")(step)
    }
    pub fn baro_calculate(&self, pressure: &mut i32, temperature: &mut i32) {
        // SAFETY: Signatur aus shim-dev/bus.c.
        unsafe {
            self.func::<extern "C" fn(*mut i32, *mut i32)>("bf_baro_calculate")(
                pressure,
                temperature,
            )
        }
    }

    fn gyro_index(&self) -> u32 {
        // SAFETY: Signatur aus shim-dev/bus.c.
        let i = unsafe {
            self.func::<extern "C" fn(*const c_char) -> i32>("bf_gyro_index")(self.name.as_ptr())
        };
        u32::try_from(i).expect("Gyrotreiber")
    }
    /// Erkennung eines Gyros; liefert die Nummer aus `mpuSensor_e`, `None`: nicht erkannt.
    pub fn gyro_detect(&self, chip: &mut SimChip) -> Option<u32> {
        let i = self.gyro_index();
        let sensor = self.enter::<extern "C" fn(u32) -> u32>(chip, "bf_gyro_detect")(i);
        (sensor != 0).then_some(sensor)
    }
    /// Einrichtung nach [`CDevice::gyro_detect`]: Gyro, dann Beschleunigungssensor. `false`: C bricht den Start ab.
    pub fn gyro_init(&self, chip: &mut SimChip, hardware_lpf: u8) -> bool {
        let i = self.gyro_index();
        self.enter::<extern "C" fn(u32, u8) -> bool>(chip, "bf_gyro_init")(i, hardware_lpf)
    }
    pub fn gyro_info(&self) -> CGyroInfo {
        let (mut f, mut n) = ([0.0f32; 3], [0u16; 3]);
        // SAFETY: Signatur aus shim-dev/bus.c; je drei Werte.
        unsafe {
            self.func::<extern "C" fn(*mut f32, *mut u16)>("bf_gyro_info")(
                f.as_mut_ptr(),
                n.as_mut_ptr(),
            )
        };
        CGyroInfo {
            scale: f[0],
            temp_scale: f[1],
            temp_zero: f[2],
            gyro_rate_hz: n[0],
            acc_rate_hz: n[1],
            acc_1g: n[2],
        }
    }

    pub fn mag_detect(&self, chip: &mut SimChip) -> bool {
        self.enter::<extern "C" fn(u8)>(chip, "bf_dev_address_set")(chip.address);
        let found = self.enter::<extern "C" fn(*const c_char) -> bool>(chip, "bf_mag_detect")(
            self.name.as_ptr(),
        );
        chip.address = self.enter::<extern "C" fn(bool) -> u8>(chip, "bf_dev_address")(true);
        found
    }
    pub fn mag_init(&self, chip: &mut SimChip) -> bool {
        self.enter::<extern "C" fn() -> bool>(chip, "bf_mag_init")()
    }
    pub fn mag_read(&self, chip: &mut SimChip, data: &mut [i16; 3]) -> bool {
        self.enter::<extern "C" fn(*mut i16) -> bool>(chip, "bf_mag_read")(data.as_mut_ptr())
    }
    pub fn mag_odr_hz(&self) -> u32 {
        // SAFETY: Signatur aus shim-dev/bus.c.
        unsafe { self.func::<extern "C" fn() -> u32>("bf_mag_odr")() }
    }
}

impl Drop for CDevice {
    fn drop(&mut self) {
        // SAFETY: Handle stammt von dlopen und wird danach nicht mehr benutzt.
        unsafe { dlclose(self.handle) };
    }
}
