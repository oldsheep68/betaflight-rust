// SPDX-License-Identifier: GPL-3.0-or-later
//! T-980: Vergleichsflüge gegen das C-Original (REQ-PID-001, REQ-FS-001).
//!
//! Sechs Flüge zu je 20 s mit 8 kHz Reglertakt: Dieselben Sensor- und
//! Funkdaten gehen durch das C-Original (`bf-oracle-fc`) und den Port
//! (`bf_core::flight::Flight`). Verglichen wird je Reglertakt: die vier
//! Motorwerte, `attitude`, `setpointRate`, `armingFlags`,
//! `armingDisableFlags`, `flightModeFlags` und die Failsafe-Phase.
//! Grenze: höchstens 1e-4 relative Abweichung bei den Gleitkommawerten,
//! die Zustände müssen gleich sein.
//!
//! Damit nur der Flugregler geprüft wird, bekommt die Rust-Seite ihre
//! Gyrowerte nach der Filterung aus C (`gyro.gyroADCf`,
//! `gyroGetFilteredDownsampled`) und die Beschleunigung aus `acc.accADC`;
//! die Umgebung (`Env`) spiegelt das, was C im selben Takt sieht. Die
//! Konfiguration wird nach `fc.boot` aus C zurückgelesen, weil C sie beim
//! Laden prüft und ändert. Der Ablauf je 125 µs folgt `Fc::fly`: Rohwerte
//! und Empfängerbytes zur Taktzeit, dann der Gyrotakt (GYRO, FILTER, PID),
//! jede Millisekunde ACC und Empfängeraufgabe, alle 10 ms Failsafe und
//! Lage — in derselben Reihenfolge auf beiden Seiten.
//!
//! Das Bewegungsmodell lässt die Drehrate den Motorwerten von C folgen
//! (Quad-X-Momente, Vorzeichen wie die Mischer-Tabelle `mixerQuadX`) und
//! leitet daraus mit eigener Lageintegration die Schwerkraft ab. Es rechnet
//! im ausgerichteten Frame von C (wie `gyroADCf`/`accADC`); die Rohwerte
//! entstehen über die an einem eigenen Fc gemessene Achsenabbildung
//! ([`measure_alignment`]), damit die Regelschleife unabhängig von der
//! Board-Ausrichtung gegenläufig schließt. Rauschen kommt aus einem
//! xorshift32 wie `bf_oracle::Rng` (bf-oracle ist keine Dev-Abhängigkeit
//! von bf-core, darum steht die Folge hier). Beide Seiten erhalten
//! dieselben Rohwerte.

use std::ffi::{c_char, CString};

use bf_config::gen_pg::{
    AdjustmentRanges, ControlRateProfiles, FailsafeConfig, ImuConfig, MixerConfig,
    ModeActivationConditions, PidProfiles, SystemConfig, PG_META,
};
use bf_config::pg::{find, Config};
use bf_core::failsafe::{Phase, PROCEDURE_AUTO_LANDING, PROCEDURE_DROP_IT};
use bf_core::flight::{ConfigChange, Env, Flight, Order};
use bf_flight::imu_update::AccInput;
use bf_flight::shared::{disable, mode};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::Fc;

/// Reglertakt 8 kHz.
const STEP_US: u64 = 125;
/// CRSF-Rahmen alle 4 ms (250 Hz), wie `Fc::fly` (n % 32).
const FRAME_STEPS: u64 = 32;
/// Empfängeraufgabe und ACC jede Millisekunde (n % 8).
const RX_STEPS: u64 = 8;
/// Failsafe und Lage alle 10 ms (n % 80).
const ATTITUDE_STEPS: u64 = 80;
/// Grenze aus der Aufgabe: höchstens 1e-4 relative Abweichung.
const MAX_REL_DEV: f32 = 1e-4;
/// Flugdauer je Flug.
const FLIGHT_US: u64 = 20_000_000;
/// Scharfschalten nach der Boot-Sperre (5 s) plus Reserve.
const ARM_AT_US: u64 = 6_000_000;

/// Rauschen wie `bf_oracle::Rng`: xorshift32, Startwert 0 wird zu 1.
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

/// Ein C-Flugcode und ein Rust-Flugregler mit gemeinsamer Uhr und
/// Konfiguration. `step` lässt beide einen Zeitschrift von 125 µs wie
/// `Fc::fly` laufen, `compare` vergleicht ihren Zustand.
struct Pair {
    c: Fc,
    rust: Flight,
    cfg: Config,
    /// Gemeinsame Uhr in µs, steht auf der C-Zeit.
    now_us: u64,
    /// Zeitschrift seit dem Start (für die Taktungen wie in `Fc::fly`).
    n: u64,
    motor_ptr: *const [f32; 8],
    attitude_ptr: *const [i16; 3],
    arming_flags_ptr: *const u8,
    flight_mode_ptr: *const u16,
    get_setpoint_rate: extern "C" fn(i32) -> f32,
    gyro_downsampled: extern "C" fn(i32) -> f32,
    failsafe_phase: extern "C" fn() -> u8,
    arming_disable_flags: extern "C" fn() -> u32,
    dshot_ready: extern "C" fn() -> bool,
    gyro_cal_complete: extern "C" fn() -> bool,
    acc_cal_complete: extern "C" fn() -> bool,
    configurator: extern "C" fn() -> bool,
    field_get: extern "C" fn(*const c_char, *mut f64) -> bool,
    f_gyro: [CString; 3],
    f_acc: [CString; 3],
    f_acc_mag: CString,
    f_acc_upd: CString,
    out_low: f32,
    out_high: f32,
    motor_count: usize,
    /// Gemessene Achsenabbildung des C-Gyros (ausgerichtet → roh).
    gyro_align: Alignment,
    /// Gemessene Achsenabbildung des C-Beschleunigungssensors.
    acc_align: Alignment,
    /// C: `mixerConfig()->yaw_motors_reversed` (mixer.h:96): `mixTable`
    /// negiert das Yaw-PidSum, solange das Flag nicht steht (mixer.c:737).
    yaw_reversed: bool,
    /// Aufträge `GyroCalibration` seit dem Start (dürfen nie vorkommen).
    cal_orders: u32,
    /// Aufträge `Stick` seit dem Start (dürfen nie vorkommen).
    stick_orders: u32,
}

