// SPDX-License-Identifier: GPL-3.0-or-later
//! DShot-Testprogramm für die Black Pill (T-1692): Auf USB-Befehl sendet es
//! im 1-ms-Raster DShot-Pakete an PA8, PA9, PA10 und PB0, damit der Logic
//! Analyzer das Signal messen kann. An den Pins hängt nur der Analyzer,
//! kein Regler.
//!
//! Befehle über USB, eine Zeile, Ende mit `\n`:
//! - `<Betriebsart> <Protokoll> <t oder n>`, z. B. `timer 600 n`,
//!   `burst 300 n`, `port 150 t`: Betriebsart wählen (`t` mit Telemetrie,
//!   umgekehrtes Signal). Die Wahl wird in einer persistenten Zelle
//!   gespeichert und das Board startet mit `boot::reset()` neu, damit kein
//!   Rest der alten Einrichtung in den Registern steht. Antwort `ok\n`
//!   oder `fehler\n`.
//! - `?`: `frames=<Anzahl> failures=<Anzahl> replies=<Anzahl>\n`
//! - `b`: ROM-Bootloader (`boot::reset_to_bootloader`).
//!
//! Ohne gültige Wahl nach dem Start bleiben die Pins Eingang und es wird
//! nichts gesendet. Die LED (PC13) blinkt mit 1 Hz, solange die
//! Hauptschleife läuft.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_config::gen_pg::{MotorConfig, TimerIOConfig};
use bf_config::pg::Config;
use bf_drivers::dshot::packet;
use bf_fw_stm32::motor_setup::{dshot, Family};
use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_stm32::boot;
use bf_hal_stm32::chip::{device_id, CHIP};
use bf_hal_stm32::clock;
use bf_hal_stm32::dshot_port::{Buffers as PortBuffers, DshotPort};
use bf_hal_stm32::dshot_timer::{Buffers as TimerBuffers, DshotTimer};
use bf_hal_stm32::gpio::{Gpio, Mode as GpioMode, Pin};
use bf_hal_stm32::mmio::HwMmio;
use bf_hal_stm32::motor::{Mode as DshotMode, Stream, MAX_MOTORS};
use bf_hal_stm32::persistent::{self, Obj};
use bf_hal_stm32::time::{init_time, Stm32Clock};
use bf_hal_stm32::usb;
use core::cell::RefCell;
use core::fmt::Write as _;
use core::panic::PanicInfo;
use cortex_m::interrupt::{free, Mutex};
use cortex_m::peripheral::NVIC;
use cortex_m::singleton;
use stm32_metapac::Interrupt;

use crate::board::{HSE_MHZ, LED};

/// Zahl der bedienten Motoren.
const MOTOR_COUNT: usize = 4;
/// Raster der Pakete in µs.
const PERIOD_US: u32 = 1000;

/// Erlaubte Pins: PA11, PA12 (USB) und die Status-LED PC13. Die Motorpins
/// legt der Treiber selbst über die Register an, nicht über `Gpio`.
static PINS: &[Pin] = &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }, LED];

/// IO-Tags der Motorpins (Port ab 1 in den oberen 4 Bit): PA8, PA9, PA10, PB0.
const TAG_M1: u8 = 0x18;
const TAG_M2: u8 = 0x19;
const TAG_M3: u8 = 0x1a;
const TAG_M4: u8 = 0x20;

/// `timerIOConfig` je Motor: (ioTag, index, dmaopt). PA8 bis PA10 sind
/// TIM1 CH1 bis CH3 (Eintrag 1, DMA-Wahl 1), PB0 ist TIM3 CH3
/// (Eintrag 2, DMA-Wahl 0).
const TIMER_IO: [(u8, u8, i8); MOTOR_COUNT] = [
    (TAG_M1, 1, 1),
    (TAG_M2, 1, 1),
    (TAG_M3, 1, 1),
    (TAG_M4, 2, 0),
];

