// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_lis3mdl.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const LIS3MDL_MAG_I2C_ADDRESS: u8 = 0x1E;
const LIS3MDL_DEVICE_ID: u8 = 0x3D;

const LIS3MDL_REG_WHO_AM_I: u8 = 0x0F;

const LIS3MDL_REG_CTRL_REG1: u8 = 0x20;
const LIS3MDL_REG_CTRL_REG2: u8 = 0x21;
const LIS3MDL_REG_CTRL_REG3: u8 = 0x22;
const LIS3MDL_REG_CTRL_REG4: u8 = 0x23;
const LIS3MDL_REG_CTRL_REG5: u8 = 0x24;

const LIS3MDL_REG_OUT_X_L: u8 = 0x28;

// CTRL_REG1
const LIS3MDL_TEMP_EN: u8 = 0x80; // Default 0
const LIS3MDL_OM_ULTRA_HI_PROF: u8 = 0x60;
const LIS3MDL_DO_80: u8 = 0x1C;

// CTRL_REG2
const LIS3MDL_FS_4GAUSS: u8 = 0x00; // Default

// CTRL_REG4
const LIS3MDL_ZOM_UHP: u8 = 0x0C;

// CTRL_REG5
const LIS3MDL_BDU: u8 = 0x40; // Default 0

/// Die in C funktionsstatischen Variablen von `lis3mdlRead` liegen hier als Felder;
/// `detect` legt sie an.
pub struct Lis3mdl {
    /// C: `static uint8_t buf[6]` in lis3mdlRead, compass_lis3mdl.c:108
    buf: [u8; 6],
    /// C: `static bool pendingRead = true` in lis3mdlRead, compass_lis3mdl.c:109
    pending_read: bool,
    odr_hz: u32,
}

impl MagDriver for Lis3mdl {
    /// C: src/main/drivers/compass/compass_lis3mdl.c:146
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(LIS3MDL_MAG_I2C_ADDRESS);
        }
        let mut id = [0u8; 1];
        (bus.read_regs(LIS3MDL_REG_WHO_AM_I, &mut id) && id[0] == LIS3MDL_DEVICE_ID).then_some(
            Self {
                buf: [0; 6],
                pending_read: true,
                odr_hz: 0,
            },
        )
    }

    /// C: src/main/drivers/compass/compass_lis3mdl.c:129
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // busDeviceRegister entfällt. C wertet die Rückgaben der Schreibzugriffe
        // nicht aus; alle fünf Schreiben laufen auch nach einem Fehler weiter.
        bus.write_reg(LIS3MDL_REG_CTRL_REG2, LIS3MDL_FS_4GAUSS);
        bus.write_reg(
            LIS3MDL_REG_CTRL_REG1,
            LIS3MDL_TEMP_EN | LIS3MDL_OM_ULTRA_HI_PROF | LIS3MDL_DO_80,
        );
        bus.write_reg(LIS3MDL_REG_CTRL_REG5, LIS3MDL_BDU);
        bus.write_reg(LIS3MDL_REG_CTRL_REG4, LIS3MDL_ZOM_UHP);
        bus.write_reg(LIS3MDL_REG_CTRL_REG3, 0x00);

        bus.delay_ms(100);
        self.odr_hz = 80; // LIS3MDL_DO_80
        true
    }

    /// C: src/main/drivers/compass/compass_lis3mdl.c:106
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        if self.pending_read {
            if bus.start_read(LIS3MDL_REG_OUT_X_L, self.buf.len() as u8) {
                self.pending_read = false;
            }
            return false;
        }

        // Die Bytes des beendeten Lesens holen, unmittelbar vor der ersten
        // Verwendung; liefert finish_read false, gilt wie in C der alte Inhalt.
        bus.finish_read(&mut self.buf);

        // Registerfolge im Baustein: X, Y, Z, je unteres Byte zuerst.
        // Teilen durch 4 rundet wie in C gegen null, kein Schieben.
        let [x0, x1, y0, y1, z0, z1] = self.buf;
        *data = [
            i16::from_le_bytes([x0, x1]) / 4,
            i16::from_le_bytes([y0, y1]) / 4,
            i16::from_le_bytes([z0, z1]) / 4,
        ];

        self.pending_read = true;

        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
