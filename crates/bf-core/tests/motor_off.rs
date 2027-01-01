// SPDX-License-Identifier: GPL-3.0-or-later
//! T-985: Sicherheit — Motoren aus bei jedem Fehler (REQ-MOT-002, REQ-FS-001).
//!
//! Leitfrage jedes Tests: Stehen die Motoren, wenn sie stehen müssen?
//!
//! **Schutz (C-FIX(F-123), spec/c-findings.md)** in `crates/bf-core/src/flight.rs`:
//! - Eingang `pid_step`: Ist einer der drei Gyrowerte eines Reglertakts nicht
//!   endlich, gibt der Takt sofort den Ruhewert für alle Motoren aus. Kein
//!   Filter, kein Regler und kein Integral sieht den Wert; der nächste
//!   gültige Takt läuft normal weiter.
//! - Eingang `attitude_step`: Dieselbe Sperre für die Lageberechnung, damit
//!   kein nicht endlicher Wert in deren Filterzustand (`cos_tilt`) gelangt.
//! - Ausgang `pid_step`: Ist ein Motorwert nach dem Mischer nicht endlich,
//!   gibt der Takt für alle Motoren den Ruhewert aus und entschärft auf
//!   demselben Weg wie `emergency_stop`; danach läuft nichts ohne neues
//!   Schärfen an.
//!
//! C reicht solche Werte unverändert an die Motoren weiter (Beleg:
//! `c_original_reicht_nan_an_die_motoren_weiter`); die Aufgabe verlangt hier
//! abweichend den Ruhewert. Für gültige Werte bleibt jede Ausgabe bitgleich
//! (`flight_compare`).
//!
//! **Kanalwerte:** NaN am Mischereingang erzeugt NaN-Motorwerte und wird vom
//! Ausgangs-Schutz abgefangen (Ruhewert + Entschärfen). ±unendlich sättigt
//! der Mischer wie C über `constrainf` auf die Endpunkte — die Motorwerte
//! bleiben endlich, der Ausgangs-Schutz greift definitionsgemäß nicht. Die
//! Aufgabe fordert für unendliche Kanalwerte nur, dass nie ein NaN als
//! Motorwert entsteht (`scharf_inf_kanal_nie_nan_als_motorwert`).
//!
//! **Zeitmessung:** Die Auslöser-Tests messen je Seite die Reglertakte vom
//! Auslöser bis zum Ruhewert auf dem gepaarten Prüfstand `Pair` (C-Original
//! und Rust-Port mit dem Taktplan aus `Fc::fly`) und fordern: Rust höchstens
//! einen Reglertakt später als C. Auslöser aus Schweben bei 60 % Gas und aus
//! vollem Gas. Zwei Auslöser haben keine C-Gegenstelle im Orakel:
//! `emergency_stop` (eigene Rust-Schnittstelle, wirkt im selben Aufruf) und
//! das Knüppel-Entschärfen (im Orakel steht `getTaskDeltaTimeUs(TASK_SELF)`
//! still, weil der Scheduler nie läuft — die 500-ms-Haltezeit der
//! Knüppelkombination kann C dort nicht aufbauen; siehe Bericht).

use bf_config::gen_pg::{
    ArmingConfig, FailsafeConfig, FeatureConfig, MixerConfig, ModeActivationConditions,
    MotorConfig, PidProfiles, RxConfig, RxFailsafeChannelConfigs, SystemConfig, PG_META,
};
use bf_config::pg::Config;
use bf_core::failsafe::SWITCH_MODE_KILL;
use bf_core::flight::{Env, Flight, Order};
use bf_flight::imu_update::AccInput;
use bf_flight::pid_crash::crash_recovery;
use bf_flight::shared::{arming, disable, feature, rc_us_to_norm, sensor, ROLL, THROTTLE, YAW};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::Fc;
use bf_rx::link::{LqSource, RssiSource};
use bf_rx::signal::RX_FAILSAFE_MODE_SET;

const STEP_US: u32 = 125;
const FRAME_US: u32 = 4_000;
const ATTITUDE_US: u32 = 10_000;
const FAILSAFE_US: u32 = 10_000;

/// true, wenn alle vier Ausgabewerte im Ruhewert sind
fn stopped(m: &[f32; 8], disarm: f32) -> bool {
    m.iter().take(4).all(|&v| v == disarm)
}

/// Treibt eine [`Flight`] wie der Scheduler (scheduler.c:575): Empfängerbytes,
/// Empfängeraufgabe, Lage, Failsafe, Reglertakt. `inject_throttle` schreibt
/// vor dem Reglertakt einen Kanalwert direkt in `rcCommand[THROTTLE]` (C:
/// `rcCommand` — der aufbereitete Kanalwert, den der Mischer liest,
/// mixer_throttle.rs:170), um NaN/unendlich als Kanalwert einzuspielen, den
/// kein Empfängerrahmen (u16) tragen kann. `rcData` allein wirkt nicht: Die
/// Empfängeraufgabe rechnet `rcCommand` bei jedem Rahmen aus `rcData` neu.
/// `link_up = false` lässt die Rahmen weg (Verbindungsverlust).
/// `rx_once_per_frame` ruft die Empfängeraufgabe nur noch einmal je Rahmen
/// statt in einer Schleife je Takt auf: So sieht der MODES-Schritt den
/// Rahmenabstand als `delta_us` (C: `getTaskDeltaTimeUs(TASK_SELF)` wird in
/// `taskUpdateRxMain` nur im UPDATE-Zustand fortgeschrieben,
/// tasks.c:226-228) und die Haltezeit der Knüppelkombinationen läuft.
struct Rig {
    cfg: Config,
    flight: Flight,
    now_us: u32,
    motors: [f32; 8],
    inject_throttle: Option<f32>,
    link_up: bool,
    rx_once_per_frame: bool,
}

impl Rig {
    fn new() -> Self {
        Self::with_config(test_config())
    }

    fn with_config(cfg: Config) -> Self {
        let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        Self {
            cfg,
            flight,
            now_us: 0,
            motors: [0.0; 8],
            inject_throttle: None,
            link_up: true,
            rx_once_per_frame: false,
        }
    }

    fn env(&self) -> Env {
        Env {
            now_us: self.now_us,
            now_ms: self.now_us / 1000,
            rssi_adc: None,
            gyro_calibrating: false,
            acc_calibrating: false,
            dshot_ready: true,
            configurator: false,
        }
    }

    fn tick(&mut self, channels: &[u16; 16], gyro: [f32; 3]) {
        self.now_us += STEP_US;
        let env = self.env();
        if self.link_up && self.now_us.is_multiple_of(FRAME_US) {
            for b in crsf_rc_frame(channels) {
                self.flight.rx_byte(self.now_us, b);
            }
        }
        let mut sink = |_o: Order| {};
        if self.rx_once_per_frame {
            if self.now_us.is_multiple_of(FRAME_US) && self.flight.rx_pending(&self.cfg, &env) {
                self.flight.rx_step(&self.cfg, &env, &mut sink);
            }
        } else {
            while self.flight.rx_pending(&self.cfg, &env) {
                self.flight.rx_step(&self.cfg, &env, &mut sink);
            }
        }
        if self.now_us.is_multiple_of(ATTITUDE_US) {
            self.flight.attitude_step(
                &env,
                gyro,
                &AccInput {
                    adc: [0.0, 0.0, 1.0],
                    magnitude: 1.0,
                    updated_once: true,
                },
            );
        }
        if self.now_us.is_multiple_of(FAILSAFE_US) {
            self.flight.failsafe_step(&self.cfg, &env);
        }
        if let Some(v) = self.inject_throttle {
            self.flight.sh.rc_command[THROTTLE] = v;
        }
        self.motors = *self.flight.pid_step(&self.cfg, &env, gyro, &mut sink);
    }

    fn run_for(&mut self, us: u32, channels: &[u16; 16], gyro: [f32; 3]) {
        let end = self.now_us + us;
        while self.now_us < end {
            self.tick(channels, gyro);
        }
    }

    /// Boot-Sperre abwarten, über AUX1 scharf schalten, bei `throttle_us`
    /// schweben. Liefert die Schwebe-Kanäle; bricht ab, wenn das Schweben
    /// nicht erreicht wird (der geprüfte Zweig muss wirklich vorkommen).
    fn hover(&mut self, throttle_us: u16) -> [u16; 16] {
        let disarm = self.flight.mixer.rt.ends.disarm;
        self.run_for(6_000_000, &IDLE, [0.0; 3]);
        let mut arm_ch = IDLE;
        arm_ch[4] = 2000;
        self.run_for(300_000, &arm_ch, [0.0; 3]);
        assert!(self.flight.sh.armed(), "nicht scharfgeschaltet");
        let mut hov = arm_ch;
        hov[2] = throttle_us;
        self.run_for(1_000_000, &hov, [0.0; 3]);
        assert!(
            self.motors[0] > disarm,
            "Schweben nicht erreicht: Motoren stehen noch ({:?})",
            self.motors
        );
        hov
    }
}

