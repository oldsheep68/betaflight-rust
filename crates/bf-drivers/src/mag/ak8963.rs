// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_ak8963.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const AK8963_MAG_I2C_ADDRESS: u8 = 0x0C;
const AK8963_DEVICE_ID: u8 = 0x48;
const AK8963_MAG_REG_WIA: u8 = 0x00;
const AK8963_MAG_REG_ST1: u8 = 0x02;
const AK8963_MAG_REG_HXL: u8 = 0x03;
const AK8963_MAG_REG_ST2: u8 = 0x09;
const AK8963_MAG_REG_CNTL1: u8 = 0x0A;
const AK8963_MAG_REG_CNTL2: u8 = 0x0B;
const AK8963_MAG_REG_ASAX: u8 = 0x10;
const ST1_DATA_READY: u8 = 0x01;
const ST2_MAG_SENSOR_OVERFLOW: u8 = 0x08;
const CNTL1_MODE_POWER_DOWN: u8 = 0x00;
const CNTL1_MODE_ONCE: u8 = 0x01;
const CNTL1_MODE_FUSE_ROM: u8 = 0x0F;
const CNTL1_BIT_16_BIT: u8 = 0x10;
const CNTL2_SOFT_RESET: u8 = 0x01;

pub struct Ak8963 {
    gain: [i16; 3],
    odr_hz: u32,
}

/// C: src/main/drivers/compass/compass_ak8963.c:285
fn direct_read_data<B: DeviceBus>(bus: &mut B, buf: &mut [u8; 7]) -> bool {
    let mut status = [0u8; 1];
    if !bus.read_regs(AK8963_MAG_REG_ST1, &mut status) || status[0] & ST1_DATA_READY == 0 {
        return false;
    }
    bus.read_regs(AK8963_MAG_REG_HXL, buf)
}

/// C: src/main/drivers/compass/compass_ak8963.c:298
fn parse_mag(raw: [u8; 2], gain: i16) -> i16 {
    // C: int ret = (int16_t)(raw[1] << 8 | raw[0]) * gain / 256;
    // i16 * i16 passt in i32, die Division kürzt wie in C gegen null.
    let ret = i32::from(i16::from_le_bytes(raw)) * i32::from(gain) / 256;
    ret.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

impl MagDriver for Ak8963 {
    /// C: src/main/drivers/compass/compass_ak8963.c:437
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() != BusKind::I2c {
            return None;
        }
        if bus.address() == 0 {
            bus.set_address(AK8963_MAG_I2C_ADDRESS);
        }
        // Reset MAG
        bus.write_reg(AK8963_MAG_REG_CNTL2, CNTL2_SOFT_RESET);
        bus.delay_ms(4);
        let mut sig = [0u8; 1];
        (bus.read_regs(AK8963_MAG_REG_WIA, &mut sig) && sig[0] == AK8963_DEVICE_ID).then_some(
            Self {
                gain: [0; 3],
                odr_hz: 0,
            },
        )
    }

    /// C: src/main/drivers/compass/compass_ak8963.c:346
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // Power down before entering fuse mode
        bus.write_reg(AK8963_MAG_REG_CNTL1, CNTL1_MODE_POWER_DOWN);
        bus.write_reg(AK8963_MAG_REG_CNTL1, CNTL1_MODE_FUSE_ROM);
        let mut asa = [0u8; 3];
        // C-FIX(F-042): C prüft das Lesen nicht und rechnet mit unbestimmten
        // Werten weiter; hier bricht die Einrichtung sofort ab.
        if !bus.read_regs(AK8963_MAG_REG_ASAX, &mut asa) {
            return false;
        }
        let [ax, ay, az] = asa;
        self.gain = [
            i16::from(ax) + 128,
            i16::from(ay) + 128,
            i16::from(az) + 128,
        ];
        // Power down after reading.
        bus.write_reg(AK8963_MAG_REG_CNTL1, CNTL1_MODE_POWER_DOWN);
        // Clear status registers
        let mut status = [0u8; 1];
        bus.read_regs(AK8963_MAG_REG_ST1, &mut status);
        bus.read_regs(AK8963_MAG_REG_ST2, &mut status);
        // Trigger first measurement
        bus.write_reg(AK8963_MAG_REG_CNTL1, CNTL1_BIT_16_BIT | CNTL1_MODE_ONCE);
        // Arbitrary value, need to check what ODR is actually returned
        self.odr_hz = 50;
        true
    }

    /// C: src/main/drivers/compass/compass_ak8963.c:304
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        let mut buf = [0u8; 7];
        if !direct_read_data(bus, &mut buf) {
            return false;
        }
        let status2 = buf[6];
        // Start reading again
        bus.write_reg(AK8963_MAG_REG_CNTL1, CNTL1_BIT_16_BIT | CNTL1_MODE_ONCE);
        if status2 & ST2_MAG_SENSOR_OVERFLOW != 0 {
            return false;
        }
        let [x0, x1, y0, y1, z0, z1, _st2] = buf;
        let [gx, gy, gz] = self.gain;
        *data = [
            parse_mag([x0, x1], gx),
            parse_mag([y0, y1], gy),
            parse_mag([z0, z1], gz),
        ];
        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
