// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm40609.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

const ICM40609_WHO_AM_I_REG: u8 = 0x75;
const ICM40609_WHO_AM_I_CONST: u8 = 0x3B;

const ICM40609_REG_BANK_SEL: u8 = 0x76;

const ICM40609_USER_BANK_0: u8 = 0x00;
const ICM40609_USER_BANK_1: u8 = 0x01;
const ICM40609_USER_BANK_2: u8 = 0x02;

// Register in BANK 0
const ICM40609_REG_INT_CONFIG: u8 = 0x14;
const ICM40609_REG_INTF_CONFIG0: u8 = 0x4C;
const ICM40609_REG_PWR_MGMT0: u8 = 0x4E;
const ICM40609_REG_GYRO_CONFIG0: u8 = 0x4F;
const ICM40609_REG_ACCEL_CONFIG0: u8 = 0x50;
const ICM40609_REG_GYRO_CONFIG1: u8 = 0x51; // Bandwidth of the temperature signal DLPF
const ICM40609_REG_GYRO_ACCEL_CONFIG0: u8 = 0x52; // Bandwidth for Gyro & Accel LPF
const ICM40609_REG_GYRO_ACCEL_CONFIG1: u8 = 0x53; // Bandwidth for Gyro & Accel LPF
const ICM40609_REG_INT_CONFIG0: u8 = 0x63;
const ICM40609_REG_INT_CONFIG1: u8 = 0x64;
const ICM40609_REG_INT_SOURCE0: u8 = 0x65;

// Register in BANK 1
const ICM40609_REG_GYRO_CONFIG_STATIC2: u8 = 0x0B;
const ICM40609_REG_GYRO_CONFIG_STATIC3: u8 = 0x0C;
const ICM40609_REG_GYRO_CONFIG_STATIC4: u8 = 0x0D;
const ICM40609_REG_GYRO_CONFIG_STATIC5: u8 = 0x0E;
const ICM40609_REG_GYRO_CONFIG_STATIC6: u8 = 0x0F;
const ICM40609_REG_GYRO_CONFIG_STATIC7: u8 = 0x10;
const ICM40609_REG_GYRO_CONFIG_STATIC8: u8 = 0x11;
const ICM40609_REG_GYRO_CONFIG_STATIC9: u8 = 0x12;
const ICM40609_REG_GYRO_CONFIG_STATIC10: u8 = 0x13; // gyro notch filter

// Register in BANK 2
const ICM40609_REG_ACCEL_CONFIG_STATIC2: u8 = 0x03;
const ICM40609_REG_ACCEL_CONFIG_STATIC3: u8 = 0x04;
const ICM40609_REG_ACCEL_CONFIG_STATIC4: u8 = 0x05;

// PWR_MGMT0_REG - 0x4E
const ICM40609_TEMP_SENSOR_ENABLED: u8 = 0 << 5;
const ICM40609_RC_ON: u8 = 1 << 4;
// PWR_MGMT0_REG - 0x4E bits [3:2]
const ICM40609_GYRO_MODE_OFF: u8 = 0 << 2;
const ICM40609_GYRO_MODE_LN: u8 = 3 << 2;
// PWR_MGMT0_REG - 0x4E bits [1:0]
const ICM40609_ACCEL_MODE_OFF: u8 = 0; // C: (0 << 0)
const ICM40609_ACCEL_MODE_LN: u8 = 3; // C: (3 << 0)

// GYRO_CONFIG0_REG - 0x4F bits [7:5]
const ICM40609_GYRO_FS_SEL_2000DPS: u8 = 0 << 5;
// GYRO_CONFIG0_REG - 0x4F bits [3:0]
const ICM40609_GYRO_ODR_8KHZ: u8 = 0x03;

// ACCEL_CONFIG0_REG - 0x50 bits [7:5]
const ICM40609_ACCEL_FS_SEL_16G: u8 = 1 << 5;
// ACCEL_CONFIG0_REG - 0x50 bits [3:0]
const ICM40609_ACCEL_ODR_1KHZ: u8 = 0x06;

