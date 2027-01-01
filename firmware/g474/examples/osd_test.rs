// SPDX-License-Identifier: GPL-3.0-or-later
//! Testbild für den OSD-Baustein (MAX7456/AT7456E) an SPI2, Auswahl PB12.
//! Zeigt abwechselnd eine Textseite und den ganzen Zeichensatz. Spricht nur USB, LED und den OSD-Baustein an;
//! Motorausgänge und Videosender bleiben unberührt. Über USB kommt jede Sekunde eine Zeile, `R` startet den Bootloader.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
#[allow(dead_code)]
mod board;

use bf_drivers::max7456::{Config, Max7456, VideoSystem};
use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_api::spi::SpiDevice;
use bf_hal_g4::boot;
use bf_hal_g4::clock;
use bf_hal_g4::gpio::{Gpio, Mode, Pin};
use bf_hal_g4::mmio::{HwMmio, Mmio};
use bf_hal_g4::persistent;
use bf_hal_g4::spi::{divisor, Spi};
use bf_hal_g4::time::{init_time, on_systick, Stm32Clock};
use bf_hal_g4::usb;
use bf_hal_stm32::spi::SpiRegs;
use core::fmt::Write;
use core::panic::PanicInfo;
use stm32_metapac::interrupt;

use crate::board::{HSE_MHZ, LED, PRODUCT};

/// C: `MAX7456_SPI_CS_PIN`, `SPI2_…_PIN` (configs/BEFH/BETAFPVG473*/config.h), in allen drei Ausführungen gleich
const CS: Pin = Pin { port: 1, num: 12 };
const BUS: [Pin; 3] = [
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
];
/// C: `GPIO_AF5_SPI2`
const AF_SPI2: u8 = 5;
static PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    CS,
    BUS[0],
    BUS[1],
    BUS[2],
];

/// C: `SPI2_BASE`, Register wie bei SPI1
const SPI2: u32 = 0x4000_3800;
/// C: `RCC->APB1ENR1`, `RCC->APB1RSTR1`, Bit 14
const RCC_APB1ENR1: u32 = 0x4002_1058;
const RCC_APB1RSTR1: u32 = 0x4002_1038;
const RCC_SPI2: u32 = 1 << 14;
/// `FRXTH` und 8 Bit, siehe `bf_hal_g4::spi`
const CR2_8BIT: u32 = 1 << 12 | 7 << 8;

struct Spi2Regs;

impl SpiRegs for Spi2Regs {
    fn read_cr1(&mut self) -> u32 {
        HwMmio.read(SPI2)
    }
    fn write_cr1(&mut self, v: u32) {
        HwMmio.write(SPI2, v);
    }
    fn read_cr2(&mut self) -> u32 {
        HwMmio.read(SPI2 + 4)
    }
    fn write_cr2(&mut self, v: u32) {
        HwMmio.write(SPI2 + 4, v | CR2_8BIT);
    }
    fn read_sr(&mut self) -> u32 {
        HwMmio.read(SPI2 + 8)
    }
    fn read_dr(&mut self) -> u8 {
        HwMmio.read8(SPI2 + 12)
    }
    fn write_dr(&mut self, v: u8) {
        HwMmio.write8(SPI2 + 12, v);
    }
    fn cycles(&mut self) -> u32 {
        Stm32Clock.cycles()
    }
    fn cycles_per_us(&self) -> u32 {
        Stm32Clock.cycles_per_us()
    }
}

struct Osd<'a> {
    gpio: &'a Gpio<HwMmio>,
    /// Höchstens so schnell ist der Takt am Bus
    bus_hz: u32,
    divisor: u16,
    errors: u32,
}

impl SpiDevice for Osd<'_> {
    fn set_max_clock(&mut self, hz: u32) {
        self.divisor = divisor(self.bus_hz, hz);
    }
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) {
        let mut spi = Spi::new(Spi2Regs);
        spi.set_divisor(self.divisor);
        let _ = self.gpio.write(CS, false);
        let mut ok = tx.iter().all(|part| spi.write(part).is_ok());
        rx.fill(0);
        ok = ok && spi.transfer(rx).is_ok();
        let _ = self.gpio.write(CS, true);
        self.errors += u32::from(!ok);
    }
    fn start_write(&mut self, tx: &[&[u8]]) {
        self.transfer(tx, &mut []);
    }
    fn busy(&mut self) -> bool {
        false
    }
    fn wait(&mut self) {}
    fn has_dma(&self) -> bool {
        false
    }
    fn delay_us(&mut self, us: u32) {
        let start = Stm32Clock.micros();
        while Stm32Clock.micros().wrapping_sub(start) <= us {}
    }
    fn now_ms(&mut self) -> u32 {
        Stm32Clock.millis()
    }
    fn now_us(&mut self) -> u32 {
        Stm32Clock.micros()
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    boot::reset_to_bootloader()
}

