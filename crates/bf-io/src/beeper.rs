// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/beeper.c

//! Tonfolgen des Piepers, Vorrang der Meldungen und das Rufsignal über die Motoren.
//!
//! Der Aufrufer besitzt den [`Beeper`] und füttert ihn mit dem Flugzustand ([`FlightData`]),
//! der Konfiguration und der Lage der übrigen Firmware ([`BeeperState`]). Was ein Durchgang
//! auslöst, steht in [`BeeperOutput`]. Die Ausgabe am Pin, der PWM-Ton, die Warnleuchte und
//! der DShot-Befehl selbst sind nicht Teil dieses Moduls.

use bf_config::gen_pg::BeeperConfig;
use bf_config::gen_tables::BEEPER_TABLE;
use bf_config::validate_rx::FEATURE_GPS;

use crate::data::{mode_box, state_flag, FlightData};

/// C: src/main/io/beeper.h:29 (`DSHOT_BEACON_GUARD_DELAY_US`)
const DSHOT_BEACON_GUARD_DELAY_US: u32 = 1_200_000;
/// C: src/main/io/beeper.h:30 (`DSHOT_BEACON_MODE_INTERVAL_US`)
const DSHOT_BEACON_MODE_INTERVAL_US: u32 = 450_000;
/// C: src/main/io/beeper.h:31 (`BEACON_MAX_AGE_US`)
const BEACON_MAX_AGE_US: u32 = 60_000_000;

/// C: src/main/io/beeper.c:84 (`MAX_MULTI_BEEPS`)
const MAX_MULTI_BEEPS: usize = 32;
/// C: src/main/io/beeper.c:86 (`BEEPER_COMMAND_REPEAT`)
const BEEPER_COMMAND_REPEAT: u8 = 0xFE;
/// C: src/main/io/beeper.c:87 (`BEEPER_COMMAND_STOP`)
const BEEPER_COMMAND_STOP: u8 = 0xFF;

/// C: src/main/io/beeper.h:38 (`BEEPER_SILENCE`)
const BEEPER_SILENCE: u8 = 0;
/// C: src/main/io/beeper.h:40 (`BEEPER_RX_LOST`)
const BEEPER_RX_LOST: u8 = 2;
/// C: src/main/io/beeper.h:44 (`BEEPER_ARMING`)
const BEEPER_ARMING: u8 = 5;
/// C: src/main/io/beeper.h:45 (`BEEPER_ARMING_GPS_FIX`)
const BEEPER_ARMING_GPS_FIX: u8 = 6;
/// C: src/main/io/beeper.h:48 (`BEEPER_GPS_STATUS`)
const BEEPER_GPS_STATUS: u8 = 9;
/// C: src/main/io/beeper.h:49 (`BEEPER_RX_SET`)
const BEEPER_RX_SET: u8 = 10;
/// C: src/main/io/beeper.h:53 (`BEEPER_MULTI_BEEPS`)
const BEEPER_MULTI_BEEPS: u8 = 14;
/// C: src/main/io/beeper.h:57 (`BEEPER_USB`)
const BEEPER_USB: u8 = 18;
/// C: src/main/io/beeper.h:62 (`BEEPER_ARMING_GPS_NO_FIX`)
const BEEPER_ARMING_GPS_NO_FIX: u8 = 23;

/// C: src/main/io/gps.h:39 (`GPS_MIN_SAT_COUNT`)
const GPS_MIN_SAT_COUNT: u8 = 4;
/// C: src/main/sensors/battery.h:106 (`BATTERY_NOT_PRESENT`)
pub const BATTERY_NOT_PRESENT: u8 = 3;

/// C: src/main/io/beeper.h:100 (`BEEPER_ARMING_MODES`)
const BEEPER_ARMING_MODES: u32 = beeper_flag(BEEPER_ARMING)
    | beeper_flag(BEEPER_ARMING_GPS_FIX)
    | beeper_flag(BEEPER_ARMING_GPS_NO_FIX);

