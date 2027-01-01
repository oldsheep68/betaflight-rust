// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_lps22df.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const LPS22DF_MAX_SPI_CLK_HZ: u32 = 10_000_000;

const LPS22DF_I2C_ADDR: u8 = 0x5D;
const LPS22DF_CHIP_ID: u8 = 0xB4;

const LPS22DF_WHO_AM_I: u8 = 0x0F;
const LPS22DF_CTRL_REG1: u8 = 0x10;
const LPS22DF_CTRL_REG2: u8 = 0x11;
const LPS22DF_PRESSURE_OUT_XL: u8 = 0x28;
const LPS22DF_TEMP_OUT_H: u8 = 0x2C;

// 3 bytes of pressure followed by two bytes of temperature
const LPS22DF_DATA_FRAME_SIZE: usize = (LPS22DF_TEMP_OUT_H - LPS22DF_PRESSURE_OUT_XL + 1) as usize;

const LPS22DF_CTRL_REG2_SWRESET: u8 = 0x04;
const LPS22DF_CTRL_REG2_EN_LPFP: u8 = 0x10;
const LPS22DF_CTRL_REG2_LFPF_CFG: u8 = 0x20;
const LPS22DF_CTRL_REG2_BDU: u8 = 0x08;

const LPS22DF_CTRL_REG1_ODR_10HZ: u8 = 3;
const LPS22DF_CTRL_REG1_ODR_MASK: u8 = 0x78;
const LPS22DF_CTRL_REG1_ODR_SHIFT: u8 = 3;
const LPS22DF_CTRL_REG1_AVG_512: u8 = 7;
const LPS22DF_CTRL_REG1_AVG_MASK: u8 = 0x07;
const LPS22DF_CTRL_REG1_AVG_SHIFT: u8 = 0;

// 10ms timeout for reset response
const LPS22DF_RESET_TIMEOUT: i32 = 10;

/// C: `lps22df_chip_id`, `lps22df_up`, `lps22df_ut`, `sensor_data`.
pub struct Lps22df {
    /// Nur in `detect` verwendet, wie `lps22df_chip_id` in C.
    #[allow(dead_code)]
    chip_id: u8,
    up: i32,
    /// C-FIX(F-035): Temperatur als `i16`.
    ut: i16,
    sensor_data: [u8; LPS22DF_DATA_FRAME_SIZE],
}

impl Lps22df {
    /// Returns temperature in DegC, resolution is 0.01 DegC.
    ///
    /// C: src/main/drivers/barometer/barometer_lps22df.c:375
    fn compensate_temperature(&self, adc_t: i16) -> i32 {
        adc_t as i32
    }

    /// Returns pressure in Pa as unsigned 32 bit integer in Q24.8 format.
    ///
    /// C: src/main/drivers/barometer/barometer_lps22df.c:382
    fn compensate_pressure(&self, adc_p: i32) -> u32 {
        (adc_p as f32 * 100.0f32 / 16.0) as u32
    }
}

impl BaroDriver for Lps22df {
    /// C: src/main/drivers/barometer/barometer_lps22df.c:223
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(20);

        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(LPS22DF_MAX_SPI_CLK_HZ);
        }

        let mut default_address_applied = false;
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            // Default address for LPS22DF
            bus.set_address(LPS22DF_I2C_ADDR);
            default_address_applied = true;
        }

        let mut chip_id = [0u8];
        bus.read_regs(LPS22DF_WHO_AM_I, &mut chip_id);

        if chip_id[0] != LPS22DF_CHIP_ID {
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address_applied {
                bus.set_address(0);
            }
            return None;
        }

        // Reset the device
        bus.write_reg(LPS22DF_CTRL_REG2, LPS22DF_CTRL_REG2_SWRESET);

        // Wait for the device to be ready
        let poll_start = bus.now_ms();
        // Wie in C: die Variable liegt vor der Schleife, ein fehlgeschlagenes
        // Lesen lässt den letzten Wert stehen.
        let mut swreset = [0u8];
        loop {
            bus.read_regs(LPS22DF_CTRL_REG2, &mut swreset);
            if bus.now_ms().wrapping_sub(poll_start) as i32 > LPS22DF_RESET_TIMEOUT {
                // Wie in C: keine CS-Freigabe, keine Adressrücksetzung.
                return None;
            }
            if swreset[0] & LPS22DF_CTRL_REG2_SWRESET == 0 {
                break;
            }
        }

        // Autoincrement register address when doing block SPI reads and update continuously
        bus.write_reg(
            LPS22DF_CTRL_REG2,
            LPS22DF_CTRL_REG2_EN_LPFP | LPS22DF_CTRL_REG2_LFPF_CFG | LPS22DF_CTRL_REG2_BDU,
        );

        // Set continuous ODR=10 Hz and averaging=512 samples
        let ctrl1 = ((LPS22DF_CTRL_REG1_ODR_10HZ << LPS22DF_CTRL_REG1_ODR_SHIFT)
            & LPS22DF_CTRL_REG1_ODR_MASK)
            | ((LPS22DF_CTRL_REG1_AVG_512 << LPS22DF_CTRL_REG1_AVG_SHIFT)
                & LPS22DF_CTRL_REG1_AVG_MASK);
        bus.write_reg(LPS22DF_CTRL_REG1, ctrl1);

        Some(Self {
            chip_id: chip_id[0],
            up: 0,
            ut: 0,
            sensor_data: [0; LPS22DF_DATA_FRAME_SIZE],
        })
    }

    fn combined_read(&self) -> bool {
        true
    }
    fn ut_delay(&self) -> u32 {
        0
    }
    fn up_delay(&self) -> u32 {
        10000 // 10ms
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
    fn start_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// C: src/main/drivers/barometer/barometer_lps22df.c:316
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Read data from sensor
        bus.start_read(LPS22DF_PRESSURE_OUT_XL, LPS22DF_DATA_FRAME_SIZE as u8)
    }

    /// C: src/main/drivers/barometer/barometer_lps22df.c:327
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Bytes des Start-Lesens holen; bei false bleibt der alte Inhalt (wie in C)
        bus.finish_read(&mut self.sensor_data);
        self.up = (self.sensor_data[0] as i32)
            | ((self.sensor_data[1] as i32) << 8)
            | ((self.sensor_data[2] as i32) << 16);
        // C-FIX(F-035): Temperatur als i16 lesen
        self.ut = i16::from_le_bytes([self.sensor_data[3], self.sensor_data[4]]);
        true
    }

    /// C: src/main/drivers/barometer/barometer_lps22df.c:354
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        let t = self.compensate_temperature(self.ut);
        let p = self.compensate_pressure(self.up);
        *pressure = (p / 256) as i32;
        *temperature = t;
    }
}
