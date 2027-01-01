// SPDX-License-Identifier: GPL-3.0-or-later
//! T-930: `processRxModes` (Betriebsarten) gegen den C-Code, bitgleich.
//!
//! Der Vergleich setzt vor jedem Schritt `rcData`, `armingFlags`,
//! `flightModeFlags`, `runtimeFeatureMask`, `enabledSensors`,
//! `failsafeState.active`/`rxLinkState` und `crashFlipModeActive` auf beiden
//! Seiten, lässt C `processRxModes(now_us)` und Rust `ModeProcess::run` laufen
//! und vergleicht danach `flightModeFlags`, `rcModeActivationMask`,
//! `armingFlags`, dazu `disarmAt`, `armedBeeperOn`, `airmodeEnabled` und
//! `pidRuntime.antiGravityEnabled`.
//!
//! Rahmenbedingungen des Oracle, die das Design bestimmen:
//! - `processRcStickPositions` liest `getTaskDeltaTimeUs(TASK_SELF)`; der Test
//!   setzt `currentTask` über `bf_current_task(getTask(TASK_RX))` auf den
//!   RX-Task, dessen `taskLatestDeltaTimeUs` nie jemand setzt, also ist das
//!   Delta auf beiden Seiten 0. Die Knüppelkombinationen selbst sind in T-905
//!   gegen den C-Code nicht treibbar (siehe dort); hier läuft die
//!   Knüppelverarbeitung auf beiden Seiten mit Delta 0 mit.
//! - `tryArm()` erreicht im Oracle nie den Scharf-Zweig: Die Boot-
//!   Gyrokalibrierung läuft ohne Gyro-Task nie zu Ende, `CALIBRATING` bleibt
//!   gesetzt (wie in `tests/arm.rs` festgestellt). Der Host armt darum nie;
//!   das Scharfschalten selbst setzt der Test über die Flags auf beiden Seiten.
//! - `throttleRaised` bleibt falsch (nach dem Boot ohne `processRx`), dadurch
//!   bleiben in C die Blöcke für ALT_HOLD/POS_HOLD im Else-Zweig. GPS Rescue
//!   ist mit `test_config()` nicht konfiguriert (`gpsRescueIsConfigured()`
//!   falsch). Die M3-Modi (GPS Rescue, Höhen-/Positionshaltung, Autopilot,
//!   Start) setzt der Test darum auf beiden Seiten nicht; C würde die Bits
//!   im Else-Zweig löschen, Rust fasst sie nicht an (M3).
//! - Die Features AIRMODE und ANTI_GRAVITY sind ab Boot an und werden pro
//!   Schritt neu gewürfelt; TELEMETRY bleibt aus (Block entfällt hier).

use bf_config::gen_pg::{ArmingConfig, ModeActivationConditions};
use bf_config::pg::{self, Config};
use bf_core::modes::{ModeProcess, ModeResult, BEEPER_ARMED, BEEPER_CRASHFLIP_MODE};
use bf_core::rc_controls::{StickCommand, StickHost, Sticks};
use bf_core::rc_modes::{Conditions, Modes, MAX_MODE_ACTIVATION_CONDITION_COUNT};
use bf_flight::shared::{arming, feature, mode, sensor, BoxId, BoxMask, DisarmReason, Shared};
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// C: `failsafeState_t` (`src/main/flight/failsafe.h:85`), Layout wie in
/// `tests/rx_process.rs`; Enums sind u8 (`-fshort-enums`).
#[repr(C)]
#[derive(Clone, Copy)]
struct CFailsafeState {
    events: i16,
    monitoring: bool,
    active: bool,
    rx_data_failure_period: u32,
    rx_data_recovery_period: u32,
    valid_rx_data_received_at: u32,
    valid_rx_data_failed_at: u32,
    throttle_low_period: u32,
    landing_should_be_finished_at: u32,
    receiving_rx_data_period: u32,
    receiving_rx_data_period_preset: u32,
    phase: u8,
    rx_link_state: u8,
    box_failsafe_switch_was_on: bool,
}

const RX_LINK_UP: u8 = 1;

/// Flugmodus-Bits, die der Test setzen darf: entweder schreibt beide Seiten
/// sie in jedem Durchlauf neu (ANGLE, HORIZON, HEADFREE, PASSTHRU) oder
/// keine Seite fasst sie in `processRxModes` an (MAG, CHIRP, FAILSAFE,
/// AUTOPILOT, LAUNCH — deren Blöcke sind im Oracle-Ziel auskompiliert).
/// ALT_HOLD, POS_HOLD und GPS_RESCUE bleiben aus (M3, siehe Kopf).
const FM_SAFE: u16 = mode::ANGLE
    | mode::HORIZON
    | mode::MAG
    | mode::HEADFREE
    | mode::CHIRP
    | mode::PASSTHRU
    | mode::FAILSAFE
    | mode::AUTOPILOT
    | mode::LAUNCH;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn bit(&mut self) -> bool {
        self.next() & 1 == 1
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() as f32 / 18446744073709551616.0) * (hi - lo)
    }
}

/// `test_config()` plus Boxen auf den freien AUX-Kanälen 6..10, damit die
/// Vergleichsfolge auch HEADFREE, PASSTHRU, ANTIGRAVITY, HEADADJ und PREARM
/// über Schalter erreicht. Belegt ist AUX1..AUX5 durch `test_config()`.
fn test_cfg() -> Config {
    let mut cfg = test_config();
    let step = |us: u16| ((us - 900) / 25) as u8;
    for (i, (id, aux)) in [
        (BoxId::HeadFree as u8, 5u8),
        (BoxId::Passthru as u8, 6),
        (BoxId::AntiGravity as u8, 7),
        (BoxId::HeadAdj as u8, 8),
        (BoxId::Prearm as u8, 9),
    ]
    .into_iter()
    .enumerate()
    {
        let m = cfg.get_at_mut::<ModeActivationConditions>(6 + i);
        (
            m.modeId,
            m.auxChannelIndex,
            m.range_startStep,
            m.range_endStep,
        ) = (id, aux, step(1700), step(2100));
    }
    cfg
}

