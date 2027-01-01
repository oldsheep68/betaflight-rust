// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm456xx.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

// Register map User Bank 0 (UI Interface). Der ICM-45686 hat keinen Bankwahl-Register
// wie der ICM-426xx; interne Register liegen hinter dem indirekten Fenster (IREG).
const ICM456XX_WHO_AM_REGISTER: u8 = 0x72;
const ICM456XX_REG_MISC2: u8 = 0x7F;
const ICM456XX_INT1_CONFIG0: u8 = 0x16;
const ICM456XX_INT1_CONFIG2: u8 = 0x18;
const ICM456XX_GYRO_CONFIG0: u8 = 0x1C;
const ICM456XX_ACCEL_CONFIG0: u8 = 0x1B;
const ICM456XX_PWR_MGMT0: u8 = 0x10;

// MGMT0 - 0x10
const ICM456XX_GYRO_MODE_OFF: u8 = 0x00 << 2;
const ICM456XX_GYRO_MODE_LN: u8 = 0x03 << 2;
const ICM456XX_ACCEL_MODE_OFF: u8 = 0x00;
const ICM456XX_ACCEL_MODE_LN: u8 = 0x03;

// INT1_CONFIG0 - 0x16
const ICM456XX_INT1_STATUS_EN_DRDY: u8 = 1 << 2;

// INT1_CONFIG2 - 0x18
const ICM456XX_INT1_DRIVE_CIRCUIT_PP: u8 = 0 << 2;
const ICM456XX_INT1_MODE_PULSED: u8 = 0 << 1;
const ICM456XX_INT1_POLARITY_ACTIVE_HIGH: u8 = 1 << 0;

// REG_MISC2 - 0x7F
const ICM456XX_SOFT_RESET: u8 = 1 << 1;
const ICM456XX_RESET_TIMEOUT_US: u32 = 20_000;
const ICM456XX_BIT_IREG_DONE: u8 = 1 << 0;

// ACCEL_CONFIG0 - 0x1B
const ICM456XX_ACCEL_FS_SEL_16G: u8 = 0x01 << 4;
const ICM456XX_ACCEL_ODR_1K6_LN: u8 = 0x05;

// GYRO_CONFIG0 - 0x1C
const ICM456XX_GYRO_FS_SEL_2000DPS: u8 = 0x01 << 4;
const ICM456XX_GYRO_ODR_6K4_LN: u8 = 0x03;

// HOST INDIRECT ACCESS REGISTER (IREG)
// 0x7C-0x7E müssen in einer einzigen SPI-Übertragung geschrieben werden (DS-000577)
const ICM456XX_REG_IREG_ADDR_15_8: u8 = 0x7C;
const ICM456XX_REG_IREG_DATA: u8 = 0x7E;

// IPREG_SYS2_REG_123 - 0x7B
const ICM456XX_ACCEL_SRC_CTRL_IREG_ADDR: u16 = 0xA57B;
const ICM456XX_ACCEL_SRC_CTRL_MASK: u8 = 0x03;
const ICM456XX_ACCEL_SRC_CTRL_INTERP_FIR: u8 = 0x02;

// IPREG_SYS1_REG_166 - 0xA6
const ICM456XX_GYRO_SRC_CTRL_IREG_ADDR: u16 = 0xA4A6;
const ICM456XX_GYRO_SRC_CTRL_MASK: u8 = 0x03 << 5;
const ICM456XX_GYRO_SRC_CTRL_INTERP_FIR: u8 = 0x02 << 5;

// IPREG_SYS1_REG_172 - 0xAC
const ICM456XX_GYRO_UI_LPF_CFG_IREG_ADDR: u16 = 0xA4AC;
// IPREG_SYS2_REG_131 - 0x83
const ICM456XX_ACCEL_UI_LPF_CFG_IREG_ADDR: u16 = 0xA583;

// Gemeinsames Auswahlfeld Bits 2:0, beide UI-LPF-Register
const ICM456XX_UI_LPFBW_SEL_MASK: u8 = 0x07;

// LPF UI - 0xAC IPREG_SYS1_REG_172 (Bits 2:0)
const ICM456XX_GYRO_UI_LPFBW_BYPASS: u8 = 0x00;
const ICM456XX_GYRO_UI_LPFBW_ODR_DIV_4: u8 = 0x01;
const ICM456XX_GYRO_UI_LPFBW_ODR_DIV_8: u8 = 0x02;
const ICM456XX_GYRO_UI_LPFBW_ODR_DIV_16: u8 = 0x03;
const ICM456XX_GYRO_UI_LPFBW_ODR_DIV_32: u8 = 0x04;