// INT_CONFIG_REG - 0x14
const ICM40609_INT1_MODE_PULSED: u8 = 0 << 2;
const ICM40609_INT1_DRIVE_PUSH_PULL: u8 = 1 << 1;
const ICM40609_INT1_POLARITY_ACTIVE_HIGH: u8 = 1 << 0;

// INT_SOURCE0_REG - 0x65
const ICM40609_UI_DRDY_INT1_EN: u8 = 1 << 3;

// INT_CONFIG0 - 0x63
const ICM40609_UI_DRDY_INT_CLEAR_STATUS: u8 = 0 << 4;

// INT_CONFIG1 - 0x64
const ICM40609_INT_TPULSE_8US: u8 = 1 << 6; // ODR ≥ 4kHz
const ICM40609_INT_TDEASSERT_DISABLED: u8 = 1 << 5;
const ICM40609_INT_ASYNC_RESET_DISABLED: u8 = 0 << 4;

// REG_GYRO_CONFIG1 - 0x51 bits [3:2]
const ICM40609_UI_FILT_ORDER_3RD: u8 = 2;
// REG_GYRO_CONFIG1 - 0x51 bits [1:0]
const ICM40609_GYRO_DEC2_M2_ORDER_3RD: u8 = 2; // C: (2 << 0)

// REG_GYRO_ACCEL_CONFIG0 - 0x52
const ICM40609_ACCEL_UI_FILT_BW_LP_TRIVIAL_200HZ_8XODR: u8 = 15 << 4; // Low Latency
const ICM40609_GYRO_UI_FILT_BW_LP_TRIVIAL_200HZ_8XODR: u8 = 15; // C: (15 << 0), Low Latency

// REG_ACCEL_CONFIG_STATIC2 - 0x03 bit [0]
const ICM40609_ACCEL_AAF_DIS: u8 = 1 << 0;

// REG_GYRO_CONFIG_STATIC2 - 0x0B bit [1]
const ICM40609_GYRO_AAF_DIS: u8 = 1 << 1;
// REG_GYRO_CONFIG_STATIC2 - 0x0B bit [0]
const ICM40609_GYRO_NF_DIS_BIT: u8 = 1 << 0;

// GYRO_HPF_BW_IND - 0x13 bit [3:1] — High-pass filter 3dB cutoff frequency selection
const ICM40609_GYRO_HPF_BW_IND_MASK: u8 = 0x07 << 1;
// GYRO_HPF_ORD_IND [0] — High-pass filter order (1st or 2nd)
const ICM40609_GYRO_HPF_ORD_IND_MASK: u8 = 1 << 0;

// GYRO_CONFIG1 (0x51)
const ICM40609_GYRO_UI_FILT_ORD_MASK: u8 = 0x03 << 2;
const ICM40609_GYRO_DEC2_M2_ORD_MASK: u8 = 0x03; // C: (0x03 << 0)

// ACCEL_CONFIG1 (0x53)
const ICM40609_ACCEL_UI_FILT_ORD_MASK: u8 = 0x03 << 3;

// Aufzählungen, nur die von `icm40609GyroInit` benutzten Werte
const ICM40609_HPF_BW_1: u8 = 1;
const ICM40609_HPF_ORDER_1ST: u8 = 0;
const ICM40609_GYRO_NF_BW_1449HZ: u8 = 0;
const ICM40609_TEMP_FILT_BW_4000HZ: u8 = 0; // 4000Hz, 0.125ms latency (default)

const ICM40609_RESET_REG: u8 = 0x11;
const ICM40609_SOFT_RESET_VAL: u8 = 0x01;

// Default: 24 MHz max SPI frequency (ICM40609_LOCK ist nicht gesetzt)
const ICM40609_MAX_SPI_CLK_HZ: u32 = 24_000_000;

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:262 (`ICM40609_AafProfile`)
#[derive(Clone, Copy)]
struct AafProfile {
    hz: u16,
    delt: u8,
    deltsqr: u16,
    bitshift: u8,
}

