// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_mmc560x.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const MMC560X_I2C_ADDRESS: u8 = 0x30;

const MMC560X_REG_XOUT0: u8 = 0x00;
const MMC560X_REG_ODR: u8 = 0x1A;
const MMC560X_REG_CTRL0: u8 = 0x1B;
const MMC560X_REG_CTRL1: u8 = 0x1C;
const MMC560X_REG_CTRL2: u8 = 0x1D;
const MMC560X_REG_PRODUCT_ID: u8 = 0x39;

const MMC560X_PRODUCT_ID: u8 = 0x10;

// CTRL0
const MMC560X_CTRL0_SET: u8 = 0x08;
const MMC560X_CTRL0_AUTO_SR_EN: u8 = 0x40;
const MMC560X_CTRL0_CMM_FREQ_EN: u8 = 0x80;

// CTRL1
const MMC560X_CTRL1_SW_RST: u8 = 0x80;
const MMC560X_BW_2_0MS: u8 = 0x02;

// CTRL2
const MMC560X_CTRL2_EN_PRD_SET: u8 = 0x08;
const MMC560X_CTRL2_CMM_EN: u8 = 0x10;
const MMC560X_CTRL2_HPOWER: u8 = 0x80;

// ODR
const MMC560X_ODR_100HZ: u8 = 0x64;

/// Nullfeld bei 18 Bit: 2^17
const MMC560X_ZERO_FIELD: i32 = 131072;

/// Ausser `magOdrHz` hat der C-Treiber keinen Zustand; `detect` legt die Struktur an.
pub struct Mmc560x {
    /// C: `magDev->magOdrHz`, compass_mmc560x.c:195
    odr_hz: u32,
}

impl MagDriver for Mmc560x {
    /// C: src/main/drivers/compass/compass_mmc560x.c:254
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(MMC560X_I2C_ADDRESS);
        }
        // Allow sensor to power up
        bus.delay_ms(10);
        let mut id = [0u8; 1];
        (bus.read_regs(MMC560X_REG_PRODUCT_ID, &mut id) && id[0] == MMC560X_PRODUCT_ID)
            .then_some(Self { odr_hz: 0 })
    }

    /// C: src/main/drivers/compass/compass_mmc560x.c:146
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // busDeviceRegister entfällt. Wie in C bricht der erste fehlgeschlagene
        // Schreibzugriff ab; `magOdrHz` wird nur bei Erfolg gesetzt.
        // Software reset
        if !bus.write_reg(MMC560X_REG_CTRL1, MMC560X_CTRL1_SW_RST) {
            return false;
        }
        // Wait for reset to complete
        bus.delay_ms(20);
        // Perform SET operation to eliminate offset
        if !bus.write_reg(MMC560X_REG_CTRL0, MMC560X_CTRL0_SET) {
            return false;
        }
        bus.delay_ms(1);
        // Configure for continuous measurement mode:
        // bandwidth 2.0ms measurement time (good balance of speed/noise)
        if !bus.write_reg(MMC560X_REG_CTRL1, MMC560X_BW_2_0MS) {
            return false;
        }
        // Set ODR to 100Hz
        if !bus.write_reg(MMC560X_REG_ODR, MMC560X_ODR_100HZ) {
            return false;
        }
        // Per datasheet: ODR → CMM_FREQ_EN (CTRL0) → CMM_EN (CTRL2)
        // Enable CMM frequency first (continuous mode uses ODR register)
        if !bus.write_reg(
            MMC560X_REG_CTRL0,
            MMC560X_CTRL0_CMM_FREQ_EN | MMC560X_CTRL0_AUTO_SR_EN,
        ) {
            return false;
        }
        // Then enable continuous mode with automatic SET/RESET for temperature compensation.
        // Use HPOWER mode for lower noise.
        let ctrl2 = MMC560X_CTRL2_CMM_EN | MMC560X_CTRL2_HPOWER | MMC560X_CTRL2_EN_PRD_SET;
        if !bus.write_reg(MMC560X_REG_CTRL2, ctrl2) {
            return false;
        }
        self.odr_hz = 100;
        true
    }

    /// C: src/main/drivers/compass/compass_mmc560x.c:209
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        // In continuous mode at 100Hz data should always be available;
        // just read the data directly without checking status.
        // 9 bytes: X[17:10], X[9:2], Y[17:10], Y[9:2], Z[17:10], Z[9:2], X[1:0], Y[1:0], Z[1:0].
        // Der Baustein liefert 20 Bit je Achse; C wertet nur die oberen 18 Bit aus,
        // die Bits 5:0 je OUT2 bleiben ungenutzt.
        let mut buf = [0u8; 9];
        if !bus.read_regs(MMC560X_REG_XOUT0, &mut buf) {
            return false;
        }
        let [x0, x1, y0, y1, z0, z1, x2, y2, z2] = buf;
        // Reconstruct 18-bit values: [17:10] from OUT0, [9:2] from OUT1, [1:0] from OUT2.
        // Vorzeichen durch Abziehen des Nullfelds; `>> 2` schiebt in C mit Vorzeichen.
        let axis = |out0: u8, out1: u8, out2: u8| -> i16 {
            let raw =
                (u32::from(out0) << 10) | (u32::from(out1) << 2) | (u32::from(out2 >> 6) & 0x03);
            ((raw as i32 - MMC560X_ZERO_FIELD) >> 2) as i16
        };
        // Scale down to 16-bit range for compatibility: divide by 4 (shift right by 2)
        *data = [axis(x0, x1, x2), axis(y0, y1, y2), axis(z0, z1, z2)];
        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
