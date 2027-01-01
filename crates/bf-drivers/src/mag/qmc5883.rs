// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass_qmc5883.c

use super::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};

// QMC5883L I2C Address
const QMC5883L_MAG_I2C_ADDRESS: u8 = 0x0D;

// Registers
const QMC5883L_REG_RESET: u8 = 0x0B;
const QMC5883L_REG_CONF1: u8 = 0x09;
const QMC5883L_REG_CONF2: u8 = 0x0A;

// data output rates for 5883L
const QMC5883L_ODR_200HZ: u8 = 0x03 << 2;

// Sensor operation modes
const QMC5883L_MODE_STANDBY: u8 = 0x00;
const QMC5883L_MODE_CONTINUOUS: u8 = 0x01;
const QMC5883L_MODE_MASK: u8 = 0x03;

const QMC5883L_RNG_8G: u8 = 0x01 << 4;
const QMC5883L_OSR_512: u8 = 0; // C: (0x00 << 6)

// Bit 7 von CONF2 ist laut Datenblatt SOFT_RST; der Name REG_RESET bezeichnet in C
// das Register 0x0B (SET/RESET-Periode), das init mit 0x01 beschreibt.
const QMC5883L_RST: u8 = 0x80;

const QMC5883L_REG_DATA_OUTPUT_X: u8 = 0x00;
const QMC5883L_REG_DATA_UNLOCK: u8 = 0x05;
const QMC5883L_REG_STATUS: u8 = 0x06;
const QMC5883L_REG_STATUS_DRDY: u8 = 0x01;
const QMC5883L_REG_STATUS_DOR: u8 = 0x04;

const QMC5883L_REG_ID: u8 = 0x0D;
const QMC5883L_ID_VAL: u8 = 0xFF;

// QMC5883P I2C Address
const QMC5883P_I2C_ADDRESS: u8 = 0x2C;

// QMC5883P Register Addresses
const QMC5883P_REG_ID: u8 = 0x00;
const QMC5883P_REG_DATA_OUTPUT_X: u8 = 0x01;
const QMC5883P_REG_STATUS: u8 = 0x09;
const QMC5883P_REG_CONF1: u8 = 0x0A;
const QMC5883P_REG_CONF2: u8 = 0x0B;

// QMC5883P Chip ID
const QMC5883P_ID_VAL: u8 = 0x80;

// QMC5883P Configuration Values
const QMC5883P_MODE_CONTINUOUS: u8 = 0x03;
const QMC5883P_ODR_100HZ: u8 = 0x02 << 2;
const QMC5883P_RNG_8G: u8 = 0x01 << 4;
const QMC5883P_OSR1_8: u8 = 0; // C: (0x00 << 6)
const QMC5883P_OSR2_8: u8 = 0x08;

// Status register bits
const QMC5883P_STATUS_DATA_READY: u8 = 0x01;

// Special configuration registers and values
const QMC5883P_REG_XYZ_UNLOCK: u8 = 0x29;
const QMC5883P_XYZ_SIGN_CONFIG: u8 = 0x06;

// Default configuration for Betaflight
const QMC5883P_DEFAULT_CONF1: u8 =
    QMC5883P_MODE_CONTINUOUS | QMC5883P_ODR_100HZ | QMC5883P_RNG_8G | QMC5883P_OSR1_8;
const QMC5883P_DEFAULT_CONF2: u8 = QMC5883P_OSR2_8;

/// Variante des Bausteins.
/// C: `qmc_variant_e`, compass_qmc5883.c:140
#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    L,
    P,
}

/// Einheitlicher Deskriptor für die QMC5883-Varianten. Das in C ebenfalls
/// vorhandene Feld `i2c_address` wird nirgends gelesen und entfällt hier.
/// C: `qmc_descriptor_t`, compass_qmc5883.c:145
#[derive(Clone, Copy)]
struct Desc {
    variant: Variant,
    reg_status: u8,
    reg_data: u8,
    reg_data_unlock: u8,
    status_data_ready_mask: u8,
    status_data_overrun_mask: u8,
    default_odr_hz: u32,
}

/// C: `qmc5883l_desc`, compass_qmc5883.c:156
const QMC5883L_DESC: Desc = Desc {
    variant: Variant::L,
    reg_status: QMC5883L_REG_STATUS,
    reg_data: QMC5883L_REG_DATA_OUTPUT_X,
    reg_data_unlock: QMC5883L_REG_DATA_UNLOCK,
    status_data_ready_mask: QMC5883L_REG_STATUS_DRDY,
    status_data_overrun_mask: QMC5883L_REG_STATUS_DOR,
    default_odr_hz: 200,
};

