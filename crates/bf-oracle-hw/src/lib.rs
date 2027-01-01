// SPDX-License-Identifier: GPL-3.0-or-later
//! Die STM32F4-Treiber des C-Originals laufen auf dem PC gegen ein Modell der Register. Rust-Treiber laufen gegen
//! dasselbe Modell, so sind Registerinhalte und Übertragungen bitgenau vergleichbar.

use bf_config::pg::Config;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
}

/// Erste Adresse des Modells
pub const BASE: u32 = 0x4000_0000;
const WORDS: usize = 0x2_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    F405,
    F411,
}

/// Ein Schreibzugriff: Wortadresse und das ganze Wort danach
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Write {
    pub addr: u32,
    pub value: u32,
}

/// Aufbau wie `bf_model_t` in shim/model.c
#[repr(C)]
struct Model {
    mem: *mut u32,
    logged: u32,
    faults: u32,
    log: [Write; 16384],
    fault: [Write; 64],
    count: [u32; 16],
}

/// Eine beendete DMA-Übertragung zur Peripherie
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub controller: u8,
    pub stream: u8,
    /// Ziel, z. B. CCR1 oder BSRR
    pub to: u32,
    pub words: Vec<u32>,
}

struct Lib(*mut c_void);

impl Lib {
    fn open(chip: Chip) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let so = match chip {
            Chip::F405 => concat!(env!("OUT_DIR"), "/bf_f405.so"),
            Chip::F411 => concat!(env!("OUT_DIR"), "/bf_f411.so"),
        };
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("bf_hw_{}_{n}.so", std::process::id()));
        std::fs::copy(so, &path).expect("Kopie der Bibliothek");
        let name = CString::new(path.to_str().expect("Pfad")).expect("Pfad");
        // SAFETY: gültiger Pfad; die Bibliothek hat keine Startfunktionen.
        let handle = unsafe { dlopen(name.as_ptr(), 2) };
        std::fs::remove_file(&path).ok();
        // SAFETY: dlerror liefert nach einem Fehler einen gültigen Text.
        assert!(!handle.is_null(), "dlopen: {:?}", unsafe {
            CStr::from_ptr(dlerror())
        });
        Self(handle)
    }

    fn addr(&self, name: &str) -> *mut c_void {
        let c = CString::new(name).expect("Name");
        // SAFETY: Handle und Name sind gültig.
        let p = unsafe { dlsym(self.0, c.as_ptr()) };
        assert!(!p.is_null(), "{name} fehlt in der C-Bibliothek");
        p
    }

    /// # Safety
    /// `F` muss die C-Signatur von `name` haben.
    unsafe fn func<F: Copy>(&self, name: &str) -> F {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        std::mem::transmute_copy(&self.addr(name))
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        // SAFETY: Handle stammt von dlopen und wird danach nicht mehr benutzt.
        unsafe { dlclose(self.0) };
    }
}

/// Register nach einem Reset, soweit sie nicht 0 sind
fn reset(mem: &mut [u32]) {
    mem.fill(0);
    let mut set = |addr: u32, v: u32| mem[((addr - BASE) / 4) as usize] = v;
    set(0x4002_0000, 0xA800_0000); // GPIOA: MODER, OSPEEDR, PUPDR der SWD-Pins
    set(0x4002_0008, 0x0C00_0000);
    set(0x4002_000C, 0x6400_0000);
    set(0x4002_0400, 0x0000_0280); // GPIOB
    set(0x4002_0408, 0x0000_00C0);
    set(0x4002_040C, 0x0000_0100);
    for controller in [0x4002_6000, 0x4002_6400] {
        for stream in 0..8 {
            set(controller + 0x10 + stream * 0x18 + 0x14, 0x21); // SxFCR
        }
    }
    for timer in [
        0x0000, 0x0400, 0x0800, 0x0C00, 0x1_0000, 0x1_0400, 0x1_4000, 0x1_4400, 0x1_4800,
    ] {
        // TIM2 und TIM5 zählen mit 32 Bit
        let wide = timer == 0 || timer == 0x0C00;
        set(BASE + timer + 0x2C, if wide { u32::MAX } else { 0xFFFF });
    }
}

