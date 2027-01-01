// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm56686.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;

// DREG_BANK1 - direkt adressierbare Register (Datasheet 14.9)
const ICM56686_PWR_MGMT0: u8 = 0x14;
const ICM56686_INT1_CONFIG0: u8 = 0x1A;
const ICM56686_INT1_CONFIG2: u8 = 0x1C;
const ICM56686_ACCEL_CONFIG0: u8 = 0x1F;
const ICM56686_GYRO_CONFIG0: u8 = 0x20;
const ICM56686_WHO_AM_I: u8 = 0x72;

const ICM56686_REG_IREG_ADDR_15_8: u8 = 0x7C;
const ICM56686_REG_IREG_DATA: u8 = 0x7E;
const ICM56686_REG_MISC2: u8 = 0x7F;

// REG_MISC2 (0x7F) Bits
const ICM56686_SOFT_RESET: u8 = 1 << 1;
const ICM56686_BIT_IREG_DONE: u8 = 1 << 0;

// PWR_MGMT0 (0x14): GYRO_MODE[3:2], ACCEL_MODE[1:0], 0b11 = Low-Noise
const ICM56686_GYRO_MODE_OFF: u8 = 0x00 << 2;
const ICM56686_GYRO_MODE_LN: u8 = 0x03 << 2;
const ICM56686_ACCEL_MODE_OFF: u8 = 0x00;
const ICM56686_ACCEL_MODE_LN: u8 = 0x03;

// ACCEL_CONFIG0 (0x1F): AP_ACCEL_FS_SEL[6:4], ACCEL_ODR[3:0]
const ICM56686_ACCEL_FS_SEL_16G: u8 = 0x01 << 4;
const ICM56686_ACCEL_ODR_1K6_LN: u8 = 0x05;

// GYRO_CONFIG0 (0x20): AP_GYRO_FS_SEL[7:4], GYRO_ODR[3:0]
const ICM56686_GYRO_FS_SEL_2000DPS: u8 = 0x01 << 4;
const ICM56686_GYRO_ODR_6K4_LN: u8 = 0x03;

// INT1_CONFIG0 (0x1A) - Interrupt-Quellen
const ICM56686_INT1_STATUS_EN_DRDY: u8 = 1 << 2;

// INT1_CONFIG2 (0x1C) - elektrische Konfiguration des Pins
const ICM56686_INT1_DRIVE_CIRCUIT_PP: u8 = 0 << 2;
const ICM56686_INT1_MODE_PULSED: u8 = 0 << 1;
const ICM56686_INT1_POLARITY_ACTIVE_HIGH: u8 = 1 << 0;

const ICM56686_WHO_AM_I_CONST: u8 = 0x08;

// IREG (indirekte) Registeradressen = Bankbasis + Registeroffset
const ICM56686_IPREG_SYS1_BASE: u16 = 0xA400;
const ICM56686_IPREG_SYS2_BASE: u16 = 0xA500;
const ICM56686_IPREG_TOP1_BASE: u16 = 0xA200;

// SREG_CTRL : IPREG_TOP1 Offset 0x60. Gewünscht: 16 Bit, Little-Endian -> 0x00
const ICM56686_SREG_CTRL_IREG_ADDR: u16 = ICM56686_IPREG_TOP1_BASE + 0x60;
const ICM56686_SREG_CTRL_16BIT_LE: u8 = 0x00;

// Gyro SRC control : IPREG_SYS1 Offset 0x9A, GYRO_SRC_CTRL[3:2]
const ICM56686_GYRO_SRC_CTRL_IREG_ADDR: u16 = ICM56686_IPREG_SYS1_BASE + 0x9A;
const ICM56686_GYRO_SRC_CTRL_MASK: u8 = 0x03 << 2;
const ICM56686_GYRO_SRC_CTRL_SRC_PREFILT_ON: u8 = 0x02 << 2;

// Gyro UI LPF : IPREG_SYS1 Offset 0x9E, GYRO_UI_LPFBW_SEL[6:4]
const ICM56686_GYRO_UI_LPF_CFG_IREG_ADDR: u16 = ICM56686_IPREG_SYS1_BASE + 0x9E;
const ICM56686_GYRO_UI_LPFBW_MASK: u8 = 0x07 << 4;

