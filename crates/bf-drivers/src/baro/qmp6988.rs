// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_qmp6988.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const QMP6988_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const QMP6988_I2C_ADDR: u8 = 0x70;
const QMP6988_DEFAULT_CHIP_ID: u8 = 0x5c;
const QMP6988_CHIP_ID_REG: u8 = 0xD1;

const QMP6988_SET_IIR_REG: u8 = 0xF1;
const QMP6988_CTRL_MEAS_REG: u8 = 0xF4;
const QMP6988_COE_B00_1_REG: u8 = 0xA0;
const QMP6988_PRESSURE_MSB_REG: u8 = 0xF7;
const QMP6988_DATA_FRAME_SIZE: usize = 6;
const QMP6988_PWR_SAMPLE_MODE: u8 = 0x7B;

// configure pressure and temperature oversampling, forced sampling mode
/// 8-fach
const QMP6988_PRESSURE_OSR: u32 = 0x04;
/// 1-fach
const QMP6988_TEMPERATURE_OSR: u32 = 0x01;

// Zeiten in 1/16 ms
const T_INIT_MAX: u32 = 20;
const T_MEASURE_PER_OSRS_MAX: u32 = 37;
const T_SETUP_PRESSURE_MAX: u32 = 10;
const UP_DELAY: u32 = (T_INIT_MAX
    + T_MEASURE_PER_OSRS_MAX
        * (((1 << QMP6988_TEMPERATURE_OSR) >> 1) + ((1 << QMP6988_PRESSURE_OSR) >> 1))
    + T_SETUP_PRESSURE_MAX)
    .div_ceil(16)
    * 1000;

/// C: `qmp6988_cal`, `qmp6988_up`, `qmp6988_ut`, `sensor_data`
pub struct Qmp6988 {
    coe_a0: f32,
    coe_a1: f32,
    coe_a2: f32,
    coe_b00: f32,
    coe_bt1: f32,
    coe_bt2: f32,
    coe_bp1: f32,
    coe_b11: f32,
    coe_bp2: f32,
    coe_b12: f32,
    coe_b21: f32,
    coe_bp3: f32,
    /// Uncompensated pressure
    up: i32,
    /// Uncompensated temperature
    ut: i32,
    sensor_data: [u8; QMP6988_DATA_FRAME_SIZE],
}

impl Qmp6988 {
    /// Temperatur in 0,01 °C, Auflösung wie in C.
    ///
    /// C: src/main/drivers/barometer/barometer_qmp6988.c:334
    pub fn tr(&self) -> f32 {
        let var1 = self.ut.wrapping_sub(1024 * 1024 * 8);
        let var1_f = var1 as f32;
        self.coe_a0 + self.coe_a1 * var1_f + self.coe_a2 * var1_f * var1_f
    }
}

