// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/gyrodev.c und src/main/pg/bus_spi.c

//! Gyro-Anschluss aus der Konfiguration bestimmen (T-625).
//!
//! Bustyp, SPI-Nummer, CS- und EXTI-Pin stehen in Gruppe 540
//! (`gyroDeviceConfig`), die SPI-Pins in Gruppe 520 (`spiPinConfig`).
//! Nur SPI1 mit AF 5 wird unterstützt. Jeder Pin muss `Gpio::check`
//! bestehen, sonst wird kein fremder Pin angesteuert.

use bf_config::pg::{find, Config};
use bf_hal_stm32::gpio::Pin;
use bf_sensors::gyro_config::GyroDeviceConfig;

use crate::hal::Gpio;

/// Bustyp `BUS_TYPE_SPI`.
///
/// C: `BUS_TYPE_SPI` in `src/main/drivers/bus.h:34`.
pub const BUS_TYPE_SPI: u8 = 2;

/// SPI-Nummer von SPI1.
///
/// C: `SPI_DEV_TO_CFG` in `src/main/pg/gyrodev.c:223` (Gerät 0 wird
/// zu Nummer 1).
pub const SPI1: u8 = 1;

/// Alternate Function von SPI1.
///
/// C: `spi->af` in `src/platform/STM32/bus_spi_stdperiph.c:99-101`.
pub const AF_SPI1: u8 = 5;

/// PGN der Gruppe `gyroDeviceConfig`.
///
/// C: `PG_GYRO_DEVICE_CONFIG` in `src/main/pg/gyrodev.c:244`.
pub const PGN_GYRO_DEVICE_CONFIG: u16 = 540;

/// PGN der Gruppe `spiPinConfig`.
///
/// C: `PG_SPI_PIN_CONFIG` in `src/main/pg/bus_spi.c:120`.
pub const PGN_SPI_PIN_CONFIG: u16 = 520;

/// Gyro-Anschluss: SPI-Nummer, SPI-Pins, CS- und EXTI-Pin und AF.
///
/// C: `gyroDeviceConfig_t` (`src/main/pg/gyrodev.h:32`) und
/// `spiPinConfig_t` (`src/main/pg/bus_spi.h:29`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GyroWiring {
    pub spi: u8,
    pub sck: Pin,
    pub sdi: Pin,
    pub sdo: Pin,
    pub cs: Pin,
    pub exti: Option<Pin>,
    pub af: u8,
}

/// Fehler beim Bestimmen des Gyro-Anschlusses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WiringError {
    /// Kein Gyro: Bustyp 0 oder CS fehlt.
    NoGyro,
    /// Bustyp oder SPI-Nummer nicht unterstützt.
    UnsupportedBus,
    /// Ein Pin fehlt (Tag 0, wo ein Pin nötig ist).
    MissingPin,
    /// Ein Pin besteht `Gpio::check` nicht.
    PinNotAllowed,
}

/// Pin aus einem Tag: `0` = keiner, sonst `((Port + 1) << 4) | Nummer`.
///
/// C: `IO_TAG` in `src/main/drivers/io.h`.
pub fn tag_to_pin(tag: u8) -> Option<Pin> {
    let high = tag >> 4;
    if high == 0 {
        return None;
    }
    Some(Pin {
        port: high - 1,
        num: tag & 0x0f,
    })
}

/// Prüft einen Pin über `Gpio::check`; jeder Fehler wird
/// `PinNotAllowed`.
fn check_pin(gpio: &Gpio, pin: Pin) -> Result<(), WiringError> {
    if gpio.check(pin).is_ok() {
        Ok(())
    } else {
        Err(WiringError::PinNotAllowed)
    }
}

/// Gyro-Anschluss aus der Konfiguration bestimmen.
///
/// C: `gyroDeviceConfig` (`src/main/pg/gyrodev.c`) und
/// `spiPinConfig` (`src/main/pg/bus_spi.c`).
pub fn gyro_wiring(cfg: &Config, gpio: &Gpio) -> Result<GyroWiring, WiringError> {
    let Some(gyro_idx) = find(PGN_GYRO_DEVICE_CONFIG) else {
        return Err(WiringError::NoGyro);
    };
    let Some(dev) = GyroDeviceConfig::from_bytes(cfg.bytes(gyro_idx)) else {
        return Err(WiringError::NoGyro);
    };
    if dev.bus_type == 0 {
        return Err(WiringError::NoGyro);
    }
    if dev.bus_type != BUS_TYPE_SPI {
        return Err(WiringError::UnsupportedBus);
    }
    if dev.csn_tag == 0 {
        return Err(WiringError::NoGyro);
    }
    if dev.spi_bus != SPI1 {
        return Err(WiringError::UnsupportedBus);
    }
    let Some(spi_idx) = find(PGN_SPI_PIN_CONFIG) else {
        return Err(WiringError::MissingPin);
    };
    // SPI1 ist Eintrag 0 der Gruppe (5 Byte je SPI: SCK, SDI, SDO,
    // zwei DMA-Angaben).
    let entry = cfg.bytes(spi_idx).get(..5).ok_or(WiringError::MissingPin)?;
    let sck_tag = *entry.first().ok_or(WiringError::MissingPin)?;
    let sdi_tag = *entry.get(1).ok_or(WiringError::MissingPin)?;
    let sdo_tag = *entry.get(2).ok_or(WiringError::MissingPin)?;
    if sck_tag == 0 || sdi_tag == 0 || sdo_tag == 0 {
        return Err(WiringError::MissingPin);
    }
    let Some(sck) = tag_to_pin(sck_tag) else {
        return Err(WiringError::MissingPin);
    };
    let Some(sdi) = tag_to_pin(sdi_tag) else {
        return Err(WiringError::MissingPin);
    };
    let Some(sdo) = tag_to_pin(sdo_tag) else {
        return Err(WiringError::MissingPin);
    };
    let Some(cs) = tag_to_pin(dev.csn_tag) else {
        return Err(WiringError::MissingPin);
    };
    let exti = if dev.exti_tag == 0 {
        None
    } else {
        let Some(pin) = tag_to_pin(dev.exti_tag) else {
            return Err(WiringError::MissingPin);
        };
        Some(pin)
    };
    check_pin(gpio, sck)?;
    check_pin(gpio, sdi)?;
    check_pin(gpio, sdo)?;
    check_pin(gpio, cs)?;
    if let Some(pin) = exti {
        check_pin(gpio, pin)?;
    }
    Ok(GyroWiring {
        spi: dev.spi_bus,
        sck,
        sdi,
        sdo,
        cs,
        exti,
        af: AF_SPI1,
    })
}
