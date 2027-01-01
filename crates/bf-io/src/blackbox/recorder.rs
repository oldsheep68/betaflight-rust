// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c

//! Ablauf der Aufzeichnung: der Zustandsautomat aus `blackboxUpdate` mit Start,
//! Kopfzeilen, Datenrahmen, Pause, Ende und Löschen.
//!
//! [`Recorder`] hält alle Variablen, die in C `static` in blackbox.c sind; der
//! Aufrufer besitzt die Struktur und füttert sie je Reglertakt über [`Recorder::update`]
//! mit dem Flugzustand ([`Input`]). `blackboxOpen` (die Schnittstelle von MSP lösen)
//! macht der Aufrufer, wenn [`Recorder::state`] den Zustand `Stopped` verlässt.
//! Flügelflugzeuge (`USE_WING`), Staurohr (`USE_PITOT`), der Flash-Test (`USE_FLASH_TEST_PRBS`)
//! und das virtuelle Gerät (`USE_BLACKBOX_VIRTUAL`) gibt es in der Portierung nicht;
//! Flash (`USE_FLASHFS`) mit den Lösch-Zuständen ist dagegen immer dabei.

use super::encoding::Sink;
use super::fields;
use super::frames::{Frames, Layout};
use super::header::{FieldSender, Inputs};
use super::schedule::{event, Event, Schedule};
use super::sysinfo::{self, System};
use super::{condition, field, Budget, Conditions, Device, MainState, SlowState};
use crate::data::GpsData;
use bf_config::gen_pg::{BlackboxConfig, GpsConfig};
use bf_config::pg::Config;

/// C: `blackboxHeader` (src/main/blackbox/blackbox.c:135)
const HEADER: &str =
    "H Product:Blackbox flight data recorder by Nicholas Sherlock\nH Data version:2\n";

/// C: `BLACKBOX_SHUTDOWN_TIMEOUT_MILLIS` (src/main/blackbox/blackbox.c:124)
const SHUTDOWN_TIMEOUT_MS: i32 = 200;

/// C: `BLACKBOX_DEVICE_SERIAL` (src/main/blackbox/blackbox.h:32)
const DEVICE_SERIAL: u8 = 3;

/// C: `BLACKBOX_MODE_MOTOR_TEST` (src/main/blackbox/blackbox.h:38)
const MODE_MOTOR_TEST: u8 = 1;

/// C: `BLACKBOX_MODE_ALWAYS_ON` (src/main/blackbox/blackbox.h:39)
const MODE_ALWAYS_ON: u8 = 2;

/// Zustand des Flugschreibers. C: `blackboxState_e` (src/main/blackbox/blackbox.c:348),
/// gleiche Nummern
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum State {
    #[default]
    Disabled = 0,
    Stopped,
    PrepareLogFile,
    SendHeader,
    SendMainFieldHeader,
    SendGpsHHeader,
    SendGpsGHeader,
    SendSlowHeader,
    SendSysinfo,
    CacheFlush,
    Paused,
    Running,
    ShuttingDown,
    StartErase,
    Erasing,
    Erased,
}

/// Flugzustand in diesem Takt
#[derive(Clone, Copy, Debug, Default)]
pub struct Input<'a> {
    pub now_us: u32,
    /// C: millis()
    pub now_ms: u32,
    pub armed: bool,
    /// C: IS_RC_MODE_ACTIVE(BOXBLACKBOX), IS_RC_MODE_ACTIVE(BOXBLACKBOXERASE)
    pub log_switch: bool,
    pub erase_switch: bool,
    /// Ein Schalter für die Aufzeichnung ist eingerichtet. C: isModeActivationConditionPresent(BOXBLACKBOX)
    pub log_switch_present: bool,
    /// C: areMotorsRunning()
    pub motors_running: bool,
    /// Schnittstelle wird mit MSP geteilt. C: findSharedSerialPort(FUNCTION_BLACKBOX, FUNCTION_MSP)
    pub shared_with_msp: bool,
    /// C: getArmingBeepTimeMicros()
    pub arming_beep_us: u32,
    pub slow: SlowState,
    pub gps: GpsData,
    /// C: featureIsEnabled(FEATURE_GPS)
    pub gps_feature: bool,
    /// i_interval und p_interval setzt der Recorder. C: Eingaben von testBlackboxConditionUncached
    pub conditions: Inputs,
    pub motor_output_low: f32,
    /// C: getBatteryVoltageLatest()
    pub vbat: u16,
    /// i_interval, p_interval, vbat_logged und vbat_reference setzt der Recorder
    pub system: System<'a>,
}