/// C: src/main/io/beeper.h:26 (`BEEPER_GET_FLAG`)
const fn beeper_flag(mode: u8) -> u32 {
    // `mode` ist an allen Aufrufstellen >= 1; 0 wäre in C undefiniert.
    match 1u32.checked_shl(mode.wrapping_sub(1) as u32) {
        Some(v) => v,
        None => 0,
    }
}

/// Lage der übrigen Firmware, die nicht in `FlightData` steht
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeeperState {
    pub usb_active: bool,          // C: usbCableIsActive
    pub configurator_active: bool, // C: mspSerialIsConfiguratorActive
    pub motors_running: bool,      // C: areMotorsRunning
    pub failsafe_monitoring: bool, // C: failsafeIsMonitoring
    pub failsafe_receiving: bool,  // C: failsafeIsReceivingRxData
    pub trying_to_arm: bool,       // C: isTryingToArm
    pub last_disarm_us: u32,       // C: getLastDisarmTimeUs
}

/// Was ein Durchgang auslöst
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeeperOutput {
    pub dshot_beacon: bool, // C: dshotCommandWrite(ALL_MOTORS, …, dshotBeaconTone, …)
    pub visual_beep: bool,  // C: osdSetVisualBeeperState(true)
}

/// C: src/main/io/beeper.c:382 (`beeperState_e`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // Namen wie in C
enum BeepState {
    BeepOnFirst,
    BeepOn,
    BeepOff,
    BeepDone,
    BeepError,
}

/// Zustand des Piepers. C: die `static`-Variablen in src/main/io/beeper.c
#[derive(Clone, Copy, Debug)]
pub struct Beeper {
    /// C: `currentBeeperEntry`, als Index in [`BEEPER_TABLE`]
    current: Option<usize>,
    /// C: `beeperPos`
    pos: usize,
    /// C: `beeperNextToggleTime` (0 heisst „sofort")
    next_toggle_us: u32,
    /// C: `armingBeepTimeMicros`
    arming_beep_us: u32,
    /// C: `beeperIsOn`
    is_on: bool,
    /// Zuletzt `warningLedEnable` (true) oder `warningLedDisable` (false). C: `warningLedState`
    warning_led: bool,
    /// C: `visualWasOn` in `beeperUpdate`
    visual_was_on: bool,
    /// C: `lastDshotBeaconCommandTimeUs`
    last_dshot_beacon_us: u32,
    /// C: `beep_multiBeeps[MAX_MULTI_BEEPS * 2 + 1]`
    multi_beeps: [u8; MAX_MULTI_BEEPS * 2 + 1],
}

impl Default for Beeper {
    fn default() -> Self {
        Self::new()
    }
}

impl Beeper {
    pub const fn new() -> Self {
        Self {
            current: None,
            pos: 0,
            next_toggle_us: 0,
            arming_beep_us: 0,
            is_on: false,
            warning_led: false,
            visual_was_on: false,
            last_dshot_beacon_us: 0,
            multi_beeps: [0; MAX_MULTI_BEEPS * 2 + 1],
        }
    }

    /// C: src/main/io/beeper.c:97 (`beeperUsbSuppressed`)
    ///
    /// BEEPER_USB ("ON_USB") silences the beeper on the bench when powered via USB with no
    /// battery present; `usbCableIsActive()` is the literal detection, `mspSerialIsConfiguratorActive()`
    /// covers wireless MSP links. The battery check preserves in-flight beeper behavior
    /// regardless of USB/configurator state.
    fn usb_suppressed(cfg: &BeeperConfig, d: &FlightData, st: &BeeperState) -> bool {
        cfg.beeper_off_flags & beeper_flag(BEEPER_USB) != 0
            && d.battery.state == BATTERY_NOT_PRESENT
            && (st.usb_active || st.configurator_active)
    }