/// Persistente Zelle für die Wahl der Betriebsart: `SerialRxBaud`
/// (RTC-Backup-Register 6). Im Firmware-Baum nutzt sonst niemand diese
/// Zelle — verwendet werden nur `Magic`, `HseValue` und `ResetReason` —,
/// und `persistent::init` löscht sie beim Kaltstart, während ein
/// Software-Reset sie stehen lässt. Freie Zellen sind damit vorhanden;
/// der Ersatzweg «Wechsel nur einmal je Start» entfällt.
///
/// C: `persistentObjectRead`/`persistentObjectWrite`
/// (`src/platform/STM32/persistent.c`).
const CHOICE_CELL: Obj = Obj::SerialRxBaud;
/// Kennung in den oberen 16 Bit der Wahl, damit ein Zufallswert nicht
/// als gültige Wahl gilt.
const CHOICE_MAGIC: u32 = 0xd5a1_0000;
/// Betriebsart in Bits 15..8 der Wahl.
const MODE_TIMER: u32 = 1;
const MODE_BURST: u32 = 2;
const MODE_PORT: u32 = 3;

/// DMA2 Strom 1, Kanal 6: TIM1 CH1 (DMA-Wahl 1) und Taktgeber von Port A.
const DMA2_S1: Stream = Stream {
    controller: 2,
    stream: 1,
    channel: 6,
};
/// DMA2 Strom 2, Kanal 6: TIM1 CH2 (DMA-Wahl 1) und Taktgeber von Port B.
const DMA2_S2: Stream = Stream {
    controller: 2,
    stream: 2,
    channel: 6,
};
/// DMA2 Strom 5, Kanal 6: Überlaufereignis von TIM1 (Burst).
const DMA2_S5: Stream = Stream {
    controller: 2,
    stream: 5,
    channel: 6,
};
/// DMA2 Strom 6, Kanal 6: TIM1 CH3 (DMA-Wahl 1).
const DMA2_S6: Stream = Stream {
    controller: 2,
    stream: 6,
    channel: 6,
};
/// DMA1 Strom 2, Kanal 5: Überlaufereignis von TIM3 (Burst).
const DMA1_S2: Stream = Stream {
    controller: 1,
    stream: 2,
    channel: 5,
};
/// DMA1 Strom 7, Kanal 5: TIM3 CH3 (DMA-Wahl 0).
const DMA1_S7: Stream = Stream {
    controller: 1,
    stream: 7,
    channel: 5,
};

type TimerDriver = DshotTimer<HwMmio>;
type PortDriver = DshotPort<HwMmio>;

/// Treiber für Timer und Burst; `None`, wenn diese Betriebsart nicht aktiv ist.
static TIMER: Mutex<RefCell<Option<TimerDriver>>> = Mutex::new(RefCell::new(None));
/// Treiber für die GPIO-Ports; `None`, wenn diese Betriebsart nicht aktiv ist.
static PORT: Mutex<RefCell<Option<PortDriver>>> = Mutex::new(RefCell::new(None));

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[cortex_m_rt::exception]
fn SysTick() {
    bf_hal_stm32::time::on_systick();
}

use stm32_metapac::interrupt;

#[interrupt]
fn OTG_FS() {
    usb::on_irq();
}

/// Reicht den Interrupt eines DMA-Stroms an den aktiven Treiber weiter.
///
/// C: `motor_DMA_IRQHandler` (`src/platform/common/stm32/dshot_dpwm.c`)
/// und `bbDMAIrqHandler` (`src/platform/STM32/dshot_bitbang.c`).
fn dma_irq(stream: Stream) {
    let now = Stm32Clock.micros();
    free(|cs| {
        if let Some(d) = TIMER.borrow(cs).borrow_mut().as_mut() {
            d.on_interrupt(stream, now);
        }
        if let Some(d) = PORT.borrow(cs).borrow_mut().as_mut() {
            d.on_interrupt(stream);
        }
    });
}

#[interrupt]
fn DMA2_STREAM1() {
    dma_irq(DMA2_S1);
}

#[interrupt]
fn DMA2_STREAM2() {
    dma_irq(DMA2_S2);
}

#[interrupt]
fn DMA2_STREAM5() {
    dma_irq(DMA2_S5);
}

#[interrupt]
fn DMA2_STREAM6() {
    dma_irq(DMA2_S6);
}

#[interrupt]
fn DMA1_STREAM2() {
    dma_irq(DMA1_S2);
}

#[interrupt]
fn DMA1_STREAM7() {
    dma_irq(DMA1_S7);
}

