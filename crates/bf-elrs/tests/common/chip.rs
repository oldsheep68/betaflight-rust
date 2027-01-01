// SPDX-License-Identifier: GPL-3.0-or-later
//! Funkbaustein für den Vergleich mit C. Beide Seiten bekommen dieselben Flanken und Pakete; `tests/common/mod.rs`
//! wird dafür nicht gebraucht.
#![allow(dead_code)]

pub use bf_elrs::*;
pub use bf_oracle_fc::elrs::{CElrs, Chip, Event, Settings, BUSY, DIO};

/// Pins, Uhr und SPI mit eigenem simuliertem Baustein
#[derive(Default)]
pub struct SimBus {
    pub us: u32,
    pub busy: bool,
    pub dio: bool,
    pub chip: Chip,
    /// Zuletzt verlangter Pegel am Reset-Pin
    pub reset: Option<bool>,
    pub events: Vec<Event>,
    /// Interrupt von BUSY eingeschaltet
    pub watching: bool,
    /// Laufende Übertragung
    pub running: Option<Vec<u8>>,
}

impl Bus for SimBus {
    fn micros(&self) -> u32 {
        self.us
    }
    fn millis(&self) -> u32 {
        self.us / 1000
    }
    fn delay_ms(&mut self, ms: u32) {
        self.us += ms * 1000;
        self.events.push(Event::Delay(ms));
    }
    fn timer_setup(&mut self, reload: u16) {
        self.events.push(Event::TimerSetup(reload));
    }
    fn timer_reload(&mut self, reload: u16) {
        self.events.push(Event::TimerPeriod(reload));
    }
    fn timer_start(&mut self, reload: u16) {
        self.events.push(Event::TimerStart(reload));
    }
    fn timer_stop(&mut self) {
        self.events.push(Event::TimerStop);
    }
    fn reset(&mut self, level: Option<bool>) {
        self.reset = level;
        if let Some(v) = level {
            self.events.push(Event::Pin(1, v));
        }
    }
    fn busy(&self) -> bool {
        self.busy
    }
    fn watch_busy(&mut self, on: bool) {
        self.watching = on;
    }
    fn listen(&mut self) -> bool {
        self.events.push(Event::Listen);
        self.dio
    }
    fn transfer(&mut self, data: &mut [u8]) {
        self.events.push(Event::Transfer(data.to_vec()));
        self.chip.transfer(data);
    }
    fn start(&mut self, data: &[u8]) {
        assert!(self.running.is_none(), "SPI ist noch belegt");
        self.events.push(Event::Start(data.to_vec()));
        self.running = Some(data.to_vec());
    }
}

impl SimBus {
    /// Beendet die laufende Übertragung und liefert die Antwort.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut data = self.running.take().expect("nichts läuft");
        self.chip.transfer(&mut data);
        data
    }
}

/// Ereignisse in C ohne das, was in Rust anderswo steht. Beim Lesen von Registern sendet C ein zufälliges Byte vom
/// Stack, hier steht dafür 0.
pub fn c_events(c: &CElrs) -> Vec<Event> {
    let hide = |e: &Event| {
        matches!(
            e,
            Event::Tick
                | Event::Tock
                | Event::Quality { .. }
                | Event::Save
                | Event::Msp(_)
                | Event::ResetDriven(_)
        )
    };
    let mut events = c.take_log().events;
    events.retain(|e| !hide(e));
    for e in &mut events {
        if let Event::Transfer(t) = e {
            if t[0] == 0x19 {
                t[4..].fill(0);
            }
        }
    }
    events
}
