// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro_init.c,
// src/main/drivers/accgyro/accgyro_mpu.c und src/main/drivers/flash/flash.c
//! Testprogramm für Gyro und Datenspeicher des BETAFPVG473 (T-1720).
//!
//! Der Gyro (ICM42688P an SPI1) wird mit `detect` gesucht und mit `init`
//! eingerichtet; jeder Interrupt an PC4 startet eine Übertragung mit
//! `SpiDma`, deren Ende der Handler des DMA2-Empfangskanals auswertet.
//! Der Datenspeicher an SPI3 wird nur mit `0x9F` (Kennung) gelesen. Einmal je
//! Sekunde geht über USB eine Zeile mit Messwerten und Zählern, `R`
//! startet den Bootloader. Motorausgänge, Summer und die seriellen
//! Schnittstellen bleiben unberührt. Mit `--features v3`
//! (BETAFPVG473_V3) bedient das Programm nur USB und die LED.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
#[allow(dead_code)]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_g4::boot;
use bf_hal_g4::clock;
use bf_hal_g4::gpio::{Gpio, Mode};
use bf_hal_g4::mmio::HwMmio;
use bf_hal_g4::persistent;
use bf_hal_g4::time::{init_time, on_systick, Stm32Clock};
use bf_hal_g4::usb::{self, UsbSerial};
use core::fmt::Write;
use core::panic::PanicInfo;
use stm32_metapac::interrupt;

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;

#[cfg(not(feature = "v3"))]
use bf_drivers::detect::{detect, init, GyroDrivers};
#[cfg(not(feature = "v3"))]
use bf_drivers::imu::{Frame, ImuKind};
#[cfg(not(feature = "v3"))]
use bf_hal_api::bus::SensorBus;
#[cfg(not(feature = "v3"))]
use bf_hal_g4::adc::{channel, factory_calibration, Adc, INPUTS};
#[cfg(not(feature = "v3"))]
use bf_hal_g4::exti::{configure as config_exti, enable_syscfg, Edge, Exti, G4Exti};
#[cfg(not(feature = "v3"))]
use bf_hal_g4::gpio::Pin;
#[cfg(not(feature = "v3"))]
use bf_hal_g4::mmio::Mmio;
#[cfg(not(feature = "v3"))]
use bf_hal_g4::regs::{RCC_APB1ENR1, RCC_APB1RSTR1};
#[cfg(not(feature = "v3"))]
use bf_hal_g4::spi::{divisor, enable_spi1, G4Spi, Spi};
#[cfg(not(feature = "v3"))]
use bf_hal_g4::spi_dma::{dma_capable, DmaEvent, SpiDma};
#[cfg(not(feature = "v3"))]
use bf_hal_stm32::spi::SpiRegs;
#[cfg(not(feature = "v3"))]
use bf_sensors::adc_internal::{AdcInternal, Factory};
#[cfg(not(feature = "v3"))]
use core::cell::RefCell;
#[cfg(not(feature = "v3"))]
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
#[cfg(not(feature = "v3"))]
use cortex_m::interrupt::{free, Mutex};
#[cfg(not(feature = "v3"))]
use cortex_m::peripheral::NVIC;
#[cfg(not(feature = "v3"))]
use cortex_m::Peripherals;
#[cfg(not(feature = "v3"))]
use stm32_metapac::Interrupt;

#[cfg(feature = "v3")]
use crate::board::ALLOWED_PINS as PINS;
use crate::board::{HSE_MHZ, LED, PRODUCT};

/// Erlaubte Pins dieses Programms: die Pins aus der Tabelle und USB.
///
/// C: `SPI1_…_PIN`, `SPI3_…_PIN`, `GYRO_1_CS_PIN`, `GYRO_1_EXTI_PIN`,
/// `FLASH_CS_PIN` und `LED0_PIN` in
/// configs/BEFH/BETAFPVG473/config.h.
#[cfg(not(feature = "v3"))]
static PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    GYRO_CS,
    GYRO_SCK,
    GYRO_SDI,
    GYRO_SDO,
    GYRO_INT,
    FLASH_CS,
    FLASH_SCK,
    FLASH_SDI,
    FLASH_SDO,
    ADC_VBAT,
    ADC_CURR,
];

