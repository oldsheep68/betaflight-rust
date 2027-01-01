// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_bmm350.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const BMM350_I2C_ADDRESS_ADSEL_GND: u8 = 0x14;
const BMM350_I2C_ADDRESS_ADSEL_VDDIO: u8 = 0x15;

const BMM350_REG_CHIP_ID: u8 = 0x00;
const BMM350_REG_PMU_CMD_AGGR_SET: u8 = 0x04;
const BMM350_REG_PMU_CMD_AXIS_EN: u8 = 0x05;
const BMM350_REG_PMU_CMD: u8 = 0x06;
const BMM350_REG_PMU_CMD_STATUS_0: u8 = 0x07;
const BMM350_REG_INT_CTRL: u8 = 0x2E;
const BMM350_REG_MAG_X_XLSB: u8 = 0x31;
const BMM350_REG_OTP_CMD: u8 = 0x50;
const BMM350_REG_OTP_DATA_MSB: u8 = 0x52;
const BMM350_REG_OTP_STATUS: u8 = 0x55;
const BMM350_REG_CMD: u8 = 0x7E;

const BMM350_CHIP_ID: u8 = 0x33;
const BMM350_CMD_SOFTRESET: u8 = 0xB6;

const BMM350_OTP_CMD_DIR_READ: u8 = 0x01 << 5;
const BMM350_OTP_CMD_PWR_OFF_OTP: u8 = 0x04 << 5;
const BMM350_OTP_STATUS_ERROR_MASK: u8 = 0xE0;
const BMM350_OTP_STATUS_CMD_DONE: u8 = 0x01;
const BMM350_OTP_DATA_LENGTH: usize = 32;

const BMM350_OTP_TEMP_OFF_SENS: usize = 0x0D;
const BMM350_OTP_MAG_OFFSET_X: usize = 0x0E;
const BMM350_OTP_MAG_OFFSET_Y: usize = 0x0F;
const BMM350_OTP_MAG_OFFSET_Z: usize = 0x10;
const BMM350_OTP_MAG_SENS_X: usize = 0x10;
const BMM350_OTP_MAG_SENS_Y: usize = 0x11;
const BMM350_OTP_MAG_SENS_Z: usize = 0x11;
const BMM350_OTP_MAG_TCO_X: usize = 0x12;
const BMM350_OTP_MAG_TCO_Y: usize = 0x13;
const BMM350_OTP_MAG_TCO_Z: usize = 0x14;
const BMM350_OTP_MAG_TCS_X: usize = 0x12;
const BMM350_OTP_MAG_TCS_Y: usize = 0x13;
const BMM350_OTP_MAG_TCS_Z: usize = 0x14;
const BMM350_OTP_CROSS_X_Y: usize = 0x15;
const BMM350_OTP_CROSS_Y_X: usize = 0x15;
const BMM350_OTP_CROSS_Z_X: usize = 0x16;
const BMM350_OTP_CROSS_Z_Y: usize = 0x16;
const BMM350_OTP_MAG_DUT_T_0: usize = 0x18;

const BMM350_SENS_CORR_Y: f32 = 0.01;
const BMM350_TCS_CORR_Z: f32 = 0.0001;

const BMM350_PMU_CMD_SUSPEND: u8 = 0x00;
const BMM350_PMU_CMD_NORMAL: u8 = 0x01;
const BMM350_PMU_CMD_UPD_OAE: u8 = 0x02;
const BMM350_PMU_CMD_FGR: u8 = 0x05;
const BMM350_PMU_CMD_BR: u8 = 0x07;

const BMM350_PMU_STATUS_BUSY: u8 = 0x01;
const BMM350_PMU_STATUS_NORMAL: u8 = 0x08;
const BMM350_PMU_STATUS_CMD_MASK: u8 = 0xE0;
const BMM350_PMU_STATUS_CMD_SHIFT: u8 = 5;

const BMM350_ODR_100HZ: u8 = 0x04;
const BMM350_AVERAGING_4: u8 = 0x02 << 4;
const BMM350_AXIS_EN_XYZ: u8 = 0x07;