/// Betriebsart aus der Befehlszeile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Timer,
    Burst,
    Port,
}

/// Geparster Befehl einer Zeile.
enum Command {
    Status,
    Bootloader,
    Mode { kind: Kind, proto: u8, tele: bool },
    Invalid,
}

/// Liest eine Befehlszeile. Gültige Protokolle sind DShot 150, 300 und
/// 600 (MotorConfig-Werte 5, 6, 7); Burst mit Telemetrie kann der
/// Treiber nicht (C: `useBurstDshot` entfällt mit `useDshotTelemetry`).
fn parse(text: &[u8]) -> Command {
    if text == b"?" {
        return Command::Status;
    }
    if text == b"b" {
        return Command::Bootloader;
    }
    let mut parts = text.split(|b| *b == b' ').filter(|p| !p.is_empty());
    let (Some(kind), Some(proto), Some(tele), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Command::Invalid;
    };
    let kind = if kind == b"timer" {
        Kind::Timer
    } else if kind == b"burst" {
        Kind::Burst
    } else if kind == b"port" {
        Kind::Port
    } else {
        return Command::Invalid;
    };
    let proto = if proto == b"150" {
        5u8
    } else if proto == b"300" {
        6
    } else if proto == b"600" {
        7
    } else {
        return Command::Invalid;
    };
    let tele = if tele == b"t" {
        true
    } else if tele == b"n" {
        false
    } else {
        return Command::Invalid;
    };
    if kind == Kind::Burst && tele {
        return Command::Invalid;
    }
    Command::Mode { kind, proto, tele }
}

/// Gültige Wahl aus der persistenten Zelle.
struct Choice {
    kind: Kind,
    proto: u8,
    tele: bool,
}

/// Packt die Wahl in das Format der Zelle: Kennung in Bits 31..16,
/// Betriebsart in Bits 15..8, Protokoll als MotorConfig-Wert in
/// Bits 7..4, Telemetrie in Bit 0; Bits 3..1 bleiben frei und null.
fn encode(kind: Kind, proto: u8, tele: bool) -> u32 {
    let mode = match kind {
        Kind::Timer => MODE_TIMER,
        Kind::Burst => MODE_BURST,
        Kind::Port => MODE_PORT,
    };
    CHOICE_MAGIC | (mode << 8) | (u32::from(proto) << 4) | u32::from(tele)
}

/// Liest die Wahl aus der persistenten Zelle. `None`: keine gültige
/// Wahl, die Pins bleiben Eingang.
fn read_choice() -> Option<Choice> {
    let v = persistent::read(CHOICE_CELL);
    if v & 0xffff_0000 != CHOICE_MAGIC || v & 0x0e != 0 {
        return None;
    }
    let kind = match (v >> 8) & 0xff {
        MODE_TIMER => Kind::Timer,
        MODE_BURST => Kind::Burst,
        MODE_PORT => Kind::Port,
        _ => return None,
    };
    let proto = ((v >> 4) & 0x0f) as u8;
    if !matches!(proto, 5..=7) {
        return None;
    }
    let tele = v & 1 != 0;
    if kind == Kind::Burst && tele {
        return None;
    }
    Some(Choice { kind, proto, tele })
}

/// Interrupt des Stroms im NVIC, wenn er zu den sechs behandelten
/// Strömen gehört (F411: DMA2 Strom 1, 2, 5, 6 und DMA1 Strom 2, 7).
fn nvic_irq(stream: Stream) -> Option<Interrupt> {
    Some(match (stream.controller, stream.stream & 7) {
        (1, 2) => Interrupt::DMA1_STREAM2,
        (1, 7) => Interrupt::DMA1_STREAM7,
        (2, 1) => Interrupt::DMA2_STREAM1,
        (2, 2) => Interrupt::DMA2_STREAM2,
        (2, 5) => Interrupt::DMA2_STREAM5,
        (2, 6) => Interrupt::DMA2_STREAM6,
        _ => return None,
    })
}