impl Model {
    fn new() -> Box<Self> {
        Box::new(Self {
            mem: std::ptr::null_mut(),
            logged: 0,
            faults: 0,
            log: [Write::default(); 16384],
            fault: [Write::default(); 64],
            count: [0; 16],
        })
    }

    fn word(&self, addr: u32) -> *mut u32 {
        assert!(
            (BASE..BASE + 4 * WORDS as u32).contains(&addr) && addr.is_multiple_of(4),
            "{addr:#x}"
        );
        // SAFETY: Die Adresse liegt im Bereich.
        unsafe { self.mem.add(((addr - BASE) / 4) as usize) }
    }
}

/// Registermodell. Ein Rust-Treiber benutzt es allein, [`Hw`] enthält eines für den C-Code.
pub struct Regs {
    lib: Lib,
    model: Box<Model>,
    _own: Option<Box<[u32]>>,
}

impl Regs {
    pub fn new(chip: Chip) -> Self {
        let mut mem = vec![0u32; WORDS].into_boxed_slice();
        reset(&mut mem);
        let mut model = Model::new();
        model.mem = mem.as_mut_ptr();
        Self {
            lib: Lib::open(chip),
            model,
            _own: Some(mem),
        }
    }

    pub fn read(&self, addr: u32) -> u32 {
        // SAFETY: `word` prüft die Adresse.
        unsafe { self.model.word(addr).read_volatile() }
    }

    /// Schreibzugriff mit allen Nebenwirkungen
    pub fn write(&mut self, addr: u32, value: u32) {
        let old = self.read(addr);
        // SAFETY: Signatur aus shim/model.c
        let f = unsafe {
            self.lib
                .func::<extern "C" fn(*mut Model, u32, u32, u32)>("bf_model_write")
        };
        f(&mut *self.model, addr, old, value);
    }

    /// Register von aussen setzen, z. B. einen Merker oder Zähler; ohne Nebenwirkung und ohne Protokoll
    pub fn poke(&mut self, addr: u32, value: u32) {
        self.open(|m| {
            // SAFETY: `word` prüft die Adresse, der Bereich ist beschreibbar.
            unsafe { m.word(addr).write_volatile(value) }
        });
    }

    /// Alle Schreibzugriffe seit dem letzten Aufruf
    pub fn log(&mut self) -> Vec<Write> {
        let n = std::mem::take(&mut self.model.logged) as usize;
        assert!(n < self.model.log.len(), "Protokoll voll");
        self.model.log[..n].to_vec()
    }

    /// Regelverstösse seit dem letzten Aufruf: ein DMA-Strom wurde im Lauf umgebaut oder mit stehenden Merkern
    /// gestartet
    pub fn faults(&mut self) -> Vec<Write> {
        let n = std::mem::take(&mut self.model.faults) as usize;
        self.model.fault[..n].to_vec()
    }

    /// Lässt einen DMA-Strom, der zur Peripherie überträgt, fertig laufen und setzt TCIF und HTIF. `None`: Er war aus
    /// oder liest. `high`: siehe [`high`].
    pub fn complete(&mut self, controller: u8, stream: u8, high: u64) -> Option<Transfer> {
        let s = stream_address(controller, stream);
        let (cr, to, m0ar) = (self.read(s), self.read(s + 8), self.read(s + 12));
        if cr & 0x41 != 0x41 {
            return None;
        }
        // SAFETY: Signatur aus shim/model.c
        let f = unsafe {
            self.lib
                .func::<extern "C" fn(*mut Model, u32, u32) -> u32>("bf_model_complete")
        };
        let n = self.open(|m| f(m, controller.into(), stream.into())) as usize;
        let memory = (high | u64::from(m0ar)) as *const u32;
        // SAFETY: M0AR stammt vom Treiber, NDTR ist die Länge seines Puffers in Wörtern.
        let words = unsafe { std::slice::from_raw_parts(memory, n) }.to_vec();
        Some(Transfer {
            controller,
            stream,
            to,
            words,
        })
    }