/// C: `ADC_VBAT_PIN` (configs/BEFH/BETAFPVG473/config.h): PA0.
#[cfg(not(feature = "v3"))]
const ADC_VBAT: Pin = Pin { port: 0, num: 0 };
/// C: `ADC_CURR_PIN`: PA1.
#[cfg(not(feature = "v3"))]
const ADC_CURR: Pin = Pin { port: 0, num: 1 };
/// C: `ADC1_DMA_OPT 6` ist DMA1 Kanal 7.
#[cfg(not(feature = "v3"))]
const ADC_DMA_CHANNEL: u8 = 7;
/// Zielpuffer des Analogwandlers: Eingänge, Temperatursensor, Referenz.
#[cfg(not(feature = "v3"))]
static ADC_BUFFER: [AtomicU16; INPUTS + 2] = [const { AtomicU16::new(0) }; INPUTS + 2];

/// C: `GYRO_1_CS_PIN` (configs/BEFH/BETAFPVG473/config.h): PA4.
#[cfg(not(feature = "v3"))]
const GYRO_CS: Pin = Pin { port: 0, num: 4 };
/// C: `SPI1_SCK_PIN`: PA5.
#[cfg(not(feature = "v3"))]
const GYRO_SCK: Pin = Pin { port: 0, num: 5 };
/// C: `SPI1_SDI_PIN`: PA6.
#[cfg(not(feature = "v3"))]
const GYRO_SDI: Pin = Pin { port: 0, num: 6 };
/// C: `SPI1_SDO_PIN`: PA7.
#[cfg(not(feature = "v3"))]
const GYRO_SDO: Pin = Pin { port: 0, num: 7 };
/// C: `GYRO_1_EXTI_PIN`: PC4.
#[cfg(not(feature = "v3"))]
const GYRO_INT: Pin = Pin { port: 2, num: 4 };
/// EXTI-Leitung des Gyro-Interrupts (PC4).
#[cfg(not(feature = "v3"))]
const GYRO_LINE: u8 = 4;
/// C: `FLASH_CS_PIN`: PB9.
#[cfg(not(feature = "v3"))]
const FLASH_CS: Pin = Pin { port: 1, num: 9 };
/// C: `SPI3_SCK_PIN`: PB3, `FLASH_SPI_INSTANCE` ist SPI3.
#[cfg(not(feature = "v3"))]
const FLASH_SCK: Pin = Pin { port: 1, num: 3 };
/// C: `SPI3_SDI_PIN`: PB4.
#[cfg(not(feature = "v3"))]
const FLASH_SDI: Pin = Pin { port: 1, num: 4 };
/// C: `SPI3_SDO_PIN`: PB5.
#[cfg(not(feature = "v3"))]
const FLASH_SDO: Pin = Pin { port: 1, num: 5 };
/// C: `GPIO_AF5_SPI1` (bus_spi_pinconfig.c).
#[cfg(not(feature = "v3"))]
const AF_SPI1: u8 = 5;
/// C: `GPIO_AF6_SPI3` (bus_spi_pinconfig.c).
#[cfg(not(feature = "v3"))]
const AF_SPI3: u8 = 6;

/// C: `SPI3_BASE` (stm32g474xx.h), Register wie bei SPI1.
#[cfg(not(feature = "v3"))]
const SPI3: u32 = 0x4000_3C00;
/// `FRXTH` und 8 Bit, siehe `bf_hal_g4::spi`.
#[cfg(not(feature = "v3"))]
const CR2_8BIT: u32 = 1 << 12 | 7 << 8;
/// Bit 15 in `RCC_APB1ENR1`/`RCC_APB1RSTR1` (`SPI3EN`); die Adressen
/// stehen in `bf_hal_g4::regs`.
#[cfg(not(feature = "v3"))]
const RCC_SPI3: u32 = 1 << 15;