impl BaroDriver for Qmp6988 {
    /// C: src/main/drivers/barometer/barometer_qmp6988.c:135
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(20);
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(QMP6988_MAX_SPI_CLK_HZ);
        }
        let default_address = bus.kind() == BusKind::I2c && bus.address() == 0;
        if default_address {
            bus.set_address(QMP6988_I2C_ADDR);
        }
        let chip_id = bus.read_reg(QMP6988_CHIP_ID_REG);
        if chip_id != QMP6988_DEFAULT_CHIP_ID {
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address {
                bus.set_address(0);
            }
            return None;
        }

        // SetIIR
        bus.write_reg(QMP6988_SET_IIR_REG, 0x05);

        // read OTP
        let mut databuf = [0u8; 25];
        bus.read_regs(QMP6988_COE_B00_1_REG, &mut databuf);

        // algo OTP
        let hw = databuf[0] as u32;
        let lw = databuf[1] as u32;
        let mut temp1 = (hw << 12) | (lw << 4);

        // C-FIX(F-037): Alle zehn 16-Bit-Kalibrierwerte als i16 lesen.
        let coe_bt1_raw = i16::from_be_bytes([databuf[2], databuf[3]]);
        let coe_bt2_raw = i16::from_be_bytes([databuf[4], databuf[5]]);
        let coe_bp1_raw = i16::from_be_bytes([databuf[6], databuf[7]]);
        let coe_b11_raw = i16::from_be_bytes([databuf[8], databuf[9]]);
        let coe_bp2_raw = i16::from_be_bytes([databuf[10], databuf[11]]);
        let coe_b12_raw = i16::from_be_bytes([databuf[12], databuf[13]]);
        let coe_b21_raw = i16::from_be_bytes([databuf[14], databuf[15]]);
        let coe_bp3_raw = i16::from_be_bytes([databuf[16], databuf[17]]);

        let hw = databuf[18] as u32;
        let lw = databuf[19] as u32;
        let mut temp2 = (hw << 12) | (lw << 4);

        let coe_a1_raw = i16::from_be_bytes([databuf[20], databuf[21]]);
        let coe_a2_raw = i16::from_be_bytes([databuf[22], databuf[23]]);

        let hb = databuf[24];

        temp1 |= ((hb & 0xf0) >> 4) as u32;
        let coe_b00_raw: i32 = if temp1 & 0x80000 != 0 {
            (temp1 as i32).wrapping_sub(0x100000)
        } else {
            temp1 as i32
        };

        temp2 |= (hb & 0x0f) as u32;
        let coe_a0_raw: i32 = if temp2 & 0x80000 != 0 {
            (temp2 as i32).wrapping_sub(0x100000)
        } else {
            temp2 as i32
        };

        let coe_a0 = coe_a0_raw as f32 / 16.0;
        let coe_a1 = -6.30E-03 + 4.30E-04 * coe_a1_raw as f32 / 32767.0;
        let coe_a2 = -1.9E-11 + 1.2E-10 * coe_a2_raw as f32 / 32767.0;

        let coe_b00 = coe_b00_raw as f32 / 16.0;
        let coe_bt1 = 1.00E-01 + 9.10E-02 * coe_bt1_raw as f32 / 32767.0;
        let coe_bt2 = 1.20E-08 + 1.20E-06 * coe_bt2_raw as f32 / 32767.0;

        let coe_bp1 = 3.30E-02 + 1.90E-02 * coe_bp1_raw as f32 / 32767.0;
        let coe_b11 = 2.10E-07 + 1.40E-07 * coe_b11_raw as f32 / 32767.0;

        let coe_bp2 = -6.30E-10 + 3.50E-10 * coe_bp2_raw as f32 / 32767.0;
        let coe_b12 = 2.90E-13 + 7.60E-13 * coe_b12_raw as f32 / 32767.0;

        let coe_b21 = 2.10E-15 + 1.20E-14 * coe_b21_raw as f32 / 32767.0;
        let coe_bp3 = 1.30E-16 + 7.90E-17 * coe_bp3_raw as f32 / 32767.0;

        // Set power mode and sample times
        bus.write_reg(QMP6988_CTRL_MEAS_REG, QMP6988_PWR_SAMPLE_MODE);

        Some(Self {
            coe_a0,
            coe_a1,
            coe_a2,
            coe_b00,
            coe_bt1,
            coe_bt2,
            coe_bp1,
            coe_b11,
            coe_bp2,
            coe_b12,
            coe_b21,
            coe_bp3,
            up: 0,
            ut: 0,
            sensor_data: [0; QMP6988_DATA_FRAME_SIZE],
        })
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

    /// C: src/main/drivers/barometer/barometer_qmp6988.c:304
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        bus.write_reg(QMP6988_CTRL_MEAS_REG, QMP6988_PWR_SAMPLE_MODE)
    }

    /// C: src/main/drivers/barometer/barometer_qmp6988.c:310
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        if bus.kind() == BusKind::I2c {
            // C: `busBusy` holt bei I2C die Bytes des vorherigen Start-Lesens.
            bus.finish_read(&mut self.sensor_data);
        }
        let started = bus.start_read(QMP6988_PRESSURE_MSB_REG, QMP6988_DATA_FRAME_SIZE as u8);
        if started && bus.kind() == BusKind::Spi {
            // C: An SPI holt der Bustreiber die Bytes unmittelbar im Start.
            bus.finish_read(&mut self.sensor_data);
        }
        started
    }

    /// C: src/main/drivers/barometer/barometer_qmp6988.c:320
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Die Bytes des Start-Lesens holt der Treiber unmittelbar vor der
        // ersten Verwendung; liefert `finish_read` false, gilt wie in C der
        // alte Inhalt.
        bus.finish_read(&mut self.sensor_data);
        self.up = (self.sensor_data[0] as i32) << 16
            | (self.sensor_data[1] as i32) << 8
            | self.sensor_data[2] as i32;
        self.ut = (self.sensor_data[3] as i32) << 16
            | (self.sensor_data[4] as i32) << 8
            | self.sensor_data[5] as i32;
        true
    }

    /// C: src/main/drivers/barometer/barometer_qmp6988.c:345
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        let tr = self.tr();
        let dp = self.up.wrapping_sub(1024 * 1024 * 8);
        let dp_f = dp as f32;

        let pr = self.coe_b00
            + self.coe_bt1 * tr
            + self.coe_bp1 * dp_f
            + self.coe_b11 * tr * dp_f
            + self.coe_bt2 * tr * tr
            + self.coe_bp2 * dp_f * dp_f
            + self.coe_b12 * dp_f * tr * tr
            + self.coe_b21 * dp_f * dp_f * tr
            + self.coe_bp3 * dp_f * dp_f * dp_f;

        if pr != 0.0 {
            *pressure = pr as i32;
        }
        if tr != 0.0 {
            // C-FIX(F-038): Temperatur in 0,01 °C statt ganzen Grad.
            *temperature = (tr * 100.0 / 256.0) as i32;
        }
    }
}
