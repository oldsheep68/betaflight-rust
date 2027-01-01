// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/barometer.c (Erkennung und Ablauf) und src/main/pg/bus_i2c.c

//! Barometer: Anschluss aus der Konfiguration, Erkennung und Messablauf ohne Hardwarezugriff.
//! Höhe und Kalibrierung folgen mit der Portierung von `sensors/barometer.c`.

use bf_config::pg::{find, Config};
use bf_drivers::baro::bmp280::Bmp280;
use bf_drivers::baro::dps310::Dps310;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::DeviceBus;
use bf_hal_stm32::gpio::Pin;

use crate::flash::{spi_wiring, SpiWiring};
use crate::gyro_wiring::tag_to_pin;
use crate::hal::Gpio;

pub(crate) const PGN_BAROMETER_CONFIG: u16 = 38;
const PGN_I2C_CONFIG: u16 = 518;
const BUS_TYPE_I2C: u8 = 1;
pub(crate) const BUS_TYPE_SPI: u8 = 2;

/// `baroSensor_e`
const BARO_DEFAULT: u8 = 0;
const BARO_BMP280: u8 = 4;
const BARO_DPS310: u8 = 8;
const BARO_SPA06_003: u8 = 14;

/// C: `TASK_BARO_RATE_HZ`
const TASK_BARO_RATE_HZ: u32 = 40;

/// I2C1 mit Pins und Takt, dazu die Adresse des Barometers (0 = Standard des Treibers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BaroWiring {
    pub scl: Pin,
    pub sda: Pin,
    pub pull_up: bool,
    pub clock_khz: u16,
    pub address: u8,
    /// `baro_hardware`
    pub hardware: u8,
}

/// `None`: kein Barometer eingestellt, anderer Bus als I2C1 oder ein Pin, der nicht dafür freigegeben ist.
///
/// C: src/main/sensors/barometer.c:192, Pins src/platform/STM32/bus_i2c_stm32f4xx.c:50
pub fn baro_wiring(cfg: &Config, gpio: &Gpio) -> Option<BaroWiring> {
    let &[bus, _, _, device, address, hardware, ..] = cfg.bytes(find(PGN_BAROMETER_CONFIG)?) else {
        return None;
    };
    if bus != BUS_TYPE_I2C || device != 1 {
        return None;
    }
    let &[scl, sda, pull_up, _, khz_lo, khz_hi, ..] = cfg.bytes(find(PGN_I2C_CONFIG)?) else {
        return None;
    };
    let (scl, sda) = (tag_to_pin(scl)?, tag_to_pin(sda)?);
    let port_b = |pin: Pin, numbers: [u8; 2]| pin.port == 1 && numbers.contains(&pin.num);
    let clock_khz = u16::from_le_bytes([khz_lo, khz_hi]);
    (port_b(scl, [6, 8])
        && port_b(sda, [7, 9])
        && gpio.check(scl).is_ok()
        && gpio.check(sda).is_ok()
        && (100..=1300).contains(&clock_khz))
    .then_some(BaroWiring {
        scl,
        sda,
        pull_up: pull_up != 0,
        clock_khz,
        address,
        hardware,
    })
}

/// Barometer an SPI2 oder SPI3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiBaro {
    pub spi: SpiWiring,
    pub cs: Pin,
    /// `baro_hardware`
    pub hardware: u8,
}

/// `None`: kein Barometer an SPI eingestellt oder der Bus ist nicht brauchbar, siehe [`spi_wiring`].
///
/// C: src/main/sensors/barometer.c:192
pub fn spi_baro(cfg: &Config, gpio: &Gpio) -> Option<SpiBaro> {
    let &[bus_type, bus, _, _, _, hardware, ..] = cfg.bytes(find(PGN_BAROMETER_CONFIG)?) else {
        return None;
    };
    if bus_type != BUS_TYPE_SPI {
        return None;
    }
    let spi = spi_wiring(cfg, gpio, bus)?;
    Some(SpiBaro {
        spi,
        cs: spi.baro_cs?,
        hardware,
    })
}

/// Die Bausteine, die die Boards mit STM32F405 bisher brauchen.
pub enum Baro {
    Dps310(Dps310),
    Bmp280(Bmp280),
}