/// Der Aufrufer piept zum Löschen. C: beeper(BEEPER_BLACKBOX_ERASE)
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beep(pub bool);

/// Zählt die geschriebenen Bytes und reicht sie an das Gerät weiter.
/// C: `blackboxHeaderBudget -= …` nach jeder Sysinfo-Zeile
/// (src/main/blackbox/blackbox_encoding.c:66)
struct CountingSink<'a, D: Device> {
    device: &'a mut D,
    written: i32,
}

impl<D: Device> Sink for CountingSink<'_, D> {
    fn write(&mut self, byte: u8) {
        self.device.write(byte);
        self.written += 1;
    }
}

/// Der Flugschreiber. C: die `static`-Variablen in blackbox.c
#[derive(Default)]
pub struct Recorder {
    /// C: blackboxState
    state: State,
    /// C: blackboxIteration, blackboxLoopIndex, blackboxPFrameIndex, blackboxIFrameIndex,
    /// blackboxSlowFrameIterationTimer und die Intervalle
    schedule: Schedule,
    /// C: blackboxHistoryRing, blackboxHistory und gpsHistory
    frames: Frames,
    /// C: blackboxConditionCache, vbatReference; Motorzahl und unterste Motorausgabe
    /// liest C bei jedem Rahmen neu und der Recorder aus [`Input`]
    layout: Layout,
    /// C: blackboxHeaderBudget
    budget: Budget,
    /// C: xmitState mit needComma bei den Feld-Kopfzeilen
    field_sender: FieldSender,
    /// C: xmitState.headerIndex im Zustand SendHeader
    header_index: u32,
    /// C: xmitState.u.startTime
    start_time: u32,
    /// C: xmitState.headerIndex im Zustand SendSysinfo
    sysinfo_index: usize,
    /// C: cacheFlushNextState in blackboxUpdate
    cache_flush_next_state: State,
    /// C: blackboxLoggedAnyFrames
    logged_any_frames: bool,
    /// C: blackboxModeActivationConditionPresent
    mode_activation_condition_present: bool,
    /// C: blackboxLastArmingBeep
    last_arming_beep: u32,
    /// C: blackboxLastFlightModeFlags
    last_flight_mode_flags: u32,
    /// C: slowHistory
    slow_history: SlowState,
    /// C: startedLoggingInTestMode
    started_logging_in_test_mode: bool,
    /// C: resetTime in inMotorTestMode
    motor_test_reset_time: u32,
}

impl Recorder {
    /// Bei `device == 0` in BlackboxConfig bleibt der Zustand Disabled. C: blackboxInit
    /// (src/main/blackbox/blackbox.c:2389)
    pub fn new(cfg: &Config, pid_looptime_us: u32) -> Self {
        let bb = cfg.get::<BlackboxConfig>();
        Self {
            state: if bb.device != 0 {
                State::Stopped
            } else {
                State::Disabled
            },
            schedule: Schedule::new(pid_looptime_us, bb.sample_rate),
            ..Self::default()
        }
    }

    /// C: blackboxState
    pub fn state(&self) -> State {
        self.state
    }

    /// C: blackboxMayEditConfig (src/main/blackbox/blackbox.c:488)
    pub fn may_edit_config(&self) -> bool {
        self.state <= State::Stopped
    }