impl Pair {
    /// Bootet C mit der bearbeiteten Konfiguration, liest die von C
    /// geprüfte Konfiguration zurück und stellt den Rust-Regler auf
    /// denselben Startzustand.
    fn new(edit: impl Fn(&mut Config)) -> Self {
        let mut cfg = test_config();
        edit(&mut cfg);
        let c = Fc::new();
        c.boot(&cfg);
        // Konfiguration aus C zurücklesen: C prüft und ändert sie beim
        // Laden. Gruppen, die C nicht oder in anderer Länge hat
        // (chip- oder ausstattungsabhängig, z. B. telemetryConfig),
        // bleiben unverändert.
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(bytes) = c.pg(meta.pgn) {
                if bytes.len() == cfg.bytes(i).len() {
                    cfg.bytes_mut(i).copy_from_slice(&bytes);
                }
            }
        }
        let boot_us = c.time();
        let target_looptime = c.field("gyro.targetLooptime") as u32;
        let sensors = c.read::<u32>("enabledSensors");
        let mut rust = Flight::new(&cfg, boot_us as u32, target_looptime, sensors);
        // Startzustand an C angleichen: Der Boot von C hat Nebenwirkungen,
        // die `Flight::new` nicht nachbildet — das Laden der Konfiguration
        // lässt `resumeRxSignal()` → `failsafeOnRxResume()` laufen
        // (config.c:790), und die Arming-Sperren stehen, wie `init` sie
        // gesetzt hat.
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
        // Achsenabbildung der Sensoren in C messen (eigener Fc mit
        // derselben Konfiguration), damit das Bewegungsmodell im
        // ausgerichteten Frame von C rechnen kann.
        let (gyro_align, acc_align) = measure_alignment(&cfg);
        // C: `mixerConfig()->yaw_motors_reversed` (mixer.h:96), aus der
        // zurückgelesenen Konfiguration (C hat sie beim Boot validiert).
        let yaw_reversed = cfg.get::<MixerConfig>().yaw_motors_reversed != 0;
        Self {
            // SAFETY: Signaturen aus den C-Quellen: rc.c (`getSetpointRate`),
            // gyro.c (`gyroGetFilteredDownsampled`, `gyroIsCalibrationComplete`),
            // failsafe.c (`failsafePhase`), runtime_config.c
            // (`getArmingDisableFlags`), dshot_command.c
            // (`dshotStreamingCommandsAreEnabled`), acceleration_init.c
            // (`accIsCalibrationComplete`), msp_serial.c
            // (`mspSerialIsConfiguratorActive`), shim/fields.c
            // (`bf_field_get`).
            get_setpoint_rate: unsafe { c.func("getSetpointRate") },
            gyro_downsampled: unsafe { c.func("gyroGetFilteredDownsampled") },
            failsafe_phase: unsafe { c.func("failsafePhase") },
            arming_disable_flags: unsafe { c.func("getArmingDisableFlags") },
            dshot_ready: unsafe { c.func("dshotStreamingCommandsAreEnabled") },
            gyro_cal_complete: unsafe { c.func("gyroIsCalibrationComplete") },
            acc_cal_complete: unsafe { c.func("accIsCalibrationComplete") },
            configurator: unsafe { c.func("mspSerialIsConfiguratorActive") },
            field_get: unsafe { c.func("bf_field_get") },
            motor_ptr: c.addr("motor").cast(),
            attitude_ptr: c.addr("attitude").cast(),
            arming_flags_ptr: c.addr("armingFlags").cast(),
            flight_mode_ptr: c.addr("flightModeFlags").cast(),
            f_gyro: [
                CString::new("gyro.gyroADCf[0]").unwrap(),
                CString::new("gyro.gyroADCf[1]").unwrap(),
                CString::new("gyro.gyroADCf[2]").unwrap(),
            ],
            f_acc: [
                CString::new("acc.accADC.v[0]").unwrap(),
                CString::new("acc.accADC.v[1]").unwrap(),
                CString::new("acc.accADC.v[2]").unwrap(),
            ],
            f_acc_mag: CString::new("acc.accMagnitude").unwrap(),
            f_acc_upd: CString::new("acc.isAccelUpdatedAtLeastOnce").unwrap(),
            out_low: c.field("mixerRuntime.motorOutputLow") as f32,
            out_high: c.field("mixerRuntime.motorOutputHigh") as f32,
            motor_count: c.field("mixerRuntime.motorCount") as usize,
            gyro_align,
            acc_align,
            yaw_reversed,
            cal_orders: 0,
            stick_orders: 0,
            c,
            rust,
            cfg,
            now_us: boot_us,
            n: 0,
        }
    }

    /// Feld aus C über `bf_field_get` (shim/fields.c).
    fn field(&self, name: &CString) -> f64 {
        let mut v = 0.0f64;
        let ok = (self.field_get)(name.as_ptr(), &mut v);
        assert!(ok, "Feld fehlt in shim/fields.c");
        v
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

    /// Motorwerte von C (`motor`, mixer.c:88).
    fn c_motors(&self) -> [f32; 8] {
        // SAFETY: Adresse von `motor` aus `new`, Typ wie in C.
        unsafe { *self.motor_ptr }
    }

    /// Ob in diesem Zeitschrift ein Rahmen dran ist (n % 32 wie `Fc::fly`).
    fn frame_due(&self) -> bool {
        self.n.is_multiple_of(FRAME_STEPS)
    }

    /// Ein Zeitschrift von 125 µs auf beiden Seiten, Ablauf wie `Fc::fly`:
    /// Rohwerte und Rahmen zur Zeit `t`, Gyrotakt (GYRO, FILTER, PID),
    /// jede ms ACC und Empfängeraufgabe, alle 10 ms Failsafe und Lage.
    fn step(&mut self, gyro: [i16; 3], acc: [i16; 3], frame: Option<&[u16; 16]>) {
        let t = self.now_us;
        assert_eq!(self.c.time(), t, "Uhren von C und Rust laufen auseinander");
        self.c.set_sensors(gyro, acc);
        if let Some(ch) = frame {
            let bytes = crsf_rc_frame(ch);
            self.c.serial_rx(0, &bytes);
            for &b in bytes.iter() {
                self.rust.rx_byte(t as u32, b);
            }
        }
        let c_pid = self.c.gyro_cycle(STEP_US);
        self.now_us += STEP_US;
        let env = self.env();
        // Aufträge zählen: Knüppelkombinationen und Gyro-Kalibrierung dürfen
        // in keinem Flug vorkommen. In C steht `getTaskDeltaTimeUs(TASK_SELF)`
        // im Orakel still auf 0 (der Shim aktualisiert die Task-Zeiten
        // nicht), in Rust läuft die echte Zeit — eine gehaltene
        // Knüppelkombination würde deshalb nur auf einer Seite auslösen.
        let (mut cal, mut stick) = (0u32, 0u32);
        let mut sink = |o: Order| match o {
            Order::GyroCalibration { .. } => cal += 1,
            Order::Stick(_) => stick += 1,
            _ => {}
        };
        if c_pid {
            // Reglertakt in Rust mit dem gefilterten Gyro aus C, damit nur
            // der Flugregler geprüft wird.
            let g = [
                self.field(&self.f_gyro[0]) as f32,
                self.field(&self.f_gyro[1]) as f32,
                self.field(&self.f_gyro[2]) as f32,
            ];
            self.rust.pid_step(&self.cfg, &env, g, &mut sink);
        }
        if self.n.is_multiple_of(RX_STEPS) {
            self.c.task("ACC");
            self.c.rx_cycle();
            while self.rust.rx_pending(&self.cfg, &env) {
                self.rust.rx_step(&self.cfg, &env, &mut sink);
                self.rust
                    .pilot_changes(&mut self.cfg, env.now_ms, &mut sink);
            }
        }
        if self.n.is_multiple_of(ATTITUDE_STEPS) {
            self.c.call("failsafeCheckDataFailurePeriod");
            self.c.call("failsafeUpdateState");
            self.c.task("ATTITUDE");
            self.rust.failsafe_step(&self.cfg, &env);
            let gyro_avg = [
                (self.gyro_downsampled)(0),
                (self.gyro_downsampled)(1),
                (self.gyro_downsampled)(2),
            ];
            let acc_in = AccInput {
                adc: [
                    self.field(&self.f_acc[0]) as f32,
                    self.field(&self.f_acc[1]) as f32,
                    self.field(&self.f_acc[2]) as f32,
                ],
                magnitude: self.field(&self.f_acc_mag) as f32,
                updated_once: self.field(&self.f_acc_upd) != 0.0,
            };
            self.rust.attitude_step(&env, gyro_avg, &acc_in);
        }
        self.cal_orders += cal;
        self.stick_orders += stick;
        self.n += 1;
    }

    /// Vergleicht den Zustand beider Seiten je Reglertakt. Liefert die
    /// größte relative Abweichung der Gleitkommawerte; bei
    /// Zustandsunterschieden oder zu großer Abweichung bricht er mit
    /// Zeitpunkt, Größe und beiden Werten ab.
    fn compare(&self) -> f32 {
        let c_motors = self.c_motors();
        // SAFETY: Adressen aus `new`, Typen wie in C (imu.c,
        // runtime_config.c); Funktionszeiger mit Signatur aus `new`.
        let (c_att, c_af, c_fm) = unsafe {
            (
                *self.attitude_ptr,
                *self.arming_flags_ptr,
                *self.flight_mode_ptr,
            )
        };
        let c_ad = (self.arming_disable_flags)();
        let c_ph = (self.failsafe_phase)();
        let c_sp = [
            (self.get_setpoint_rate)(0),
            (self.get_setpoint_rate)(1),
            (self.get_setpoint_rate)(2),
        ];
        let r_motors = self.rust.mixer.motor;
        let r_att = self.rust.sh.attitude;
        let r_sp = self.rust.sh.setpoint;
        let r_af = self.rust.sh.arming_flags;
        let r_fm = self.rust.sh.flight_mode;
        let r_ad = self.rust.sh.arming_disabled;
        let r_ph = self.rust.failsafe.phase as u8;
        let at = format!("bei {} µs (Schritt {})", self.now_us, self.n);
        assert_eq!(
            r_af, c_af,
            "armingFlags {at}: C {c_af:#04x}, Rust {r_af:#04x}"
        );
        assert_eq!(
            r_fm, c_fm,
            "flightModeFlags {at}: C {c_fm:#06x}, Rust {r_fm:#06x}"
        );
        assert_eq!(
            r_ad, c_ad,
            "armingDisableFlags {at}: C {c_ad:#x}, Rust {r_ad:#x}"
        );
        assert_eq!(
            r_ph, c_ph,
            "Failsafe-Phase {at}: C {c_ph}, Rust {r_ph} ({:?})",
            self.rust.failsafe.phase
        );
        assert_eq!(r_att, c_att, "Lage {at}: C {c_att:?}, Rust {r_att:?}");
        let mut dev = 0.0f32;
        for i in 0..self.motor_count {
            let d = rel_dev(r_motors[i], c_motors[i]);
            dev = dev.max(d);
            assert!(
                d <= MAX_REL_DEV,
                "Motor {i} {at}: C {}, Rust {}, relative Abweichung {d:e}",
                c_motors[i],
                r_motors[i]
            );
        }
        for i in 0..3 {
            let d = rel_dev(r_sp[i], c_sp[i]);
            dev = dev.max(d);
            assert!(
                d <= MAX_REL_DEV,
                "Sollrate {i} {at}: C {}, Rust {}, relative Abweichung {d:e}",
                c_sp[i],
                r_sp[i]
            );
        }
        dev
    }
}

