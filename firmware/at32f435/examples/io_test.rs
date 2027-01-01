// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/serial_usb_vcp_at32f4.c
//! Messprogramm für UART3 und ADC1 des JHEF435 (T-1794).
//!
//! UART3 läuft im Eindrahtbetrieb an PB11 und hört sich selbst: Es sendet
//! die Bytes 0 bis 255 und prüft, ob sie unverändert zurückkommen. Vier
//! Einstellungen werden der Reihe nach geprüft (8N1/115200, 8E1/115200,
//! 8E2/100000, 8N1/420000). ADC1 misst an PA0 und PA1 mit DMA1-Kanal 1,
//! dazu Temperatur und Referenz. Einmal je Sekunde gehen die Ergebnisse
//! über USB; `R` setzt in den ROM-Bootloader zurück. Start, USB und Blink
//! wie `usb_echo.rs`.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_at32::adc::{channel, factory_calibration, Adc};
use bf_hal_at32::boot;
use bf_hal_at32::clock::{self, ClockSource};
use bf_hal_at32::gpio::{Gpio, Mode};
use bf_hal_at32::mmio::HwMmio;
use bf_hal_at32::persistent;
use bf_hal_at32::time::{init_time, on_systick, Stm32Clock};
use bf_hal_at32::uart::{info, pin_mux, Info, Settings, Uart};
use bf_hal_at32::usb;
use core::fmt::Write;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::board::{ADC_CURR, ADC_VBAT, IO_TEST_PINS, LED, PRODUCT, UART3_TX};

// Bindet die Interrupt-Vektortabelle des Chips ein.
use at32f4xx_pac as _;

/// Ruhe vor und nach einem einzelnen `R`, damit es als Befehl gilt.
const QUIET_BEFORE_MS: u32 = 100;
const QUIET_AFTER_MS: u32 = 50;

/// Rate für den UART-Test: langsam genug, um den Pin mit dem Programm
/// abzutasten und über die Pull-Widerstände zu treiben.
const BAUD: u32 = 9600;

/// C: `ADC1_DMA_OPT` für DMA1-Kanal 1 (Vorgabe der Aufgabe T-1794).
const ADC_DMA_CHANNEL: u8 = 1;

/// Ausgabezeilen des UART-Tests: 3 zum Senden, 5 zum Empfangen.
const UART_LINES: usize = 8;

/// Lage von UART3 im Chip; `info(3)` ist für UART3 stets `Some`.
/// C: `uartHardware` in `serial_uart_at32f43x.c:88`.
const UART3_INFO: Info = match info(3) {
    Some(i) => i,
    None => panic!("UART3 fehlt im Chip"),
};

/// UART3, geteilt zwischen Hauptschleife und Interrupt.
/// C: `uartPort_t` in `serial_uart_at32bsp.c` (statisch je Schnittstelle).
static UART3: Uart<HwMmio> = Uart::new(HwMmio, UART3_INFO);

/// Zielpuffer des Analogwandlers: zwei Eingänge, Temperatur, Referenz.
/// Der AT32-Treiber liest 32-Bit-Worte; DMA schreibt 32-Bit-Worte.
/// C: `adcConversionBuffer` in `src/platform/AT32/adc_at32f43x.c:123`.
static ADC_BUFFER: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// Merker: UART3-Interrupt darf arbeiten. Der Handler prüft ihn, damit
/// kein `on_irq` läuft, während `start` die Register umschreibt.
static UART3_IRQ_ON: AtomicU32 = AtomicU32::new(0);

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[cortex_m_rt::exception]
fn SysTick() {
    on_systick();
}

use at32f4xx_pac::at32f435::interrupt;

#[interrupt]
fn OTGFS1() {
    usb::on_irq();
}

/// Interrupt von UART3: nur arbeiten, wenn die Hauptschleife ihn nach
/// `start` freigegeben hat; vor jedem neuen `start` sperrt sie ihn.
#[interrupt]
fn USART3() {
    if UART3_IRQ_ON.load(Ordering::Acquire) != 0 {
        UART3.on_irq(Stm32Clock.micros());
    }
}

/// Kurzer Text im Speicher; wie `Line` im G474-Beispiel.
struct Line {
    buf: [u8; 128],
    len: usize,
}