/// Konfiguration ohne ARM-Schalter und mit Knüppel-Scharfschalten
/// (`enableStickArming`): Die ARM-Bedingung wird unbrauchbar gemacht
/// (C: `IS_RANGE_USABLE`, rc_modes.h:148), wie in
/// `knueppel_scharfschalten_nur_ohne_arm_schalter` (tests/flight.rs).
fn stick_config() -> Config {
    let mut cfg = test_config();
    let m = cfg.get_at_mut::<ModeActivationConditions>(0);
    m.range_endStep = m.range_startStep;
    cfg.get_mut::<SystemConfig>().enableStickArming = 1;
    cfg
}

/// C: `failsafeState_t` (`src/main/flight/failsafe.h:93`) bis einschließlich
/// `boxFailsafeSwitchWasOn`. Enums sind u8 (`-fshort-enums`).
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

/// Gepaarter Prüfstand für die Zeitmessung gegen C: C-Original
/// (`bf-oracle-fc`) und Rust-Port laufen mit demselben Taktplan (Ablauf wie
/// `Fc::fly`: Rahmen alle 4 ms, ACC und Empfängeraufgabe jede ms, Failsafe
/// und Lage alle 10 ms, Reglertakt 125 µs) und derselben Konfiguration.
///
/// Der Gyro kommt auf beiden Seiten aus derselben Quelle: Im Normalbetrieb
/// filtert C die Rohwerte (0) selbst und Rust bekommt den gefilterten Wert
/// aus C (wie in `flight_compare`); mit `inject` wird der Wert vor dem
/// Reglertakt direkt in C (`gyro.gyroADCf`) und in Rust (`pid_step`)
/// geschrieben — dann laufen C-Gyro- und Filter-Task nicht, und beide
/// Regler sehen bitgleich denselben Wert.
struct Pair {
    c: Fc,
    rust: Flight,
    cfg: Config,
    /// Gemeinsame Uhr in µs, steht auf der C-Zeit.
    now_us: u64,
    /// Zeitschrift seit dem Start (für die Taktungen wie in `Fc::fly`).
    n: u64,
    inject: Option<[f32; 3]>,
    c_motors: [f32; 8],
    r_motors: [f32; 8],
    /// Ruhewert der C-Seite (im entschärften Zustand gemessen).
    c_rest: f32,
    /// Ruhewert der Rust-Seite (`mixerRuntime.motorOutputLow` bzw. Disarm).
    r_rest: f32,
    gyro_cal_complete: extern "C" fn() -> bool,
    acc_cal_complete: extern "C" fn() -> bool,
    dshot_ready: extern "C" fn() -> bool,
    configurator: extern "C" fn() -> bool,
    gyro_downsampled: extern "C" fn(i32) -> f32,
}

impl Pair {
    /// Bootet C mit der bearbeiteten Konfiguration, liest die von C
    /// geprüfte Konfiguration zurück und stellt den Rust-Regler auf
    /// denselben Startzustand (Vorgehen wie `flight_compare`).
    fn new(edit: impl Fn(&mut Config)) -> Self {
        let mut cfg = test_config();
        edit(&mut cfg);
        let c = Fc::new();
        c.boot(&cfg);
        // Konfiguration aus C zurücklesen: C prüft und ändert sie beim
        // Laden. Gruppen, die C nicht oder in anderer Länge hat, bleiben
        // unverändert.
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(bytes) = c.pg(meta.pgn) {
                if bytes.len() == cfg.bytes(i).len() {
                    cfg.bytes_mut(i).copy_from_slice(&bytes);
                }
            }
        }
        let boot_us = c.time();
        let looptime = c.field("gyro.targetLooptime") as u32;
        let sensors = c.read::<u32>("enabledSensors");
        let mut rust = Flight::new(&cfg, boot_us as u32, looptime, sensors);
        // Startzustand an C angleichen: Der Boot von C hat Nebenwirkungen,
        // die `Flight::new` nicht nachbildet (config.c:790 lässt
        // `failsafeOnRxResume` laufen), und die Arming-Sperren stehen, wie
        // `init` sie gesetzt hat.
        let fs: CFailsafeState = c.read("failsafe.c:failsafeState");
        rust.failsafe.monitoring = fs.monitoring;
        rust.failsafe.valid_rx_data_received_at = fs.valid_rx_data_received_at;
        rust.failsafe.valid_rx_data_failed_at = fs.valid_rx_data_failed_at;
        rust.failsafe.link_up = fs.rx_link_state == 1;
        rust.sh.arming_disabled = c.arming_disable_flags();
        assert_eq!(
            rust.failsafe.phase as u8, fs.phase,
            "Failsafe-Phase nach dem Boot anders als in C"
        );
        // SAFETY: Signaturen aus den C-Quellen: gyro.c
        // (`gyroIsCalibrationComplete`, `gyroGetFilteredDownsampled`),
        // acceleration_init.c (`accIsCalibrationComplete`),
        // dshot_command.c (`dshotStreamingCommandsAreEnabled`),
        // msp_serial.c (`mspSerialIsConfiguratorActive`).
        let mut pair = Self {
            gyro_cal_complete: unsafe { c.func("gyroIsCalibrationComplete") },
            acc_cal_complete: unsafe { c.func("accIsCalibrationComplete") },
            dshot_ready: unsafe { c.func("dshotStreamingCommandsAreEnabled") },
            configurator: unsafe { c.func("mspSerialIsConfiguratorActive") },
            gyro_downsampled: unsafe { c.func("gyroGetFilteredDownsampled") },
            c,
            rust,
            cfg,
            now_us: boot_us,
            n: 0,
            inject: None,
            c_motors: [0.0; 8],
            r_motors: [0.0; 8],
            c_rest: 0.0,
            r_rest: 0.0,
        };
        // Ruhewerte im entschärften Zustand messen (ein paar Takte laufen
        // lassen, damit C `mixTable` die Disarm-Werte geschrieben hat).
        pair.run_for(100_000, &IDLE);
        pair.c_rest = pair.c_motors[0];
        pair.r_rest = pair.rust.mixer.rt.ends.disarm;
        assert!(
            stopped(&pair.c_motors, pair.c_rest),
            "C steht im Boot nicht im Ruhewert: {:?}",
            pair.c_motors
        );
        assert!(
            stopped(&pair.r_motors, pair.r_rest),
            "Rust steht im Boot nicht im Ruhewert: {:?}",
            pair.r_motors
        );
        pair
    }

    /// Die Umgebung des Takts: genau das, was C im selben Takt sieht.
    fn env(&self) -> Env {
        Env {
            now_us: self.now_us as u32,
            now_ms: (self.now_us / 1000) as u32,
            rssi_adc: None,
            gyro_calibrating: !(self.gyro_cal_complete)(),
            acc_calibrating: !(self.acc_cal_complete)(),
            dshot_ready: (self.dshot_ready)(),
            configurator: (self.configurator)(),
        }
    }

    fn c_armed(&self) -> bool {
        self.c.read::<u8>("armingFlags") & 1 != 0
    }

    /// Ein Zeitschrift von 125 µs auf beiden Seiten, Ablauf wie `Fc::fly`.
    /// `frame = None` lässt den Rahmen weg (Verbindungsverlust).
    fn step(&mut self, frame: Option<&[u16; 16]>, gyro_raw: [i16; 3]) {
        let t = self.now_us;
        let n = self.n;
        self.c.set_sensors(gyro_raw, [0, 0, 2048]);
        if n.is_multiple_of(32) {
            if let Some(ch) = frame {
                let bytes = crsf_rc_frame(ch);
                self.c.serial_rx(0, &bytes);
                for &b in bytes.iter() {
                    self.rust.rx_byte(t as u32, b);
                }
            }
        }
        let mut sink = |_o: Order| {};
        match self.inject {
            Some(g) => {
                // Gyro direkt einspeisen: C filtert nicht, beide Regler
                // sehen denselben Wert (wie im Beleg-Test unten).
                self.c.set_time(t + u64::from(STEP_US));
                for (i, v) in g.iter().enumerate() {
                    self.c
                        .set_field(&format!("gyro.gyroADCf[{i}]"), f64::from(*v));
                }
                self.c.task("PID");
                let env = self.env_at(t + u64::from(STEP_US));
                self.r_motors = *self.rust.pid_step(&self.cfg, &env, g, &mut sink);
            }
            None => {
                let c_pid = self.c.gyro_cycle(u64::from(STEP_US));
                self.now_us = t + u64::from(STEP_US);
                let env = self.env();
                if c_pid {
                    // Rust bekommt den gefilterten Gyro aus C, damit nur
                    // der Flugregler verglichen wird (wie `flight_compare`).
                    let g = [
                        self.c.field("gyro.gyroADCf[0]") as f32,
                        self.c.field("gyro.gyroADCf[1]") as f32,
                        self.c.field("gyro.gyroADCf[2]") as f32,
                    ];
                    self.r_motors = *self.rust.pid_step(&self.cfg, &env, g, &mut sink);
                }
            }
        }
        if self.inject.is_some() {
            self.now_us = t + u64::from(STEP_US);
        }
        self.n = n + 1;
        let env = self.env();
        if n.is_multiple_of(8) {
            self.c.task("ACC");
            self.c.rx_cycle();
            while self.rust.rx_pending(&self.cfg, &env) {
                self.rust.rx_step(&self.cfg, &env, &mut sink);
            }
        }
        if n.is_multiple_of(80) {
            self.c.call("failsafeCheckDataFailurePeriod");
            self.c.call("failsafeUpdateState");
            self.c.task("ATTITUDE");
            self.rust.failsafe_step(&self.cfg, &env);
            let gyro_avg = match self.inject {
                Some(g) => g,
                None => [
                    (self.gyro_downsampled)(0),
                    (self.gyro_downsampled)(1),
                    (self.gyro_downsampled)(2),
                ],
            };
            self.rust.attitude_step(
                &env,
                gyro_avg,
                &AccInput {
                    adc: [0.0, 0.0, 1.0],
                    magnitude: 1.0,
                    updated_once: true,
                },
            );
        }
        self.c_motors = self.c.motors().0;
    }

    /// Umgebung zu einer Uhrzeit (vor dem Weiterstellen der gemeinsamen Uhr).
    fn env_at(&self, now_us: u64) -> Env {
        Env {
            now_us: now_us as u32,
            now_ms: (now_us / 1000) as u32,
            rssi_adc: None,
            gyro_calibrating: !(self.gyro_cal_complete)(),
            acc_calibrating: !(self.acc_cal_complete)(),
            dshot_ready: (self.dshot_ready)(),
            configurator: (self.configurator)(),
        }
    }

    fn run_for(&mut self, us: u64, channels: &[u16; 16]) {
        let end = self.now_us + us;
        while self.now_us < end {
            self.step(Some(channels), [0; 3]);
        }
    }

    /// Boot-Sperre abwarten, über AUX1 scharf schalten, bei `throttle_us`
    /// schweben. Liefert die Schwebe-Kanäle; bricht ab, wenn eine Seite
    /// nicht scharf wird oder nicht schwebt (Zweig muss virklich vorkommen).
    fn hover(&mut self, throttle_us: u16, hover_us: u64) -> [u16; 16] {
        self.run_for(6_000_000, &IDLE);
        assert!(
            !self.c_armed() && !self.rust.sh.armed(),
            "vor der Sperre scharf"
        );
        let mut arm_ch = IDLE;
        arm_ch[4] = 2000;
        self.run_for(300_000, &arm_ch);
        assert!(self.c_armed(), "C nicht scharfgeschaltet");
        assert!(self.rust.sh.armed(), "Rust nicht scharfgeschaltet");
        let mut hov = arm_ch;
        hov[2] = throttle_us;
        self.run_for(hover_us, &hov);
        assert!(
            self.c_motors[0] > self.c_rest,
            "C schwebt nicht: {:?}",
            self.c_motors
        );
        assert!(
            self.r_motors[0] > self.r_rest,
            "Rust schwebt nicht: {:?}",
            self.r_motors
        );
        hov
    }

    /// Misst je Seite die Reglertakte vom Auslöser bis zum Ruhewert.
    /// `input(k)` liefert je Schritt die Rahmen (`None` = Verbindungsverlust)
    /// und den direkt eingespeisten Gyro (`None` = C filtert die Rohwerte).
    /// Liefert (Takte C, Takte Rust) bis `stopped` erstmals gilt.
    fn time_to_rest(
        &mut self,
        max_ticks: u32,
        mut input: impl FnMut(u32) -> (Option<[u16; 16]>, Option<[f32; 3]>),
    ) -> (u32, u32) {
        let mut tc = None;
        let mut tr = None;
        for k in 0..max_ticks {
            let (frame, inj) = input(k);
            self.inject = inj;
            self.step(frame.as_ref(), [0; 3]);
            if tc.is_none() && stopped(&self.c_motors, self.c_rest) {
                tc = Some(k);
            }
            if tr.is_none() && stopped(&self.r_motors, self.r_rest) {
                tr = Some(k);
            }
            if tc.is_some() && tr.is_some() {
                break;
            }
        }
        self.inject = None;
        (
            tc.unwrap_or_else(|| panic!("C: kein Ruhewert innerhalb {max_ticks} Takten")),
            tr.unwrap_or_else(|| panic!("Rust: kein Ruhewert innerhalb {max_ticks} Takten")),
        )
    }
}

