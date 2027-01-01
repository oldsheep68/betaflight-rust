// SPDX-License-Identifier: GPL-3.0-or-later
//! T-1366: Ablauf der Aufzeichnung gegen C (blackboxUpdate) und feste Erwartungen.
mod common;

use bf_config::gen_pg::{BlackboxConfig, FeatureConfig, GpsConfig, ModeActivationConditions};
use bf_config::pg::Config;
use bf_io::blackbox::encoding::Sink;
use bf_io::blackbox::header::Inputs;
use bf_io::blackbox::recorder::{Input, Recorder, State};
use bf_io::blackbox::sysinfo::System;
use bf_io::blackbox::{Device, MainState, SlowState};
use bf_io::data::{arming_flag, FlightData};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::blackbox::{apply_system, boot, open, state, update};
use common::{apply, assert_bytes, random_data, PORT};

// Box-IDs aus rc_modes.h
const BOX_BLACKBOX: u8 = 23;
const BOX_BLACKBOX_ERASE: u8 = 27;
// FEATURE_GPS = 1 << 7 (config/feature.h)
const FEATURE_GPS: u32 = 1 << 7;

/// Testgerät: sammelt Bytes, meldet 1024 freie Bytes, Kopfzeilen-Takt wie C.
/// Für die Rust-only-Tests sind die Rückgaben steuerbar.
struct TestDevice {
    out: Vec<u8>,
    header_bytes: u8,
    open_ok: bool,
    full: bool,
    flush_ok: bool,
    end_log_after: u32,
    end_log_count: u32,
    flush_complete_after: u32,
    flush_complete_count: u32,
    erase_after: u32,
    erase_count: u32,
    /// `retain` des letzten Endes
    retain: bool,
}

impl TestDevice {
    fn new(header_bytes: u8) -> Self {
        Self {
            out: Vec::new(),
            header_bytes,
            open_ok: true,
            full: false,
            flush_ok: true,
            end_log_after: 1,
            end_log_count: 0,
            flush_complete_after: 1,
            flush_complete_count: 0,
            erase_after: 1,
            erase_count: 0,
            retain: false,
        }
    }
}

impl Sink for TestDevice {
    fn write(&mut self, byte: u8) {
        self.out.push(byte);
    }
}

impl Device for TestDevice {
    fn open(&mut self) -> bool {
        self.open_ok
    }
    fn begin_log(&mut self) -> bool {
        true
    }
    fn end_log(&mut self, retain: bool) -> bool {
        self.retain = retain;
        self.end_log_count += 1;
        self.end_log_count >= self.end_log_after
    }
    fn close(&mut self) {}
    fn flush(&mut self) {}
    fn flush_force(&mut self) -> bool {
        self.flush_ok
    }
    fn flush_complete(&mut self) -> bool {
        self.flush_complete_count += 1;
        self.flush_complete_count >= self.flush_complete_after
    }
    fn is_full(&self) -> bool {
        self.full
    }
    fn free_space(&mut self) -> i32 {
        1024
    }
    fn header_bytes_per_iteration(&self) -> u8 {
        self.header_bytes
    }
    fn erase_all(&mut self) {
        self.erase_count = 0;
    }
    fn is_erased(&mut self) -> bool {
        self.erase_count += 1;
        self.erase_count >= self.erase_after
    }
}

