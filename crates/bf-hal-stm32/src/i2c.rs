// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_i2c_stm32f4xx.c und src/main/drivers/bus_i2c_utils.c
//! I2C der STM32F4 als Master, ein Registerzugriff je Auftrag, Ablauf im Interrupt.

use crate::mmio::Mmio;

pub const I2C1_BASE: u32 = 0x4000_5400;

const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const OAR1: u32 = 0x08;
const DR: u32 = 0x10;
const SR1: u32 = 0x14;
const SR2: u32 = 0x18;
const CCR: u32 = 0x1C;
const TRISE: u32 = 0x20;

const CR1_PE: u32 = 1 << 0;
const CR1_START: u32 = 1 << 8;
const CR1_STOP: u32 = 1 << 9;
const CR1_ACK: u32 = 1 << 10;
const CR1_POS: u32 = 1 << 11;

const CR2_ITERREN: u32 = 1 << 8;
const CR2_ITEVTEN: u32 = 1 << 9;
const CR2_ITBUFEN: u32 = 1 << 10;

const SR1_SB: u32 = 1 << 0;
const SR1_ADDR: u32 = 1 << 1;
const SR1_BTF: u32 = 1 << 2;
const SR1_RXNE: u32 = 1 << 6;
const SR1_TXE: u32 = 1 << 7;
const SR1_BERR: u32 = 1 << 8;
const SR1_ARLO: u32 = 1 << 9;
const SR1_AF: u32 = 1 << 10;
const SR1_OVR: u32 = 1 << 11;
const SR1_ERRORS: u32 = SR1_BERR | SR1_ARLO | SR1_AF | SR1_OVR;

const CCR_FS: u32 = 1 << 15;
/// `I2C_AcknowledgedAddress_7bit`; Bit 14 muss laut RM0090 gesetzt bleiben.
const OAR1_7BIT: u32 = 0x4000;

/// Längster Lesevorgang der Sensortreiber ist 24 Byte (BMP280).
pub const MAX_READ: usize = 32;

/// C: `I2C_TIMEOUT_US`
pub const TIMEOUT_US: u32 = 10_000;

/// Abfragen, bis eine Startbedingung gesendet ist. C wartet im Interrupt unbegrenzt.
const START_POLLS: u32 = 2_000;

/// Werte für `CR2.FREQ`, `CCR` und `TRISE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub freq: u32,
    pub ccr: u32,
    pub trise: u32,
}