/// C: `qmc5883p_desc`, compass_qmc5883.c:167
const QMC5883P_DESC: Desc = Desc {
    variant: Variant::P,
    reg_status: QMC5883P_REG_STATUS,
    reg_data: QMC5883P_REG_DATA_OUTPUT_X,
    reg_data_unlock: 0, // P hat keine Datenregister-Sperre
    status_data_ready_mask: QMC5883P_STATUS_DATA_READY,
    // P hat kein DOR-Bit; Bit 1 ist OVL (magnetischer Überlauf), keine Daten-Sperre
    status_data_overrun_mask: 0,
    default_odr_hz: 100,
};

/// C: `STATE_WAIT_DRDY`, `STATE_READ` in qmc5883Read, compass_qmc5883.c:215
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    WaitDrdy,
    Read,
}

/// Welcher Lesevorgang auf seine Bytes wartet. In C schreibt der Bustreiber die
/// Bytes in busBusy selbst in den Puffer, den das `…Start` bekommen hat; hier holt
/// `finish_read` sie vor dem nächsten Aufruf ab.
enum Pending {
    None,
    /// 1 Byte Status nach `status`
    Status,
    /// 6 Byte Messwert nach `buf`
    Data,
    /// 1 Byte Freigabe nach `buf[5]`
    Unlock,
}

/// Gemeinsamer Kern beider Varianten. Die in C funktionsstatischen Variablen von
/// `qmc5883Read` liegen hier als Felder; `detect` legt sie mit den C-Startwerten an.
struct Core {
    desc: Desc,
    /// C: `static uint8_t buf[6]` in qmc5883Read, compass_qmc5883.c:213
    buf: [u8; 6],
    /// C: `static uint8_t status = 0` in qmc5883Read, compass_qmc5883.c:214
    status: [u8; 1],
    /// C: `static enum {…} state = STATE_WAIT_DRDY` in qmc5883Read, compass_qmc5883.c:215
    state: State,
    pending: Pending,
    /// C: `static int16_t lastX = 0, lastY = 0, lastZ = 0` in qmc5883Read, compass_qmc5883.c:257
    last: [i16; 3],
    /// C: `static uint8_t stuckCount = 0` in qmc5883Read, compass_qmc5883.c:258
    stuck_count: u8,
    /// C: `magDev->magOdrHz`
    odr_hz: u32,
}

impl Core {
    fn new(desc: Desc) -> Self {
        Self {
            desc,
            buf: [0; 6],
            status: [0; 1],
            state: State::WaitDrdy,
            pending: Pending::None,
            last: [0; 3],
            stuck_count: 0,
            odr_hz: 0,
        }
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:178 (qmc5883Init)
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        // busDeviceRegister entfällt. Wie in C bricht `ack = ack && …` beim ersten
        // fehlgeschlagenen Schreiben ab; die folgenden Schreibzugriffe entfallen dann.
        let ack = match self.desc.variant {
            Variant::L => {
                let mut ack = bus.write_reg(QMC5883L_REG_RESET, 0x01);
                ack = ack
                    && bus.write_reg(
                        QMC5883L_REG_CONF1,
                        QMC5883L_MODE_CONTINUOUS
                            | QMC5883L_ODR_200HZ
                            | QMC5883L_OSR_512
                            | QMC5883L_RNG_8G,
                    );
                ack
            }
            Variant::P => {
                // Schritt 1: besonderen XYZ-Vorzeichenwert nach Register 0x29 schreiben
                let mut ack = bus.write_reg(QMC5883P_REG_XYZ_UNLOCK, QMC5883P_XYZ_SIGN_CONFIG);
                // Schritt 2: CONF1 mit Dauerbetrieb, 100 Hz ODR, 8G Bereich und OSR1=8
                ack = ack && bus.write_reg(QMC5883P_REG_CONF1, QMC5883P_DEFAULT_CONF1);
                // Schritt 3: CONF2 mit OSR2=8 Oversampling-Einstellung
                ack = ack && bus.write_reg(QMC5883P_REG_CONF2, QMC5883P_DEFAULT_CONF2);
                ack
            }
        };
        if !ack {
            return false;
        }
        self.odr_hz = self.desc.default_odr_hz;
        true
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:211 (qmc5883Read)
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        // Wie in C liefert der Bus die Bytes des beendeten Lesens vor dem nächsten
        // Aufruf in den Puffer ab, den das `…Start` bekommen hat (dort in busBusy).
        // Liefert finish_read false, gilt wie in C der alte Inhalt.
        match self.pending {
            Pending::None => {}
            Pending::Status => {
                bus.finish_read(&mut self.status);
            }
            Pending::Data => {
                bus.finish_read(&mut self.buf);
            }
            Pending::Unlock => {
                bus.finish_read(&mut self.buf[5..]);
            }
        }
        self.pending = Pending::None;

        match self.state {
            State::WaitDrdy => {
                if self.status[0] & self.desc.status_data_ready_mask != 0 {
                    if bus.start_read(self.desc.reg_data, self.buf.len() as u8) {
                        self.pending = Pending::Data;
                        self.state = State::Read;
                    }
                } else if self.status[0] & self.desc.status_data_overrun_mask != 0 {
                    // Freigabe nach Überlauf: 1 Byte nach buf[5]
                    if bus.start_read(self.desc.reg_data_unlock, 1) {
                        self.pending = Pending::Unlock;
                        self.status = [0]; // force status read next
                    }
                } else if bus.start_read(self.desc.reg_status, 1) {
                    self.pending = Pending::Status;
                }
                false
            }
            State::Read => {
                // Datenformat sind LSB/MSB-Paare für beide Varianten
                let [x0, x1, y0, y1, z0, z1] = self.buf;
                let raw = [
                    i16::from_le_bytes([x0, x1]),
                    i16::from_le_bytes([y0, y1]),
                    i16::from_le_bytes([z0, z1]),
                ];

                if self.desc.variant == Variant::P {
                    // Zusätzliche Prüfung, ursprünglich im P-Treiber; `status` bleibt
                    // dabei unverändert, nur ein gemeldeter Messwert setzt ihn auf 0.
                    if raw == [0, 0, 0] || raw == [-1, -1, -1] {
                        self.state = State::WaitDrdy;
                        return false;
                    }

                    if raw == self.last {
                        self.stuck_count = self.stuck_count.wrapping_add(1);
                        if self.stuck_count > 10 {
                            // Beim elften gleichen Wert wird einmal nichts gemeldet;
                            // lastX/Y/Z bleiben unverändert, der Zähler beginnt neu.
                            self.state = State::WaitDrdy;
                            self.stuck_count = 0;
                            return false;
                        }
                    } else {
                        self.stuck_count = 0;
                    }

                    self.last = raw;
                }

                *data = raw;
                self.state = State::WaitDrdy;
                self.status = [0];
                true
            }
        }
    }
}