/// Build-Angaben und übrige Systemwerte wie im Sysinfo-Test; die vier Werte,
/// die der Recorder selbst setzt (i_interval, p_interval, vbat_logged,
/// vbat_reference), sind hier Platzhalter.
fn build_system(fc: &Fc, cfg: &Config) -> System<'static> {
    // Wie im Sysinfo-Test: Versionsangaben fest, Build-Datum und -Zeit aus C.
    let (date, time) = {
        let next = unsafe { fc.func::<extern "C" fn() -> bool>("blackbox.c:blackboxWriteSysinfo") };
        fc.write("blackbox.c:xmitState", 0u32);
        let mut lines = Vec::new();
        loop {
            fc.write("blackboxHeaderBudget", 256);
            let end = next();
            let text = fc.serial_tx(PORT);
            if end {
                break;
            }
            lines.push(text);
        }
        let built = String::from_utf8(lines[2].clone()).expect("Firmware-Zeile");
        let mut parts = built.trim_end().rsplitn(2, ' ');
        let time = parts.next().expect("Uhrzeit").to_owned();
        let date = parts.next().expect("Datum")["H Firmware date:".len()..].to_owned();
        (date, time)
    };
    System {
        version: "2026.12.2",
        revision: "norevision",
        target: "SITL",
        build_date: Box::leak(date.into_boxed_str()),
        build_time: Box::leak(time.into_boxed_str()),
        uid: [0, 1, 2],
        start: "0000-01-01T00:00:00.000+00:00",
        i_interval: 0,
        p_interval: 0,
        motor_output: [
            fc.field("mixerRuntime.motorOutputLow") as f32,
            fc.field("mixerRuntime.motorOutputHigh") as f32,
        ],
        acc_1g: fc.field("acc.dev.acc_1G") as u16,
        vbat_logged: false,
        vbat_reference: 0,
        looptime: fc.field("gyro.sampleLooptime") as u32,
        pid_denom: fc.read("activePidLoopDenom"),
        dshot_telemetry: fc.read("useDshotTelemetry"),
        debug_mode: fc.read("debugMode"),
        smoothing_setting: [0, 0],
        smoothing_axis: 0,
        smoothing_cutoff: [0, 0],
        has_mag: true,
        has_optical_flow: true,
        rx_rate_hz: fc.read::<f32>("rc.c:smoothedRxRateHz"),
        pid_profile: 0,
        rate_profile: cfg
            .get::<bf_config::gen_pg::SystemConfig>()
            .activeRateProfile,
        battery_profile: 0,
        ..System::default()
    }
}

/// Messpunkt, den C im letzten Takt geschrieben hat: Nach einem Rahmen steht er an Stelle 1
/// (blackbox.c:827, 1012). Vor dem ersten Start sind die Zeiger NULL.
fn c_point(fc: &Fc) -> MainState {
    let history: [usize; 3] = fc.read("blackbox.c:blackboxHistory");
    if history[1] == 0 {
        return MainState::default();
    }
    // SAFETY: Der Zeiger zeigt in `blackboxHistoryRing`; `MainState` hat denselben Aufbau.
    unsafe { std::ptr::read(history[1] as *const MainState) }
}

/// Baut die [`Inputs`] für Rust aus der Konfiguration und dem Flugzustand;
/// Werte, die C aus eigenen Variablen ableitet, werden dort gelesen.
fn build_inputs(fc: &Fc, cfg: &Config, data: &FlightData) -> Inputs {
    let bb = cfg.get::<BlackboxConfig>();
    let battery = cfg.get::<bf_config::gen_pg::BatteryConfig>();
    let pid = cfg.get_at::<bf_config::gen_pg::PidProfiles>(0);
    Inputs {
        disabled_mask: bb.fields_disabled_mask,
        motor_count: data.motor_count,
        dshot_telemetry: fc.read("useDshotTelemetry"),
        // SAFETY: Signaturen aus flight/mixer.h und rx/rx.h.
        servos: unsafe { fc.func::<extern "C" fn() -> bool>("hasServos") }(),
        sensors: data.sensors,
        voltage_meter: battery.voltageMeterSource,
        current_meter: battery.currentMeterSource,
        rssi_configured: unsafe { fc.func::<extern "C" fn() -> bool>("isRssiConfigured") }(),
        debug_mode: fc.read("debugMode"),
        pid_d: [pid.pid_0_D, pid.pid_1_D, pid.pid_2_D],
        // Der Recorder setzt diese beiden selbst vor dem Cachen.
        i_interval: 0,
        p_interval: 0,
    }
}

/// Baut den [`SlowState`] für Rust; die Werte, die C aus eigenen Variablen
/// ableitet (Failsafe-Phase, Rx-Signal), werden dort gelesen.
fn build_slow(fc: &Fc, data: &FlightData) -> SlowState {
    let failsafe_phase = {
        // SAFETY: `failsafePhase` aus flight/failsafe.h.
        unsafe { fc.func::<extern "C" fn() -> u8>("failsafePhase")() }
    };
    SlowState {
        flight_mode_flags: (data.boxes & 0xFFFF_FFFF) as u32,
        state_flags: data.state_flags,
        failsafe_phase,
        rx_signal: fc.read("rx.c:rxSignalReceived"),
        rx_channels_valid: fc.read("rx.c:rxFlightChannelsValid"),
    }
}