/// Takt für die Kennungsabfrage am Datenspeicher.
/// C: `FLASH_MAX_SPI_INIT_CLK` in src/main/drivers/flash/flash.h.
#[cfg(not(feature = "v3"))]
const FLASH_MAX_HZ: u32 = 5_000_000;

/// Wartezeit nach dem Einschalten, bevor `detect` läuft.
/// C: 100 ms in src/main/sensors/gyro_init.c (`gyroInitSensor`).
#[cfg(not(feature = "v3"))]
const STARTUP_WAIT_MS: u32 = 100;

/// Länge der DMA-Puffer; der längste Burst ist 15 Byte (`ImuKind::layout`).
#[cfg(not(feature = "v3"))]
const BUF_LEN: usize = 16;

/// DMA-Puffer für einen Burst: Senden und Empfangen.
///
/// C: `gyroDMAData`/`gyroDMABuffer` in
/// src/main/drivers/accgyro/accgyro_mpu.c. Die Puffer liegen unten im
/// SRAM, nicht im CCM; `dma_capable` prüft das vor der Freigabe.
#[cfg(not(feature = "v3"))]
struct DmaBuffers {
    tx: [u8; BUF_LEN],
    rx: [u8; BUF_LEN],
}

#[cfg(not(feature = "v3"))]
static DMA: Mutex<RefCell<DmaBuffers>> = Mutex::new(RefCell::new(DmaBuffers {
    tx: [0; BUF_LEN],
    rx: [0; BUF_LEN],
}));

/// Gyro eingerichtet, Interrupts freigegeben.
#[cfg(not(feature = "v3"))]
static GYRO_OK: AtomicBool = AtomicBool::new(false);
/// Burst-Länge aus `ImuKind::layout`.
#[cfg(not(feature = "v3"))]
static BURST_LEN: AtomicU32 = AtomicU32::new(0);
/// Neue Messwerte im Empfangspuffer.
#[cfg(not(feature = "v3"))]
static DATA_READY: AtomicBool = AtomicBool::new(false);
/// Gyro-Interrupts seit dem Start.
#[cfg(not(feature = "v3"))]
static IRQ_COUNT: AtomicU32 = AtomicU32::new(0);
/// Fertige DMA-Übertragungen seit dem Start.
#[cfg(not(feature = "v3"))]
static DMA_DONE: AtomicU32 = AtomicU32::new(0);
/// Abgebrochene DMA-Übertragungen seit dem Start.
#[cfg(not(feature = "v3"))]
static DMA_ERR: AtomicU32 = AtomicU32::new(0);

/// Registerzugriff auf SPI3; wie `Spi2Regs` im OSD-Test.
///
/// C: `SPI_TypeDef` (`CR1`, `CR2`, `SR`, `DR`) in stm32g474xx.h.
#[cfg(not(feature = "v3"))]
struct Spi3Regs;

#[cfg(not(feature = "v3"))]
impl SpiRegs for Spi3Regs {
    fn read_cr1(&mut self) -> u32 {
        HwMmio.read(SPI3)
    }
    fn write_cr1(&mut self, v: u32) {
        HwMmio.write(SPI3, v);
    }
    fn read_cr2(&mut self) -> u32 {
        HwMmio.read(SPI3 + 4)
    }
    fn write_cr2(&mut self, v: u32) {
        HwMmio.write(SPI3 + 4, v | CR2_8BIT);
    }
    fn read_sr(&mut self) -> u32 {
        HwMmio.read(SPI3 + 8)
    }
    fn read_dr(&mut self) -> u8 {
        HwMmio.read8(SPI3 + 12)
    }
    fn write_dr(&mut self, v: u8) {
        HwMmio.write8(SPI3 + 12, v);
    }
    fn cycles(&mut self) -> u32 {
        Stm32Clock.cycles()
    }
    fn cycles_per_us(&self) -> u32 {
        Stm32Clock.cycles_per_us()
    }
}