/// Die vier Zeilen von `aafProfiles`, die `icm40609GyroInit` über
/// `gyro_hardware_lpf` erreichen kann (213, 488, 997 und 1962 Hz).
/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:270
const AAF_PROFILES: [AafProfile; 4] = [
    AafProfile {
        hz: 213,
        delt: 5,
        deltsqr: 25,
        bitshift: 10,
    },
    AafProfile {
        hz: 488,
        delt: 11,
        deltsqr: 122,
        bitshift: 8,
    },
    AafProfile {
        hz: 997,
        delt: 21,
        deltsqr: 440,
        bitshift: 6,
    },
    AafProfile {
        hz: 1962,
        delt: 37,
        deltsqr: 1376,
        bitshift: 4,
    },
];

/// Notch-Filter mit den festen Aufrufwerten aus `icm40609GyroInit`:
/// `notchEnable = true`, `bwSel = ICM40609_GYRO_NF_BW_1449HZ` (0),
/// `fdesiredKhz = 1.5f`. Herleitung wie in C
/// (src/main/drivers/accgyro/accgyro_spi_icm40609.c:521): 1.5 kHz liegt im
/// unterstützten Bereich 1…3 kHz, darum bricht C nicht ab.
/// ```text
/// coswz = cosf(2.0f * M_PIf * 1.5f / 32.0f) = 0.95694035… (f32)
/// |coswz| > 0.875f und coswz > 0.875f  →  nf_coswz_sel = 1 und
/// nf_coswz = (int16_t)roundf(8.0f * (1.0f - coswz) * 256.0f)
///          = roundf(88.186…) = 88
/// nf_coswz_lsb = 88 & 0xFF = 0x58,  nf_coswz_msb = (88 >> 8) & 0x01 = 0
/// ```
const NF_COSWZ_LSB: u8 = 0x58;
const NF_COSWZ_MSB: u8 = 0;
const NF_COSWZ_SEL: u8 = 1;

/// STATIC9 (0x12): NF_COSWZ[8] für X/Y/Z in Bits [2:0], COSWZ_SEL für X/Y/Z
/// in Bits [5:3]. C: `reg9 |= (msb << 0) | (msb << 1) | (msb << 2)
/// | (sel << 3) | (sel << 4) | (sel << 5)` → 0x38.
const NF_REG9: u8 = NF_COSWZ_MSB
    | (NF_COSWZ_MSB << 1)
    | (NF_COSWZ_MSB << 2)
    | (NF_COSWZ_SEL << 3)
    | (NF_COSWZ_SEL << 4)
    | (NF_COSWZ_SEL << 5);

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:405 (`icm40609SelectUserBank`)
fn select_user_bank(bus: &mut impl SensorBus, bank: u8) {
    if bank > 4 {
        return; // out of range
    }
    bus.write_reg(ICM40609_REG_BANK_SEL, bank & 0x07); // bit [2:0]
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:413 (`setGyroAccPowerMode`)
fn set_gyro_acc_power_mode(bus: &mut impl SensorBus, enable: bool) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    bus.write_reg(
        ICM40609_REG_PWR_MGMT0,
        ICM40609_RC_ON
            | ICM40609_TEMP_SENSOR_ENABLED
            | if enable {
                ICM40609_GYRO_MODE_LN | ICM40609_ACCEL_MODE_LN
            } else {
                ICM40609_GYRO_MODE_OFF | ICM40609_ACCEL_MODE_OFF
            },
    );

    if enable {
        bus.delay_us(200);
    } else {
        bus.delay_ms(50);
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:430 (`icm40609GetAafParams`)
///
/// Erster Eintrag mit `hz >= target_hz`; liegt `target_hz` über allen
/// Einträgen, der letzte. Die Tabelle ist eine nicht-leere Konstante, darum
/// ist `res` nach der Schleife immer ein Tabellenwert.
fn get_aaf_params(target_hz: u16) -> AafProfile {
    let mut res = AafProfile {
        hz: 0,
        delt: 0,
        deltsqr: 0,
        bitshift: 0,
    };
    for p in &AAF_PROFILES {
        res = *p;
        if target_hz <= p.hz {
            break;
        }
    }
    res
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:474 (`icm40609SetGyroAafByHz`)
fn set_gyro_aaf_by_hz(bus: &mut impl SensorBus, aaf_enable: bool, target_hz: u16) {
    select_user_bank(bus, ICM40609_USER_BANK_1);

    if aaf_enable && target_hz > 0 {
        let profile = get_aaf_params(target_hz);

        let reg0c = profile.delt & 0x3F;
        let reg0d = (profile.deltsqr & 0xFF) as u8;
        let reg0e = ((profile.bitshift & 0x0F) << 4) | (((profile.deltsqr >> 8) & 0x0F) as u8);

        let mut reg0b = bus.read_reg(ICM40609_REG_GYRO_CONFIG_STATIC2);
        reg0b &= !ICM40609_GYRO_AAF_DIS; // Clear AAF_DIS (bit1) to enable AAF
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC2, reg0b);

        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC3, reg0c);
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC4, reg0d);
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC5, reg0e);
    } else {
        let mut reg0b = bus.read_reg(ICM40609_REG_GYRO_CONFIG_STATIC2);
        reg0b |= ICM40609_GYRO_AAF_DIS; // Set AAF_DIS (bit1) to disable AAF
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC2, reg0b);
    }

    select_user_bank(bus, ICM40609_USER_BANK_0);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:444 (`icm40609SetAccelAafByHz`)
