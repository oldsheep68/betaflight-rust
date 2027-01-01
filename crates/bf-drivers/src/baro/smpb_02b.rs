// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_2smpb_02b.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const BARO_2SMBP_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const BARO_2SMBP_I2C_ADDRESS: u8 = 0x70;
const BARO_2SMBP_CHIP_ID: u8 = 0x5C;

const REG_CHIP_ID: u8 = 0xD1;

const REG_COE_PR11: u8 = 0xA0;
const REG_COE_PR21: u8 = 0xA3;
const REG_COE_PR31: u8 = 0xA5;
const REG_COE_TEMP11: u8 = 0xA7;
const REG_COE_TEMP21: u8 = 0xA9;
const REG_COE_TEMP31: u8 = 0xAB;
const REG_COE_PTAT11: u8 = 0xAD;
const REG_COE_PTAT21: u8 = 0xB1;
const REG_COE_PTAT31: u8 = 0xB3;

const REG_IIR_CNT: u8 = 0xF1;
const REG_CTRL_MEAS: u8 = 0xF4;
const REG_PRESS_TXD2: u8 = 0xF7;

// Value for CTRL_MEAS with 4x temperature averaging, 32x pressure, forced mode
const REG_CLT_MEAS_VAL_TAVG4X_PAVG32X_FORCED: u8 = (0x03 << 5) | (0x05 << 2) | 0x01;

// IIR coefficient setting 8x
const REG_IIR_CNT_VAL_8X: u8 = 0x03;

const DATA_FRAME_SIZE: usize = 6;
const DETECTION_MAX_RETRY_COUNT: usize = 5;
// measurement takes 33.7 ms with 4x / 32x averaging
const UP_DELAY: u32 = 35000;

/// Ein erkannter 2SMPB-02B. Die `static`-Variablen des C-Treibers (`baroState`, `baroDataBuf`)
/// liegen hier als Felder; `detect` legt sie mit den C-Startwerten (0) an.
/// Die Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`) entfallen: Es ist kein Pin angeschlossen,
/// und `busDeviceRegister` entfällt.
pub struct Smpb02b {
    // calibrationCoefficients_t
    aa: f32,
    ba: f32,
    ca: i32,
    ap: f32,
    bp: f32,
    cp: i32,
    at: f32,
    bt: f32,
    ct: f32,
    // baroState_t
    /// Pa
    pressure: f32,
    /// DegC
    temperature: f32,
    // baroDataBuf
    data: [u8; DATA_FRAME_SIZE],
}