fn conditions_of(cfg: &Config) -> Conditions {
    let mut conditions: Conditions = [ModeActivationConditions {
        modeId: 0,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 0,
        modeLogic: 0,
        linkedTo: 0,
    }; MAX_MODE_ACTIVATION_CONDITION_COUNT];
    for (i, slot) in conditions.iter_mut().enumerate() {
        *slot = *cfg.get_at::<ModeActivationConditions>(i);
    }
    conditions
}

#[derive(Debug, PartialEq)]
enum Ev {
    TryArm,
    ResetTrying,
    Disarm(DisarmReason),
    Cmd(StickCommand),
}

/// Aufzeichnender `StickHost`. `try_arm` armt nie: Im Oracle erreicht C
/// `tryArm()` wegen der dauerhaften Boot-Kalibrierung nie den Scharf-Zweig
/// (siehe Kopf); das Scharfschalten setzt der Test über die Flags.
struct Host {
    ev: Vec<Ev>,
    receiving: bool,
}

impl StickHost for Host {
    fn try_arm(&mut self, _sh: &mut Shared) {
        self.ev.push(Ev::TryArm);
    }
    fn trying_to_arm(&self) -> bool {
        false
    }
    fn reset_trying_to_arm(&mut self) {
        self.ev.push(Ev::ResetTrying);
    }
    fn reset_arming_disabled(&mut self) {}
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        self.ev.push(Ev::Disarm(reason));
        // C: `disarm()` — die Flag-Wirkungen übernimmt `Shared::disarm`.
        sh.disarm(reason);
    }
    fn failsafe_receiving(&self) -> bool {
        self.receiving
    }
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        self.ev.push(Ev::Cmd(c));
    }
}

/// Beobachtete Zweige der Vergleichsfolge.
#[derive(Default, Debug)]
struct Seen {
    steps: u32,
    disarm_auto: u32,
    disarm_switch: u32,
    beep_armed: u32,
    silence: u32,
    crashflip_beep: u32,
    angle_on: u32,
    angle_failsafe: u32,
    horizon_on: u32,
    headfree_on: u32,
    passthru_on: u32,
    prearm_clear: u32,
    antigravity: u32,
    headfree_offset: u32,
    attitude_fast: u32,
}

/// Eingaben eines Vergleichsschritts; wird auf beiden Seiten gesetzt.
struct Inputs {
    advance_us: u32,
    rc_data: [f32; 18],
    arming_flags: u8,
    flight_mode: u16,
    features: u32,
    sensors: u32,
    failsafe_active: bool,
    receiving: bool,
    crash_flip: bool,
}

impl Inputs {
    fn idle() -> Self {
        Self {
            advance_us: 100_000,
            rc_data: [0.0; 18],
            arming_flags: 0,
            flight_mode: 0,
            features: 0,
            sensors: sensor::ACC,
            failsafe_active: false,
            receiving: true,
            crash_flip: false,
        }
    }
}

struct Harness {
    fc: Fc,
    cfg: Config,
    prm: extern "C" fn(u32),
    // Rust-Zustand
    sh: Shared,
    sticks: Sticks,
    modes: Modes,
    proc: ModeProcess,
    host: Host,
    disarm_at: u32,
    // gemeinsame Zeit und Würfel
    now_us: u64,
    rng: Rng,
    base_features: u32,
    arming_idx: usize,
    delay: u8,
    seen: Seen,
}

impl Harness {
    fn new(using_sticks: bool, seed: u64) -> Self {
        let cfg = test_cfg();
        let conditions = conditions_of(&cfg);
        let boot_delay = cfg.get::<ArmingConfig>().auto_disarm_delay;
        let fc = Fc::new();
        fc.boot(&cfg);

        // `currentTask` auf den RX-Task setzen, sonst liest
        // `getTaskDeltaTimeUs(TASK_SELF)` in `processRcStickPositions` auf NULL.
        // SAFETY: `getTask` aus tasks.c, `bf_current_task` aus dem Scheduler-Shim.
        unsafe {
            let get_task = fc.func::<extern "C" fn(u32) -> *mut core::ffi::c_void>("getTask");
            let set_cur = fc.func::<extern "C" fn(*mut core::ffi::c_void)>("bf_current_task");
            set_cur(get_task(7)); // TASK_RX
        }
        // SAFETY: Signatur aus core.c.
        let prm = unsafe { fc.func::<extern "C" fn(u32)>("processRxModes") };

        // Boot-Zustand von C übernehmen.
        let boot_features = fc.read::<u32>("runtimeFeatureMask");
        let base_features = boot_features
            & !(feature::AIRMODE | feature::ANTI_GRAVITY | feature::TELEMETRY | feature::GPS);
        let sensors = fc.read::<u32>("enabledSensors");
        let mask = fc.read::<u64>("rcModeActivationMask");
        let airmode = fc.read::<bool>("rc_modes.c:airmodeEnabled");
        let arming_flags = fc.read::<u8>("armingFlags");
        let flight_mode = fc.read::<u16>("flightModeFlags");
        let disarm_at = fc.read::<u32>("core.c:disarmAt");
        let rc_data = fc.read::<[f32; 18]>("rcData");
        let fs: CFailsafeState = fc.read("failsafe.c:failsafeState");
        let rx_receiving = fc.read::<bool>("rxSignalReceived");
        let arming_disabled = fc.arming_disable_flags();
        let boot_us = fc.time();

        let mut sh = Shared::new();
        sh.features = base_features;
        sh.sensors = sensors;
        sh.arming_flags = arming_flags;
        sh.arming_disabled = arming_disabled;
        sh.flight_mode = flight_mode;
        sh.boxes = BoxMask(mask);
        sh.airmode = airmode;
        sh.failsafe_active = fs.active;
        sh.rc_data = rc_data;
        sh.rx_receiving = rx_receiving;

        // C: `isUsingSticksToArm` steht in rc_controls.c und wird nur von
        // `rcControlsInit` gesetzt; der Test stellt ihn wie der Schalter es täte.
        fc.write::<bool>("rc_controls.c:isUsingSticksToArm", using_sticks);

        let arming_idx = pg::find(16).expect("armingConfig-PG");
        Self {
            fc,
            cfg,
            prm,
            sh,
            sticks: Sticks::new(using_sticks),
            modes: Modes::new(&conditions),
            proc: ModeProcess::new(),
            host: Host {
                ev: Vec::new(),
                receiving: fs.rx_link_state == RX_LINK_UP,
            },
            disarm_at,
            now_us: boot_us,
            rng: Rng(seed),
            base_features,
            arming_idx,
            delay: boot_delay,
            seen: Seen::default(),
        }
    }

