// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/serial_uart_pinconfig.c und serial_uart_hw.c

//! Serielle Schnittstellen aus der Konfiguration, ohne Hardwarezugriff.

use bf_config::gen_pg::SerialPinConfig;
use bf_config::pg::Config;
use bf_hal_stm32::gpio::{Pin, Pull, SerialPad};

use crate::gyro_wiring::tag_to_pin;
use crate::hal::{has_pin, Gpio, Settings};

/// Pins einer Schnittstelle
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UartWiring {
    /// 1..=6
    pub id: u8,
    pub tx: Option<Pin>,
    pub rx: Option<Pin>,
    /// Schaltet den Inverter auf dem Board, high = invertiert
    pub inverter: Option<Pin>,
}

/// `None`: weder TX noch RX ist eingestellt, freigegeben und an dieser Schnittstelle möglich. C: `uartPinConfigure`
pub fn uart_wiring(cfg: &Config, gpio: &Gpio, id: u8) -> Option<UartWiring> {
    let c = cfg.get::<SerialPinConfig>();
    let index = usize::from(id.checked_sub(1)?);
    let allowed = |tags: &[u8]| tag_to_pin(*tags.get(index)?).filter(|p| gpio.check(*p).is_ok());
    let tx = allowed(&c.ioTagTx).filter(|p| has_pin(id, *p, true));
    let rx = allowed(&c.ioTagRx).filter(|p| has_pin(id, *p, false));
    if tx.is_none() && rx.is_none() {
        return None;
    }
    Some(UartWiring {
        id,
        tx,
        rx,
        inverter: allowed(&c.ioTagInverter),
    })
}

/// Nummern der seriellen Anschlüsse, die das Board hat, für die App: USB (20) und UART (ab 51).
/// Rückgabe: Liste und Anzahl.
///
/// C: `serialPortIdentifiers` (src/main/io/serial.c:72), `serialIsPortAvailable` (serial.c:634)
pub fn port_list(cfg: &Config, gpio: &Gpio) -> ([i8; 7], usize) {
    let mut list = [20; 7];
    let mut count = 1;
    for id in 1..=6u8 {
        if uart_wiring(cfg, gpio, id).is_some() {
            if let Some(slot) = list.get_mut(count) {
                *slot = 50 + id as i8;
                count += 1;
            }
        }
    }
    (list, count)
}

/// Einstellung beim Öffnen. C: `portMode_e` und `portOptions_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub line: Settings,
    pub inverted: bool,
    /// Gegentakt im Eindrahtbetrieb. C: `SERIAL_BIDIR_PP`
    pub push_pull: bool,
    /// C: `SERIAL_PULL_NONE`
    pub no_pull: bool,
    /// C: `SERIAL_PULL_SMARTAUDIO`
    pub smart_audio: bool,
    /// TX nur treiben, wenn die Gegenseite Strom hat. C: `SERIAL_CHECK_TX`
    pub check_tx: bool,
}

impl Options {
    /// Senden und Empfangen, 8N1, ohne Besonderheiten
    pub const fn new(baud: u32) -> Self {
        Self {
            line: Settings {
                baud,
                rx: true,
                tx: true,
                two_stop_bits: false,
                even_parity: false,
                half_duplex: false,
            },
            inverted: false,
            push_pull: false,
            no_pull: false,
            smart_audio: false,
            check_tx: false,
        }
    }

    /// Richtungen ohne Pin fallen weg. C: `uartSanitizeMode`
    pub fn sanitized(mut self, wiring: &UartWiring) -> Self {
        let tx_pin = wiring.tx.is_some();
        self.line.tx &= tx_pin;
        self.line.rx &= wiring.rx.is_some() || self.line.half_duplex && tx_pin;
        self
    }

    /// Eindraht am TX-Pin; ohne ihn gelten die Pins einzeln wie in C.
    pub fn single_wire(&self, wiring: &UartWiring) -> bool {
        self.line.half_duplex && wiring.tx.is_some()
    }

    /// C: `serialOptions_pushPull`, `serialOptions_pull`; ohne Eindraht immer Gegentakt mit Pull-up
    pub fn pad(&self, wiring: &UartWiring) -> SerialPad {
        if !self.single_wire(wiring) {
            return SerialPad {
                open_drain: false,
                pull: Pull::Up,
                input: false,
            };
        }
        let pull = match (self.smart_audio, self.no_pull, self.inverted) {
            (true, ..) | (_, false, true) => Pull::Down,
            (_, true, _) => Pull::None,
            _ => Pull::Up,
        };
        SerialPad {
            open_drain: !(self.inverted || self.push_pull),
            pull,
            input: false,
        }
    }

    /// Bits je Byte auf der Leitung
    pub fn frame_bits(&self) -> u32 {
        10 + u32::from(self.line.even_parity) + u32::from(self.line.two_stop_bits)
    }
}

/// Durchgänge des Selbsttests: Baudrate, Bytes, SBUS-Format. Je Durchgang höchstens 0,1 s.
pub const TEST_RUNS: [(u32, usize, bool); 6] = [
    (9_600, 64, false),
    (100_000, 512, true),
    (115_200, 512, false),
    (420_000, 1200, false),
    (921_600, 1200, false),
    (1_870_000, 1200, false),
];

/// Byte `i` des Prüfmusters; benachbarte Bytes und Durchgänge unterscheiden sich.
pub fn test_byte(run: usize, i: usize) -> u8 {
    let x = (i as u32).wrapping_mul(2_654_435_761) ^ (run as u32 * 0x55);
    (x >> 24) as u8 ^ i as u8
}

/// Abweichung der gemessenen Dauer von der berechneten in Promille
pub fn deviation_permille(measured_us: u32, bytes: u32, frame_bits: u32, line_hz: u32) -> u32 {
    let bits = u64::from(bytes) * u64::from(frame_bits);
    let Some(expected) = (bits * 1_000_000).checked_div(line_hz.into()) else {
        return 1000;
    };
    let off = u64::from(measured_us).abs_diff(expected) * 1000;
    off.checked_div(expected).unwrap_or(1000).min(1000) as u32
}