impl Smpb02b {
    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:102
    fn read_signed_register<B: DeviceBus>(bus: &mut B, reg: u8, n: usize) -> i32 {
        // C liest in einen nicht vorbelegten Puffer; hier mit 0 vorbelegt.
        let mut buf = [0u8; 3];
        let n = n.min(buf.len());
        bus.read_regs(reg, &mut buf[..n]);

        let mut raw = 0u32;
        for (i, b) in buf.iter().take(n).enumerate() {
            raw = raw.wrapping_add((*b as u32) << (8 * (n - i - 1)));
        }

        // 2's complement
        if n > 0 && raw & (1u32 << (8 * n - 1)) != 0 {
            // Negative
            (raw as i32) - (1i32 << (8 * n))
        } else {
            raw as i32
        }
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:123
    fn signed24(b: [u8; 3]) -> i32 {
        let [b0, b1, b2] = b;
        (((u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2)).wrapping_sub(1 << 23))
            as i32
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:132
    ///
    /// Note: Chip reset causes I2C error due missing ACK. This causes interrupt based read
    /// (busReadRegisterBufferStart) to not work (read stops due to error flags).
    /// It works fine without chip reset. No need to write IO_SETUP register: default values are fine.
    /// C: `deviceConfigure` liefert immer `true`.
    fn configure<B: DeviceBus>(&mut self, bus: &mut B) {
        // Read calibration coefficients and scale them
        self.aa = (4.2e-4 * Self::read_signed_register(bus, REG_COE_PTAT31, 2) as f32) / 32767.0;
        self.ba =
            (8.0 * Self::read_signed_register(bus, REG_COE_PTAT21, 2) as f32) / 32767.0 - 1.6e2;
        self.ca = Self::read_signed_register(bus, REG_COE_PTAT11, 3);
        self.ap = (3.0e-5 * Self::read_signed_register(bus, REG_COE_PR31, 2) as f32) / 32767.0;
        // C-FIX(F-039): C rechnet (10 * wert) / 32767 ganzzahlig, hier in f32.
        self.bp =
            (10.0 * Self::read_signed_register(bus, REG_COE_PR21, 2) as f32) / 32767.0 + 3.0e1;
        self.cp = Self::read_signed_register(bus, REG_COE_PR11, 3);
        self.at = (8.0e-11 * Self::read_signed_register(bus, REG_COE_TEMP31, 2) as f32) / 32767.0;
        self.bt =
            (1.6e-6 * Self::read_signed_register(bus, REG_COE_TEMP21, 2) as f32) / 32767.0 - 6.6e-6;
        self.ct =
            (8.5e-3 * Self::read_signed_register(bus, REG_COE_TEMP11, 2) as f32) / 32767.0 + 4.0e-2;

        // Configure IIR filter
        bus.write_reg(REG_IIR_CNT, REG_IIR_CNT_VAL_8X);
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:159
    fn device_detect<B: DeviceBus>(bus: &mut B) -> bool {
        for _ in 0..DETECTION_MAX_RETRY_COUNT {
            if bus.read_reg(REG_CHIP_ID) == BARO_2SMBP_CHIP_ID {
                return true;
            }
            bus.delay_ms(50);
        }
        false
    }
}

impl BaroDriver for Smpb02b {
    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:279
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        // deviceInit: ohne angeschlossene Pins entfallen die IO-Zugriffe; SPI gets highest clock.
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(BARO_2SMBP_MAX_SPI_CLK_HZ);
        }

        let mut default_address = false;
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(BARO_2SMBP_I2C_ADDRESS);
            default_address = true;
        }

        if !Self::device_detect(bus) {
            // busDeviceDeInit
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address {
                bus.set_address(0);
            }
            return None;
        }

        // Startwerte wie in C (statische Variablen sind mit 0 initialisiert).
        let mut s = Self {
            aa: 0.0,
            ba: 0.0,
            ca: 0,
            ap: 0.0,
            bp: 0.0,
            cp: 0,
            at: 0.0,
            bt: 0.0,
            ct: 0.0,
            pressure: 0.0,
            temperature: 0.0,
            data: [0; DATA_FRAME_SIZE],
        };
        s.configure(bus);
        Some(s)
    }

    // C setzt `combined_read` nicht; die Temperatur wird mit dem Druck gelesen.
    fn combined_read(&self) -> bool {
        false
    }
    fn ut_delay(&self) -> u32 {
        0
    }
    fn up_delay(&self) -> u32 {
        UP_DELAY
    }

    // these are dummies, temperature is read with pressure
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:202
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // start a forced measurement (blocking write wie in C)
        bus.write_reg(REG_CTRL_MEAS, REG_CLT_MEAS_VAL_TAVG4X_PAVG32X_FORCED)
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:208
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Wie in C holt busBusy auch hier die Bytes eines noch laufenden Lesezugriffs
        // nach baroDataBuf, bevor b2smpbReadUP ein neues Lesen beginnt.
        bus.finish_read(&mut self.data);

        // Start reading temperature and pressure data
        bus.start_read(REG_PRESS_TXD2, DATA_FRAME_SIZE as u8)
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:218
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }

        // In C holt busBusy die Bytes des laufenden Lesezugriffs nach baroDataBuf;
        // fehlt der Zugriff, gilt wie dort der alte Inhalt.
        bus.finish_read(&mut self.data);
        let [p0, p1, p2, t0, t1, t2] = self.data;

        // Calculate compensated temperature
        let dtp = Self::signed24([t0, t1, t2]);

        let tmp = self.ba * self.ba;
        let tr = (-self.ba - libm::sqrtf(tmp - 4.0 * self.aa * (self.ca - dtp) as f32))
            / (2.0 * self.aa);
        self.temperature = tr / 256.0;

        // Calculate raw pressure
        let dtp = Self::signed24([p0, p1, p2]);

        let tmp = self.bp * self.bp;
        let pl =
            (libm::sqrtf(tmp - 4.0 * self.ap * (self.cp - dtp) as f32) - self.bp) / (2.0 * self.ap);

        // Calculate temperature compensated pressure
        let tmp = tr * tr;
        self.pressure = pl / (self.at * tmp + self.bt * tr + self.ct + 1.0);

        true
    }

    /// C: src/main/drivers/barometer/barometer_2smpb_02b.c:268
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        *pressure = self.pressure as i32;
        *temperature = (self.temperature * 100.0) as i32; // to centidegrees
    }
}