    fn set_delay(&mut self, delay: u8) {
        if delay == self.delay {
            return;
        }
        self.cfg.get_mut::<ArmingConfig>().auto_disarm_delay = delay;
        assert!(
            self.fc.set_pg(16, self.cfg.bytes(self.arming_idx)),
            "armingConfig"
        );
        self.delay = delay;
    }

    /// Ein Vergleichsschritt: Eingaben auf beiden Seiten setzen, beide
    /// laufen lassen, Ausgaben vergleichen, Zweige zählen.
    fn step(&mut self, inp: &Inputs) -> ModeResult {
        let result = self.run_both(inp);
        self.compare(self.now_us as u32, inp, &result);
        self.count(inp, &result);
        result
    }

    /// Eingaben auf beiden Seiten setzen und beide laufen lassen, ohne
    /// zu vergleichen. Liefert das Rust-Ergebnis; die C-Ausgaben liest
    /// der Aufrufer über `self.fc`.
    fn run_both(&mut self, inp: &Inputs) -> ModeResult {
        self.now_us += u64::from(inp.advance_us);
        let now_us = self.now_us as u32;
        self.fc.set_time(self.now_us);

        // --- Eingaben auf die C-Seite ---
        self.fc.write("rcData", inp.rc_data);
        self.fc.write::<u8>("armingFlags", inp.arming_flags);
        self.fc.write::<u16>("flightModeFlags", inp.flight_mode);
        self.fc.write("runtimeFeatureMask", inp.features);
        self.fc.write("enabledSensors", inp.sensors);
        self.fc
            .write::<bool>("core.c:crashFlipModeActive", inp.crash_flip);
        let mut fs: CFailsafeState = self.fc.read("failsafe.c:failsafeState");
        fs.active = inp.failsafe_active;
        fs.rx_link_state = if inp.receiving { RX_LINK_UP } else { 0 };
        self.fc.write("failsafe.c:failsafeState", fs);

        // --- Eingaben auf die Rust-Seite ---
        self.sh.rc_data = inp.rc_data;
        self.sh.arming_flags = inp.arming_flags;
        self.sh.flight_mode = inp.flight_mode;
        self.sh.features = inp.features;
        self.sh.sensors = inp.sensors;
        self.sh.crash_flip = inp.crash_flip;
        self.sh.failsafe_active = inp.failsafe_active;
        self.host.receiving = inp.receiving;
        self.host.ev.clear();
        self.sh.beeper = 0;

        // --- C laufen lassen ---
        (self.prm)(now_us);

        // --- Rust laufen lassen; Delta ist auf beiden Seiten 0 (siehe Kopf) ---
        self.proc.run(
            &mut self.sh,
            &self.cfg,
            now_us,
            0,
            &mut self.sticks,
            &mut self.modes,
            &mut self.host,
            &mut self.disarm_at,
        )
    }

    fn compare(&self, now_us: u32, inp: &Inputs, result: &ModeResult) {
        let t = self.now_us;
        assert_eq!(
            self.fc.read::<u16>("flightModeFlags"),
            self.sh.flight_mode,
            "flightModeFlags bei now_us={t} (Eingaben: armed={:#x} fm={:#x} fs={} sens={:#x} feat={:#x} rc={:?})",
            inp.arming_flags,
            inp.flight_mode,
            inp.failsafe_active,
            inp.sensors,
            inp.features,
            &inp.rc_data[..14],
        );
        assert_eq!(
            self.fc.read::<u64>("rcModeActivationMask"),
            self.sh.boxes.0,
            "rcModeActivationMask bei now_us={t}"
        );
        assert_eq!(
            self.fc.read::<u8>("armingFlags"),
            self.sh.arming_flags,
            "armingFlags bei now_us={t}"
        );
        assert_eq!(
            self.fc.read::<u32>("core.c:disarmAt"),
            self.disarm_at,
            "disarmAt bei now_us={t}"
        );
        assert_eq!(
            self.fc.read::<bool>("core.c:armedBeeperOn"),
            self.proc.armed_beeper_on(),
            "armedBeeperOn bei now_us={t}"
        );
        assert_eq!(
            self.fc.read::<bool>("rc_modes.c:airmodeEnabled"),
            self.sh.airmode,
            "airmodeEnabled bei now_us={t}"
        );
        assert_eq!(
            self.fc.field("pidRuntime.antiGravityEnabled") != 0.0,
            result.anti_gravity,
            "antiGravityEnabled bei now_us={t}"
        );
        let _ = now_us;
    }

    fn count(&mut self, inp: &Inputs, result: &ModeResult) {
        let s = &mut self.seen;
        s.steps += 1;
        for ev in &self.host.ev {
            match ev {
                Ev::Disarm(DisarmReason::ThrottleTimeout) => s.disarm_auto += 1,
                Ev::Disarm(DisarmReason::Switch) => s.disarm_switch += 1,
                _ => {}
            }
        }
        if self.sh.beeper == BEEPER_ARMED {
            s.beep_armed += 1;
        }
        if self.sh.beeper == BEEPER_CRASHFLIP_MODE {
            s.crashflip_beep += 1;
        }
        if result.silence_beeper {
            s.silence += 1;
        }
        if self.sh.in_mode(mode::ANGLE) {
            s.angle_on += 1;
            if inp.failsafe_active
                && inp.sensors & sensor::ACC != 0
                && !self.sh.box_active(BoxId::Angle)
            {
                s.angle_failsafe += 1;
            }
        }
        if self.sh.in_mode(mode::HORIZON) {
            s.horizon_on += 1;
        }
        if self.sh.in_mode(mode::HEADFREE) {
            s.headfree_on += 1;
        }
        if self.sh.in_mode(mode::PASSTHRU) {
            s.passthru_on += 1;
        }
        if inp.arming_flags & arming::WAS_ARMED_WITH_PREARM != 0
            && !self.sh.box_active(BoxId::Prearm)
            && self.sh.arming_flags & arming::WAS_ARMED_WITH_PREARM == 0
        {
            s.prearm_clear += 1;
        }
        if result.anti_gravity {
            s.antigravity += 1;
        }
        if result.headfree_offset {
            s.headfree_offset += 1;
        }
        if result.attitude_fast {
            s.attitude_fast += 1;
        }
    }

