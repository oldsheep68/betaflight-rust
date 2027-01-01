// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_dps310.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const DPS310_MAX_SPI_CLK_HZ: u32 = 10_000_000;
const DPS310_I2C_ADDR: u8 = 0x76;

const DPS310_REG_PSR_B2: u8 = 0x00;
const DPS310_REG_PRS_CFG: u8 = 0x06;
const DPS310_REG_TMP_CFG: u8 = 0x07;
const DPS310_REG_MEAS_CFG: u8 = 0x08;
const DPS310_REG_CFG_REG: u8 = 0x09;
const DPS310_REG_RESET: u8 = 0x0C;
const DPS310_REG_ID: u8 = 0x0D;
const DPS310_REG_COEF: u8 = 0x10;
const DPS310_REG_COEF_SRCE: u8 = 0x28;
const DPS310_COEF_COUNT: usize = 18; // DPS310: registers 0x10–0x21
const SPL07_003_COEF_COUNT: usize = 22; // SPL07-003: registers 0x10–0x25 (adds c31, c40)

const DPS310_ID_REV_AND_PROD_ID: u8 = 0x10; // Infineon DPS310
const SPL07_003_CHIP_ID: u8 = 0x11; // SPL07_003

const DPS310_RESET_BIT_SOFT_RST: u8 = 0x09; // 0b1001

const DPS310_MEAS_CFG_COEF_RDY: u8 = 1 << 7;
const DPS310_MEAS_CFG_SENSOR_RDY: u8 = 1 << 6;
const DPS310_MEAS_CFG_MEAS_CTRL_CONT: u8 = 0x7;

const DPS310_PRS_CFG_BIT_PM_RATE_32HZ: u8 = 0x50; //  101 - 32 measurements pr. sec.
const DPS310_PRS_CFG_BIT_PM_PRC_16: u8 = 0x04; // 0100 - 16 times (Standard).

const DPS310_TMP_CFG_BIT_TMP_RATE_32HZ: u8 = 0x50; //  101 - 32 measurements pr. sec.
const DPS310_TMP_CFG_BIT_TMP_PRC_16: u8 = 0x04; // 0100 - 16 times (Standard).

const DPS310_CFG_REG_BIT_P_SHIFT: u8 = 0x04;
const DPS310_CFG_REG_BIT_T_SHIFT: u8 = 0x08;

const DPS310_COEF_SRCE_BIT_TMP_COEF_SRCE: u8 = 0x80;

const DETECTION_MAX_RETRY_COUNT: usize = 5;
// Der Baustein lehnt einen kompletten Koeffizientenblock über I2C ab, darum Teilstücken.
const READ_LENGTH: usize = 9;

// Skalierungsfaktoren kT und kP für 16-fache Überabtastung (Standard), C: dps310GetUP
const K_T: f32 = 253952.0;
const K_P: f32 = 253952.0;

/// C: calibrationCoefficients_t
struct Calibration {
    c0: i16,  // 12bit
    c1: i16,  // 12bit
    c00: i32, // 20bit
    c10: i32, // 20bit
    c01: i16, // 16bit
    c11: i16, // 16bit
    c20: i16, // 16bit
    c21: i16, // 16bit
    c30: i16, // 16bit
    c31: i16, // 12bit
    c40: i16, // 12bit
}

/// C: baroState_t, dazu die statischen Variablen `buf` und `chipId` des Treibers.
pub struct Dps310 {
    calib: Calibration,
    /// Pa
    pressure: f32,
    /// DegC
    temperature: f32,
    /// Rohdaten PSR_B2 bis TMP_B0
    buf: [u8; 6],
    chip_id: u8,
}

/// C: src/main/drivers/barometer/barometer_dps310.c:136
fn register_set_bits<B: DeviceBus>(bus: &mut B, reg: u8, setbits: u8) {
    let val = bus.read_reg(reg);

    if (val & setbits) != setbits {
        bus.write_reg(reg, val | setbits);
    }
}

