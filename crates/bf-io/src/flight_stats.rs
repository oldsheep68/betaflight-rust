// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/stats.c, src/main/fc/dispatch.c und src/main/rx/rc_stats.c
//! Flugzähler, Flugzeit, Strecke und Gasstatistik.
//!
//! [`PersistentStats`] zählt die Flüge und lässt sie nach dem Entschärfen
//! speichern: C plant dazu über `dispatchAdd` einen Eintrag 500 ms in die
//! Zukunft, der `writeStats` aufruft. [`ThrottleStats`] wertet das Gas aus,
//! sobald es nach dem Scharfschalten einmal angehoben wurde.
//!
//! Das Schreiben in den Flash (`writeEEPROM`) und der Pieper bleiben beim
//! Aufrufer: [`PersistentStats::poll`] meldet mit [`StatsAction::Save`], dass
//! C jetzt `writeEEPROM` und danach `beeper(BEEPER_DISARMING)` ausführen würde.

use bf_config::gen_pg::StatsConfig;

/// Wartezeit nach dem Entschärfen, bevor die Statistik gespeichert wird.
/// C: `STATS_SAVE_DELAY_US` (src/main/fc/stats.c:47)
const SAVE_DELAY_US: u32 = 500_000;

/// Was [`PersistentStats::poll`] verlangt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsAction {
    None,
    /// `writeEEPROM` und danach `BEEPER_DISARMING`
    Save,
}

/// Flugzähler und Speicherzeitpunkt. C: fc/stats.c mit dem einen Eintrag
/// aus fc/dispatch.c; der Aufrufer besitzt den Zustand.
#[derive(Default)]
pub struct PersistentStats {
    /// C: `arm_millis` (src/main/fc/stats.c:49)
    arm_millis: u32,
    /// C: `arm_distance_cm` (src/main/fc/stats.c:50)
    arm_distance_cm: u32,
    /// C: `saveRequired` (src/main/fc/stats.c:52)
    save_required: bool,
    /// C: `writeStatsEntry.inQue` (src/main/fc/stats.c:55, src/main/fc/dispatch.c:61)
    in_que: bool,
    /// C: `writeStatsEntry.delayedUntil` (src/main/fc/dispatch.c:66)
    due_us: u32,
}

impl PersistentStats {
    /// C: `statsOnArm` (src/main/fc/stats.c:93)
    pub fn on_arm(&mut self, now_ms: u32, distance_cm: u32) {
        self.arm_millis = now_ms;
        self.arm_distance_cm = distance_cm;
    }

    /// C: `statsOnDisarm` (src/main/fc/stats.c:99). `mah_drawn` ist
    /// `getMAhDrawn()` (src/main/sensors/battery.c:649), das C unter
    /// `USE_BATTERY_CONTINUE` in `stats_mah_used` schreibt (src/main/fc/stats.c:115).
    pub fn on_disarm(
        &mut self,
        cfg: &mut StatsConfig,
        now_us: u32,
        now_ms: u32,
        distance_cm: u32,
        mah_drawn: i32,
    ) {
        let min_armed_time_s = cfg.stats_min_armed_time_s;
        if min_armed_time_s >= 0 {
            // C: `(millis() - arm_millis) / 1000`, unsigned
            let dt_s = now_ms.wrapping_sub(self.arm_millis) / 1000;
            // C: `dtS >= (uint8_t)minArmedTimeS`
            if dt_s >= u32::from(min_armed_time_s as u8) {
                cfg.stats_total_flights = cfg.stats_total_flights.wrapping_add(1);
                cfg.stats_total_time_s = cfg.stats_total_time_s.wrapping_add(dt_s);
                // C: `(DISTANCE_FLOWN_CM - arm_distance_cm) / 100`, unsigned
                cfg.stats_total_dist_m = cfg
                    .stats_total_dist_m
                    .wrapping_add(distance_cm.wrapping_sub(self.arm_distance_cm) / 100);
                cfg.stats_mah_used = mah_drawn as u32;
                self.save_required = true;
            }

            if self.save_required {
                // C: `dispatchAdd(&writeStatsEntry, STATS_SAVE_DELAY_US)`
                // (src/main/fc/stats.c:118); ist der Eintrag schon in der
                // Warteschlange, bleibt der alte Zeitpunkt (src/main/fc/dispatch.c:65).
                if !self.in_que {
                    self.in_que = true;
                    self.due_us = now_us.wrapping_add(SAVE_DELAY_US);
                }
            }
        }
    }