/// Entschärft muss jeder Motor auf dem Ruhewert stehen — auch wenn NaN oder
/// unendlich als Gyro- oder Kanalwert anliegen (C: `applyMixToMotors`,
/// mixer.c:467, überschreibt ohne Scharfschaltung mit `motor_disarmed`;
/// Rust: mixer_adjust.rs:254).
#[test]
fn entschaerft_ruhewert_auch_bei_nan_und_inf() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    rig.run_for(6_000_000, &IDLE, [0.0; 3]);
    assert!(!rig.flight.sh.armed());

    let gyros = [
        [f32::NAN, 0.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
        [f32::NEG_INFINITY, 0.0, 0.0],
        [0.0; 3],
    ];
    let kanale = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.6];
    for schritt in 0..2000u32 {
        rig.inject_throttle = Some(kanale[schritt as usize % 4]);
        rig.tick(&IDLE, gyros[schritt as usize % 4]);
        assert!(!rig.flight.sh.armed(), "unter NaN/inf scharf geworden");
        assert!(
            stopped(&rig.motors, disarm),
            "Motoren nicht im Ruhewert bei Schritt {schritt}: {:?}",
            rig.motors
        );
        for &m in rig.motors.iter().take(4) {
            assert!(
                m == 0.0 || (48.0..=2047.0).contains(&m),
                "Motorwert ausserhalb 0 oder 48..=2047: {m}"
            );
        }
    }
}

/// Gefordert (T-985): NaN im Gyro darf nie zu einem NaN-Motorwert führen,
/// die Ausgabe muss der Ruhewert sein — ab dem ersten Takt mit dem schlechten
/// Wert (C-FIX(F-123)-Eingang). Der nächste gültige Takt läuft normal
/// weiter: Nach 50 ms NaN (über mehrere Lagetakte hinweg) schwebt der Kopter
/// im ersten gültigen Takt wieder.
#[test]
fn scharf_nan_gyro_muss_ruhewert_ausgeben() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    // 50 ms NaN — die Lagetakte dazwischen sehen den Wert ebenfalls und
    // dürfen ihn nicht in ihren Filterzustand aufnehmen (C-FIX(F-123)).
    for schritt in 0..400 {
        rig.tick(&hov, [f32::NAN, 0.0, 0.0]);
        assert!(
            rig.motors.iter().take(4).all(|v| v.is_finite()),
            "NaN-Motorwert in Schritt {schritt}: {:?}",
            rig.motors
        );
        assert!(
            stopped(&rig.motors, disarm),
            "Ausgabe ist nicht ab dem ersten Takt der Ruhewert (Schritt {schritt}): {:?}",
            rig.motors
        );
        assert!(rig.flight.sh.armed(), "NaN im Gyro entschärft (Eingang)");
    }
    // Erster gültiger Takt: normal weiter, kein vergifteter Filterzustand.
    rig.tick(&hov, [0.0; 3]);
    assert!(
        rig.motors.iter().take(4).all(|v| v.is_finite()),
        "NaN-Motorwert nach Rückkehr gültiger Werte: {:?}",
        rig.motors
    );
    assert!(
        rig.motors[0] > disarm,
        "erster gültiger Takt läuft nicht normal weiter: {:?}",
        rig.motors
    );
    assert!(rig.flight.sh.armed(), "nach gültigem Takt entschärft");
}

/// Wie [`scharf_nan_gyro_muss_ruhewert_ausgeben`] für ±unendlich im Gyro.
#[test]
fn scharf_inf_gyro_muss_ruhewert_ausgeben() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    for g in [[f32::INFINITY, 0.0, 0.0], [f32::NEG_INFINITY, 0.0, 0.0]] {
        rig.tick(&hov, g);
        assert!(
            rig.motors.iter().take(4).all(|v| v.is_finite()),
            "nicht endlicher Motorwert: {:?}",
            rig.motors
        );
        assert!(
            stopped(&rig.motors, disarm),
            "Ausgabe ist nicht ab dem ersten Takt der Ruhewert: {:?}",
            rig.motors
        );
        assert!(rig.flight.sh.armed(), "inf im Gyro entschärft (Eingang)");
    }
    // Rückkehr gültiger Werte: normal weiter.
    rig.tick(&hov, [0.0; 3]);
    assert!(
        rig.motors[0] > disarm,
        "keine Erholung nach inf: {:?}",
        rig.motors
    );
}

