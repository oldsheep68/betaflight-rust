// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_bmi423.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

const BMI423_MAX_SPI_CLK_HZ: u32 = 10_000_000;
const BMI423_CHIP_ID: u8 = 0xAB;

// Lesen liefert zwei Leerbytes vor den Daten (C: `BMI423_READ_DUMMY_BYTES`),
// `read_regs` gibt sie mit zurück.
const BMI423_READ_DUMMY_BYTES: usize = 2;
const BMI423_REGISTER_READ_BYTES: usize = BMI423_READ_DUMMY_BYTES + 2;

// Register (C: `bmi423Register_e`)
const BMI423_REG_CHIP_ID: u8 = 0x00;
const BMI423_REG_FILTER_CONF: u8 = 0x25;
const BMI423_REG_ACC_CONF: u8 = 0x26;
const BMI423_REG_GYR_CONF: u8 = 0x27;
const BMI423_REG_IO_INT_CTRL: u8 = 0x33;
const BMI423_REG_INT_CONF: u8 = 0x34;
const BMI423_REG_INT_MAP_HW: u8 = 0x35;
const BMI423_REG_LEGACY_CONF: u8 = 0x7B;
const BMI423_REG_CMD: u8 = 0x7E;

// Konfigurationswerte (C: `bmi423ConfigValue_e`)
const BMI423_VAL_FILTER_CONF_ACC_IIR2: u16 = 0x0002; // second-order accelerometer IIR filter
const BMI423_VAL_FILTER_CONF_GYR_IIR2: u16 = 0x0200; // second-order gyroscope IIR filter
const BMI423_VAL_ACC_CONF: u16 = 0xE03B; // high-performance, 800Hz, 16g
const BMI423_VAL_GYR_CONF_BASE: u16 = 0xE04E; // high-performance, 6.4kHz, 2000dps
const BMI423_VAL_IO_INT_CTRL: u16 = 0x0005; // INT1 active-high, push-pull, output enabled
const BMI423_VAL_INT_CONF: u16 = 0x0003; // INT1 long-pulse mode (39us typical)
const BMI423_VAL_INT_MAP_HW: u16 = 0x0004; // gyroscope data-ready mapped to INT1
const BMI423_VAL_LEGACY_CONF: u16 = 0x0001; // use 16-bit accelerometer and gyroscope samples
const BMI423_VAL_CMD_SOFTRESET: u16 = 0xDEAF;