    /// Einmal je Reglertakt. `load` füllt den Messpunkt, nur wenn einer gebraucht wird;
    /// die Zeit setzt der Recorder. C: blackboxUpdate (src/main/blackbox/blackbox.c:2142)
    pub fn update(
        &mut self,
        device: &mut impl Device,
        cfg: &Config,
        input: &Input<'_>,
        mut load: impl FnMut(&mut MainState),
    ) -> Beep {
        let mut beep = Beep(false);
        let now_ms = input.now_ms;
        let now_us = input.now_us;

        match self.state {
            State::Stopped => {
                if input.armed {
                    // blackboxOpen (Schnittstelle von MSP lösen) macht der Aufrufer
                    self.start(device, input);
                }
                if input.erase_switch {
                    self.set_state(State::StartErase, now_ms);
                }
            }
            State::PrepareLogFile => {
                if device.begin_log() {
                    self.set_state(State::SendHeader, now_ms);
                }
            }
            State::SendHeader => {
                self.budget.replenish(device);
                // On entry of this state, header_index is 0 and start_time is initialised

                /*
                 * Once the UART has had time to init, transmit the header in chunks so we don't overflow its transmit
                 * buffer, overflow the OpenLog's buffer, or keep the main loop busy for too long.
                 */
                if (now_ms.wrapping_sub(self.start_time) as i32) > 100
                    && self.budget.reserve(device, Budget::PER_ITERATION)
                {
                    for _ in 0..Budget::PER_ITERATION {
                        let Some(&byte) = HEADER.as_bytes().get(self.header_index as usize) else {
                            break;
                        };
                        device.write(byte);
                        self.budget.0 -= 1;
                        self.header_index += 1;
                    }
                    if HEADER.as_bytes().get(self.header_index as usize).is_none() {
                        self.set_state(State::SendMainFieldHeader, now_ms);
                    }
                }
            }
            State::SendMainFieldHeader => {
                self.budget.replenish(device);
                // On entry of this state, the field sender is reset
                if !self.field_sender.send(
                    b'I',
                    Some(b'P'),
                    &fields::MAIN,
                    self.layout.conditions,
                    device,
                    &mut self.budget,
                ) {
                    if input.gps_feature && input.conditions.enabled(field::GPS) {
                        self.set_state(State::SendGpsHHeader, now_ms);
                    } else {
                        self.set_state(State::SendSlowHeader, now_ms);
                    }
                }
            }
            State::SendGpsHHeader => {
                self.budget.replenish(device);
                // C übergibt hier NULL als Bedingungen: alle Felder kommen mit
                if !self.field_sender.send(
                    b'H',
                    None,
                    &fields::GPS_HOME,
                    Conditions(u64::MAX),
                    device,
                    &mut self.budget,
                ) && input.conditions.enabled(field::GPS)
                {
                    self.set_state(State::SendGpsGHeader, now_ms);
                }
            }
            State::SendGpsGHeader => {
                self.budget.replenish(device);
                if !self.field_sender.send(
                    b'G',
                    None,
                    &fields::GPS,
                    self.layout.conditions,
                    device,
                    &mut self.budget,
                ) && input.conditions.enabled(field::GPS)
                {
                    self.set_state(State::SendSlowHeader, now_ms);
                }
            }
            State::SendSlowHeader => {
                self.budget.replenish(device);
                // Wie bei H übergibt C NULL als Bedingungen
                if !self.field_sender.send(
                    b'S',
                    None,
                    &fields::SLOW,
                    Conditions(u64::MAX),
                    device,
                    &mut self.budget,
                ) {
                    self.cache_flush_next_state = State::SendSysinfo;
                    self.set_state(State::CacheFlush, now_ms);
                }
            }
            State::SendSysinfo => {
                self.budget.replenish(device);
                // On entry of this state, sysinfo_index is 0

                // Keep writing chunks of the system info headers until it returns true to signal completion
                if self.budget.reserve(device, 64) {
                    // Die Angaben, die der Recorder selbst setzt
                    let mut sys = input.system;
                    sys.i_interval = self.schedule.i_interval;
                    sys.p_interval = self.schedule.p_interval;
                    sys.vbat_logged = self.layout.conditions.has(condition::VBAT);
                    sys.vbat_reference = self.layout.vbat_reference;
                    let (next, written) = {
                        let mut sink = CountingSink {
                            device: &mut *device,
                            written: 0,
                        };
                        let next = sysinfo::line(self.sysinfo_index, &mut sink, cfg, &sys);
                        (next, sink.written)
                    };
                    self.budget.0 -= written;
                    match next {
                        Some(next) => self.sysinfo_index = next,
                        None => {
                            /*
                             * Wait for header buffers to drain completely before data logging begins to ensure
                             * reliable header delivery
                             */
                            self.cache_flush_next_state = State::Running;
                            self.set_state(State::CacheFlush, now_ms);
                        }
                    }
                }
            }
            State::CacheFlush => {
                // Flush the cache and wait until all possible entries have been written to the media
                if device.flush_complete() {
                    let next = self.cache_flush_next_state;
                    self.set_state(next, now_ms);
                }
            }
            State::Paused => {
                // Only allow resume to occur during an I-frame iteration, so that we have an "I" base to work from
                if input.log_switch && self.schedule.i_frame() {
                    // Write a log entry so the decoder is aware that our large time/iteration skip is intended
                    self.log_event(
                        device,
                        &Event::Resume {
                            iteration: self.schedule.iteration,
                            time: now_us,
                        },
                    );
                    self.set_state(State::Running, now_ms);
                    self.log_iteration(device, cfg, input, &mut load, now_us);
                }
                // Keep the logging timers ticking so our log iteration continues to advance
                self.schedule.advance();
            }
            State::Running => {
                // On entry to this state, the iteration counters are reset to 0
                // Prevent the Pausing of the log on the mode switch if in Motor Test Mode
                if self.mode_activation_condition_present
                    && !input.log_switch
                    && !self.started_logging_in_test_mode
                {
                    self.set_state(State::Paused, now_ms);
                } else {
                    self.log_iteration(device, cfg, input, &mut load, now_us);
                }
                self.schedule.advance();
            }
            State::ShuttingDown => {
                // On entry of this state, start_time is set
                /*
                 * Wait for the log we've transmitted to make its way to the logger before we release the serial port,
                 * since releasing the port clears the Tx buffer.
                 *
                 * Don't wait longer than it could possibly take if something funky happens.
                 */
                if device.end_log(self.logged_any_frames)
                    && ((now_ms.wrapping_sub(self.start_time) as i32) > SHUTDOWN_TIMEOUT_MS
                        || device.flush_force())
                {
                    device.close();
                    self.set_state(State::Stopped, now_ms);
                }
            }
            State::StartErase => {
                device.erase_all();
                self.set_state(State::Erasing, now_ms);
                beep.0 = true;
            }
            State::Erasing => {
                if device.is_erased() {
                    // Done erasing
                    self.set_state(State::Erased, now_ms);
                    beep.0 = true;
                }
            }
            State::Erased => {
                if !input.erase_switch {
                    self.set_state(State::Stopped, now_ms);
                }
            }
            State::Disabled => {}
        }

        // Did we run out of room on the device? Stop!
        if device.is_full() {
            if !matches!(
                self.state,
                State::StartErase | State::Erasing | State::Erased
            ) {
                self.set_state(State::Stopped, now_ms);
                // ensure we reset the test mode flag if we stop due to full memory card
                if self.started_logging_in_test_mode {
                    self.started_logging_in_test_mode = false;
                }
            }
        } else {
            // Only log in test mode if there is room!
            match cfg.get::<BlackboxConfig>().mode {
                MODE_MOTOR_TEST => {
                    // Handle Motor Test Mode
                    if self.in_motor_test_mode(input) {
                        if self.state == State::Stopped {
                            self.start_in_test_mode(device, cfg, input);
                        }
                    } else if self.state != State::Stopped {
                        self.stop_in_test_mode(device, now_ms);
                    }
                }
                MODE_ALWAYS_ON if self.state == State::Stopped => {
                    self.start_in_test_mode(device, cfg, input);
                }
                _ => {}
            }
        }
        beep
    }

