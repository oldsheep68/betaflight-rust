// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer_ms5611.c

use super::BaroDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const MS5611_MAX_SPI_CLK_HZ: u32 = 10_000_000;
// MS5611, Standard address 0x77
const MS5611_I2C_ADDR: u8 = 0x77;

const CMD_RESET: u8 = 0x1E; // ADC reset command
const CMD_ADC_READ: u8 = 0x00; // ADC read command
const CMD_ADC_CONV: u8 = 0x40; // ADC conversion command
const CMD_ADC_D1: u8 = 0x00; // ADC D1 conversion
const CMD_ADC_D2: u8 = 0x10; // ADC D2 conversion
const CMD_ADC_4096: u8 = 0x08; // ADC OSR=4096
const CMD_PROM_RD: u8 = 0xA0; // Prom read command
const PROM_NB: usize = 8;

const MS5611_DATA_FRAME_SIZE: usize = 3;

/// Ein erkannter MS5611/MS5607. Die `static`-Variablen des C-Treibers liegen hier als Felder;
/// die Zweige um Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen,
/// weil kein Pin angeschlossen ist, und `busDeviceRegister` ebenfalls.
pub struct Ms5611 {
    /// C: `ms5611_ut`, static result of temperature measurement
    ut: u32,
    /// C: `ms5611_up`, static result of pressure measurement
    up: u32,
    /// C: `ms5611_c`, on-chip ROM
    prom: [u16; PROM_NB],
    /// C: `ms5611_osr`
    osr: u8,
    /// C: `sensor_data`
    sensor_data: [u8; MS5611_DATA_FRAME_SIZE],
}

impl Ms5611 {
    /// C: src/main/drivers/barometer/barometer_ms5611.c:97 (`ms5611Prom`).
    /// Die Rückgabe des Lesens ignoriert C; bleibt es ohne Antwort, gelten Nullen.
    fn prom_word<B: DeviceBus>(bus: &mut B, coef_num: u8) -> u16 {
        let mut rxbuf = [0u8; 2];
        bus.raw_read_regs(CMD_PROM_RD.wrapping_add(coef_num * 2), &mut rxbuf); // send PROM READ command
        u16::from_be_bytes(rxbuf)
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:136 (`ms5611ReadAdc`).
    fn read_adc<B: DeviceBus>(&mut self, bus: &mut B) {
        bus.raw_start_read(CMD_ADC_READ, MS5611_DATA_FRAME_SIZE as u8); // read ADC
    }
}

/// C: src/main/drivers/barometer/barometer_ms5611.c:106 (`ms5611CRC`): 0 bei gültiger Prüfsumme.
/// Verändert `prom` nicht; C löscht das Prüfsummen-Nibble nur vorübergehend.
pub fn crc_ok(prom: &[u16; PROM_NB]) -> bool {
    let mut p = *prom;
    let crc = u32::from(p[7] & 0xF);
    p[7] &= 0xFF00;

    let mut res: u32 = 0;
    let mut blank_eeprom = true;

    for i in 0..16 {
        let word = p[i >> 1];
        if word != 0 {
            blank_eeprom = false;
        }
        if i & 1 == 1 {
            res ^= u32::from(word & 0x00FF);
        } else {
            res ^= u32::from(word >> 8);
        }
        for _ in 0..8 {
            if res & 0x8000 != 0 {
                res ^= 0x1800;
            }
            res <<= 1;
        }
    }
    !blank_eeprom && crc == ((res >> 12) & 0xF)
}

impl BaroDriver for Ms5611 {
    /// C: src/main/drivers/barometer/barometer_ms5611.c:226
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        bus.delay_ms(10); // No idea how long the chip takes to power-up, but let's make it 10ms

        // ms5611BusInit: ohne Pins bleibt nur die SPI-Taktbegrenzung.
        if bus.kind() == BusKind::Spi {
            bus.set_max_clock(MS5611_MAX_SPI_CLK_HZ);
        }

        let default_address = bus.kind() == BusKind::I2c && bus.address() == 0;
        if default_address {
            // Default address for MS5611
            bus.set_address(MS5611_I2C_ADDR);
        }