/// Ein Flug gegen C: scharf schalten, Kopfzeilen abwarten, Takte mit
/// Schalterwechseln, Betriebsarten, Signalverlust und GPS-Änderungen,
/// dann `blackboxFinish` und weitere Takte bis `Stopped`.
/// Je Takt werden Bytes und Zustand verglichen.
#[test]
fn recordings_like_c() {
    let rng = &mut Rng::new(1366);
    for flight in 0..60u32 {
        let sample_rate = (flight % 5) as u8;
        let mode = [0u8, 1, 2][((flight / 5) % 3) as usize];
        let fields_disabled_mask = rng.next_u32() & 0xFFFF;
        let gps_enabled = flight.is_multiple_of(2);

        // Spannungs- und Strommesser je Flug fest: `apply` schreibt sie in die C-Einstellungen
        let meters = [
            rng.next_u32().is_multiple_of(2),
            rng.next_u32().is_multiple_of(2),
        ]
        .map(u8::from);
        let (fc, cfg) = boot(|c| {
            let battery = c.get_mut::<bf_config::gen_pg::BatteryConfig>();
            (battery.voltageMeterSource, battery.currentMeterSource) = (meters[0], meters[1]);
            let b = c.get_mut::<BlackboxConfig>();
            b.sample_rate = sample_rate;
            b.mode = mode;
            b.fields_disabled_mask = fields_disabled_mask;
            // BAUD_1000000 oder BAUD_115200: Dann sind die Bytes je Takt knapp, und das Budget entscheidet
            b.blackbox_baud = if flight % 4 == 3 { 5 } else { 12 };
            if gps_enabled {
                c.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
                // GPS_MSP braucht keine serielle Schnittstelle
                c.get_mut::<GpsConfig>().provider = 2;
            }
            // Schalter für BOXBLACKBOX auf AUX7 (Kanalindex 6) einrichten
            let step = |us: u16| ((us - 900) / 25) as u8;
            let m = c.get_at_mut::<ModeActivationConditions>(6);
            (
                m.modeId,
                m.auxChannelIndex,
                m.range_startStep,
                m.range_endStep,
            ) = (BOX_BLACKBOX, 6, step(1700), step(2100));
        });

        // C berichtigt beim Start einzelne Einstellungen; beide Seiten sollen dieselben haben
        fc.set_config(&cfg);
        let pid_looptime_us: u32 = fc.read("targetPidLooptime");
        open(&fc);
        let header_bytes: u8 = fc.read("blackbox_io.c:blackboxMaxHeaderBytesPerIteration");

        let sys = build_system(&fc, &cfg);
        // Die Rahmenabstände hat C beim Start berechnet; `apply_system` schreibt sie mit
        apply_system(
            &fc,
            &System {
                i_interval: fc.read("blackbox.c:blackboxIInterval"),
                p_interval: fc.read("blackbox.c:blackboxPInterval"),
                ..sys
            },
        );
        // C öffnet die Schnittstelle beim Start selbst
        fc.call("blackboxDeviceClose");

        let mut recorder = Recorder::new(&cfg, pid_looptime_us);
        let mut device = TestDevice::new(header_bytes);

        assert_eq!(
            recorder.state(),
            State::Stopped,
            "Flug {flight}: Startzustand"
        );
        assert_eq!(
            state(&fc),
            common::blackbox::STOPPED,
            "Flug {flight}: C-Zustand"
        );

        let mut now_us = fc.time();
        let looptime_us = u64::from(pid_looptime_us);
        let mut tick = 0u32;
        // 0: scharf schalten, 1: auf Kopfzeilen warten, 2: aufzeichnen, 3: Ende,
        // 4: Aufzeichnung ohne Scharfschalten (Motortest, immer), 5: Motoren stehen wieder
        let mut phase = 0u8;

        // Werte, die C aus Variablen liest und die wir für Rust nachstellen
        let mut arming_beep_us = 0x1234_5678u32;
        let motor_output_low = sys.motor_output[0];
        let motor_stopped = fc.field("mixerRuntime.disarmMotorOutput") as f32;

        let total_ticks = 300 + (rng.next_u32() % 2701);
        let mut log_switch = false;
        let mut recording_ticks = 0u32;
        let mut test_ticks = 0u32;

        loop {
            tick += 1;
            assert!(tick < 60_000, "Flug {flight}: zu viele Takte");
            now_us += looptime_us;

            // Flugzustand für diesen Takt
            let mut data = random_data(rng);
            data.motor_count = 4;
            data.features = cfg.get::<FeatureConfig>().enabledFeatures;
            [
                data.battery.voltage_configured,
                data.battery.amperage_configured,
            ] = meters;
            let armed = phase <= 2;
            data.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            if armed {
                data.arming_flags |= arming_flag::WAS_EVER_ARMED;
            }
            // Schalter BOXBLACKBOX ein/aus während der Aufzeichnung
            if phase == 2 && rng.next_u32().is_multiple_of(150) {
                log_switch = !log_switch;
            }
            if rng.next_u32().is_multiple_of(200) {
                arming_beep_us = rng.next_u32();
            }
            data.boxes = if log_switch { 1u64 << BOX_BLACKBOX } else { 0 };
            // Signalverlust gelegentlich
            if phase == 2 && recording_ticks.is_multiple_of(11) {
                data.boxes |= 1u64 << 8; // BOXFAILSAFE
            }

            // C-Seite: Eingaben setzen, Takt laufen lassen
            apply(&fc, &data);
            fc.write("beeper.c:armingBeepTimeMicros", arming_beep_us);
            fc.set_field("mixerRuntime.motorOutputLow", f64::from(motor_output_low));
            // Nie unter `motor_output_low`: Negative Werte wandelt der PC anders um als das Board
            let motors: [f32; 8] = std::array::from_fn(|i| match i {
                0..4 if armed || phase == 4 => rng.f32_range(motor_output_low, 2047.0),
                0..4 => motor_output_low,
                _ => 0.0,
            });
            fc.write("motor", motors);
            // Unscharf laufen Motoren in C, wenn `motor_disarmed` vom Stillstand abweicht (Motortest der App)
            let test_value = motor_stopped + f32::from(u8::from(phase == 4));
            fc.write("motor_disarmed", [test_value; 8]);
            let c_bytes = update(&fc, now_us);
            let c_state = state(&fc);
            let c_pt = c_point(&fc);

            // Rust-Seite: gleiche Eingaben, Messpunkt aus C
            let now_ms = (now_us / 1000) as u32;
            let input = Input {
                now_us: now_us as u32,
                now_ms,
                armed: data.armed(),
                log_switch: data.boxes >> BOX_BLACKBOX & 1 != 0,
                erase_switch: data.boxes >> BOX_BLACKBOX_ERASE & 1 != 0,
                log_switch_present: fc.read("blackbox.c:blackboxModeActivationConditionPresent"),
                motors_running: unsafe { fc.func::<extern "C" fn() -> bool>("areMotorsRunning")() },
                shared_with_msp: false,
                arming_beep_us,
                slow: build_slow(&fc, &data),
                gps: data.gps,
                gps_feature: data.features & FEATURE_GPS != 0,
                conditions: build_inputs(&fc, &cfg, &data),
                motor_output_low,
                vbat: data.battery.voltage_latest,
                system: sys,
            };
            let beep = recorder.update(&mut device, &cfg, &input, |ms| {
                *ms = c_pt;
            });
            assert!(!beep.0, "Flug {flight} Takt {tick}: unerwarteter Piepton");

            // Vergleich
            assert_bytes(
                &device.out,
                &c_bytes,
                &format!(
                    "Flug {flight} Takt {tick} (Zustand {})",
                    recorder.state() as u8
                ),
            );
            assert_eq!(
                recorder.state() as u8,
                c_state,
                "Flug {flight} Takt {tick}: Zustand"
            );
            device.out.clear();

            // Phasenfortschritt
            match phase {
                0 => {
                    // Scharfschalten ist erfolgt; auf die Kopfzeilen warten
                    phase = 1;
                }
                1 => {
                    if c_state == common::blackbox::RUNNING {
                        phase = 2;
                    }
                }
                2 => {
                    recording_ticks += 1;
                    if recording_ticks > total_ticks {
                        // Entschärfen: blackboxFinish auf beiden Seiten
                        data.arming_flags = 0;
                        apply(&fc, &data);
                        fc.call("blackboxFinish");
                        let c_bytes = fc.serial_tx(PORT);
                        recorder.finish(&mut device, now_ms);
                        assert_bytes(
                            &device.out,
                            &c_bytes,
                            &format!("Flug {flight} Takt {tick}: Finish"),
                        );
                        device.out.clear();
                        phase = 3;
                    }
                }
                // Der Flug ist zu Ende; „immer" beginnt noch im selben Takt neu
                3 if mode == 2 && c_state == State::PrepareLogFile as u8 => phase = 4,
                3 if c_state == common::blackbox::STOPPED => {
                    if mode == 0 {
                        break;
                    }
                    phase = 4;
                }
                3 => {}
                4 => {
                    if c_state == common::blackbox::RUNNING {
                        test_ticks += 1;
                    }
                    if test_ticks == 300 {
                        if mode == 2 {
                            break;
                        }
                        // Der Motortest endet 5 s nach dem Stillstand der Motoren
                        phase = 5;
                        now_us += 4_950_000;
                    }
                }
                5 if c_state == common::blackbox::STOPPED => break,
                5 => {}
                _ => unreachable!(),
            }
        }
    }
}