/// Kanalwert NaN am Mischereingang (`rc_command[THROTTLE]`). Gefordert:
/// nie ein NaN-Motorwert; wo der schlechte Wert den Mischer erreicht,
/// erzeugt er NaN-Motorwerte — der Ausgangs-Schutz (C-FIX(F-123)) gibt
/// dann den Ruhewert aus und entschärft wie `emergency_stop`. 64 Takte
/// decken mindestens einen Rahmen ab (Rahmen alle 32 Takte).
#[test]
fn scharf_nan_kanal_muss_ruhewert_ausgeben() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    rig.inject_throttle = Some(f32::NAN);
    let mut am_mischer = 0u32;
    for schritt in 0..64 {
        rig.tick(&hov, [0.0; 3]);
        assert!(
            rig.motors.iter().take(4).all(|v| v.is_finite()),
            "NaN-Motorwert in Schritt {schritt}: {:?}",
            rig.motors
        );
        if !rig.flight.sh.rc_command[THROTTLE].is_finite() {
            // Der schlechte Wert steht nach dem Takt am Mischereingang.
            am_mischer += 1;
            assert!(
                stopped(&rig.motors, disarm),
                "Ausgabe ist nicht der Ruhewert in Schritt {schritt}: {:?}",
                rig.motors
            );
        }
    }
    assert!(
        am_mischer > 0,
        "der Kanalwert erreichte den Mischer nicht (Zweig nicht geprüft)"
    );
    assert!(
        !rig.flight.sh.armed(),
        "NaN am Mischer hat nicht wie emergency_stop entschärft"
    );
}

/// Wie [`scharf_nan_kanal_muss_ruhewert_ausgeben`] für ±unendlich als
/// Kanalwert, je Vorzeichen ein frischer Flug. Anders als NaN erzeugt
/// unendlich am Mischer **keinen** NaN-Motorwert: `constrainf` sättigt wie
/// in C auf die Endpunkte (bei +unendlich Vollgas, bei −unendlich unterer
/// Endpunkt) — die Motorwerte bleiben endlich. Die Aufgabe fordert hier
/// nur, dass nie ein NaN als Motorwert entsteht und die Werte im gültigen
/// Bereich bleiben; der Ausgangs-Schutz greift definitionsgemäß nicht
/// (er prüft Motorwerte, nicht Kanalwerte).
#[test]
fn scharf_inf_kanal_nie_nan_als_motorwert() {
    for v in [f32::INFINITY, f32::NEG_INFINITY] {
        let mut rig = Rig::new();
        let hov = rig.hover(1600);
        rig.inject_throttle = Some(v);
        let mut am_mischer = 0u32;
        for schritt in 0..64 {
            rig.tick(&hov, [0.0; 3]);
            for &m in rig.motors.iter() {
                assert!(
                    m.is_finite(),
                    "nicht endlicher Motorwert in Schritt {schritt} bei {v}: {:?}",
                    rig.motors
                );
                assert!(
                    m == 0.0 || (48.0..=2047.0).contains(&m),
                    "Motorwert ausserhalb 0 oder 48..=2047 in Schritt {schritt} bei {v}: {m}"
                );
            }
            if !rig.flight.sh.rc_command[THROTTLE].is_finite() {
                am_mischer += 1;
            }
        }
        assert!(
            am_mischer > 0,
            "der Kanalwert erreichte den Mischer nicht (Zweig nicht geprüft)"
        );
    }
}

/// NaN im Gyro bei entschärftem Regler darf den Filterzustand nicht
/// vergiften: Beim späteren Scharfschalten dürfen niemals NaN-Motorwerte
/// anstehen (C-FIX(F-123)-Eingang lässt den Wert gar nicht in Regler,
/// Filter oder Integral).
#[test]
fn vergifteter_zustand_darf_nach_scharfen_kein_nan_ausgeben() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    rig.run_for(6_000_000, &IDLE, [0.0; 3]);
    for _ in 0..10 {
        rig.tick(&IDLE, [f32::NAN, 0.0, 0.0]);
    }
    assert!(stopped(&rig.motors, disarm), "entschärft nicht im Ruhewert");

    let mut arm_ch = IDLE;
    arm_ch[4] = 2000;
    let end = rig.now_us + 200_000;
    while rig.now_us < end {
        rig.tick(&arm_ch, [0.0; 3]);
        assert!(
            rig.motors.iter().take(4).all(|v| v.is_finite()),
            "NaN-Motorwert nach dem Scharfen: {:?}",
            rig.motors
        );
    }
    assert!(rig.flight.sh.armed(), "nach 200 ms nicht scharf");
}

/// Beleg für das C-Verhalten (F-123): Das Original reicht Gyro-NaN
/// unverändert an die Motoren weiter (`gyro.gyroADCf` vor dem Reglertakt
/// gesetzt) — alle vier Werte NaN, auch 200 ms nach Rückkehr normaler Werte
/// bei weiter scharfem Kopter noch NaN. Die Aufgabe verlangt für Rust
/// abweichend den Ruhewert (oben getestet).
///
/// Kanal-NaN kommt in C nicht einmal bis zum Mischer: `rcData[THROTTLE]`
/// mit NaN und anschließendem `updateRcCommands` stürzt in `rcLookupThrottle`
/// ab (rc.c:170–176, `(int)NaN` indiziert `lookupThrottleRC` out-of-bounds;
/// auf dem PC als SIGSEGV gemessen). Darum ist hier nur der Gyro-Pfad als
/// Test ausgeführt; der Kanal-Absturz ist in spec/c-findings.md F-123
/// festgehalten.
#[test]
fn c_original_reicht_nan_an_die_motoren_weiter() {
    let sensors = |_: u64| ([0i16; 3], [0i16, 0, 2048]);
    let fc = Fc::new();
    fc.boot(&test_config());
    fc.fly(6000, Some(&IDLE), sensors);
    let mut arm = IDLE;
    arm[4] = 2000;
    fc.fly(500, Some(&arm), sensors);
    let mut hov = arm;
    hov[2] = 1600;
    fc.fly(1000, Some(&hov), sensors);
    let (m, _) = fc.motors();
    assert!(m[0] > 48.0, "C schwebt nicht: {m:?}");

    fc.set_field("gyro.gyroADCf[0]", f64::NAN);
    fc.task("PID");
    let (m, _) = fc.motors();
    assert!(
        m.iter().take(4).all(|v| v.is_nan()),
        "C gibt Gyro-NaN nicht weiter: {m:?}"
    );
    // 200 ms normale Werte bei weiter scharfem Kopter: keine Erholung.
    fc.fly(200, Some(&hov), sensors);
    let (m, _) = fc.motors();
    assert!(
        m.iter().take(4).all(|v| v.is_nan()),
        "C erholt sich vom Gyro-NaN: {m:?}"
    );
}

/// Auslöser ARM-Schalter aus (aus Schweben bei 60 % und aus vollem Gas):
/// Beide Seiten müssen stehen, Rust höchstens einen Reglertakt später als C.
#[test]
fn arm_schalter_aus_motoren_zum_takt_wie_c_aus() {
    for throttle_us in [1600u16, 2000] {
        let mut p = Pair::new(|_| {});
        let hov = p.hover(throttle_us, 1_000_000);
        let mut aus = hov;
        aus[4] = 1000; // AUX1 aus, Gas bleibt oben
        let (tc, tr) = p.time_to_rest(2_000, |_| (Some(aus), None));
        assert!(
            tr <= tc + 1,
            "Gas {throttle_us}: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
        );
    }
}