/// C: `I2C_Init` in `stm32f4xx_i2c.c:180`, Tastverhältnis 2
pub fn timing(pclk1_hz: u32, clock_khz: u16) -> Timing {
    let freq = pclk1_hz / 1_000_000;
    let hz = u32::from(clock_khz.max(1)) * 1000;
    if hz <= 100_000 {
        Timing {
            freq,
            ccr: (pclk1_hz / (hz * 2)).clamp(4, 0xFFF),
            trise: freq + 1,
        }
    } else {
        Timing {
            freq,
            ccr: (pclk1_hz / (hz * 3)).clamp(1, 0xFFF) | CCR_FS,
            trise: freq * 300 / 1000 + 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Write(u8),
    /// Anzahl Bytes, `1..=MAX_READ`
    Read(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Started,
    /// Die letzte Stoppbedingung läuft noch: nochmals versuchen.
    StopPending,
    /// Auftrag läuft noch oder Länge unzulässig.
    Refused,
}

pub struct I2c<M> {
    mmio: M,
    base: u32,
    busy: bool,
    error: bool,
    needs_init: bool,
    address: u8,
    reg: u8,
    reading: bool,
    len: i8,
    write: u8,
    data: [u8; MAX_READ],
    fresh: bool,
    /// Registernummer ist gesendet
    register_sent: bool,
    /// Nächstes Byte, -1 = Registernummer
    index: i8,
}

impl<M: Mmio> I2c<M> {
    pub const fn new(mmio: M, base: u32) -> Self {
        Self {
            mmio,
            base,
            busy: false,
            error: false,
            needs_init: true,
            address: 0,
            reg: 0,
            reading: false,
            len: 0,
            write: 0,
            data: [0; MAX_READ],
            fresh: false,
            register_sent: false,
            index: 0,
        }
    }

    fn read(&self, reg: u32) -> u32 {
        self.mmio.read(self.base + reg)
    }

    fn set(&self, reg: u32, bits: u32) {
        self.mmio.modify(self.base + reg, 0, bits);
    }

    fn clear(&self, reg: u32, bits: u32) {
        self.mmio.modify(self.base + reg, bits, 0);
    }

    /// Richtet die Einheit ein. Takt und Rücksetzen über RCC sowie die Pins macht der Aufrufer.
    ///
    /// C: src/platform/STM32/bus_i2c_stm32f4xx.c:434
    pub fn init(&mut self, t: Timing) {
        let b = self.base;
        self.mmio.write(b + CR2, t.freq);
        self.mmio.write(b + CR1, 0);
        self.mmio.write(b + TRISE, t.trise);
        self.mmio.write(b + CCR, t.ccr);
        self.mmio.write(b + CR1, CR1_PE);
        self.mmio.write(b + CR1, CR1_PE | CR1_ACK);
        self.mmio.write(b + OAR1, OAR1_7BIT);
        self.busy = false;
        self.error = false;
        self.fresh = false;
        self.register_sent = false;
        self.needs_init = false;
    }

    pub fn needs_init(&self) -> bool {
        self.needs_init
    }

    /// Bricht nach einer Zeitüberschreitung ab. Vor dem nächsten Auftrag ist [`I2c::init`] nötig.
    ///
    /// `C-FIX(F-050)`: C ruft `i2cInit` auf, das wegen der eigenen Pinbelegung sofort zurückkehrt.
    pub fn abort(&mut self) {
        self.clear(CR2, CR2_ITEVTEN | CR2_ITERREN | CR2_ITBUFEN);
        self.busy = false;
        self.error = true;
        self.needs_init = true;
    }

    /// Beginnt einen Auftrag. `reg == 0xFF`: ohne Registernummer.
    ///
    /// C: src/platform/STM32/bus_i2c_stm32f4xx.c:173 (`i2cWriteBuffer`), :259 (`i2cReadBuffer`)
    pub fn start(&mut self, address: u8, reg: u8, job: Job) -> Start {
        let length_ok = match job {
            Job::Write(_) => true,
            Job::Read(n) => (1..=MAX_READ).contains(&usize::from(n)),
        };
        if self.busy || self.needs_init || !length_ok {
            return Start::Refused;
        }
        if self.read(CR1) & CR1_STOP != 0 {
            return Start::StopPending;
        }
        self.address = address;
        self.reg = reg;
        (self.reading, self.len, self.write) = match job {
            Job::Write(value) => (false, 1, value),
            Job::Read(n) => (true, n as i8, 0),
        };
        self.busy = true;
        self.error = false;
        self.fresh = false;
        // C-FIX(F-049): Nach einem Abbruch mitten im Lesen bliebe das sonst gesetzt.
        self.register_sent = false;
        self.set(CR1, CR1_START);
        self.set(CR2, CR2_ITEVTEN | CR2_ITERREN);
        Start::Started
    }

    /// C: `i2cBusy`
    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> bool {
        self.error
    }

    /// Kopiert die Bytes eines gelungenen Lesevorgangs, einmal je Vorgang.
    pub fn take(&mut self, buf: &mut [u8]) -> bool {
        if self.busy || !self.fresh {
            return false;
        }
        self.fresh = false;
        for (to, from) in buf.iter_mut().zip(self.data) {
            *to = from;
        }
        true
    }

    fn receive(&mut self) {
        let byte = self.read(DR) as u8;
        if let Some(slot) = usize::try_from(self.index)
            .ok()
            .and_then(|i| self.data.get_mut(i))
        {
            *slot = byte;
        }
        self.index = self.index.saturating_add(1);
    }

    fn receive_one(&mut self) {
        self.receive();
        if self.len == self.index.saturating_add(3) {
            self.clear(CR2, CR2_ITBUFEN);
        }
        if self.len == self.index {
            self.index = self.index.saturating_add(1);
        }
    }

    fn send_next(&mut self) {
        if self.index == -1 {
            self.index = 0;
            self.mmio.write(self.base + DR, u32::from(self.reg));
            if self.reading {
                self.clear(CR2, CR2_ITBUFEN);
            }
        } else {
            self.mmio.write(self.base + DR, u32::from(self.write));
            self.index = self.index.saturating_add(1);
            if self.len == self.index {
                self.clear(CR2, CR2_ITBUFEN);
            }
        }
    }

    /// Interrupt `I2Cx_EV`.
    ///
    /// C: src/platform/STM32/bus_i2c_stm32f4xx.c:326
    pub fn on_event(&mut self) {
        let sr1 = self.read(SR1);
        if sr1 & SR1_SB != 0 {
            // EV5: Startbedingung gesendet
            self.clear(CR1, CR1_POS);
            self.set(CR1, CR1_ACK);
            self.index = 0;
            let address = u32::from(self.address) << 1;
            if self.reading && (self.register_sent || self.reg == 0xFF) {
                self.register_sent = true;
                if self.len == 2 {
                    // Die Absage gilt dem zweiten Byte.
                    self.set(CR1, CR1_POS);
                }
                self.mmio.write(self.base + DR, address | 1);
            } else {
                self.mmio.write(self.base + DR, address);
                if self.reg != 0xFF {
                    self.index = -1;
                }
            }
        } else if sr1 & SR1_ADDR != 0 {
            // EV6: Adresse bestätigt; das Lesen von SR2 gibt den Bus frei
            let receiving = self.reading && self.register_sent;
            if receiving && self.len == 1 {
                self.clear(CR1, CR1_ACK);
                self.read(SR2);
                self.set(CR1, CR1_STOP);
                self.set(CR2, CR2_ITBUFEN);
            } else {
                self.read(SR2);
                match self.len {
                    2 if receiving => {
                        self.clear(CR1, CR1_ACK);
                        self.clear(CR2, CR2_ITBUFEN);
                    }
                    3 if receiving => self.clear(CR2, CR2_ITBUFEN),
                    _ => self.set(CR2, CR2_ITBUFEN),
                }
            }
        } else if sr1 & SR1_BTF != 0 {
            if self.reading && self.register_sent {
                let missing = self.len.saturating_sub(self.index);
                if missing > 3 {
                    // C-FIX(F-051): Interrupt kam zu spät, es ist noch nicht das Ende.
                    self.receive_one();
                } else if missing == 3 {
                    // EV7_2: drei Bytes stehen noch aus, zwei davon sind da
                    self.clear(CR1, CR1_ACK);
                    self.receive();
                    self.set(CR1, CR1_STOP);
                    self.receive();
                    self.set(CR2, CR2_ITBUFEN);
                } else {
                    // EV7_3
                    self.set(CR1, CR1_STOP);
                    self.receive();
                    self.receive();
                    self.index = self.index.saturating_add(1);
                }
            } else if self.reading {
                // Registernummer ist draussen: erneuter Start zum Lesen
                self.set(CR1, CR1_START);
                self.register_sent = true;
                if !self.mmio.wait(self.base + CR1, CR1_START, 0, START_POLLS) {
                    self.abort();
                    return;
                }
            } else if self.index < self.len {
                // C-FIX(F-051): Registernummer ist draussen, das Datenbyte fehlt noch.
                self.send_next();
            } else {
                // EV8_2: Schreiben fertig
                self.set(CR1, CR1_STOP);
                self.index = self.index.saturating_add(1);
            }
        } else if sr1 & SR1_RXNE != 0 {
            // EV7
            self.receive_one();
        } else if sr1 & SR1_TXE != 0 {
            // EV8
            self.send_next();
        }
        if self.busy && self.index == self.len.saturating_add(1) {
            self.register_sent = false;
            self.clear(CR2, CR2_ITEVTEN | CR2_ITERREN);
            self.fresh = self.reading;
            self.busy = false;
        }
    }

    /// Interrupt `I2Cx_ER`.
    ///
    /// C: src/platform/STM32/bus_i2c_stm32f4xx.c:295. Steht noch eine Startbedingung aus, wartet C hier unbegrenzt
    /// und richtet im Interrupt neu ein; das übernimmt [`I2c::needs_init`] ausserhalb des Interrupts.
    pub fn on_error(&mut self) {
        let sr1 = self.read(SR1);
        self.error = true;
        self.read(SR2);
        self.clear(CR2, CR2_ITBUFEN | CR2_ITEVTEN | CR2_ITERREN);
        if sr1 & SR1_ARLO == 0 && self.read(CR1) & CR1_STOP == 0 {
            if self.read(CR1) & CR1_START != 0 {
                self.needs_init = true;
            } else {
                self.set(CR1, CR1_STOP);
            }
        }
        self.clear(SR1, SR1_ERRORS);
        self.busy = false;
    }
}

/// Die beiden Leitungen als Open-Drain-Ausgänge.
pub trait Lines {
    fn scl(&mut self, high: bool);
    fn sda(&mut self, high: bool);
    fn scl_is_high(&mut self) -> bool;
    fn sda_is_high(&mut self) -> bool;
    fn delay_us(&mut self, us: u32);
}

/// C: `UNSTICK_CLK_US`
const UNSTICK_CLK_US: u32 = 10;

/// Taktet einen hängenden Baustein frei und sendet eine Stoppbedingung. `true`: Beide Leitungen sind danach high.
///
/// C: src/main/drivers/bus_i2c_utils.c:58
pub fn unstick(l: &mut impl Lines) -> bool {
    const HALF: u32 = UNSTICK_CLK_US / 2;
    fn wait_stretch(l: &mut impl Lines) {
        for _ in 0..500 / UNSTICK_CLK_US {
            if l.scl_is_high() {
                break;
            }
            l.delay_us(UNSTICK_CLK_US);
        }
    }
    l.scl(true);
    l.sda(true);
    for _ in 0..9 {
        wait_stretch(l);
        l.scl(false);
        l.delay_us(HALF);
        l.scl(true);
        l.delay_us(HALF);
    }
    wait_stretch(l);
    l.scl(false);
    l.delay_us(HALF);
    l.sda(false);
    l.delay_us(HALF);
    l.scl(true);
    l.delay_us(HALF);
    l.sda(true);
    l.delay_us(HALF);
    l.scl_is_high() && l.sda_is_high()
}

/// Schaltet I2C1 ein und setzt es zurück.
///
/// C: `RCC_ClockCmd(hw->rcc, ENABLE)`, `I2C_DeInit`
#[cfg(feature = "stm32f4")]
pub fn enable_i2c1() {
    let rcc = stm32_metapac::RCC;
    rcc.apb1enr().modify(|r| r.set_i2c1en(true));
    let _ = rcc.apb1enr().read();
    rcc.apb1rstr().modify(|r| r.set_i2c1rst(true));
    let _ = rcc.apb1rstr().read();
    rcc.apb1rstr().modify(|r| r.set_i2c1rst(false));
    let _ = rcc.apb1rstr().read();
}
