// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_mpu6500.c
// und src/main/drivers/accgyro/accgyro_mpu6500.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

// 20 MHz max SPI frequency
const MPU6500_MAX_SPI_CLK_HZ: u32 = 20_000_000;

const MPU_RA_SMPLRT_DIV: u8 = 0x19;
const MPU_RA_CONFIG: u8 = 0x1A;
const MPU_RA_GYRO_CONFIG: u8 = 0x1B;
const MPU_RA_ACCEL_CONFIG: u8 = 0x1C;
const MPU_RA_INT_PIN_CFG: u8 = 0x37;
const MPU_RA_INT_ENABLE: u8 = 0x38;
const MPU_RA_SIGNAL_PATH_RESET: u8 = 0x68;
const MPU_RA_USER_CTRL: u8 = 0x6A;
const MPU_RA_PWR_MGMT_1: u8 = 0x6B;
const MPU_RA_WHO_AM_I: u8 = 0x75;

const MPU6500_BIT_RESET: u8 = 0x80;
// Register 0x37 - INT_PIN_CFG
const MPU6500_BIT_INT_ANYRD_2CLEAR: u8 = 1 << 4;
// Register 0x38 - INT_ENABLE
const MPU6500_BIT_RAW_RDY_EN: u8 = 1 << 0;
// Register 0x6A - USER_CTRL
const MPU6500_BIT_I2C_IF_DIS: u8 = 1 << 4;

const MPU6500_WHO_AM_I_CONST: u8 = 0x70;
const MPU9250_WHO_AM_I_CONST: u8 = 0x71;
const MPU9255_WHO_AM_I_CONST: u8 = 0x73;
const ICM20601_WHO_AM_I_CONST: u8 = 0xAC;
const ICM20602_WHO_AM_I_CONST: u8 = 0x12;
const ICM20608G_WHO_AM_I_CONST: u8 = 0xAF;

// enum clock_sel_e
const INV_CLK_PLL: u8 = 1;
// enum gyro_fsr_e und enum accel_fsr_e
const INV_FSR_2000DPS: u8 = 3;
const INV_FSR_16G: u8 = 3;
// enum icm_high_range_gyro_fsr_e und enum icm_high_range_accel_fsr_e
const ICM_HIGH_RANGE_FSR_2000DPS: u8 = 2;
const ICM_HIGH_RANGE_FSR_16G: u8 = 2;
// enum gyroHardwareLpf_e, `USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt
const GYRO_HARDWARE_LPF_EXPERIMENTAL: u8 = 3;

/// C: `gyro->mpuDividerDrops` wird in `gyroSetSampleRate` (gyro_sync.c:105) auf 0 gesetzt.
const MPU_DIVIDER_DROPS: u8 = 0;

/// C: src/main/drivers/accgyro/accgyro_spi_mpu6500.c:52 (mpu6500SpiDetect)
///
/// `mpu6500SpiInit` (ebd. :47) ist leer. ICM-42605, 42688P und 42686P
/// meldet C hier ebenfalls; Rust überlässt sie ihrem eigenen Treiber
/// mit Neustart und meldet sie nicht.
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    let who_am_i = bus.read_reg(MPU_RA_WHO_AM_I);
    match who_am_i {
        MPU6500_WHO_AM_I_CONST => Some(ImuKind::Mpu6500),
        MPU9250_WHO_AM_I_CONST | MPU9255_WHO_AM_I_CONST => Some(ImuKind::Mpu9250),
        ICM20601_WHO_AM_I_CONST => Some(ImuKind::Icm20601),
        ICM20602_WHO_AM_I_CONST => Some(ImuKind::Icm20602),
        ICM20608G_WHO_AM_I_CONST => Some(ImuKind::Icm20608g),
        _ => None,
    }
}

/// C: src/main/drivers/accgyro/accgyro_mpu.c:543 (mpuGyroDLPF)
///
/// Die Gyrorate liegt bei `GYRO_RATE_8_kHz`, also greift der Zweig.
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell.
/// Option 1, Option 2 und jeder andere Wert fallen wie in C auf
/// `default` (0). Experimentell liefert 7, weil keiner dieser
/// Bausteine zur MPU60x0-Familie gehört (`gyroHardware` ist im
/// Vergleichsbau `GYRO_NONE`, auf dem Board eine der fünf Arten hier).
fn mpu_gyro_dlpf(hardware_lpf: u8) -> u8 {
    if hardware_lpf == GYRO_HARDWARE_LPF_EXPERIMENTAL {
        7
    } else {
        0
    }
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
///
/// C: src/main/drivers/accgyro/accgyro_spi_mpu6500.c:98 (mpu6500SpiGyroInit)
/// mit src/main/drivers/accgyro/accgyro_mpu6500.c:60 (mpu6500GyroInit).
/// `mpuGyroInit` (Segmente, EXTI), `scale` und `temp…` erledigt die
/// Firmware. Für eine Art, die nicht zu diesem Treiber gehört,
/// gibt es `false` ohne Buszugriff.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    let (gyro_range, accel_range) = match kind {
        ImuKind::Icm20601 => {
            // `gyro_high_fsr` ist immer 0.
            (ICM_HIGH_RANGE_FSR_2000DPS, ICM_HIGH_RANGE_FSR_16G)
        }
        ImuKind::Mpu6500 | ImuKind::Mpu9250 | ImuKind::Icm20602 | ImuKind::Icm20608g => {
            (INV_FSR_2000DPS, INV_FSR_16G)
        }
        _ => return false,
    };

    bus.write_reg(MPU_RA_PWR_MGMT_1, MPU6500_BIT_RESET);
    bus.delay_ms(100);
    bus.write_reg(MPU_RA_SIGNAL_PATH_RESET, 0x07);
    bus.delay_ms(100);
    bus.write_reg(MPU_RA_PWR_MGMT_1, 0);
    bus.delay_ms(100);
    bus.write_reg(MPU_RA_PWR_MGMT_1, INV_CLK_PLL);
    bus.delay_ms(15);
    bus.write_reg(MPU_RA_GYRO_CONFIG, gyro_range << 3);
    bus.delay_ms(15);
    bus.write_reg(MPU_RA_ACCEL_CONFIG, accel_range << 3);
    bus.delay_ms(15);
    bus.write_reg(MPU_RA_CONFIG, mpu_gyro_dlpf(hardware_lpf));
    bus.delay_ms(15);
    bus.write_reg(MPU_RA_SMPLRT_DIV, MPU_DIVIDER_DROPS); // Get Divider Drops
    bus.delay_ms(100);

    // Data ready interrupt configuration (`USE_MPU9250_MAG` ist nicht gesetzt)
    bus.write_reg(MPU_RA_INT_PIN_CFG, MPU6500_BIT_INT_ANYRD_2CLEAR); // INT_ANYRD_2CLEAR
    bus.delay_ms(15);
    bus.write_reg(MPU_RA_INT_ENABLE, MPU6500_BIT_RAW_RDY_EN); // RAW_RDY_EN interrupt enable
    bus.delay_ms(15);

    // Disable Primary I2C Interface
    bus.write_reg(MPU_RA_USER_CTRL, MPU6500_BIT_I2C_IF_DIS);
    bus.delay_ms(100);

    bus.set_max_clock(MPU6500_MAX_SPI_CLK_HZ);
    bus.delay_us(1);

    true
}
