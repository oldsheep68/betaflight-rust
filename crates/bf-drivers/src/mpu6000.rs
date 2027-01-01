// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_mpu6000.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

const MPU6000_MAX_SPI_CLK_HZ: u32 = 20_000_000;

const MPU_RA_PWR_MGMT_1: u8 = 0x6B;
const BIT_H_RESET: u8 = 0x80;
const MPU_CLK_SEL_PLLGYROZ: u8 = 0x03;
const MPU_RA_SIGNAL_PATH_RESET: u8 = 0x68;
const BIT_GYRO: u8 = 0x04;
const BIT_ACC: u8 = 0x02;
const BIT_TEMP: u8 = 0x01;
const MPU_RA_WHO_AM_I: u8 = 0x75;
const MPU6000_WHO_AM_I_CONST: u8 = 0x68;
const MPU_RA_PRODUCT_ID: u8 = 0x0C;
const MPU_RA_USER_CTRL: u8 = 0x6A;
const BIT_I2C_IF_DIS: u8 = 0x10;
const MPU_RA_PWR_MGMT_2: u8 = 0x6C;
const MPU_RA_SMPLRT_DIV: u8 = 0x19;
/// C: `gyro->mpuDividerDrops` wird in `gyro_sync.c` auf 0 gesetzt.
const MPU_DIVIDER_DROPS: u8 = 0;
const MPU_RA_GYRO_CONFIG: u8 = 0x1B;
const INV_FSR_2000DPS: u8 = 3;
const MPU_RA_ACCEL_CONFIG: u8 = 0x1C;
const INV_FSR_16G: u8 = 3;
const MPU_RA_INT_PIN_CFG: u8 = 0x37;
/// C: `0 << 7 | 0 << 6 | 0 << 5 | 1 << 4 | 0 << 3 | 0 << 2 | 0 << 1 | 0 << 0`
/// (INT_ANYRD_2CLEAR).
const INT_PIN_CFG_VALUE: u8 = 1 << 4;
const MPU_RA_INT_ENABLE: u8 = 0x38;
const MPU_RF_DATA_RDY_EN: u8 = 1 << 0;
const MPU6000_CONFIG: u8 = 0x1A;
const MPU_RA_GYRO_XOUT_H: u8 = 0x43;

// Product ID Description for MPU6000
const MPU6000ES_REV_C4: u8 = 0x14;
const MPU6000ES_REV_C5: u8 = 0x15;
const MPU6000ES_REV_D6: u8 = 0x16;
const MPU6000ES_REV_D7: u8 = 0x17;
const MPU6000ES_REV_D8: u8 = 0x18;
const MPU6000_REV_C4: u8 = 0x54;
const MPU6000_REV_C5: u8 = 0x55;
const MPU6000_REV_D6: u8 = 0x56;
const MPU6000_REV_D7: u8 = 0x57;
const MPU6000_REV_D8: u8 = 0x58;
const MPU6000_REV_D9: u8 = 0x59;
const MPU6000_REV_D10: u8 = 0x5A;

/// C: src/main/drivers/accgyro/accgyro_spi_mpu6000.c:129 (`mpu6000SpiDetect`).
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    // reset the device configuration
    bus.write_reg(MPU_RA_PWR_MGMT_1, BIT_H_RESET);
    bus.delay_ms(100); // datasheet specifies a 100ms delay after reset
                       // reset the device signal paths
    bus.write_reg(MPU_RA_SIGNAL_PATH_RESET, BIT_GYRO | BIT_ACC | BIT_TEMP);
    bus.delay_ms(100); // datasheet specifies a 100ms delay after signal path reset

    let who_am_i = bus.read_reg(MPU_RA_WHO_AM_I);
    bus.delay_us(1); // Ensure CS high time is met which is violated on H7 without this delay

    if who_am_i == MPU6000_WHO_AM_I_CONST {
        let product_id = bus.read_reg(MPU_RA_PRODUCT_ID);

        // verify product revision
        match product_id {
            MPU6000ES_REV_C4 | MPU6000ES_REV_C5 | MPU6000ES_REV_D6 | MPU6000ES_REV_D7
            | MPU6000ES_REV_D8 | MPU6000_REV_C4 | MPU6000_REV_C5 | MPU6000_REV_D6
            | MPU6000_REV_D7 | MPU6000_REV_D8 | MPU6000_REV_D9 | MPU6000_REV_D10 => {
                Some(ImuKind::Mpu6000)
            }
            _ => None,
        }
    } else {
        None
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_mpu6000.c:103 (`mpu6000SpiGyroInit`)
/// und :168 (`mpu6000AccAndGyroInit`).
///
/// `hardware_lpf` ändert beim MPU-6000 nichts: `mpuGyroDLPF`
/// (`accgyro_mpu.c:543`) liefert für MPU-6000 immer 0, also ist das
/// Register 0x1A immer 0.
///
/// Gibt `false` zurück, wenn der Sensor nach der Einrichtung nur
/// `0xFF` liefert (C: `failureMode(FAILURE_GYRO_INIT_FAILED)`).
pub fn init(bus: &mut impl SensorBus, hardware_lpf: u8) -> bool {
    let _ = hardware_lpf;

    // mpu6000AccAndGyroInit: Device was already reset during detection.

    // Clock Source PLL with Z axis gyro reference
    bus.write_reg(MPU_RA_PWR_MGMT_1, MPU_CLK_SEL_PLLGYROZ);
    bus.delay_us(15);

    // Disable Primary I2C Interface
    bus.write_reg(MPU_RA_USER_CTRL, BIT_I2C_IF_DIS);
    bus.delay_us(15);

    bus.write_reg(MPU_RA_PWR_MGMT_2, 0x00);
    bus.delay_us(15);

    // Accel Sample Rate 1kHz
    // Gyroscope Output Rate = 1kHz when the DLPF is enabled
    bus.write_reg(MPU_RA_SMPLRT_DIV, MPU_DIVIDER_DROPS);
    bus.delay_us(15);

    // Gyro +/- 2000 DPS Full Scale
    bus.write_reg(MPU_RA_GYRO_CONFIG, INV_FSR_2000DPS << 3);
    bus.delay_us(15);

    // Accel +/- 16 G Full Scale
    bus.write_reg(MPU_RA_ACCEL_CONFIG, INV_FSR_16G << 3);
    bus.delay_us(15);

    bus.write_reg(MPU_RA_INT_PIN_CFG, INT_PIN_CFG_VALUE);
    bus.delay_us(15);

    bus.write_reg(MPU_RA_INT_ENABLE, MPU_RF_DATA_RDY_EN);
    bus.delay_us(15);

    // Accel and Gyro DLPF Setting (mpuGyroDLPF: immer 0 für MPU-6000)
    bus.write_reg(MPU6000_CONFIG, 0);
    bus.delay_us(1);

    bus.set_max_clock(MPU6000_MAX_SPI_CLK_HZ);

    // mpuGyroRead: 6 Bytes ab MPU_RA_GYRO_XOUT_H. Nur das
    // niederwertige Byte von X (data[1]) und von Y (data[3]) wird
    // geprüft: `(int8_t)raw == -1` genau dann, wenn es 0xFF ist.
    let mut data = [0u8; 6];
    bus.read_regs(MPU_RA_GYRO_XOUT_H, &mut data);

    !(data[1] == 0xFF && data[3] == 0xFF)
}