fn set_accel_aaf_by_hz(bus: &mut impl SensorBus, aaf_enable: bool, target_hz: u16) {
    select_user_bank(bus, ICM40609_USER_BANK_2);

    if aaf_enable && target_hz > 0 {
        let profile = get_aaf_params(target_hz);

        let mut reg03 = bus.read_reg(ICM40609_REG_ACCEL_CONFIG_STATIC2);
        reg03 &= !ICM40609_ACCEL_AAF_DIS; // Clear ACCEL_AAF_DIS to enable AAF
        reg03 = (reg03 & 0x81) | (profile.delt << 1); // Keep reserved bit 7, set ACCEL_AAF_DELT
        bus.write_reg(ICM40609_REG_ACCEL_CONFIG_STATIC2, reg03);

        let reg04 = (profile.deltsqr & 0xFF) as u8;
        let reg05 = ((profile.bitshift & 0x0F) << 4) | (((profile.deltsqr >> 8) & 0x0F) as u8);

        bus.write_reg(ICM40609_REG_ACCEL_CONFIG_STATIC3, reg04);
        bus.write_reg(ICM40609_REG_ACCEL_CONFIG_STATIC4, reg05);
    } else {
        let mut reg03 = bus.read_reg(ICM40609_REG_ACCEL_CONFIG_STATIC2);
        reg03 |= ICM40609_ACCEL_AAF_DIS; // Set ACCEL_AAF_DIS to disable AAF
        bus.write_reg(ICM40609_REG_ACCEL_CONFIG_STATIC2, reg03);
    }

    select_user_bank(bus, ICM40609_USER_BANK_0);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:504 (`icm40609SetGyroHPF`)
fn set_gyro_hpf(bus: &mut impl SensorBus, hpf_enable: bool, hpf_bw_ind: u8, hpf_order: u8) {
    select_user_bank(bus, ICM40609_USER_BANK_1);

    let mut reg13 = bus.read_reg(ICM40609_REG_GYRO_CONFIG_STATIC10);

    reg13 &= !(ICM40609_GYRO_HPF_BW_IND_MASK | ICM40609_GYRO_HPF_ORD_IND_MASK); // clear HPF bits

    if hpf_enable {
        reg13 |= (hpf_bw_ind << 1) | hpf_order; // C: (hpfBwInd << 1) | (hpfOrder << 0)
    }

    bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC10, reg13);

    select_user_bank(bus, ICM40609_USER_BANK_0);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:521 (`icm40609SetGyroNotch`).
/// `icm40609GyroInit` ruft es mit `notchEnable = true`,
/// `bwSel = ICM40609_GYRO_NF_BW_1449HZ` und `fdesiredKhz = 1.5f` auf; die
/// Frequenz ist fest (1.5 kHz liegt im unterstützten Bereich 1…3 kHz, darum
/// bricht C nicht ab), die Cosinus-Registerwerte stehen oben als Konstanten
/// mit Herleitung.
fn set_gyro_notch(bus: &mut impl SensorBus, notch_enable: bool, bw_sel: u8) {
    select_user_bank(bus, ICM40609_USER_BANK_1);

    // Enable/disable Notch filter
    let mut reg2 = bus.read_reg(ICM40609_REG_GYRO_CONFIG_STATIC2);
    if notch_enable {
        reg2 &= !ICM40609_GYRO_NF_DIS_BIT;
    } else {
        reg2 |= ICM40609_GYRO_NF_DIS_BIT; // Bypass
    }
    bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC2, reg2);

    if notch_enable {
        // Set Bandwidth in STATIC10 (0x13), GYRO_NF_BW_SEL [6:4]
        let mut reg13 = bus.read_reg(ICM40609_REG_GYRO_CONFIG_STATIC10);
        reg13 &= !(0x07 << 4);
        reg13 |= (bw_sel & 0x07) << 4;
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC10, reg13);

        // Write NF_COSWZ[7:0] for X, Y, Z
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC6, NF_COSWZ_LSB); // X
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC7, NF_COSWZ_LSB); // Y
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC8, NF_COSWZ_LSB); // Z

        // Write NF_COSWZ[8] and NF_COSWZ_SEL into STATIC9 (0x12)
        bus.write_reg(ICM40609_REG_GYRO_CONFIG_STATIC9, NF_REG9);
    }

    select_user_bank(bus, ICM40609_USER_BANK_0);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:588 (`icm40609SetTempFiltBw`)