/// Konfiguration und Gerät für die Abläufe, die C am PC nicht zeigen kann (Flash, volles Gerät).
fn rust_only() -> (Config, Recorder, TestDevice) {
    let mut cfg = Config::default();
    cfg.get_mut::<BlackboxConfig>().device = 1;
    let recorder = Recorder::new(&cfg, 1000);
    (cfg, recorder, TestDevice::new(64))
}

/// Ein Takt ohne Messwerte; `true`: Piepton.
fn tick(
    recorder: &mut Recorder,
    device: &mut TestDevice,
    cfg: &Config,
    now_ms: u32,
    armed: bool,
    erase_switch: bool,
) -> bool {
    let input = Input {
        now_us: now_ms.wrapping_mul(1000),
        now_ms,
        armed,
        erase_switch,
        ..Input::default()
    };
    recorder.update(device, cfg, &input, |_| {}).0
}

/// Taktet scharf weiter, bis `target` erreicht ist; liefert die Zeit danach.
fn run_to(
    recorder: &mut Recorder,
    device: &mut TestDevice,
    cfg: &Config,
    mut now_ms: u32,
    target: State,
) -> u32 {
    for _ in 0..5000 {
        if recorder.state() == target {
            return now_ms;
        }
        tick(recorder, device, cfg, now_ms, true, false);
        now_ms = now_ms.wrapping_add(1);
    }
    panic!("{target:?} nicht erreicht, Zustand {:?}", recorder.state());
}