    /// C: src/main/io/beeper.c:255 (`beeperFind`)
    fn find(mode: u8) -> Option<usize> {
        BEEPER_TABLE.iter().position(|e| e.mode == mode)
    }

    /// `mode` wie `beeperMode_e`. C: src/main/io/beeper.c:270 (`beeper`)
    ///
    /// Called to activate/deactivate beeper, using the given "BEEPER_..." value.
    /// This function returns immediately (does not block).
    pub fn play(&mut self, mode: u8, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState) {
        if mode == BEEPER_SILENCE
            || Self::usb_suppressed(cfg, d, st)
            || d.active(mode_box::BEEPER_MUTE)
        {
            self.silence();
            return;
        }
        let Some(idx) = Self::find(mode) else {
            // invalid mode for beeper()
            return;
        };
        let Some(candidate) = BEEPER_TABLE.get(idx) else {
            return;
        };
        // C: `candidate->sequence == NULL`. GPS_STATUS und MULTI_BEEPS zeigen in C auf
        // `beep_multiBeeps` und spielen den Puffer, obwohl ihre Tabellenfolge leer ist.
        if candidate.sequence.is_empty() && mode != BEEPER_GPS_STATUS && mode != BEEPER_MULTI_BEEPS
        {
            return;
        }
        if let Some(current) = self.current.and_then(|i| BEEPER_TABLE.get(i)) {
            if candidate.priority >= current.priority {
                // already got better beeper
                // this will also prevent restarting sequence for identical mode
                return;
            }
        }
        self.current = Some(idx);
        self.pos = 0;
        self.next_toggle_us = 0;
    }

    /// C: src/main/io/beeper.c:295 (`beeperSilence`)
    ///
    /// `BEEP_OFF` und `warningLedRefresh` wirken am Pin und sind nicht Teil dieses Moduls.
    pub fn silence(&mut self) {
        self.is_on = false;
        self.warning_led = false;
        self.current = None;
        self.pos = 0;
        self.next_toggle_us = 0;
    }

    /// Helper function, add count beeps starting at pos to beep_multiBeeps.
    /// `off` is used as interval between beeps; if `off_last` is nonzero, it is used after
    /// the sequence; if `off_last` is zero, no delay is appended after the last beep
    /// (and BEEPER_COMMAND_STOP must follow). Returns new pos.
    /// Will always keep enough space for stop-/repeat command.
    /// C: src/main/io/beeper.c:314 (`beep_multiBeepsAdd`)
    fn multi_beeps_add(
        &mut self,
        mut pos: usize,
        mut count: i32,
        on: u8,
        off: u8,
        off_last: u8,
    ) -> usize {
        while pos < MAX_MULTI_BEEPS * 2 - 1 && count > 0 {
            // make sure both entries fit
            if let Some(slot) = self.multi_beeps.get_mut(pos) {
                *slot = on;
            }
            pos += 1;
            if count > 1 || off_last != 0 {
                let gap = if count > 1 { off } else { off_last };
                if let Some(slot) = self.multi_beeps.get_mut(pos) {
                    *slot = gap;
                }
                pos += 1;
            }
            count -= 1;
        }
        pos
    }

    /// Emits the given number of 20ms beeps (with 200ms spacing).
    /// This function returns immediately (does not block).
    /// C: src/main/io/beeper.c:330 (`beeperConfirmationBeeps`)
    pub fn confirmation(
        &mut self,
        count: u8,
        cfg: &BeeperConfig,
        d: &FlightData,
        st: &BeeperState,
    ) {
        /// C: src/main/io/beeper.c:197 (`BEEPER_CONFIRMATION_BEEP_DURATION`)
        const BEEPER_CONFIRMATION_BEEP_DURATION: u8 = 2;
        /// C: src/main/io/beeper.c:198 (`BEEPER_CONFIRMATION_BEEP_GAP_DURATION`)
        const BEEPER_CONFIRMATION_BEEP_GAP_DURATION: u8 = 20;

        let i = self.multi_beeps_add(
            0,
            i32::from(count),
            BEEPER_CONFIRMATION_BEEP_DURATION,
            BEEPER_CONFIRMATION_BEEP_GAP_DURATION,
            BEEPER_CONFIRMATION_BEEP_GAP_DURATION,
        );
        if let Some(slot) = self.multi_beeps.get_mut(i) {
            *slot = BEEPER_COMMAND_STOP;
        }
        self.play(BEEPER_MULTI_BEEPS, cfg, d, st);
    }