/// QMC5883L an I2C oder SPI.
pub struct Qmc5883l {
    core: Core,
}

impl MagDriver for Qmc5883l {
    /// C: src/main/drivers/compass/compass_qmc5883.c:289 (qmc5883lDetect)
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(QMC5883L_MAG_I2C_ADDRESS);
        }
        // Reset zuerst schreiben – das Ergebnis wird nicht ausgewertet
        bus.write_reg(QMC5883L_REG_CONF2, QMC5883L_RST);
        bus.delay_ms(20);

        let mut sig = [0u8; 1];
        if !(bus.read_regs(QMC5883L_REG_ID, &mut sig) && sig[0] == QMC5883L_ID_VAL) {
            return None;
        }
        // Nach dem Soft-Reset muss der Baustein im Standby sein; die Kennung 0xFF
        // allein genügt nicht, um sicher zu sein, dass der QMC vorhanden ist.
        // C-FIX(F-055): C erkennt den Baustein auch, wenn dieses Lesen fehlschlägt.
        let ack = bus.read_regs(QMC5883L_REG_CONF1, &mut sig);
        if !ack || (sig[0] & QMC5883L_MODE_MASK) != QMC5883L_MODE_STANDBY {
            return None;
        }
        Some(Self {
            core: Core::new(QMC5883L_DESC),
        })
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:178 (qmc5883Init)
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.core.init(bus)
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:211 (qmc5883Read)
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        self.core.read(bus, data)
    }

    fn odr_hz(&self) -> u32 {
        self.core.odr_hz
    }
}

/// QMC5883P an I2C oder SPI.
pub struct Qmc5883p {
    core: Core,
}

impl MagDriver for Qmc5883p {
    /// C: src/main/drivers/compass/compass_qmc5883.c:322 (qmc5883pDetect)
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        // I2C-Adresse auf 0x2C setzen, wenn nicht bereits konfiguriert
        if bus.kind() == BusKind::I2c && bus.address() == 0 {
            bus.set_address(QMC5883P_I2C_ADDRESS);
        }
        // Chip-ID aus Register 0x00 lesen und gegen 0x80 prüfen
        let mut chip_id = [0u8; 1];
        if !bus.read_regs(QMC5883P_REG_ID, &mut chip_id) {
            // I2C-Kommunikation während der Erkennung fehlgeschlagen
            return None;
        }
        if chip_id[0] != QMC5883P_ID_VAL {
            // Falsche Chip-ID – kein QMC5883P oder Kommunikationsfehler
            return None;
        }
        Some(Self {
            core: Core::new(QMC5883P_DESC),
        })
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:178 (qmc5883Init)
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.core.init(bus)
    }

    /// C: src/main/drivers/compass/compass_qmc5883.c:211 (qmc5883Read)
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool {
        self.core.read(bus, data)
    }

    fn odr_hz(&self) -> u32 {
        self.core.odr_hz
    }
}