    /// Ein lesender Strom schreibt `input` in den Speicher, in seiner Wortbreite. `Some(true)`: Er ist damit fertig und
    /// meldet sich, `None`: Er liest gerade nicht.
    pub fn receive(
        &mut self,
        controller: u8,
        stream: u8,
        high: u64,
        input: &[u32],
    ) -> Option<bool> {
        let s = stream_address(controller, stream);
        let (cr, left, m0ar) = (self.read(s), self.read(s + 4) as usize, self.read(s + 12));
        if cr & 0x41 != 1 {
            return None;
        }
        let input = &input[..input.len().min(left)];
        let done =
            self.model.count[usize::from(controller - 1) * 8 + usize::from(stream)] as usize - left;
        let memory = (high | u64::from(m0ar)) as *mut u8;
        let width = if cr >> 11 & 3 == 2 { 4 } else { 2 };
        for (i, v) in input.iter().enumerate() {
            // SAFETY: Der Puffer hat Platz für alle NDTR Einträge, `input` ist darauf gekürzt.
            unsafe {
                let to = memory.add((done + i) * width);
                std::ptr::copy_nonoverlapping(std::ptr::from_ref(v).cast::<u8>(), to, width);
            }
        }
        // SAFETY: Signatur aus shim/model.c
        let f = unsafe {
            self.lib
                .func::<extern "C" fn(*mut Model, u32, u32, u32) -> c_int>("bf_model_received")
        };
        let n = input.len() as u32;
        Some(self.open(|m| f(m, controller.into(), stream.into(), n)) == 1)
    }

    /// Hebt für C den Schreibschutz auf, solange `f` läuft
    fn open<R>(&mut self, f: impl FnOnce(&mut Model) -> R) -> R {
        // SAFETY: Signatur aus shim/model.c
        let protect = unsafe { self.lib.func::<extern "C" fn(c_int) -> c_int>("bf_protect") };
        if self._own.is_none() {
            assert_eq!(protect(0), 0);
        }
        let r = f(&mut self.model);
        if self._own.is_none() {
            assert_eq!(protect(1), 0);
        }
        r
    }
}

/// Adresse von SxCR; dahinter NDTR, PAR, M0AR, M1AR, FCR
pub fn stream_address(controller: u8, stream: u8) -> u32 {
    0x4002_5C10 + u32::from(controller) * 0x400 + u32::from(stream) * 0x18
}

/// Obere Hälfte einer PC-Adresse. DMA-Register fassen nur die untere.
pub fn high<T: ?Sized>(p: &T) -> u64 {
    (std::ptr::from_ref(p).cast::<u8>() as u64) & !0xFFFF_FFFF
}

fn unpack(v: u32) -> Option<(u8, u8, u8)> {
    (v != 0).then_some(((v >> 8) as u8, (v >> 4 & 15) as u8, (v & 15) as u8))
}

/// Pegel der Leitung je Bit (21 Bits, davor und danach high), wenn ein Regler `value` (12 Bit) meldet
pub fn reply(value: u16) -> [bool; 21] {
    const CODE: [u32; 16] = [
        0x19, 0x1B, 0x12, 0x13, 0x1D, 0x15, 0x16, 0x17, 0x1A, 0x09, 0x0A, 0x0B, 0x1E, 0x0D, 0x0E,
        0x0F,
    ];
    let v = u32::from(value & 0xFFF) << 4;
    let v = v | (!(v >> 4 ^ v >> 8 ^ v >> 12) & 0xF);
    let bits = (0..4).fold(1u32, |b, i| {
        b << 5 | CODE[(v >> (12 - 4 * i) & 15) as usize]
    });
    let mut level = true;
    std::array::from_fn(|i| {
        level ^= bits >> (20 - i) & 1 == 1;
        level
    })
}