    /// Ereignis von aussen, nur während der Aufzeichnung. C: blackboxLogEvent
    /// (src/main/blackbox/blackbox.c:1976)
    pub fn event(&mut self, device: &mut impl Device, ev: &Event) {
        self.log_event(device, ev);
    }

    /// Beim Entschärfen. C: blackboxFinish (src/main/blackbox/blackbox.c:1162)
    pub fn finish(&mut self, device: &mut impl Device, now_ms: u32) {
        match self.state {
            State::Disabled | State::Stopped | State::ShuttingDown => {
                // We're already stopped/shutting down
            }
            State::Running | State::Paused => {
                self.log_event(device, &Event::LogEnd);
                self.set_state(State::ShuttingDown, now_ms);
            }
            _ => self.set_state(State::ShuttingDown, now_ms),
        }
    }

    /// C: blackboxSetState (src/main/blackbox/blackbox.c:633)
    fn set_state(&mut self, new: State, now_ms: u32) {
        // Perform initial setup required for the new state
        match new {
            State::PrepareLogFile => self.logged_any_frames = false,
            State::SendHeader => {
                self.budget.0 = 0;
                self.header_index = 0;
                self.start_time = now_ms;
            }
            State::SendMainFieldHeader
            | State::SendGpsHHeader
            | State::SendGpsGHeader
            | State::SendSlowHeader => {
                self.field_sender = FieldSender::new();
            }
            State::SendSysinfo => self.sysinfo_index = 0,
            State::Running => {
                // Force a slow frame to be written on the first iteration
                self.schedule.force_slow();
            }
            State::ShuttingDown => self.start_time = now_ms,
            _ => {}
        }
        self.state = new;
    }

