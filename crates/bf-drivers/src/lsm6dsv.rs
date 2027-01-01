// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

const LSM6DSV16X_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const LSM6DSV_RESET_TIMEOUT_MS: u32 = 20;
// failureMode() resets to the ROM bootloader, so a transient SPI error gets retried first
const LSM6DSV_INIT_ATTEMPTS: u32 = 3;

const LSM6DSV_WHO_AM_I: u8 = 0x0F;
const LSM6DSV16X_WHO_AM_I_CONST: u8 = 0x70;
const LSM6DSK320X_WHO_AM_I_CONST: u8 = 0x75;

const LSM6DSV_INT1_CTRL: u8 = 0x0D;
const LSM6DSV_INT1_CTRL_INT1_DRDY_G: u8 = 0x02;

const LSM6DSV_CTRL1: u8 = 0x10;
const LSM6DSV_CTRL1_OP_MODE_XL_MASK: u8 = 0x70;
const LSM6DSV_CTRL1_OP_MODE_XL_SHIFT: u32 = 4;
const LSM6DSV_CTRL1_OP_MODE_XL_HIGH_ACCURACY: u8 = 1;
const LSM6DSV_CTRL1_ODR_XL_MASK: u8 = 0x0F;
const LSM6DSV_CTRL1_ODR_XL_SHIFT: u32 = 0;
// Wert für HAODR_SEL[] = 01, das `lsm6dsvConfigure` einstellt
const LSM6DSV_CTRL1_ODR_XL_1000HZ: u8 = 9;

const LSM6DSV_CTRL2: u8 = 0x11;
const LSM6DSV_CTRL2_OP_MODE_G_MASK: u8 = 0x70;
const LSM6DSV_CTRL2_OP_MODE_G_SHIFT: u32 = 4;
const LSM6DSV_CTRL2_OP_MODE_G_HIGH_ACCURACY: u8 = 1;
const LSM6DSV_CTRL2_ODR_G_MASK: u8 = 0x0F;
const LSM6DSV_CTRL2_ODR_G_SHIFT: u32 = 0;
// Wert für HAODR_SEL[] = 01
const LSM6DSV_CTRL2_ODR_G_8000HZ: u8 = 12;

const LSM6DSV_CTRL3: u8 = 0x12;
const LSM6DSV_CTRL3_BDU: u8 = 0x40;
const LSM6DSV_CTRL3_IF_INC: u8 = 0x04;
const LSM6DSV_CTRL3_SW_RESET: u8 = 0x01;

const LSM6DSV_CTRL4: u8 = 0x13;
const LSM6DSV_CTRL4_DRDY_PULSED: u8 = 0x02;

const LSM6DSV_CTRL6: u8 = 0x15;
const LSM6DSV_CTRL6_LPF1_G_BW_MASK: u8 = 0x70;
const LSM6DSV_CTRL6_LPF1_G_BW_SHIFT: u32 = 4;
const LSM6DSV_CTRL6_FS_G_BW_288HZ: u8 = 0;
const LSM6DSV_CTRL6_FS_G_BW_215HZ: u8 = 1;
const LSM6DSV_CTRL6_FS_G_BW_157HZ: u8 = 2;
const LSM6DSV_CTRL6_FS_G_BW_455HZ: u8 = 3;
const LSM6DSV_CTRL6_FS_G_MASK: u8 = 0x0F;
const LSM6DSV_CTRL6_FS_G_SHIFT: u32 = 0;
const LSM6DSV_CTRL6_FS_G_2000DPS: u8 = 0x04;
const LSM6DSV_CTRL6_FS_G_4000DPS: u8 = 0x0C;

const LSM6DSV_CTRL7: u8 = 0x16;
const LSM6DSV_CTRL7_LPF1_G_EN: u8 = 0x01;