// Gyro Notch : IPREG_SYS1 Offset 0x9D Bit7. Reset ist 0 (Notch enabled).
const ICM56686_GYRO_NOTCH_CFG_IREG_ADDR: u16 = ICM56686_IPREG_SYS1_BASE + 0x9D;
const ICM56686_GYRO_NOTCH_BYPASS: u8 = 1 << 7;

// Accel SRC control : IPREG_SYS2 Offset 0x6D, ACCEL_SRC_CTRL[1:0]
const ICM56686_ACCEL_SRC_CTRL_IREG_ADDR: u16 = ICM56686_IPREG_SYS2_BASE + 0x6D;
const ICM56686_ACCEL_SRC_CTRL_MASK: u8 = 0x03;
const ICM56686_ACCEL_SRC_CTRL_SRC_PREFILT_ON: u8 = 0x02;

// Accel UI LPF : IPREG_SYS2 Offset 0x70, ACCEL_UI_LPFBW_SEL[2:0]
const ICM56686_ACCEL_UI_LPF_CFG_IREG_ADDR: u16 = ICM56686_IPREG_SYS2_BASE + 0x70;
const ICM56686_ACCEL_UI_LPFBW_MASK: u8 = 0x07;

// UI-LPF-Bandbreiten (ODR-relativ); die Kodierung ist für Gyro [6:4] und
// Accel [2:0] gleich, die Makros oben platzieren sie im Feld.
const ICM56686_UI_LPFBW_ODR_DIV_4: u8 = 0x01;
const ICM56686_UI_LPFBW_ODR_DIV_8: u8 = 0x02;
const ICM56686_UI_LPFBW_ODR_DIV_16: u8 = 0x03;
const ICM56686_UI_LPFBW_ODR_DIV_32: u8 = 0x04;

