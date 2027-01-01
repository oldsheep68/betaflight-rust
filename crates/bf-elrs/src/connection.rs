// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c,
// src/main/drivers/rx/expresslrs_driver.c
//! Suche, Verbindung und Verlust: der Teil in der Hauptschleife. Startet den
//! Empfang, durchsucht die Betriebsarten, stellt die Verbindung fest und
//! verliert sie, und meldet Messwerte.

use bf_common::filter::SimpleLowpass;
use bf_common::maths::scale_range;

use crate::base::{self, RATES};
use crate::{Connection, Hardware, Link, Poll, Report, Setup, TimerLock, Version, FREQUENCIES};

/// C: `ELRS_MODE_CYCLE_MULTIPLIER_SLOW`
const CYCLE_SLOW: u8 = 10;
/// C: `ELRS_CONFIG_CHECK_MS`
const CONFIG_CHECK_MS: u32 = 200;
/// C: `ELRS_LINK_STATS_CHECK_MS`
const LINK_STATS_CHECK_MS: u32 = 100;
/// C: `ELRS_CONSIDER_CONNECTION_GOOD_MS`
const CONSIDER_GOOD_MS: u32 = 1000;
/// C: `ELRS_RATE_MAX_24` (domainIsTeam24 ist beim SX1280 immer wahr)
const RATE_MAX: u8 = 6;
/// C: `TIMER_INTERVAL_US_DEFAULT`
const TIMER_INTERVAL_DEFAULT: u16 = 20_000;
/// C: `ELRS_OTA_VERSION_ID` bei Version 3
const OTA_VERSION_V3: u16 = 3;
/// C: `ELRS_OTA_VERSION_ID` bei Version 4
const OTA_VERSION_V4: u16 = 4;
/// C: `BindingUID`
const BINDING_UID: [u8; 6] = [0, 1, 2, 3, 4, 5];
/// C: `CE2400` in `elrsFreqDomain_e`
const DOMAIN_CE2400: u8 = 1;

impl<H: Hardware> Link<H> {
    /// Einmal nach dem Start des Bausteins.
    ///
    /// C: src/main/rx/expresslrs.c:1049 (`expressLrsSpiInit` ab dem Kopplungszustand)
    pub fn init(&mut self) {
        if self.cfg.UID.iter().any(|&b| b != 0) {
            self.binding = false;
            self.uid = self.cfg.UID;
        } else {
            self.binding = true;
            self.uid = BINDING_UID;
        }
        self.update_crc_init();
        self.phase.reset();
        // Timer mit dem voreingestellten Abstand einrichten, dann anhalten.
        let reload = self.timer.set_interval(TIMER_INTERVAL_DEFAULT);
        self.hw.timer_setup(reload);
        self.timer.stop();
        self.hw.timer_stop();
        self.crc = crate::Crc::new();
        self.initialize_receiver();
    }

    /// C: src/main/rx/expresslrs.c:691 (`OtaUpdateCrcInitFromUid`)
    pub fn update_crc_init(&mut self) {
        if self.binding {
            // Binding mode uses 0 for ELRS V3 or the version for ELRS V4
            self.crc_init = match self.version {
                Version::V3 => 0,
                Version::V4 => OTA_VERSION_V4,
            };
        } else {
            let mut init = (u16::from(self.uid[4]) << 8) | u16::from(self.uid[5]);
            // The version is XORed to the low byte for ELRS V3 or the high byte for ELRS V4
            init ^= match self.version {
                Version::V3 => OTA_VERSION_V3,
                Version::V4 => OTA_VERSION_V4 << 8,
            };
            self.crc_init = init;
        }
    }