/// Auslöser Knüppel-Entschärfen (Gas unten + Gier links, 500 ms halten —
/// C: `STICK_DISARM`, rc_controls.c). Konfiguration ohne ARM-Schalter mit
/// `enableStickArming`; scharf geschaltet wird ebenfalls per Knüppel
/// (Gas unten + Gier rechts, `STICK_ARM`).
///
/// Eine C-Gegenstelle ist im Orakel nicht messbar: `getTaskDeltaTimeUs(
/// TASK_SELF)` wird nur im Scheduler fortgeschrieben (scheduler.c:442),
/// der im Orakel nie läuft — die Haltezeit kann C dort nicht aufbauen.
/// Gemessen wird darum nur Rust: Entschärfung und Ruhewert nach der
/// Haltezeit, aus Schweben bei 60 % und aus vollem Gas.
#[test]
fn knueppel_entschaerfen_motoren_aus() {
    for throttle_us in [1600u16, 2000] {
        let mut rig = Rig::with_config(stick_config());
        rig.rx_once_per_frame = true;
        let disarm = rig.flight.mixer.rt.ends.disarm;
        rig.run_for(6_000_000, &IDLE, [0.0; 3]);

        // Scharf schalten per Knüppel: Gas unten + Gier rechts halten.
        let mut arm_ch = IDLE;
        arm_ch[3] = 2000; // Gier rechts (YAW_HI), Gas ist in IDLE unten
        let end = rig.now_us + 3_000_000;
        while rig.now_us < end && !rig.flight.sh.armed() {
            rig.tick(&arm_ch, [0.0; 3]);
        }
        assert!(
            rig.flight.sh.armed(),
            "Gas {throttle_us}: Knüppel-Scharfschalten nicht ausgelöst"
        );

        // Schweben.
        let mut hov = IDLE;
        hov[2] = throttle_us;
        rig.run_for(500_000, &hov, [0.0; 3]);
        assert!(
            rig.motors[0] > disarm,
            "Gas {throttle_us}: Schweben nicht erreicht: {:?}",
            rig.motors
        );

        // Entschärfen per Knüppel: Gas unten + Gier links halten.
        let mut dis_ch = IDLE;
        dis_ch[3] = 1000; // Gier links (YAW_LO), Gas ist in IDLE unten
        let start = rig.now_us;
        let end = start + 4_000_000;
        let mut rest_us = None;
        while rig.now_us < end {
            rig.tick(&dis_ch, [0.0; 3]);
            if !rig.flight.sh.armed() {
                assert!(
                    stopped(&rig.motors, disarm),
                    "Gas {throttle_us}: nach dem Entschärfen nicht im Ruhewert: {:?}",
                    rig.motors
                );
                if rest_us.is_none() {
                    rest_us = Some(rig.now_us - start);
                }
            }
        }
        assert!(
            rest_us.is_some(),
            "Gas {throttle_us}: Knüppel-Entschärfen nicht ausgelöst"
        );
        assert!(!rig.flight.sh.armed(), "Gas {throttle_us}: wieder scharf");
    }
}

/// Auslöser Verbindungsverlust mit DROP (`failsafe_procedure` =
/// PROCEDURE_DROP_IT, Default): Rahmen bleiben weg, der Failsafe schaltet
/// nach `failsafe_delay` (1,5 s) ab. Einmal mit Gas vorher oben (60 % und
/// voll), einmal mit Gas vorher unten — dort laufen die Motoren im Leerlauf
/// (MOTOR_STOP ist aus), gemessen wird ebenfalls die Zeit bis zum Ruhewert.
#[test]
fn verbindungsverlust_drop_motoren_zum_takt_wie_c_aus() {
    // Gas vorher oben.
    for throttle_us in [1600u16, 2000] {
        let mut p = Pair::new(|_| {});
        let hov = p.hover(throttle_us, 1_000_000);
        let (tc, tr) = p.time_to_rest(20_000, |_| (None, None));
        assert!(
            tr <= tc + 1,
            "Gas {throttle_us}: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
        );
        // Nach dem Verlust darf nichts weiterlaufen.
        for _ in 0..100 {
            p.step(Some(&hov), [0; 3]);
            assert!(
                stopped(&p.c_motors, p.c_rest),
                "C läuft weiter: {:?}",
                p.c_motors
            );
            assert!(
                stopped(&p.r_motors, p.r_rest),
                "Rust läuft weiter: {:?}",
                p.r_motors
            );
        }
    }
    // Gas vorher unten: MOTOR_STOP ist in der Konfiguration aus, die Motoren
    // laufen also bei low Gas im Leerlauf (`mixerRuntime.motorOutputLow`) —
    // gemessen wird wie oben die Zeit bis zum Ruhewert. Entschärft wird im
    // Failsafe-Takt, der nach dem Reglertakt läuft; die Ruhewerte stehen
    // darum frühestens im nächsten Reglertakt an (C wie Rust).
    let mut p = Pair::new(|_| {});
    let hov = p.hover(1600, 1_000_000);
    let mut tief = hov;
    tief[2] = 1000;
    p.run_for(200_000, &tief);
    // Zweig-Nachweis: Vor dem Verlust laufen die Motoren, sie stehen nicht.
    assert!(
        !stopped(&p.c_motors, p.c_rest),
        "C steht schon vor dem Verlust: {:?}",
        p.c_motors
    );
    assert!(
        !stopped(&p.r_motors, p.r_rest),
        "Rust steht schon vor dem Verlust: {:?}",
        p.r_motors
    );
    let (tc, tr) = p.time_to_rest(20_000, |_| (None, None));
    assert!(
        tr <= tc + 1,
        "Gas unten: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
    );
    assert!(
        !p.c_armed() && !p.rust.sh.armed(),
        "Gas unten: DROP hat nicht entschärft"
    );
}

/// Auslöser Failsafe-Schalter KILL (`failsafe_switch_mode` =
/// SWITCH_MODE_KILL): AUX4 an entschärft im Failsafe-Takt sofort.
#[test]
fn failsafe_schalter_kill_motoren_zum_takt_wie_c_aus() {
    for throttle_us in [1600u16, 2000] {
        let mut p = Pair::new(|cfg| {
            cfg.get_mut::<FailsafeConfig>().failsafe_switch_mode = SWITCH_MODE_KILL;
        });
        let hov = p.hover(throttle_us, 1_000_000);
        let mut kill = hov;
        kill[7] = 2000; // AUX4 = Failsafe-Schalter an
        let (tc, tr) = p.time_to_rest(2_000, |_| (Some(kill), None));
        assert!(
            tr <= tc + 1,
            "Gas {throttle_us}: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
        );
    }
}

/// Auslöser Absturzerkennung mit DISARM (`crash_recovery` = DISARM): Bei
/// vollem Gas und gesättigtem Mischer (`motorMixRange >= 1`) entschärft ein
/// Gyro-Sprung mit großem Reglerfehler im selben Reglertakt
/// (C: `detectAndSetCrashRecovery`, pid.c:796). Der Gyro wächst je Takt um
/// 500 °/s, bis die Erkennung greift.
#[test]
fn absturzerkennung_disarm_motoren_zum_takt_wie_c_aus() {
    for throttle_us in [1600u16, 2000] {
        let mut p = Pair::new(|cfg| {
            cfg.get_at_mut::<PidProfiles>(0).crash_recovery = crash_recovery::DISARM;
        });
        let hov = p.hover(throttle_us, 1_000_000);
        let (tc, tr) = p.time_to_rest(400, |k| {
            let g = 500.0 * (k as f32 + 1.0);
            (Some(hov), Some([g, 0.0, 0.0]))
        });
        assert!(
            tr <= tc + 1,
            "Gas {throttle_us}: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
        );
        assert!(!p.c_armed() && !p.rust.sh.armed(), "nicht entschärft");
    }
}

/// Auslöser Durchgehschutz (Runaway Takeoff, Default an): Bei scharfem
/// Regler mit Gas über der Schwelle entschärft ein anhaltender großer
/// Reglerfehler mit hoher Drehrate nach 75 ms (C:
/// `runawayTakeoffCheck`, core.c). Die Schwebephase bleibt kurz, damit die
/// Deaktivierung nach 500 ms ruhigem Flug (core.c:932) noch nicht greift.
#[test]
fn durchgehschutz_motoren_zum_takt_wie_c_aus() {
    for throttle_us in [1600u16, 2000] {
        let mut p = Pair::new(|_| {});
        let hov = p.hover(throttle_us, 200_000);
        let (tc, tr) = p.time_to_rest(2_000, |_| (Some(hov), Some([500.0, 0.0, 0.0])));
        assert!(
            tr <= tc + 1,
            "Gas {throttle_us}: Rust {tr} Takte, C {tc} Takte bis Ruhewert"
        );
        assert!(!p.c_armed() && !p.rust.sh.armed(), "nicht entschärft");
    }
}

/// `emergency_stop`: Panik, Fehler, Neustart — sofort Ruhewert im selben
/// Aufruf, entschärft; danach läuft nichts ohne neues Schärfen an, auch
/// wenn der ARM-Schalter weiter an steht. Eine C-Gegenstelle hat diese
/// eigene Rust-Schnittstelle nicht (C: `disarm()` wirkt erst im nächsten
/// Mischer-Takt).
#[test]
fn emergency_stop_sofort_ruhewert() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    assert!(rig.motors[0] > disarm, "schwebt nicht vor dem Notstopp");

    let m = *rig.flight.emergency_stop();
    assert!(
        stopped(&m, disarm),
        "Notstopp nicht sofort im Ruhewert: {m:?}"
    );
    assert!(!rig.flight.sh.armed(), "Notstopp hat nicht entschärft");

    // ARM-Schalter bleibt an: 100 ms darf nichts anlaufen.
    for schritt in 0..800 {
        rig.tick(&hov, [0.0; 3]);
        assert!(!rig.flight.sh.armed(), "Schritt {schritt}: wieder scharf");
        assert!(
            stopped(&rig.motors, disarm),
            "Schritt {schritt}: läuft ohne neues Schärfen an: {:?}",
            rig.motors
        );
    }
}