macro_rules! each {
    ($self:expr, $d:ident => $call:expr) => {
        match $self {
            Baro::Dps310($d) => $call,
            Baro::Bmp280($d) => $call,
        }
    };
}

impl Baro {
    /// Sucht ab dem eingestellten Baustein in der Reihenfolge von C.
    ///
    /// C: src/main/sensors/barometer.c:230
    pub fn detect<B: DeviceBus>(bus: &mut B, hardware: u8) -> Option<Self> {
        let from_dps310 = matches!(hardware, BARO_DEFAULT | BARO_DPS310 | BARO_SPA06_003);
        if from_dps310 {
            if let Some(d) = Dps310::detect(bus) {
                return Some(Self::Dps310(d));
            }
        }
        if from_dps310 || hardware == BARO_BMP280 {
            return Bmp280::detect(bus).map(Self::Bmp280);
        }
        None
    }

    pub fn name(&self) -> &'static str {
        match self {
            Baro::Dps310(d) if d.is_spl07_003() => "SPA06_003",
            Baro::Dps310(_) => "DPS310",
            Baro::Bmp280(_) => "BMP280",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    TemperatureStart,
    TemperatureRead,
    TemperatureSample,
    PressureStart,
    PressureRead,
    PressureSample,
}

/// Messablauf. `step` in der Hauptschleife aufrufen; er wartet nie.
pub struct BaroTask {
    baro: Baro,
    state: State,
    due_us: u32,
    cycle_start_us: u32,
    /// Druck in Pa
    pub pressure: i32,
    /// Temperatur in 0,01 °C
    pub temperature: i32,
    pub samples: u32,
}

impl BaroTask {
    pub fn new(baro: Baro, now_us: u32) -> Self {
        Self {
            baro,
            state: State::PressureStart,
            due_us: now_us,
            cycle_start_us: now_us,
            pressure: 0,
            temperature: 0,
            samples: 0,
        }
    }

    pub fn name(&self) -> &'static str {
        self.baro.name()
    }

    /// `true`: neuer Messwert.
    ///
    /// C: src/main/sensors/barometer.c:445
    pub fn step<B: DeviceBus>(&mut self, bus: &mut B, now_us: u32) -> bool {
        if (now_us.wrapping_sub(self.due_us) as i32) < 0 {
            return false;
        }
        let mut sleep_us = 1000;
        let mut new_sample = false;
        if !bus.busy(&mut false) {
            match self.state {
                State::TemperatureStart => {
                    self.cycle_start_us = now_us;
                    each!(&mut self.baro, d => d.start_ut(bus));
                    self.state = State::TemperatureRead;
                    sleep_us = each!(&self.baro, d => d.ut_delay());
                }
                State::TemperatureRead => {
                    if each!(&mut self.baro, d => d.read_ut(bus)) {
                        self.state = State::TemperatureSample;
                    }
                }
                State::TemperatureSample => {
                    if each!(&mut self.baro, d => d.get_ut(bus)) {
                        self.state = State::PressureStart;
                    }
                }
                State::PressureStart => {
                    each!(&mut self.baro, d => d.start_up(bus));
                    self.state = State::PressureRead;
                    sleep_us = each!(&self.baro, d => d.up_delay());
                }
                State::PressureRead => {
                    if each!(&mut self.baro, d => d.read_up(bus)) {
                        self.state = State::PressureSample;
                    }
                }
                State::PressureSample => {
                    if each!(&mut self.baro, d => d.get_up(bus)) {
                        let (p, t) = (&mut self.pressure, &mut self.temperature);
                        each!(&mut self.baro, d => d.calculate(p, t));
                        self.samples = self.samples.wrapping_add(1);
                        new_sample = true;
                        if each!(&self.baro, d => d.combined_read()) {
                            self.state = State::PressureStart;
                        } else {
                            self.state = State::TemperatureStart;
                            let elapsed = now_us.wrapping_sub(self.cycle_start_us);
                            let target = 1_000_000 / TASK_BARO_RATE_HZ;
                            if elapsed < target {
                                sleep_us = target - elapsed;
                            }
                        }
                    }
                }
            }
        }
        self.due_us = now_us.wrapping_add(sleep_us);
        new_sample
    }
}