/// Gibt den Interrupt eines Stroms frei. Der Treiber steht schon in
/// seiner Zelle, bevor der Interrupt feuern kann.
fn unmask_stream(stream: Stream) {
    let Some(irq) = nvic_irq(stream) else {
        return;
    };
    // SAFETY: `unmask` ändert nur das NVIC-Register; der zugehörige
    // Treiber ist bereits eingerichtet.
    unsafe { NVIC::unmask(irq) };
}

/// Baut die Konfiguration und den Treiber für die gewählte Betriebsart
/// auf und gibt die Interrupts aller Ströme aus dem `Setup` frei.
/// Schlägt die Aufteilung oder der Treiber fehl, bleiben die Pins
/// Eingang und es wird nichts gesendet.
///
/// C: `dshotPwmDevInit` (`src/platform/common/stm32/dshot_dpwm.c:164`)
/// und `dshotBitbangDevInit` (`src/platform/STM32/dshot_bitbang.c:854`).
fn start_driver(choice: &Choice, sysclk_hz: u32) {
    let mut cfg = Config::new();
    {
        let m = cfg.get_mut::<MotorConfig>();
        m.dev_motorProtocol = choice.proto;
        m.dev_useDshotTelemetry = u8::from(choice.tele);
        m.dev_useDshotBitbang = u8::from(choice.kind == Kind::Port);
        m.dev_useBurstDshot = u8::from(choice.kind == Kind::Burst);
        m.dev_ioTags = [TAG_M1, TAG_M2, TAG_M3, TAG_M4, 0, 0, 0, 0];
        m.dev_motorOutputReordering = [0, 1, 2, 3, 4, 5, 6, 7];
    }
    for (i, &(tag, index, dmaopt)) in TIMER_IO.iter().enumerate() {
        let entry = cfg.get_at_mut::<TimerIOConfig>(i);
        entry.ioTag = tag;
        entry.index = index;
        entry.dmaopt = dmaopt;
    }
    let Some(setup) = dshot(&cfg, Family::F411, sysclk_hz, MOTOR_COUNT, 0) else {
        return;
    };
    let active = match setup.mode {
        DshotMode::Channels | DshotMode::Burst => {
            // Puffer als static: `singleton!` ist der im HAL übliche Weg
            // zu `&'static mut`, ohne ein eigenes `static mut` zu
            // schreiben; aufgerufen wird diese Stelle einmal je Start.
            let Some(buffers) = singleton!(: TimerBuffers = TimerBuffers::default()) else {
                return;
            };
            let driver = DshotTimer::new(HwMmio, &setup, buffers);
            let ok = driver.is_some();
            free(|cs| *TIMER.borrow(cs).borrow_mut() = driver);
            ok
        }
        DshotMode::Port => {
            // C: `dshotBitbangDevInit` hält die Pins sofort auf low.
            DshotPort::hold_low(&HwMmio, &setup);
            let Some(buffers) = singleton!(: PortBuffers = PortBuffers::default()) else {
                return;
            };
            let driver = DshotPort::new(HwMmio, &setup, buffers);
            let ok = driver.is_some();
            free(|cs| *PORT.borrow(cs).borrow_mut() = driver);
            ok
        }
    };
    if !active {
        return;
    }
    // Interrupts aller Ströme aus dem Setup freigeben.
    match setup.mode {
        DshotMode::Channels => {
            for line in setup.lines.iter().flatten() {
                if let Some(stream) = line.stream {
                    unmask_stream(stream);
                }
            }
        }
        DshotMode::Burst => {
            for line in setup.lines.iter().flatten() {
                if let Some(stream) = line.update {
                    unmask_stream(stream);
                }
            }
        }
        DshotMode::Port => {
            for pacer in setup.pacers.iter().flatten() {
                unmask_stream(pacer.stream);
            }
        }
    }
}

/// true, wenn die Abtastwerte des Pins sowohl high als auch low zeigen,
/// also eine Flanke auf der Leitung war. So zählt `replies` nur echte
/// Antworten, nicht den ruhenden Pegel oder den leeren Puffer.
fn answer_edges(samples: &[u16], bit: u8) -> bool {
    let Some(mask) = 1u16.checked_shl(u32::from(bit)) else {
        return false;
    };
    let mut high = false;
    let mut low = false;
    for w in samples {
        if w & mask != 0 {
            high = true;
        } else {
            low = true;
        }
        if high && low {
            return true;
        }
    }
    false
}

