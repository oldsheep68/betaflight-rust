// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_ak8975.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const AK8975_MAG_I2C_ADDRESS: u8 = 0x0C;
const AK8975_DEVICE_ID: u8 = 0x48;
const AK8975_MAG_REG_WIA: u8 = 0x00;
const AK8975_MAG_REG_ST1: u8 = 0x02;
const AK8975_MAG_REG_HXL: u8 = 0x03;
const AK8975_MAG_REG_ST2: u8 = 0x09;
const AK8975_MAG_REG_CNTL: u8 = 0x0A;
const AK8975_MAG_REG_ASAX: u8 = 0x10;
const ST1_REG_DATA_READY: u8 = 0x01;
const ST2_REG_DATA_ERROR: u8 = 0x04;
const ST2_REG_MAG_SENSOR_OVERFLOW: u8 = 0x08;
const CNTL_MODE_POWER_DOWN: u8 = 0x00;
const CNTL_MODE_ONCE: u8 = 0x01;
const CNTL_MODE_FUSE_ROM: u8 = 0x0F;
const CNTL_BIT_16_BIT: u8 = 0x10;

/// Die fünf Zustände von `ak8975Read`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    ReadStatus1,
    WaitStatus1,
    ReadStatus2,
    WaitStatus2,
    WaitStart,
}

pub struct Ak8975 {
    state: State,
    status: [u8; 1],
    buf: [u8; 6],
    gain: [i16; 3],
    odr_hz: u32,
}

/// C: src/main/drivers/compass/compass_ak8975.c:115
fn parse_mag(raw: [u8; 2], gain: i16) -> i16 {
    // C: int ret = (int16_t)(raw[1] << 8 | raw[0]) * gain / 256;
    // i16 * i16 passt in i32, die Division kürzt wie in C gegen null.
    let ret = i32::from(i16::from_le_bytes(raw)) * i32::from(gain) / 256;
    ret.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

impl MagDriver for Ak8975 {
    /// C: src/main/drivers/compass/compass_ak8975.c:186
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(AK8975_MAG_I2C_ADDRESS);
        }
        let mut sig = [0u8; 1];
        (bus.read_regs(AK8975_MAG_REG_WIA, &mut sig) && sig[0] == AK8975_DEVICE_ID).then_some(
            Self {
                state: State::ReadStatus1,
                status: [0],
                buf: [0; 6],
                gain: [0; 3],
                odr_hz: 0,
            },
        )
    }

    /// C: src/main/drivers/compass/compass_ak8975.c:80
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // Abschalten, bevor der Fusemodus betreten wird
        bus.write_reg(AK8975_MAG_REG_CNTL, CNTL_MODE_POWER_DOWN);
        bus.delay_ms(20);
        bus.write_reg(AK8975_MAG_REG_CNTL, CNTL_MODE_FUSE_ROM);
        bus.delay_ms(10);
        let mut asa = [0u8; 3];
        // C-FIX(F-042): C prüft das Lesen nicht und rechnet mit uninitialisierten
        // Werten weiter; hier bricht die Einrichtung sofort ab.
        if !bus.read_regs(AK8975_MAG_REG_ASAX, &mut asa) {
            return false;
        }
        bus.delay_ms(10);
        let [ax, ay, az] = asa;
        self.gain = [
            i16::from(ax) + 128,
            i16::from(ay) + 128,
            i16::from(az) + 128,
        ];
        // Nach dem Lesen wieder abschalten
        bus.write_reg(AK8975_MAG_REG_CNTL, CNTL_MODE_POWER_DOWN);
        bus.delay_ms(10);
        // Statusregister leeren
        let mut status = [0u8; 1];
        bus.read_regs(AK8975_MAG_REG_ST1, &mut status);
        bus.read_regs(AK8975_MAG_REG_ST2, &mut status);
        // Erste Messung anstossen
        bus.write_reg(AK8975_MAG_REG_CNTL, CNTL_BIT_16_BIT | CNTL_MODE_ONCE);
        // Willkürlicher Wert, welcher ODR tatsächlich zurückkommt, ist noch zu prüfen
        self.odr_hz = 50;
        true
    }

    /// C: src/main/drivers/compass/compass_ak8975.c:121
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        match self.state {
            State::ReadStatus1 => {
                if bus.start_read(AK8975_MAG_REG_ST1, 1) {
                    self.state = State::WaitStatus1;
                }
                false
            }
            State::WaitStatus1 => {
                // Bytes des ST1-Lesens holen, bevor sie zuerst ausgewertet werden
                bus.finish_read(&mut self.status);
                if self.status[0] & ST1_REG_DATA_READY == 0 {
                    self.state = State::ReadStatus1;
                    return false;
                }
                if bus.start_read(AK8975_MAG_REG_HXL, self.buf.len() as u8) {
                    self.state = State::ReadStatus2;
                }
                false
            }
            State::ReadStatus2 => {
                // Die Messbytes liegen bei C schon im Puffer, der Bustreiber schreibt sie
                // während des Wartens hinein. Hier holen, bevor das ST2-Lesen den Bus
                // belegt; bei einem Fehler gilt wie in C der alte Inhalt.
                bus.finish_read(&mut self.buf);
                if bus.start_read(AK8975_MAG_REG_ST2, 1) {
                    self.state = State::WaitStatus2;
                }
                false
            }
            State::WaitStatus2 => {
                bus.finish_read(&mut self.status);
                // Erneut messen starten
                if !bus.start_write(AK8975_MAG_REG_CNTL, CNTL_BIT_16_BIT | CNTL_MODE_ONCE) {
                    return false;
                }
                if self.status[0] & ST2_REG_DATA_ERROR != 0
                    || self.status[0] & ST2_REG_MAG_SENSOR_OVERFLOW != 0
                {
                    self.state = State::ReadStatus1;
                    return false;
                }
                self.state = State::WaitStart;
                false
            }
            State::WaitStart => {
                let [x0, x1, y0, y1, z0, z1] = self.buf;
                let [gx, gy, gz] = self.gain;
                *data = [
                    parse_mag([x0, x1], gx).wrapping_neg(),
                    parse_mag([y0, y1], gy).wrapping_neg(),
                    parse_mag([z0, z1], gz).wrapping_neg(),
                ];
                self.state = State::ReadStatus1;
                true
            }
        }
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