#[cortex_m_rt::exception]
fn SysTick() {
    on_systick();
}

#[interrupt]
fn USB_LP() {
    usb::on_irq();
}

/// Kurzer Text im Speicher
struct Line {
    buf: [u8; 80],
    len: usize,
}

impl Line {
    fn new(args: core::fmt::Arguments) -> Self {
        let mut line = Self {
            buf: [0; 80],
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

/// Seite 1: Ecken, Text, Laufzeit und ein blinkendes Wort
fn text_page(osd: &mut Max7456, now_ms: u32) {
    let last = osd.rows() - 1;
    osd.write(0, 0, b"A");
    osd.write(29, 0, b"B");
    osd.write(0, last, b"C");
    osd.write(29, last, b"D");
    osd.write(8, 2, b"RUST OSD TEST");
    osd.write(2, 4, b"ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    osd.write(2, 5, b"0123456789 +-.:/%");
    let mode = if last == 15 { "PAL" } else { "NTSC" };
    osd.write(
        2,
        7,
        Line::new(format_args!("{} ZEILEN {}", last + 1, mode)).bytes(),
    );
    osd.write(
        2,
        8,
        Line::new(format_args!("ZEIT {}", now_ms / 1000)).bytes(),
    );
    if now_ms % 1000 < 500 {
        osd.write(2, 9, b"BLINKT");
    }
}

/// Seite 2: alle 256 Zeichen, 24 je Zeile
fn font_page(osd: &mut Max7456) {
    osd.write(3, 0, b"ALLE ZEICHEN");
    for c in 0..=255u8 {
        osd.write_char(3 + c % 24, 1 + c / 24, c);
    }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    persistent::init(&HwMmio);
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio, HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let _ = gpio.configure(CS, Mode::Output { high: true });
    let mut serial = usb::init(&gpio, clocks.usb_ok, PRODUCT);

    HwMmio.modify(RCC_APB1ENR1, 0, RCC_SPI2);
    let _ = HwMmio.read(RCC_APB1ENR1);
    HwMmio.modify(RCC_APB1RSTR1, 0, RCC_SPI2);
    let _ = HwMmio.read(RCC_APB1RSTR1);
    HwMmio.modify(RCC_APB1RSTR1, RCC_SPI2, 0);
    for pin in BUS {
        let _ = gpio.configure(pin, Mode::Alternate { af: AF_SPI2 });
    }
    Spi::new(Spi2Regs).init();

    let mut bus = Osd {
        gpio: &gpio,
        bus_hz: clocks.sysclk_hz,
        divisor: 256,
        errors: 0,
    };
    let cfg = Config {
        clock: 1,
        video: VideoSystem::Auto,
        h_offset: 0,
        v_offset: 0,
    };
    let mut osd = None;
    let (mut last_draw, mut last_report, mut restarts) = (0u32, 0u32, 0u32);
    loop {
        let now = Stm32Clock.millis();
        // Langsam: Baustein gefunden; schnell: nicht gefunden
        let period = if osd.is_some() { 1000 } else { 200 };
        let _ = gpio.write(LED, now % period < period / 2);

        if osd.is_none() {
            osd = Max7456::init(&mut bus, &cfg);
        }
        if let Some(osd) = osd.as_mut() {
            // Wie im Original: Bild zwölfmal je Sekunde, dazwischen stückweise senden
            if now.wrapping_sub(last_draw) >= 83 {
                last_draw = now;
                restarts += u32::from(osd.reinit_if_required(&mut bus, false));
                osd.clear();
                if (now / 10_000).is_multiple_of(2) {
                    text_page(osd, now);
                } else {
                    font_page(osd);
                }
            }
            osd.draw_screen(&mut bus);
        }

        let Some(serial) = serial.as_mut() else {
            continue;
        };
        if serial.read() == Some(b'R') {
            boot::reset_to_bootloader();
        }
        if now.wrapping_sub(last_report) >= 1000 {
            last_report = now;
            let line = match &osd {
                Some(osd) => Line::new(format_args!(
                    "osd={} rows={} synced={} restarts={} errors={} t={}\r\n",
                    if osd.is_at() { "AT7456E" } else { "MAX7456" },
                    osd.rows(),
                    osd.buffers_synced(),
                    restarts,
                    bus.errors,
                    now / 1000
                )),
                None => Line::new(format_args!("osd=NONE errors={}\r\n", bus.errors)),
            };
            if serial.is_connected() {
                let _ = serial.write(line.bytes());
            }
        }
    }
}