impl Line {
    fn new(args: core::fmt::Arguments) -> Self {
        let mut line = Self {
            buf: [0; 128],
            len: 0,
        };
        let _ = line.write_fmt(args);
        line
    }
    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes().take(self.buf.len() - self.len) {
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

/// Parität und Stoppbits eines Durchgangs mit dem Namen in der Ausgabe.
#[derive(Clone, Copy)]
struct Format {
    name: &'static str,
    even_parity: bool,
    two_stop_bits: bool,
}

const F8N1: Format = Format {
    name: "8N1",
    even_parity: false,
    two_stop_bits: false,
};
const F8E1: Format = Format {
    name: "8E1",
    even_parity: true,
    two_stop_bits: false,
};
const F8E2: Format = Format {
    name: "8E2",
    even_parity: true,
    two_stop_bits: true,
};

/// Testbytes: jedes Bit einzeln, beide Paritäten, alle Bits an und aus.
const DATA: [u8; 32] = [
    0, 255, 1, 2, 4, 8, 16, 32, 64, 128, 0x55, 0xAA, 3, 7, 0x7F, 0xFE, 0x80, 0x81, 9, 10, 11, 12,
    13, 14, 15, 17, 18, 19, 20, 21, 22, 23,
];

/// Sperrt den UART3-Interrupt vor einem neuen `start`.
/// C: `NVIC_DisableIRQ` vor `uartReconfigure` in `serial_uart_at32bsp.c`.
fn mask_uart3_irq() {
    UART3_IRQ_ON.store(0, Ordering::Release);
    cortex_m::peripheral::NVIC::mask(at32f4xx_pac::at32f435::Interrupt::USART3);
}

/// Gibt den UART3-Interrupt nach `start` frei. Der Merker wird vor dem
/// NVIC gesetzt, damit ein sofort feuernder Interrupt nicht verloren geht.
/// C: `NVIC_EnableIRQ` nach `uartReconfigure` in `serial_uart_at32bsp.c`.
fn unmask_uart3_irq() {
    UART3_IRQ_ON.store(1, Ordering::Release);
    // SAFETY: Nur NVIC-Register; `start` ist fertig und der Merker steht,
    // bevor der Interrupt freigegeben wird.
    unsafe {
        cortex_m::peripheral::NVIC::unmask(at32f4xx_pac::at32f435::Interrupt::USART3);
    }
}

/// Pegel an UART3_TX.
fn level(gpio: &Gpio<HwMmio>) -> bool {
    gpio.read(UART3_TX) == Ok(true)
}

/// Wartet bis zum Taktstand `at`.
fn until(at: u32) {
    while (Stm32Clock.cycles().wrapping_sub(at) as i32) < 0 {}
}

fn bit_cycles() -> u32 {
    Stm32Clock.cycles_per_us() * 1_000_000 / BAUD
}

/// Senden: Das Programm tastet den Pin ab und liest die Rahmen selbst.
/// Der AT32F435 blendet im Eindrahtbetrieb sein eigenes Echo aus, darum
/// taugt der Empfänger dafür nicht.
fn tx_pass(gpio: &Gpio<HwMmio>, f: Format, pclk_hz: u32) -> Line {
    let bit = bit_cycles();
    mask_uart3_irq();
    let settings = Settings {
        baud: BAUD,
        rx: false,
        tx: true,
        two_stop_bits: f.two_stop_bits,
        even_parity: f.even_parity,
        half_duplex: true,
        invert: false,
        swap: true,
    };
    if !UART3.start(pclk_hz, &settings) {
        return Line::new(format_args!("tx {} start=fehler\n", f.name));
    }
    // Leerlauf, den `start` sendet, abwarten.
    until(Stm32Clock.cycles().wrapping_add(bit * 15));
    UART3.queue(&DATA);
    cortex_m::interrupt::free(|_| UART3.kick());
    unmask_uart3_irq();
    let (mut good, mut bad, mut parity, mut stop) = (0u32, 0u32, 0u32, 0u32);
    let (mut first, mut last) = (None, 0);
    for want in DATA {
        let waiting = Stm32Clock.cycles();
        while level(gpio) {
            if Stm32Clock.cycles().wrapping_sub(waiting) > bit * 30 {
                return Line::new(format_args!("tx {} startbit=fehlt\n", f.name));
            }
        }
        last = Stm32Clock.cycles();
        first.get_or_insert(last);
        let mut at = last.wrapping_add(bit / 2);
        let mut next = || {
            at = at.wrapping_add(bit);
            until(at);
            level(gpio)
        };
        let byte = (0..8).fold(0u8, |byte, k| byte | u8::from(next()) << k);
        if byte == want {
            good += 1;
        } else {
            bad += 1;
        }
        if f.even_parity && next() != (want.count_ones() & 1 == 1) {
            parity += 1;
        }
        for _ in 0..1 + u32::from(f.two_stop_bits) {
            if !next() {
                stop += 1;
            }
        }
    }
    let frames = DATA.len() as u32 - 1;
    let frame = last.wrapping_sub(first.unwrap_or(last)) / frames * 100 / bit;
    Line::new(format_args!(
        "tx {} good={} bad={} parity={} stop={} frame={}\n",
        f.name, good, bad, parity, stop, frame
    ))
}

/// Empfangen: Das Programm erzeugt das Signal über die Pull-Widerstände
/// des Pins. `half_duplex`: am TX-Pin mit Tausch, sonst am RX-Pin.
fn rx_pass(gpio: &Gpio<HwMmio>, f: Format, half_duplex: bool, pclk_hz: u32) -> Line {
    let bit = bit_cycles();
    mask_uart3_irq();
    let _ = gpio.pull(UART3_TX, true);
    let lost_before = UART3.lost();
    let settings = Settings {
        baud: BAUD,
        rx: true,
        tx: false,
        two_stop_bits: f.two_stop_bits,
        even_parity: f.even_parity,
        half_duplex,
        invert: false,
        swap: half_duplex,
    };
    if !UART3.start(pclk_hz, &settings) {
        return Line::new(format_args!("rx {} start=fehler\n", f.name));
    }
    unmask_uart3_irq();
    let mut at = Stm32Clock.cycles().wrapping_add(bit * 15);
    // Pegel, der in der Bitmitte nicht stimmt: Dann hängt etwas am Pin.
    let mut wrong = 0u32;
    let mut put = |high: bool| {
        until(at);
        let _ = gpio.pull(UART3_TX, high);
        until(at.wrapping_add(bit / 2));
        if level(gpio) != high {
            wrong += 1;
        }
        at = at.wrapping_add(bit);
    };
    for byte in DATA {
        put(false);
        for k in 0..8 {
            put(byte >> k & 1 != 0);
        }
        if f.even_parity {
            put(byte.count_ones() & 1 == 1);
        }
        for _ in 0..1 + u32::from(f.two_stop_bits) {
            put(true);
        }
    }
    until(at.wrapping_add(bit * 3));
    mask_uart3_irq();
    let (mut good, mut bad, mut count) = (0u32, 0u32, 0usize);
    while let Some((byte, _)) = UART3.read(Stm32Clock.micros()) {
        if DATA.get(count) == Some(&byte) {
            good += 1;
        } else {
            bad += 1;
        }
        count += 1;
    }
    Line::new(format_args!(
        "rx {} half={} good={} bad={} lost={} level={}\n",
        f.name,
        u8::from(half_duplex),
        good,
        bad,
        UART3.lost().wrapping_sub(lost_before),
        wrong
    ))
}

#[cortex_m_rt::entry]
fn main() -> ! {
    // Die Chipkennung wird noch nicht geprüft, weil ihr Wert im
    // Original nicht steht (Q-03).
    persistent::init(&HwMmio);
    // Der Bootloader-Wunsch muss vor dem Takt geprüft werden, wie in C.
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, IO_TEST_PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let mut serial = usb::init(&gpio, clocks.sysclk_hz, PRODUCT);

    // PB11 als Alternativfunktion von UART3; `pin_mux` liefert den
    // Multiplexer für die RX-Lage (durch `swap` wird sie zur TX-Lage).
    // C: `uartConfigure` in `serial_uart_at32f43x.c`.
    if let Some(af) = pin_mux(3, UART3_TX, false) {
        let _ = gpio.configure(UART3_TX, Mode::AlternateOpenDrain { af, pull_up: true });
    }

    // Analogwandler an PA0 (Batterie) und PA1 (Strom) mit DMA1-Kanal 1.
    // Pins vorher auf Analog (Vorgabe der Aufgabe).
    // C: `adcInit` in `src/platform/AT32/adc_at32f43x.c:233-427`.
    let mut adc = None;
    if let (Some(vbat), Some(curr)) = (channel(ADC_VBAT, 1), channel(ADC_CURR, 1)) {
        let _ = gpio.configure(ADC_VBAT, Mode::Analog);
        let _ = gpio.configure(ADC_CURR, Mode::Analog);
        let buffer = core::ptr::from_ref(&ADC_BUFFER).addr() as u32;
        adc = Adc::new(HwMmio, ADC_DMA_CHANNEL, &[vbat, curr], buffer)
            .and_then(|mut adc| adc.start(&Stm32Clock).then_some(adc));
    }
    let cal = factory_calibration();

    // UART3 läuft am APB1-Takt (`info(3).apb2` ist `false`).
    let pclk_hz = clocks.pclk1_hz;

    let mut last_rx = Stm32Clock.millis();
    let mut last_report = Stm32Clock.millis();
    loop {
        let on = match clocks.source {
            ClockSource::Hext => Stm32Clock.millis() % 1000 < 500,
            ClockSource::Hick => Stm32Clock.millis() % 200 < 100,
        };
        let _ = gpio.write(LED, !on); // leuchtet bei low

        let now = Stm32Clock.millis();
        if now.wrapping_sub(last_report) >= 1000 {
            last_report = now;
            // Vier UART-Durchgänge der Reihe nach.
            let lines: [Line; UART_LINES] = [
                tx_pass(&gpio, F8N1, pclk_hz),
                tx_pass(&gpio, F8E1, pclk_hz),
                tx_pass(&gpio, F8E2, pclk_hz),
                rx_pass(&gpio, F8N1, true, pclk_hz),
                rx_pass(&gpio, F8E1, true, pclk_hz),
                rx_pass(&gpio, F8E2, true, pclk_hz),
                rx_pass(&gpio, F8N1, false, pclk_hz),
                rx_pass(&gpio, F8E2, false, pclk_hz),
            ];
            // ADC-Werte lesen und Versorgungsspannung rechnen.
            // C: `vdda = vrefintCal * 3300 / vref` (Vorgabe der Aufgabe).
            let adc_line = match adc.as_mut() {
                Some(adc) => {
                    adc.supervise();
                    let a0 = adc.value(0).unwrap_or_default();
                    let a1 = adc.value(1).unwrap_or_default();
                    let (vref, ts) = adc.internal();
                    let vdda = if vref != 0 {
                        u32::from(cal.vrefint) * 3300 / u32::from(vref)
                    } else {
                        0
                    };
                    Line::new(format_args!(
                        "adc ok a0={} a1={} ts={} vref={} vdda={} over={}\n",
                        a0, a1, ts, vref, vdda, adc.overruns
                    ))
                }
                None => Line::new(format_args!("adc fehler\n")),
            };
            // Alle Zeilen über USB ausgeben.
            if let Some(serial) = serial.as_mut() {
                if serial.is_connected() {
                    for line in &lines {
                        let _ = serial.write(line.bytes());
                    }
                    let _ = serial.write(adc_line.bytes());
                    let _ = serial.write(b"end\n");
                }
            }
        }

        // Befehl `R` wie in `usb_echo.rs`: einzeln mit Ruhe davor und danach.
        let Some(serial_ref) = serial.as_mut() else {
            continue;
        };
        let mut buf = [0u8; 64];
        let mut count = 0;
        while count < buf.len() {
            let Some(byte) = serial_ref.read() else {
                break;
            };
            buf[count] = byte;
            count += 1;
        }
        if count > 0 {
            let now = Stm32Clock.millis();
            let quiet = now.wrapping_sub(last_rx) >= QUIET_BEFORE_MS;
            if quiet && count == 1 && buf[0] == b'R' {
                let mut next = None;
                while next.is_none() && Stm32Clock.millis().wrapping_sub(now) < QUIET_AFTER_MS {
                    next = serial_ref.read();
                }
                if next.is_none() {
                    boot::reset_to_bootloader();
                }
            }
            last_rx = Stm32Clock.millis();
        }
    }
}
