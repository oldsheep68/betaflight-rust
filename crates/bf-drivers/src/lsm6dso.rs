// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

// 10 MHz max SPI frequency
const LSM6DSO_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const LSM6DSO_CHIP_ID: u8 = 0x6C;

// Typical gyro ODR for ODR_G = 1010, and the step size of INTERNAL_FREQ_FINE, as specified in the LSM6DSO datasheet
const LSM6DSO_GYRO_ODR_TYPICAL_HZ: f32 = 6667.0;
const LSM6DSO_FREQ_FINE_STEP: f32 = 0.0015;

// Register (C: `lsm6dsoRegister_e`, accgyro_spi_lsm6dso.h:27)
const LSM6DSO_REG_COUNTER_BDR_REG1: u8 = 0x0B;
const LSM6DSO_REG_INT1_CTRL: u8 = 0x0D;
const LSM6DSO_REG_INT2_CTRL: u8 = 0x0E;
const LSM6DSO_REG_WHO_AM_I: u8 = 0x0F;
const LSM6DSO_REG_CTRL1_XL: u8 = 0x10;
const LSM6DSO_REG_CTRL2_G: u8 = 0x11;
const LSM6DSO_REG_CTRL3_C: u8 = 0x12;
const LSM6DSO_REG_CTRL4_C: u8 = 0x13;
const LSM6DSO_REG_CTRL6_C: u8 = 0x15;
const LSM6DSO_REG_CTRL9_XL: u8 = 0x18;
const LSM6DSO_REG_INTERNAL_FREQ_FINE: u8 = 0x63;

// Konfigurationswerte (C: `lsm6dsoConfigValues_e`)
const LSM6DSO_VAL_COUNTER_BDR_REG1_DATAREADY_PULSED: u8 = 1 << 7; // (bit 7) data-ready pulsed mode (75us pulses) instead of latched
const LSM6DSO_VAL_INT1_CTRL: u8 = 0x02; // enable gyro data ready interrupt pin 1
const LSM6DSO_VAL_INT2_CTRL: u8 = 0x00; // disable interrupt pin 2
const LSM6DSO_VAL_CTRL1_XL_ODR833: u8 = 0x07; // accelerometer 833hz output data rate (gyro/8)
const LSM6DSO_VAL_CTRL1_XL_16G: u8 = 0x01; // accelerometer 16G scale
const LSM6DSO_VAL_CTRL1_XL_LPF1: u8 = 0x00; // accelerometer output from LPF1
const LSM6DSO_VAL_CTRL2_G_ODR6664: u8 = 0x0A; // gyro 6664hz output data rate
const LSM6DSO_VAL_CTRL2_G_2000DPS: u8 = 0x03; // gyro 2000dps scale
const LSM6DSO_VAL_CTRL3_C_BDU: u8 = 1 << 6; // (bit 6) output registers are not updated until MSB and LSB have been read
const LSM6DSO_VAL_CTRL3_C_H_LACTIVE: u8 = 0; // (bit 5) interrupt pins active high
const LSM6DSO_VAL_CTRL3_C_PP_OD: u8 = 0; // (bit 4) interrupt pins push/pull
const LSM6DSO_VAL_CTRL3_C_SIM: u8 = 0; // (bit 3) SPI 4-wire interface mode
const LSM6DSO_VAL_CTRL3_C_IF_INC: u8 = 1 << 2; // (bit 2) auto-increment address for burst reads
const LSM6DSO_VAL_CTRL4_C_I2C_DISABLE: u8 = 1 << 2; // (bit 2) disable I2C interface
const LSM6DSO_VAL_CTRL4_C_LPF1_SEL_G: u8 = 1 << 1; // (bit 1) enable gyro LPF1
const LSM6DSO_VAL_CTRL6_C_XL_HM_MODE: u8 = 0; // (bit 4) enable accelerometer high performance mode
const LSM6DSO_VAL_CTRL6_C_FTYPE_335HZ: u8 = 0x00; // (bits 2:0) gyro LPF1 cutoff 335.5hz
const LSM6DSO_VAL_CTRL9_XL_I3C_DISABLE: u8 = 1 << 1; // (bit 1) disable I3C interface