    /// C: src/main/io/beeper.c:340 (`beeperWarningBeeps`)
    pub fn warning(&mut self, count: u8, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState) {
        // C: src/main/drivers/system.h:55-59
        const WARNING_FLASH_DURATION_MS: u16 = 50;
        const WARNING_FLASH_COUNT: u8 = 5;
        const WARNING_PAUSE_DURATION_MS: u16 = 500;
        const WARNING_CODE_DURATION_LONG_MS: u16 = 250;
        const WARNING_CODE_DURATION_SHORT_MS: u16 = 50;
        /// C: src/main/io/beeper.c:200 (`BEEPER_WARNING_LONG_BEEP_MULTIPLIER`)
        const BEEPER_WARNING_LONG_BEEP_MULTIPLIER: u8 = 5;

        let long_beep_count = count / BEEPER_WARNING_LONG_BEEP_MULTIPLIER;
        let short_beep_count = count % BEEPER_WARNING_LONG_BEEP_MULTIPLIER;

        let mut i = self.multi_beeps_add(
            0,
            i32::from(WARNING_FLASH_COUNT - 1),
            (WARNING_FLASH_DURATION_MS / 10) as u8,
            (WARNING_FLASH_DURATION_MS / 10) as u8,
            (WARNING_PAUSE_DURATION_MS / 10) as u8,
        );
        i = self.multi_beeps_add(
            i,
            i32::from(long_beep_count),
            (WARNING_CODE_DURATION_LONG_MS / 10) as u8,
            (WARNING_CODE_DURATION_LONG_MS / 10) as u8,
            (WARNING_PAUSE_DURATION_MS / 10) as u8,
        );
        i = self.multi_beeps_add(
            i,
            i32::from(short_beep_count),
            (WARNING_CODE_DURATION_SHORT_MS / 10) as u8,
            (WARNING_CODE_DURATION_LONG_MS / 10) as u8,
            0,
        );
        if let Some(slot) = self.multi_beeps.get_mut(i) {
            *slot = BEEPER_COMMAND_STOP;
        }
        self.play(BEEPER_MULTI_BEEPS, cfg, d, st);
    }

    /// C: src/main/io/beeper.c:362 (`beeperGpsStatus`)
    fn gps_status(&mut self, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState) {
        if cfg.beeper_off_flags & beeper_flag(BEEPER_GPS_STATUS) != 0 {
            return;
        }
        // if GPS 3D fix and at least the minimum number available, then beep out number of satellites
        if d.state(state_flag::GPS_FIX) && d.gps.num_sat > GPS_MIN_SAT_COUNT {
            let i = self.multi_beeps_add(0, i32::from(d.gps.num_sat), 5, 10, 50);
            if let Some(slot) = self.multi_beeps.get_mut(i) {
                *slot = BEEPER_COMMAND_STOP;
            }
            self.play(BEEPER_MULTI_BEEPS, cfg, d, st);
        }
    }

