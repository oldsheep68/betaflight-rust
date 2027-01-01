// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_bmp085.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const BMP085_I2C_ADDR: u8 = 0x77;
const BMP085_CHIP_ID: u8 = 0x55;
const BMP085_CHIP_ID_REG: u8 = 0xD0;
const BMP085_VERSION_REG: u8 = 0xD1;
const BMP085_PROM_START__ADDR: u8 = 0xAA;
const BMP085_PROM_DATA__LEN: usize = 22;
/// Temperaturmessung
const BMP085_T_MEASURE: u8 = 0x2E;
/// Druckmessung
const BMP085_P_MEASURE: u8 = 0x34;
const BMP085_CTRL_MEAS_REG: u8 = 0xF4;
const BMP085_ADC_OUT_MSB_REG: u8 = 0xF6;
const BMP085_DATA_TEMP_SIZE: usize = 2;
const BMP085_DATA_PRES_SIZE: usize = 3;
const BMP085_DATA_FRAME_SIZE: usize = 3;

const SMD500_PARAM_MG: i32 = 3038;
const SMD500_PARAM_MH: i32 = -7357;
const SMD500_PARAM_MI: i32 = 3791;

/// 1,5 ms Reserve laut Datenblatt (4,5 ms T-Umwandlungszeit)
const UT_DELAY: u32 = 6000;
/// 6000+21000: 1,5 ms Reserve (25,5 ms P-Umwandlungszeit bei OSS=3)
const UP_DELAY: u32 = 27000;

/// Ein erkannter BMP085/BMP180. Die `static`-Variablen des C-Treibers liegen hier als Felder;
/// `isEOCConnected` und `isConversionComplete` entfallen, weil ohne angeschlossene EOC-Leitung
/// immer `false` gilt, und `bmp085InitDone`, weil `detect` nur einmal erfolgreich läuft.
pub struct Bmp085 {
    ac1: i16,
    ac2: i16,
    ac3: i16,
    ac4: u16,
    ac5: u16,
    ac6: u16,
    b1: i16,
    b2: i16,
    mc: i16,
    md: i16,
    param_b5: i32,
    oversampling_setting: i16,
    sensor_data: [u8; BMP085_DATA_FRAME_SIZE],
    ut: u16,
    up: u32,
}

impl Bmp085 {
    /// C: src/main/drivers/barometer/barometer_bmp085.c:361
    fn from_prom(p: &[u8; BMP085_PROM_DATA__LEN]) -> Self {
        // In C big-endian: data[0] << 8 | data[1], in int16_t bzw. uint16_t gespeichert.
        let word = |i: usize| {
            u16::from_be_bytes([
                p.get(i).copied().unwrap_or(0),
                p.get(i + 1).copied().unwrap_or(0),
            ])
        };
        Self {
            ac1: word(0) as i16,
            ac2: word(2) as i16,
            ac3: word(4) as i16,
            ac4: word(6),
            ac5: word(8),
            ac6: word(10),
            b1: word(12) as i16,
            b2: word(14) as i16,
            // MB (Wort 8) wird in C gespeichert, aber nie gelesen.
            mc: word(18) as i16,
            md: word(20) as i16,
            param_b5: 0,
            oversampling_setting: 3,
            sensor_data: [0; BMP085_DATA_FRAME_SIZE],
            ut: 0,
            up: 0,
        }
    }

    /// Temperatur in 0,01 °C; `param_b5` trägt den genauen Wert zur Druckrechnung.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp085.c:223
    fn get_temperature(&mut self, ut: u32) -> i32 {
        let x1 =
            ((ut as i32).wrapping_sub(i32::from(self.ac6))).wrapping_mul(i32::from(self.ac5)) >> 15;
        let x2 = (i32::from(self.mc) << 11)
            .checked_div(x1.wrapping_add(i32::from(self.md)))
            .unwrap_or(0);
        self.param_b5 = x1.wrapping_add(x2);
        self.param_b5.wrapping_mul(10).wrapping_add(8) >> 4
    }