    /// C: blackboxStart (src/main/blackbox/blackbox.c:1119)
    fn start(&mut self, device: &mut impl Device, input: &Input<'_>) {
        if !device.open() {
            self.set_state(State::Disabled, input.now_ms);
            return;
        }

        self.frames.start();

        self.layout.vbat_reference = input.vbat;

        /*
         * We use conditional tests to decide whether or not certain fields should be logged. Since our headers
         * must always agree with the logged data, the results of these tests must not change during logging. So
         * cache those now.
         */
        let mut conditions = input.conditions;
        conditions.i_interval = self.schedule.i_interval;
        conditions.p_interval = self.schedule.p_interval;
        self.layout.conditions = conditions.conditions();

        self.mode_activation_condition_present = input.log_switch_present;

        self.schedule.reset();

        /*
         * Record the beeper's current idea of the last arming beep time, so that we can detect it changing when
         * it finally plays the beep for this arming event.
         */
        self.last_arming_beep = input.arming_beep_us;
        // record startup status
        self.last_flight_mode_flags = input.slow.flight_mode_flags;

        self.set_state(State::PrepareLogFile, input.now_ms);
    }

    /// C: blackboxLogIteration (src/main/blackbox/blackbox.c:2092)
    fn log_iteration(
        &mut self,
        device: &mut impl Device,
        cfg: &Config,
        input: &Input<'_>,
        load: &mut impl FnMut(&mut MainState),
        now_us: u32,
    ) {
        // C liest Motorzahl und unterste Motorausgabe bei jedem Rahmen neu
        self.layout.motor_count = input.conditions.motor_count;
        self.layout.motor_output_low = input.motor_output_low;

        // Write a keyframe every blackboxIInterval frames so we can resynchronise upon missing frames
        if self.schedule.i_frame() {
            /*
             * Don't log a slow frame if the slow data didn't change ("I" frames are already large enough without adding
             * an additional item to write at the same time). Unless we're *only* logging "I" frames, then we have no choice.
             */
            if self.schedule.only_i_frames() {
                self.write_slow_if_needed(device, input);
            }

            load(self.frames.current());
            self.frames.current().time = now_us;
            self.frames
                .intra(device, &self.layout, self.schedule.iteration);
            self.logged_any_frames = true;
        } else {
            self.check_arming_beep(device, input);
            // Check for FlightMode status change event
            self.check_flight_mode(device, input);

            if self.schedule.p_frame() {
                /*
                 * We assume that slow frames are only interesting in that they aid the interpretation of the main data stream.
                 * So only log slow frames during loop iterations where we log a main frame.
                 */
                self.write_slow_if_needed(device, input);

                load(self.frames.current());
                self.frames.current().time = now_us;
                self.frames.inter(device, &self.layout);
                self.logged_any_frames = true;
            }
            if input.gps_feature && input.conditions.enabled(field::GPS) {
                let use_3d = cfg.get::<GpsConfig>().gps_use_3d_speed != 0;
                if self.frames.home_changed(&input.gps) || self.schedule.repeat_home() {
                    self.frames.gps_home(device, &input.gps);
                    self.frames
                        .gps(device, &self.layout, &input.gps, use_3d, now_us);
                } else if self.frames.position_changed(&input.gps) {
                    // We could check for velocity changes as well but we doubt it changes independent of position
                    self.frames
                        .gps(device, &self.layout, &input.gps, use_3d, now_us);
                }
            }
        }

        // Flush every iteration so that our runtime variance is minimized
        device.flush();
    }

