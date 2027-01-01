// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_bmp388.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const BMP388_MAX_SPI_CLK_HZ: u32 = 10_000_000;
const BMP388_I2C_ADDR: u8 = 0x76;
const BMP388_CHIP_ID_BMP3: u8 = 0x50;
const BMP388_CHIP_ID_BMP390: u8 = 0x60;

const BMP388_CHIP_ID_REG: u8 = 0x00;
const BMP388_PWR_CTRL_REG: u8 = 0x1B;
const BMP388_OSR_REG: u8 = 0x1C;
const BMP388_DATA_0_REG: u8 = 0x04;
const BMP388_DATA_FRAME_SIZE: usize = 6;
const BMP388_TRIMMING_NVM_PAR_T1_LSB_REG: u8 = 0x31;
const BMP388_TRIMMING_DATA_LENGTH: usize = 21;

const BMP388_MODE_FORCED: u8 = 0x01;
/// 8-fach
const BMP388_PRESSURE_OSR: u8 = 0x03;
/// 1-fach
const BMP388_TEMPERATURE_OSR: u8 = 0x00;
const BMP388_OSR_P_BIT: u8 = 0;
const BMP388_OSR4_T_BIT: u8 = 3;
const BMP388_OSR_P_MASK: u8 = 0x03;
const BMP388_OSR4_T_MASK: u8 = 0x38;

// See datasheet 3.9.2 "Measurement rate in forced mode and normal mode"
const UP_DELAY: u32 = 234
    + 392
    + (1u32 << (BMP388_PRESSURE_OSR + 1)) * 2000
    + 313
    + (1u32 << (BMP388_TEMPERATURE_OSR + 1)) * 2000;

pub struct Bmp388 {
    // Kalibrierung (bmp388_calib_param_t, 21 Bytes)
    t1: u16,
    t2: u16,
    t3: i8,
    p1: i16,
    p2: i16,
    p3: i8,
    p4: i8,
    p5: u16,
    p6: u16,
    p7: i8,
    p8: i8,
    p9: i16,
    p10: i8,
    p11: i8,
    // Uncompensierte Werte
    up: u32,
    ut: u32,
    /// Wird in der Temperaturkompensation gesetzt, für die Druckrechnung needed.
    t_lin: i64,
    /// 6 Datenbytes + 1 Dummy-Byte für SPI.
    sensor_data: [u8; BMP388_DATA_FRAME_SIZE + 1],
    /// 0 bei I2C, 1 bei SPI (Dummy-Byte vor den Daten).
    sensor_offset: usize,
}

fn known(chip_id: u8) -> bool {
    chip_id == BMP388_CHIP_ID_BMP3 || chip_id == BMP388_CHIP_ID_BMP390
}

/// C: src/main/drivers/barometer/barometer_bmp388.c:186
fn read_register_buffer<B: DeviceBus>(bus: &mut B, reg: u8, data: &mut [u8]) -> bool {
    if bus.kind() == BusKind::Spi {
        // dummy byte is returned first on BMP3xx read
        let len = data.len();
        let mut buf = [0u8; BMP388_TRIMMING_DATA_LENGTH + 1];
        let ret = bus.read_regs(reg, &mut buf[..len + 1]);
        if ret {
            data.copy_from_slice(&buf[1..len + 1]);
        }
        ret
    } else {
        bus.read_regs(reg, data)
    }
}

/// C: src/main/drivers/barometer/barometer_bmp388.c:240
fn begin_forced_measurement<B: DeviceBus>(bus: &mut B) -> bool {
    // enable pressure measurement, temperature measurement, set power mode and start sampling
    let mode = BMP388_MODE_FORCED << 4 | 1 << 1 | 1 << 0;
    bus.start_write(BMP388_PWR_CTRL_REG, mode)
}

