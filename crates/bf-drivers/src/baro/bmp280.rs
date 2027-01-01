// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_bmp280.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const BMP280_MAX_SPI_CLK_HZ: u32 = 10_000_000;
const BMP280_I2C_ADDR: u8 = 0x76;
const BMP280_DEFAULT_CHIP_ID: u8 = 0x58;
const BME280_DEFAULT_CHIP_ID: u8 = 0x60;

const BMP280_CHIP_ID_REG: u8 = 0xD0;
const BMP280_CTRL_MEAS_REG: u8 = 0xF4;
const BMP280_PRESSURE_MSB_REG: u8 = 0xF7;
const BMP280_TEMPERATURE_CALIB_DIG_T1_LSB_REG: u8 = 0x88;
const BMP280_CALIB_LENGTH: usize = 24;
const BMP280_DATA_FRAME_SIZE: usize = 6;

const BMP280_FORCED_MODE: u8 = 0x01;
/// 8-fach
const BMP280_PRESSURE_OSR: u8 = 0x04;
/// 1-fach
const BMP280_TEMPERATURE_OSR: u8 = 0x01;
const BMP280_MODE: u8 = BMP280_PRESSURE_OSR << 2 | BMP280_TEMPERATURE_OSR << 5 | BMP280_FORCED_MODE;

// Zeiten in 1/16 ms
const T_INIT_MAX: u32 = 20;
const T_MEASURE_PER_OSRS_MAX: u32 = 37;
const T_SETUP_PRESSURE_MAX: u32 = 10;
const UP_DELAY: u32 = (T_INIT_MAX
    + T_MEASURE_PER_OSRS_MAX
        * (((1 << BMP280_TEMPERATURE_OSR) >> 1) + ((1 << BMP280_PRESSURE_OSR) >> 1))
    + T_SETUP_PRESSURE_MAX)
    .div_ceil(16)
    * 1000;

pub struct Bmp280 {
    t1: u16,
    /// T2, T3
    t: [i16; 2],
    p1: u16,
    /// P2 bis P9
    p: [i16; 8],
    t_fine: i32,
    up: i32,
    ut: i32,
    sensor_data: [u8; BMP280_DATA_FRAME_SIZE],
    sample_valid: bool,
}

fn known(chip_id: u8) -> bool {
    chip_id == BMP280_DEFAULT_CHIP_ID || chip_id == BME280_DEFAULT_CHIP_ID
}

impl Bmp280 {
    fn from_calibration(c: &[u8; BMP280_CALIB_LENGTH]) -> Self {
        let word = |i: usize| {
            u16::from_le_bytes([
                c.get(2 * i).copied().unwrap_or(0),
                c.get(2 * i + 1).copied().unwrap_or(0),
            ])
        };
        Self {
            t1: word(0),
            t: core::array::from_fn(|i| word(1 + i) as i16),
            p1: word(3),
            p: core::array::from_fn(|i| word(4 + i) as i16),
            t_fine: 0,
            up: 0,
            ut: 0,
            sensor_data: [0; BMP280_DATA_FRAME_SIZE],
            sample_valid: false,
        }
    }

    /// Temperatur in 0,01 °C; `t_fine` trägt den genauen Wert zur Druckrechnung.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp280.c:272
    fn compensate_temperature(&mut self, adc_t: i32) -> i32 {
        let t1 = i32::from(self.t1);
        let [t2, t3] = self.t.map(i32::from);
        let var1 = ((adc_t >> 3) - (t1 << 1)).wrapping_mul(t2) >> 11;
        let d = (adc_t >> 4) - t1;
        let var2 = (d.wrapping_mul(d) >> 12).wrapping_mul(t3) >> 14;
        self.t_fine = var1.wrapping_add(var2);
        self.t_fine.wrapping_mul(5).wrapping_add(128) >> 8
    }