    /// Hauptschleife, mindestens alle 10 ms. `ready`: Das System ist hochgefahren
    /// (C: `SYSTEM_STATE_READY`).
    ///
    /// C: src/main/rx/expresslrs.c:1244 (`expressLrsDataReceived`)
    pub fn poll(&mut self, ready: bool) -> Poll {
        let mut result = Poll::default();

        if !self.started && ready {
            self.started = true;
            self.hw.receive(); // delay receiving after initialization to ensure a clean connect
        }

        if self.reinit {
            self.initialize_receiver();
            self.reinit = false;
        }

        if self.bind_requested {
            self.bind_requested = false;
            self.enter_binding_mode();
        }

        let now = self.hw.millis();
        let mut report = self.handle_connection_state_update(now);
        self.handle_config_update(now, &mut result);
        // Entsteht in einem Durchgang zweimal ein Satz, zählt der letzte.
        if let Some(r) = self.handle_link_stats_update(now) {
            report = Some(r);
        }
        result.report = report;

        result.packet = self.received;
        self.received = false;

        result
    }

    /// Beim nächsten `poll` koppeln. C: `rxSpiBind`
    pub fn bind(&mut self) {
        self.bind_requested = true;
    }

    /// C: src/main/rx/expresslrs.c:1296 (`expressLrsStop`)
    pub fn stop(&mut self) {
        if self.started {
            self.lost_connection();
        }
    }

    /// Betriebsart für die Anzeige. C: Argument von `rxSetRfMode`
    pub fn mode(&self) -> u8 {
        let rate = RATES.get(self.rate).unwrap_or(&RATES[0]);
        match self.version {
            Version::V3 => rate.v3,
            Version::V4 => rate.v4,
        }
    }

    /// C: src/main/rx/expresslrs.c:653 (`initializeReceiver`)
    fn initialize_receiver(&mut self) {
        self.hopper
            .generate(self.version, base::seed(&self.uid, self.version));
        self.quality.reset();
        self.nonce = 0;
        self.config_changed = false;
        self.rssi = 0;
        self.rssi_filtered = 0;
        self.rsnr_filtered = 0;
        self.snr = 0;
        self.uplink_lq = 0;
        self.hybrid = false;
        // Werte über 5 kommen von rate-Einstellungen für andere Bänder (C läse hinter der Tabelle).
        self.rate_index = if self.binding {
            base::BINDING_RATE
        } else {
            self.cfg.rateIndex.min(RATE_MAX - 1)
        };
        self.set_rf_link_rate(self.rate_index);

        self.started = false;
        self.hopped = false;
        self.replied = false;
        self.lock_rate = false;
        self.lock = TimerLock::Disconnected;
        self.connection = Connection::Disconnected;

        let now = self.hw.millis();
        self.cycled_ms = now;
        self.config_checked_ms = now;
        self.stats_ms = now;
        self.got_connection_ms = now;
        self.last_sync_ms = now;
        self.last_valid_ms = now;

        self.cycle_multiplier = CYCLE_SLOW / 2;
    }

    /// C: src/main/rx/expresslrs.c:331 (`setRfLinkRate`)
    ///
    /// Die Frequenzkorrektur (`freqOffset`) ist beim SX1280 immer 0 und entfällt.
    fn set_rf_link_rate(&mut self, index: u8) {
        let index = usize::from(index).min(RATES.len() - 1);
        let Some(rate) = RATES.get(index) else {
            return;
        };
        self.rate = index;
        self.freq = crate::Hopper::initial(self.version);

        // Wait for (11/10) 110% of time it takes to cycle through all freqs in FHSS table (in ms)
        let cycle = (11u32 * FREQUENCIES as u32 * u32::from(rate.hop) * u32::from(rate.interval))
            / (10 * 1000);
        self.cycle_ms = cycle as u16;

        let setup = Setup {
            modulation: rate.modulation,
            freq: self.freq,
            preamble: rate.preamble,
            iq_inverted: self.binding || (self.uid[5] & 0x01 != 0),
            sync_word: base::seed(&self.uid, self.version),
            crc_seed: self.crc_init,
        };
        self.hw.configure(&setup);

        if self.cfg.domain == DOMAIN_CE2400 {
            self.hw.power(10);
        }

        let reload = self.timer.set_interval(rate.interval);
        self.hw.timer_setup(reload);

        // C: `rssiFilterReset`
        self.rssi_filter = SimpleLowpass::new(2, 5);
        self.rsnr_filter = SimpleLowpass::new(2, 5);

        self.next_rate = index as u8; // presumably we just handled this
        self.burst_valid = false;
    }