/// Blockierender Sensorbus auf SPI1 für `detect` und `init`.
///
/// C: `spiWriteReg`/`spiReadRegMskBufRB` in src/main/drivers/bus_spi.c.
/// Der Treiber fordert in `init` schon 24 MHz an; die Aufgabe verlangt
/// beim Suchen und Einrichten höchstens 1 MHz, darum klemmt `set_max_clock`
/// auf `cap_hz`, bis `start_dma` die DMA-Phase freigibt.
#[cfg(not(feature = "v3"))]
struct GyroBus<'a> {
    spi: Spi<G4Spi<HwMmio, Stm32Clock>>,
    gpio: &'a Gpio<HwMmio>,
    bus_hz: u32,
    cap_hz: u32,
    error: bool,
}

#[cfg(not(feature = "v3"))]
impl<'a> GyroBus<'a> {
    fn new(gpio: &'a Gpio<HwMmio>, bus_hz: u32) -> Self {
        let mut spi = Spi::new(G4Spi::new(HwMmio, Stm32Clock, 1));
        spi.init();
        // Start mit 1 MHz wie bei der Suche in C.
        spi.set_divisor(divisor(bus_hz, 1_000_000));
        Self {
            spi,
            gpio,
            bus_hz,
            cap_hz: 1_000_000,
            error: false,
        }
    }
}

#[cfg(not(feature = "v3"))]
impl SensorBus for GyroBus<'_> {
    fn set_max_clock(&mut self, hz: u32) {
        self.spi
            .set_divisor(divisor(self.bus_hz, hz.min(self.cap_hz)));
    }

    fn write_reg(&mut self, reg: u8, value: u8) {
        self.write_regs(reg, &[value]);
    }

    fn write_regs(&mut self, reg: u8, data: &[u8]) {
        if self.gpio.write(GYRO_CS, false).is_err() {
            self.error = true;
        }
        if self.spi.write(&[reg]).is_err() {
            self.error = true;
        }
        for byte in data {
            if self.spi.write(core::slice::from_ref(byte)).is_err() {
                self.error = true;
            }
        }
        if self.gpio.write(GYRO_CS, true).is_err() {
            self.error = true;
        }
    }

    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) {
        if self.gpio.write(GYRO_CS, false).is_err() {
            self.error = true;
        }
        let mut addr = [reg | 0x80];
        if self.spi.transfer(&mut addr).is_err() {
            self.error = true;
        }
        for slot in buf.iter_mut() {
            let mut byte = [0xFFu8];
            if self.spi.transfer(&mut byte).is_err() {
                self.error = true;
            }
            *slot = byte[0];
        }
        if self.gpio.write(GYRO_CS, true).is_err() {
            self.error = true;
        }
    }

    fn set_cs(&mut self, high: bool) {
        if self.gpio.write(GYRO_CS, high).is_err() {
            self.error = true;
        }
    }

    fn delay_us(&mut self, us: u32) {
        let start = Stm32Clock.micros();
        while Stm32Clock.micros().wrapping_sub(start) <= us {}
    }
}

/// Kurzer Text im Speicher.
struct Line {
    buf: [u8; 256],
    len: usize,
}