/// Zeitpunkte der Flanken einer Antwort in Takten zu 1/16 Bit ab `start`, wie sie ein Timer festhält
pub fn edges(value: u16, start: u32) -> Vec<u32> {
    let mut last = true;
    let mut out = Vec::new();
    for (i, level) in reply(value).into_iter().chain([true]).enumerate() {
        if level != last {
            out.push(start + 16 * i as u32);
        }
        last = level;
    }
    out
}

/// 140 Abtastwerte eines Ports, 3 je Bit; `pins`: Pinnummer und Meldewert. Die Antwort beginnt nach `delay` Werten.
pub fn samples(pins: &[(u8, u16)], delay: usize) -> Vec<u32> {
    (0..140usize)
        .map(|i| {
            pins.iter().fold(0, |port, &(pin, value)| {
                let bit = i.checked_sub(delay).map(|n| n / 3);
                let high = bit
                    .and_then(|n| reply(value).get(n).copied())
                    .unwrap_or(true);
                port | u32::from(high) << pin
            })
        })
        .collect()
}

/// Die C-Treiber. Es gibt immer nur einen auf einmal, weil die Registeradressen fest sind.
pub struct Hw {
    pub regs: Regs,
    _only: MutexGuard<'static, ()>,
}

/// Zuordnung eines Pins. C: `timerHardware_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub tim: u8,
    /// 0, 4, 8, 12
    pub channel: u8,
    pub output: u8,
    pub af: u8,
    pub clock_hz: u32,
}

macro_rules! c {
    ($self:ident, $name:literal ( $($a:expr => $t:ty),* ) $(-> $r:ty)?) => {{
        // SAFETY: Signatur aus shim/bench.c oder den C-Quellen
        let f = unsafe { $self.regs.lib.func::<extern "C" fn($($t),*) $(-> $r)?>($name) };
        f($($a),*)
    }};
}

