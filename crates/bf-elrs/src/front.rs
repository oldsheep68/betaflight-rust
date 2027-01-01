// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx_spi_common.c
//! Kopplungsknopf und Leuchte des Empfängers. C hält beides in statischen
//! Variablen von `rx_spi_common.c`; hier besitzt der Aufrufer den Zustand in
//! [`Front`]. Die Leuchte kennt den Pegel des Pins, nicht nur ein/aus, weil
//! `rxSpiLedToggle` den Pin kippt, ohne die Inversion zu beachten.

use crate::{Hardware, Link, Poll};

/// Blinkabstand im Koppelbetrieb. C: `INTERVAL_RX_BIND_MS`
const INTERVAL_RX_BIND_MS: u32 = 250;
/// Blinkabstand bei fehlendem Paket. C: `INTERVAL_RX_LOSS_MS`
const INTERVAL_RX_LOSS_MS: u32 = 1000;

/// Leuchte am Pin. C: `ledPin`, `ledInversion` und die Zeiten in `rx_spi_common.c`
pub struct Led {
    /// C: `ledInversion`
    inverted: bool,
    /// Pegel, den der Pin gerade hat
    level: bool,
    /// Letzter Wechsel im Koppelbetrieb. C: `ledBlinkMs` in `rxSpiLedBlink`
    bind_ms: u32,
    /// Letzter Wechsel bei Paketverlust. C: `rxLossMs` in `rxSpiLedBlinkRxLoss`
    loss_ms: u32,
}

impl Led {
    /// Ausgeschaltet. C: src/main/rx/rx_spi_common.c:42 (`rxSpiCommonIOInit` mit `rxSpiLedOff`)
    pub fn new(inverted: bool) -> Self {
        Self {
            inverted,
            // Aus bedeutet: Pin auf `inverted` (bei Inversion high, sonst low).
            level: inverted,
            bind_ms: 0,
            loss_ms: 0,
        }
    }

    /// Pegel für den Pin.
    pub fn level(&self) -> bool {
        self.level
    }

    /// Einschalten. C: src/main/rx/rx_spi_common.c:64 (`rxSpiLedOn`)
    fn on(&mut self) {
        self.level = !self.inverted;
    }

    /// Kippen. C: src/main/rx/rx_spi_common.c:78 (`rxSpiLedToggle`, ohne Inversion)
    fn toggle(&mut self) {
        self.level = !self.level;
    }

    /// C: src/main/rx/rx_spi_common.c:114 (`rxSpiLedBlinkBind` mit `rxSpiLedBlink`)
    ///
    /// Der Vergleich `(alt + abstand) > jetzt` läuft in C über; `wrapping_add`
    /// hält das Verhalten gleich.
    pub fn blink_bind(&mut self, now_ms: u32) {
        if self.bind_ms.wrapping_add(INTERVAL_RX_BIND_MS) > now_ms {
            return;
        }
        self.bind_ms = now_ms;
        self.toggle();
    }

    /// C: src/main/rx/rx_spi_common.c:97 (`rxSpiLedBlinkRxLoss`)
    ///
    /// Mit Paket leuchtet sie dauernd und die Zeit wird jedes Mal neu gesetzt.
    pub fn blink_loss(&mut self, now_ms: u32, packet: bool) {
        if packet {
            self.on();
        } else {
            if self.loss_ms.wrapping_add(INTERVAL_RX_LOSS_MS) > now_ms {
                return;
            }
            self.toggle();
        }
        self.loss_ms = now_ms;
    }
}

/// Knopf am Pin, gedrückt ist 0. C: `lastBindPinStatus`
pub struct Button {
    /// Letzter gelesener Pegel. C: `lastBindPinStatus`
    last: bool,
}

impl Button {
    /// C: src/main/rx/rx_spi_common.c:42 (`rxSpiCommonIOInit`, liest den Pin)
    pub fn new(high: bool) -> Self {
        Self { last: high }
    }

    /// `true`: eben gedrückt (fallende Flanke).
    ///
    /// C: src/main/rx/rx_spi_common.c:124 (`rxSpiCheckBindRequested`, der Teil mit dem Pin)
    pub fn pressed(&mut self, high: bool) -> bool {
        let pressed = self.last && !high;
        self.last = high;
        pressed
    }
}

/// Empfänger mit Knopf und Leuchte; beide fehlen auf vielen Boards.
/// Fehlt der Knopf, koppelt nur `Link::bind` (CLI und MSP).
pub struct Front {
    pub button: Option<Button>,
    pub led: Option<Led>,
}

impl Front {
    /// Ein Durchgang der Hauptschleife. `button`: Pegel am Knopf.
    ///
    /// C: src/main/rx/expresslrs.c:1244 (`expressLrsDataReceived` mit
    /// `rxSpiCheckBindRequested` und der Leuchte in src/main/rx/expresslrs.c:1286)
    pub fn poll<H: Hardware>(&mut self, link: &mut Link<H>, ready: bool, button: bool) -> Poll {
        if let Some(b) = &mut self.button {
            if b.pressed(button) {
                link.bind();
            }
        }
        let result = link.poll(ready);
        if let Some(led) = &mut self.led {
            let now = link.hw.millis();
            if link.binding {
                led.blink_bind(now);
            } else {
                led.blink_loss(now, result.packet);
            }
        }
        result
    }
}