impl Line {
    fn new(args: core::fmt::Arguments) -> Self {
        let mut line = Self {
            buf: [0; 256],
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

/// Gyro-Interrupt (PC4, EXTI4): Merker quittieren und eine Übertragung
/// mit `SpiDma` starten. Läuft noch eine, wird sie abgebrochen, gezählt
/// und neu gestartet.
///
/// C: `gyroEXTIHandler`/`mpuIntExtiHandler` in
/// src/main/drivers/accgyro/accgyro_mpu.c.
#[cfg(not(feature = "v3"))]
#[interrupt]
fn EXTI4() {
    free(|cs| {
        let exti = Exti {
            regs: G4Exti(HwMmio),
        };
        if exti.take_pending(1 << GYRO_LINE) & (1 << GYRO_LINE) == 0 {
            return;
        }
        IRQ_COUNT.fetch_add(1, Ordering::Relaxed);
        if !GYRO_OK.load(Ordering::Acquire) {
            return;
        }
        let gpio = Gpio::new(HwMmio, PINS);
        let dma = SpiDma { m: HwMmio };
        if dma.is_running() {
            // Die vorige Übertragung ist nicht fertig geworden.
            dma.abort();
            let _ = gpio.write(GYRO_CS, true);
            DMA_ERR.fetch_add(1, Ordering::Relaxed);
        }
        let len = BURST_LEN.load(Ordering::Relaxed) as u16;
        let (tx, rx) = {
            let bufs = DMA.borrow(cs).borrow();
            (bufs.tx.as_ptr() as u32, bufs.rx.as_ptr() as u32)
        };
        let _ = gpio.write(GYRO_CS, false);
        if !dma.start(tx, rx, len) {
            let _ = gpio.write(GYRO_CS, true);
            DMA_ERR.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// Ende der Übertragung am DMA2-Empfangskanal (Kanal 6): `Done`
/// quittiert CS und meldet neue Messwerte, `Failed` zählt den Abbruch.
///
/// C: `gyroDMAHandler` in src/main/drivers/accgyro/accgyro_mpu.c und
/// `spiInternalStopDMA`/`spiInternalAbortDMA` in
/// src/platform/STM32/bus_spi_ll.c.
#[cfg(not(feature = "v3"))]
#[interrupt]
fn DMA2_CHANNEL6() {
    let dma = SpiDma { m: HwMmio };
    match dma.on_rx_interrupt() {
        DmaEvent::Done => {
            let gpio = Gpio::new(HwMmio, PINS);
            let _ = gpio.write(GYRO_CS, true);
            DMA_DONE.fetch_add(1, Ordering::Relaxed);
            DATA_READY.store(true, Ordering::Release);
        }
        DmaEvent::Failed => {
            let gpio = Gpio::new(HwMmio, PINS);
            let _ = gpio.write(GYRO_CS, true);
            DMA_ERR.fetch_add(1, Ordering::Relaxed);
        }
        DmaEvent::Spurious => {}
    }
}

/// Füllt die Sendepuffer, prüft beide mit `dma_capable` und gibt EXTI
/// und DMA frei. Ab hier läuft SPI1 mit höchstens 24 MHz.
///
/// C: `gyroInitSensor` in src/main/sensors/gyro_init.c und
/// `mpuGyroStartDmaRead` in src/main/drivers/accgyro/accgyro_mpu.c.
#[cfg(not(feature = "v3"))]
fn start_dma(gpio: &Gpio<HwMmio>, bus: &mut GyroBus, kind: ImuKind) {
    let layout = kind.layout();
    let len = layout.len;
    // Sendepuffer: Startregister mit Lesebit, Rest Füllbyte
    // (BMI270/BMI423 0x00, sonst 0xFF).
    let fill = if matches!(kind, ImuKind::Bmi270 | ImuKind::Bmi423) {
        0x00
    } else {
        0xFF
    };
    free(|cs| {
        let mut bufs = DMA.borrow(cs).borrow_mut();
        for (i, slot) in bufs.tx.iter_mut().enumerate() {
            *slot = if i == 0 {
                layout.start_reg | 0x80
            } else {
                fill
            };
        }
    });
    let (tx, rx) = free(|cs| {
        let bufs = DMA.borrow(cs).borrow();
        (bufs.tx.as_ptr() as u32, bufs.rx.as_ptr() as u32)
    });
    if !dma_capable(tx, len as u16) || !dma_capable(rx, len as u16) {
        // Puffer lägen im CCM: keine Interrupts freigeben.
        return;
    }
    BURST_LEN.store(len as u32, Ordering::Relaxed);
    // Ab hier höchstens 24 MHz (C: `ICM426XX_MAX_SPI_CLK_HZ`).
    bus.cap_hz = kind.info().max_clock_hz;
    bus.set_max_clock(kind.info().max_clock_hz);
    (SpiDma { m: HwMmio }).init();
    enable_syscfg(&HwMmio);
    if gpio.configure(GYRO_INT, Mode::Input).is_err() {
        return;
    }
    let exti = Exti {
        regs: G4Exti(HwMmio),
    };
    if !config_exti(&exti, GYRO_INT, Edge::Rising) {
        return;
    }
    // SAFETY: Nur NVIC-Register; Puffer und Zustand stehen, bevor
    // die Interrupts freigegeben werden.
    unsafe {
        let mut nvic = Peripherals::steal().NVIC;
        nvic.set_priority(Interrupt::EXTI4, 0);
        NVIC::unmask(Interrupt::EXTI4);
        nvic.set_priority(Interrupt::DMA2_CHANNEL6, 0);
        NVIC::unmask(Interrupt::DMA2_CHANNEL6);
    }
    // Puffer sichtbar machen, bevor die EXTI-Leitung freigegeben wird.
    core::sync::atomic::fence(Ordering::SeqCst);
    exti.enable(GYRO_LINE);
    GYRO_OK.store(true, Ordering::Release);
}

/// Kennung des Datenspeichers an SPI3 lesen: nur Befehl `0x9F`
/// (RDID), drei Bytes. `None`, wenn die Übertragung fehlschlägt oder
/// kein Baustein antwortet (alle Bytes 0x00 oder 0xFF).
///
/// C: `FLASH_INSTRUCTION_RDID` in src/main/drivers/flash/flash.h.
#[cfg(not(feature = "v3"))]
fn read_flash_id(gpio: &Gpio<HwMmio>) -> Option<u32> {
    let mut spi = Spi::new(Spi3Regs);
    let _ = gpio.write(FLASH_CS, false);
    let mut frame = [0x9Fu8, 0, 0, 0];
    let ok = spi.transfer(&mut frame).is_ok();
    let _ = gpio.write(FLASH_CS, true);
    if !ok {
        return None;
    }
    let answer = &frame[1..];
    if answer.iter().all(|&b| b == 0x00) || answer.iter().all(|&b| b == 0xFF) {
        return None;
    }
    Some(u32::from_be_bytes([0, frame[1], frame[2], frame[3]]))
}

/// Eine Zeile über USB. `irq` ist die Zahl der Gyro-Interrupts seit
/// der letzten Zeile, `dma` und `err` laufen seit dem Start. `temp`
/// in 0,01 °C (`decode` liefert ganze °C, darum mal 100) oder `-`,
/// `flash` sechsstellig hex oder `none`.
#[cfg(not(feature = "v3"))]
#[allow(clippy::too_many_arguments)] // eine Zeile, viele Felder
fn report(
    serial: &mut impl Serial,
    name: &str,
    rate: u16,
    irq: u32,
    dma: u32,
    err: u32,
    latest: &Option<Frame>,
    flash: Option<u32>,
    clk: u32,
    up: u32,
) {
    let (gx, gy, gz, ax, ay, az, temp) = match latest {
        Some(frame) => (
            frame.gyro[0],
            frame.gyro[1],
            frame.gyro[2],
            frame.acc[0],
            frame.acc[1],
            frame.acc[2],
            frame.temp_c,
        ),
        None => (0, 0, 0, 0, 0, 0, None),
    };
    let mut line = Line::new(format_args!(
        "gyro={} rate={} irq={} dma={} err={} gx={} gy={} gz={} ax={} ay={} az={} temp=",
        name, rate, irq, dma, err, gx, gy, gz, ax, ay, az
    ));
    match temp {
        Some(t) => {
            let _ = write!(line, "{}", i32::from(t) * 100);
        }
        None => {
            let _ = line.write_str("-");
        }
    }
    let _ = line.write_str(" flash=");
    match flash {
        Some(id) => {
            let _ = write!(line, "{:06x}", id);
        }
        None => {
            let _ = line.write_str("none");
        }
    }
    let _ = write!(line, " clk={} up={}\r\n", clk, up);
    if serial.is_connected() {
        let _ = serial.write(line.bytes());
    }
}

/// Aufbau und Hauptschleife für das BETAFPVG473 (ohne `v3`).
#[cfg(not(feature = "v3"))]
fn run(gpio: &Gpio<HwMmio>, clocks: &clock::Clocks, mut serial: Option<UsbSerial>) -> ! {
    // APB1 und APB2 laufen nach `clock::init` ungeteilt.
    let bus_hz = clocks.sysclk_hz;

    // SPI1 für den Gyro: Takt an, Pins umschalten, Auswahl high.
    enable_spi1(&HwMmio);
    for pin in [GYRO_SCK, GYRO_SDI, GYRO_SDO] {
        let _ = gpio.configure(pin, Mode::Alternate { af: AF_SPI1 });
    }
    let _ = gpio.configure(GYRO_CS, Mode::Output { high: true });

    // SPI3 für den Datenspeicher.
    HwMmio.modify(RCC_APB1ENR1, 0, RCC_SPI3);
    let _ = HwMmio.read(RCC_APB1ENR1);
    HwMmio.modify(RCC_APB1RSTR1, 0, RCC_SPI3);
    let _ = HwMmio.read(RCC_APB1RSTR1);
    HwMmio.modify(RCC_APB1RSTR1, RCC_SPI3, 0);
    for pin in [FLASH_SCK, FLASH_SDI, FLASH_SDO] {
        let _ = gpio.configure(pin, Mode::Alternate { af: AF_SPI3 });
    }
    let _ = gpio.configure(FLASH_CS, Mode::Output { high: true });
    let mut spi3 = Spi::new(Spi3Regs);
    spi3.init();
    spi3.set_divisor(divisor(bus_hz, FLASH_MAX_HZ));

    // 100 ms nach dem Start warten, dann suchen und einrichten.
    let start = Stm32Clock.millis();
    while Stm32Clock.millis().wrapping_sub(start) < STARTUP_WAIT_MS {}
    let mut bus = GyroBus::new(gpio, bus_hz);
    let detected = detect(&mut bus, GyroDrivers::ICM426XX);
    let operational = detected.filter(|_| !bus.error).and_then(|kind| {
        init(&mut bus, kind, 0)
            .filter(|_| !bus.error)
            .map(|rate| (kind, rate))
    });
    if let Some((kind, _)) = operational {
        start_dma(gpio, &mut bus, kind);
    }

    let name = detected.map(|kind| kind.info().name).unwrap_or("none");
    let rate = operational.map(|(_, rate)| rate).unwrap_or(0);
    // Analogwandler 1: Akkuspannung, Strom, dazu Referenz und Temperatur.
    let mut adc = None;
    if let (Some(vbat), Some(curr)) = (channel(ADC_VBAT, 1), channel(ADC_CURR, 1)) {
        let _ = gpio.configure(ADC_VBAT, Mode::Analog);
        let _ = gpio.configure(ADC_CURR, Mode::Analog);
        let buffer = core::ptr::from_ref(&ADC_BUFFER).addr() as u32;
        adc = Adc::new(HwMmio, 1, ADC_DMA_CHANNEL, &[vbat, curr], buffer)
            .and_then(|mut adc| adc.start(&Stm32Clock).then_some(adc));
    }
    let cal = factory_calibration(&HwMmio);
    let mut internal = AdcInternal::new(Factory {
        vrefint: cal.vrefint,
        low: cal.temperature_30,
        high: cal.temperature_110,
        // C: `VREFINT_CAL_VREF` (stm32g4xx_ll_adc.h:342)
        cal_mv: 3000,
    });

    let mut last_report = Stm32Clock.millis();
    let mut last_irq = 0u32;
    let mut latest: Option<Frame> = None;
    loop {
        let now = Stm32Clock.millis();
        // Langsam: Gyro läuft; schnell: keiner gefunden.
        let period = if operational.is_some() { 1000 } else { 200 };
        let _ = gpio.write(LED, now % period < period / 2);

        if let Some((kind, _)) = operational {
            let mut frame_buf = [0u8; BUF_LEN];
            // Nur kopieren, wenn keine Übertragung läuft; der
            // kritische Abschnitt hält die Handler fern.
            let copied = free(|cs| {
                if !DATA_READY.load(Ordering::Acquire) {
                    return false;
                }
                if (SpiDma { m: HwMmio }).is_running() {
                    return false;
                }
                DATA_READY.store(false, Ordering::Relaxed);
                let bufs = DMA.borrow(cs).borrow();
                for (to, from) in frame_buf.iter_mut().zip(bufs.rx.iter()) {
                    *to = *from;
                }
                true
            });
            if copied {
                if let Some(frame) = kind.decode(&frame_buf) {
                    latest = Some(frame);
                }
            }
        }

        let Some(serial) = serial.as_mut() else {
            continue;
        };
        if serial.read() == Some(b'R') {
            boot::reset_to_bootloader();
        }
        if now.wrapping_sub(last_report) >= 1000 {
            last_report = now;
            let irq_total = IRQ_COUNT.load(Ordering::Relaxed);
            let irq = irq_total.wrapping_sub(last_irq);
            last_irq = irq_total;
            let flash = read_flash_id(gpio);
            report(
                serial,
                name,
                rate,
                irq,
                DMA_DONE.load(Ordering::Relaxed),
                DMA_ERR.load(Ordering::Relaxed),
                &latest,
                flash,
                clocks.sysclk_hz,
                now,
            );
            // Zweite Zeile: Rohwerte, Versorgung in mV, Temperatur in Grad.
            let line = match adc.as_mut() {
                Some(adc) => {
                    adc.supervise();
                    let (vref, temp) = adc.internal();
                    (0..8).for_each(|_| internal.update(vref, temp));
                    Line::new(format_args!(
                        "adc=ok vbat={} curr={} vref={} temp={} vdda={} grad={} ovr={}\r\n",
                        adc.value(0),
                        adc.value(1),
                        vref,
                        temp,
                        internal.vref_mv,
                        internal.core_c,
                        adc.overruns
                    ))
                }
                None => Line::new(format_args!("adc=fehler\r\n")),
            };
            if serial.is_connected() {
                let _ = serial.write(line.bytes());
            }
        }
    }
}

/// Hauptschleife für das BETAFPVG473_V3: nur USB und LED.
#[cfg(feature = "v3")]
fn run_v3(gpio: &Gpio<HwMmio>, mut serial: Option<UsbSerial>) -> ! {
    let mut last_report = Stm32Clock.millis();
    loop {
        let now = Stm32Clock.millis();
        let _ = gpio.write(LED, now % 1000 < 500);
        let Some(serial) = serial.as_mut() else {
            continue;
        };
        if serial.read() == Some(b'R') {
            boot::reset_to_bootloader();
        }
        if now.wrapping_sub(last_report) >= 1000 {
            last_report = now;
            let line = Line::new(format_args!("v3 up={}\r\n", now));
            if serial.is_connected() {
                let _ = serial.write(line.bytes());
            }
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    boot::reset_to_bootloader()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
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

#[cortex_m_rt::entry]
fn main() -> ! {
    persistent::init(&HwMmio);
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio, HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let serial = usb::init(&gpio, clocks.usb_ok, PRODUCT);
    #[cfg(not(feature = "v3"))]
    run(&gpio, &clocks, serial);
    #[cfg(feature = "v3")]
    run_v3(&gpio, serial);
}