        let mut sig = [0u8; 1];
        let mut prom = [0u16; PROM_NB];
        let mut ok = bus.raw_read_regs(CMD_PROM_RD, &mut sig) && sig[0] != 0xFF;
        if ok {
            // ms5611Reset
            bus.raw_write_reg(CMD_RESET, 1);
            bus.delay_us(2800);

            // read all coefficients
            for (i, word) in prom.iter_mut().enumerate() {
                *word = Self::prom_word(bus, i as u8);
            }

            // check crc, bail out if wrong - we are probably talking to BMP085 w/o XCLR line!
            ok = crc_ok(&prom);
        }

        if !ok {
            // fail: ms5611BusDeinit gibt bei SPI CS wieder frei.
            if bus.kind() == BusKind::Spi {
                bus.release_cs();
            }
            if default_address {
                bus.set_address(0);
            }
            return None;
        }

        Some(Self {
            ut: 0,
            up: 0,
            prom,
            osr: CMD_ADC_4096,
            sensor_data: [0; MS5611_DATA_FRAME_SIZE],
        })
    }

    // C setzt `combined_read` nicht.
    fn combined_read(&self) -> bool {
        false
    }
    /// C: `baro->ut_delay = 10000` (barometer_ms5611.c:262)
    fn ut_delay(&self) -> u32 {
        10000
    }
    /// C: `baro->up_delay = 10000` (barometer_ms5611.c:263)
    fn up_delay(&self) -> u32 {
        10000
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:141
    fn start_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // D2 (temperature) conversion start!
        bus.raw_start_write(
            CMD_ADC_CONV.wrapping_add(CMD_ADC_D2).wrapping_add(self.osr),
            1,
        )
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:146
    fn read_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Wie in C holt busBusy auch hier die Bytes eines noch laufenden Lesezugriffs
        // nach sensor_data, bevor ms5611ReadAdc ein neues Lesen beginnt.
        bus.finish_read(&mut self.sensor_data);
        // C meldet true, auch wenn das Lesen nicht beginnt; dann gelten alte Bytes.
        self.read_adc(bus);
        true
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:157
    fn get_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // In C holt busBusy die Bytes eines laufenden Lesezugriffs nach sensor_data;
        // fehlt der Zugriff, gilt wie dort der alte Inhalt.
        bus.finish_read(&mut self.sensor_data);
        let [s0, s1, s2] = self.sensor_data;
        self.ut = u32::from(s0) << 16 | u32::from(s1) << 8 | u32::from(s2);
        true
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:168
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // D1 (pressure) conversion start!
        bus.raw_start_write(
            CMD_ADC_CONV.wrapping_add(CMD_ADC_D1).wrapping_add(self.osr),
            1,
        )
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:173
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        // Wie bei read_ut: busBusy holt in C die Bytes eines noch laufenden Lesezugriffs
        // nach sensor_data, bevor ms5611ReadAdc ein neues Lesen beginnt.
        bus.finish_read(&mut self.sensor_data);
        self.read_adc(bus);
        true
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:184
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        if bus.busy(&mut false) {
            return false;
        }
        bus.finish_read(&mut self.sensor_data);
        let [s0, s1, s2] = self.sensor_data;
        self.up = u32::from(s0) << 16 | u32::from(s1) << 8 | u32::from(s2);
        true
    }

    /// C: src/main/drivers/barometer/barometer_ms5611.c:195
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        let dt = i64::from(self.ut) - i64::from(self.prom[5]) * 256;
        let mut off = (i64::from(self.prom[2]) << 16) + ((i64::from(self.prom[4]) * dt) >> 7);
        let mut sens = (i64::from(self.prom[1]) << 15) + ((i64::from(self.prom[3]) * dt) >> 8);
        let mut temp = 2000 + ((dt * i64::from(self.prom[6])) >> 23);

        if temp < 2000 {
            // temperature lower than 20degC
            let mut delt = temp - 2000;
            delt = 5 * delt * delt;
            off -= delt >> 1;
            sens -= delt >> 2;
            if temp < -1500 {
                // temperature lower than -15degC
                delt = temp + 1500;
                delt = delt * delt;
                off -= 7 * delt;
                sens -= (11 * delt) >> 1;
            }
            temp -= (dt * dt) >> 31;
        }
        // C speichert das Ergebnis in uint32_t press und überträgt es in int32_t.
        let press = ((((i64::from(self.up) * sens) >> 21) - off) >> 15) as u32;
        *pressure = press as i32;
        *temperature = temp as i32;
    }
}
