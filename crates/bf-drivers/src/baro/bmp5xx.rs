// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_bmp5xx.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const BMP5XX_MAX_SPI_CLK_HZ: u32 = 10_000_000;

// I2C addresses
const BMP5XX_I2C_ADDR_PRIMARY: u8 = 0x47; // SDO = HIGH (default)
const BMP5XX_I2C_ADDR_SECONDARY: u8 = 0x46; // SDO = LOW

// Chip IDs
const BMP580_CHIP_ID: u8 = 0x50;
const BMP581_CHIP_ID: u8 = 0x51;

// Register addresses
const BMP5XX_REG_CHIP_ID: u8 = 0x01;
const BMP5XX_REG_TEMP_DATA_XLSB: u8 = 0x1D;
const BMP5XX_REG_DSP_CONFIG: u8 = 0x30;
const BMP5XX_REG_DSP_IIR: u8 = 0x31;
const BMP5XX_REG_OSR_CONFIG: u8 = 0x36;
const BMP5XX_REG_ODR_CONFIG: u8 = 0x37;
const BMP5XX_REG_CMD: u8 = 0x7E;

// Commands
const BMP5XX_CMD_SOFT_RESET: u8 = 0xB6;

// Power modes (ODR_CONFIG bits 0-1)
const BMP5XX_MODE_NORMAL: u8 = 0x01; // continuous with ODR

// ODR_CONFIG register bitfields
const BMP5XX_ODR_50_HZ: u8 = 0x0F << 2;

// OSR_CONFIG register bitfields
const BMP5XX_OSR_PRESS_128X: u8 = 0x07;
const BMP5XX_OSR_TEMP_4X: u8 = 0x02 << 3;
const BMP5XX_OSR_PRESS_EN: u8 = 0x01 << 6;

// DSP_CONFIG register bitfields
const BMP5XX_DSP_COMP_PRESS_TEMP: u8 = 0x03; // Enable pressure and temperature compensation
const BMP5XX_DSP_SHDW_SEL_IIR: u8 = 0x01 << 3; // IIR output to shadow registers

// DSP_IIR register bitfields (IIR filter coefficient selection)
// Coefficients: 0=bypass, 1=1, 2=3, 3=7, 4=15, 5=31, 6=63, 7=127
const BMP5XX_IIR_COEF_15: u8 = 0x04;
// IIR coefficient for pressure (bits 2:0) and temperature (bits 5:3)
const BMP5XX_IIR_PRESS_MASK: u8 = 0x07;
const BMP5XX_IIR_TEMP_SHIFT: u8 = 3;

// Data frame size: temperature (3 bytes) + pressure (3 bytes)
const BMP5XX_DATA_FRAME_SIZE: usize = 6;

pub struct Bmp5xx {
    /// Uncompensated pressure (raw 24-bit value)
    up: u32,
    /// Uncompensated temperature (raw 24-bit value)
    ut: u32,
    /// DMA buffer for sensor data
    sensor_data: [u8; BMP5XX_DATA_FRAME_SIZE],
    /// Gelesene Chip-Kennung (0x50=BMP580, 0x51=BMP581)
    chip_id: u8,
}

fn known(chip_id: u8) -> bool {
    chip_id == BMP580_CHIP_ID || chip_id == BMP581_CHIP_ID
}

impl Bmp5xx {
    /// Read multiple bytes from BMP5XX register with bus-type handling.
    /// For SPI, first byte is dummy and is discarded.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxReadRegisterBuffer
    fn read_register_buffer<B: DeviceBus>(bus: &mut B, reg: u8, data: &mut [u8]) -> bool {
        if bus.kind() == BusKind::Spi {
            // For SPI: first byte is dummy on BMP5xx read
            // Max read size: BMP5XX_DATA_FRAME_SIZE (6) + 1 dummy = 7 bytes
            let mut buf = [0u8; BMP5XX_DATA_FRAME_SIZE + 1];
            let len = data.len();
            let ret = bus.read_regs(reg, &mut buf[..len + 1]);
            if ret {
                data.copy_from_slice(&buf[1..len + 1]);
            }
            ret
        } else {
            bus.read_regs(reg, data)
        }
    }
}

impl BaroDriver for Bmp5xx {
    /// Detect and initialize BMP580/BMP581 barometer.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxDetect
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(20);