/// Relative Abweichung mit C als Bezug; bei C == 0 muss Rust genau 0 sein.
fn rel_dev(rust: f32, c: f32) -> f32 {
    if c == 0.0 {
        if rust == 0.0 {
            0.0
        } else {
            f32::INFINITY
        }
    } else {
        (rust - c).abs() / c.abs()
    }
}

/// Gemessene Achsenabbildung eines Sensors in C:
/// `ausgerichtet = m · roh + base` (z. B. `gyroADCf` in °/s aus Rohcounts,
/// `accADC.v` in Counts). [`Alignment::to_raw`] rechnet die Umkehrung.
#[derive(Clone, Copy)]
struct Alignment {
    /// Inverse von `m`: `roh = m_inv · (ausgerichtet − base)`.
    m_inv: [[f32; 3]; 3],
    /// Offset in ausgerichteten Einheiten (Kalibrierung/Trims).
    base: [f32; 3],
}

impl Alignment {
    /// Rohwerte aus ausgerichteten Werten (Umkehrung der Abbildung).
    fn to_raw(self, aligned: [f32; 3]) -> [f32; 3] {
        let d = [
            aligned[0] - self.base[0],
            aligned[1] - self.base[1],
            aligned[2] - self.base[2],
        ];
        let mut raw = [0.0; 3];
        for (i, slot) in raw.iter_mut().enumerate() {
            *slot = self.m_inv[i][0] * d[0] + self.m_inv[i][1] * d[1] + self.m_inv[i][2] * d[2];
        }
        raw
    }
}

/// Invertiert eine 3×3-Matrix über die adjungierte Matrix.
fn inv3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    assert!(det.abs() > 1e-12, "Achsenabbildung nicht invertierbar");
    // Zeilen/Spalten außer j bzw. i, in aufsteigender Reihenfolge.
    const OTHER: [[usize; 2]; 3] = [[1, 2], [0, 2], [0, 1]];
    let mut inv = [[0.0; 3]; 3];
    for (i, row) in inv.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            let (r, c) = (OTHER[j], OTHER[i]);
            let minor = m[r[0]][c[0]] * m[r[1]][c[1]] - m[r[0]][c[1]] * m[r[1]][c[0]];
            *slot = (if (i + j) % 2 == 0 { minor } else { -minor }) / det;
        }
    }
    inv
}