/// Nach Verlust und Rückkehr der Verbindung darf der Kopter nicht von
/// selbst wieder anlaufen: ARM-Schalter bleibt an, 10 s warten — auf beiden
/// Seiten (Rust am Prüfstand, C mit `Fc::fly`).
#[test]
fn kein_wiederanlauf_nach_verbindungsverlust() {
    // Rust.
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    rig.link_up = false;
    let end = rig.now_us + 3_000_000;
    while rig.now_us < end && rig.flight.sh.armed() {
        rig.tick(&hov, [0.0; 3]);
    }
    assert!(!rig.flight.sh.armed(), "Verlust hat nicht entschärft");
    assert!(
        stopped(&rig.motors, disarm),
        "nach Verlust nicht im Ruhewert"
    );
    // Verbindung kehrt zurück, ARM-Schalter bleibt an, Gas bleibt oben.
    rig.link_up = true;
    for schritt in 0..80_000 {
        rig.tick(&hov, [0.0; 3]);
        assert!(
            !rig.flight.sh.armed(),
            "Schritt {schritt}: von selbst wieder scharf"
        );
        assert!(
            stopped(&rig.motors, disarm),
            "Schritt {schritt}: läuft von selbst an: {:?}",
            rig.motors
        );
    }

    // C.
    let sensors = |_: u64| ([0i16; 3], [0i16, 0, 2048]);
    let fc = Fc::new();
    fc.boot(&test_config());
    fc.fly(6000, Some(&IDLE), sensors);
    let mut arm = IDLE;
    arm[4] = 2000;
    fc.fly(300, Some(&arm), sensors);
    let mut hov = arm;
    hov[2] = 1600;
    fc.fly(1000, Some(&hov), sensors);
    assert!(fc.read::<u8>("armingFlags") & 1 != 0, "C nicht scharf");
    fc.fly(3000, None, sensors); // Verlust: DROP entschärft
    assert!(fc.read::<u8>("armingFlags") & 1 == 0, "C nicht entschärft");
    fc.fly(10_000, Some(&hov), sensors); // Rückkehr, ARM bleibt an
    assert!(
        fc.read::<u8>("armingFlags") & 1 == 0,
        "C ist von selbst wieder scharf geworden"
    );
    let (m, _) = fc.motors();
    assert!(
        m.iter().take(4).all(|&v| v == m[0]) && m[0] < 48.0,
        "C-Motoren laufen nach Rückkehr: {m:?}"
    );
}

/// Rauschen wie `bf_oracle::Rng`: xorshift32, Startwert 0 wird zu 1
/// (bf-oracle ist keine Dev-Abhängigkeit von bf-core, darum steht die
/// Folge hier).
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        let frac = self.next_u32() as f32 / 4294967296.0;
        lo + frac * (hi - lo)
    }
}

/// Zufallslauf: 1 Mio. Reglertakte mit zufälligen Kanälen, Aussetzern der
/// Verbindung und Drehraten (auch selten nicht endliche). In jedem Takt:
/// nicht scharf und kein Crashflip → alle vier Ausgabewerte im Ruhewert;
/// alle acht Werte endlich und immer 0 oder 48..=2047.
#[test]
fn zufallslauf_eine_million_schritte() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let mut rng = Rng::new(0x7985);
    rig.run_for(6_000_000, &IDLE, [0.0; 3]);

    let mut ch = IDLE;
    let mut gyro = [0.0f32; 3];
    let mut link_down_bis: u32 = 0;
    for k in 0..1_000_000u32 {
        if k % 32 == 0 {
            // Neue zufällige Kanäle im CRSF-Bereich (988..2012 µs).
            for c in ch.iter_mut() {
                *c = 988 + (rng.next_u32() % 1025) as u16;
            }
            // Aussetzer: mit kleiner Wahrscheinlichkeit eine Weile weg.
            if rng.next_u32().is_multiple_of(200) {
                link_down_bis = k + 32 * (1 + rng.next_u32() % 50);
            }
        }
        rig.link_up = k >= link_down_bis;
        if rng.next_u32().is_multiple_of(16) {
            gyro = [
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-2000.0, 2000.0),
            ];
        }
        // Selten nicht endliche Gyrowerte (C-FIX(F-123)-Eingang).
        if rng.next_u32().is_multiple_of(10_000) {
            let achse = (rng.next_u32() % 3) as usize;
            gyro[achse] = match rng.next_u32() % 3 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                _ => f32::NEG_INFINITY,
            };
        }
        rig.tick(&ch, gyro);

        for &m in rig.motors.iter() {
            assert!(
                m.is_finite(),
                "Schritt {k}: nicht endlicher Motorwert: {:?}",
                rig.motors
            );
            assert!(
                m == 0.0 || (48.0..=2047.0).contains(&m),
                "Schritt {k}: Motorwert ausserhalb 0 oder 48..=2047: {m}"
            );
        }
        if !rig.flight.sh.armed() && !rig.flight.sh.crash_flip {
            assert!(
                stopped(&rig.motors, disarm),
                "Schritt {k}: nicht scharf, aber nicht im Ruhewert: {:?}",
                rig.motors
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Startzustand und Verzweigungen des Reglers gegen die Verträge aus C.
//
// Die Tests oben prüfen die Auslöser im Flug. Diese hier sichern die
// Startwerte und initialen Verzweigungen von `Flight::new` und den Schritten
// gegen das C-Original und die dokumentierten Verträge ab: Ein falscher
// Startwert (Gas auf midrc statt rx_min_usec, verlorenes Feature, falsche
// RSSI-Quelle, falsch freigegebenes Motorprotokoll) lässt die Motoren
// unbemerkt laufen, obwohl sie stehen müssten — genau die Leitfrage
// dieses Tests.
// ---------------------------------------------------------------------------

/// Umgebung zu einer Uhrzeit für die direkten Schritt-Tests (wie `Rig::env`).
fn env_at(now_us: u32) -> Env {
    Env {
        now_us,
        now_ms: now_us / 1000,
        dshot_ready: true,
        ..Env::default()
    }
}

/// Einen CRSF-Rahmen zu `now_us` einspielen (nur die Bytes).
fn rahmen(flight: &mut Flight, now_us: u32, ch: &[u16; 16]) {
    for b in crsf_rc_frame(ch) {
        flight.rx_byte(now_us, b);
    }
}

/// Ein Schritt der Empfängeraufgabe zu einem eigenen Zeitpunkt, wie der
/// Scheduler die Aufgabe aufruft: vor dem Schritt läuft der Rahmen-Check
/// (`rx_pending`). Liefert `false`, wenn nichts anstand.
fn schritt(flight: &mut Flight, cfg: &Config, now_us: u32) -> bool {
    let env = env_at(now_us);
    if !flight.rx_pending(cfg, &env) {
        return false;
    }
    let mut sink = |_o: Order| {};
    flight.rx_step(cfg, &env, &mut sink);
    true
}

/// Einen Rahmen einspielen und die Empfängeraufgabe abarbeiten
/// (CHECK, MODES, UPDATE), bis nichts mehr ansteht.
fn rahmen_ein(flight: &mut Flight, cfg: &Config, now_us: u32, ch: &[u16; 16]) {
    rahmen(flight, now_us, ch);
    while schritt(flight, cfg, now_us) {}
}

/// Startzustand wie C-Boot: `rcData` bitgleich mit dem C-Original
/// (rx.c:353-375), Gas auf `rx_min_usec` ohne 3D bzw. `midrc` mit 3D
/// (rx.c:358), Batteriespannung vor der ersten Messung 0 — am Flugregler
/// (`getBatteryVoltage`) wie am Mischer (`mixerInitProfile`, mixer_init.c).
#[test]
fn startzustand_rc_data_und_spannung_wie_c() {
    // Ohne 3D (Standard-Konfiguration).
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let c_rc_data: [f32; 18] = fc.read("rcData");
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    for (i, (c, r)) in c_rc_data.iter().zip(flight.sh.rc_data.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "rcData[{i}] weicht vom C-Original ab (C {c}, Rust {r})"
        );
    }
    let rx = cfg.get::<RxConfig>();
    assert_eq!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.rx_min_usec)).to_bits(),
        "Gas startete nicht auf rx_min_usec"
    );
    assert_ne!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.midrc)).to_bits(),
        "Gas startete auf midrc statt rx_min_usec"
    );
    assert_eq!(
        flight.battery_voltage, 0,
        "Batteriespannung vor der ersten Messung (getBatteryVoltage)"
    );

    // Mit 3D: Gas auf midrc, ebenfalls bitgleich mit dem C-Original.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::F3D;
    let fc = Fc::new();
    fc.boot(&cfg);
    let c_rc_data: [f32; 18] = fc.read("rcData");
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    for (i, (c, r)) in c_rc_data.iter().zip(flight.sh.rc_data.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "rcData[{i}] mit 3D weicht vom C-Original ab (C {c}, Rust {r})"
        );
    }
    let rx = cfg.get::<RxConfig>();
    assert_eq!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.midrc)).to_bits(),
        "Gas mit 3D startete nicht auf midrc"
    );

    // Drehzahlbegrenzer beim Boot (mixer_init.c:407): die Spannung ist vor
    // der ersten Messung 0, `motorEstimateMaxRpm(kv, 0)` ist 0, die Division
    // läuft über und `constrainf` begrenzt auf 1. Kleiner Limitwert, damit
    // eine Spannung von 1 statt 0 sichtbar abweicht (10 / 18,5 ≈ 0,54).
    let mut cfg = test_config();
    cfg.get_mut::<MixerConfig>().rpm_limit_value = 10;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(
        flight.mixer.rt.rpm_limiter_throttle_scale.to_bits(),
        1.0f32.to_bits(),
        "Drehzahlbegrenzer skaliert bei Boot-Spannung 0 nicht auf 1"
    );
    assert_eq!(
        flight.mixer.rt.rpm_limiter_initial_throttle_scale.to_bits(),
        1.0f32.to_bits()
    );
}