fn set_temp_filt_bw(bus: &mut impl SensorBus, bw: u8) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    let mut reg51 = bus.read_reg(ICM40609_REG_GYRO_CONFIG1);
    reg51 &= !(0x07 << 5);
    reg51 |= bw << 5;
    bus.write_reg(ICM40609_REG_GYRO_CONFIG1, reg51);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:598 (`icm40609SetGyroUiFiltOrder`)
fn set_gyro_ui_filt_order(bus: &mut impl SensorBus, order: u8) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    let mut reg51 = bus.read_reg(ICM40609_REG_GYRO_CONFIG1);
    reg51 &= !ICM40609_GYRO_UI_FILT_ORD_MASK;
    reg51 |= order << 2; // Write GYRO_UI_FILT_ORD to bits [3:2]
    bus.write_reg(ICM40609_REG_GYRO_CONFIG1, reg51);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:608 (`icm40609SetAccelUiFiltOrder`)
fn set_accel_ui_filt_order(bus: &mut impl SensorBus, order: u8) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    let mut reg53 = bus.read_reg(ICM40609_REG_GYRO_ACCEL_CONFIG1);
    reg53 &= !ICM40609_ACCEL_UI_FILT_ORD_MASK;
    reg53 |= order << 3; // Write ACCEL_UI_FILT_ORD to bits [4:3]
    bus.write_reg(ICM40609_REG_GYRO_ACCEL_CONFIG1, reg53);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:618 (`icm40609SetGyroDec2M2`)
fn set_gyro_dec2m2(bus: &mut impl SensorBus, enable: bool) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    let mut reg51 = bus.read_reg(ICM40609_REG_GYRO_CONFIG1);
    reg51 &= !ICM40609_GYRO_DEC2_M2_ORD_MASK;

    if enable {
        reg51 |= ICM40609_GYRO_DEC2_M2_ORDER_3RD;
    }

    bus.write_reg(ICM40609_REG_GYRO_CONFIG1, reg51);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:635 (`icm40609SetEndianess`)
