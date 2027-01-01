// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_ak9916.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

const AK9916_MAG_I2C_ADDRESS: u8 = 0x0C;

// Register
const AK9916_REG_WIA2: u8 = 0x01; // device ID, 0x09 on the AK9916
const AK9916_REG_ST1: u8 = 0x10; // bit0 DRDY, bit1 DOR
const AK9916_REG_CNTL2: u8 = 0x31; // measurement mode
const AK9916_REG_CNTL3: u8 = 0x32; // bit0 SRST (soft reset)

const AK9916_DEVICE_ID: u8 = 0x09;

const AK9916_ST1_DATA_READY: u8 = 0x01;

const AK9916_ST2_MAG_SENSOR_OVERFLOW: u8 = 0x08;

const AK9916_CNTL3_SOFT_RESET: u8 = 0x01;

// CNTL2 measurement modes
const AK9916_MODE_CONT_100_HZ: u8 = 0x08;

const AK9916_ODR_HZ: u32 = 100;

// 0.15 uT/LSB, 1uT = 10mG, so raw * 3 / 2 gives milligauss
const AK9916_MAG_MG_SCALE_NUM: i32 = 3;
const AK9916_MAG_MG_SCALE_DEN: i32 = 2;

// ST1(0x10) .. ST2(0x18): status, X/Y/Z, temperature, status
const AK9916_SAMPLE_REGS_LEN: usize = 9;

/// Lesevorgänge ohne neue Daten, bevor die Betriebsart neu gesetzt wird, um einen
/// Baustein zu retten, der seine Konfiguration verloren hat (z. B. nach einem Reset
/// seines Host-MCU). Wird bei jeder Initialisierung gelöscht.
const AK9916_NO_DATA_RETRIES: u8 = 25;

/// AK09916 an I2C; das in C modul-statische `noDataCount` liegt hier als Feld.
pub struct Ak9916 {
    /// C: `static uint8_t noDataCount`, compass_ak9916.c:107
    no_data_count: u8,
    odr_hz: u32,
}

impl Ak9916 {
    /// C: src/main/drivers/compass/compass_ak9916.c:119
    fn setup_mode<B: DeviceBus>(bus: &mut B) -> bool {
        if !bus.write_reg(AK9916_REG_CNTL2, AK9916_MODE_CONT_100_HZ) {
            return false;
        }

        // Betriebsart zurücklesen, damit ein Baustein, der nicht antwortet (z. B. ein
        // GPS-Modul, das die I2C-Brücke zu seinem Magnetometer nie freischaltete), als
        // Fehler gemeldet wird, statt still Nullen zu liefern.
        let mut mode = [0u8; 1];
        if !bus.read_regs(AK9916_REG_CNTL2, &mut mode) {
            return false;
        }

        (mode[0] & 0x1F) == AK9916_MODE_CONT_100_HZ
    }
}

impl MagDriver for Ak9916 {
    /// C: src/main/drivers/compass/compass_ak9916.c:196
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        // Nur an I2C; an SPI gibt es den Baustein nicht.
        if bus.kind() != BusKind::I2c {
            return None;
        }

        if bus.address() == 0 {
            bus.set_address(AK9916_MAG_I2C_ADDRESS);
        }

        // WIA2, nicht WIA1: die Firmenkennung des AK9916 ist 0x48, dieselbe, die die
        // AK8975/AK8963-Treiber an derselben Adresse als WHO_AM_I akzeptieren.
        let mut device_id = [0u8; 1];
        if !bus.read_regs(AK9916_REG_WIA2, &mut device_id) {
            return None;
        }
        if device_id[0] != AK9916_DEVICE_ID {
            return None;
        }

        Some(Self {
            no_data_count: 0,
            odr_hz: 0,
        })
    }

    /// C: src/main/drivers/compass/compass_ak9916.c:137
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.no_data_count = 0;

        if !bus.write_reg(AK9916_REG_CNTL3, AK9916_CNTL3_SOFT_RESET) {
            return false;
        }
        bus.delay_ms(1);

        if !Self::setup_mode(bus) {
            return false;
        }

        // Dauerhafte Messung mit fester 100-Hz-ODR, damit die Kompass-Aufgabe ihre
        // Lesezugriffe entsprechend planen kann.
        self.odr_hz = AK9916_ODR_HZ;

        true
    }

    /// C: src/main/drivers/compass/compass_ak9916.c:161
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        let mut buf = [0u8; AK9916_SAMPLE_REGS_LEN];

        // Das Lesen des ganzen Blocks ST1..ST2 in einer Transaktion garantiert einen
        // konsistenten Messwert, und das Lesen von ST2 gibt die Datenregister für die
        // nächste Messung wieder frei.
        if !bus.read_regs(AK9916_REG_ST1, &mut buf) {
            return false;
        }

        let [st1, x0, x1, y0, y1, z0, z1, _temperature, st2] = buf;

        if (st1 & AK9916_ST1_DATA_READY) == 0 {
            self.no_data_count = self.no_data_count.wrapping_add(1);
            if self.no_data_count >= AK9916_NO_DATA_RETRIES {
                self.no_data_count = 0;
                Self::setup_mode(bus);
            }
            return false;
        }
        self.no_data_count = 0;

        // Überlaufene Messwerte werden verworfen, siehe Datenblatt des AK9916
        if st2 & AK9916_ST2_MAG_SENSOR_OVERFLOW != 0 {
            return false;
        }

        let axis = |lo: u8, hi: u8| {
            let raw = i32::from(i16::from_le_bytes([lo, hi]));
            ((raw * AK9916_MAG_MG_SCALE_NUM) / AK9916_MAG_MG_SCALE_DEN)
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        };
        *data = [axis(x0, x1), axis(y0, y1), axis(z0, z1)];

        true
    }

    fn odr_hz(&self) -> u32 {
        self.odr_hz
    }
}