/// C: src/main/drivers/barometer/barometer_dps310.c:146
fn get_twos_complement(raw: u32, length: u32) -> i32 {
    if raw & (1 << (length - 1)) != 0 {
        (raw as i32) - (1 << length)
    } else {
        raw as i32
    }
}

/// C: src/main/drivers/barometer/barometer_dps310.c:156
fn configure<B: DeviceBus>(bus: &mut B, chip_id: u8) -> Option<Calibration> {
    // Trigger a chip reset
    register_set_bits(bus, DPS310_REG_RESET, DPS310_RESET_BIT_SOFT_RST);

    // Sleep 40ms
    bus.delay_ms(40);

    let status = bus.read_reg(DPS310_REG_MEAS_CFG);

    // Check if coefficients are available
    if (status & DPS310_MEAS_CFG_COEF_RDY) == 0 {
        return None;
    }

    // Check if sensor initialization is complete
    if (status & DPS310_MEAS_CFG_SENSOR_RDY) == 0 {
        return None;
    }

    // 1. Read the pressure calibration coefficients (c00, c10, c20, c30, c01, c11, and c21, c31, c40) from the Calibration Coefficient register.
    //   Note: The coefficients read from the coefficient register are 2's complement numbers.
    // Do the read of the coefficients in multiple parts, as the chip will return a read failure when trying to read all at once over I2C.
    let coefficient_length = if chip_id == SPL07_003_CHIP_ID {
        SPL07_003_COEF_COUNT
    } else {
        DPS310_COEF_COUNT
    };
    let mut coef = [0u8; SPL07_003_COEF_COUNT];
    let mut i = 0;
    while i < coefficient_length {
        let chunk = READ_LENGTH.min(coefficient_length - i);
        if !bus.read_regs(DPS310_REG_COEF + i as u8, &mut coef[i..i + chunk]) {
            return None;
        }
        i += chunk;
    }
    // See section 8.11, Calibration Coefficients (COEF), of datasheet

    let mut calib = Calibration {
        // 0x11 c0 [3:0] + 0x10 c0 [11:4]
        c0: get_twos_complement(
            ((coef[0] as u32) << 4) | (((coef[1] as u32) >> 4) & 0x0F),
            12,
        ) as i16,
        // 0x11 c1 [11:8] + 0x12 c1 [7:0]
        c1: get_twos_complement((((coef[1] as u32) & 0x0F) << 8) | (coef[2] as u32), 12) as i16,
        // 0x13 c00 [19:12] + 0x14 c00 [11:4] + 0x15 c00 [3:0]
        c00: get_twos_complement(
            ((coef[3] as u32) << 12) | ((coef[4] as u32) << 4) | (((coef[5] as u32) >> 4) & 0x0F),
            20,
        ),
        // 0x15 c10 [19:16] + 0x16 c10 [15:8] + 0x17 c10 [7:0]
        c10: get_twos_complement(
            (((coef[5] as u32) & 0x0F) << 16) | ((coef[6] as u32) << 8) | (coef[7] as u32),
            20,
        ),
        // 0x18 c01 [15:8] + 0x19 c01 [7:0]
        c01: get_twos_complement(((coef[8] as u32) << 8) | (coef[9] as u32), 16) as i16,
        // 0x1A c11 [15:8] + 0x1B c11 [7:0]
        c11: get_twos_complement(((coef[10] as u32) << 8) | (coef[11] as u32), 16) as i16,
        // 0x1C c20 [15:8] + 0x1D c20 [7:0]
        c20: get_twos_complement(((coef[12] as u32) << 8) | (coef[13] as u32), 16) as i16,
        // 0x1E c21 [15:8] + 0x1F c21 [7:0]
        c21: get_twos_complement(((coef[14] as u32) << 8) | (coef[15] as u32), 16) as i16,
        // 0x20 c30 [15:8] + 0x21 c30 [7:0]
        c30: get_twos_complement(((coef[16] as u32) << 8) | (coef[17] as u32), 16) as i16,
        c31: 0,
        c40: 0,
    };

    if chip_id == SPL07_003_CHIP_ID {
        // 0x23 c31 [3:0] + 0x22 c31 [11:4]
        calib.c31 = get_twos_complement(
            ((coef[18] as u32) << 4) | (((coef[19] as u32) >> 4) & 0x0F),
            12,
        ) as i16;

        // 0x23 c40 [11:8] + 0x24 c40 [7:0]
        calib.c40 =
            get_twos_complement((((coef[19] as u32) & 0x0F) << 8) | (coef[20] as u32), 12) as i16;
    }

    // PRS_CFG: pressure measurement rate (32 Hz) and oversampling (16 time standard)
    register_set_bits(
        bus,
        DPS310_REG_PRS_CFG,
        DPS310_PRS_CFG_BIT_PM_RATE_32HZ | DPS310_PRS_CFG_BIT_PM_PRC_16,
    );

    // TMP_CFG: temperature measurement rate (32 Hz) and oversampling (16 times)
    if chip_id == SPL07_003_CHIP_ID {
        register_set_bits(
            bus,
            DPS310_REG_TMP_CFG,
            DPS310_TMP_CFG_BIT_TMP_RATE_32HZ | DPS310_TMP_CFG_BIT_TMP_PRC_16,
        );
    } else {
        let temp_coef_source =
            bus.read_reg(DPS310_REG_COEF_SRCE) & DPS310_COEF_SRCE_BIT_TMP_COEF_SRCE;
        register_set_bits(
            bus,
            DPS310_REG_TMP_CFG,
            DPS310_TMP_CFG_BIT_TMP_RATE_32HZ | DPS310_TMP_CFG_BIT_TMP_PRC_16 | temp_coef_source,
        );
    }

    // CFG_REG: set pressure and temperature result bit-shift (required when the oversampling rate is >8 times)
    register_set_bits(
        bus,
        DPS310_REG_CFG_REG,
        DPS310_CFG_REG_BIT_T_SHIFT | DPS310_CFG_REG_BIT_P_SHIFT,
    );

    // MEAS_CFG: Continuous pressure and temperature measurement
    register_set_bits(bus, DPS310_REG_MEAS_CFG, DPS310_MEAS_CFG_MEAS_CTRL_CONT);

    Some(calib)
}