fn set_endianness(bus: &mut impl SensorBus, big_endian: bool) {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    let mut reg4c = bus.read_reg(ICM40609_REG_INTF_CONFIG0);
    reg4c &= !(1 << 4);
    reg4c |= (big_endian as u8) << 4;

    bus.write_reg(ICM40609_REG_INTF_CONFIG0, reg4c);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:741 (`icm40609SpiDetect`)
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    select_user_bank(bus, ICM40609_USER_BANK_0);

    bus.write_reg(ICM40609_RESET_REG, ICM40609_SOFT_RESET_VAL);
    bus.delay_ms(1);

    let who_am_i = bus.read_reg(ICM40609_WHO_AM_I_REG);
    (who_am_i == ICM40609_WHO_AM_I_CONST).then_some(ImuKind::Icm40609d)
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
/// C: src/main/drivers/accgyro/accgyro_spi_icm40609.c:653 (`icm40609GyroInit`)
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell
/// (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der
/// `default`-Zweig in C. Nur `Icm40609d` wird eingerichtet, jede andere Art
/// liefert `false` ohne Buszugriff. `mpuGyroInit`, EXTI, DMA, `scale`,
/// `temp…` und `…DataReg` entfallen: das erledigt die Firmware.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    if kind != ImuKind::Icm40609d {
        return false;
    }

    bus.set_max_clock(ICM40609_MAX_SPI_CLK_HZ);

    // Enable sensors before configuration - registers ignored when powered off
    set_gyro_acc_power_mode(bus, true);
    bus.delay_ms(35); // Sensor power-on stabilization time

    set_endianness(bus, true);

    // Configure accelerometer: 16g full-scale range, 1kHz ODR
    select_user_bank(bus, ICM40609_USER_BANK_0);
    bus.write_reg(
        ICM40609_REG_ACCEL_CONFIG0,
        ICM40609_ACCEL_FS_SEL_16G | ICM40609_ACCEL_ODR_1KHZ,
    );
    bus.delay_ms(10); // Accelerometer configuration delay

    // Configure filters before gyro
    set_temp_filt_bw(bus, ICM40609_TEMP_FILT_BW_4000HZ); // 4000Hz, 0.125ms latency
    set_gyro_ui_filt_order(bus, ICM40609_UI_FILT_ORDER_3RD);
    set_accel_ui_filt_order(bus, ICM40609_UI_FILT_ORDER_3RD);
    set_gyro_dec2m2(bus, true);

    // Set filter bandwidth: Low Latency
    bus.write_reg(
        ICM40609_REG_GYRO_ACCEL_CONFIG0,
        ICM40609_ACCEL_UI_FILT_BW_LP_TRIVIAL_200HZ_8XODR
            | ICM40609_GYRO_UI_FILT_BW_LP_TRIVIAL_200HZ_8XODR,
    );

    // Anti-Alias Filter (AAF) in Hz, wie der switch in C
    let gyro_hw_lpf: u16 = match hardware_lpf {
        0 => 213,  // GYRO_HARDWARE_LPF_NORMAL
        1 => 488,  // GYRO_HARDWARE_LPF_OPTION_1
        2 => 997,  // GYRO_HARDWARE_LPF_OPTION_2
        3 => 1962, // GYRO_HARDWARE_LPF_EXPERIMENTAL (USE_GYRO_DLPF_EXPERIMENTAL ist gesetzt)
        _ => 213,  // default
    };

    set_gyro_aaf_by_hz(bus, true, gyro_hw_lpf);
    set_accel_aaf_by_hz(bus, true, gyro_hw_lpf);

    set_gyro_notch(bus, true, ICM40609_GYRO_NF_BW_1449HZ);

    set_gyro_hpf(bus, true, ICM40609_HPF_BW_1, ICM40609_HPF_ORDER_1ST);

    // Configure gyro: 2000dps full-scale range, 8kHz ODR
    bus.write_reg(
        ICM40609_REG_GYRO_CONFIG0,
        ICM40609_GYRO_FS_SEL_2000DPS | ICM40609_GYRO_ODR_8KHZ,
    );
    bus.delay_ms(35); // Gyro startup time per DS-000330 Table 9-6

    // Enable interrupt
    bus.write_reg(ICM40609_REG_INT_SOURCE0, ICM40609_UI_DRDY_INT1_EN);

    // Set INT1 to pulse mode, push-pull, active high
    bus.write_reg(
        ICM40609_REG_INT_CONFIG,
        ICM40609_INT1_MODE_PULSED
            | ICM40609_INT1_DRIVE_PUSH_PULL
            | ICM40609_INT1_POLARITY_ACTIVE_HIGH,
    );

    bus.write_reg(ICM40609_REG_INT_CONFIG0, ICM40609_UI_DRDY_INT_CLEAR_STATUS); // Auto-clear on read

    // INT1: 8us pulse width, de-assertion enabled, async reset disabled
    bus.write_reg(
        ICM40609_REG_INT_CONFIG1,
        ICM40609_INT_TPULSE_8US
            | ICM40609_INT_TDEASSERT_DISABLED
            | ICM40609_INT_ASYNC_RESET_DISABLED,
    );

    true
}