    /// Byte der laufenden Tonfolge an Position `pos`. GPS_STATUS und MULTI_BEEPS spielen in C
    /// `beep_multiBeeps`, alle anderen die Folge aus [`BEEPER_TABLE`].
    /// `None` hinter dem Ende: C liest dort weiter, die Aufgabe verbietet das (gilt wie `BeepError`).
    /// C: `currentBeeperEntry->sequence[beeperPos]`
    fn sequence_byte(&self, pos: usize) -> Option<u8> {
        let idx = self.current?;
        let entry = BEEPER_TABLE.get(idx)?;
        if entry.mode == BEEPER_GPS_STATUS || entry.mode == BEEPER_MULTI_BEEPS {
            self.multi_beeps.get(pos).copied()
        } else {
            entry.sequence.get(pos).copied()
        }
    }

    /// Calculates array position when next to change beeper state is due.
    /// C: src/main/io/beeper.c:390 (`beeperSequenceAdvance`)
    fn advance(&mut self, now_us: u32) -> BeepState {
        let orig_pos = self.pos;
        let mut was_repeat = false;
        loop {
            // evaluate commands until return statement
            let Some(byte) = self.sequence_byte(self.pos) else {
                // Hinter dem Ende der Folge lesen verbietet die Aufgabe: wie BeepError.
                return BeepState::BeepError;
            };
            match byte {
                BEEPER_COMMAND_REPEAT => {
                    if was_repeat {
                        // prevent infinite loop on badly formed beep sequence
                        return BeepState::BeepError;
                    }
                    was_repeat = true;
                    self.pos = 0;
                }
                BEEPER_COMMAND_STOP => return BeepState::BeepDone,
                0 => self.pos += 1, // skip 0 in data
                duration => {
                    // Otherwise advance the sequence and calculate next toggle time
                    self.next_toggle_us = now_us.wrapping_add(1000 * 10 * u32::from(duration));
                    self.pos += 1;
                    // on/off is strictly index-based
                    return if self.pos % 2 == 1 {
                        if orig_pos != 0 {
                            BeepState::BeepOn
                        } else {
                            BeepState::BeepOnFirst
                        }
                    } else {
                        BeepState::BeepOff
                    };
                }
            }
        }
    }