    /// In jedem Durchlauf. C: `dispatchProcess` (src/main/fc/dispatch.c:48)
    /// und `writeStats` (src/main/fc/stats.c:68).
    ///
    /// `armed` ist `ARMING_FLAG(ARMED)`, `config_dirty` `isConfigDirty()`,
    /// `gyro` die Werte `gyro.gyroADCf[FD_ROLL..FD_YAW]`.
    pub fn poll(
        &mut self,
        now_us: u32,
        armed: bool,
        config_dirty: bool,
        gyro: &[f32; 3],
        cfg: &StatsConfig,
    ) -> StatsAction {
        // C: `cmp32(currentTimeUs, delayedUntil) < 0` bricht die Schleife ab
        // (src/main/fc/dispatch.c:51, src/main/common/utils.h:128); fällig ab >= 0.
        if !self.in_que || (now_us.wrapping_sub(self.due_us) as i32) < 0 {
            return StatsAction::None;
        }
        // C: dispatchProcess hängt den Eintrag aus, bevor der Handler läuft
        // (src/main/fc/dispatch.c:53-55).
        self.in_que = false;

        if armed {
            // C: Dann geschieht nichts, aber `saveRequired` bleibt stehen.
            return StatsAction::None;
        }

        let mut action = StatsAction::None;
        if !config_dirty {
            let limit = f32::from(cfg.statsSaveMoveLimit);
            let [roll, pitch, yaw] = gyro;
            // C: `fabsf(gyro.gyroADCf[..]) < statsSaveMoveLimit` je Achse
            let gyro_is_still = roll.abs() < limit && pitch.abs() < limit && yaw.abs() < limit;
            if gyro_is_still || cfg.statsSaveMoveLimit == 0 {
                // C: `writeEEPROM(); beeper(BEEPER_DISARMING);`
                action = StatsAction::Save;
            } else {
                // C: `dispatchAdd(&writeStatsEntry, STATS_SAVE_DELAY_US)` plant
                // erneut, ab jetzt wieder 500 ms (src/main/fc/stats.c:85).
                self.in_que = true;
                self.due_us = now_us.wrapping_add(SAVE_DELAY_US);
            }
        }
        // C: `saveRequired = false`, auch wenn die Konfiguration geändert ist
        // und das Speichern damit verfällt (src/main/fc/stats.c:89).
        self.save_required = false;
        action
    }
}

/// Gasstatistik. C: rx/rc_stats.c; der Aufrufer besitzt den Zustand.
#[derive(Default)]
pub struct ThrottleStats {
    /// C: `previousTimeUs` (src/main/rx/rc_stats.c:37)
    previous_time_us: u32,
    /// C: `throttleEverRaisedAfterArming` (src/main/rx/rc_stats.c:38)
    ever_raised: bool,
    /// C: `counter` (src/main/rx/rc_stats.c:39)
    counter: u32,
    /// C: `totalTrottleNumber` (src/main/rx/rc_stats.c:40), hier mit Vorzeichen
    /// statt `uint32_t`: C-FIX(F-083)
    total: i32,
    /// C: `fullThrottleTimeUs` (src/main/rx/rc_stats.c:41)
    full_throttle_time_us: u32,
    /// C: `fullThrottleCounter` (src/main/rx/rc_stats.c:42)
    full_throttle_counter: u32,
    /// C: `previousThrottlePercent` (src/main/rx/rc_stats.c:43)
    previous_percent: i8,
}

impl ThrottleStats {
    /// C: `NotifyRcStatsArming` (src/main/rx/rc_stats.c:89)
    pub fn on_arm(&mut self) {
        self.ever_raised = false;
    }

    /// C: `rcStatsUpdate` (src/main/rx/rc_stats.c:45). `throttle_percent` stammt
    /// aus `calculateThrottlePercent` (src/main/fc/core.c:839), `crash_flip` aus
    /// `IS_RC_MODE_ACTIVE(BOXCRASHFLIP)`. Das `DEBUG_SET` am Ende in C ist nur
    /// Debug-Ausgabe und entfällt hier.
    pub fn update(&mut self, now_us: u32, throttle_percent: i8, armed: bool, crash_flip: bool) {
        // C: `cmpTimeUs(currentTimeUs, previousTimeUs)` (src/main/common/time.h:48)
        let delta_t = now_us.wrapping_sub(self.previous_time_us);
        self.previous_time_us = now_us;
        // C: `abs(int8_t)` rechnet im int, also ist abs(-128) = 128.
        let percent = i32::from(throttle_percent);

        if armed && !crash_flip && !self.ever_raised && percent.abs() >= 15 {
            // C: Zählen beginnt, sobald das Gas nach dem Scharfschalten >= 15 % war
            self.ever_raised = true;
        }

        if armed && !crash_flip && self.ever_raised {
            self.counter = self.counter.wrapping_add(1);
            // C-FIX(F-083): C addiert zu `uint32_t` und verliert das Vorzeichen.
            self.total = self.total.wrapping_add(percent);

            if percent.abs() == 100 {
                self.full_throttle_time_us = self.full_throttle_time_us.wrapping_add(delta_t);
                if i32::from(self.previous_percent).abs() != 100 {
                    self.full_throttle_counter = self.full_throttle_counter.wrapping_add(1);
                }
            }
        }

        self.previous_percent = throttle_percent;
    }

    /// C: `RcStatsGetFullThrottleCounter` (src/main/rx/rc_stats.c:74)
    pub fn full_throttle_count(&self) -> u32 {
        self.full_throttle_counter
    }

    /// C: `RcStatsGetFullThrottleTimeUs` (src/main/rx/rc_stats.c:79)
    pub fn full_throttle_us(&self) -> u32 {
        self.full_throttle_time_us
    }

    /// C: `RcStatsGetAverageThrottle` (src/main/rx/rc_stats.c:84)
    pub fn average(&self) -> i8 {
        if self.counter == 0 {
            // C rechnet dann 0/0 = NaN; die Umwandlung nach `int8_t` ist in C
            // undefiniert und liefert auf dem Chip 0.
            return 0;
        }
        // C: `(float)totalTrottleNumber/(float)counter + 0.5f`, Kürzen gegen 0
        (self.total as f32 / self.counter as f32 + 0.5) as i8
    }
}
