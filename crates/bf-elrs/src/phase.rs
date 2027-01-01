// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c,
// src/main/drivers/rx/expresslrs_driver.c
//! Timer und Phasenlage: Der Timer überläuft zweimal je Paketabstand und folgt mit der
//! bleibenden Korrektur `offset_ticks` und der einmaligen `shift_us` dem Takt des Senders.

use bf_common::filter::SimpleLowpass;

use crate::base::RATES;
use crate::{Connection, Edge, Hardware, Link, Phase, Timer, TimerLock};

impl Timer {
    /// Neuer Paketabstand; Rückgabe ist der Nachladewert für `Hardware::timer_setup`.
    ///
    /// C: src/main/drivers/rx/expresslrs_driver.c:99 (`expressLrsUpdateTimerInterval`)
    pub fn set_interval(&mut self, us: u16) -> u16 {
        self.interval_us = i32::from(us);
        (self.interval_us / 2).wrapping_sub(1) as u16
    }

    /// Ein Überlauf: welche Flanke es war und der Nachladewert der nun laufenden Hälfte.
    /// Bei `Tock` steckte `shift_us` im Nachladewert und ist danach 0, bei `Tick` bleibt er stehen.
    ///
    /// C: src/main/drivers/rx/expresslrs_driver.c:128 (`expressLrsOnTimerUpdate`)
    pub fn advance(&mut self) -> (Edge, u16) {
        let half = self.interval_us / 2;
        match self.next {
            Edge::Tick => {
                let reload = half.wrapping_add(self.offset_ticks).wrapping_sub(1) as u16;
                self.next = Edge::Tock;
                (Edge::Tick, reload)
            }
            Edge::Tock => {
                let reload = half
                    .wrapping_add(self.shift_us)
                    .wrapping_add(self.offset_ticks)
                    .wrapping_sub(1) as u16;
                self.shift_us = 0;
                self.next = Edge::Tick;
                (Edge::Tock, reload)
            }
        }
    }

    /// Nachladewert beim Start, erste Flanke `Tock`; ohne `- 1` wie in C.
    ///
    /// C: src/main/drivers/rx/expresslrs_driver.c:170 (`expressLrsTimerResume`)
    pub fn start(&mut self) -> u16 {
        self.next = Edge::Tock;
        self.running = true;
        (self.interval_us / 2) as u16
    }

    /// C: src/main/drivers/rx/expresslrs_driver.c:163 (`expressLrsTimerStop`)
    pub fn stop(&mut self) {
        self.running = false;
    }

    /// Einmalige Korrektur, begrenzt auf den halben Abstand. Der Abstand stammt aus
    /// `set_interval` (u16) oder aus dem C-Original und ist nie negativ, daher `clamp`.
    ///
    /// C: src/main/drivers/rx/expresslrs_driver.c:108 (`expressLrsUpdatePhaseShift`)
    pub fn shift(&mut self, us: i32) {
        let max = self.interval_us / 2;
        self.shift_us = us.clamp(-max, max);
    }
}

impl Phase {
    /// Filter und Zeiten zurücksetzen; `raw_us` bis `delta_us` bleiben.
    ///
    /// C: src/main/rx/expresslrs.c:172 (`expressLrsPhaseLockReset`)
    pub fn reset(&mut self) {
        self.filter = SimpleLowpass::new(2, 5);
        self.delta_filter = SimpleLowpass::new(4, 5);
        self.internal = None;
        self.external = None;
    }
}

impl<H: Hardware> Link<H> {
    /// Überlauf des Timers. Zuerst `advance`, dann der Nachladewert, dann die Arbeit der
    /// Flanke; `rxHandleFromTick` und `rxHandleFromTock` führt der Aufrufer anhand der
    /// Rückgabe aus.
    ///
    /// C: src/main/drivers/rx/expresslrs_driver.c:128 (`expressLrsOnTimerUpdate`) mit
    /// src/main/rx/expresslrs.c:526 (`expressLrsOnTimerTickISR`) und
    /// src/main/rx/expresslrs.c:546 (`expressLrsOnTimerTockISR`)
    pub fn on_timer(&mut self) -> Edge {
        let (edge, reload) = self.timer.advance();
        self.hw.timer_reload(reload);
        match edge {
            Edge::Tick => {
                self.update_phase_lock();
                if !self.binding {
                    self.nonce = self.nonce.wrapping_add(1);
                }
                // Merken, bevor `new_period` den Wert um 1 senken kann.
                self.uplink_lq = self.quality.value;
                if !self.replied {
                    self.quality.new_period();
                }
                self.replied = false;
                self.hopped = false;
            }
            Edge::Tock => {
                // C: src/main/rx/expresslrs.c:126 (`phaseLockEprEvent`, EPR_INTERNAL)
                self.phase.internal = Some(self.hw.micros());
            }
        }
        edge
    }

    /// C: src/main/rx/expresslrs.c:490 (`updatePhaseLock`)
    fn update_phase_lock(&mut self) {
        if self.connection != Connection::Disconnected {
            if let (Some(internal), Some(external)) = (self.phase.internal, self.phase.external) {
                let interval = RATES
                    .get(self.rate)
                    .map_or(0, |rate| i32::from(rate.interval));
                let max_offset = interval / 4;
                // C: src/main/rx/expresslrs.c:138 (`phaseLockEprResult`)
                let result = external.wrapping_sub(internal) as i32;
                self.phase.raw_us = result.clamp(-max_offset, max_offset);
                self.phase.offset_us = self.phase.filter.update(self.phase.raw_us);
                self.phase.delta_us = self
                    .phase
                    .delta_filter
                    .update(self.phase.raw_us - self.phase.previous_raw_us);
                self.phase.previous_raw_us = self.phase.raw_us;

                if self.lock == TimerLock::Locked && self.nonce.is_multiple_of(8) {
                    // C: src/main/drivers/rx/expresslrs_driver.c:113 und :118
                    if self.phase.offset_us > 0 {
                        self.timer.offset_ticks += 1;
                    } else if self.phase.offset_us < 0 {
                        self.timer.offset_ticks -= 1;
                    }
                }

                if self.connection != Connection::Connected {
                    self.timer.shift(self.phase.raw_us >> 1);
                } else {
                    self.timer.shift(self.phase.offset_us >> 2);
                }
            }
        }
        // C: src/main/rx/expresslrs.c:147 (`phaseLockEprReset`), immer, auch ohne Verbindung.
        self.phase.internal = None;
        self.phase.external = None;
    }
}