const BMM350_INT_MODE_PULSED: u8 = 0; // (0 << 0)
const BMM350_INT_POL_ACTIVE_HIGH: u8 = 1 << 1;
const BMM350_INT_OD_PUSHPULL: u8 = 1 << 2;
const BMM350_INT_OUTPUT_DISABLE: u8 = 0; // (0 << 3)
const BMM350_INT_DRDY_EN: u8 = 1 << 7;

const BMM350_I2C_DUMMY_BYTES: usize = 2;
const BMM350_MEAS_BYTES: usize = 12;
const BMM350_BOOT_RETRIES: u32 = 3;
const BMM350_OTP_POLL_TRIES: u32 = 10;

const BMM350_XY_SENSITIVE: f32 = 14.55;
const BMM350_Z_SENSITIVE: f32 = 9.0;
const BMM350_TEMP_SENSITIVE: f32 = 0.00204;
const BMM350_XY_INA_GAIN: f32 = 19.46;
const BMM350_Z_INA_GAIN: f32 = 31.0;
const BMM350_ADC_GAIN: f32 = 1.0 / 1.5;
const BMM350_LUT_GAIN: f32 = 0.714_607_24; // C: 0.714607238769531f, bitgleich
const BMM350_POWER: f32 = 1000000.0 / 1048576.0;

const BMM350_XY_SCALE: f32 =
    BMM350_POWER / (BMM350_XY_SENSITIVE * BMM350_XY_INA_GAIN * BMM350_ADC_GAIN * BMM350_LUT_GAIN);
const BMM350_Z_SCALE: f32 =
    BMM350_POWER / (BMM350_Z_SENSITIVE * BMM350_Z_INA_GAIN * BMM350_ADC_GAIN * BMM350_LUT_GAIN);
const BMM350_TEMP_SCALE: f32 =
    1.0 / (BMM350_TEMP_SENSITIVE * BMM350_ADC_GAIN * BMM350_LUT_GAIN * 1048576.0);

const BMM350_UT_TO_MILLIGAUSS: f32 = 10.0;

/// OTP-Trim einer Einheit. Bleibt genullt, wenn das OTP-Lesen fehlschlägt
/// (das unkompensierte Feld ist weiterhin brauchbar).
///
/// C: `bmm350Comp_t`, `static bmm350Comp_t bmm350Comp`, compass_bmm350.c:171
#[derive(Clone, Copy, Default)]
struct Bmm350Comp {
    offset_x: f32,
    offset_y: f32,
    offset_z: f32,
    offset_temp: f32,
    sensit_x: f32,
    sensit_y: f32,
    sensit_z: f32,
    sensit_temp: f32,
    tco_x: f32,
    tco_y: f32,
    tco_z: f32,
    tcs_x: f32,
    tcs_y: f32,
    tcs_z: f32,
    t0: f32,
    cross_xy: f32,
    cross_yx: f32,
    cross_zx: f32,
    cross_zy: f32,
}

/// Ein 12-Bit-Feld in einem 16-Bit-OTP-Wort vorzeichenerweitern.
///
/// C: src/main/drivers/compass/compass_bmm350.c:283
fn sign_extend12(value: u16) -> f32 {
    (((value << 4) as i16) >> 4) as f32
}

/// Drei Registerbytes zu einer vorzeichenerweiterten 21-Bit-Zahl zusammensetzen.
///
/// C: src/main/drivers/compass/compass_bmm350.c:355
fn assemble21(bytes: [u8; 3]) -> i32 {
    let [b0, b1, b2] = bytes;
    let raw = ((b0 as u32) << 8) | ((b1 as u32) << 16) | ((b2 as u32) << 24);
    (raw as i32) >> 8
}