    /// Würfelt die Eingaben eines Schritts in Phase B/C.
    fn random_inputs(&mut self, rc_data: [f32; 18], crash_flip: bool) -> Inputs {
        let mut arming_flags = 0u8;
        for bit in [
            arming::ARMED,
            arming::WAS_EVER_ARMED,
            arming::WAS_ARMED_WITH_PREARM,
        ] {
            if self.rng.bit() {
                arming_flags |= bit;
            }
        }
        let mut flight_mode = 0u16;
        for bit in [
            mode::ANGLE,
            mode::HORIZON,
            mode::MAG,
            mode::HEADFREE,
            mode::CHIRP,
            mode::PASSTHRU,
            mode::FAILSAFE,
            mode::AUTOPILOT,
            mode::LAUNCH,
        ] {
            if self.rng.bit() {
                flight_mode |= bit;
            }
        }
        debug_assert_eq!(flight_mode & !FM_SAFE, 0);
        let mut features = self.base_features;
        for bit in [
            feature::MOTOR_STOP,
            feature::F3D,
            feature::AIRMODE,
            feature::ANTI_GRAVITY,
            feature::INFLIGHT_ACC_CAL,
        ] {
            if self.rng.bit() {
                features |= bit;
            }
        }
        let mut sensors = 0u32;
        for bit in [sensor::GYRO, sensor::ACC, sensor::BARO, sensor::MAG] {
            if self.rng.bit() {
                sensors |= bit;
            }
        }
        let mut rc_data = rc_data;
        for ch in rc_data.iter_mut().take(4) {
            *ch = self.rng.f32_range(-1.2, 1.2);
        }
        Inputs {
            advance_us: self.rng.range(1, 40_000),
            rc_data,
            arming_flags,
            flight_mode,
            features,
            sensors,
            failsafe_active: self.rng.bit(),
            receiving: self.rng.bit(),
            crash_flip,
        }
    }
}

/// rcData für eine Schalterkombination: Knüppel und Gas neutral/unten,
/// AUX1..AUX10 nach `combo` (Bit i = AUX i+1, AUX2 separat über `aux2`).
/// Belegung: AUX1 ARM, AUX2 ANGLE/HORIZON, AUX3 AIRMODE, AUX4 FAILSAFE,
/// AUX5 CRASHFLIP, AUX6 HEADFREE, AUX7 PASSTHRU, AUX8 ANTIGRAVITY,
/// AUX9 HEADADJ, AUX10 PREARM.
fn switch_rc(combo: u32, aux2: f32) -> [f32; 18] {
    let mut rc = [0.0f32; 18];
    rc[3] = -1.0; // Gas unten
    for i in 0..9 {
        // AUX1, AUX3..AUX10 auf die Kanäle 4, 6..13
        let channel = if i == 0 { 4 } else { 5 + i };
        rc[channel] = if combo & (1 << i) != 0 { 1.0 } else { -1.0 };
    }
    rc[5] = aux2;
    rc
}

#[test]
fn matches_c_stick_arming() {
    let mut h = Harness::new(true, 0x930001);
    let motor_stop = h.base_features | feature::MOTOR_STOP;

    // --- Phase A: automatisches Entschärfen mit 0, 5 und 60 s ---
    // A1: Delay 0 — piept bei Gas unten, entschärft nie.
    h.set_delay(0);
    for _ in 0..40 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }
    assert_eq!(h.seen.disarm_auto, 0, "Delay 0 entschärft nie");
    assert!(h.seen.beep_armed > 0, "Delay 0 piept");

    // A2: Delay 5 s — erst unscharf (verlängert disarmAt), dann scharf und
    // Gas unten über die Frist hinaus.
    h.set_delay(5);
    for _ in 0..5 {
        let mut inp = Inputs::idle();
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }
    let before = h.seen.disarm_auto;
    for _ in 0..70 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }
    assert!(
        h.seen.disarm_auto > before,
        "Delay 5 s entschärft nach Ablauf"
    );

    // A3: Delay 60 s mit 500-ms-Schritten.
    h.set_delay(60);
    {
        let mut inp = Inputs::idle();
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0;
        h.step(&inp); // unscharf: disarmAt = now + 60 s
    }
    let before = h.seen.disarm_auto;
    for _ in 0..130 {
        let mut inp = Inputs::idle();
        inp.advance_us = 500_000;
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }
    assert!(
        h.seen.disarm_auto > before,
        "Delay 60 s entschärft nach Ablauf"
    );

    // A4: Gas hoch verlängert die Frist und schweigt den Pieper; dann
    // Guard-Varianten (3D, Airmode, Motor-Stop aus, unscharf).
    h.set_delay(5);
    {
        let mut inp = Inputs::idle();
        inp.features = motor_stop;
        h.step(&inp); // unscharf: disarmAt = now + 5 s
    }
    for _ in 0..5 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = 1.0; // Gas hoch
        h.step(&inp);
    }
    for _ in 0..3 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = -1.0; // Gas unten: piepen
        h.step(&inp);
    }
    let silence_before = h.seen.silence;
    for _ in 0..2 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.rc_data[3] = 1.0; // Gas hoch: verlängern + schweigen
        h.step(&inp);
    }
    assert!(
        h.seen.silence > silence_before,
        "Gas hoch schweigt den Pieper"
    );
    for features in [
        motor_stop | feature::F3D,
        motor_stop | feature::AIRMODE,
        h.base_features, // MOTOR_STOP aus
        motor_stop,      // unscharf
    ] {
        let mut inp = Inputs::idle();
        inp.arming_flags = if features == motor_stop {
            0
        } else {
            arming::ARMED
        };
        inp.features = features;
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }

    // --- Phase B: alle Schalterkombinationen ---
    // AUX2 ist dreiwertig (ANGLE hoch, HORIZON mittig, keins tief), die
    // übrigen neun Schalter binär: 3 * 512 Kombinationen mit je 3 Schritten.
    for aux2 in [-1.0f32, 0.0, 1.0] {
        for combo in 0..512u32 {
            let rc = switch_rc(combo, aux2);
            for _ in 0..3 {
                let delay = [0u8, 5, 60][h.rng.range(0, 2) as usize];
                h.set_delay(delay);
                let crash_flip = h.rng.bit();
                let inp = h.random_inputs(rc, crash_flip);
                h.step(&inp);
            }
        }
    }

    let s = &h.seen;
    println!("Stick-Arming: {s:?}");
    assert!(s.steps >= 4600, "Schritte: {}", s.steps);
    assert!(s.disarm_auto > 0, "automatisches Entschärfen gesehen");
    assert!(s.beep_armed > 0, "Piepen bei Gas unten gesehen");
    assert!(s.silence > 0, "Schweigen gesehen");
    assert!(s.crashflip_beep > 0, "Crashflip-Piepen gesehen");
    assert!(s.angle_on > 0, "ANGLE gesehen");
    assert!(s.angle_failsafe > 0, "ANGLE über Failsafe gesehen");
    assert!(s.horizon_on > 0, "HORIZON gesehen");
    assert!(s.headfree_on > 0, "HEADFREE gesehen");
    assert!(s.passthru_on > 0, "PASSTHRU gesehen");
    assert!(s.prearm_clear > 0, "PREARM-Flag-Löschung gesehen");
    assert!(s.antigravity > 0, "Anti-Gravity gesehen");
    assert!(s.headfree_offset > 0, "Headfree-Offset gesehen");
    assert!(s.attitude_fast > 0, "schnelle Lageberechnung gesehen");
}