/// Sendet eine Runde mit je einem Paket an die vier Motoren (Werte
/// 1000, 1100, 1200, 1300) und gibt (Frames, Antworten) zurück.
/// Bei Timer und Burst zuerst `replies`, dann `write`; bei den Ports
/// zuerst auf `ready` warten, dann lesen und `write`.
///
/// C: `pwmWriteDshotInt` und `pwmCompleteDshotMotorUpdate`
/// (`src/platform/common/stm32/pwm_output_dshot.c`) beziehungsweise
/// `bbWriteInt` und `bbUpdateComplete`
/// (`src/platform/STM32/dshot_bitbang.c`); Paketbau wie
/// `prepareDshotPacket` (`src/main/drivers/dshot.c:123`).
fn send_round(now: u32, tele: bool) -> (u32, u32) {
    // Mit `t` Telemetrie anfordern und die Prüfsumme umkehren
    // (C: `useDshotTelemetry`).
    let packets = [
        packet(1000, tele, tele),
        packet(1100, tele, tele),
        packet(1200, tele, tele),
        packet(1300, tele, tele),
        0,
        0,
        0,
        0,
    ];
    let mut frames = 0u32;
    let mut replies = 0u32;
    free(|cs| {
        if let Some(d) = TIMER.borrow(cs).borrow_mut().as_mut() {
            let mut out = [None; MAX_MOTORS];
            if d.replies(now, &mut out) {
                replies = out.iter().flatten().count() as u32;
            }
            if d.write(&packets, now) {
                frames = MOTOR_COUNT as u32;
            }
        }
    });
    let port_active = free(|cs| PORT.borrow(cs).borrow().is_some());
    if port_active {
        // Auf die Antworten warten; jeder `ready`-Aufruf ist ein
        // eigener, kurzer kritischer Abschnitt. Der Treiber bricht
        // nach seiner Wartezeit selbst ab, die Schleife endet also.
        let start = Stm32Clock.micros();
        loop {
            let waited = Stm32Clock.micros().wrapping_sub(start);
            let done = free(|cs| {
                PORT.borrow(cs)
                    .borrow_mut()
                    .as_mut()
                    .is_none_or(|d| d.ready(waited))
            });
            if done {
                break;
            }
        }
        let sent_at = Stm32Clock.micros();
        free(|cs| {
            if let Some(d) = PORT.borrow(cs).borrow_mut().as_mut() {
                for m in 0..MOTOR_COUNT {
                    if let Some((samples, bit)) = d.reply(m) {
                        if answer_edges(samples, bit) {
                            replies += 1;
                        }
                    }
                }
                d.write(&packets, sent_at);
                frames = MOTOR_COUNT as u32;
            }
        });
    }
    (frames, replies)
}

/// Zähler für die Statuszeile.
#[derive(Default)]
struct Counters {
    frames: u32,
    replies: u32,
}

/// Schreiben in ein festes Byte-Array über `core::fmt::Write`.
struct SliceWriter<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> SliceWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0 }
    }

    fn len(&self) -> usize {
        self.len
    }
}

impl core::fmt::Write for SliceWriter<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        let end = self.len.checked_add(bytes.len()).ok_or(core::fmt::Error)?;
        let Some(dst) = self.buf.get_mut(self.len..end) else {
            return Err(core::fmt::Error);
        };
        dst.copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

/// Ergebnis des Anfügens eines Bytes an die Eingabezeile.
enum LineEnd {
    Pending,
    Ready,
    Overflow,
}

/// Eingabezeile mit fester Länge; ein Überlauf wird erst am
/// Zeilenende gemeldet und die Zeile dann verworfen.
struct Line {
    buf: [u8; 32],
    len: usize,
}

