// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c

//! Takt des Flugschreibers: Zähler, Rahmenwahl und Ereignisse.
//!
//! [`Schedule`] hält die Zähler und Intervalle, die in C `static`-Variablen in
//! blackbox.c sind; der Aufrufer besitzt die Struktur. Wann welcher Rahmen fällig ist,
//! entscheiden die Abfragen an [`Schedule`], [`event`] schreibt Ereignisse in der
//! Zahlenkodierung aus [`super::encoding`].

use super::encoding::{float, signed_vb, unsigned_vb, Sink};

/// Höchste einstellbare Abtastrate. C: `BLACKBOX_SAMPLE_RATE_MAX` (src/main/blackbox/blackbox.h:64)
pub const SAMPLE_RATE_MAX: u8 = 4;

/// Zähler und Intervalle des Flugschreibers.
/// C: `blackboxIteration`, `blackboxLoopIndex`, `blackboxPFrameIndex`, `blackboxIFrameIndex`,
/// `blackboxSlowFrameIterationTimer`, `blackboxIInterval`, `blackboxPInterval`, `blackboxSInterval`
/// (src/main/blackbox/blackbox.c:450-460)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    /// C: blackboxIteration, blackboxLoopIndex, blackboxPFrameIndex, blackboxIFrameIndex, blackboxSlowFrameIterationTimer
    pub iteration: u32,
    pub loop_index: u16,
    pub p_index: u16,
    pub i_index: u16,
    pub slow_timer: i32,
    /// C: blackboxIInterval, blackboxPInterval, blackboxSInterval
    pub i_interval: i16,
    pub p_interval: i8,
    pub s_interval: i32,
}

impl Schedule {
    /// `sample_rate` über dem Höchstwert zählt als Höchstwert; die Konfiguration berichtigt der Aufrufer. C: blackboxInit (src/main/blackbox/blackbox.c:2389)
    pub fn new(pid_looptime_us: u32, sample_rate: u8) -> Self {
        // an I-frame is written every 32ms; targetPidLooptime 0 würde in C durch 0 teilen,
        // dann bleiben nach Vorgabe beide Intervalle 0.
        // Die Zähler startet C mit blackboxResetIterationTimers auf 0, das tut ..Self::default().
        let i_interval = (32000u32.checked_div(pid_looptime_us).unwrap_or(0) as u16) as i16;
        let mut p_interval = 1i32 << sample_rate.min(SAMPLE_RATE_MAX);
        if p_interval > i32::from(i_interval) {
            p_interval = 0; // log only I frames if logging frequency is too low
        }
        Self {
            i_interval,
            p_interval: p_interval as i8,
            // S-frame is written every 256*32 = 8192ms, approx every 8 seconds
            s_interval: i32::from(i_interval) * 256,
            ..Self::default()
        }
    }

    /// C: blackboxResetIterationTimers (src/main/blackbox/blackbox.c:1107)
    pub fn reset(&mut self) {
        self.iteration = 0;
        self.loop_index = 0;
        self.i_index = 0;
        self.p_index = 0;
        self.slow_timer = 0;
    }

    /// C: blackboxAdvanceIterationTimers (src/main/blackbox/blackbox.c:2077)
    pub fn advance(&mut self) {
        self.slow_timer = self.slow_timer.wrapping_add(1);
        self.iteration = self.iteration.wrapping_add(1);

        self.loop_index = self.loop_index.wrapping_add(1);
        if i32::from(self.loop_index) >= i32::from(self.i_interval) {
            self.loop_index = 0;
            self.i_index = self.i_index.wrapping_add(1);
            self.p_index = 0;
        } else {
            self.p_index = self.p_index.wrapping_add(1);
            if i32::from(self.p_index) >= i32::from(self.p_interval) {
                self.p_index = 0;
            }
        }
    }

    /// C: blackboxShouldLogIFrame (src/main/blackbox/blackbox.c:2051)
    pub fn i_frame(&self) -> bool {
        self.loop_index == 0
    }

    /// C: blackboxShouldLogPFrame (src/main/blackbox/blackbox.c:2046)
    pub fn p_frame(&self) -> bool {
        self.p_index == 0 && self.p_interval != 0
    }

    /// C: blackboxIsOnlyLoggingIntraframes (src/main/blackbox/blackbox.c:493)
    pub fn only_i_frames(&self) -> bool {
        self.p_interval == 0
    }

    /// Alle 128 I-Rahmen den Startpunkt wiederholen. C: zweiter Teil von blackboxShouldLogGpsHomeFrame (src/main/blackbox/blackbox.c:2068)
    pub fn repeat_home(&self) -> bool {
        i32::from(self.p_index) == i32::from(self.i_interval) / 2
            && self.i_index.is_multiple_of(128)
    }

    /// S-Rahmen ist wieder fällig. C: Anfang von writeSlowFrameIfNeeded (src/main/blackbox/blackbox.c:1062)
    pub fn slow_due(&self) -> bool {
        self.slow_timer >= self.s_interval
    }

    /// Beim nächsten Mal sofort. C: blackboxSetState bei BLACKBOX_STATE_RUNNING (src/main/blackbox/blackbox.c:656)
    pub fn force_slow(&mut self) {
        self.slow_timer = self.s_interval;
    }

