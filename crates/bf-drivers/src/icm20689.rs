// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm20689.c
// und src/main/drivers/accgyro/accgyro_mpu.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

// 8 MHz max SPI frequency
const ICM20689_MAX_SPI_CLK_HZ: u32 = 8_000_000;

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

// Register 0x37 - INT_PIN_CFG / Pin Bypass Enable Configuration
const ICM20689_INT_ANYRD_2CLEAR: u8 = 0x10;
// Register 0x38 - INT_ENABLE
const MPU_RF_DATA_RDY_EN: u8 = 1 << 0;
// Register 0x68 - SIGNAL_PATH_RESET / Pin Bypass Enable Configuration
const ICM20689_ACCEL_RST: u8 = 0x02;
const ICM20689_TEMP_RST: u8 = 0x01;
// Register 0x6A - USER_CTRL / User Control
const ICM20689_I2C_IF_DIS: u8 = 0x10;
// Register 0x6B - PWR_MGMT_1 / Power Management 1
const ICM20689_BIT_RESET: u8 = 0x80;

const ICM20601_WHO_AM_I_CONST: u8 = 0xAC;
const ICM20602_WHO_AM_I_CONST: u8 = 0x12;
const ICM20608G_WHO_AM_I_CONST: u8 = 0xAF;
const ICM20689_WHO_AM_I_CONST: u8 = 0x98;

// enum clock_sel_e
const INV_CLK_PLL: u8 = 1;
// enum gyro_fsr_e und enum accel_fsr_e
const INV_FSR_2000DPS: u8 = 3;
const INV_FSR_16G: u8 = 3;
// enum gyroHardwareLpf_e, `USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt
const GYRO_HARDWARE_LPF_EXPERIMENTAL: u8 = 3;

/// C: `gyro->mpuDividerDrops` wird in `gyroSetSampleRate` (gyro_sync.c:105) auf 0 gesetzt.
const MPU_DIVIDER_DROPS: u8 = 0;

/// Allow CLKSEL setting time to settle when PLL is selected.
/// Nicht im ICM-20689-Datenblatt, aber das ICM-20690-Datenblatt
/// (Abschnitt 10.11) nennt ~20 µs; gemessen wurden 60 µs, verdoppelt
/// für Reserve.
const ICM20689_CLKSEL_SETTLE_US: u32 = 120;
/// Nicht im ICM-20689-Datenblatt, aber das MPU-6000-Datenblatt
/// (Abschnitt 4.28) empfiehlt 100 ms nach einem Reset.
const ICM20689_RESET_DELAY_MS: u32 = 100;
/// Nicht im ICM-20689-Datenblatt, aber das MPU-6000-Datenblatt
/// (Abschnitt 4.28) empfiehlt 100 ms nach einem Path-Reset.
const ICM20689_PATH_RESET_DELAY_MS: u32 = 100;

/// C: src/main/drivers/accgyro/accgyro_spi_icm20689.c:84 (icm20689SpiDetect)
///
/// Meldet die vier Arten, die C hier erkennt. Eingerichtet wird von
/// ihnen hier nur `Icm20689`; die übrigen drei richtet der Treiber
/// `mpu6500` ein.
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    // Note that the following reset is being done repeatedly by each MPU6000
    // compatible device being probed

    // reset the device configuration
    bus.write_reg(MPU_RA_PWR_MGMT_1, ICM20689_BIT_RESET);
    bus.delay_ms(ICM20689_RESET_DELAY_MS);

    let who_am_i = bus.read_reg(MPU_RA_WHO_AM_I);
    let kind = match who_am_i {
        ICM20601_WHO_AM_I_CONST => ImuKind::Icm20601,
        ICM20602_WHO_AM_I_CONST => ImuKind::Icm20602,
        ICM20608G_WHO_AM_I_CONST => ImuKind::Icm20608g,
        ICM20689_WHO_AM_I_CONST => ImuKind::Icm20689,
        _ => return None,
    };

    // We now know the device is recognised so it's safe to perform device
    // specific register accesses

    // Disable Primary I2C Interface
    bus.write_reg(MPU_RA_USER_CTRL, ICM20689_I2C_IF_DIS);

    // Reset the device signal paths
    bus.write_reg(
        MPU_RA_SIGNAL_PATH_RESET,
        ICM20689_ACCEL_RST | ICM20689_TEMP_RST,
    );

    bus.delay_ms(ICM20689_PATH_RESET_DELAY_MS);

    Some(kind)
}

/// C: src/main/drivers/accgyro/accgyro_mpu.c:543 (mpuGyroDLPF)
///
/// Die Gyrorate liegt bei `GYRO_RATE_8_kHz`, also greift der Zweig.
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell.
/// Nur 0 hat einen eigenen `case`; Option 1, Option 2 und jeder andere
/// Wert fallen wie in C auf `default` (0). Experimentell liefert 7,
/// weil der ICM-20689 weder zur MPU6050- noch zur MPU6000-Familie
/// gehört (`gyroHardware` ist im Vergleichsbau `GYRO_NONE`, auf dem
/// Board `GYRO_ICM20689`).
fn mpu_gyro_dlpf(hardware_lpf: u8) -> u8 {
    if hardware_lpf == GYRO_HARDWARE_LPF_EXPERIMENTAL {
        7
    } else {
        0
    }
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
///
/// C: src/main/drivers/accgyro/accgyro_spi_icm20689.c:150 (icm20689GyroInit).
/// `mpuGyroInit` (Segmente, EXTI, DMA), `scale` und `temp…` erledigt die
/// Firmware. Eingerichtet wird hier nur `Icm20689`; für jede andere Art
/// gibt es `false` ohne Buszugriff. C liesse die drei anderen erkannten
/// Arten in `icm20689SpiGyroDetect` (:176) auch hier zu, auf dem Board
/// kommt der Treiber `mpu6500` ihnen zuvor.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    if kind != ImuKind::Icm20689 {
        return false;
    }

    bus.set_max_clock(ICM20689_MAX_SPI_CLK_HZ);

    // Device was already reset during detection so proceed with configuration

    bus.write_reg(MPU_RA_PWR_MGMT_1, INV_CLK_PLL);
    bus.delay_us(ICM20689_CLKSEL_SETTLE_US);
    bus.write_reg(MPU_RA_GYRO_CONFIG, INV_FSR_2000DPS << 3);
    bus.write_reg(MPU_RA_ACCEL_CONFIG, INV_FSR_16G << 3);
    bus.write_reg(MPU_RA_CONFIG, mpu_gyro_dlpf(hardware_lpf));
    bus.write_reg(MPU_RA_SMPLRT_DIV, MPU_DIVIDER_DROPS);

    // Data ready interrupt configuration
    bus.write_reg(MPU_RA_INT_PIN_CFG, ICM20689_INT_ANYRD_2CLEAR);

    bus.write_reg(MPU_RA_INT_ENABLE, MPU_RF_DATA_RDY_EN);

    true
}