    /// C: src/main/rx/expresslrs.c:591 (`lostConnection`)
    ///
    /// Die Diagnosezähler (`lostConnectionReason`, `lostConnectionCounter`) entfallen.
    fn lost_connection(&mut self) {
        self.cycle_multiplier = 1;
        self.connection = Connection::Disconnected; // set lost connection
        self.lock = TimerLock::Disconnected;
        self.timer.offset_ticks = 0;
        self.phase.offset_us = 0;
        self.phase.delta_us = 0;
        self.phase.raw_us = 0;
        self.phase.previous_raw_us = 0;
        self.got_connection_ms = 0;
        self.uplink_lq = 0;
        self.quality.reset();
        self.phase.reset();
        self.replied = false;
        self.hopped = false;

        if !self.binding {
            self.timer.stop();
            self.hw.timer_stop();
            self.set_rf_link_rate(self.next_rate); // also sets to initialFreq
            self.hw.receive();
        }
    }

    /// C: src/main/rx/expresslrs.c:635 (`gotConnection`)
    fn got_connection(&mut self, now: u32) {
        if self.connection == Connection::Connected {
            return; // Already connected
        }

        self.lock_rate = true; // currently works as if LOCK_ON_FIRST_CONNECTION was enabled
        self.connection = Connection::Connected; // we got a packet, therefore no lost connection
        self.lock = TimerLock::Tentative;
        self.got_connection_ms = now;

        if self.cfg.rateIndex != self.next_rate {
            self.cfg.rateIndex = self.next_rate;
            self.config_changed = true;
        }
    }

    /// C: src/main/rx/expresslrs.c:1220 (`enterBindingMode`)
    fn enter_binding_mode(&mut self) {
        // Set UID to special binding values
        self.uid = BINDING_UID;
        self.binding = true;
        self.nonce = 0;
        self.update_crc_init();

        self.set_rf_link_rate(base::BINDING_RATE);
        self.hw.receive();
    }

    /// C: src/main/rx/expresslrs.c:305 (`minLqForChaos`)
    ///
    /// Determine the most number of CRC-passing packets we could receive on
    /// a single channel out of 100 packets that fill the LQcalc span.
    /// The LQ must be GREATER THAN this value, not >=.
    fn min_lq_for_chaos(&self) -> u8 {
        let numfhss = FREQUENCIES as u32;
        let hop = RATES.get(self.rate).map_or(1, |r| u32::from(r.hop));
        (hop * ((hop * numfhss + 99) / (hop * numfhss))) as u8
    }

    /// C: src/main/rx/expresslrs.c:955 (`cycleRfMode`)
    fn cycle_rf_mode(&mut self, now: u32) {
        if self.connection == Connection::Connected || self.binding {
            return;
        }
        // Actually cycle the RF mode if not LOCK_ON_FIRST_CONNECTION
        if !self.lock_rate
            && now.wrapping_sub(self.cycled_ms)
                > u32::from(self.cycle_ms) * u32::from(self.cycle_multiplier)
        {
            self.cycled_ms = now;
            self.last_sync_ms = now; // reset this variable
            self.rate_index = (self.rate_index + 1) % RATE_MAX;
            self.set_rf_link_rate(self.rate_index); // switch between rates
            self.stats_ms = now;
            self.quality.reset();
            self.hw.receive();

            // Switch to FAST_SYNC if not already in it (won't be if was just connected)
            self.cycle_multiplier = 1;
        }
    }

