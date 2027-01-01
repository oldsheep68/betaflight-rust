// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_ist8310.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const IST8310_MAG_I2C_ADDRESS: u8 = 0x0E;
const IST8310_REG_WAI: u8 = 0x00;
const IST8310_REG_WAI_VALID: u8 = 0x10;
const IST8310_REG_STAT1: u8 = 0x02;
const IST8310_REG_DATA: u8 = 0x03;
const IST8310_REG_CNTRL1: u8 = 0x0A;
const IST8310_REG_AVERAGE: u8 = 0x41;
const IST8310_REG_PDCNTL: u8 = 0x42;
const IST8310_DRDY_MASK: u8 = 0x01;
const IST8310_ODR_SINGLE: u8 = 0x01;
const IST8310_AVG_16: u8 = 0x24;
const IST8310_PULSE_DURATION_NORMAL: u8 = 0xC0;
/// Rund 15 ms bei einer Abfrage je ms
const IST8310_DRDY_MAX_RETRIES: u8 = 15;
/// 3 mG je Schritt
const LSB2FSV: i16 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    CheckStatus,
    ReadData,
    TriggerMeasurement,
}

pub struct Ist8310 {
    state: State,
    buf: [u8; 6],
    status: [u8; 1],
    retries: u8,
    odr_hz: u32,
}

impl Ist8310 {
    // C-COMPAT(F-041): meldet auch nach einem Neustart ohne Messwert `true`.
    /// Startet die nächste Einzelmessung; solange das nicht gelingt, bleibt der Messwert zurück.
    fn trigger<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.start_write(IST8310_REG_CNTRL1, IST8310_ODR_SINGLE) {
            self.state = State::CheckStatus;
            self.status = [0];
            return true;
        }
        self.state = State::TriggerMeasurement;
        false
    }
}

impl MagDriver for Ist8310 {
    /// C: src/main/drivers/compass/compass_ist8310.c:212
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(IST8310_MAG_I2C_ADDRESS);
        }
        let mut id = [0u8];
        (bus.read_regs(IST8310_REG_WAI, &mut id) && id[0] == IST8310_REG_WAI_VALID).then_some(
            Self {
                state: State::CheckStatus,
                buf: [0; 6],
                status: [0],
                retries: 0,
                odr_hz: 0,
            },
        )
    }

    /// C: src/main/drivers/compass/compass_ist8310.c:117
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        let mut ack = bus.write_reg(IST8310_REG_AVERAGE, IST8310_AVG_16);
        bus.delay_ms(6);
        ack = ack && bus.write_reg(IST8310_REG_PDCNTL, IST8310_PULSE_DURATION_NORMAL);
        bus.delay_ms(6);
        ack = ack && bus.write_reg(IST8310_REG_CNTRL1, IST8310_ODR_SINGLE);
        self.odr_hz = 100;
        ack
    }

    /// C: src/main/drivers/compass/compass_ist8310.c:138
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        match self.state {
            State::CheckStatus => {
                bus.finish_read(&mut self.status);
                if self.status[0] & IST8310_DRDY_MASK != 0 {
                    if bus.start_read(IST8310_REG_DATA, self.buf.len() as u8) {
                        self.state = State::ReadData;
                        self.retries = 0;
                    }
                } else if self.retries >= IST8310_DRDY_MAX_RETRIES {
                    // Messung neu anstossen, falls der Baustein hängt
                    self.state = State::TriggerMeasurement;
                    self.retries = 0;
                } else if bus.start_read(IST8310_REG_STAT1, 1) {
                    self.retries += 1;
                }
                false
            }
            State::ReadData => {
                bus.finish_read(&mut self.buf);
                let [x0, x1, y0, y1, z0, z1] = self.buf;
                let axis = |lo, hi| i16::from_le_bytes([lo, hi]).wrapping_mul(LSB2FSV);
                // Das Datenblatt ist falsch: Y umdrehen, damit die Rechte-Hand-Regel gilt.
                *data = [axis(x0, x1), axis(y0, y1).wrapping_neg(), axis(z0, z1)];
                self.trigger(bus)
            }
            State::TriggerMeasurement => self.trigger(bus),
        }
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