#[test]
fn matches_c_switch_arming() {
    let mut h = Harness::new(false, 0x930002);
    let motor_stop = h.base_features | feature::MOTOR_STOP;

    // Gezielt: Entsichern per Schalter nach vier Aufrufen (rcDisarmTicks > 3).
    // Erst ARM an (Maske bekommt das Bit), dann ARM aus und scharf.
    {
        let mut inp = Inputs::idle();
        inp.features = motor_stop;
        inp.rc_data[4] = 1.0; // AUX1 = ARM an
        h.step(&inp);
    }
    let before = h.seen.disarm_switch;
    for _ in 0..8 {
        let mut inp = Inputs::idle();
        inp.arming_flags = arming::ARMED;
        inp.features = motor_stop;
        inp.receiving = true;
        inp.rc_data[4] = -1.0; // AUX1 = ARM aus
        inp.rc_data[3] = -1.0;
        h.step(&inp);
    }
    assert!(
        h.seen.disarm_switch > before,
        "Entsichern per Schalter nach vier Aufrufen"
    );

    // Zufallskombinationen im Schalter-Betrieb; crash_flip bleibt falsch,
    // weil C in `tryArm` über `updateArmingStatus` sonst selbst entschärfen
    // würde (Crashflip-Zweig), was der aufzeichnende Host nicht nachbildet.
    for combo in 0..256u32 {
        let rc = switch_rc(combo, if combo & 1 != 0 { 1.0 } else { -1.0 });
        for _ in 0..2 {
            let delay = [0u8, 5, 60][h.rng.range(0, 2) as usize];
            h.set_delay(delay);
            let inp = h.random_inputs(rc, false);
            h.step(&inp);
        }
    }

    let s = &h.seen;
    println!("Switch-Arming: {s:?}");
    assert!(s.steps >= 500, "Schritte: {}", s.steps);
    assert!(s.disarm_switch > 0, "Schalter-Entsichern gesehen");
    assert!(
        s.disarm_auto == 0,
        "Schalter-Betrieb entschärft nie automatisch"
    );
    assert!(s.angle_on > 0 && s.horizon_on > 0, "Modi gesehen");
}

// --- Rust-EinzelTests für Zweige, die der Oracle-Vergleich nicht erreicht ---

/// Rust-Seite ohne Oracle: Host, der alle Aufrufe aufzeichnet.
struct Rec {
    ev: Vec<Ev>,
}

impl StickHost for Rec {
    fn try_arm(&mut self, _sh: &mut Shared) {
        self.ev.push(Ev::TryArm);
    }
    fn trying_to_arm(&self) -> bool {
        false
    }
    fn reset_trying_to_arm(&mut self) {
        self.ev.push(Ev::ResetTrying);
    }
    fn reset_arming_disabled(&mut self) {}
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        self.ev.push(Ev::Disarm(reason));
        sh.disarm(reason);
    }
    fn failsafe_receiving(&self) -> bool {
        true
    }
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        self.ev.push(Ev::Cmd(c));
    }
}

struct Rig {
    cfg: Config,
    sh: Shared,
    sticks: Sticks,
    modes: Modes,
    proc: ModeProcess,
    host: Rec,
    disarm_at: u32,
}

impl Rig {
    fn new(using_sticks: bool) -> Self {
        let cfg = test_cfg();
        let conditions = conditions_of(&cfg);
        Self {
            cfg,
            sh: Shared::new(),
            sticks: Sticks::new(using_sticks),
            modes: Modes::new(&conditions),
            proc: ModeProcess::new(),
            host: Rec { ev: Vec::new() },
            disarm_at: 0,
        }
    }

    fn run(&mut self, now_us: u32, delta_us: i32) -> ModeResult {
        self.host.ev.clear();
        self.proc.run(
            &mut self.sh,
            &self.cfg,
            now_us,
            delta_us,
            &mut self.sticks,
            &mut self.modes,
            &mut self.host,
            &mut self.disarm_at,
        )
    }

    fn set_delay(&mut self, delay: u8) {
        self.cfg.get_mut::<ArmingConfig>().auto_disarm_delay = delay;
    }

    fn set_mixer(&mut self, mixer_mode: u8) {
        self.cfg
            .get_mut::<bf_config::gen_pg::MixerConfig>()
            .mixerMode = mixer_mode;
    }
}

/// Gas unten und alle Schalter aus; Knüppel mittig.
fn low_rc() -> [f32; 18] {
    let mut rc = [0.0f32; 18];
    rc[3] = -1.0;
    for ch in rc.iter_mut().skip(4) {
        *ch = -1.0;
    }
    rc
}