    /// C: src/main/rx/expresslrs.c:1093 (`handleConnectionStateUpdate`)
    ///
    /// Liefert den Messwert-Satz der erzwungenen Betriebsartenänderung, falls
    /// einer entsteht; die `…Direct`-Fassungen für "keine Verbindung".
    fn handle_connection_state_update(&mut self, now: u32) -> Option<Report> {
        let mut report = None;

        // Forced change of the RF mode
        if self.connection != Connection::Disconnected && self.rate as u8 != self.next_rate {
            self.lost_connection();
            self.last_sync_ms = now; // reset this variable to stop rf mode switching and add extra time
            self.cycled_ms = now; // reset this variable to stop rf mode switching and add extra time
            report = Some(Report {
                rssi: 0,
                dbm: -130,
                rsnr: -30,
                lq: 0,
                power: None,
            });
        }

        let lock_ms = RATES.get(self.rate).map_or(0, |r| u32::from(r.lock_ms));
        if self.connection == Connection::Tentative && now.wrapping_sub(self.last_sync_ms) > lock_ms
        {
            self.lost_connection();
            self.cycled_ms = now;
            self.last_sync_ms = now;
        }

        self.cycle_rf_mode(now);

        // Note that will updated from ISR and could thus be ahead of the timestamp
        // Determine the time in ms since the last valid packet was received. As this will be
        // received under interrupt control it may be after the timeStampMs value was taken in
        // which case treat as if it arrived at the same time to avoid a timeout
        let delta = now.wrapping_sub(self.last_valid_ms) as i32;
        let last_packet_delta_ms = if delta < 0 { 0 } else { delta };

        let disconnect_ms = RATES
            .get(self.rate)
            .map_or(0, |r| u32::from(r.disconnect_ms));
        if self.connection == Connection::Pending
            || (self.connection == Connection::Connected
                && last_packet_delta_ms as u32 > disconnect_ms)
        {
            self.lost_connection();
        }

        if self.connection == Connection::Tentative
            && self.phase.delta_us.unsigned_abs() <= 10
            && self.phase.offset_us < 100
            && self.quality.value > self.min_lq_for_chaos()
        {
            self.got_connection(now); // detects when we are connected
        }

        if self.lock == TimerLock::Tentative
            && now.wrapping_sub(self.got_connection_ms) > CONSIDER_GOOD_MS
            && self.phase.delta_us.unsigned_abs() <= 5
        {
            self.lock = TimerLock::Locked;
        }

        if self.connection == Connection::Connected
            && self.phase.delta_us.unsigned_abs() > 10
            && self.phase.offset_us >= 100
            && self.quality.value <= self.min_lq_for_chaos()
        {
            self.lost_connection(); // SPI: resync when we're in chaos territory
        }

        report
    }

    /// C: src/main/rx/expresslrs.c:1147 (`handleConfigUpdate`)
    fn handle_config_update(&mut self, now: u32, result: &mut Poll) {
        if now.wrapping_sub(self.config_checked_ms) > CONFIG_CHECK_MS {
            self.config_checked_ms = now;
            if self.config_changed {
                result.save = true; // C: `saveConfigAndNotify`
                self.reinit = true;
                self.config_changed = false;
            }
        }
    }

    /// C: src/main/rx/expresslrs.c:1161 (`handleLinkStatsUpdate`)
    fn handle_link_stats_update(&mut self, now: u32) -> Option<Report> {
        if now.wrapping_sub(self.stats_ms) <= LINK_STATS_CHECK_MS {
            return None;
        }
        self.stats_ms = now;

        if self.connection == Connection::Connected {
            let rate = RATES.get(self.rate).unwrap_or(&RATES[0]);
            let sensitivity = i32::from(rate.sensitivity);
            self.rssi_filtered = self.rssi_filter.update(i32::from(self.rssi)) as i8;
            // `sensitivity <= -50` ist in RATES gesichert, daher ist `clamp` sicher.
            let constrained = i32::from(self.rssi_filtered).clamp(sensitivity, -50);
            let rssi_scaled = scale_range(constrained, sensitivity, -50, 0, 1023) as u16;
            self.rsnr_filtered = self.rsnr_filter.update(i32::from(self.snr) / 4) as i8;
            Some(Report {
                rssi: rssi_scaled,
                dbm: i16::from(self.rssi_filtered),
                rsnr: i16::from(self.rsnr_filtered),
                lq: u16::from(self.uplink_lq),
                power: Some(base::tx_power_mw(self.tx_power)),
            })
        } else {
            Some(Report {
                rssi: 0,
                dbm: -130,
                rsnr: -30,
                lq: 0,
                power: None,
            })
        }
    }
}