// Accel UI path LPF - 0x83 IPREG_SYS2_REG_131 (Bits 2:0)
const ICM456XX_ACCEL_UI_LPFBW_BYPASS: u8 = 0x00;
const ICM456XX_ACCEL_UI_LPFBW_ODR_DIV_8: u8 = 0x02;

const ICM456XX_MAX_SPI_CLK_HZ: u32 = 24_000_000;

// Startup-Timings (DS-000577 Table 9-6)
const ICM456XX_ACCEL_STARTUP_TIME_MS: u32 = 10;
const ICM456XX_GYRO_STARTUP_TIME_MS: u32 = 35;
const ICM456XX_SENSOR_ENABLE_DELAY_MS: u32 = 1;
const ICM456XX_IREG_ACCESS_DELAY_US: u32 = 4;
const ICM456XX_IREG_TIMEOUT_US: u32 = 5000;
const ICM456XX_IREG_UPDATE_RETRIES: u32 = 3;

const ICM45686_WHO_AM_I_CONST: u8 = 0xE9;
const ICM45605_WHO_AM_I_CONST: u8 = 0xE5;

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:288
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell
/// (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt). Jeder andere Wert fällt
/// wie in C auf den `default`-Zweig (BYPASS), nicht auf normal.
fn get_gyro_lpf_config(hardware_lpf: u8) -> u8 {
    match hardware_lpf {
        // ODR/32 = 200 Hz, die nächstgelegene Low-Noise-Einstellung zum 258-Hz-AAF-Default des ICM42688
        0 => ICM456XX_GYRO_UI_LPFBW_ODR_DIV_32,
        // ODR/16 = 400 Hz
        1 => ICM456XX_GYRO_UI_LPFBW_ODR_DIV_16,
        // ODR/8 = 800 Hz für geringste Latenz
        2 => ICM456XX_GYRO_UI_LPFBW_ODR_DIV_8,
        // ODR/4 = 1600 Hz für minimale Filterung
        3 => ICM456XX_GYRO_UI_LPFBW_ODR_DIV_4,
        _ => ICM456XX_GYRO_UI_LPFBW_BYPASS,
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:313
fn icm456xx_wait_ireg_ready(bus: &mut impl SensorBus) -> bool {
    let mut waited_us = 0u32;
    while waited_us < ICM456XX_IREG_TIMEOUT_US {
        if bus.read_reg(ICM456XX_REG_MISC2) & ICM456XX_BIT_IREG_DONE != 0 {
            return true;
        }
        bus.delay_us(ICM456XX_IREG_ACCESS_DELAY_US);
        waited_us += ICM456XX_IREG_ACCESS_DELAY_US;
    }
    false
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:328
///
/// Die Prüfung `ARMING_FLAG(ARMED)` entfällt. `None`: das Fenster wurde nicht bereit.
fn icm456xx_read_ireg(bus: &mut impl SensorBus, reg: u16) -> Option<u8> {
    if !icm456xx_wait_ireg_ready(bus) {
        return None;
    }

    let address = [(reg >> 8) as u8, reg as u8];
    bus.write_regs(ICM456XX_REG_IREG_ADDR_15_8, &address);
    // spec-minimum gap before IREG_DATA read
    bus.delay_us(ICM456XX_IREG_ACCESS_DELAY_US);
    let value = bus.read_reg(ICM456XX_REG_IREG_DATA);
    // spec-minimum gap before the next IREG access
    bus.delay_us(ICM456XX_IREG_ACCESS_DELAY_US);

    Some(value)
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:353
fn icm456xx_write_ireg(bus: &mut impl SensorBus, reg: u16, value: u8) -> bool {
    if !icm456xx_wait_ireg_ready(bus) {
        return false;
    }

    let address_and_data = [(reg >> 8) as u8, reg as u8, value];
    bus.write_regs(ICM456XX_REG_IREG_ADDR_15_8, &address_and_data);
    // spec-minimum gap before the next IREG access
    bus.delay_us(ICM456XX_IREG_ACCESS_DELAY_US);

    true
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:371
fn icm456xx_update_ireg(bus: &mut impl SensorBus, reg: u16, mask: u8, value: u8) -> bool {
    for _ in 0..ICM456XX_IREG_UPDATE_RETRIES {
        let Some(current) = icm456xx_read_ireg(bus, reg) else {
            return false;
        };

        let expected = (current & !mask) | (value & mask);
        if expected != current && !icm456xx_write_ireg(bus, reg, expected) {
            return false;
        }

        if let Some(readback) = icm456xx_read_ireg(bus, reg) {
            if (readback & mask) == (value & mask) {
                return true;
            }
        }
    }

    false
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:393
fn icm456xx_enable_accel_aaf_and_interpolator(bus: &mut impl SensorBus) -> bool {
    icm456xx_update_ireg(
        bus,
        ICM456XX_ACCEL_SRC_CTRL_IREG_ADDR,
        ICM456XX_ACCEL_SRC_CTRL_MASK,
        ICM456XX_ACCEL_SRC_CTRL_INTERP_FIR,
    )
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:399
fn icm456xx_enable_gyro_aaf_and_interpolator(bus: &mut impl SensorBus) -> bool {
    icm456xx_update_ireg(
        bus,
        ICM456XX_GYRO_SRC_CTRL_IREG_ADDR,
        ICM456XX_GYRO_SRC_CTRL_MASK,
        ICM456XX_GYRO_SRC_CTRL_INTERP_FIR,
    )
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:405
fn icm456xx_configure_lpf(bus: &mut impl SensorBus, reg: u16, lpf_div: u8) -> bool {
    if lpf_div > ICM456XX_UI_LPFBW_SEL_MASK {
        return false;
    }

    icm456xx_update_ireg(bus, reg, ICM456XX_UI_LPFBW_SEL_MASK, lpf_div)
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm456xx.c:414
fn icm456xx_enable_sensors(bus: &mut impl SensorBus, enable: bool) {
    let value = if enable {
        ICM456XX_GYRO_MODE_LN | ICM456XX_ACCEL_MODE_LN
    } else {
        ICM456XX_GYRO_MODE_OFF | ICM456XX_ACCEL_MODE_OFF
    };

    bus.write_reg(ICM456XX_PWR_MGMT0, value);
}

/// C: icm456xxSpiDetect, src/main/drivers/accgyro/accgyro_spi_icm456xx.c:519
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    // ICM-45686 does not use bank switching (register 0x75 is reserved)
    // Perform soft reset directly

    // Soft reset
    bus.write_reg(ICM456XX_REG_MISC2, ICM456XX_SOFT_RESET);

    // Wait for reset to complete (bit 1 of REG_MISC2 becomes 0)
    let mut waited_us = 0u32;
    while bus.read_reg(ICM456XX_REG_MISC2) & ICM456XX_SOFT_RESET != 0 {
        bus.delay_us(10);
        waited_us += 10;

        if waited_us >= ICM456XX_RESET_TIMEOUT_US {
            return None;
        }
    }

    // Initialize power management to a known state after reset
    // This ensures sensors are off and ready for proper initialization
    bus.write_reg(ICM456XX_PWR_MGMT0, 0x00);

    // Wie in C: `do … while (… && attemptsRemaining--)` mit 20 sind 21 Leseversuche.
    for _ in 0..21 {
        bus.delay_ms(1);
        match bus.read_reg(ICM456XX_WHO_AM_REGISTER) {
            ICM45686_WHO_AM_I_CONST => return Some(ImuKind::Icm45686),
            ICM45605_WHO_AM_I_CONST => return Some(ImuKind::Icm45605),
            _ => {}
        }
    }

    None
}

/// C: icm456xxGyroInit, src/main/drivers/accgyro/accgyro_spi_icm456xx.c:459
///
/// `mpuGyroInit`, EXTI, DMA, `scale` und `…DataReg` entfallen: Das erledigt die Firmware.
fn icm456xx_gyro_init(bus: &mut impl SensorBus, hardware_lpf: u8) {
    bus.set_max_clock(ICM456XX_MAX_SPI_CLK_HZ);

    // ICM-45686 does not use bank switching (register 0x75 is reserved)
    // Enable both accelerometer and gyroscope sensors
    icm456xx_enable_sensors(bus, true);
    bus.delay_ms(ICM456XX_SENSOR_ENABLE_DELAY_MS); // Allow sensors to power on and stabilize

    // Configure accelerometer full-scale range (16g mode).
    // In C nur in `case ICM_45686_SPI` und `case ICM_45605_SPI`; das sind hier die einzigen Arten.
    bus.write_reg(
        ICM456XX_ACCEL_CONFIG0,
        ICM456XX_ACCEL_FS_SEL_16G | ICM456XX_ACCEL_ODR_1K6_LN,
    );
    bus.delay_ms(ICM456XX_ACCEL_STARTUP_TIME_MS); // Per datasheet Table 9-6: 10ms minimum startup time

    // GYRO_SRC_CTRL is bits 6:5; enum value 2 enables both the interpolator and FIR AAF.
    if !icm456xx_enable_gyro_aaf_and_interpolator(bus) {
        // After retries, leave AAF/interpolator disabled rather than halting boot over a filter setting.
        icm456xx_update_ireg(
            bus,
            ICM456XX_GYRO_SRC_CTRL_IREG_ADDR,
            ICM456XX_GYRO_SRC_CTRL_MASK,
            0,
        );
    }

    // Set the Gyro UI LPF bandwidth cut-off (IPREG_SYS1_REG_172)
    if !icm456xx_configure_lpf(
        bus,
        ICM456XX_GYRO_UI_LPF_CFG_IREG_ADDR,
        get_gyro_lpf_config(hardware_lpf),
    ) {
        // Fall back to BYPASS rather than halting boot over a filter setting.
        icm456xx_configure_lpf(
            bus,
            ICM456XX_GYRO_UI_LPF_CFG_IREG_ADDR,
            ICM456XX_GYRO_UI_LPFBW_BYPASS,
        );
    }

    // In C erreichen `case ICM_45686_SPI`, `case ICM_45605_SPI` und `default` denselben Zweig.
    bus.write_reg(
        ICM456XX_GYRO_CONFIG0,
        ICM456XX_GYRO_FS_SEL_2000DPS | ICM456XX_GYRO_ODR_6K4_LN,
    );
    bus.delay_ms(ICM456XX_GYRO_STARTUP_TIME_MS); // Per datasheet Table 9-6: 35ms minimum startup time

    bus.write_reg(
        ICM456XX_INT1_CONFIG2,
        ICM456XX_INT1_MODE_PULSED
            | ICM456XX_INT1_DRIVE_CIRCUIT_PP
            | ICM456XX_INT1_POLARITY_ACTIVE_HIGH,
    );

    bus.write_reg(ICM456XX_INT1_CONFIG0, ICM456XX_INT1_STATUS_EN_DRDY);
}

/// C: icm456xxAccInit, src/main/drivers/accgyro/accgyro_spi_icm456xx.c:423
///
/// `acc_1G`, `accSampleRateHz` und `accDataReg` entfallen: Das erledigt die Firmware.
fn icm456xx_acc_init(bus: &mut impl SensorBus) {
    // ICM-45686 does not use bank switching (register 0x75 is reserved)
    // Configure accelerometer directly

    // ACCEL_SRC_CTRL is a two-bit enum; value 2 enables both the interpolator and FIR AAF.
    if !icm456xx_enable_accel_aaf_and_interpolator(bus) {
        // After retries, leave AAF/interpolator disabled rather than halting boot over a filter setting.
        icm456xx_update_ireg(
            bus,
            ICM456XX_ACCEL_SRC_CTRL_IREG_ADDR,
            ICM456XX_ACCEL_SRC_CTRL_MASK,
            0,
        );
    }

    // Set the Accel UI LPF bandwidth cut-off to ODR/8 (IPREG_SYS2_REG_131)
    if !icm456xx_configure_lpf(
        bus,
        ICM456XX_ACCEL_UI_LPF_CFG_IREG_ADDR,
        ICM456XX_ACCEL_UI_LPFBW_ODR_DIV_8,
    ) {
        // Fall back to BYPASS rather than halting boot over a filter setting.
        icm456xx_configure_lpf(
            bus,
            ICM456XX_ACCEL_UI_LPF_CFG_IREG_ADDR,
            ICM456XX_ACCEL_UI_LPFBW_BYPASS,
        );
    }
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
/// C: icm456xxGyroInit, danach icm456xxAccInit
///
/// Richtet zuerst das Gyro ein, danach den Beschleunigungssensor, und gibt für
/// beide Arten immer `true` zurück, auch wenn ein Filter nicht gesetzt werden
/// konnte. Fremde Art: `false` ohne Zugriff.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    if !matches!(kind, ImuKind::Icm45605 | ImuKind::Icm45686) {
        return false;
    }

    icm456xx_gyro_init(bus, hardware_lpf);
    icm456xx_acc_init(bus);

    true
}