impl Line {
    fn new() -> Self {
        Self {
            buf: [0; 32],
            len: 0,
        }
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    /// Die vollständige Zeile, wenn sie in den Puffer passt.
    fn text(&self) -> Option<&[u8]> {
        self.buf.get(..self.len)
    }

    /// Byte anfügen. `\n` schließt die Zeile ab, `\r` wird ignoriert.
    fn push(&mut self, b: u8) -> LineEnd {
        if b == b'\n' {
            return if self.len > self.buf.len() {
                LineEnd::Overflow
            } else {
                LineEnd::Ready
            };
        }
        if b == b'\r' || self.len > self.buf.len() {
            return LineEnd::Pending;
        }
        match self.buf.get_mut(self.len) {
            Some(slot) => {
                *slot = b;
                self.len += 1;
            }
            // Überlauf merken: len über die Puffergrenze hinaus.
            None => self.len = self.buf.len() + 1,
        }
        LineEnd::Pending
    }
}

/// Führt eine Befehlszeile aus.
fn handle_command(text: &[u8], serial: &mut impl Serial, counters: &mut Counters) {
    match parse(text) {
        Command::Status => {
            let failures = free(|cs| {
                PORT.borrow(cs)
                    .borrow()
                    .as_ref()
                    .map_or(0, |d| d.failures())
            });
            let mut storage = [0u8; 48];
            let mut w = SliceWriter::new(&mut storage);
            if writeln!(
                w,
                "frames={} failures={} replies={}",
                counters.frames, failures, counters.replies
            )
            .is_ok()
            {
                let n = w.len();
                if let Some(out) = storage.get(..n) {
                    serial.write_all(out);
                }
            }
        }
        Command::Bootloader => boot::reset_to_bootloader(),
        Command::Mode { kind, proto, tele } => {
            // Wahl persistent machen und neu starten, damit kein Rest
            // der alten Einrichtung in den Registern steht.
            // C: `systemReset` (`src/platform/STM32/system_stm32f4xx.c`).
            persistent::write(CHOICE_CELL, encode(kind, proto, tele));
            serial.write_all(b"ok\n");
            // Warten, bis die Antwort abgeflossen ist, höchstens 100 ms.
            let start = Stm32Clock.micros();
            while !serial.is_drained() && Stm32Clock.micros().wrapping_sub(start) < 100_000 {}
            boot::reset();
        }
        Command::Invalid => serial.write_all(b"fehler\n"),
    }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    persistent::init();
    boot::check_bootloader_request();
    if !CHIP.accepts(device_id()) {
        // Falscher Chip: nichts setzen, LED bleibt dunkel.
        loop {
            cortex_m::asm::wfi();
        }
    }
    let clocks = clock::init(HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(PINS);
    let _ = gpio.configure(LED, GpioMode::Output { high: false });
    let mut serial = usb::init(&gpio, clocks.sysclk_hz, "Betaflight DShot-Test");

    // Gewählte Betriebsart aus der persistenten Zelle aufbauen; ohne
    // gültige Wahl bleiben die Pins Eingang und es wird nichts gesendet.
    let choice = read_choice();
    if let Some(choice) = &choice {
        start_driver(choice, clocks.sysclk_hz);
    }
    let tele = choice.as_ref().is_some_and(|c| c.tele);

    let mut line = Line::new();
    let mut counters = Counters::default();
    let mut next_us = Stm32Clock.micros();
    loop {
        let now = Stm32Clock.micros();
        // LED mit 1 Hz blinken lassen.
        let _ = gpio.write(LED, (now / 500_000) % 2 == 1);
        // Alle 1000 µs ein Paket an die vier Motoren.
        let due = now.wrapping_sub(next_us) as i32;
        if due >= 0 {
            // Nach einer langen Pause (Wartezeit im Port-Betrieb) neu
            // einrasten, statt Aufhole-Pakete zu senden.
            next_us = if due >= PERIOD_US as i32 {
                now.wrapping_add(PERIOD_US)
            } else {
                next_us.wrapping_add(PERIOD_US)
            };
            let (frames, replies) = send_round(now, tele);
            counters.frames = counters.frames.wrapping_add(frames);
            counters.replies = counters.replies.wrapping_add(replies);
        }
        let Some(serial) = serial.as_mut() else {
            continue;
        };
        while let Some(b) = serial.read() {
            match line.push(b) {
                LineEnd::Pending => {}
                LineEnd::Ready => {
                    if let Some(text) = line.text() {
                        handle_command(text, serial, &mut counters);
                    }
                    line.clear();
                }
                LineEnd::Overflow => {
                    serial.write_all(b"fehler\n");
                    line.clear();
                }
            }
        }
    }
}