        let mut default_address_applied = false;
        let mut chip_id = 0u8;

        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(BMP5XX_MAX_SPI_CLK_HZ);
        }

        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            // Default I2C address for BMP5XX
            bus.set_address(BMP5XX_I2C_ADDR_PRIMARY);
            default_address_applied = true;
        }

        // Read chip ID (Rückgabewert wird wie in C ignoriert)
        let mut id_buf = [0u8; 1];
        if Self::read_register_buffer(bus, BMP5XX_REG_CHIP_ID, &mut id_buf) {
            chip_id = id_buf[0];
        }

        if !known(chip_id) {
            // Try secondary I2C address
            if default_address_applied {
                bus.set_address(BMP5XX_I2C_ADDR_SECONDARY);
                let mut id_buf2 = [0u8; 1];
                if Self::read_register_buffer(bus, BMP5XX_REG_CHIP_ID, &mut id_buf2) {
                    chip_id = id_buf2[0];
                }

                if !known(chip_id) {
                    if bus.kind() == BusKind::Spi {
                        bus.release_cs();
                    }
                    bus.set_address(0);
                    return None;
                }
            } else {
                if bus.kind() == BusKind::Spi {
                    bus.release_cs();
                }
                return None;
            }
        }

        // Soft reset
        bus.write_reg(BMP5XX_REG_CMD, BMP5XX_CMD_SOFT_RESET);
        bus.delay_ms(5); // Wait for reset to complete

        // Configure DSP: enable pressure and temperature compensation, IIR output
        bus.write_reg(
            BMP5XX_REG_DSP_CONFIG,
            BMP5XX_DSP_COMP_PRESS_TEMP | BMP5XX_DSP_SHDW_SEL_IIR,
        );

        // Configure IIR filter: register value 4 selects coefficient 15 for both pressure and temperature
        // This provides good smoothing while maintaining reasonable response time
        let iir_config = (BMP5XX_IIR_COEF_15 & BMP5XX_IIR_PRESS_MASK)
            | ((BMP5XX_IIR_COEF_15 & BMP5XX_IIR_PRESS_MASK) << BMP5XX_IIR_TEMP_SHIFT);
        bus.write_reg(BMP5XX_REG_DSP_IIR, iir_config);

        // Configure oversampling
        bus.write_reg(
            BMP5XX_REG_OSR_CONFIG,
            BMP5XX_OSR_PRESS_128X | BMP5XX_OSR_TEMP_4X | BMP5XX_OSR_PRESS_EN,
        );

        // Set normal mode with 50Hz ODR for continuous measurement
        // This way data is always ready when we want to read it
        let odr_config = BMP5XX_ODR_50_HZ | BMP5XX_MODE_NORMAL;
        bus.write_reg(BMP5XX_REG_ODR_CONFIG, odr_config);

        // Wait for bus to be free
        while bus.busy(&mut false) {}

        Some(Self {
            up: 0,
            ut: 0,
            sensor_data: [0; BMP5XX_DATA_FRAME_SIZE],
            chip_id,
        })
    }

    fn combined_read(&self) -> bool {
        true
    }
    fn ut_delay(&self) -> u32 {
        0
    }
    fn up_delay(&self) -> u32 {
        15000 // 15ms - sufficient for Normal mode shadow register reads
    }

    // Dummy - temperature is read with pressure
    //
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxStartUT
    fn start_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    // Dummy - temperature is read with pressure
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxReadUT
    fn read_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    // Dummy - temperature is read with pressure
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxGetUT
    fn get_ut<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        true
    }

    /// Start pressure measurement. In Normal mode this is a no-op.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxStartUP
    fn start_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        // In normal mode, measurements run continuously - nothing to start
        true
    }

    /// Read pressure and temperature raw data from BMP5XX (6 bytes: 3 temperature + 3 pressure).
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxReadUP
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // Use synchronous read for I2C - async reads can get stuck on PICO
        // Read temperature and pressure data (6 bytes starting from TEMP_DATA_XLSB)
        Self::read_register_buffer(bus, BMP5XX_REG_TEMP_DATA_XLSB, &mut self.sensor_data)
    }

    /// Parse raw pressure and temperature data from buffer.
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxGetUP
    fn get_up<B: DeviceBus>(&mut self, _bus: &mut B) -> bool {
        // Parse temperature (24-bit, signed)
        self.ut = (self.sensor_data[0] as u32)
            | ((self.sensor_data[1] as u32) << 8)
            | ((self.sensor_data[2] as u32) << 16);

        // Parse pressure (24-bit, unsigned)
        self.up = (self.sensor_data[3] as u32)
            | ((self.sensor_data[4] as u32) << 8)
            | ((self.sensor_data[5] as u32) << 16);

        true
    }

    /// Calculate compensated pressure and temperature from raw values.
    /// BMP5XX outputs already compensated data:
    /// - Temperature: raw / 65536 = deg C, converted to centidegrees
    /// - Pressure: raw / 64 = Pa
    ///
    /// C: src/main/drivers/barometer/barometer_bmp5xx.c: bmp5xxCalculate
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        // Handle signed temperature (24-bit to 32-bit sign extension)
        let mut temp_raw = self.ut as i32;
        if temp_raw & 0x800000 != 0 {
            // If negative (sign bit set)
            temp_raw |= 0xFF000000u32 as i32; // Sign extend to 32-bit
        }

        // Temperature in centidegrees (for Betaflight compatibility)
        // raw / 65536 * 100 = raw / 655.36 ≈ raw * 100 / 65536
        let temp_centi = ((temp_raw as i64 * 100) / 65536) as i32;

        // Pressure in Pa
        // raw / 64 = pressure in Pa
        let press_pa = self.up / 64;

        *temperature = temp_centi;
        *pressure = press_pa as i32;
    }
}

impl Bmp5xx {
    /// Gelesene Chip-Kennung (0x50=BMP580, 0x51=BMP581).
    ///
    /// C: `detectedChip` in `bmp5xxDetect`
    pub fn chip_id(&self) -> u8 {
        self.chip_id
    }
}