#[test]
fn auto_disarm_stick_mode_timing() {
    let mut rig = Rig::new(true);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.sensors = sensor::ACC;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();

    // Frist noch nicht abgelaufen: piept, entschärft nicht.
    rig.disarm_at = 1_000_000 + 5_000_000;
    let r = rig.run(1_000_000, 0);
    assert!(!rig
        .host
        .ev
        .contains(&Ev::Disarm(DisarmReason::ThrottleTimeout)));
    assert_eq!(rig.sh.beeper, BEEPER_ARMED);
    assert!(rig.proc.armed_beeper_on());
    assert!(!r.silence_beeper);
    assert!(rig.sh.armed());

    // Frist abgelaufen: entschärft.
    let r = rig.run(6_500_000, 0);
    assert!(rig
        .host
        .ev
        .contains(&Ev::Disarm(DisarmReason::ThrottleTimeout)));
    assert!(!rig.sh.armed());
    assert!(!rig.proc.armed_beeper_on());
    assert!(!r.silence_beeper, "Entschärfen schweigt nicht extra");
    assert_eq!(
        rig.sh.arming_flags & arming::WAS_EVER_ARMED,
        arming::WAS_EVER_ARMED
    );

    // Delay 0: entschärft nie, piept weiter.
    let mut rig = Rig::new(true);
    rig.set_delay(0);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.disarm_at = 0;
    rig.run(10_000_000, 0);
    assert!(rig.sh.armed());
    assert_eq!(rig.sh.beeper, BEEPER_ARMED);
    assert!(rig.proc.armed_beeper_on());
}

#[test]
fn auto_disarm_extend_and_silence() {
    let mut rig = Rig::new(true);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.disarm_at = 0;
    // Gas unten bei abgelaufener Frist würde entschärfen; erst piepen lassen.
    rig.disarm_at = 2_000_000 + 5_000_000;
    rig.run(2_000_000, 0);
    assert!(rig.proc.armed_beeper_on());

    // Gas hoch: Frist verlängern und schweigen.
    rig.sh.rc_data[3] = 1.0;
    let r = rig.run(3_000_000, 0);
    assert!(r.silence_beeper);
    assert!(!rig.proc.armed_beeper_on());
    assert_eq!(rig.disarm_at, 3_000_000 + 5_000_000);
    assert!(rig.sh.armed());

    // Guard falsch (hier: unscharf): Frist verlängern ohne Piepen.
    rig.sh.arming_flags = 0;
    let r = rig.run(4_000_000, 0);
    assert!(!r.silence_beeper);
    assert_eq!(rig.disarm_at, 4_000_000 + 5_000_000);
}

#[test]
fn auto_disarm_switch_mode_only_beeps() {
    let mut rig = Rig::new(false);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.disarm_at = 0;
    // Schalter-Betrieb: piept bei Gas unten, entschärft nie, Frist bleibt.
    let r = rig.run(10_000_000, 0);
    assert!(rig.sh.armed());
    assert_eq!(rig.sh.beeper, BEEPER_ARMED);
    assert!(rig.proc.armed_beeper_on());
    assert_eq!(
        rig.disarm_at, 0,
        "Schalter-Zweig verlängert die Frist nicht"
    );
    assert!(!r.silence_beeper);
    // Gas hoch: schweigt, Frist bleibt.
    rig.sh.rc_data[3] = 1.0;
    let r = rig.run(11_000_000, 0);
    assert!(r.silence_beeper);
    assert_eq!(rig.disarm_at, 0);
}

#[test]
fn auto_disarm_guard_blocks() {
    // Jeder Guard-Verletzer längt die Frist im Else-Zweig, statt zu piepen.
    for (features, armed, mixer, gps_rescue) in [
        (0u32, true, 3u8, false),                             // MOTOR_STOP aus
        (feature::MOTOR_STOP | feature::F3D, true, 3, false), // 3D
        (feature::MOTOR_STOP, false, 3, false),               // unscharf
        (feature::MOTOR_STOP, true, 8, false),                // Flying Wing
        (feature::MOTOR_STOP, true, 14, false),               // Airplane
        (feature::MOTOR_STOP, true, 24, false),               // Custom Airplane (isFixedWing)
        (feature::MOTOR_STOP, true, 3, true),                 // GPS Rescue aktiv
    ] {
        let mut rig = Rig::new(true);
        rig.set_delay(5);
        rig.set_mixer(mixer);
        rig.sh.features = features;
        rig.sh.arming_flags = if armed { arming::ARMED } else { 0 };
        if gps_rescue {
            rig.sh.flight_mode = mode::GPS_RESCUE;
        }
        rig.sh.rc_data = low_rc();
        rig.disarm_at = 0;
        let r = rig.run(1_000_000, 0);
        assert!(
            !rig.host
                .ev
                .contains(&Ev::Disarm(DisarmReason::ThrottleTimeout)),
            "Guard (features={features:#x} armed={armed} mixer={mixer} gps={gps_rescue})"
        );
        assert_eq!(
            rig.disarm_at,
            1_000_000 + 5_000_000,
            "Else-Zweig verlängert"
        );
        assert!(!rig.proc.armed_beeper_on());
        assert!(!r.silence_beeper);
    }
    // Airmode über die Box (aus der предыдущих Maske) sperrt ebenfalls.
    let mut rig = Rig::new(true);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.airmode = true;
    rig.sh.rc_data = low_rc();
    rig.disarm_at = 0;
    rig.run(1_000_000, 0);
    assert!(!rig
        .host
        .ev
        .contains(&Ev::Disarm(DisarmReason::ThrottleTimeout)));
    assert_eq!(rig.disarm_at, 1_000_000 + 5_000_000);
}