const LSM6DSV_CTRL8: u8 = 0x17;
const LSM6DSV_CTRL8_HP_LPF2_XL_BW_2_MASK: u8 = 0xE0;
const LSM6DSV_CTRL8_HP_LPF2_XL_BW_2_SHIFT: u32 = 5;
const LSM6DSV_CTRL8_VARIANT_BIT: u8 = 0x04;
const LSM6DSV_CTRL8_FS_XL_MASK: u8 = 0x03;
const LSM6DSV_CTRL8_FS_XL_SHIFT: u32 = 0;
const LSM6DSV_CTRL8_FS_XL_16G: u8 = 3;
// LSM6DSV32X FS_XL codes are shifted: 00=±4g 01=±8g 10=±16g 11=±32g (bit2 must stay 1)
const LSM6DSV32X_CTRL8_FS_XL_32G: u8 = LSM6DSV_CTRL8_FS_XL_16G;
const LSM6DSV_CTRL8_HP_LPF2_XL_BW_4: u8 = 0;

const LSM6DSV_CTRL9: u8 = 0x18;
const LSM6DSV_CTRL9_LPF2_XL_EN: u8 = 0x08;

const LSM6DSV_HAODR_CFG: u8 = 0x62;
const LSM6DSV_HAODR_CFG_HAODR_SEL_MASK: u8 = 0x03;
const LSM6DSV_HAODR_CFG_HAODR_SEL_SHIFT: u32 = 0;
const LSM6DSV_HAODR_MODE1: u8 = 1;

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:54 (LSM6DSV_ENCODE_BITS)
fn encode_bits(val: u8, mask: u8, shift: u32) -> u8 {
    val.wrapping_shl(shift) & mask
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1052 (lsm6dsvWriteRegVerified)
fn write_reg_verified(bus: &mut impl SensorBus, reg: u8, value: u8) -> bool {
    bus.write_reg(reg, value);
    bus.read_reg(reg) == value
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1058 (lsm6dsvReset)
fn reset(bus: &mut impl SensorBus, who_am_i: u8) -> bool {
    // An MCU-only reset may leave the IMU running. Power down both sensors before SW_RESET,
    // preserving the operating modes until both ODRs are zero (AN5763 sections 3.1 and 5.7).
    let ctrl1 = bus.read_reg(LSM6DSV_CTRL1) & !LSM6DSV_CTRL1_ODR_XL_MASK;
    let ctrl2 = bus.read_reg(LSM6DSV_CTRL2) & !LSM6DSV_CTRL2_ODR_G_MASK;
    // SW_RESET sets BDU back to 1. Clearing it first keeps a dropped SW_RESET write from
    // passing as a completed reset and leaving the previous firmware's CTRL8 in place.
    if !write_reg_verified(bus, LSM6DSV_CTRL1, ctrl1)
        || !write_reg_verified(bus, LSM6DSV_CTRL2, ctrl2)
        || !write_reg_verified(bus, LSM6DSV_CTRL3, LSM6DSV_CTRL3_IF_INC)
    {
        return false;
    }
    bus.delay_us(500);
    bus.write_reg(LSM6DSV_CTRL3, LSM6DSV_CTRL3_SW_RESET);

    // Retain the 320X reset settling time, then bound retries if SW_RESET never clears.
    bus.delay_ms(10);
    let mut elapsed_ms = 10;
    while elapsed_ms <= LSM6DSV_RESET_TIMEOUT_MS {
        let ctrl3 = bus.read_reg(LSM6DSV_CTRL3);
        if ctrl3 & (LSM6DSV_CTRL3_SW_RESET | LSM6DSV_CTRL3_BDU) == LSM6DSV_CTRL3_BDU {
            return bus.read_reg(LSM6DSV_WHO_AM_I) == who_am_i;
        }
        if elapsed_ms < LSM6DSV_RESET_TIMEOUT_MS {
            bus.delay_ms(1);
        }
        elapsed_ms += 1;
    }
    false
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:882 (lsm6dsv16xIs32x)
fn is_32x(bus: &mut impl SensorBus) -> bool {
    // LSM6DSV16X and LSM6DSV32X share WHO_AM_I 0x70. After reset, CTRL8 bit2 is
    // 0 on 16X and 1 on 32X. Only detection reads it; init uses the detected identity.
    bus.read_reg(LSM6DSV_CTRL8) & LSM6DSV_CTRL8_VARIANT_BIT != 0
}

/// LSM6DSV16X oder LSM6DSV32X. C: lsm6dsv16xSpiDetect
///
/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:889
/// `USE_ACCGYRO_LSM6DSV16X` und `USE_ACCGYRO_LSM6DSV32X` sind gesetzt,
/// darum meldet C beide Arten.
pub fn detect_dsv(bus: &mut impl SensorBus) -> Option<ImuKind> {
    let who_am_i = bus.read_reg(LSM6DSV_WHO_AM_I);
    if who_am_i != LSM6DSV16X_WHO_AM_I_CONST {
        return None;
    }

    // Restore reset values before distinguishing variants; an MCU-only reset
    // can leave register values written by the previous firmware in the IMU.
    if !reset(bus, who_am_i) {
        return None;
    }

    if is_32x(bus) {
        Some(ImuKind::Lsm6dsv32x)
    } else {
        Some(ImuKind::Lsm6dsv16x)
    }
}

/// C: lsm6dsk320xSpiDetect
///
/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:869
/// Im Gegensatz zu `detect_dsv` löst C hier keinen Neustart aus.
pub fn detect_dsk(bus: &mut impl SensorBus) -> Option<ImuKind> {
    let who_am_i = bus.read_reg(LSM6DSV_WHO_AM_I);
    if who_am_i != LSM6DSK320X_WHO_AM_I_CONST {
        return None;
    }
    Some(ImuKind::Lsm6dsk320x)
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1088 (lsm6dsvConfigure)
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell
/// (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt). In C ist der Filter ein
/// Feldindex ohne Prüfung; Werte über 3 gelten hier wie 0.
fn configure(bus: &mut impl SensorBus, who_am_i: u8, is32x: bool, hardware_lpf: u8) -> bool {
    // Set default LPF1 filter bandwidth to be as close as possible to MPU6000's 250Hz cutoff.
    let lpf1_bandwidth = match hardware_lpf {
        1 => LSM6DSV_CTRL6_FS_G_BW_157HZ,
        2 => LSM6DSV_CTRL6_FS_G_BW_215HZ,
        3 => LSM6DSV_CTRL6_FS_G_BW_455HZ,
        _ => LSM6DSV_CTRL6_FS_G_BW_288HZ,
    };

    if !reset(bus, who_am_i) {
        return false;
    }

    let accel_mode = encode_bits(
        LSM6DSV_CTRL1_OP_MODE_XL_HIGH_ACCURACY,
        LSM6DSV_CTRL1_OP_MODE_XL_MASK,
        LSM6DSV_CTRL1_OP_MODE_XL_SHIFT,
    );
    let gyro_mode = encode_bits(
        LSM6DSV_CTRL2_OP_MODE_G_HIGH_ACCURACY,
        LSM6DSV_CTRL2_OP_MODE_G_MASK,
        LSM6DSV_CTRL2_OP_MODE_G_SHIFT,
    );
    // 16X/320X: +/-16g. 32X: +/-32g, preserving its required CTRL8 bit 2.
    // LPF2 bandwidth is ODR/4 (250 Hz at the configured 1 kHz accelerometer ODR).
    let ctrl8 = (if is32x { LSM6DSV_CTRL8_VARIANT_BIT } else { 0 })
        | encode_bits(
            LSM6DSV_CTRL8_HP_LPF2_XL_BW_4,
            LSM6DSV_CTRL8_HP_LPF2_XL_BW_2_MASK,
            LSM6DSV_CTRL8_HP_LPF2_XL_BW_2_SHIFT,
        )
        | encode_bits(
            if is32x {
                LSM6DSV32X_CTRL8_FS_XL_32G
            } else {
                LSM6DSV_CTRL8_FS_XL_16G
            },
            LSM6DSV_CTRL8_FS_XL_MASK,
            LSM6DSV_CTRL8_FS_XL_SHIFT,
        );
    // 16X/320X: +/-2000 dps. 32X: +/-4000 dps.
    // 320X FS_G is only bits [2:0]; bit 3 must be 1 (DS15060 Table 64, reset value 0x08).
    let ctrl6 = (if who_am_i == LSM6DSK320X_WHO_AM_I_CONST {
        0x08
    } else {
        0
    }) | encode_bits(
        lpf1_bandwidth,
        LSM6DSV_CTRL6_LPF1_G_BW_MASK,
        LSM6DSV_CTRL6_LPF1_G_BW_SHIFT,
    ) | encode_bits(
        if is32x {
            LSM6DSV_CTRL6_FS_G_4000DPS
        } else {
            LSM6DSV_CTRL6_FS_G_2000DPS
        },
        LSM6DSV_CTRL6_FS_G_MASK,
        LSM6DSV_CTRL6_FS_G_SHIFT,
    );
    let config = [
        // Autoincrement block reads and hold each output word until both bytes are read.
        (LSM6DSV_CTRL3, LSM6DSV_CTRL3_IF_INC | LSM6DSV_CTRL3_BDU),
        // Configure HAODR mode on both sensors while both remain powered down.
        (
            LSM6DSV_HAODR_CFG,
            encode_bits(
                LSM6DSV_HAODR_MODE1,
                LSM6DSV_HAODR_CFG_HAODR_SEL_MASK,
                LSM6DSV_HAODR_CFG_HAODR_SEL_SHIFT,
            ),
        ),
        (LSM6DSV_CTRL1, accel_mode),
        (LSM6DSV_CTRL2, gyro_mode),
        (LSM6DSV_CTRL8, ctrl8),
        (LSM6DSV_CTRL9, LSM6DSV_CTRL9_LPF2_XL_EN),
        (LSM6DSV_CTRL6, ctrl6),
        (LSM6DSV_CTRL7, LSM6DSV_CTRL7_LPF1_G_EN),
        // Generate a pulse on INT1 for each new gyro sample without requiring a read to clear.
        (LSM6DSV_CTRL4, LSM6DSV_CTRL4_DRDY_PULSED),
        (LSM6DSV_INT1_CTRL, LSM6DSV_INT1_CTRL_INT1_DRDY_G),
    ];

    for (reg, value) in config {
        if !write_reg_verified(bus, reg, value) {
            return false;
        }
    }

    // Allow HAODR power-down to settle, then start the gyro before the accelerometer.
    // Retain OP_MODE bits when setting ODR, otherwise the rates become 7.68 kHz / 960 Hz.
    bus.delay_us(500);
    write_reg_verified(
        bus,
        LSM6DSV_CTRL2,
        gyro_mode
            | encode_bits(
                LSM6DSV_CTRL2_ODR_G_8000HZ,
                LSM6DSV_CTRL2_ODR_G_MASK,
                LSM6DSV_CTRL2_ODR_G_SHIFT,
            ),
    ) && write_reg_verified(
        bus,
        LSM6DSV_CTRL1,
        accel_mode
            | encode_bits(
                LSM6DSV_CTRL1_ODR_XL_1000HZ,
                LSM6DSV_CTRL1_ODR_XL_MASK,
                LSM6DSV_CTRL1_ODR_XL_SHIFT,
            ),
    )
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert, C bricht hier den Start ab.
///
/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1157 (lsm6dsvGyroInit)
/// `scale` und `mpuGyroInit` (Segmente, EXTI) erledigt die Firmware.
/// `who_am_i` wie in `lsm6dsv16xGyroInit` (auch für die 32X) bzw.
/// `lsm6dsk320xGyroInit`; `is32x` kommt aus dem Erkennungsergebnis.
/// Für eine fremde Art gibt es `false` ohne Buszugriff.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    let (who_am_i, is32x) = match kind {
        ImuKind::Lsm6dsv16x => (LSM6DSV16X_WHO_AM_I_CONST, false),
        ImuKind::Lsm6dsv32x => (LSM6DSV16X_WHO_AM_I_CONST, true),
        ImuKind::Lsm6dsk320x => (LSM6DSK320X_WHO_AM_I_CONST, false),
        _ => return false,
    };

    bus.set_max_clock(LSM6DSV16X_MAX_SPI_CLK_HZ);

    let mut configured = false;
    let mut attempt = 0;
    while attempt < LSM6DSV_INIT_ATTEMPTS && !configured {
        configured = configure(bus, who_am_i, is32x, hardware_lpf);
        attempt += 1;
    }
    configured
}