    /// C: writeSlowFrameIfNeeded (src/main/blackbox/blackbox.c:1059)
    fn write_slow_if_needed(&mut self, device: &mut impl Device, input: &Input<'_>) {
        // Write the slow frame periodically so that it can be recovered if we ever lose sync
        let due = self.schedule.slow_due();
        // Only write a slow frame if it was different from the previous state
        if due || self.slow_history != input.slow {
            self.slow_history = input.slow;
            Frames::slow(device, &self.slow_history);
            self.schedule.slow_timer = 0;
        }
    }

    /// C: blackboxCheckAndLogArmingBeep (src/main/blackbox/blackbox.c:2022)
    fn check_arming_beep(&mut self, device: &mut impl Device, input: &Input<'_>) {
        // Use != so that we can still detect a change if the counter wraps
        if input.arming_beep_us != self.last_arming_beep {
            self.last_arming_beep = input.arming_beep_us;
            self.log_event(
                device,
                &Event::SyncBeep {
                    time: self.last_arming_beep,
                },
            );
        }
    }

    /// C: blackboxCheckAndLogFlightMode (src/main/blackbox/blackbox.c:2034)
    fn check_flight_mode(&mut self, device: &mut impl Device, input: &Input<'_>) {
        // Use != so that we can still detect a change if the counter wraps
        if input.slow.flight_mode_flags != self.last_flight_mode_flags {
            let last = self.last_flight_mode_flags;
            self.last_flight_mode_flags = input.slow.flight_mode_flags;
            self.log_event(
                device,
                &Event::FlightMode {
                    flags: self.last_flight_mode_flags,
                    last,
                },
            );
        }
    }

    /// C: blackboxLogEvent (src/main/blackbox/blackbox.c:1976): nur während der Aufzeichnung
    fn log_event(&mut self, device: &mut impl Device, ev: &Event) {
        // Only allow events to be logged after headers have been written
        if matches!(self.state, State::Running | State::Paused) {
            event(device, ev);
        }
    }

    /// C: inMotorTestMode (src/main/blackbox/blackbox.c:1215)
    fn in_motor_test_mode(&mut self, input: &Input<'_>) -> bool {
        if !input.armed && input.motors_running {
            // add 5 seconds
            self.motor_test_reset_time = input.now_ms.wrapping_add(5000);
            true
        } else {
            // Monitor the duration at minimum
            (input.now_ms.wrapping_sub(self.motor_test_reset_time) as i32) < 0
        }
    }

    /// C: startInTestMode (src/main/blackbox/blackbox.c:1184)
    fn start_in_test_mode(&mut self, device: &mut impl Device, cfg: &Config, input: &Input<'_>) {
        if !self.started_logging_in_test_mode {
            if cfg.get::<BlackboxConfig>().device == DEVICE_SERIAL && input.shared_with_msp {
                // When in test mode, we cannot share the MSP and serial logger port!
                return;
            }
            self.start(device, input);
            self.started_logging_in_test_mode = true;
        }
    }

    /// C: stopInTestMode (src/main/blackbox/blackbox.c:1198)
    fn stop_in_test_mode(&mut self, device: &mut impl Device, now_ms: u32) {
        if self.started_logging_in_test_mode {
            self.finish(device, now_ms);
            self.started_logging_in_test_mode = false;
        }
    }
}
