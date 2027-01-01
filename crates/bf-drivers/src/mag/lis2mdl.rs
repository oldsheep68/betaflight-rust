// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_lis2mdl.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const LIS2MDL_MAG_I2C_ADDRESS: u8 = 0x1E;

// LIS2MDL Register
const LIS2MDL_ADDR_CFG_REG_A: u8 = 0x60;
const LIS2MDL_ADDR_CFG_REG_B: u8 = 0x61;
const LIS2MDL_ADDR_CFG_REG_C: u8 = 0x62;
const LIS2MDL_ADDR_OUTX_L_REG: u8 = 0x68;
const LIS2MDL_ADDR_WHO_AM_I: u8 = 0x4F;

// LIS2MDL Definitionen
const LIS2MDL_WHO_AM_I: u8 = 0x40;
const CFGA_MD_CONTINUOUS: u8 = 0; // C: (0 << 0)
const CFGA_ODR_100: u8 = (1 << 3) | (1 << 2);
const CFGA_COMP_TEMP_EN: u8 = 1 << 7;
const CFGB_OFF_CANC: u8 = 1 << 1;
const CFGC_BDU: u8 = 1 << 4;

/// LIS2MDL, IIS2MDC, LSM303AGR und LSM303AH sind firmware- und pinkompatibel.
/// Die in C funktionsstatischen Variablen von `lis2mdlRead` liegen hier als Felder;
/// `detect` legt sie an.
pub struct Lis2mdl {
    /// C: `static uint8_t buf[6]` in lis2mdlRead, compass_lis2mdl.c:80
    buf: [u8; 6],
    /// C: `static bool pendingRead = true` in lis2mdlRead, compass_lis2mdl.c:81
    pending_read: bool,
    odr_hz: u32,
}

impl MagDriver for Lis2mdl {
    /// C: src/main/drivers/compass/compass_lis2mdl.c:110
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(LIS2MDL_MAG_I2C_ADDRESS);
        }
        let mut id = [0u8; 1];
        (bus.read_regs(LIS2MDL_ADDR_WHO_AM_I, &mut id) && id[0] == LIS2MDL_WHO_AM_I).then_some(
            Self {
                buf: [0; 6],
                pending_read: true,
                odr_hz: 0,
            },
        )
    }

    /// C: src/main/drivers/compass/compass_lis2mdl.c:59
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // busDeviceRegister entfällt. C bricht mit `ack = ack && …` beim ersten
        // fehlgeschlagenen Schreiben ab; die folgenden Schreibzugriffe entfallen dann.
        let mut ack = bus.write_reg(
            LIS2MDL_ADDR_CFG_REG_A,
            CFGA_MD_CONTINUOUS | CFGA_ODR_100 | CFGA_COMP_TEMP_EN,
        );
        ack = ack && bus.write_reg(LIS2MDL_ADDR_CFG_REG_B, CFGB_OFF_CANC);
        ack = ack && bus.write_reg(LIS2MDL_ADDR_CFG_REG_C, CFGC_BDU);

        if !ack {
            return false;
        }

        self.odr_hz = 100;
        true
    }

    /// C: src/main/drivers/compass/compass_lis2mdl.c:78
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        if self.pending_read {
            if bus.start_read(LIS2MDL_ADDR_OUTX_L_REG, self.buf.len() as u8) {
                self.pending_read = false;
            }
            return false;
        }

        // Die Bytes des beendeten Lesens holen, unmittelbar vor der ersten
        // Verwendung; liefert finish_read false, gilt wie in C der alte Inhalt.
        bus.finish_read(&mut self.buf);

        // Empfindlichkeit +/- 50.000 Milligauss, 16 Bit
        // z. B. gauss = val * (100.f / 65.535f)
        // Registerfolge im Baustein: X, Y, Z, je unteres Byte zuerst.
        let [x0, x1, y0, y1, z0, z1] = self.buf;
        let x = i16::from_le_bytes([x0, x1]);
        let y = i16::from_le_bytes([y0, y1]);
        let z = i16::from_le_bytes([z0, z1]);

        // Linkhändiges Gehäuse an die gemeinsame Sensorausrichtung anpassen (wie LIS3MDL),
        // Pin-1-Markierung wird +X -Y
        *data = [x.wrapping_neg(), y, z];

        self.pending_read = true;

        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