const ICM56686_MAX_SPI_CLK_HZ: u32 = 24_000_000;
const ICM56686_RESET_TIMEOUT_US: u32 = 20_000; // Power-on-Reset ist 5 ms typ.
const ICM56686_IREG_TIMEOUT_US: u32 = 5_000;
const ICM56686_GYRO_STARTUP_TIME_MS: u32 = 35; // Tabelle 1, Low-Noise, typ.

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:209
fn wait_ireg_done(bus: &mut impl SensorBus) -> bool {
    // IREG_DONE (REG_MISC2 Bit0) liest im Leerlauf 1 (Reset 0x01); direkt nach
    // dem Schreiben von IREG_DATA kann ein veraltetes "done" beobachtet werden,
    // bevor die interne Übertragung überhaupt gestartet ist. Darum zuerst die
    // Datasheet-Mindestpause von 4 µs einhalten, dann pollen.
    bus.delay_us(4);

    let mut waited_us = 0u32;
    while waited_us < ICM56686_IREG_TIMEOUT_US {
        if (bus.read_reg(ICM56686_REG_MISC2) & ICM56686_BIT_IREG_DONE) != 0 {
            return true;
        }
        bus.delay_us(10);
        waited_us += 10;
    }
    false
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:231
fn write_ireg(bus: &mut impl SensorBus, reg: u16, value: u8) -> bool {
    // Ein IREG-Schreibzugriff muss ein einziger auto-inkrementierender
    // SPI-Burst sein: Registerbyte (IREG_ADDR_15_8 = 0x7C), danach addr_msb
    // (-> 0x7C), addr_lsb (-> 0x7D) und die Daten (-> 0x7E), alles mit
    // gehaltenem CS. Einzelne Übertragungen lösen die interne Übertragung
    // nicht aus.
    let buf = [(reg >> 8) as u8, (reg & 0xFF) as u8, value];
    bus.write_regs(ICM56686_REG_IREG_ADDR_15_8, &buf);

    wait_ireg_done(bus)
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:252
fn read_ireg(bus: &mut impl SensorBus, reg: u16) -> Option<u8> {
    // Die Register ICM56686_REG_IREG_ADDR_15_8 und ICM56686_REG_IREG_ADDR_7_0
    // nacheinander zu programmieren funktioniert ebenfalls und verhindert einen
    // verirrten Leseauftrag nach dem Schreiben des MSB.
    let buf = [(reg >> 8) as u8, (reg & 0xFF) as u8];
    bus.write_regs(ICM56686_REG_IREG_ADDR_15_8, &buf);

    if !wait_ireg_done(bus) {
        return None;
    }

    let value = bus.read_reg(ICM56686_REG_IREG_DATA);
    // Die Adresse inkrementiert automatisch und löst einen neuen Pre-Fetch aus;
    // ihm Zeit lassen, sich zu setzen.
    wait_ireg_done(bus);

    Some(value)
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:273
fn modify_ireg(bus: &mut impl SensorBus, reg: u16, mask: u8, value: u8) -> bool {
    match read_ireg(bus, reg) {
        // Lesen misslingt: ohne zu lesen schreiben, wie in C.
        None => write_ireg(bus, reg, value & mask),
        Some(cur) => {
            let next = (cur & !mask) | (value & mask);
            write_ireg(bus, reg, next)
        }
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:285
///
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell
/// (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der
/// `default`-Zweig.
fn get_gyro_lpf_config(hardware_lpf: u8) -> u8 {
    match hardware_lpf {
        0 => ICM56686_UI_LPFBW_ODR_DIV_16, // ~400 Hz
        1 => ICM56686_UI_LPFBW_ODR_DIV_32, // ~200 Hz
        2 => ICM56686_UI_LPFBW_ODR_DIV_8,  // ~800 Hz
        3 => ICM56686_UI_LPFBW_ODR_DIV_4,  // ~1600 Hz
        _ => ICM56686_UI_LPFBW_ODR_DIV_16,
    }
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:304
fn enable_sensors(bus: &mut impl SensorBus, enable: bool) {
    let value = if enable {
        ICM56686_GYRO_MODE_LN | ICM56686_ACCEL_MODE_LN
    } else {
        ICM56686_GYRO_MODE_OFF | ICM56686_ACCEL_MODE_OFF
    };

    bus.write_reg(ICM56686_PWR_MGMT0, value);
}

/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:316
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind> {
    // Der ICM-56686 hat kein Bank-Select-Register; der Soft-Reset ist
    // REG_MISC2 Bit 1.
    bus.write_reg(ICM56686_REG_MISC2, ICM56686_SOFT_RESET);

    // Warten, bis sich das Soft-Reset-Bit von selbst löscht (Power-on-Reset
    // ist ~5 ms).
    let mut waited_us = 0u32;
    while (bus.read_reg(ICM56686_REG_MISC2) & ICM56686_SOFT_RESET) != 0 {
        bus.delay_us(10);
        waited_us += 10;
        if waited_us >= ICM56686_RESET_TIMEOUT_US {
            return None;
        }
    }

    // Power-Management nach dem Reset in einen bekannten (aus) Zustand
    // versetzen.
    bus.write_reg(ICM56686_PWR_MGMT0, 0x00);

    // Wie in C: `do … while (attemptsRemaining--)` mit 20 sind 21 Leseversuche,
    // je 1 ms Pause vor dem Lesen.
    for _ in 0..21 {
        bus.delay_ms(1);
        if bus.read_reg(ICM56686_WHO_AM_I) == ICM56686_WHO_AM_I_CONST {
            return Some(ImuKind::Icm56686);
        }
    }
    None
}

/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert.
///
/// Nur `ImuKind::Icm56686` wird eingerichtet und liefert immer `true`, auch
/// wenn ein Fensterzugriff in die Zeitüberschreitung läuft (C wertet die
/// Rückgaben nicht aus); jede andere Art liefert `false` ohne Buszugriff.
/// `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell; jeder
/// andere Wert wie der `default`-Zweig in C. `mpuGyroInit`, EXTI, DMA und die
/// Kennwerte (`scale`, `temp…`, `…DataReg`) entfallen: Das erledigt die
/// Firmware.
///
/// C: src/main/drivers/accgyro/accgyro_spi_icm56686.c:395
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool {
    if kind != ImuKind::Icm56686 {
        return false;
    }

    bus.set_max_clock(ICM56686_MAX_SPI_CLK_HZ);

    // Die Sensoren sind hier aus: detect() hat PWR_MGMT0 nach dem Soft-Reset
    // auf 0 gelassen. DS-000563 v1.1 Abschnitt 14: Ein Feld darf bei
    // eingeschaltetem Sensor nur geschrieben werden, wenn der Registertext
    // das erlaubt. SRC, der UI LPF und der Notch dürfen nicht.

    // 16 Bit Little-Endian. Reset 0x0A ist 20 Bit Big-Endian; das Löschen von
    // sreg_sifs_20bits_en ist nötig, damit FS_SEL den digitalen Vollbereich
    // einstellt.
    write_ireg(
        bus,
        ICM56686_SREG_CTRL_IREG_ADDR,
        ICM56686_SREG_CTRL_16BIT_LE,
    );

    modify_ireg(
        bus,
        ICM56686_GYRO_SRC_CTRL_IREG_ADDR,
        ICM56686_GYRO_SRC_CTRL_MASK,
        ICM56686_GYRO_SRC_CTRL_SRC_PREFILT_ON,
    );

    let lpf_sel = get_gyro_lpf_config(hardware_lpf);
    modify_ireg(
        bus,
        ICM56686_GYRO_UI_LPF_CFG_IREG_ADDR,
        ICM56686_GYRO_UI_LPFBW_MASK,
        lpf_sel << 4,
    );

    // Der UI/OIS/LPM-Notch ist beim Reset enabled und DS-000563 veröffentlicht
    // seine Frequenz nicht. Bypass, damit GYRO_UI_LPFBW_SEL der einzige
    // Gyro-Tiefpass ist.
    modify_ireg(
        bus,
        ICM56686_GYRO_NOTCH_CFG_IREG_ADDR,
        ICM56686_GYRO_NOTCH_BYPASS,
        ICM56686_GYRO_NOTCH_BYPASS,
    );

    modify_ireg(
        bus,
        ICM56686_ACCEL_SRC_CTRL_IREG_ADDR,
        ICM56686_ACCEL_SRC_CTRL_MASK,
        ICM56686_ACCEL_SRC_CTRL_SRC_PREFILT_ON,
    );

    // Accel UI LPF auf ODR/8: 200 Hz nominal bei der 1,6-kHz-ODR unten.
    modify_ireg(
        bus,
        ICM56686_ACCEL_UI_LPF_CFG_IREG_ADDR,
        ICM56686_ACCEL_UI_LPFBW_MASK,
        ICM56686_UI_LPFBW_ODR_DIV_8,
    );

    // ODR und Vollbereich akzeptieren On-the-fly-Schreibzugriffe. Vor dem
    // Einschalten programmieren, damit das Startintervall gegen die finale
    // Konfiguration läuft.
    bus.write_reg(
        ICM56686_ACCEL_CONFIG0,
        ICM56686_ACCEL_FS_SEL_16G | ICM56686_ACCEL_ODR_1K6_LN,
    );
    bus.write_reg(
        ICM56686_GYRO_CONFIG0,
        ICM56686_GYRO_FS_SEL_2000DPS | ICM56686_GYRO_ODR_6K4_LN,
    );

    // INT1_CONFIG0 resetet auf 0x80 (RESET_DONE enabled). INT1_MODE und
    // INT1_POLARITY dürfen nur geändert werden, während jede Quelle auf
    // diesem Interface disabled ist (Abschnitt 23.26). Reset-Pinmode ist
    // Open-Drain, aktiv-low; der EXTI-Trigger ist steigende Flanke.
    bus.write_reg(ICM56686_INT1_CONFIG0, 0x00);
    bus.write_reg(
        ICM56686_INT1_CONFIG2,
        ICM56686_INT1_MODE_PULSED
            | ICM56686_INT1_DRIVE_CIRCUIT_PP
            | ICM56686_INT1_POLARITY_ACTIVE_HIGH,
    );

    enable_sensors(bus, true);
    bus.delay_ms(ICM56686_GYRO_STARTUP_TIME_MS);

    bus.write_reg(ICM56686_INT1_CONFIG0, ICM56686_INT1_STATUS_EN_DRDY);

    true
}