    /// C: blackboxGetPRatio (src/main/blackbox/blackbox.c:2365)
    pub fn p_ratio(&self) -> u16 {
        if self.p_interval == 0 {
            // logging I frames only; 0 is the historical sentinel for that state
            return 0;
        }
        (i32::from(self.i_interval) / i32::from(self.p_interval)) as u16
    }
}

/// C: blackboxCalculatePDenom (src/main/blackbox/blackbox.c:2350)
pub fn p_denom(i_interval: i16, num: i32, denom: i32) -> i32 {
    if num <= 0 || denom <= 0 {
        // malformed legacy rate, or an explicit request for no P frames
        return 0;
    }
    i32::from(i_interval).wrapping_mul(num) / denom
}

/// C: blackboxCalculateSampleRate (src/main/blackbox/blackbox.c:2374)
pub fn sample_rate(pid_looptime_us: u32, p_ratio: u16) -> u8 {
    if p_ratio == 0 {
        // Legacy sentinel for logging I frames only. The sparsest selectable rate is the
        // closest representable answer: it gives I frames only below a 500Hz PID loop, and
        // the fewest P frames above that.
        return SAMPLE_RATE_MAX;
    }
    let product = pid_looptime_us.wrapping_mul(u32::from(p_ratio));
    if product == 0 {
        // C würde hier durch 0 teilen; nach Vorgabe liefert die Funktion den Höchstwert.
        return SAMPLE_RATE_MAX;
    }
    // C: MIN(llog2(32000 / (targetPidLooptime * pRatio)), BLACKBOX_SAMPLE_RATE_MAX) mit
    // llog2(n) = 31 - __builtin_clz(n | 1) (src/main/common/utils.h:130)
    let log = 31u32 - ((32000u32 / product) | 1).leading_zeros();
    log.min(u32::from(SAMPLE_RATE_MAX)) as u8
}

/// Ereignis im Flugschreiber. C: `FlightLogEvent` (src/main/blackbox/blackbox.h:50)
/// und `flightLogEventData_t` (src/main/blackbox/blackbox_fielddefs.h:161-194)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// C: FLIGHT_LOG_EVENT_SYNC_BEEP = 0
    SyncBeep {
        /// C: `syncBeep.time`
        time: u32,
    },
    /// C: FLIGHT_LOG_EVENT_INFLIGHT_ADJUSTMENT = 13 ohne Float-Flag
    Adjustment {
        /// C: `inflightAdjustment.adjustmentFunction`
        function: u8,
        /// C: `inflightAdjustment.newValue`
        value: i32,
    },
    /// C: FLIGHT_LOG_EVENT_INFLIGHT_ADJUSTMENT = 13 mit Float-Flag
    AdjustmentFloat {
        /// C: `inflightAdjustment.adjustmentFunction`
        function: u8,
        /// C: `inflightAdjustment.newFloatValue`
        value: f32,
    },
    /// C: FLIGHT_LOG_EVENT_LOGGING_RESUME = 14
    Resume {
        /// C: `loggingResume.logIteration`
        iteration: u32,
        /// C: `loggingResume.currentTime`
        time: u32,
    },
    /// C: FLIGHT_LOG_EVENT_DISARM = 15
    Disarm {
        /// C: `disarm.reason`
        reason: u32,
    },
    /// C: FLIGHT_LOG_EVENT_FLIGHTMODE = 30
    FlightMode {
        /// C: `flightMode.flags`
        flags: u32,
        /// C: `flightMode.lastFlags`
        last: u32,
    },
    /// C: FLIGHT_LOG_EVENT_LOG_END = 255
    LogEnd,
}

/// Schreibt das Ereignis; ob gerade aufgezeichnet wird, prüft der Aufrufer.
/// C: blackboxLogEvent (src/main/blackbox/blackbox.c:1976)
pub fn event(out: &mut impl Sink, event: &Event) {
    // Shared header for event frames
    out.write(b'E');
    match event {
        Event::SyncBeep { time } => {
            out.write(0); // FLIGHT_LOG_EVENT_SYNC_BEEP
            unsigned_vb(out, *time);
        }
        Event::Adjustment { function, value } => {
            out.write(13); // FLIGHT_LOG_EVENT_INFLIGHT_ADJUSTMENT
            out.write(*function);
            signed_vb(out, *value);
        }
        Event::AdjustmentFloat { function, value } => {
            out.write(13); // FLIGHT_LOG_EVENT_INFLIGHT_ADJUSTMENT
            out.write(function.wrapping_add(128)); // + FUNCTION_FLOAT_VALUE_FLAG
            float(out, *value);
        }
        Event::Resume { iteration, time } => {
            out.write(14); // FLIGHT_LOG_EVENT_LOGGING_RESUME
            unsigned_vb(out, *iteration);
            unsigned_vb(out, *time);
        }
        Event::Disarm { reason } => {
            out.write(15); // FLIGHT_LOG_EVENT_DISARM
            unsigned_vb(out, *reason);
        }
        Event::FlightMode { flags, last } => {
            out.write(30); // FLIGHT_LOG_EVENT_FLIGHTMODE
            unsigned_vb(out, *flags);
            unsigned_vb(out, *last);
        }
        Event::LogEnd => {
            out.write(255); // FLIGHT_LOG_EVENT_LOG_END
            for &byte in b"End of log" {
                out.write(byte);
            }
            out.write(0);
        }
    }
}