impl Bmp388 {
    fn from_calibration(c: &[u8; BMP388_TRIMMING_DATA_LENGTH], sensor_offset: usize) -> Self {
        let u16_at = |i: usize| u16::from_le_bytes([c[i], c[i + 1]]);
        let i16_at = |i: usize| i16::from_le_bytes([c[i], c[i + 1]]);
        Self {
            t1: u16_at(0),
            t2: u16_at(2),
            t3: c[4] as i8,
            p1: i16_at(5),
            p2: i16_at(7),
            p3: c[9] as i8,
            p4: c[10] as i8,
            p5: u16_at(11),
            p6: u16_at(13),
            p7: c[15] as i8,
            p8: c[16] as i8,
            p9: i16_at(17),
            p10: c[19] as i8,
            p11: c[20] as i8,
            up: 0,
            ut: 0,
            t_lin: 0,
            sensor_data: [0; BMP388_DATA_FRAME_SIZE + 1],
            sensor_offset,
        }
    }

    /// Temperatur in 0,01 °C; `t_lin` trägt den genauen Wert zur Druckrechnung.
    ///
    /// C-FIX(F-034): In C läuft `uncomp_temperature - 256 * T1` in `uint32_t` über,
    /// wenn die Temperatur unter 0 °C liegt. Hier in `i64` gerechnet.
    /// Ab `256 * T1` ist alles bitgleich zum C.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp388.c:379
    fn compensate_temperature(&mut self, uncomp_temperature: u32) -> i64 {
        // C-FIX(F-034): Subtraktion in i64 statt uint32_t
        let partial_data1 = (uncomp_temperature as i64) - (256 * self.t1 as i64);
        // partial_data1 bis 3 sind in C uint64_t
        let pd1 = partial_data1 as u64;
        let partial_data2 = (self.t2 as u64).wrapping_mul(pd1);
        let partial_data3 = pd1.wrapping_mul(pd1);
        let partial_data4 = (partial_data3 as i64).wrapping_mul(self.t3 as i64);
        let partial_data5 =
            ((partial_data2.wrapping_mul(262144)) as i64).wrapping_add(partial_data4);
        let partial_data6 = partial_data5 / 4294967296;
        self.t_lin = partial_data6;
        (partial_data6 * 25) / 16384
    }

    /// Druck in Pa * 100.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp388.c:402
    fn compensate_pressure(&self, uncomp_pressure: u32) -> u64 {
        let t_lin = self.t_lin;
        let up = uncomp_pressure as i64;
        let mut partial_data1 = t_lin.wrapping_mul(t_lin);
        let mut partial_data2 = partial_data1 / 64;
        let mut partial_data3 = (partial_data2.wrapping_mul(t_lin)) / 256;
        let mut partial_data4 = ((self.p8 as i64).wrapping_mul(partial_data3)) / 32;
        let mut partial_data5 = ((self.p7 as i64).wrapping_mul(partial_data1)).wrapping_mul(16);
        let mut partial_data6 = ((self.p6 as i64).wrapping_mul(t_lin)).wrapping_mul(4194304);
        let offset = (self.p5 as i64)
            .wrapping_mul(140737488355328)
            .wrapping_add(partial_data4)
            .wrapping_add(partial_data5)
            .wrapping_add(partial_data6);

        partial_data2 = ((self.p4 as i64).wrapping_mul(partial_data3)) / 32;
        partial_data4 = ((self.p3 as i64).wrapping_mul(partial_data1)).wrapping_mul(4);
        partial_data5 = ((self.p2 as i64).wrapping_sub(16384))
            .wrapping_mul(t_lin)
            .wrapping_mul(2097152);
        let sensitivity = ((self.p1 as i64).wrapping_sub(16384))
            .wrapping_mul(70368744177664)
            .wrapping_add(partial_data2)
            .wrapping_add(partial_data4)
            .wrapping_add(partial_data5);

        partial_data1 = (sensitivity / 16777216).wrapping_mul(up);
        partial_data2 = (self.p10 as i64).wrapping_mul(t_lin);
        partial_data3 = partial_data2.wrapping_add(65536i64.wrapping_mul(self.p9 as i64));
        partial_data4 = (partial_data3.wrapping_mul(up)) / 8192;
        partial_data5 = (partial_data4.wrapping_mul(up)) / 512;
        partial_data6 = ((uncomp_pressure as u64).wrapping_mul(uncomp_pressure as u64)) as i64;
        partial_data2 = ((self.p11 as i64).wrapping_mul(partial_data6)) / 65536;
        partial_data3 = (partial_data2.wrapping_mul(up)) / 128;
        partial_data4 = (offset / 4)
            .wrapping_add(partial_data1)
            .wrapping_add(partial_data5)
            .wrapping_add(partial_data3);
        ((partial_data4 as u64).wrapping_mul(25)) / 1099511627776u64
    }
}