/// Ohne GPS durchlaufene Zustände vom Scharfschalten bis zur Aufzeichnung
const START: [State; 8] = [
    State::PrepareLogFile,
    State::SendHeader,
    State::SendMainFieldHeader,
    State::SendSlowHeader,
    State::CacheFlush,
    State::SendSysinfo,
    State::Running,
    State::ShuttingDown,
];

/// Löschen: Zustände 13 bis 15; es piept beim Verlassen von StartErase und beim Erreichen von Erased.
#[test]
fn erase_sequence() {
    let (cfg, mut r, mut d) = rust_only();
    d.erase_after = 3;
    d.full = true; // Löschen geht auch bei vollem Gerät
    let steps = [
        (true, State::StartErase, false),
        (true, State::Erasing, true),
        (true, State::Erasing, false),
        (true, State::Erasing, false),
        (true, State::Erased, true),
        (true, State::Erased, false),
        (false, State::Stopped, false),
    ];
    for (i, (switch, state, beep)) in steps.into_iter().enumerate() {
        let got = tick(&mut r, &mut d, &cfg, i as u32, false, switch);
        assert_eq!((r.state(), got), (state, beep), "Schritt {i}");
        assert_eq!(r.may_edit_config(), state == State::Stopped);
    }
}

/// Ein volles Gerät beendet die Aufzeichnung aus jedem Zustand; auch der Start wird sofort gestoppt.
#[test]
fn device_full_stops() {
    for target in START {
        let (cfg, mut r, mut d) = rust_only();
        let now = if target == State::ShuttingDown {
            let now = run_to(&mut r, &mut d, &cfg, 0, State::Running);
            r.finish(&mut d, now);
            now
        } else {
            run_to(&mut r, &mut d, &cfg, 0, target)
        };
        assert_eq!(r.state(), target);
        d.full = true;
        for i in 0..3 {
            tick(&mut r, &mut d, &cfg, now + i, true, false);
            assert_eq!(r.state(), State::Stopped, "aus {target:?}");
        }
    }
}

/// `open` liefert `false`: Der Start bricht mit Disabled ab.
#[test]
fn open_fails_disables() {
    let (cfg, mut r, mut d) = rust_only();
    d.open_ok = false;
    tick(&mut r, &mut d, &cfg, 0, true, false);
    assert_eq!(r.state(), State::Disabled);
    assert_eq!(
        Recorder::new(&Config::default(), 1000).state(),
        State::Disabled
    );
}