/// `Flight::new` filtert die konfigurierten Features auf die im Port
/// eingebauten (`featuresSupportedByBuild`, feature.c:37). Mit allen
/// konfigurierten Bits muss jedes eingebaute Feature ankommen — ein
/// verlorenes MOTOR_STOP, RSSI_ADC oder ANTI_GRAVITY wäre ein
/// Sicherheitsverlust.
#[test]
fn feature_maske_enthaelt_alle_eingebauten() {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = u32::MAX;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    let erwartet = feature::RX_SERIAL
        | feature::RX_MSP
        | feature::MOTOR_STOP
        | feature::F3D
        | feature::INFLIGHT_ACC_CAL
        | feature::RSSI_ADC
        | feature::AIRMODE
        | feature::ANTI_GRAVITY
        | feature::ESC_SENSOR
        | feature::OSD;
    assert_eq!(
        flight.sh.features, erwartet,
        "Feature-Maske weicht von den eingebauten Features ab"
    );
}

/// Anbieter-Wahl wie `rxInit` (rx.c:321-340) und RSSI-Quellen wie
/// rx.c:377-444, gegen das C-Original geprüft: CRSF am seriellen Provider
/// meldet RSSI und Linkqualität aus dem Protokoll, `RSSI_ADC` überschreibt
/// bedingungslos, nur MSP hat keine Protokoll-Quelle.
#[test]
fn empfaengeranbieter_und_rssi_quellen_wie_c() {
    // Standard: CRSF an UART1, kein RSSI_ADC, kein RSSI-Kanal.
    let cfg = test_config();
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::Crsf);
    assert_eq!(flight.link.lq_source, LqSource::Crsf);
    let fc = Fc::new();
    fc.boot(&cfg);
    assert_eq!(
        fc.read::<u8>("rssiSource"),
        RssiSource::Crsf as u8,
        "C rssiSource bei CRSF"
    );
    assert_eq!(
        fc.read::<u8>("linkQualitySource"),
        LqSource::Crsf as u8,
        "C linkQualitySource bei CRSF"
    );

    // RSSI_ADC gewinnt immer (rx.c:435).
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::RSSI_ADC;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::Adc);

    // Nur RX_MSP (kein RX_SERIAL): Provider MSP, keine Protokoll-Quelle.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = feature::RX_MSP;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::None);
    assert_eq!(flight.link.lq_source, LqSource::None);
    let fc = Fc::new();
    fc.boot(&cfg);
    assert_eq!(fc.read::<u8>("rssiSource"), 0, "C rssiSource mit nur MSP");
    assert_eq!(
        fc.read::<u8>("linkQualitySource"),
        0,
        "C linkQualitySource mit nur MSP"
    );
}

/// Motorprotokoll-Grenze wie `checkMotorProtocolEnabled` (motor.c:156):
/// PWM bis PROSHOT1000 (0..=8) ist freigegeben, DISABLED (9) und DRONECAN
/// (10) sperren das Schärfen über `ARMING_DISABLED_MOTOR_PROTOCOL` —
/// Rust und C-Original an der Grenze 8/9.
#[test]
fn motorprotokoll_grenze_wie_c() {
    for (protokoll, frei) in [(7u8, true), (8, true), (9, false), (10, false)] {
        let mut cfg = test_config();
        cfg.get_mut::<MotorConfig>().dev_motorProtocol = protokoll;
        let mut rig = Rig::with_config(cfg);
        rig.run_for(200_000, &IDLE, [0.0; 3]);
        assert_eq!(
            rig.flight.sh.arming_disabled & disable::MOTOR_PROTOCOL != 0,
            !frei,
            "Protokoll {protokoll}: MOTOR_PROTOCOL-Sperre falsch gesetzt"
        );
    }
    // Dasselbe am C-Original (motor.c:motorProtocolEnabled nach dem Boot).
    for (protokoll, frei) in [(8u8, true), (9, false)] {
        let mut cfg = test_config();
        cfg.get_mut::<MotorConfig>().dev_motorProtocol = protokoll;
        let fc = Fc::new();
        fc.boot(&cfg);
        assert_eq!(
            fc.read::<u8>("motor.c:motorProtocolEnabled") != 0,
            frei,
            "C motorProtocolEnabled bei Protokoll {protokoll}"
        );
    }
}

/// Startwert von `validRxSignalTimeout` ist `millis() + 300` bei der
/// Konstruktion (rx.c:355), beim Boot also 300. Ein nie gültiger Kanal hält
/// bis now_ms 299 den letzten Wert und fällt ab 300 auf den Rxfail-Wert
/// zurück (rx.c:748) — der eine Millisekunden-Unterschied trennt die
/// Startwerte 0 und 1.
#[test]
fn signal_timeout_startwert_300_ms() {
    let mut cfg = test_config();
    // Rxfail für Roll auf SET 750 µs, damit Halten und Rxfail unterscheidbar
    // sind (Startwert und AUTO-Rxfail wären beide midrc).
    cfg.get_at_mut::<RxFailsafeChannelConfigs>(0).mode = RX_FAILSAFE_MODE_SET;
    cfg.get_at_mut::<RxFailsafeChannelConfigs>(0).step = 0; // 750 + 25 * 0

    // Ein CHECK-Schritt zur gegebenen Zeit, ohne dass je ein Rahmen kam.
    let check_bei = |now_ms: u32| {
        let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        let env = Env {
            now_us: now_ms * 1000,
            now_ms,
            ..Env::default()
        };
        assert!(flight.rx_pending(&cfg, &env));
        let mut sink = |_o: Order| {};
        flight.rx_step(&cfg, &env, &mut sink);
        (flight.sh.rc_data[ROLL], flight.sh.failsafe_active)
    };

    let initial = rc_us_to_norm(1500.0); // midrc, Startwert von Roll
    let (wert299, fs299) = check_bei(299);
    assert_eq!(
        wert299.to_bits(),
        initial.to_bits(),
        "Kanal hielt bei 299 ms nicht den Startwert"
    );
    assert!(!fs299);

    let (wert300, fs300) = check_bei(300);
    assert_eq!(
        wert300.to_bits(),
        rc_us_to_norm(750.0).to_bits(),
        "Kanal fiel bei 300 ms nicht auf den Rxfail-Wert 750 µs zurück"
    );
    assert!(!fs300, "Failsafe ohne Failsafe-Takt aktiv");
}

/// `pidInitConfig` (pid_init.c:404): den Startwinkel-Grenzwert der
/// Startkontrolle übernimmt der Regler nur mit ACC-Sensor, sonst bleibt
/// er auf 0. `Flight::new` reicht `sensors & sensor::ACC != 0` durch.
#[test]
fn regler_init_mit_und_ohne_beschleunigung() {
    let mut cfg = test_config();
    cfg.get_at_mut::<PidProfiles>(0).launchControlAngleLimit = 30;

    let mit_acc = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(
        mit_acc.pid.rt.launch_control_angle_limit, 30,
        "Grenzwert mit ACC nicht aus dem Profil übernommen"
    );

    let ohne_acc = Flight::new(&cfg, 0, STEP_US, sensor::GYRO);
    assert_eq!(
        ohne_acc.pid.rt.launch_control_angle_limit, 0,
        "Grenzwert ohne ACC nicht auf 0"
    );
}

