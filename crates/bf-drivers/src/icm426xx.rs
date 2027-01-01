// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm426xx.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

const ICM426XX_MAX_SPI_CLK_HZ: u32 = 24_000_000;
const ICM426XX_RA_DEVICE_CONFIG: u8 = 0x11;
const DEVICE_CONFIG_SOFT_RESET_BIT: u8 = 1 << 0;
const ICM426XX_RA_REG_BANK_SEL: u8 = 0x76;
const ICM426XX_BANK_SELECT0: u8 = 0x00;
const ICM426XX_BANK_SELECT1: u8 = 0x01;
const ICM426XX_BANK_SELECT2: u8 = 0x02;
const ICM426XX_INTF_CONFIG1: u8 = 0x4D;
const ICM426XX_INTF_CONFIG1_AFSR_MASK: u8 = 0xC0;
const ICM426XX_INTF_CONFIG1_AFSR_DISABLE: u8 = 0x40;
const ICM426XX_RA_PWR_MGMT0: u8 = 0x4E;
const ICM426XX_PWR_MGMT0_ACCEL_MODE_LN: u8 = 3;
const ICM426XX_PWR_MGMT0_GYRO_MODE_LN: u8 = 3 << 2;
const ICM426XX_PWR_MGMT0_GYRO_ACCEL_MODE_OFF: u8 = 0;
const ICM426XX_PWR_MGMT0_TEMP_DISABLE_OFF: u8 = 0;
const ICM426XX_RA_GYRO_CONFIG0: u8 = 0x4F;
const ICM426XX_RA_ACCEL_CONFIG0: u8 = 0x50;
const ICM426XX_RA_GYRO_CONFIG_STATIC3: u8 = 0x0C;
const ICM426XX_RA_GYRO_CONFIG_STATIC4: u8 = 0x0D;
const ICM426XX_RA_GYRO_CONFIG_STATIC5: u8 = 0x0E;
const ICM426XX_RA_ACCEL_CONFIG_STATIC2: u8 = 0x03;
const ICM426XX_RA_ACCEL_CONFIG_STATIC3: u8 = 0x04;
const ICM426XX_RA_ACCEL_CONFIG_STATIC4: u8 = 0x05;
const ICM426XX_RA_GYRO_ACCEL_CONFIG0: u8 = 0x52;
const ICM426XX_ACCEL_UI_FILT_BW_LOW_LATENCY: u8 = 15 << 4;
const ICM426XX_GYRO_UI_FILT_BW_LOW_LATENCY: u8 = 15;
const ICM426XX_RA_INT_CONFIG: u8 = 0x14;
const ICM426XX_INT1_MODE_PULSED: u8 = 0 << 2;
const ICM426XX_INT1_DRIVE_CIRCUIT_PP: u8 = 1 << 1;
const ICM426XX_INT1_POLARITY_ACTIVE_HIGH: u8 = 1 << 0;
const ICM426XX_RA_INT_CONFIG0: u8 = 0x63;
const ICM426XX_UI_DRDY_INT_CLEAR_ON_SBR: u8 = 0;
const ICM426XX_RA_INT_CONFIG1: u8 = 0x64;
const ICM426XX_INT_ASYNC_RESET_BIT: u8 = 4;
const ICM426XX_INT_TDEASSERT_DISABLE_BIT: u8 = 5;
const ICM426XX_INT_TDEASSERT_DISABLED: u8 = 1 << ICM426XX_INT_TDEASSERT_DISABLE_BIT;
const ICM426XX_INT_TPULSE_DURATION_BIT: u8 = 6;
const ICM426XX_INT_TPULSE_DURATION_8: u8 = 1 << ICM426XX_INT_TPULSE_DURATION_BIT;
const ICM426XX_RA_INT_SOURCE0: u8 = 0x65;
const ICM426XX_UI_DRDY_INT1_EN_ENABLED: u8 = 1 << 3;
const MPU_RA_WHO_AM_I: u8 = 0x75;
const ICM42605_WHO_AM_I_CONST: u8 = 0x42;
const ICM42622P_WHO_AM_I_CONST: u8 = 0x46;
const ICM42686P_WHO_AM_I_CONST: u8 = 0x44;
const ICM42688P_WHO_AM_I_CONST: u8 = 0x47;
const IIM42652_WHO_AM_I_CONST: u8 = 0x6F;
const IIM42653_WHO_AM_I_CONST: u8 = 0x56;
/// C: `odrLUT[ODR_CONFIG_8K]` (8 kHz).
const ODR_CONFIG_8K_VALUE: u8 = 3;

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:187
fn set_user_bank(bus: &mut impl SensorBus, user_bank: u8) {
    bus.write_reg(ICM426XX_RA_REG_BANK_SEL, user_bank & 7);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:252
fn icm426xx_soft_reset(bus: &mut impl SensorBus) {
    set_user_bank(bus, ICM426XX_BANK_SELECT0);
    bus.write_reg(ICM426XX_RA_DEVICE_CONFIG, DEVICE_CONFIG_SOFT_RESET_BIT);
    bus.delay_ms(1);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:355
fn turn_gyro_acc_off(bus: &mut impl SensorBus) {
    bus.write_reg(
        ICM426XX_RA_PWR_MGMT0,
        ICM426XX_PWR_MGMT0_GYRO_ACCEL_MODE_OFF,
    );
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:361
fn turn_gyro_acc_on(bus: &mut impl SensorBus) {
    bus.write_reg(
        ICM426XX_RA_PWR_MGMT0,
        ICM426XX_PWR_MGMT0_TEMP_DISABLE_OFF
            | ICM426XX_PWR_MGMT0_ACCEL_MODE_LN
            | ICM426XX_PWR_MGMT0_GYRO_MODE_LN,
    );
    bus.delay_ms(1);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:500
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AafConfig {
    delt: u8,
    delt_sqr: u16,
    bitshift: u8,
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:500
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell.
/// Unbekannte Werte und die experimentelle Option beim ICM-42605
/// fallen wie in C auf den ersten Eintrag (normal) zurück.
fn get_gyro_aaf_config(kind: ImuKind, hardware_lpf: u8) -> AafConfig {
    match kind {
        ImuKind::Icm42605 => match hardware_lpf {
            1 => AafConfig {
                delt: 39,
                delt_sqr: 1536,
                bitshift: 4,
            },
            2 => AafConfig {
                delt: 63,
                delt_sqr: 3968,
                bitshift: 3,
            },
            _ => AafConfig {
                delt: 21,
                delt_sqr: 440,
                bitshift: 6,
            },
        },
        _ => match hardware_lpf {
            1 => AafConfig {
                delt: 12,
                delt_sqr: 144,
                bitshift: 8,
            },
            2 => AafConfig {
                delt: 21,
                delt_sqr: 440,
                bitshift: 6,
            },
            3 => AafConfig {
                delt: 37,
                delt_sqr: 1376,
                bitshift: 4,
            },
            _ => AafConfig {
                delt: 6,
                delt_sqr: 36,
                bitshift: 10,
            },
        },
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:261
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    bus.delay_ms(1); // power-on time
    icm426xx_soft_reset(bus);
    bus.write_reg(ICM426XX_RA_PWR_MGMT0, 0x00);

    // Wie in C: 21 Leseversuche, je 1 ms Pause vor dem Lesen.
    for _ in 0..21 {
        bus.delay_ms(1);
        let who_am_i = bus.read_reg(MPU_RA_WHO_AM_I);
        match who_am_i {
            ICM42605_WHO_AM_I_CONST => return Some(ImuKind::Icm42605),
            ICM42622P_WHO_AM_I_CONST => return Some(ImuKind::Icm42622p),
            ICM42686P_WHO_AM_I_CONST => return Some(ImuKind::Icm42686p),
            ICM42688P_WHO_AM_I_CONST => return Some(ImuKind::Icm42688p),
            IIM42652_WHO_AM_I_CONST => return Some(ImuKind::Iim42652),
            IIM42653_WHO_AM_I_CONST => return Some(ImuKind::Iim42653),
            _ => {}
        }
    }
    None
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm426xx.c:367
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell.
/// Alle Sensoren laufen mit 8 kHz (ODR-Wert 3); FS_SEL ist 1 nur
/// beim ICM-42686P, sonst 0.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) {
    bus.set_max_clock(ICM426XX_MAX_SPI_CLK_HZ);

    // Turn off ACC and GYRO so they can be configured.
    set_user_bank(bus, ICM426XX_BANK_SELECT0);
    turn_gyro_acc_off(bus);

    // Configure gyro Anti-Alias Filter.
    let aaf_config = get_gyro_aaf_config(kind, hardware_lpf);
    set_user_bank(bus, ICM426XX_BANK_SELECT1);
    bus.write_reg(ICM426XX_RA_GYRO_CONFIG_STATIC3, aaf_config.delt);
    bus.write_reg(
        ICM426XX_RA_GYRO_CONFIG_STATIC4,
        (aaf_config.delt_sqr & 0xFF) as u8,
    );
    bus.write_reg(
        ICM426XX_RA_GYRO_CONFIG_STATIC5,
        ((aaf_config.delt_sqr >> 8) as u8) | (aaf_config.bitshift << 4),
    );

    // Configure acc Anti-Alias Filter: always the first entry.
    let aaf_config = get_gyro_aaf_config(kind, 0);
    set_user_bank(bus, ICM426XX_BANK_SELECT2);
    bus.write_reg(ICM426XX_RA_ACCEL_CONFIG_STATIC2, aaf_config.delt << 1);
    bus.write_reg(
        ICM426XX_RA_ACCEL_CONFIG_STATIC3,
        (aaf_config.delt_sqr & 0xFF) as u8,
    );
    bus.write_reg(
        ICM426XX_RA_ACCEL_CONFIG_STATIC4,
        ((aaf_config.delt_sqr >> 8) as u8) | (aaf_config.bitshift << 4),
    );

    // Configure gyro and acc UI Filters.
    set_user_bank(bus, ICM426XX_BANK_SELECT0);
    bus.write_reg(
        ICM426XX_RA_GYRO_ACCEL_CONFIG0,
        ICM426XX_ACCEL_UI_FILT_BW_LOW_LATENCY | ICM426XX_GYRO_UI_FILT_BW_LOW_LATENCY,
    );

    // Configure interrupt pin.
    bus.write_reg(
        ICM426XX_RA_INT_CONFIG,
        ICM426XX_INT1_MODE_PULSED
            | ICM426XX_INT1_DRIVE_CIRCUIT_PP
            | ICM426XX_INT1_POLARITY_ACTIVE_HIGH,
    );
    bus.write_reg(ICM426XX_RA_INT_CONFIG0, ICM426XX_UI_DRDY_INT_CLEAR_ON_SBR);
    bus.write_reg(ICM426XX_RA_INT_SOURCE0, ICM426XX_UI_DRDY_INT1_EN_ENABLED);

    let mut int_config1_value = bus.read_reg(ICM426XX_RA_INT_CONFIG1);
    // Datasheet says: "User should change setting to 0 from default
    // setting of 1, for proper INT1 and INT2 pin operation"
    int_config1_value &= !(1 << ICM426XX_INT_ASYNC_RESET_BIT);
    int_config1_value |= ICM426XX_INT_TPULSE_DURATION_8 | ICM426XX_INT_TDEASSERT_DISABLED;
    bus.write_reg(ICM426XX_RA_INT_CONFIG1, int_config1_value);

    // Disable AFSR to prevent stalls in gyro output.
    let mut intf_config1_value = bus.read_reg(ICM426XX_INTF_CONFIG1);
    intf_config1_value &= !ICM426XX_INTF_CONFIG1_AFSR_MASK;
    intf_config1_value |= ICM426XX_INTF_CONFIG1_AFSR_DISABLE;
    bus.write_reg(ICM426XX_INTF_CONFIG1, intf_config1_value);

    // Turn on gyro and acc again so ODR and FSR can be configured.
    turn_gyro_acc_on(bus);

    let odr_config = ODR_CONFIG_8K_VALUE;

    let fs_sel = if kind == ImuKind::Icm42686p { 1 } else { 0 };

    bus.write_reg(
        ICM426XX_RA_GYRO_CONFIG0,
        (fs_sel << 5) | (odr_config & 0x0F),
    );
    bus.delay_ms(15);
    bus.write_reg(
        ICM426XX_RA_ACCEL_CONFIG0,
        (fs_sel << 5) | (odr_config & 0x0F),
    );
    bus.delay_ms(15);
}