#[test]
fn auto_disarm_reads_previous_airmode() {
    // C liest `isAirmodeEnabled()` vor `updateActivatedModes`: Schaltet der
    // Airmode-Schalter in diesem Durchlauf erst ein, entschärft der alte
    // Zustand noch.
    let mut rig = Rig::new(true);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.sensors = sensor::ACC;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[6] = 1.0; // AUX3 = AIRMODE an (test_config: AUX3)
    rig.disarm_at = 0; // Frist abgelaufen
    rig.run(10_000_000, 0);
    assert!(
        rig.host
            .ev
            .contains(&Ev::Disarm(DisarmReason::ThrottleTimeout)),
        "alter Airmode-Zustand gilt noch in diesem Durchlauf"
    );
    assert!(rig.sh.airmode, "Airmode ist nach dem Durchlauf an");
}

#[test]
fn angle_horizon_and_attitude_fast() {
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;

    // ANGLE über Box.
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[5] = 1.0; // AUX2 hoch = ANGLE (test_config)
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::ANGLE));
    assert!(!rig.sh.in_mode(mode::HORIZON));
    assert!(r.attitude_fast);

    // HORIZON über Box (AUX2 mittig), ANGLE-Bedingung falsch.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[5] = 0.0; // AUX2 mittig = HORIZON (1300..1700)
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::HORIZON));
    assert!(!rig.sh.in_mode(mode::ANGLE));
    assert!(r.attitude_fast);

    // ANGLE-Bedingung wahr (Failsafe) sperrt HORIZON, auch mit HORIZON-Box.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;
    rig.sh.failsafe_active = true;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[5] = 0.0;
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::ANGLE), "Failsafe erzwingt ANGLE");
    assert!(!rig.sh.in_mode(mode::HORIZON));
    assert!(r.attitude_fast);

    // Ohne ACC kein ANGLE, kein HORIZON — auch nicht über Failsafe.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::GYRO;
    rig.sh.failsafe_active = true;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[5] = 1.0;
    let r = rig.run(1_000_000, 0);
    assert!(!rig.sh.in_mode(mode::ANGLE | mode::HORIZON));
    assert!(!r.attitude_fast);

    // LAG-Modus von außen gesetzt zählt für attitude_fast (C-Maske).
    let mut rig = Rig::new(true);
    rig.sh.flight_mode = mode::ALT_HOLD;
    let r = rig.run(1_000_000, 0);
    assert!(r.attitude_fast, "ALT_HOLD allein macht die Lage schnell");
}

#[test]
fn headfree_headadj_and_mixer() {
    // HEADFREE über Box mit ACC; HEADADJ meldet den Offset.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[9] = 1.0; // AUX6 = HEADFREE
    rig.sh.rc_data[12] = 1.0; // AUX9 = HEADADJ
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::HEADFREE));
    assert!(r.headfree_offset);

    // Ohne ACC und MAG bleibt der ganze Block aus.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::GYRO;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[9] = 1.0;
    rig.sh.rc_data[12] = 1.0;
    let r = rig.run(1_000_000, 0);
    assert!(!rig.sh.in_mode(mode::HEADFREE));
    assert!(!r.headfree_offset);

    // MAG allein reicht für den Block.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::MAG;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[9] = 1.0;
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::HEADFREE));
    assert!(!r.headfree_offset, "HEADADJ-Box ist aus");

    // GPS Rescue aktiv sperrt HEADFREE und HEADADJ.
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;
    rig.sh.flight_mode = mode::GPS_RESCUE;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[9] = 1.0;
    rig.sh.rc_data[12] = 1.0;
    let r = rig.run(1_000_000, 0);
    assert!(!rig.sh.in_mode(mode::HEADFREE));
    assert!(!r.headfree_offset);

    // Mischer-Verbot: FLYING_WING (8) und AIRPLANE (14) löschen HEADFREE,
    // CUSTOM_AIRPLANE (24) nicht — so steht es in C (core.c:1377).
    for (mixer, expect_headfree) in [(3u8, true), (8, false), (14, false), (24, true)] {
        let mut rig = Rig::new(true);
        rig.set_mixer(mixer);
        rig.sh.sensors = sensor::ACC;
        rig.sh.rc_data = low_rc();
        rig.sh.rc_data[9] = 1.0;
        rig.run(1_000_000, 0);
        assert_eq!(
            rig.sh.in_mode(mode::HEADFREE),
            expect_headfree,
            "Mixer {mixer}"
        );
    }
}

#[test]
fn passthru_antigravity_prearm_and_crashflip_beep() {
    let mut rig = Rig::new(true);
    rig.sh.sensors = sensor::ACC;
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[10] = 1.0; // AUX7 = PASSTHRU
    rig.sh.rc_data[11] = 1.0; // AUX8 = ANTIGRAVITY
    rig.sh.arming_flags = arming::WAS_ARMED_WITH_PREARM;
    rig.sh.crash_flip = true;
    let r = rig.run(1_000_000, 0);
    assert!(rig.sh.in_mode(mode::PASSTHRU));
    assert!(r.anti_gravity, "Anti-Gravity über Box");
    assert_eq!(rig.sh.beeper, BEEPER_CRASHFLIP_MODE);
    // PREARM-Box ist aus (AUX10 tief): Flag wird gelöscht.
    assert_eq!(rig.sh.arming_flags & arming::WAS_ARMED_WITH_PREARM, 0);

    // PREARM-Box an (AUX10 hoch): Flag bleibt.
    let mut rig = Rig::new(true);
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[13] = 1.0;
    rig.sh.arming_flags = arming::WAS_ARMED_WITH_PREARM;
    rig.run(1_000_000, 0);
    assert_eq!(
        rig.sh.arming_flags & arming::WAS_ARMED_WITH_PREARM,
        arming::WAS_ARMED_WITH_PREARM
    );

    // Anti-Gravity auch über das Feature.
    let mut rig = Rig::new(true);
    rig.sh.features = feature::ANTI_GRAVITY;
    let r = rig.run(1_000_000, 0);
    assert!(r.anti_gravity);
}

#[test]
fn paralyze_guard_skips_sticks() {
    // PARALYZE an und unscharf: die Knüppelverarbeitung läuft nicht.
    let mut rig = Rig::new(true);
    rig.sh.boxes.set(BoxId::Paralyze as u8, true);
    rig.sh.rc_data = low_rc();
    rig.run(1_000_000, 0);
    assert!(rig.host.ev.is_empty(), "Knüppel übersprungen");

    // Scharf: die Knüppelverarbeitung läuft (hier: resetTryingToArm).
    let mut rig = Rig::new(true);
    rig.sh.boxes.set(BoxId::Paralyze as u8, true);
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.run(1_000_000, 0);
    assert!(rig.host.ev.contains(&Ev::ResetTrying));
}

