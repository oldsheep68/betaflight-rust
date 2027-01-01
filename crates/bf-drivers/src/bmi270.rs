// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_bmi270.c

use bf_hal_api::bus::SensorBus;

use crate::bmi270_config::BMI270_CONFIG;

const BMI270_CHIP_ID: u8 = 0x24;
const BMI270_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const BMI270_REG_CHIP_ID: u8 = 0x00;
const BMI270_REG_ACC_CONF: u8 = 0x40;
const BMI270_REG_ACC_RANGE: u8 = 0x41;
const BMI270_REG_GYRO_CONF: u8 = 0x42;
const BMI270_REG_GYRO_RANGE: u8 = 0x43;
const BMI270_REG_INT1_IO_CTRL: u8 = 0x53;
const BMI270_REG_INT_MAP_DATA: u8 = 0x58;
const BMI270_REG_INIT_CTRL: u8 = 0x59;
const BMI270_REG_INIT_DATA: u8 = 0x5E;
const BMI270_REG_PWR_CONF: u8 = 0x7C;
const BMI270_REG_PWR_CTRL: u8 = 0x7D;
const BMI270_REG_CMD: u8 = 0x7E;

const BMI270_VAL_CMD_SOFTRESET: u8 = 0xB6;
const BMI270_VAL_PWR_CTRL: u8 = 0x0E; // enable gyro, acc and temp sensors
const BMI270_VAL_PWR_CONF: u8 = 0x02; // disable advanced power save, enable FIFO self-wake
const BMI270_VAL_ACC_CONF_ODR800: u8 = 0x0B; // set acc sample rate to 800hz
const BMI270_VAL_ACC_CONF_BWP: u8 = 0x01; // set acc filter in osr2 mode (only in high performance mode)
const BMI270_VAL_ACC_CONF_HP: u8 = 0x01; // set acc in high performance mode
const BMI270_VAL_ACC_RANGE_16G: u8 = 0x03; // set acc to 16G full scale
const BMI270_VAL_GYRO_CONF_ODR3200: u8 = 0x0D; // set gyro sample rate to 3200hz
const BMI270_VAL_GYRO_CONF_BWP_OSR4: u8 = 0x00; // set gyro filter in OSR4 mode
const BMI270_VAL_GYRO_CONF_BWP_OSR2: u8 = 0x01; // set gyro filter in OSR2 mode
const BMI270_VAL_GYRO_CONF_BWP_NORM: u8 = 0x02; // set gyro filter in normal mode
const BMI270_VAL_GYRO_CONF_NOISE_PERF: u8 = 0x01; // set gyro in high performance noise mode
const BMI270_VAL_GYRO_CONF_FILTER_PERF: u8 = 0x01; // set gyro in high performance filter mode
const BMI270_VAL_GYRO_RANGE_2000DPS: u8 = 0x08; // set gyro to 2000dps full scale
const BMI270_VAL_INT_MAP_DATA_DRDY_INT1: u8 = 0x04; // enable the data ready interrupt pin 1
const BMI270_VAL_INT1_IO_CTRL_PINMODE: u8 = 0x0A; // active high, push-pull, output enabled, input disabled

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:159
///
/// BMI270 register reads are 16 bits with the first byte a "dummy" value 0
/// that must be ignored. The result is in the second byte.
fn register_read(bus: &mut impl SensorBus, register_id: u8) -> u8 {
    let mut data = [0u8; 2];
    bus.read_regs(register_id, &mut data);
    data[1]
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:170
fn register_write(bus: &mut impl SensorBus, register_id: u8, value: u8, delay_ms: u32) {
    bus.write_reg(register_id, value);
    if delay_ms != 0 {
        bus.delay_ms(delay_ms);
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:180
///
/// Toggle the CS to switch the device into SPI mode.
/// Device switches initializes as I2C and switches to SPI on a low to high CS transition.
fn enable_spi(bus: &mut impl SensorBus) {
    bus.set_cs(false);
    bus.delay_ms(1);
    bus.set_cs(true);
    bus.delay_ms(10);
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:199
fn upload_config(bus: &mut impl SensorBus) {
    register_write(bus, BMI270_REG_PWR_CONF, 0, 1);
    register_write(bus, BMI270_REG_INIT_CTRL, 0, 1);

    // Transfer the config file
    bus.write_regs(BMI270_REG_INIT_DATA, &BMI270_CONFIG);

    bus.delay_ms(10);
    register_write(bus, BMI270_REG_INIT_CTRL, 1, 1);
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:211
fn get_bmi_osr_mode(hardware_lpf: u8) -> u8 {
    match hardware_lpf {
        // GYRO_HARDWARE_LPF_NORMAL (0)
        0 => BMI270_VAL_GYRO_CONF_BWP_OSR4,
        // GYRO_HARDWARE_LPF_OPTION_1 (1)
        1 => BMI270_VAL_GYRO_CONF_BWP_OSR2,
        // GYRO_HARDWARE_LPF_OPTION_2 (2) and GYRO_HARDWARE_LPF_EXPERIMENTAL (3)
        2 | 3 => BMI270_VAL_GYRO_CONF_BWP_NORM,
        _ => BMI270_VAL_GYRO_CONF_BWP_OSR4,
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:229
///
/// Ohne FIFO-Betrieb: Die in C nur im experimentellen Modus
/// vorgenommenen FIFO-Einstellungen und der FIFO-Flush entfallen.
fn config(bus: &mut impl SensorBus, hardware_lpf: u8) {
    // Perform a soft reset to set all configuration to default
    // Delay 100ms before continuing configuration
    register_write(bus, BMI270_REG_CMD, BMI270_VAL_CMD_SOFTRESET, 100);

    // Toggle the chip into SPI mode
    enable_spi(bus);

    upload_config(bus);

    // Configure the accelerometer
    register_write(
        bus,
        BMI270_REG_ACC_CONF,
        (BMI270_VAL_ACC_CONF_HP << 7) | (BMI270_VAL_ACC_CONF_BWP << 4) | BMI270_VAL_ACC_CONF_ODR800,
        1,
    );

    // Configure the accelerometer full-scale range
    register_write(bus, BMI270_REG_ACC_RANGE, BMI270_VAL_ACC_RANGE_16G, 1);

    // Configure the gyro
    register_write(
        bus,
        BMI270_REG_GYRO_CONF,
        (BMI270_VAL_GYRO_CONF_FILTER_PERF << 7)
            | (BMI270_VAL_GYRO_CONF_NOISE_PERF << 6)
            | (get_bmi_osr_mode(hardware_lpf) << 4)
            | BMI270_VAL_GYRO_CONF_ODR3200,
        1,
    );

    // Configure the gyro full-range scale
    register_write(bus, BMI270_REG_GYRO_RANGE, BMI270_VAL_GYRO_RANGE_2000DPS, 1);

    // Configure the gyro data ready interrupt
    // Interrupt driven by data ready
    register_write(
        bus,
        BMI270_REG_INT_MAP_DATA,
        BMI270_VAL_INT_MAP_DATA_DRDY_INT1,
        1,
    );

    // Configure the behavior of the INT1 pin
    register_write(
        bus,
        BMI270_REG_INT1_IO_CTRL,
        BMI270_VAL_INT1_IO_CTRL_PINMODE,
        1,
    );

    // Configure the device for performance mode
    register_write(bus, BMI270_REG_PWR_CONF, BMI270_VAL_PWR_CONF, 1);

    // Enable the gyro, accelerometer and temperature sensor - disable aux interface
    register_write(bus, BMI270_REG_PWR_CTRL, BMI270_VAL_PWR_CTRL, 1);
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:188
pub fn detect(bus: &mut impl SensorBus) -> bool {
    enable_spi(bus);

    register_read(bus, BMI270_REG_CHIP_ID) == BMI270_CHIP_ID
}

/// C: src/main/drivers/accgyro/accgyro_spi_bmi270.c:546
///
/// `hardware_lpf`: 0 OSR4, 1 OSR2, 2 und 3 normal, sonst OSR4.
/// Der experimentelle Betrieb von C (6400 Hz über FIFO) wird nicht
/// portiert: Wert 3 läuft mit 3200 Hz und normalem Filter.
pub fn init(bus: &mut impl SensorBus, hardware_lpf: u8) {
    config(bus, hardware_lpf);

    bus.set_max_clock(BMI270_MAX_SPI_CLK_HZ);
}