    /// Beeper handler function to be called periodically in loop. Updates beeper
    /// state via time schedule. C: src/main/io/beeper.c:425 (`beeperUpdate`)
    pub fn update(
        &mut self,
        now_us: u32,
        cfg: &BeeperConfig,
        d: &FlightData,
        st: &BeeperState,
    ) -> BeeperOutput {
        let mut out = BeeperOutput::default();

        // If beeper option from AUX switch has been selected
        if d.active(mode_box::BEEPER_ON) {
            self.play(BEEPER_RX_SET, cfg, d, st);
        } else if d.feature(FEATURE_GPS) && d.active(mode_box::BEEP_GPS_COUNT) {
            // Note: this may overwrite current beep_multiBeeps sequence
            self.gps_status(cfg, d, st);
        }

        // Drive ESC beacons when requested:
        //  - RX link lost while configurator is not active (field retrieval), or
        //  - RX_SET via AUX with an active RX link (user-triggered beacon)
        // C: src/main/io/beeper.c:441-481 (USE_DSHOT)
        let mut dshot_beacon_requested = false;
        if !st.motors_running {
            // Taken from the failsafe state, not from currentBeeperEntry: keying the beacon off
            // the piezo sequence meant anything silencing the beeper also silenced the
            // lost-model finder. RX_LOST is silenced whenever a configurator is attached,
            // regardless of the BEEPER_USB flag.
            if st.failsafe_monitoring
                && !st.failsafe_receiving
                && !st.configurator_active
                && cfg.dshotBeaconOffFlags & beeper_flag(BEEPER_RX_LOST) == 0
            {
                dshot_beacon_requested = true;
            }

            // Allow user-triggered beacon via AUX switch while the RX link is healthy.
            // Unlike RX_LOST above, this is a deliberate user action, so it is only suppressed
            // when the user opted in via the BEEPER_USB flag (through beeperUsbSuppressed()).
            if d.active(mode_box::BEEPER_ON)
                && st.failsafe_receiving
                && cfg.dshotBeaconOffFlags & beeper_flag(BEEPER_RX_SET) == 0
                && !Self::usb_suppressed(cfg, d, st)
            {
                dshot_beacon_requested = true;
            }
        }

        if dshot_beacon_requested
            && (now_us.wrapping_sub(st.last_disarm_us) as i32) > DSHOT_BEACON_GUARD_DELAY_US as i32
            && !st.trying_to_arm
            && (now_us.wrapping_sub(self.last_dshot_beacon_us) as i32)
                > DSHOT_BEACON_MODE_INTERVAL_US as i32
        {
            // at least 450ms between DShot beacons to allow time for the sound to fully complete
            // the DShot Beacon tone duration is determined by the ESC, and should not exceed 250ms
            self.last_dshot_beacon_us = now_us;
            out.dshot_beacon = true;
        }

        // Clamp the beacon timestamp to prevent 35-minute overflow
        // Handle both never-sent (zero) and stale timestamps
        let age = now_us.wrapping_sub(self.last_dshot_beacon_us) as i32;
        if age < 0 || age > BEACON_MAX_AGE_US as i32 {
            self.last_dshot_beacon_us = now_us.wrapping_sub(BEACON_MAX_AGE_US);
        }

        // Note: DShot beacon handling above must run even if no beeper sequence is active.
        // Beeper routine doesn't need to update if there aren't any sounds ongoing
        let Some(idx) = self.current else {
            return out;
        };

        if self.next_toggle_us != 0 && (self.next_toggle_us.wrapping_sub(now_us) as i32) > 0 {
            return out;
        }

        // Der Eintrag bleibt während des Durchgangs unverändert (C: currentBeeperEntry).
        let mode = BEEPER_TABLE.get(idx).map(|e| e.mode);

        let state = self.advance(now_us);
        let mut visual_beep = false;
        match state {
            BeepState::BeepOnFirst | BeepState::BeepOn => {
                if state == BeepState::BeepOnFirst {
                    // if this is arming beep then mark time (for blackbox)
                    // note that ARM sequence must start with beep
                    if let Some(m) = mode {
                        if beeper_flag(m) & BEEPER_ARMING_MODES != 0 {
                            // C: micros(); der Aufrufer stellt die Uhr vor dem Durchgang auf now_us
                            self.arming_beep_us = now_us;
                        }
                    }
                }
                // case BeepOn (BeepOnFirst fällt in C hierher durch)
                if let Some(m) = mode {
                    if cfg.beeper_off_flags & beeper_flag(m) == 0
                        && !Self::usb_suppressed(cfg, d, st)
                    {
                        // BEEP_ON wirkt am Pin und ist nicht Teil dieses Moduls.
                        self.is_on = true;
                        visual_beep = true;
                    }
                }
                // warningLedEnable; warningLedRefresh wirkt am Pin.
                self.warning_led = true;
            }
            BeepState::BeepOff => {
                // BEEP_OFF wirkt am Pin.
                self.is_on = false;
                self.warning_led = false;
            }
            BeepState::BeepDone | BeepState::BeepError => self.silence(),
        }

        // C: src/main/io/beeper.c:537-542 (USE_OSD). Der Vergleichswert ändert sich nur in
        // Durchgängen, die bis hierher laufen.
        out.visual_beep = visual_beep && !self.visual_was_on;
        self.visual_was_on = visual_beep;
        out
    }

    /// C: src/main/io/beeper.c:602 (`isBeeperOn`) bzw. `beeperIsOn`
    pub fn is_on(&self) -> bool {
        self.is_on
    }

    /// Zuletzt `warningLedEnable` (true) oder `warningLedDisable` (false). C: `warningLedState`
    pub fn warning_led(&self) -> bool {
        self.warning_led
    }

    /// C: src/main/io/beeper.c:552 (`getArmingBeepTimeMicros`)
    pub fn arming_beep_us(&self) -> u32 {
        self.arming_beep_us
    }
}