#[test]
fn delta_reaches_sticks() {
    // Knüppel-Scharfschalten (Gas unten + Gier rechts): Der erste Aufruf
    // stellt die Stellung nur fest (rcDelayMs = 0), erst der zweite mit
    // gleichem Bild zählt das Delta auf die Haltezeit.
    let mut rig = Rig::new(true);
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[2] = 1.0; // Gier hoch
    rig.run(1_000_000, 0);
    assert!(
        !rig.host.ev.contains(&Ev::TryArm),
        "erste Feststellung zählt nicht"
    );
    rig.run(1_004_000, 600_000);
    assert!(
        rig.host.ev.contains(&Ev::TryArm),
        "Delta erreicht die Knüppel"
    );

    // Mit PARALYZE und unscharf passiert dasselbe nicht.
    let mut rig = Rig::new(true);
    rig.sh.boxes.set(BoxId::Paralyze as u8, true);
    rig.sh.rc_data = low_rc();
    rig.sh.rc_data[2] = 1.0;
    rig.run(1_000_000, 0);
    rig.run(1_004_000, 600_000);
    assert!(!rig.host.ev.contains(&Ev::TryArm));
}

// --- Tests der Gegenprüfung T-4930 ---

/// F-126, Überlauf der 32-Bit-Uhr: `disarmAt = now + delay` läuft über. C entschärft nach
/// 0,1 s statt nach 5 s, Rust hält die Frist ein.
#[test]
fn disarm_delay_holds_across_clock_wrap() {
    let mut h = Harness::new(true, 0x930006);
    h.set_delay(5);
    h.now_us = (1u64 << 32) - 2_000_000; // 2 s vor dem Überlauf
    h.fc.set_time(h.now_us);
    let start = h.now_us as u32;
    let disarm_at = start.wrapping_add(5_000_000);
    h.disarm_at = disarm_at;
    h.fc.write::<u32>("core.c:disarmAt", disarm_at);

    let mut inp = Inputs::idle();
    inp.advance_us = 100_000;
    inp.arming_flags = arming::ARMED;
    inp.features = h.base_features | feature::MOTOR_STOP;
    inp.rc_data = low_rc();
    h.run_both(&inp);
    assert_eq!(h.fc.read::<u8>("armingFlags") & arming::ARMED, 0, "C");
    assert!(h.sh.armed(), "Rust");
    assert_eq!(h.disarm_at, disarm_at);

    let mut rig = Rig::new(true);
    rig.set_delay(5);
    rig.sh.features = feature::MOTOR_STOP;
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data = low_rc();
    rig.disarm_at = disarm_at;
    for after in [100_000, 1_999_999, 2_000_000, 5_000_000] {
        rig.run(start.wrapping_add(after), 0);
        assert!(rig.sh.armed(), "nach {after} µs");
    }
    rig.run(start.wrapping_add(5_000_001), 0);
    assert!(!rig.sh.armed(), "Frist abgelaufen");
}

/// Dokumentierte Abweichung der Gegenprüfung T-4930 (Bericht
/// spec/evidence/review/T-930.md), kein Regime für künftigen Code:
/// C löscht die M3-Modus-Bits ALT_HOLD, POS_HOLD und GPS_RESCUE in
/// `processRxModes` (Else-Zweige ab core.c:1127/1269/1298), Rust fasst
/// sie nicht an (M3: „Betriebsart bleibt aus"). Folge im selben Aufruf:
/// C sieht GPS_RESCUE schon gelöscht und schaltet HEADFREE ein, Rust
/// lässt es aus; `attitude_fast` liest bei Rust das noch gesetzte
/// ALT_HOLD. Die Korrektur würde die Bestandstests
/// `headfree_headadj_and_mixer` und `angle_horizon_and_attitude_fast`
/// brechen und ist dem M3-Task vorbehalten. Dieser Test hält den
/// Beweis fest und muss bei der Auflösung von M3 angepasst werden.
#[test]
fn m3_mode_bits_diverge_from_c() {
    // a) Bits von außen gesetzt, keine Sensoren, unscharf:
    // C löscht alle drei, Rust behält sie.
    let mut h = Harness::new(true, 0x930003);
    let mut inp = Inputs::idle();
    inp.sensors = 0;
    inp.flight_mode = mode::ALT_HOLD | mode::POS_HOLD | mode::GPS_RESCUE;
    inp.rc_data = low_rc();
    let r = h.run_both(&inp);
    let m3 = mode::ALT_HOLD | mode::POS_HOLD | mode::GPS_RESCUE;
    assert_eq!(
        h.fc.read::<u16>("flightModeFlags") & m3,
        0,
        "C löscht die M3-Bits im Else-Zweig"
    );
    assert_eq!(h.sh.flight_mode & m3, m3, "Rust fasst die M3-Bits nicht an");
    assert!(
        r.attitude_fast,
        "Rust sieht das noch gesetzte ALT_HOLD, C hat es schon gelöscht"
    );

    // b) GPS_RESCUE gesetzt, HEADFREE-Box an, ACC vorhanden:
    // C löscht GPS_RESCUE vor dem Headfree-Block und schaltet HEADFREE ein.
    let mut h = Harness::new(true, 0x930004);
    let mut inp = Inputs::idle();
    inp.sensors = sensor::ACC;
    inp.flight_mode = mode::GPS_RESCUE;
    inp.rc_data = low_rc();
    inp.rc_data[9] = 1.0; // AUX6 = HEADFREE an
    let r = h.run_both(&inp);
    assert_eq!(
        h.fc.read::<u16>("flightModeFlags") & mode::HEADFREE,
        mode::HEADFREE,
        "C schaltet HEADFREE ein (GPS_RESCUE schon gelöscht)"
    );
    assert!(
        !h.sh.in_mode(mode::HEADFREE),
        "Rust lässt HEADFREE aus (GPS_RESCUE noch gesetzt)"
    );
    assert!(!r.headfree_offset, "Rust meldet keinen Headfree-Offset");
}