impl BaroDriver for Bmp388 {
    /// C: src/main/drivers/barometer/barometer_bmp388.c:247
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(20);

        // bmp388BusInit: Bei SPI CS und Takt setzen
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(BMP388_MAX_SPI_CLK_HZ);
        }

        let mut default_address_applied = false;
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            // Default address for BMP388
            bus.set_address(BMP388_I2C_ADDR);
            default_address_applied = true;
        }

        // dummy byte is returned first on BMP3xx read
        let sensor_offset = if bus.kind() == BusKind::Spi { 1 } else { 0 };

        let mut chip_id = [0u8];
        read_register_buffer(bus, BMP388_CHIP_ID_REG, &mut chip_id);

        if !known(chip_id[0]) {
            // bmp388BusDeinit
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address_applied {
                bus.set_address(0);
            }
            return None;
        }

        // Interruptpin entfällt (kein Pin angeschlossen)

        // read calibration
        let mut cal = [0u8; BMP388_TRIMMING_DATA_LENGTH];
        read_register_buffer(bus, BMP388_TRIMMING_NVM_PAR_T1_LSB_REG, &mut cal);

        // set oversampling
        let osr = ((BMP388_PRESSURE_OSR << BMP388_OSR_P_BIT) & BMP388_OSR_P_MASK)
            | ((BMP388_TEMPERATURE_OSR << BMP388_OSR4_T_BIT) & BMP388_OSR4_T_MASK);
        bus.write_reg(BMP388_OSR_REG, osr);

        begin_forced_measurement(bus);

        // Warten bis der Bus frei ist
        while bus.busy(&mut false) {}

        Some(Self::from_calibration(&cal, sensor_offset))
    }

    fn combined_read(&self) -> bool {
        false
    }
    fn ut_delay(&self) -> u32 {
        0
    }
    fn up_delay(&self) -> u32 {
        UP_DELAY
    }

    // Die Temperatur kommt mit dem Druck. Dummy-Funktionen wie in C.
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp388.c:351
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        begin_forced_measurement(bus)
    }

    /// C: src/main/drivers/barometer/barometer_bmp388.c:357
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        let len = (BMP388_DATA_FRAME_SIZE + self.sensor_offset) as u8;
        bus.start_read(BMP388_DATA_0_REG, len)
    }

    /// C: src/main/drivers/barometer/barometer_bmp388.c:367
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        let len = BMP388_DATA_FRAME_SIZE + self.sensor_offset;
        // Bytes des Start-Lesens holen; bei false bleibt der alte Inhalt (wie in C)
        bus.finish_read(&mut self.sensor_data[..len]);
        let s = &self.sensor_data[self.sensor_offset..];
        self.up = s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16;
        self.ut = s[3] as u32 | (s[4] as u32) << 8 | (s[5] as u32) << 16;
        true
    }

    /// C: src/main/drivers/barometer/barometer_bmp388.c:446
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        let t = self.compensate_temperature(self.ut);
        let p = self.compensate_pressure(self.up);
        *pressure = (p / 100) as i32;
        *temperature = t as i32;
    }
}