// Bitmasken (C: `lsm6dsoConfigMasks_e`)
const LSM6DSO_MASK_COUNTER_BDR_REG1_DATAREADY_PULSED: u8 = 1 << 7; // 0b10000000
const LSM6DSO_MASK_CTRL3_C: u8 = 0x7C; // 0b01111100
const LSM6DSO_MASK_CTRL3_C_RESET: u8 = 1 << 0; // 0b00000001
const LSM6DSO_MASK_CTRL4_C: u8 = 0x06; // 0b00000110
const LSM6DSO_MASK_CTRL6_C: u8 = 0x17; // 0b00010111
const LSM6DSO_MASK_CTRL9_XL: u8 = 0x02; // 0b00000010

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:90 (`lsm6dsoDetect`)
///
/// Lesen misslingt hier nie, der Zweig dafür entfällt.
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    (bus.read_reg(LSM6DSO_REG_WHO_AM_I) == LSM6DSO_CHIP_ID).then_some(ImuKind::Lsm6dso)
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:103 (`lsm6dsoWriteRegister`)
fn lsm6dso_write_register(bus: &mut impl SensorBus, reg: u8, value: u8, delay_ms: u32) {
    bus.write_reg(reg, value);
    if delay_ms != 0 {
        bus.delay_ms(delay_ms);
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:111 (`lsm6dsoWriteRegisterBits`)
///
/// Lesen misslingt hier nie, der Zweig dafür entfällt.
fn lsm6dso_write_register_bits(
    bus: &mut impl SensorBus,
    reg: u8,
    mask: u8,
    value: u8,
    delay_ms: u32,
) {
    let old_value = bus.read_reg(reg);
    bus.delay_us(2);
    let new_value = (old_value & !mask) | value;
    lsm6dso_write_register(bus, reg, new_value, delay_ms);
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:121 (`lsm6dsoConfig`)
fn lsm6dso_config(bus: &mut impl SensorBus) {
    // Reset the device (wait 100ms before continuing config)
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_CTRL3_C,
        LSM6DSO_MASK_CTRL3_C_RESET,
        1 << 0,
        100,
    );

    // Use pulsed data-ready so INT1 produces a rising edge for every sample, regardless of when the output registers are read
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_COUNTER_BDR_REG1,
        LSM6DSO_MASK_COUNTER_BDR_REG1_DATAREADY_PULSED,
        LSM6DSO_VAL_COUNTER_BDR_REG1_DATAREADY_PULSED,
        1,
    );

    // Configure interrupt pin 1 for gyro data ready only
    lsm6dso_write_register(bus, LSM6DSO_REG_INT1_CTRL, LSM6DSO_VAL_INT1_CTRL, 1);

    // Disable interrupt pin 2
    lsm6dso_write_register(bus, LSM6DSO_REG_INT2_CTRL, LSM6DSO_VAL_INT2_CTRL, 1);

    // Configure the accelerometer
    // 833hz ODR, 16G scale, use LPF1 output
    lsm6dso_write_register(
        bus,
        LSM6DSO_REG_CTRL1_XL,
        (LSM6DSO_VAL_CTRL1_XL_ODR833 << 4)
            | (LSM6DSO_VAL_CTRL1_XL_16G << 2)
            | (LSM6DSO_VAL_CTRL1_XL_LPF1 << 1),
        1,
    );

    // Configure the gyro
    // 6664hz ODR, 2000dps scale
    lsm6dso_write_register(
        bus,
        LSM6DSO_REG_CTRL2_G,
        (LSM6DSO_VAL_CTRL2_G_ODR6664 << 4) | (LSM6DSO_VAL_CTRL2_G_2000DPS << 2),
        1,
    );

    // Configure control register 3
    // latch LSB/MSB during reads; set interrupt pins active high; set interrupt pins push/pull; set 4-wire SPI; enable auto-increment burst reads
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_CTRL3_C,
        LSM6DSO_MASK_CTRL3_C,
        LSM6DSO_VAL_CTRL3_C_BDU
            | LSM6DSO_VAL_CTRL3_C_H_LACTIVE
            | LSM6DSO_VAL_CTRL3_C_PP_OD
            | LSM6DSO_VAL_CTRL3_C_SIM
            | LSM6DSO_VAL_CTRL3_C_IF_INC,
        1,
    );

    // Configure control register 4
    // disable I2C interface; enable gyro LPF1
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_CTRL4_C,
        LSM6DSO_MASK_CTRL4_C,
        LSM6DSO_VAL_CTRL4_C_I2C_DISABLE | LSM6DSO_VAL_CTRL4_C_LPF1_SEL_G,
        1,
    );

    // Configure control register 6
    // enable accelerometer high performance mode; set gyro LPF1 cutoff to 335.5hz
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_CTRL6_C,
        LSM6DSO_MASK_CTRL6_C,
        LSM6DSO_VAL_CTRL6_C_XL_HM_MODE | LSM6DSO_VAL_CTRL6_C_FTYPE_335HZ,
        1,
    );

    // Configure control register 9
    // disable I3C interface
    lsm6dso_write_register_bits(
        bus,
        LSM6DSO_REG_CTRL9_XL,
        LSM6DSO_MASK_CTRL9_XL,
        LSM6DSO_VAL_CTRL9_XL_I3C_DISABLE,
        1,
    );
}

/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:176 (`lsm6dsoSetSampleRate`)
///
/// Rückgabe ist die wirkliche Abtastrate in Hz. Lesen misslingt hier nie,
/// der Zweig dafür entfällt.
fn lsm6dso_set_sample_rate(bus: &mut impl SensorBus) -> u16 {
    // The effective ODR of each part deviates from the typical value, the deviation is reported by INTERNAL_FREQ_FINE.
    // The scheduler locks to the actual EXTI rate, so the looptime used by the filters and PID must match it too.
    let freq_fine = bus.read_reg(LSM6DSO_REG_INTERNAL_FREQ_FINE);
    // C: `lrintf(LSM6DSO_GYRO_ODR_TYPICAL_HZ * (1.0f + LSM6DSO_FREQ_FINE_STEP * (int8_t)freqFine))`,
    // das Ergebnis wird in C in `uint16_t gyroSampleRateHz` gespeichert.
    libm::rintf(
        LSM6DSO_GYRO_ODR_TYPICAL_HZ
            * (1.0f32 + LSM6DSO_FREQ_FINE_STEP * f32::from(freq_fine as i8)),
    ) as i32 as u16
}

/// Gyro und Beschleunigungssensor einrichten; Rückgabe ist die wirkliche Abtastrate in Hz.
/// C: src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:186 (`lsm6dsoSpiGyroInit`)
///
/// `lsm6dsoIntExtiInit` (EXTI) entfällt: Das erledigt die Firmware.
/// Der Filter ist fest eingestellt, darum gibt es keinen Parameter dafür.
pub fn init(bus: &mut impl SensorBus) -> u16 {
    lsm6dso_config(bus);

    let rate_hz = lsm6dso_set_sample_rate(bus);

    bus.set_max_clock(LSM6DSO_MAX_SPI_CLK_HZ);

    rate_hz
}