impl Hw {
    /// Frischer Chip nach dem Reset. C: `IOInitGlobal`, `timerInit`
    pub fn new(chip: Chip, sysclk_hz: u32) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let only = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut hw = Self {
            regs: Regs {
                lib: Lib::open(chip),
                model: Model::new(),
                _own: None,
            },
            _only: only,
        };
        let model: *mut Model = &mut *hw.regs.model;
        assert_eq!(
            c!(hw, "bf_map"(model => *mut Model) -> c_int),
            0,
            "Bereich belegt"
        );
        // SAFETY: `bf_map` hat WORDS Wörter eingerichtet, noch beschreibbar.
        reset(unsafe { std::slice::from_raw_parts_mut((*model).mem, WORDS) });
        hw.set("SystemCoreClock", sysclk_hz);
        // Teiler der Busse wie in SetSysClock: APB2 / 2 (F411: / 1), APB1 / 4 (F411: / 2)
        hw.regs.poke(
            0x4002_3808,
            if chip == Chip::F405 { 0x9400 } else { 0x1000 },
        );
        c!(hw, "bf_start"());
        hw
    }

    /// Globale C-Variable lesen
    pub fn get<T: Copy>(&self, name: &str) -> T {
        // SAFETY: `T` entspricht dem C-Typ, dafür bürgt der Test.
        unsafe { self.regs.lib.addr(name).cast::<T>().read_unaligned() }
    }

    /// Globale C-Variable schreiben
    pub fn set<T: Copy>(&mut self, name: &str, v: T) {
        // SAFETY: wie oben.
        unsafe { self.regs.lib.addr(name).cast::<T>().write_unaligned(v) };
    }

    /// Obere Hälfte der Adressen aller C-Puffer
    pub fn high(&self) -> u64 {
        (self.regs.lib.addr("bf_time") as u64) & !0xFFFF_FFFF
    }

    /// Übernimmt Motor- und Timereinstellungen
    pub fn config(&mut self, cfg: &Config) {
        for pgn in [6u16, 534] {
            let index = bf_config::pg::find(pgn).expect("Gruppe");
            let bytes = cfg.bytes(index);
            let r = c!(self, "bf_config_write"(pgn.into() => u32, bytes.as_ptr() => *const u8, bytes.len() as u32 => u32) -> c_int);
            assert_eq!(r, 0, "Gruppe {pgn}");
        }
    }

    /// `tag` = (Port + 1) << 4 | Pin
    pub fn timer(&self, tag: u8) -> Option<Timer> {
        let v = c!(self, "bf_timer"(tag.into() => u32) -> u32);
        let [af, output, channel, tim] = v.to_le_bytes();
        (v != 0).then(|| Timer {
            tim,
            channel,
            output,
            af,
            clock_hz: c!(self, "bf_timer_clock"(tag.into() => u32) -> u32),
        })
    }

    /// Belegt einen DMA-Strom vorab, wie es ADC oder SPI täten
    pub fn claim_dma(&mut self, controller: u8, stream: u8) {
        c!(self, "bf_claim_dma"(controller.into() => u32, stream.into() => u32));
    }

    /// Belegt den Timer eines Pins vorab, wie es der LED-Streifen täte
    pub fn claim_timer(&mut self, tag: u8) -> bool {
        c!(self, "bf_claim_timer"(tag.into() => u32) -> bool)
    }

    /// C: `motorInitEndpoints` (nur die Wahl des Protokolls) und `motorDevInit`
    pub fn motor_init(&mut self, count: u8) {
        c!(self, "bf_motor_init"(count.into() => u32));
    }

    /// C: `motorPostInit`
    pub fn motor_post_init(&mut self) {
        c!(self, "motorPostInit"());
    }

    /// C: `motorEnable`
    pub fn motor_enable(&mut self) {
        c!(self, "motorEnable"());
    }

    /// C: `motorIsMotorEnabled`
    pub fn motor_enabled(&self, index: u8) -> bool {
        c!(self, "motorIsMotorEnabled"(index.into() => u32) -> bool)
    }

    /// C: `motorWriteAll`
    pub fn motor_write(&mut self, values: &[f32; 8]) {
        c!(self, "motorWriteAll"(values.as_ptr() => *const f32));
    }

    /// C: `dshotCommandWrite` mit `DSHOT_CMD_TYPE_INLINE` (0) oder `_BLOCKING` (1)
    pub fn command(&mut self, index: u8, count: u8, command: u8, kind: u8) {
        c!(self, "dshotCommandWrite"(index => u8, count => u8, command => u8, kind => u8));
    }

    /// C: `motorRequestTelemetry`
    pub fn request_telemetry(&mut self, index: u8) {
        c!(self, "motorRequestTelemetry"(index.into() => u32));
    }

    /// Ruft den Interrupt eines DMA-Stroms auf
    pub fn irq(&mut self, controller: u8, stream: u8) {
        c!(self, "bf_irq"(controller.into() => u32, stream.into() => u32));
    }

    /// Sendender Strom fertig, danach sein Interrupt, falls eingeschaltet (TCIE)
    pub fn finish(&mut self, controller: u8, stream: u8) -> Option<Transfer> {
        let on = self.regs.read(stream_address(controller, stream)) & 1 << 4 != 0;
        let high = self.high();
        let t = self.regs.complete(controller, stream, high)?;
        if on {
            self.irq(controller, stream);
        }
        Some(t)
    }

    /// Lesender Strom, siehe [`Regs::receive`]; Interrupt, wenn er fertig ist
    pub fn receive(&mut self, controller: u8, stream: u8, input: &[u32]) -> Option<bool> {
        let on = self.regs.read(stream_address(controller, stream)) & 1 << 4 != 0;
        let high = self.high();
        let done = self.regs.receive(controller, stream, high, input)?;
        if done && on {
            self.irq(controller, stream);
        }
        Some(done)
    }

    /// Rohwert eines Motors, dazu die Zahl der gelesenen und der ungültigen Pakete
    pub fn telemetry(&self, motor: u8) -> [u32; 3] {
        let mut out = [0u32; 3];
        c!(self, "bf_telemetry"(motor.into() => u32, out.as_mut_ptr() => *mut u32));
        out
    }

    /// Strom (Controller, Strom, Kanal) für den Kanal eines Pins. C: `dmaGetChannelSpecByTimer`
    pub fn channel_stream(&self, tag: u8) -> Option<(u8, u8, u8)> {
        unpack(c!(self, "bf_timer_dma"(tag.into() => u32) -> u32))
    }

    /// Strom für das Überlaufereignis des Timers eines Pins. C: `dmaTimUPRef`
    pub fn update_stream(&self, tag: u8) -> Option<(u8, u8, u8)> {
        unpack(c!(self, "bf_timer_up"(tag.into() => u32) -> u32))
    }

    /// Jeder Aufruf von `micros()` in C rückt um `step` µs weiter und ruft dann `f` mit der Zeit auf
    pub fn on_micros(&mut self, step: u32, f: Option<extern "C" fn(u32)>) {
        self.set("bf_step", step);
        self.set("bf_hook", f);
    }

    /// Flanken einer Antwort dekodieren. C: `decodeTelemetryPacket`
    pub fn decode_edges(&self, edges: &[u32]) -> u32 {
        c!(self, "decodeTelemetryPacket"(edges.as_ptr() => *const u32, edges.len() as u32 => u32) -> u32)
    }

    /// Bitfolge eines Pakets: 18 Wörter DShot oder 6 Wörter Proshot. C: `loadDmaBufferDshot`, `loadDmaBufferProshot`
    pub fn encode(&self, proshot: bool, packet: u16) -> Vec<u32> {
        let mut out = [0u32; 18];
        let n = if proshot {
            c!(self, "loadDmaBufferProshot"(out.as_mut_ptr() => *mut u32, 1 => c_int, packet => u16) -> u8)
        } else {
            c!(self, "loadDmaBufferDshot"(out.as_mut_ptr() => *mut u32, 1 => c_int, packet => u16) -> u8)
        };
        out[..n.into()].to_vec()
    }

    /// C: `ws2811LedStripInit` und `ws2811LedStripHardwareInit`. `format`: 0 GRB, 1 RGB, 2 GRBW
    pub fn led_init(&mut self, tag: u8, format: u8) -> bool {
        c!(self, "ws2811LedStripInit"(tag => u8, format => u8));
        c!(self, "ws2811LedStripHardwareInit"() -> bool)
    }

    /// C: `ws2811LedStripUpdateTransferBuffer`
    pub fn led_color(&mut self, index: u32, rgb: [u8; 3]) {
        c!(self, "bf_led_color"(index => u32, rgb[0] => u8, rgb[1] => u8, rgb[2] => u8));
    }

    /// C: `ws2811LedStripStartTransfer`
    pub fn led_start(&mut self) {
        c!(self, "ws2811LedStripStartTransfer"());
    }

    /// Länge des Puffers in Wörtern. C: `WS2811_DMA_BUFFER_SIZE`
    pub fn led_size(&self) -> u32 {
        c!(self, "bf_led_size"() -> u32)
    }

    /// C: `servoDevInit`
    pub fn servo_init(&mut self, tags: &[u8; 8], center_us: u16, rate_hz: u16) {
        c!(self, "bf_servo_init"(tags.as_ptr() => *const u8, center_us.into() => u32, rate_hz.into() => u32));
    }

    /// C: `servoWrite`
    pub fn servo_write(&mut self, index: u8, us: f32) {
        c!(self, "servoWrite"(index => u8, us => f32));
    }

    /// C: `motorDisable`
    pub fn motor_disable(&mut self) {
        c!(self, "motorDisable"());
    }

    /// NVIC: Vorrang (1 bis 15) eines eingerichteten Interrupts
    pub fn irq_priority(&self, number: usize) -> Option<u8> {
        let base: *const u8 = self.regs.lib.addr("bf_nvic").cast();
        assert!(number < 240);
        // SAFETY: IP liegt in NVIC_Type (shim/core_cm4.h) ab 0x300 und hat 240 Bytes.
        let v = unsafe { base.add(0x300 + number).read() } >> 4;
        (v != 0).then_some(v)
    }
}

impl Drop for Hw {
    fn drop(&mut self) {
        c!(self, "bf_unmap"());
    }
}