/// `flush_complete` und `end_log` brauchen mehrere Takte; der Recorder wartet darauf.
#[test]
fn slow_device_is_awaited() {
    let (cfg, mut r, mut d) = rust_only();
    let mut now = run_to(&mut r, &mut d, &cfg, 0, State::CacheFlush);
    d.flush_complete_count = 0;
    d.flush_complete_after = 3;
    for state in [State::CacheFlush, State::CacheFlush, State::SendSysinfo] {
        tick(&mut r, &mut d, &cfg, now, true, false);
        now += 1;
        assert_eq!(r.state(), state);
    }
    now = run_to(&mut r, &mut d, &cfg, now, State::Running);
    r.finish(&mut d, now);
    d.end_log_count = 0;
    d.end_log_after = 4;
    for state in [State::ShuttingDown; 3].into_iter().chain([State::Stopped]) {
        tick(&mut r, &mut d, &cfg, now, false, false);
        now += 1;
        assert_eq!(r.state(), state);
    }
}

/// Lässt sich der Rest nicht schreiben, endet das Schliessen nach mehr als 200 ms.
#[test]
fn shutdown_times_out() {
    let (cfg, mut r, mut d) = rust_only();
    let now = run_to(&mut r, &mut d, &cfg, u32::MAX - 700, State::Running);
    r.finish(&mut d, now);
    d.flush_ok = false;
    for (after, state) in [
        (0, State::ShuttingDown),
        (200, State::ShuttingDown),
        (201, State::Stopped),
    ] {
        tick(&mut r, &mut d, &cfg, now.wrapping_add(after), false, false);
        assert_eq!(r.state(), state, "nach {after} ms");
    }
}

/// Die Kopfzeilen beginnen mehr als 100 ms nach dem Start, auch über den Überlauf von `now_ms`.
#[test]
fn header_waits_across_overflow() {
    for start in [0, u32::MAX - 100, u32::MAX - 50, u32::MAX] {
        let (cfg, mut r, mut d) = rust_only();
        run_to(
            &mut r,
            &mut d,
            &cfg,
            start.wrapping_sub(1),
            State::SendHeader,
        );
        d.out.clear();
        // Eintritt in SendHeader war bei `start`
        tick(&mut r, &mut d, &cfg, start.wrapping_add(100), true, false);
        assert!(d.out.is_empty(), "Start {start}");
        tick(&mut r, &mut d, &cfg, start.wrapping_add(101), true, false);
        assert_eq!(d.out.len(), 64, "Start {start}");
    }
}

/// Im Testmodus wird nicht aufgezeichnet, wenn die Schnittstelle auch MSP bedient.
#[test]
fn test_mode_needs_own_port() {
    for (device, shared, state) in [
        (3, true, State::Stopped),
        (3, false, State::PrepareLogFile),
        (1, true, State::PrepareLogFile),
    ] {
        let (mut cfg, _, mut d) = rust_only();
        let b = cfg.get_mut::<BlackboxConfig>();
        (b.device, b.mode) = (device, 2);
        let mut r = Recorder::new(&cfg, 1000);
        let input = Input {
            shared_with_msp: shared,
            ..Input::default()
        };
        assert!(!r.update(&mut d, &cfg, &input, |_| {}).0);
        assert_eq!(r.state(), state);
    }
}

/// Eine Aufzeichnung ohne Datenrahmen wird verworfen, sonst behalten.
#[test]
fn empty_log_is_discarded() {
    for (target, frames, retain) in [
        (State::SendSlowHeader, 0, false),
        (State::Running, 0, false),
        (State::Running, 1, true),
    ] {
        let (cfg, mut r, mut d) = rust_only();
        let now = run_to(&mut r, &mut d, &cfg, 0, target);
        for i in 0..frames {
            tick(&mut r, &mut d, &cfg, now + i, true, false);
        }
        r.finish(&mut d, now);
        d.retain = !retain;
        tick(&mut r, &mut d, &cfg, now, false, false);
        assert_eq!((r.state(), d.retain), (State::Stopped, retain));
    }
}

/// War das Gerät im Testmodus voll, beginnt die Aufzeichnung neu, sobald wieder Platz ist.
#[test]
fn test_mode_restarts_after_full() {
    let (mut cfg, _, mut d) = rust_only();
    cfg.get_mut::<BlackboxConfig>().mode = 2;
    let mut r = Recorder::new(&cfg, 1000);
    for (full, state) in [
        (false, State::PrepareLogFile),
        (true, State::Stopped),
        (false, State::PrepareLogFile),
    ] {
        d.full = full;
        tick(&mut r, &mut d, &cfg, 0, false, false);
        assert_eq!(r.state(), state);
    }
}