impl BaroDriver for Dps310 {
    /// C: src/main/drivers/barometer/barometer_dps310.c:389
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        // C: deviceInit (USE_BARO_SPI_DPS310): CS als Ausgang, höchster SPI-Takt
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(DPS310_MAX_SPI_CLK_HZ);
        }

        let default_address = bus.kind() == BusKind::I2c && bus.address() == 0;
        if default_address {
            bus.set_address(DPS310_I2C_ADDR);
        }

        // C: deviceDetect
        let mut chip_id = [0u8; 1];
        let mut found = false;
        for _ in 0..DETECTION_MAX_RETRY_COUNT {
            bus.delay_ms(100);

            let ack = bus.read_regs(DPS310_REG_ID, &mut chip_id);

            if ack && (chip_id[0] == DPS310_ID_REV_AND_PROD_ID || chip_id[0] == SPL07_003_CHIP_ID) {
                found = true;
                break;
            }
        }

        if !found {
            // C: deviceDeInit
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address {
                bus.set_address(0);
            }
            return None;
        }

        let Some(calib) = configure(bus, chip_id[0]) else {
            // C: deviceDeInit
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            // C-FIX(F-040): Schlägt die Einrichtung fehl, behält C die vom
            // Treiber gesetzte Adresse; hier wird sie zurückgesetzt.
            if default_address {
                bus.set_address(0);
            }
            return None;
        };

        Some(Self {
            calib,
            pressure: 0.0,
            temperature: 0.0,
            buf: [0; 6],
            chip_id: chip_id[0],
        })
    }

    /// C setzt `combined_read` nicht.
    fn combined_read(&self) -> bool {
        false
    }
    /// C: baroDPS310Detect setzt `ut_delay = 0`.
    fn ut_delay(&self) -> u32 {
        0
    }
    /// C: baroDPS310Detect setzt `up_delay = 45000`.
    fn up_delay(&self) -> u32 {
        45000
    }

    // Die Temperatur kommt mit dem Druck. Dummy-Funktionen wie in C.
    /// C: src/main/drivers/barometer/barometer_dps310.c:335
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_dps310.c:342
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_dps310.c:349
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_dps310.c:356
    fn start_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_dps310.c:251
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        if bus.kind() == BusKind::I2c {
            // Der Bustreiber holt bei busBusy im Leerlauf die Bytes des
            // vorherigen Start-Lesens in seinen Puffer (finishRead).
            bus.finish_read(&mut self.buf);
        }

        // 1. Kick off read
        // No need to poll for data ready as the conversion rate is 32Hz and this is sampling at 20Hz
        // Read PSR_B2, PSR_B1, PSR_B0, TMP_B2, TMP_B1, TMP_B0
        let started = bus.start_read(DPS310_REG_PSR_B2, self.buf.len() as u8);
        if started && bus.kind() == BusKind::Spi {
            // An SPI holt der Bustreiber die Bytes unmittelbar im Start (finishRead).
            bus.finish_read(&mut self.buf);
        }
        started
    }

    /// C: src/main/drivers/barometer/barometer_dps310.c:263
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // C prüft den Bus nicht. Die Bytes des Start-Lesens holt der Treiber
        // unmittelbar vor der ersten Verwendung; liefert finish_read false,
        // gilt wie in C der alte Inhalt.
        bus.finish_read(&mut self.buf);

        // 3. Read the pressure and temperature result from the registers
        let praw = get_twos_complement(
            ((self.buf[0] as u32) << 16) + ((self.buf[1] as u32) << 8) + self.buf[2] as u32,
            24,
        );
        let traw = get_twos_complement(
            ((self.buf[3] as u32) << 16) + ((self.buf[4] as u32) << 8) + self.buf[5] as u32,
            24,
        );

        // 4. Calculate scaled measurement results.
        let praw_sc = praw as f32 / K_P;
        let traw_sc = traw as f32 / K_T;

        // 5. Calculate compensated measurement results.
        let c00 = self.calib.c00 as f32;
        let c01 = self.calib.c01 as f32;
        let c10 = self.calib.c10 as f32;
        let c11 = self.calib.c11 as f32;
        let c20 = self.calib.c20 as f32;
        let c21 = self.calib.c21 as f32;
        let c30 = self.calib.c30 as f32;
        let c31 = self.calib.c31 as f32;
        let c40 = self.calib.c40 as f32;

        // See section 4.9.1, How to Calculate Compensated Pressure Values, of datasheet
        self.pressure = if self.chip_id == SPL07_003_CHIP_ID {
            c00 + praw_sc * (c10 + praw_sc * (c20 + praw_sc * (c30 + praw_sc * c40)))
                + traw_sc * c01
                + traw_sc * praw_sc * (c11 + praw_sc * (c21 + praw_sc * c31))
        } else {
            c00 + praw_sc * (c10 + praw_sc * (c20 + praw_sc * c30))
                + traw_sc * c01
                + traw_sc * praw_sc * (c11 + praw_sc * c21)
        };

        let c0 = self.calib.c0 as f32;
        let c1 = self.calib.c1 as f32;

        // See section 4.9.2, How to Calculate Compensated Temperature Values, of datasheet
        self.temperature = c0 * 0.5 + c1 * traw_sc;

        true
    }

    /// C: src/main/drivers/barometer/barometer_dps310.c:308
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        *pressure = self.pressure as i32;
        // to centidegrees
        *temperature = (self.temperature * 100.0) as i32;
    }
}

impl Dps310 {
    /// C: src/main/drivers/barometer/barometer_dps310.c:432
    pub fn is_spl07_003(&self) -> bool {
        self.chip_id == SPL07_003_CHIP_ID
    }
}
