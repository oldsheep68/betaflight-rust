// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_hmc5883l.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// 10 MHz max SPI frequency
const HMC5883_MAX_SPI_CLK_HZ: u32 = 10_000_000;

// HMC5883L, default address 0x1E
const HMC5883_MAG_I2C_ADDRESS: u8 = 0x1E;
const HMC5883_DEVICE_ID: u8 = 0x48;

const HMC58X3_REG_CONFA: u8 = 0x00;
const HMC58X3_REG_CONFB: u8 = 0x01;
const HMC58X3_REG_MODE: u8 = 0x02;
const HMC58X3_REG_DATA: u8 = 0x03;
const HMC58X3_REG_IDA: u8 = 0x0A;

const HMC_CONFA_NORMAL: u8 = 0x00;
const HMC_CONFA_DOR_75HZ: u8 = 0x6 << 2;
const HMC_CONFA_8_SAMLES: u8 = 0x3 << 5;
const HMC_CONFB_GAIN_1_3GA: u8 = 0x1 << 5;
const HMC_MODE_CONTINOUS: u8 = 0x00;

/// HMC5883L und HMC5983 an I2C oder SPI. Die in C funktionsstatischen
/// Variablen von `hmc5883lRead` liegen hier als Felder; `detect` legt sie an.
pub struct Hmc5883l {
    /// C: `static uint8_t buf[6]` in hmc5883lRead, compass_hmc5883l.c:204
    buf: [u8; 6],
    /// C: `static bool pendingRead = true` in hmc5883lRead, compass_hmc5883l.c:205
    pending_read: bool,
    odr_hz: u32,
}

impl MagDriver for Hmc5883l {
    /// C: src/main/drivers/compass/compass_hmc5883l.c:242
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::Spi {
            // C: hmc5883SpiInit, compass_hmc5883l.c:190. busDeviceRegister und die
            // Pin-Funktionen entfallen, CS als Ausgang und Takt geht an set_max_clock.
            bus.set_max_clock(HMC5883_MAX_SPI_CLK_HZ);
        }
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(HMC5883_MAG_I2C_ADDRESS);
        }
        let mut sig = [0u8; 1];
        (bus.read_regs(HMC58X3_REG_IDA, &mut sig) && sig[0] == HMC5883_DEVICE_ID).then_some(Self {
            buf: [0; 6],
            pending_read: true,
            odr_hz: 0,
        })
    }

    /// C: src/main/drivers/compass/compass_hmc5883l.c:225
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // Testbetrieb verlassen; die Rückgaben der Schreibzugriffe wertet C nicht aus.
        // Register A: 8 Samples, 75 Hz, normale Messung; Register B: Verstärkung 1.3 Ga;
        // Mode-Register: Continuous-Conversion.
        bus.write_reg(
            HMC58X3_REG_CONFA,
            HMC_CONFA_8_SAMLES | HMC_CONFA_DOR_75HZ | HMC_CONFA_NORMAL,
        );
        bus.write_reg(HMC58X3_REG_CONFB, HMC_CONFB_GAIN_1_3GA);
        bus.write_reg(HMC58X3_REG_MODE, HMC_MODE_CONTINOUS);

        bus.delay_ms(100);

        // Der Interruptzweig (hmc5883lConfigureDataReadyInterruptHandling) entfällt:
        // Es ist kein Pin angeschlossen.
        self.odr_hz = 75; // HMC_CONFA_DOR_75HZ
        true
    }

    /// C: src/main/drivers/compass/compass_hmc5883l.c:202
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        if self.pending_read {
            if bus.start_read(HMC58X3_REG_DATA, self.buf.len() as u8) {
                self.pending_read = false;
            }
            return false;
        }

        // Die Bytes des beendeten Lesens holen, unmittelbar vor der ersten
        // Verwendung; liefert finish_read false, gilt wie in C der alte Inhalt.
        bus.finish_read(&mut self.buf);

        // Registerfolge im Baustein: X, Z, Y, je oberes Byte zuerst.
        let [x0, x1, z0, z1, y0, y1] = self.buf;
        *data = [
            i16::from_be_bytes([x0, x1]),
            i16::from_be_bytes([y0, y1]),
            i16::from_be_bytes([z0, z1]),
        ];

        self.pending_read = true;

        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