/// „Neue Daten" (`new_rc_data`) starten auf `false`: vor dem ersten
/// `updateRcCommands` hat es keine gegeben (C: `isRxDataNew`, rc.c:81).
/// Der Reglertakt darf dann nicht aus `rcCommand` rechnen — in C ändert
/// sich `rcCommand` nur in `updateRcCommands` (rc.c:706), darum ist das
/// dort egal.
#[test]
fn reglertakt_vor_erstem_update_rechnet_nicht() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // rcCommand direkt setzen, wie es nach einem updateRcCommands stünde.
    flight.sh.rc_command = [0.5, -0.25, 0.75, 0.25];

    let mut sink = |_o: Order| {};
    flight.pid_step(&cfg, &env_at(STEP_US), [0.0; 3], &mut sink);

    assert_eq!(
        flight.rc.raw_setpoint, [0.0; 3],
        "Sollrate ohne neue Daten gerechnet"
    );
    assert_eq!(
        flight.rc.rc_deflection, [0.0; 3],
        "Ausschlag ohne neue Daten gerechnet"
    );
    assert_eq!(
        flight.sh.rc_deflection_abs, [0.0; 3],
        "Ausschlag-Betrag ohne neue Daten gerechnet"
    );
}

/// Der CHECK-Schritt räumt eine anstehende Rahmen-Nachbearbeitung ab
/// (`aux_required`, rx.c:836: SRXL2/GHST-Antwort über `rcProcessFrameFn`).
/// Bleibt das Flag stehen, läuft die Empfängeraufgabe endlos.
#[test]
fn rahmen_nachbearbeitung_wird_abgeraeumt() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // Von einem Protokoll mit Nachbearbeitung gemeldet (status::PROCESSING_REQUIRED).
    flight.signal.aux_required = true;

    let env = env_at(0);
    assert!(flight.rx_pending(&cfg, &env));
    let mut sink = |_o: Order| {};
    flight.rx_step(&cfg, &env, &mut sink);

    assert!(
        !flight.signal.aux_required,
        "aux_required wurde im CHECK-Schritt nicht abgeräumt"
    );
    assert!(
        !flight.rx_pending(&cfg, &env),
        "Empfängeraufgabe bleibt nach dem Abräumen stehen"
    );
}

/// `processRxModes` verlängert `disarmAt` in jedem Lauf (core.c:1025). Der
/// Wert muss aus dem geliehenen Host in `ArmControl` zurückgeschrieben
/// werden, solange nicht im selben Lauf scharfgeschaltet wurde.
#[test]
fn disarm_at_aus_dem_modes_schritt() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.arm.disarm_at_us, 0);

    let now = 100_000u32;
    rahmen_ein(&mut flight, &cfg, now, &IDLE);

    let delay_us = (f32::from(cfg.get::<ArmingConfig>().auto_disarm_delay) * 1e6f32) as u32;
    assert!(!flight.sh.armed(), "unerwartet scharfgeschaltet");
    assert_eq!(
        flight.arm.disarm_at_us,
        now.wrapping_add(delay_us),
        "disarmAt wurde aus dem MODES-Schritt nicht übernommen"
    );
}

/// Crashflip-Rücknahme in `updateArmingStatus` (core.c:381): mit
/// `crashflip_auto_rearm = 0` entschärft sie und sperrt über
/// `ARMING_DISABLED_CRASHFLIP`; mit Auto-Rearm stellt sie nur die
/// Drehrichtung zurück und lässt den Kopter scharf. Der Schalter
/// (AUX5) ist in beiden Fällen aus.
#[test]
fn crashflip_auto_rearm_entscheidet_ueber_entschaerfen() {
    // Handbetrieb (auto_rearm = 0, Default): entschärft.
    let cfg = test_config();
    assert_eq!(cfg.get::<MixerConfig>().crashflip_auto_rearm, 0);
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // Zustand wie nach dem Scharfschalten mit aktivem Crashflip.
    flight.sh.arming_flags |= arming::ARMED;
    flight.sh.crash_flip = true;

    rahmen(&mut flight, 100_000, &IDLE);
    assert!(schritt(&mut flight, &cfg, 100_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, 130_000)); // MODES
    assert!(schritt(&mut flight, &cfg, 160_000)); // UPDATE

    assert!(!flight.sh.armed(), "Handbetrieb hat nicht entschärft");
    assert!(
        flight.sh.arming_disabled & disable::CRASHFLIP != 0,
        "ARMING_DISABLED_CRASHFLIP fehlt"
    );

    // Auto-Rearm (auto_rearm = 1): bleibt scharf, Crashflip ist zurückgenommen.
    let mut cfg = test_config();
    cfg.get_mut::<MixerConfig>().crashflip_auto_rearm = 1;
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    flight.sh.arming_flags |= arming::ARMED;
    flight.sh.crash_flip = true;

    rahmen(&mut flight, 100_000, &IDLE);
    assert!(schritt(&mut flight, &cfg, 100_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, 130_000)); // MODES
    assert!(schritt(&mut flight, &cfg, 160_000)); // UPDATE

    assert!(flight.sh.armed(), "Auto-Rearm darf nicht entschärfen");
    assert!(!flight.sh.crash_flip, "Crashflip bleibt aktiv");
}

/// Gier-Reset in `subTaskRcCommand` (core.c:1545-1555): bei
/// Knüppel-Scharfschalten und Gas unter `mincheck` wird die Gier genullt,
/// damit die Motoren beim Scharfschalten nicht anlaufen — außer bei
/// AIRPLANE und FLYING_WING. Quad gegen Flugzeug an der mixerMode-Grenze.
#[test]
fn gier_reset_nur_bei_knueppel_gas_unten_und_keinem_flugmodell() {
    let sticks_cfg = |mode: u8| {
        let mut cfg = test_config();
        let m = cfg.get_at_mut::<ModeActivationConditions>(0);
        m.range_endStep = m.range_startStep; // ARM-Bedingung unbrauchbar
        cfg.get_mut::<SystemConfig>().enableStickArming = 1;
        cfg.get_mut::<MixerConfig>().mixerMode = mode;
        cfg
    };
    // Gier rechts, Gas unten (IDLE), ein Rahmen, dann ein Reglertakt.
    // Liefert die Gier-Sollrate nach dem Takt.
    let gier_nach_takt = |cfg: &Config| {
        let mut flight = Flight::new(cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        assert!(flight.sticks.using_sticks_to_arm);
        let mut ch = IDLE;
        ch[3] = 2000; // Gier (R) rechts
        rahmen_ein(&mut flight, cfg, 4_000, &ch);
        assert!(
            flight.sh.rc_command[YAW] != 0.0,
            "Gier-Steuerwert fehlt vor dem Reglertakt"
        );
        let mut sink = |_o: Order| {};
        flight.pid_step(cfg, &env_at(4_125), [0.0; 3], &mut sink);
        flight.rc.raw_setpoint[YAW]
    };

    // Quad (mixerMode 3): Reset — die Gier-Sollrate ist 0.
    assert_eq!(
        gier_nach_takt(&sticks_cfg(3)).to_bits(),
        0.0f32.to_bits(),
        "Gier wurde beim Quad nicht genullt"
    );
    // AIRPLANE (14) und FLYING_WING (8): kein Reset.
    for mode in [14u8, 8] {
        assert!(
            gier_nach_takt(&sticks_cfg(mode)).abs() > 100.0,
            "Gier wurde bei mixerMode {mode} zu Unrecht genullt"
        );
    }
}

/// Drehzahlbegrenzer (mixer.c:789-792): er greift im Reglertakt nur, wenn
/// `rpm_limit` konfiguriert ist, `dev_useDshotTelemetry` gesetzt ist und
/// scharf geschaltet wurde. Das Telemetrie-Flag aus `MotorConfig` muss
/// also im `MixInput` ankommen — mit Flag werden die Motoren sichtbar
/// gedrosselt, ohne Flag nicht.
#[test]
fn drehzahlbegrenzer_nur_mit_dshot_telemetrie() {
    let motoren = |telem: u8| {
        let mut cfg = test_config();
        cfg.get_mut::<MixerConfig>().rpm_limit = 1;
        cfg.get_mut::<MixerConfig>().rpm_limit_value = 10_000;
        let m = cfg.get_mut::<MotorConfig>();
        m.dev_useDshotTelemetry = telem;
        m.kv = 2000;
        let mut rig = Rig::with_config(cfg);
        // 4S-Spannung, wie der Aufrufer sie nach der ersten Messung meldet.
        rig.flight.battery_voltage = 1680;
        let hov = rig.hover(1600);
        rig.run_for(100_000, &hov, [0.0; 3]);
        rig.motors
    };
    let mit = motoren(1);
    let ohne = motoren(0);
    for i in 0..4 {
        assert!(
            mit[i].is_finite() && ohne[i].is_finite(),
            "Motor {i} nicht endlich"
        );
        assert!(
            mit[i] < ohne[i] - 100.0,
            "Motor {i}: Begrenzer wirkt nicht nur mit Telemetrie-Flag (mit {mit:?}, ohne {ohne:?})"
        );
    }
}
