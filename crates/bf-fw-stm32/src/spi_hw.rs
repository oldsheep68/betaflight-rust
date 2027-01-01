// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/bus_spi.c (ohne DMA)

//! SPI2 oder SPI3 als [`SpiDevice`]: je Baustein ein CS-Pin und ein eigener Takt.

use bf_hal_api::clock::Clock;
use bf_hal_api::device::{BusKind, DeviceBus};
use bf_hal_api::spi::SpiDevice;
use bf_hal_stm32::gpio::{Mode, Pin};
use bf_hal_stm32::spi::{divisor, Spi, SpiRegs};
use bf_hal_stm32::time::Stm32Clock;

use crate::flash::SpiWiring;
use crate::hal::{self, Gpio};

/// Führt den Ausdruck mit den Registern von SPI2 oder SPI3 aus.
#[cfg(feature = "stm32f4")]
macro_rules! with_regs {
    ($bus:expr, |$regs:ident| $body:expr) => {
        if $bus == 2 {
            let $regs = bf_hal_stm32::spi::HwSpi2;
            $body
        } else {
            let $regs = bf_hal_stm32::spi::HwSpi3;
            $body
        }
    };
}
#[cfg(feature = "stm32g474")]
macro_rules! with_regs {
    ($bus:expr, |$regs:ident| $body:expr) => {{
        let $regs = bf_hal_g4::spi::G4Spi::new(bf_hal_stm32::mmio::HwMmio, Stm32Clock, $bus);
        $body
    }};
}

/// Bus einrichten; vorher alle CS-Pins auf high, damit kein Baustein mithört.
pub fn init_spi(gpio: &Gpio, wiring: &SpiWiring) {
    for cs in [wiring.flash_cs, wiring.osd_cs, wiring.baro_cs]
        .into_iter()
        .flatten()
    {
        let _ = gpio.configure(cs, Mode::Output { high: true });
    }
    // C: `GPIO_AF_SPI2` und `GPIO_AF_SPI3`
    hal::enable_spi23(wiring.bus);
    let af = if wiring.bus == 2 { 5 } else { 6 };
    for pin in [wiring.sck, wiring.sdi, wiring.sdo] {
        let _ = gpio.configure(pin, Mode::Alternate { af });
    }
    with_regs!(wiring.bus, |regs| Spi::new(regs).init());
}

/// Erst `tx` senden, dann `rx` empfangen; `false` bei Zeitüberschreitung.
fn exchange(regs: impl SpiRegs, divisor: u16, tx: &[&[u8]], rx: &mut [u8]) -> bool {
    let mut spi = Spi::new(regs);
    spi.set_divisor(divisor);
    tx.iter().all(|part| spi.write(part).is_ok()) && spi.transfer(rx).is_ok()
}

/// Ein Baustein am Bus. Alle Vorgänge laufen in der Hauptschleife nacheinander.
pub struct BoardSpiDevice<'a> {
    gpio: &'a Gpio,
    /// 2 oder 3
    bus: u8,
    cs: Pin,
    bus_hz: u32,
    divisor: u16,
    /// Zeitüberschreitungen
    pub errors: u32,
}

impl<'a> BoardSpiDevice<'a> {
    pub fn new(gpio: &'a Gpio, bus: u8, cs: Pin, sysclk_hz: u32) -> Self {
        Self {
            gpio,
            bus,
            cs,
            bus_hz: hal::spi_clock_hz(bus, sysclk_hz),
            divisor: 256,
            errors: 0,
        }
    }
}

impl SpiDevice for BoardSpiDevice<'_> {
    fn set_max_clock(&mut self, hz: u32) {
        self.divisor = divisor(self.bus_hz, hz);
    }

    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) {
        rx.fill(0);
        let _ = self.gpio.write(self.cs, false);
        let ok = with_regs!(self.bus, |regs| exchange(regs, self.divisor, tx, rx));
        let _ = self.gpio.write(self.cs, true);
        if !ok {
            self.errors = self.errors.wrapping_add(1);
        }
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
        while Stm32Clock.micros().wrapping_sub(start) <= us {
            core::hint::spin_loop();
        }
    }
    fn now_ms(&mut self) -> u32 {
        Stm32Clock.millis()
    }
    fn now_us(&mut self) -> u32 {
        Stm32Clock.micros()
    }
}

/// Ein Baustein mit Registern, z. B. ein Barometer. Ein Vorgang ist beendet, wenn `start_…` zurückkehrt.
///
/// C: `spiWriteRegRB` und `spiReadRegBufRB` (src/main/drivers/bus_spi.c:263, 291)
pub struct SpiRegisters<'a> {
    pub device: BoardSpiDevice<'a>,
    data: [u8; 32],
    /// Bytes aus `raw_start_read`, die `finish_read` noch nicht geholt hat
    pending: usize,
}

impl<'a> SpiRegisters<'a> {
    pub fn new(device: BoardSpiDevice<'a>) -> Self {
        Self {
            device,
            data: [0; 32],
            pending: 0,
        }
    }

    /// `true`: ohne Zeitüberschreitung
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) -> bool {
        let errors = self.device.errors;
        self.device.transfer(tx, rx);
        self.device.errors == errors
    }
}

impl DeviceBus for SpiRegisters<'_> {
    fn kind(&self) -> BusKind {
        BusKind::Spi
    }
    fn address(&self) -> u8 {
        0
    }
    fn set_address(&mut self, _address: u8) {}
    fn set_max_clock(&mut self, hz: u32) {
        self.device.set_max_clock(hz);
    }
    /// CS bleibt ein Ausgang auf high: So stört ein unbekannter Baustein die anderen am Bus nicht.
    fn release_cs(&mut self) {}

    fn raw_write_reg(&mut self, reg: u8, value: u8) -> bool {
        self.transfer(&[&[reg, value]], &mut [])
    }
    fn raw_read_regs(&mut self, reg: u8, buf: &mut [u8]) -> bool {
        self.transfer(&[&[reg]], buf)
    }
    fn raw_start_write(&mut self, reg: u8, value: u8) -> bool {
        self.raw_write_reg(reg, value)
    }
    fn raw_start_read(&mut self, reg: u8, len: u8) -> bool {
        let len = usize::from(len);
        let mut data = [0; 32];
        let Some(part) = data.get_mut(..len) else {
            return false;
        };
        let ok = self.raw_read_regs(reg, part);
        self.data = data;
        self.pending = if ok { len } else { 0 };
        ok
    }
    fn busy(&mut self, _error: &mut bool) -> bool {
        false
    }
    fn finish_read(&mut self, buf: &mut [u8]) -> bool {
        let len = core::mem::take(&mut self.pending);
        match self.data.get(..len) {
            Some(data) if len > 0 && len == buf.len() => {
                buf.copy_from_slice(data);
                true
            }
            _ => false,
        }
    }
    fn delay_us(&mut self, us: u32) {
        self.device.delay_us(us);
    }
    fn now_ms(&mut self) -> u32 {
        self.device.now_ms()
    }
}