// Gyro-Bandbreite (C: `bmi423GyroBandwidth_e`)
const BMI423_GYR_BW_AUTO: u16 = 0;
const BMI423_GYR_BW_200HZ: u16 = 4;
const BMI423_GYR_BW_400HZ: u16 = 5;
const BMI423_GYR_BW_800HZ: u16 = 6;
const BMI423_GYR_BW_SHIFT: u32 = 7;

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:96 (`bmi423RegisterRead`)
///
/// Lesen misslingt hier nie, der Zweig dafür entfällt. Die Leerbytes vor den
/// Daten gibt `read_regs` mit zurück; C wertet `data[2] | data[3] << 8` aus.
fn bmi423_register_read(bus: &mut impl SensorBus, reg: u8) -> u16 {
    let mut data = [0u8; BMI423_REGISTER_READ_BYTES];
    bus.read_regs(reg, &mut data);
    let [_, _, lo, hi] = data;
    u16::from_le_bytes([lo, hi])
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:109 (`bmi423RegisterWrite`)
fn bmi423_register_write(bus: &mut impl SensorBus, reg: u8, value: u16, delay_ms: u32) {
    bus.write_regs(reg, &value.to_le_bytes());
    if delay_ms != 0 {
        bus.delay_ms(delay_ms);
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:124 (`bmi423EnableSPI`)
///
/// The device powers up in I2C mode. A CS rising edge followed by an initial
/// register read selects SPI; the first read result must be discarded.
fn bmi423_enable_spi(bus: &mut impl SensorBus) {
    bus.set_cs(false);
    bus.delay_ms(1);
    bus.set_cs(true);
    bus.delay_ms(2);
    let _ = bmi423_register_read(bus, BMI423_REG_CHIP_ID);
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:135 (`bmi423Detect`)
///
/// Lesen misslingt hier nie, der Zweig dafür entfällt. C vergleicht
/// `(uint8_t)chipId == BMI423_CHIP_ID`, also nur das niederwertige Byte.
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    bmi423_enable_spi(bus);

    let chip_id = bmi423_register_read(bus, BMI423_REG_CHIP_ID);
    (chip_id as u8 == BMI423_CHIP_ID).then_some(ImuKind::Bmi423)
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:148 (`bmi423GyroBandwidth`)
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell
/// (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt). Jeder andere Wert fällt wie in C
/// auf den `default`-Zweig, nicht auf den Zweig für 0.
fn bmi423_gyro_bandwidth(hardware_lpf: u8) -> u16 {
    match hardware_lpf {
        0 => BMI423_GYR_BW_200HZ,
        1 => BMI423_GYR_BW_400HZ,
        2 => BMI423_GYR_BW_800HZ,
        // Bandwidth is ignored when the gyroscope IIR filter is bypassed.
        3 => BMI423_GYR_BW_AUTO,
        _ => BMI423_GYR_BW_200HZ,
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:167 (`bmi423FilterConfig`)
///
/// `USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt; nur der experimentelle Filter (3)
/// umgeht den Gyro-IIR-Filter, jeder andere Wert behält ihn.
fn bmi423_filter_config(hardware_lpf: u8) -> u16 {
    let mut filter_config = BMI423_VAL_FILTER_CONF_ACC_IIR2 | BMI423_VAL_FILTER_CONF_GYR_IIR2;

    if hardware_lpf == 3 {
        // FILTER_CONF.gyr_filter_type = 0 bypasses the gyroscope IIR filter.
        filter_config &= !BMI423_VAL_FILTER_CONF_GYR_IIR2;
    }

    filter_config
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:183 (`bmi423Config`)
fn bmi423_config(bus: &mut impl SensorBus, hardware_lpf: u8) {
    bmi423_register_write(bus, BMI423_REG_CMD, BMI423_VAL_CMD_SOFTRESET, 2);
    bmi423_enable_spi(bus);

    // Betaflight consumes signed 16-bit samples, so select the sensor's legacy
    // representation before configuring the 16g/2000dps ranges.
    bmi423_register_write(bus, BMI423_REG_LEGACY_CONF, BMI423_VAL_LEGACY_CONF, 1);

    let filter_config = bmi423_filter_config(hardware_lpf);

    // FILTER_CONF settings are latched separately by the next write to each
    // sensor's configuration register (BMI423 datasheet section 5.6.3).
    bmi423_register_write(bus, BMI423_REG_FILTER_CONF, filter_config, 1);
    bmi423_register_write(bus, BMI423_REG_ACC_CONF, BMI423_VAL_ACC_CONF, 1);
    bmi423_register_write(bus, BMI423_REG_FILTER_CONF, filter_config, 1);
    bmi423_register_write(
        bus,
        BMI423_REG_GYR_CONF,
        BMI423_VAL_GYR_CONF_BASE | (bmi423_gyro_bandwidth(hardware_lpf) << BMI423_GYR_BW_SHIFT),
        55,
    );

    bmi423_register_write(bus, BMI423_REG_IO_INT_CTRL, BMI423_VAL_IO_INT_CTRL, 1);
    bmi423_register_write(bus, BMI423_REG_INT_CONF, BMI423_VAL_INT_CONF, 1);
    bmi423_register_write(bus, BMI423_REG_INT_MAP_HW, BMI423_VAL_INT_MAP_HW, 1);
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
/// C: src/main/drivers/accgyro/accgyro_spi_bmi423.c:378 (`bmi423SpiGyroInit`)
///
/// `bmi423IntExtiInit` (EXTI) entfällt: Das erledigt die Firmware. C setzt den
/// Takt erst nach der Einrichtung (`spiSetClkDivisor` am Ende). Gibt für
/// `Bmi423` immer `true` zurück, für jede andere Art `false` ohne Zugriff.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    if kind != ImuKind::Bmi423 {
        return false;
    }

    bmi423_config(bus, hardware_lpf);
    bus.set_max_clock(BMI423_MAX_SPI_CLK_HZ);

    true
}