    /// Druck in Pa mit 8 Nachkommabits.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp280.c:286
    fn compensate_pressure(&self, adc_p: i32) -> u32 {
        let p1 = i64::from(self.p1);
        let [p2, p3, p4, p5, p6, p7, p8, p9] = self.p.map(i64::from);
        let mut var1 = i64::from(self.t_fine) - 128_000;
        let mut var2 = var1.wrapping_mul(var1).wrapping_mul(p6);
        var2 = var2.wrapping_add(var1.wrapping_mul(p5) << 17);
        var2 = var2.wrapping_add(p4 << 35);
        var1 = (var1.wrapping_mul(var1).wrapping_mul(p3) >> 8)
            .wrapping_add(var1.wrapping_mul(p2) << 12);
        var1 = (1i64 << 47).wrapping_add(var1).wrapping_mul(p1) >> 33;
        if var1 == 0 {
            return 0;
        }
        let mut p = i64::from(1_048_576 - adc_p);
        p = (p << 31)
            .wrapping_sub(var2)
            .wrapping_mul(3125)
            .wrapping_div(var1);
        var1 = p9.wrapping_mul(p >> 13).wrapping_mul(p >> 13) >> 25;
        var2 = p8.wrapping_mul(p) >> 19;
        p = (p.wrapping_add(var1).wrapping_add(var2) >> 8).wrapping_add(p7 << 4);
        p as u32
    }
}

impl BaroDriver for Bmp280 {
    /// C: src/main/drivers/barometer/barometer_bmp280.c:144
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(20);
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(BMP280_MAX_SPI_CLK_HZ);
        }
        let default_address = bus.kind() == BusKind::I2c && bus.address() == 0;
        if default_address {
            bus.set_address(BMP280_I2C_ADDR);
        }
        let mut chip_id = [0u8];
        bus.read_regs(BMP280_CHIP_ID_REG, &mut chip_id);
        if !known(chip_id[0]) && default_address {
            // Manche Module legen SDO an VDD, dann gilt 0x77.
            bus.set_address(0x77);
            chip_id = [0];
            bus.read_regs(BMP280_CHIP_ID_REG, &mut chip_id);
        }
        if !known(chip_id[0]) {
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address {
                bus.set_address(0);
            }
            return None;
        }
        let mut calibration = [0u8; BMP280_CALIB_LENGTH];
        bus.read_regs(BMP280_TEMPERATURE_CALIB_DIG_T1_LSB_REG, &mut calibration);
        bus.write_reg(BMP280_CTRL_MEAS_REG, BMP280_MODE);
        Some(Self::from_calibration(&calibration))
    }

    fn combined_read(&self) -> bool {
        true
    }
    fn ut_delay(&self) -> u32 {
        0
    }
    fn up_delay(&self) -> u32 {
        UP_DELAY
    }

    // Die Temperatur kommt mit dem Druck.
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp280.c:225
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        bus.start_write(BMP280_CTRL_MEAS_REG, BMP280_MODE)
    }

    /// C: src/main/drivers/barometer/barometer_bmp280.c:232
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        let started = bus.start_read(BMP280_PRESSURE_MSB_REG, BMP280_DATA_FRAME_SIZE as u8);
        if started {
            self.sample_valid = false;
        }
        started
    }

    /// C: src/main/drivers/barometer/barometer_bmp280.c:246
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        let mut error = false;
        if bus.busy(&mut error) {
            return false;
        }
        if error {
            return true;
        }
        bus.finish_read(&mut self.sensor_data);
        let [p0, p1, p2, t0, t1, t2] = self.sensor_data.map(i32::from);
        self.up = p0 << 12 | p1 << 4 | p2 >> 4;
        self.ut = t0 << 12 | t1 << 4 | t2 >> 4;
        self.sample_valid = true;
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp280.c:307
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        if !self.sample_valid {
            *pressure = 0;
            return;
        }
        *temperature = self.compensate_temperature(self.ut);
        *pressure = (self.compensate_pressure(self.up) / 256) as i32;
    }
}