    /// Druck in Pa.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp085.c:236
    fn get_pressure(&self, up: u32) -> i32 {
        let b6 = self.param_b5.wrapping_sub(4000);
        // *****calculate B3************
        let x1 = b6.wrapping_mul(b6) >> 12;
        let x1 = x1.wrapping_mul(i32::from(self.b2)) >> 11;
        let x2 = i32::from(self.ac2).wrapping_mul(b6) >> 11;
        let x3 = x1.wrapping_add(x2);
        let b3 = (i32::from(self.ac1) * 4)
            .wrapping_add(x3)
            .wrapping_shl(self.oversampling_setting as u32)
            .wrapping_add(2)
            >> 2;

        // *****calculate B4************
        let x1 = i32::from(self.ac3).wrapping_mul(b6) >> 13;
        let x2 = i32::from(self.b1).wrapping_mul(b6.wrapping_mul(b6) >> 12) >> 16;
        let x3 = x1.wrapping_add(x2).wrapping_add(2) >> 2;
        let b4 = u32::from(self.ac4).wrapping_mul(x3.wrapping_add(32768) as u32) >> 15;

        let b7 = up
            .wrapping_sub(b3 as u32)
            .wrapping_mul(50000i32.wrapping_shr(self.oversampling_setting as u32) as u32);
        let mut pressure = if b7 < 0x8000_0000 {
            ((b7 << 1).checked_div(b4).unwrap_or(0)) as i32
        } else {
            ((b7.checked_div(b4).unwrap_or(0)) << 1) as i32
        };

        let x1 = pressure >> 8;
        let x1 = x1.wrapping_mul(x1);
        let x1 = x1.wrapping_mul(SMD500_PARAM_MG) >> 16;
        let x2 = pressure.wrapping_mul(SMD500_PARAM_MH) >> 16;
        pressure = pressure.wrapping_add((x1.wrapping_add(x2).wrapping_add(SMD500_PARAM_MI)) >> 4); // Druck in Pa
        pressure
    }
}

impl BaroDriver for Bmp085 {
    /// C: src/main/drivers/barometer/barometer_bmp085.c:149
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        // Nur I2C hat eine Adresse; XCLR- und EOC-Einrichtung entfallen ohne Pins.
        bus.delay_ms(20); // Datenblatt sagt 10 ms, wir sind vorsichtig mit 20.
        let default_address = bus.kind() == BusKind::I2c && bus.address() == 0;
        if default_address {
            bus.set_address(BMP085_I2C_ADDR);
        }
        let mut data = [0u8; 1];
        let ack = bus.read_regs(BMP085_CHIP_ID_REG, &mut data); // Chip-ID lesen
        if ack && data[0] == BMP085_CHIP_ID {
            // ML-/AL-Version: in C gespeichert, aber nirgends gelesen.
            bus.read_regs(BMP085_VERSION_REG, &mut data);
            let mut prom = [0u8; BMP085_PROM_DATA__LEN];
            // Die Rückgabe ignoriert C; bleibt der Lesezugriff ohne Antwort,
            // steht in C uninitialisierter Stack-Inhalt, hier bleiben Nullen. C-FIX(F-052)
            bus.read_regs(BMP085_PROM_START__ADDR, &mut prom);
            return Some(Self::from_prom(&prom));
        }
        if default_address {
            bus.set_address(0);
        }
        None
    }

    fn combined_read(&self) -> bool {
        false
    }
    fn ut_delay(&self) -> u32 {
        UT_DELAY
    }
    fn up_delay(&self) -> u32 {
        UP_DELAY
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:276
    fn start_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        bus.start_write(BMP085_CTRL_MEAS_REG, BMP085_T_MEASURE)
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:283
    fn read_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Der EOC-Zweig in C entfällt: ohne EOC-Leitung ist isEOCConnected immer false.
        bus.start_read(BMP085_ADC_OUT_MSB_REG, BMP085_DATA_TEMP_SIZE as u8)
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:297
    fn get_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // In C holt busBusy die Bytes eines laufenden Lesezugriffs nach sensor_data;
        // fehlt der Zugriff, gilt wie dort der alte Inhalt.
        bus.finish_read(&mut self.sensor_data[..BMP085_DATA_TEMP_SIZE]);
        let [s0, s1, _] = self.sensor_data;
        self.ut = (u16::from(s0) << 8) | u16::from(s1);
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:308
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        let ctrl = (i32::from(BMP085_P_MEASURE))
            .wrapping_add(i32::from(self.oversampling_setting) << 6) as u8;
        bus.start_write(BMP085_CTRL_MEAS_REG, ctrl)
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:319
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        bus.start_read(BMP085_ADC_OUT_MSB_REG, BMP085_DATA_PRES_SIZE as u8)
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:337
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        bus.finish_read(&mut self.sensor_data[..BMP085_DATA_PRES_SIZE]);
        let [s0, s1, s2] = self.sensor_data;
        self.up = ((u32::from(s0) << 16) | (u32::from(s1) << 8) | u32::from(s2))
            .wrapping_shr((8 - i32::from(self.oversampling_setting)) as u32);
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp085.c:349
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        let temp = self.get_temperature(u32::from(self.ut));
        let press = self.get_pressure(self.up);
        *temperature = temp;
        *pressure = press;
    }
}