/// C: `(int16_t)constrain(lrintf(x), INT16_MIN, INT16_MAX)`, compass_bmm350.c:389
fn lrintf_i16(x: f32) -> i16 {
    (libm::rintf(x) as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

pub struct Bmm350 {
    /// C: `static bmm350Comp_t bmm350Comp`, compass_bmm350.c:171
    comp: Bmm350Comp,
    /// C: `static uint8_t buf[BMM350_I2C_DUMMY_BYTES + BMM350_MEAS_BYTES]` in bmm350Read
    buf: [u8; BMM350_I2C_DUMMY_BYTES + BMM350_MEAS_BYTES],
    /// C: `static bool pendingRead = true` in bmm350Read, compass_bmm350.c:479
    pending_read: bool,
    odr_hz: u32,
}

impl Bmm350 {
    /// Register lesen und die zwei bedeutungslosen Bytes verwerfen, die der BMM350 voranstellt.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:176
    fn read_bytes<B: DeviceBus>(bus: &mut B, reg: u8, out: &mut [u8]) -> bool {
        if out.len() > BMM350_MEAS_BYTES {
            return false;
        }
        let mut buf = [0u8; BMM350_MEAS_BYTES + BMM350_I2C_DUMMY_BYTES];
        let n = out.len() + BMM350_I2C_DUMMY_BYTES;
        if !bus.read_regs(reg, &mut buf[..n]) {
            return false;
        }
        out.copy_from_slice(&buf[BMM350_I2C_DUMMY_BYTES..n]);
        true
    }

    /// PMU_CMD_STATUS_0 abfragen, bis der Befehl erledigt ist oder timeoutMs verstrichen sind.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:195
    fn wait_pmu_cmd<B: DeviceBus>(bus: &mut B, cmd: u8, timeout_ms: u32) -> bool {
        for _ in 0..timeout_ms {
            bus.delay_ms(1);

            let mut status = [0u8; 1];
            if !Self::read_bytes(bus, BMM350_REG_PMU_CMD_STATUS_0, &mut status) {
                return false;
            }

            let last_cmd = (status[0] & BMM350_PMU_STATUS_CMD_MASK) >> BMM350_PMU_STATUS_CMD_SHIFT;
            if (status[0] & BMM350_PMU_STATUS_BUSY) == 0 && last_cmd == cmd {
                return true;
            }
        }
        false
    }

    /// PMU-Betriebsart wechseln, zuvor aussetzen, wenn gerade Normal/UPD_OAE läuft.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:217
    fn set_power_mode<B: DeviceBus>(bus: &mut B, mode: u8) -> bool {
        let mut pmu_cmd = [0u8; 1];
        if !Self::read_bytes(bus, BMM350_REG_PMU_CMD, &mut pmu_cmd) {
            return false;
        }

        if pmu_cmd[0] == BMM350_PMU_CMD_NORMAL || pmu_cmd[0] == BMM350_PMU_CMD_UPD_OAE {
            if !bus.write_reg(BMM350_REG_PMU_CMD, BMM350_PMU_CMD_SUSPEND) {
                return false;
            }
            Self::wait_pmu_cmd(bus, BMM350_PMU_CMD_SUSPEND, 6);
        }

        if !bus.write_reg(BMM350_REG_PMU_CMD, mode) {
            return false;
        }

        Self::wait_pmu_cmd(bus, mode, 38)
    }

    /// 32 OTP-Worte für Offset, Empfindlichkeit, TCO/TCS und Cross-Axis-Trim lesen.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:242
    fn read_otp<B: DeviceBus>(bus: &mut B, otp_data: &mut [u16; BMM350_OTP_DATA_LENGTH]) -> bool {
        for (index, slot) in otp_data.iter_mut().enumerate() {
            let index = index as u8;
            if !bus.write_reg(BMM350_REG_OTP_CMD, BMM350_OTP_CMD_DIR_READ | index) {
                return false;
            }

            let mut done = false;
            for _ in 0..BMM350_OTP_POLL_TRIES {
                bus.delay_us(300);

                let mut status = [0u8; 1];
                if !Self::read_bytes(bus, BMM350_REG_OTP_STATUS, &mut status)
                    || (status[0] & BMM350_OTP_STATUS_ERROR_MASK) != 0
                {
                    return false;
                }

                if status[0] & BMM350_OTP_STATUS_CMD_DONE != 0 {
                    done = true;
                    break;
                }
            }

            if !done {
                return false;
            }

            let mut otp_bytes = [0u8; 2];
            if !Self::read_bytes(bus, BMM350_REG_OTP_DATA_MSB, &mut otp_bytes) {
                return false;
            }

            *slot = u16::from_be_bytes(otp_bytes);
        }
        true
    }

    /// OTP-Worte in `comp` entpacken (Layout nach Bosch SensorAPI / ArduPilot).
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:291
    fn parse_otp(&mut self, otp: &[u16; BMM350_OTP_DATA_LENGTH]) {
        let w = |i: usize| otp.get(i).copied().unwrap_or(0);
        let c = &mut self.comp;

        c.offset_x = sign_extend12(w(BMM350_OTP_MAG_OFFSET_X) & 0x0FFF);
        c.offset_y = sign_extend12(
            ((w(BMM350_OTP_MAG_OFFSET_X) & 0xF000) >> 4) + (w(BMM350_OTP_MAG_OFFSET_Y) & 0x00FF),
        );
        c.offset_z = sign_extend12(
            (w(BMM350_OTP_MAG_OFFSET_Y) & 0x0F00) + (w(BMM350_OTP_MAG_OFFSET_Z) & 0x00FF),
        );
        // Bei der i8-Umwandlung zählt nur das untere Byte.
        c.offset_temp = (w(BMM350_OTP_TEMP_OFF_SENS) as u8 as i8) as f32 * (1.0 / 5.0);

        c.sensit_x = ((w(BMM350_OTP_MAG_SENS_X) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 256.0);
        c.sensit_y =
            (w(BMM350_OTP_MAG_SENS_Y) as u8 as i8) as f32 * (1.0 / 256.0) + BMM350_SENS_CORR_Y;
        c.sensit_z = ((w(BMM350_OTP_MAG_SENS_Z) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 256.0);
        c.sensit_temp = ((w(BMM350_OTP_TEMP_OFF_SENS) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 512.0);

        c.tco_x = (w(BMM350_OTP_MAG_TCO_X) as u8 as i8) as f32 * (1.0 / 32.0);
        c.tco_y = (w(BMM350_OTP_MAG_TCO_Y) as u8 as i8) as f32 * (1.0 / 32.0);
        c.tco_z = (w(BMM350_OTP_MAG_TCO_Z) as u8 as i8) as f32 * (1.0 / 32.0);

        c.tcs_x = ((w(BMM350_OTP_MAG_TCS_X) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 16384.0);
        c.tcs_y = ((w(BMM350_OTP_MAG_TCS_Y) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 16384.0);
        c.tcs_z = ((w(BMM350_OTP_MAG_TCS_Z) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 16384.0)
            - BMM350_TCS_CORR_Z;

        c.t0 = (w(BMM350_OTP_MAG_DUT_T_0) as i16) as f32 * (1.0 / 512.0) + 23.0;

        c.cross_xy = (w(BMM350_OTP_CROSS_X_Y) as u8 as i8) as f32 * (1.0 / 800.0);
        c.cross_yx = ((w(BMM350_OTP_CROSS_Y_X) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 800.0);
        c.cross_zx = (w(BMM350_OTP_CROSS_Z_X) as u8 as i8) as f32 * (1.0 / 800.0);
        c.cross_zy = ((w(BMM350_OTP_CROSS_Z_Y) & 0xFF00) >> 8) as i8 as f32 * (1.0 / 800.0);
    }

    /// Bit-Reset, dann Flux-Guide-Reset. Braucht 2,2 µF an CRST.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:324
    fn mag_reset<B: DeviceBus>(bus: &mut B) -> bool {
        let mut status = [0u8; 1];
        if !Self::read_bytes(bus, BMM350_REG_PMU_CMD_STATUS_0, &mut status) {
            return false;
        }

        if status[0] & BMM350_PMU_STATUS_NORMAL != 0 {
            if !bus.write_reg(BMM350_REG_PMU_CMD, BMM350_PMU_CMD_SUSPEND) {
                return false;
            }
            Self::wait_pmu_cmd(bus, BMM350_PMU_CMD_SUSPEND, 6);
        }

        if !bus.write_reg(BMM350_REG_PMU_CMD, BMM350_PMU_CMD_BR)
            || !Self::wait_pmu_cmd(bus, BMM350_PMU_CMD_BR, 19)
        {
            return false;
        }

        if !bus.write_reg(BMM350_REG_PMU_CMD, BMM350_PMU_CMD_FGR)
            || !Self::wait_pmu_cmd(bus, BMM350_PMU_CMD_FGR, 23)
        {
            return false;
        }

        Self::set_power_mode(bus, BMM350_PMU_CMD_NORMAL)
    }

    /// 21-Bit-Rohwerte in kompensierte Milligauss umrechnen.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:365
    fn compensate(
        &self,
        raw_x: i32,
        raw_y: i32,
        raw_z: i32,
        raw_temp: i32,
        mag_data: &mut [i16; 3],
    ) {
        let c = &self.comp;

        let mut magx = raw_x as f32 * BMM350_XY_SCALE;
        let mut magy = raw_y as f32 * BMM350_XY_SCALE;
        let mut magz = raw_z as f32 * BMM350_Z_SCALE;
        let mut temp = (raw_temp as f32 * BMM350_TEMP_SCALE) - 25.49;

        temp = ((1.0 + c.sensit_temp) * temp) + c.offset_temp;

        magx = ((1.0 + c.sensit_x) * magx) + c.offset_x + (c.tco_x * (temp - c.t0));
        magx /= 1.0 + c.tcs_x * (temp - c.t0);

        magy = ((1.0 + c.sensit_y) * magy) + c.offset_y + (c.tco_y * (temp - c.t0));
        magy /= 1.0 + c.tcs_y * (temp - c.t0);

        magz = ((1.0 + c.sensit_z) * magz) + c.offset_z + (c.tco_z * (temp - c.t0));
        magz /= 1.0 + c.tcs_z * (temp - c.t0);

        let denom = 1.0 - c.cross_yx * c.cross_xy;
        let cr_x = (magx - c.cross_xy * magy) / denom;
        let cr_y = (magy - c.cross_yx * magx) / denom;
        let cr_z = magz
            + (magx * (c.cross_yx * c.cross_zy - c.cross_zx)
                - magy * (c.cross_zy - c.cross_xy * c.cross_zx))
                / denom;

        *mag_data = [
            lrintf_i16(cr_x * BMM350_UT_TO_MILLIGAUSS),
            lrintf_i16(cr_y * BMM350_UT_TO_MILLIGAUSS),
            lrintf_i16(cr_z * BMM350_UT_TO_MILLIGAUSS),
        ];
    }

    /// CHIP_ID lesen; 0x33 wird akzeptiert.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:397
    fn probe<B: DeviceBus>(bus: &mut B) -> bool {
        let mut chip_id = [0u8; 1];
        if !Self::read_bytes(bus, BMM350_REG_CHIP_ID, &mut chip_id) {
            return false;
        }
        chip_id[0] == BMM350_CHIP_ID
    }
}

impl MagDriver for Bmm350 {
    /// C: src/main/drivers/compass/compass_bmm350.c:516
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(3);

        if bus.kind() != BusKind::I2c {
            return None;
        }

        if bus.address() != 0 {
            return Self::probe(bus).then(|| Self {
                comp: Bmm350Comp::default(),
                buf: [0; BMM350_I2C_DUMMY_BYTES + BMM350_MEAS_BYTES],
                pending_read: true,
                odr_hz: 0,
            });
        }

        for address in [BMM350_I2C_ADDRESS_ADSEL_GND, BMM350_I2C_ADDRESS_ADSEL_VDDIO] {
            bus.set_address(address);
            if Self::probe(bus) {
                return Some(Self {
                    comp: Bmm350Comp::default(),
                    buf: [0; BMM350_I2C_DUMMY_BYTES + BMM350_MEAS_BYTES],
                    pending_read: true,
                    odr_hz: 0,
                });
            }
        }
        bus.set_address(0);
        None
    }

    /// Soft-Reset, OTP laden, magnetischer Reset, 100 Hz Normalbetrieb.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:411
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        let mut identified = false;

        for _ in 0..BMM350_BOOT_RETRIES {
            if !bus.write_reg(BMM350_REG_CMD, BMM350_CMD_SOFTRESET) {
                continue;
            }
            bus.delay_ms(24);

            let mut chip_id = [0u8; 1];
            if Self::read_bytes(bus, BMM350_REG_CHIP_ID, &mut chip_id)
                && chip_id[0] == BMM350_CHIP_ID
            {
                identified = true;
                break;
            }
        }

        if !identified {
            return false;
        }

        let mut otp_data = [0u16; BMM350_OTP_DATA_LENGTH];
        self.comp = Bmm350Comp::default();
        if Self::read_otp(bus, &mut otp_data) {
            self.parse_otp(&otp_data);
        }
        bus.write_reg(BMM350_REG_OTP_CMD, BMM350_OTP_CMD_PWR_OFF_OTP);

        // BR/FGR braucht den 2,2-µF-Kondensator an CRST; auch bei einem Timeout in den Normalbetrieb.
        Self::mag_reset(bus);

        let int_ctrl = BMM350_INT_MODE_PULSED
            | BMM350_INT_POL_ACTIVE_HIGH
            | BMM350_INT_OD_PUSHPULL
            | BMM350_INT_OUTPUT_DISABLE
            | BMM350_INT_DRDY_EN;
        if !bus.write_reg(BMM350_REG_INT_CTRL, int_ctrl) {
            return false;
        }

        if !bus.write_reg(
            BMM350_REG_PMU_CMD_AGGR_SET,
            BMM350_AVERAGING_4 | BMM350_ODR_100HZ,
        ) {
            return false;
        }
        if !bus.write_reg(BMM350_REG_PMU_CMD, BMM350_PMU_CMD_UPD_OAE) {
            return false;
        }
        Self::wait_pmu_cmd(bus, BMM350_PMU_CMD_UPD_OAE, 20);

        if !bus.write_reg(BMM350_REG_PMU_CMD_AXIS_EN, BMM350_AXIS_EN_XYZ) {
            return false;
        }

        if !Self::set_power_mode(bus, BMM350_PMU_CMD_NORMAL) {
            return false;
        }

        self.odr_hz = 100;
        true
    }

    /// Burst-Lesen von XYZ und Temperatur starten und bei dem nächsten Aufruf
    /// kompensiert in Milligauss umrechnen.
    ///
    /// Wartet nicht auf INT_STATUS DRDY; dieses Bit ist auf manchen Silizium
    /// unzuverlässig, während die Datenregister noch gültig sind.
    ///
    /// C: src/main/drivers/compass/compass_bmm350.c:477
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        if self.pending_read {
            if bus.start_read(BMM350_REG_MAG_X_XLSB, self.buf.len() as u8) {
                self.pending_read = false;
            }
            return false;
        }

        let mut error = false;
        if bus.busy(&mut error) {
            return false;
        }
        self.pending_read = true;

        // Wie in C holt `busBusy` die Bytes des beendeten Lesevorgangs in den Puffer;
        // liefert `finish_read` false, bleibt wie in C der alte Inhalt stehen.
        bus.finish_read(&mut self.buf);

        if error {
            return false;
        }

        let [_, _, x0, x1, x2, y0, y1, y2, z0, z1, z2, t0, t1, t2] = self.buf;
        let raw_x = assemble21([x0, x1, x2]);
        let raw_y = assemble21([y0, y1, y2]);
        let raw_z = assemble21([z0, z1, z2]);
        let raw_temp = assemble21([t0, t1, t2]);

        self.compensate(raw_x, raw_y, raw_z, raw_temp, data);

        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
