// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_lps.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const LPS_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const LPS_WHO_AM_I: u8 = 0x0F;
const LPS_RES_CONF: u8 = 0x10;
const LPS_CTRL1: u8 = 0x20;
const LPS_CTRL2: u8 = 0x21;
const LPS_CTRL4: u8 = 0x23;
const LPS_STATUS: u8 = 0x27;
const LPS_OUT_XL: u8 = 0x28;

const LPS22_ID: u8 = 0xB1;
const LPS25_ID: u8 = 0xBD;
const LPS33_ID: u8 = 0xB1;
const LPS35_ID: u8 = 0xB1;

const LPS_AVP_512: u8 = 0x03;
const LPS_AVT_64: u8 = 0x0C;

/// C: `rawP` und `rawT` (barometer_lps.c:191-192).
pub struct Lps {
    raw_p: u32,
    /// C-FIX(F-036): `rawT` als `i16` deuten.
    raw_t: i16,
}

fn known(chip_id: u8) -> bool {
    chip_id == LPS22_ID || chip_id == LPS25_ID || chip_id == LPS33_ID || chip_id == LPS35_ID
}

impl Lps {
    /// C: src/main/drivers/barometer/barometer_lps.c:230
    fn lps_read<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        let mut status = [0u8; 1];
        bus.read_regs(LPS_STATUS | 0x40, &mut status);
        if status[0] & 0x03 != 0 {
            let mut temp = [0u8; 5];
            bus.read_regs(LPS_OUT_XL | 0x40, &mut temp);

            // Build the raw data
            self.raw_p = (temp[0] as u32)
                | ((temp[1] as u32) << 8)
                | ((temp[2] as u32) << 16)
                | (if temp[2] & 0x80 != 0 { 0xff00_0000 } else { 0 });
            // C-FIX(F-036): rawT als i16 deuten
            self.raw_t = (((temp[4] as u16) << 8) | (temp[3] as u16)) as i16;
        } else {
            self.raw_p = 0;
            self.raw_t = 0;
        }

        true
    }
}

impl BaroDriver for Lps {
    /// C: src/main/drivers/barometer/barometer_lps.c:255
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() != BusKind::Spi {
            return None;
        }

        bus.set_max_clock(LPS_MAX_SPI_CLK_HZ);

        let mut temp = [0u8; 1];
        bus.read_regs(LPS_WHO_AM_I | 0x40, &mut temp);
        if !known(temp[0]) {
            // CS bleibt gesetzt, wie in C.
            return None;
        }

        // lpsOff: C `0x00 | (0x01 << 2)`
        bus.raw_write_reg(LPS_CTRL1, 0x01 << 2);
        // lpsWriteVerify(LPS_CTRL2, 0x00 << 1)
        bus.raw_write_reg(LPS_CTRL2, 0x00 << 1);
        if bus.read_reg(LPS_CTRL2) != (0x00 << 1) {
            return None;
        }
        // lpsWriteVerify(LPS_RES_CONF, LPS_AVT_64 | LPS_AVP_512)
        bus.raw_write_reg(LPS_RES_CONF, LPS_AVT_64 | LPS_AVP_512);
        if bus.read_reg(LPS_RES_CONF) != (LPS_AVT_64 | LPS_AVP_512) {
            return None;
        }
        // lpsWriteVerify(LPS_CTRL4, 0x01)
        bus.raw_write_reg(LPS_CTRL4, 0x01);
        if bus.read_reg(LPS_CTRL4) != 0x01 {
            return None;
        }
        // lpsOn
        let ctrl1_val = (0x04 << 4) | (0x01 << 1) | (0x01 << 2) | (0x01 << 3);
        bus.raw_write_reg(LPS_CTRL1, ctrl1_val | 0x80);

        bus.read_regs(LPS_CTRL1 | 0x40, &mut temp);

        let mut lps = Self { raw_p: 0, raw_t: 0 };

        let timeout = bus.now_ms();
        loop {
            lps.lps_read(bus);
            if bus.now_ms().wrapping_sub(timeout) > 500 {
                return None;
            }
            if lps.raw_t != 0 || lps.raw_p != 0 {
                break;
            }
        }
        lps.raw_t = 0;
        lps.raw_p = 0;
        Some(lps)
    }

    fn combined_read(&self) -> bool {
        true
    }
    fn ut_delay(&self) -> u32 {
        1
    }
    fn up_delay(&self) -> u32 {
        1000000 / 24
    }

    // lpsNothingBool: Die Temperatur kommt mit dem Druck.
    /// C: src/main/drivers/barometer/barometer_lps.c:224
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_lps.c:224
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_lps.c:224
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_lps.c:224
    fn start_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }
    /// C: src/main/drivers/barometer/barometer_lps.c:224
    fn read_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_lps.c:230
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.lps_read(bus)
    }

    /// C: src/main/drivers/barometer/barometer_lps.c:249
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        *pressure = (self.raw_p as i32).wrapping_mul(100) / 4096;
        *temperature = (self.raw_t as i32).wrapping_mul(10) / 48 + 4250;
    }
}