/// Misst die Achsenabbildung von Gyro und Beschleunigungssensor an einem
/// eigenen Fc mit derselben Konfiguration; der Flug selbst bleibt
/// unberührt. Beide Sensoren werden so lange mit konstantem Rohwert
/// gefüttert, bis ihre Filter eingeschwungen sind, und dann gemittelt.
/// Die Gyro-Messung ist differentiell (nach abgeschlossener Kalibrierung),
/// damit kein Kalibrier-Offset hinein geht; bei der Acc liefert die
/// Ruhemessung den Offset (Trims).
fn measure_alignment(cfg: &Config) -> (Alignment, Alignment) {
    let c = Fc::new();
    c.boot(cfg);
    // SAFETY: Signatur aus gyro.c.
    let cal_done = unsafe { c.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete") };
    for _ in 0..30_000 {
        c.set_sensors([0, 0, 0], [0, 0, 0]);
        c.gyro_cycle(STEP_US);
        if cal_done() {
            break;
        }
    }
    assert!(cal_done(), "Gyro-Kalibrierung lief nicht ab");
    // Gemitteltes `gyroADCf` bei konstantem Rohwert (Filter eingeschwungen).
    let gyro_at = |raw: [i16; 3]| -> [f32; 3] {
        let mut sum = [0.0f64; 3];
        for n in 0..800 {
            c.set_sensors(raw, [0, 0, 0]);
            c.gyro_cycle(STEP_US);
            if n >= 600 {
                for (row, slot) in sum.iter_mut().enumerate() {
                    *slot += c.field(&format!("gyro.gyroADCf[{row}]"));
                }
            }
        }
        [
            (sum[0] / 200.0) as f32,
            (sum[1] / 200.0) as f32,
            (sum[2] / 200.0) as f32,
        ]
    };
    let base_g = gyro_at([0, 0, 0]);
    let mut m_g = [[0.0f32; 3]; 3];
    for axis in 0..3 {
        let mut raw = [0i16; 3];
        raw[axis] = 1640; // 100 °/s
        let avg = gyro_at(raw);
        for row in 0..3 {
            m_g[row][axis] = (avg[row] - base_g[row]) / 1640.0;
        }
    }
    // Gemitteltes `acc.accADC.v` bei konstantem Rohwert (ACC-Task 1 kHz).
    let acc_at = |raw: [i16; 3]| -> [f32; 3] {
        let mut sum = [0.0f64; 3];
        for n in 0..400 {
            c.set_sensors([0, 0, 0], raw);
            c.set_time(c.time() + 1000);
            c.task("ACC");
            if n >= 200 {
                for (row, slot) in sum.iter_mut().enumerate() {
                    *slot += c.field(&format!("acc.accADC.v[{row}]"));
                }
            }
        }
        [
            (sum[0] / 200.0) as f32,
            (sum[1] / 200.0) as f32,
            (sum[2] / 200.0) as f32,
        ]
    };
    let base_a = acc_at([0, 0, 0]);
    let mut m_a = [[0.0f32; 3]; 3];
    for axis in 0..3 {
        let mut raw = [0i16; 3];
        raw[axis] = 2048; // 1 g
        let avg = acc_at(raw);
        for row in 0..3 {
            m_a[row][axis] = (avg[row] - base_a[row]) / 2048.0;
        }
    }
    (
        Alignment {
            m_inv: inv3(m_g),
            base: base_g,
        },
        Alignment {
            m_inv: inv3(m_a),
            base: base_a,
        },
    )
}

/// Bewegungsmodell des Fluggeräts. Die Drehrate folgt den Motorwerten
/// von C (Quad-X-Momente), eine eigene Lageintegration liefert die
/// Schwerkraft für den Beschleunigungssensor. Gerechnet wird im
/// ausgerichteten Frame von C (wie `gyroADCf`/`accADC`); die Rohwerte
/// entstehen über die gemessene Achsenabbildung. Rauschen kommt aus
/// [`Rng`]. Beide Seiten bekommen dieselben Rohwerte.
struct Body {
    /// Drehrate in °/s im ausgerichteten Frame von C.
    rate: [f32; 3],
    /// Eigene Lage als Quaternion (w, x, y, z), Körper → Erde.
    quat: [f32; 4],
    /// Achsenabbildung des Gyros (ausgerichtet → roh).
    gyro_align: Alignment,
    /// Achsenabbildung des Beschleunigungssensors (ausgerichtet → roh).
    acc_align: Alignment,
    /// C: `yaw_motors_reversed`; bestimmt das Yaw-Moment-Vorzeichen.
    yaw_reversed: bool,
}

/// C: virtueller Beschleunigungssensor 2048 je g (`bf_acc_scale`).
const ACC_SCALE: f32 = 2048.0;
/// Zeitschrift in Sekunden.
const DT: f32 = STEP_US as f32 * 1e-6;
/// Grad in Radiant.
const RAD: f32 = core::f32::consts::PI / 180.0;

impl Body {
    fn new(gyro_align: Alignment, acc_align: Alignment, yaw_reversed: bool) -> Self {
        Self {
            rate: [0.0; 3],
            quat: [1.0, 0.0, 0.0, 0.0],
            gyro_align,
            acc_align,
            yaw_reversed,
        }
    }

    /// Rohwerte für einen Zeitschrift. `thrust` sind die normierten
    /// Motorwerte von C (0..1, Quad-X-Reihenfolge wie `mixer_init.c`).
    fn sensors(&mut self, thrust: [f32; 4], rng: &mut Rng) -> ([i16; 3], [i16; 3]) {
        // Quad-X-Momente im ausgerichteten Frame: 0 hinten rechts,
        // 1 vorn rechts, 2 hinten links, 3 vorn links. Die Vorzeichen
        // folgen der wirksamen Mischer-Tabelle in C (`mixerQuadX`,
        // mixer_init.c:85, mit der Yaw-Negation aus mixer.c:737):
        // positives Roll-PidSum hebt die linken Motoren 2,3, positives
        // Pitch-PidSum die hinteren 0,2, positives Yaw-PidSum hebt bei
        // stehendem `yaw_motors_reversed` die Motoren 0,3 — so schließt
        // sich die Regelschleife gegenläufig.
        let torque = [
            (thrust[2] + thrust[3]) - (thrust[0] + thrust[1]),
            (thrust[0] + thrust[2]) - (thrust[1] + thrust[3]),
            if self.yaw_reversed {
                (thrust[1] + thrust[2]) - (thrust[0] + thrust[3])
            } else {
                (thrust[0] + thrust[3]) - (thrust[1] + thrust[2])
            },
        ];
        // Die Drehrate folgt dem Moment mit Dämpfung (einfaches Modell).
        const ACCEL: f32 = 40_000.0; // °/s² je vollem Moment
        const DAMP: f32 = 8.0; // 1/s
        for (rate, &tq) in self.rate.iter_mut().zip(torque.iter()) {
            let accel = tq * ACCEL - *rate * DAMP;
            *rate += accel * DT;
        }
        // Eigene Lage weiterdrehen: q̇ = ½ · q ⊗ (0, ω), ω in rad/s.
        let (w, x, y, z) = (self.quat[0], self.quat[1], self.quat[2], self.quat[3]);
        let (hx, hy, hz) = (
            0.5 * DT * self.rate[0] * RAD,
            0.5 * DT * self.rate[1] * RAD,
            0.5 * DT * self.rate[2] * RAD,
        );
        let q = [
            w - x * hx - y * hy - z * hz,
            x + w * hx + y * hz - z * hy,
            y + w * hy + z * hx - x * hz,
            z + w * hz + x * hy - y * hx,
        ];
        let norm = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        self.quat = [q[0] / norm, q[1] / norm, q[2] / norm, q[3] / norm];
        // Gyro-Rohwerte: ausgerichtete Rate über die gemessene
        // Achsenabbildung zurückrechnen, plus Rauschen.
        let g = self.gyro_align.to_raw(self.rate);
        let gyro = [
            (g[0] + rng.f32_range(-6.0, 6.0)) as i16,
            (g[1] + rng.f32_range(-6.0, 6.0)) as i16,
            (g[2] + rng.f32_range(-6.0, 6.0)) as i16,
        ];
        // Schwerkraft im ausgerichteten Frame: Erden-Obenvektor mit der
        // konjugierten Lage drehen, zurückrechnen, plus Rauschen.
        let up = rotate(
            [0.0, 0.0, 1.0],
            [self.quat[0], -self.quat[1], -self.quat[2], -self.quat[3]],
        );
        let a = self
            .acc_align
            .to_raw([up[0] * ACC_SCALE, up[1] * ACC_SCALE, up[2] * ACC_SCALE]);
        let acc = [
            (a[0] + rng.f32_range(-12.0, 12.0)) as i16,
            (a[1] + rng.f32_range(-12.0, 12.0)) as i16,
            (a[2] + rng.f32_range(-12.0, 12.0)) as i16,
        ];
        (gyro, acc)
    }
}

/// Vektor mit Quaternion drehen (aktive Drehung).
fn rotate(v: [f32; 3], q: [f32; 4]) -> [f32; 3] {
    let (w, x, y, z) = (q[0], q[1], q[2], q[3]);
    let (tx, ty, tz) = (
        2.0 * (y * v[2] - z * v[1]),
        2.0 * (z * v[0] - x * v[2]),
        2.0 * (x * v[1] - y * v[0]),
    );
    [
        v[0] + w * tx + (y * tz - z * ty),
        v[1] + w * ty + (z * tx - x * tz),
        v[2] + w * tz + (x * ty - y * tx),
    ]
}

/// Belege, dass ein Flug wirklich etwas getan hat.
#[derive(Default)]
struct Evidence {
    max_dev: f32,
    max_dev_at: u64,
    motor_min: [f32; 8],
    motor_max: [f32; 8],
    att_max: [i16; 3],
    phases: u8,
    armed: bool,
    /// ANGLE war aktiv
    angle: bool,
    airmode: bool,
    /// Die Failsafe-Arming-Sperre (`ARMING_DISABLED_FAILSAFE`) stand an.
    failsafe_lockout: bool,
    /// Der Flugmodus `FAILSAFE_MODE` stand an.
    failsafe_mode: bool,
}

impl Evidence {
    fn new() -> Self {
        Self {
            motor_min: [f32::INFINITY; 8],
            motor_max: [f32::NEG_INFINITY; 8],
            ..Self::default()
        }
    }

    /// Größter Unterschied zwischen höchstem und niedrigstem Motorwert.
    fn motor_span(&self) -> f32 {
        (0..8)
            .map(|i| self.motor_max[i] - self.motor_min[i])
            .fold(0.0f32, f32::max)
    }

    /// Größter Lagewinkel in 0,1 Grad.
    fn att_max(&self) -> i16 {
        self.att_max
            .iter()
            .map(|v| v.saturating_abs())
            .max()
            .unwrap_or(0)
    }

    fn phase_seen(&self, phase: Phase) -> bool {
        self.phases & (1 << phase as u8) != 0
    }
}

/// Ein Flug: treibt [`Pair`] und [`Body`], vergleicht je Reglertakt und
/// sammelt Belege.
struct FlightRun {
    pair: Pair,
    body: Body,
    rng: Rng,
    ev: Evidence,
    /// µs seit Flugbeginn.
    t: u64,
}

impl FlightRun {
    fn new(edit: impl Fn(&mut Config)) -> Self {
        let pair = Pair::new(edit);
        Self {
            body: Body::new(pair.gyro_align, pair.acc_align, pair.yaw_reversed),
            pair,
            rng: Rng::new(1),
            ev: Evidence::new(),
            t: 0,
        }
    }

    /// Fliegt `us` Mikrosekunden nach dem Flugplan. `plan` liefert je
    /// Zeitpunkt die Kanäle oder `None` für Verbindungsverlust; Rahmen
    /// gehen nur raus, wenn [`Pair::frame_due`] es vorsieht.
    fn run(&mut self, us: u64, plan: &dyn Fn(u64) -> Option<[u16; 16]>) {
        let end = self.t + us;
        while self.t < end {
            let frame = if self.pair.frame_due() {
                plan(self.t)
            } else {
                None
            };
            // Normierte Motorwerte von C für das Bewegungsmodell.
            let m = self.pair.c_motors();
            let span = self.pair.out_high - self.pair.out_low;
            let mut thrust = [0.0f32; 4];
            for (i, slot) in thrust.iter_mut().enumerate() {
                *slot = ((m[i] - self.pair.out_low) / span).clamp(0.0, 1.0);
            }
            let (gyro, acc) = self.body.sensors(thrust, &mut self.rng);
            self.pair.step(gyro, acc, frame.as_ref());
            self.t += STEP_US;
            let dev = self.pair.compare();
            if dev > self.ev.max_dev {
                self.ev.max_dev = dev;
                self.ev.max_dev_at = self.pair.now_us;
            }
            let motors = self.pair.rust.mixer.motor;
            for (i, &m) in motors.iter().enumerate().take(self.pair.motor_count) {
                self.ev.motor_min[i] = self.ev.motor_min[i].min(m);
                self.ev.motor_max[i] = self.ev.motor_max[i].max(m);
            }
            for axis in 0..3 {
                let a = self.pair.rust.sh.attitude[axis];
                if a.saturating_abs() > self.ev.att_max[axis].saturating_abs() {
                    self.ev.att_max[axis] = a;
                }
            }
            self.ev.phases |= 1 << self.pair.rust.failsafe.phase as u8;
            self.ev.armed |= self.pair.rust.sh.armed();
            self.ev.angle |= self.pair.rust.sh.flight_mode & mode::ANGLE != 0;
            self.ev.airmode |= self.pair.rust.sh.airmode;
            self.ev.failsafe_lockout |= self.pair.rust.sh.arming_disabled & disable::FAILSAFE != 0;
            self.ev.failsafe_mode |= self.pair.rust.sh.flight_mode & mode::FAILSAFE != 0;
        }
    }

    /// Gemeinsame Abschussprüfung: Grenze eingehalten, keine
    /// Knüppelkombinationen oder Kalibrierungsaufträge aufgelaufen.
    fn finish(&self, name: &str) {
        assert!(
            self.ev.max_dev <= MAX_REL_DEV,
            "{name}: größte relative Abweichung {} bei {} µs",
            self.ev.max_dev,
            self.ev.max_dev_at
        );
        assert_eq!(
            self.pair.cal_orders, 0,
            "{name}: Gyro-Kalibrierungsauftrag aufgelaufen"
        );
        assert_eq!(
            self.pair.stick_orders, 0,
            "{name}: Knüppelkommandos aufgelaufen"
        );
    }
}

/// Kanäle aus Knüppelwerten (µs) und Schaltern; Rest wie `IDLE`.
fn channels(roll: u16, pitch: u16, throttle: u16, yaw: u16, aux: [u16; 6]) -> [u16; 16] {
    let mut ch = IDLE;
    ch[0] = roll;
    ch[1] = pitch;
    ch[2] = throttle;
    ch[3] = yaw;
    ch[4..10].copy_from_slice(&aux);
    ch
}

/// Sinusförmige Knüppelbewegung um die Mitte.
fn stick(t: u64, amp: f32, period_us: u64, phase: f32) -> u16 {
    let w = 2.0 * core::f32::consts::PI * (t as f32 / period_us as f32) + phase;
    (1500.0 + amp * w.sin()).round() as u16
}

/// Schalterstellung: AUX1 = ARM, AUX2 = ANGLE/HORIZON, AUX3 = AIRMODE.
fn aux(arm: bool, angle_horizon: u16, airmode: bool) -> [u16; 6] {
    [
        if arm { 2000 } else { 1000 },
        angle_horizon,
        if airmode { 2000 } else { 1000 },
        1000,
        1000,
        1000,
    ]
}

/// Flug 1: Schweben in Acro mit Knüppelbewegung.
#[test]
fn flug_1_acro_schweben_mit_knueppelbewegung() {
    let mut f = FlightRun::new(|_| {});
    f.run(FLIGHT_US, &|t| {
        if t < ARM_AT_US + 300_000 {
            Some(channels(
                1500,
                1500,
                1000,
                1500,
                aux(t >= ARM_AT_US, 1000, false),
            ))
        } else if t < 15_500_000 {
            // Schweben mit Knüppelbewegung in Acro.
            Some(channels(
                stick(t, 400.0, 4_000_000, 0.0),
                stick(t, 300.0, 3_000_000, 1.0),
                1500,
                stick(t, 250.0, 5_000_000, 2.0),
                aux(true, 1000, false),
            ))
        } else if t < 16_500_000 {
            // Gas raus, Knüppel mittig, ausregeln lassen.
            Some(channels(1500, 1500, 1000, 1500, aux(true, 1000, false)))
        } else {
            // Entschärfen über AUX1.
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 1");
    assert!(f.ev.armed, "Flug 1: nie scharfgeschaltet");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 1: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
    assert!(
        f.ev.att_max() > 200,
        "Flug 1: Lage bewegt sich nicht über 20° (max {} Decidegree)",
        f.ev.att_max()
    );
}

/// Flug 2: ANGLE mit sanfter Knüppelbewegung.
#[test]
fn flug_2_angle() {
    let mut f = FlightRun::new(|_| {});
    f.run(FLIGHT_US, &|t| {
        // AUX2 = ANGLE ab dem Start.
        let ah = 2000;
        if t < ARM_AT_US + 300_000 {
            Some(channels(
                1500,
                1500,
                1000,
                1500,
                aux(t >= ARM_AT_US, ah, false),
            ))
        } else if t < 15_500_000 {
            Some(channels(
                stick(t, 250.0, 6_000_000, 0.0),
                stick(t, 250.0, 5_000_000, 1.0),
                1500,
                1500,
                aux(true, ah, false),
            ))
        } else if t < 16_500_000 {
            Some(channels(1500, 1500, 1000, 1500, aux(true, ah, false)))
        } else {
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 2");
    assert!(f.ev.armed, "Flug 2: nie scharfgeschaltet");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 2: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
    assert!(
        f.ev.att_max() > 50,
        "Flug 2: ANGLE neigt die Lage nicht (max {} Decidegree)",
        f.ev.att_max()
    );
}

/// Flug 3: HORIZON mit Rollen (Rolles-Knüppel lange gehalten).
#[test]
fn flug_3_horizon_mit_rollen() {
    let mut f = FlightRun::new(|_| {});
    f.run(FLIGHT_US, &|t| {
        // AUX2 = 1500 liegt im HORIZON-Bereich (1300..1700).
        let ah = 1500;
        if t < ARM_AT_US + 300_000 {
            Some(channels(
                1500,
                1500,
                1000,
                1500,
                aux(t >= ARM_AT_US, ah, false),
            ))
        } else if t < 15_500_000 {
            // Roll-Knüppel als Rechteck: 1,2 s rechts, 0,8 s mittig,
            // 1,2 s links, 0,8 s mittig (Periode 4 s).
            let phase = t % 4_000_000;
            let roll = match phase {
                p if p < 1_200_000 => 1900,
                p if p < 2_000_000 => 1500,
                p if p < 3_200_000 => 1100,
                _ => 1500,
            };
            Some(channels(
                roll,
                stick(t, 200.0, 5_000_000, 1.0),
                1500,
                1500,
                aux(true, ah, false),
            ))
        } else if t < 16_500_000 {
            Some(channels(1500, 1500, 1000, 1500, aux(true, ah, false)))
        } else {
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 3");
    assert!(f.ev.armed, "Flug 3: nie scharfgeschaltet");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 3: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
    assert!(
        f.ev.att_max() > 200,
        "Flug 3: Lage bewegt sich nicht über 20° (max {} Decidegree)",
        f.ev.att_max()
    );
}

/// Flug 4: Verbindungsverlust im Flug mit DROP (sofort landen und
/// entschärfen), danach Rückkehr der Verbindung.
#[test]
fn flug_4_verbindungsverlust_drop() {
    let mut f = FlightRun::new(|cfg| {
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = PROCEDURE_DROP_IT;
    });
    f.run(FLIGHT_US, &|t| {
        if t < ARM_AT_US + 300_000 {
            Some(channels(
                1500,
                1500,
                1000,
                1500,
                aux(t >= ARM_AT_US, 1000, false),
            ))
        } else if t < 9_000_000 {
            // Schweben in Acro.
            Some(channels(1500, 1500, 1600, 1500, aux(true, 1000, false)))
        } else if t < 13_000_000 {
            // Verbindungsverlust: keine Rahmen.
            None
        } else {
            // Verbindung kehrt zurück, Schalter aus, Gas unten.
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 4");
    assert!(f.ev.armed, "Flug 4: nie scharfgeschaltet");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 4: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
    // LANDED ist in dieser Betaflight-Version ein Durchgangszustand:
    // `failsafeUpdateState` arbeitet ihn in demselben Aufruf ab, in dem
    // er erreicht wird (Landed → RxLossMonitoring, failsafe.c), und ist
    // darum von außen nicht zu beobachten — auf beiden Seiten gleich.
    // Beobachtbar sind die Folgen des DROP: die Failsafe-Arming-Sperre
    // und RX_LOSS_MONITORING, das nur über LANDED erreichbar ist (dort
    // wird entschärft).
    assert!(
        f.ev.failsafe_lockout,
        "Flug 4: Failsafe-Arming-Sperre nie gesetzt"
    );
    assert!(
        !f.ev.phase_seen(Phase::Landing),
        "Flug 4: DROP ist unerwartet in die Lande-Phase gegangen (Phasen {:#04x})",
        f.ev.phases
    );
    assert!(
        f.ev.phase_seen(Phase::RxLossMonitoring),
        "Flug 4: Failsafe-Phase RX_LOSS_MONITORING nicht erreicht (Phasen {:#04x})",
        f.ev.phases
    );
    assert_eq!(
        f.pair.rust.failsafe.phase,
        Phase::Idle,
        "Flug 4: Failsafe nach der Rückkehr nicht beendet"
    );
    assert_eq!(
        f.pair.rust.sh.arming_disabled & disable::FAILSAFE,
        0,
        "Flug 4: Failsafe-Arming-Sperre nach der Rückkehr noch gesetzt"
    );
    assert!(!f.pair.rust.sh.armed(), "Flug 4: nach DROP noch scharf");
}

/// Flug 5: Verbindungsverlust mit Landen (AUTO-LANDING) und Rückkehr der
/// Verbindung während des Landens.
///
/// Das Gas bleibt während des ganzen Failsafe-Episods über `mincheck`
/// (1050 µs, sonst ginge der Verlust sofort in LANDED statt über
/// RX_LOSS_DETECTED in die Lande-Phase) und unter `airModeActivateThreshold`
/// (25 %, ≈ 1290 µs): Oberhalb der Raise-Schwelle würde C während des
/// scharfen Landeverfahrens `POS_HOLD_MODE` setzen (core.c:1298) — eine
/// der bewusst nicht portierten M3-Betriebsarten (spec/plan/roadmap.md,
/// modes.rs), die im strikten Flugvergleich nicht erscheinen darf.
/// Nach der Rückkehr wird das Gas für die Motor-Belege hochgezogen.
#[test]
fn flug_5_verbindungsverlust_landen_und_rueckkehr() {
    let mut f = FlightRun::new(|cfg| {
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = PROCEDURE_AUTO_LANDING;
    });
    f.run(FLIGHT_US, &|t| {
        if t < ARM_AT_US + 300_000 {
            Some(channels(
                1500,
                1500,
                1000,
                1500,
                aux(t >= ARM_AT_US, 1000, false),
            ))
        } else if t < 9_000_000 {
            // Scharfer Flug unter der Raise-Schwelle (≈ 10 % Gas).
            Some(channels(1500, 1500, 1150, 1500, aux(true, 1000, false)))
        } else if t < 12_000_000 {
            // Verbindungsverlust: keine Rahmen.
            None
        } else if t < 13_000_000 {
            // Verbindung kehrt während des Landens zurück, Schalter bleibt an.
            Some(channels(1500, 1500, 1150, 1500, aux(true, 1000, false)))
        } else if t < 16_000_000 {
            // Nach der Rückkehr Gas hochziehen (Motor-Beleg).
            Some(channels(1500, 1500, 1600, 1500, aux(true, 1000, false)))
        } else if t < 17_000_000 {
            Some(channels(1500, 1500, 1000, 1500, aux(true, 1000, false)))
        } else {
            // Entschärfen über AUX1.
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 5");
    assert!(f.ev.armed, "Flug 5: nie scharfgeschaltet");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 5: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
    assert!(
        f.ev.phase_seen(Phase::Landing),
        "Flug 5: Failsafe-Phase LANDING nicht erreicht (Phasen {:#04x})",
        f.ev.phases
    );
    // RX_LOSS_RECOVERED ist wie LANDED ein Durchgangszustand innerhalb
    // eines Failsafe-Takts und von außen nicht zu beobachten. Die
    // Rückkehr während des Landens zeigt sich daran, dass die
    // Lande-Phase direkt in IDLE übergeht (RX_LOSS_MONITORING wird erst
    // nach abgeschlossener Landung erreicht) und der Failsafe-Flugmodus
    // wieder cleared wird. (Die Arming-Sperre setzt nur der LANDED-Zweig;
    // den durchläuft dieser Flug nicht.)
    assert!(
        !f.ev.phase_seen(Phase::RxLossMonitoring),
        "Flug 5: Rückkehr erst nach abgeschlossener Landung (Phasen {:#04x})",
        f.ev.phases
    );
    assert!(f.ev.failsafe_mode, "Flug 5: Failsafe-Flugmodus nie aktiv");
    assert_eq!(
        f.pair.rust.failsafe.phase,
        Phase::Idle,
        "Flug 5: Failsafe nach der Rückkehr nicht beendet"
    );
    assert_eq!(
        f.pair.rust.sh.flight_mode & mode::FAILSAFE,
        0,
        "Flug 5: Failsafe-Flugmodus nach der Rückkehr noch aktiv"
    );
    assert!(!f.pair.rust.sh.armed(), "Flug 5: am Ende noch scharf");
}

/// Flug 6: Airmode, Gas auf 0 und zurück.
#[test]
fn flug_6_airmode_gas_auf_null_und_zurueck() {
    let mut f = FlightRun::new(|_| {});
    // Bis zum Scharfschalten am Boden, AUX3 (Airmode) ab 5,5 s an.
    f.run(ARM_AT_US + 300_000, &|t| {
        Some(channels(
            1500,
            1500,
            1000,
            1500,
            aux(t >= ARM_AT_US, 1000, t >= 5_500_000),
        ))
    });
    // Schweben mit Airmode.
    f.run(9_000_000 - f.t, &|_| {
        Some(channels(1500, 1500, 1600, 1500, aux(true, 1000, true)))
    });
    // Gas auf 0: die Motoren müssen mit Airmode weiter laufen.
    f.run(2_000_000, &|_| {
        Some(channels(1500, 1500, 1000, 1500, aux(true, 1000, true)))
    });
    let motors = f.pair.rust.mixer.motor;
    let spinning = motors.iter().take(f.pair.motor_count).all(|&m| m > 0.0);
    assert!(
        spinning,
        "Flug 6: Motoren bei Gas 0 mit Airmode nicht am Laufen: {motors:?}"
    );
    // Gas zurück und entschärfen.
    f.run(FLIGHT_US - f.t, &|t| {
        if t < 15_500_000 {
            Some(channels(1500, 1500, 1600, 1500, aux(true, 1000, true)))
        } else if t < 16_500_000 {
            Some(channels(1500, 1500, 1000, 1500, aux(true, 1000, true)))
        } else {
            Some(channels(1500, 1500, 1000, 1500, aux(false, 1000, false)))
        }
    });
    f.finish("Flug 6");
    assert!(f.ev.armed, "Flug 6: nie scharfgeschaltet");
    assert!(f.ev.airmode, "Flug 6: Airmode nie aktiv");
    assert!(
        f.ev.motor_span() > 200.0,
        "Flug 6: Motorwerte bewegen sich nicht über 200 Punkte (Spanne {})",
        f.ev.motor_span()
    );
}

/// Flug 7: Einstellungen aus der App ohne Neustart. Vor dem Scharfschalten neues Profil mit anderen Reglerwerten,
/// Filtern, Knüppelkurven und Schaltern (`changePidProfile` und `activateConfig`), im Flug neue Reglerwerte und
/// Knüppelkurven (`MSP_SET_PID`, `MSP_SET_RC_TUNING`).
#[test]
fn flug_7_einstellungen_ohne_neustart() {
    let plan = |t: u64| {
        // ANGLE liegt nach der Änderung auf AUX3 statt AUX2
        let switches = [
            if t >= ARM_AT_US { 2000 } else { 1000 },
            1000,
            if t >= 14_000_000 { 2000 } else { 1000 },
            1000,
            1000,
            1000,
        ];
        Some(if !(ARM_AT_US + 300_000..17_000_000).contains(&t) {
            channels(1500, 1500, 1000, 1500, switches)
        } else {
            channels(
                stick(t, 300.0, 4_000_000, 0.0),
                stick(t, 300.0, 3_000_000, 1.0),
                1500,
                stick(t, 250.0, 5_000_000, 2.0),
                switches,
            )
        })
    };
    let mut f = FlightRun::new(|_| {});
    f.run(3_000_000, &plan);

    {
        let Pair { c, rust, cfg, .. } = &mut f.pair;
        cfg.get_mut::<SystemConfig>().pidProfileIndex = 1;
        cfg.get_mut::<SystemConfig>().activeRateProfile = 1;
        cfg.get_mut::<FailsafeConfig>().failsafe_delay = 30;
        cfg.get_mut::<ImuConfig>().imu_dcm_kp = 3000;
        cfg.get_mut::<ImuConfig>().imu_dcm_ki = 20;
        let p = cfg.get_at_mut::<PidProfiles>(1);
        for (gain, value) in [
            (&mut p.pid_0_P, 70),
            (&mut p.pid_0_I, 60),
            (&mut p.pid_1_D, 45),
            (&mut p.pid_2_P, 30),
        ] {
            *gain = value;
        }
        p.dterm_lpf1_static_hz = 60;
        p.dterm_lpf1_dyn_min_hz = 0;
        p.motor_output_limit = 80;
        let r = cfg.get_at_mut::<ControlRateProfiles>(1);
        r.rcRates[0] = 12;
        r.rates[1] = 55;
        r.thrExpo8 = 40;
        // ANGLE wandert auf einen bisher leeren Eintrag, damit die Liste der belegten neu entstehen muss
        for i in 0..20 {
            let m = cfg.get_at_mut::<ModeActivationConditions>(i);
            if m.modeId == 1 && m.range_startStep != m.range_endStep {
                m.range_endStep = m.range_startStep;
            }
        }
        let m = cfg.get_at_mut::<ModeActivationConditions>(12);
        (m.modeId, m.auxChannelIndex) = (1, 2);
        (m.range_startStep, m.range_endStep) = (32, 48);
        assert!(c.set_config(cfg).len() < PG_META.len());
        // C hat beide Wege; zusammen entsprechen sie dem Speichern nach einem Profilwechsel
        assert_eq!(c.msp(210, &[1]).0, 1);
        c.call("activateConfig");
        rust.apply_config(cfg, ConfigChange::Full);
        f.pair.out_low = f.pair.c.field("mixerRuntime.motorOutputLow") as f32;
        f.pair.out_high = f.pair.c.field("mixerRuntime.motorOutputHigh") as f32;
    }
    f.run(7_000_000, &plan);
    assert!(f.ev.armed, "nie scharfgeschaltet");

    {
        let Pair { c, rust, cfg, .. } = &mut f.pair;
        let mut gains = c.msp(112, &[]).1;
        (gains[0], gains[4], gains[8]) = (35, 90, 20);
        assert_eq!(c.msp(202, &gains).0, 1);
        let mut rates = c.msp(111, &[]).1;
        (rates[2], rates[3]) = (40, 70);
        assert_eq!(c.msp(204, &rates).0, 1);
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(b) = c.pg(meta.pgn).filter(|b| b.len() == cfg.bytes(i).len()) {
                cfg.bytes_mut(i).copy_from_slice(&b);
            }
        }
        rust.apply_config(cfg, ConfigChange::Tuning);
    }
    f.run(10_000_000, &plan);
    f.finish("Flug 7");
    // MSP_ATTITUDE_QUATERNION
    let q = &f.pair.rust.attitude.imu.q;
    let view = bf_msp::flight::FlightView {
        quaternion: [q.w, q.x, q.y, q.z],
        ..Default::default()
    };
    let mut buf = [0u8; 8];
    let mut w = bf_common::sbuf::Writer::new(&mut buf);
    assert!(bf_msp::flight::reply(167, &view, &f.pair.cfg, &mut w));
    let value = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]);
    for (rust, c) in buf.chunks(2).zip(f.pair.c.msp(167, &[]).1.chunks(2)) {
        assert!(
            value(rust).abs_diff(value(c)) <= 2,
            "{} {}",
            value(rust),
            value(c)
        );
    }
    assert!(buf.chunks(2).filter(|b| value(b).abs() > 100).count() > 1);
    assert!(f.ev.motor_span() > 200.0);
    assert!(f.ev.angle, "ANGLE nie aktiv");
}

/// Der Pilot verstellt im Flug Regler, Raten und Profile; vorher wählt der erkannte Akku das PID-Profil.
#[test]
fn flug_8_verstellung_im_flug() {
    let plan = |t: u64| {
        let s = t / 1_000_000;
        let mut ch = channels(
            stick(t, 250.0, 4_000_000, 0.0),
            stick(t, 250.0, 3_000_000, 1.0),
            1500,
            stick(t, 200.0, 5_000_000, 2.0),
            [
                if t >= ARM_AT_US { 2000 } else { 1000 },
                1000,
                1000,
                1000,
                1000,
                1000,
            ],
        );
        if t < ARM_AT_US + 300_000 {
            ch[..4].copy_from_slice(&[1500, 1500, 1000, 1500]);
        }
        // erst hoch, dann Mitte, dann kurz runter
        ch[11] = match s {
            7..=10 => 2000,
            13 => 1000,
            _ => 1500,
        };
        ch[12] = stick(t, 400.0, 9_000_000, 0.5);
        ch[13] = if (9..12).contains(&s) { 1800 } else { 1100 };
        // In genau der Mitte merkt sich C die Ausgangsstellung noch nicht
        ch[14] = if s < 11 { 1600 } else { 1750 };
        ch[15] = if s < 12 { 1100 } else { 1900 };
        Some(ch)
    };
    let mut f = FlightRun::new(|cfg| {
        for (i, (function, aux, center, scale)) in [
            (6, 7, 0, 0),
            (5, 8, 60, 30),
            (12, 9, 0, 0),
            (32, 10, 0, 0),
            (33, 11, 0, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let r = cfg.get_at_mut::<AdjustmentRanges>(i);
            (r.range_startStep, r.range_endStep) = (0, 48);
            (r.auxChannelIndex, r.auxSwitchChannelIndex) = (aux, aux);
            r.adjustmentConfig = function;
            (r.adjustmentCenter, r.adjustmentScale) = (center, scale);
        }
        cfg.get_at_mut::<PidProfiles>(0).auto_profile_cell_count = 6;
        let p = cfg.get_at_mut::<PidProfiles>(2);
        p.auto_profile_cell_count = 4;
        (p.pid_0_P, p.pid_1_D) = (65, 33);
        p.motor_output_limit = 90;
        let r = cfg.get_at_mut::<ControlRateProfiles>(2);
        r.rates[0] = 40;
        (r.thrMid8, r.thrExpo8) = (30, 60);
    });
    f.run(3_000_000, &plan);
    {
        let Pair { c, rust, cfg, .. } = &mut f.pair;
        // SAFETY: Signatur aus config.c:868
        let by_cells: extern "C" fn(u8) = unsafe { c.func("changePidProfileFromCellCount") };
        let mut beeps = Vec::new();
        for (cells, profile) in [(6, 0), (4, 2), (4, 2), (3, 3), (5, 3)] {
            by_cells(cells);
            rust.pid_profile_for_cells(cfg, cells, &mut |o| beeps.push(o));
            assert_eq!(cfg.get::<SystemConfig>().pidProfileIndex, profile);
            assert_eq!(c.pg(18).unwrap(), cfg.bytes(find(18).unwrap()));
        }
        assert!(matches!(
            beeps[..],
            [Order::ConfirmationBeeps(3), Order::ConfirmationBeeps(4)]
        ));
        // zurück auf das angepasste Profil
        cfg.get_at_mut::<PidProfiles>(3).auto_profile_cell_count = 1;
        assert!(c.set_config(cfg).len() < PG_META.len());
        by_cells(4);
        assert!(rust.pid_profile_for_cells(cfg, 4, &mut |_| {}));
        f.pair.out_low = f.pair.c.field("mixerRuntime.motorOutputLow") as f32;
        f.pair.out_high = f.pair.c.field("mixerRuntime.motorOutputHigh") as f32;
    }
    f.run(13_000_000, &plan);
    assert!(f.ev.armed, "nie scharfgeschaltet");
    assert!(f.pair.rust.sh.armed(), "vorzeitig entschärft");
    f.finish("Flug 8");
    for pgn in [12, 14, 18] {
        assert_eq!(
            f.pair.c.pg(pgn).unwrap(),
            f.pair.cfg.bytes(find(pgn).unwrap()),
            "Gruppe {pgn}"
        );
    }
    let p = f.pair.cfg.get_at::<PidProfiles>(2);
    assert_ne!(p.pid_0_P, 65);
    assert_ne!(p.simplified_master_multiplier, 100);
    let system = f.pair.cfg.get::<SystemConfig>();
    assert_eq!(
        (system.pidProfileIndex, system.activeBatteryProfile),
        (2, 2)
    );
    assert!(f.ev.motor_span() > 200.0);
}
