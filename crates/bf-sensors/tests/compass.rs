// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/compass.c
//! Vergleich von Ausrichtung, Messwerten, Schätzer und Abgleich gegen den C-Code
//! des Originals: der Schätzer allein über 200 Abläufe mit je 500 Messwerten auf
//! einer verschobenen Kugel mit Rauschen, `Compass` gegen `compassUpdate` über
//! 60 Konfigurationen (Ausrichtungen 0 bis 9, eigene Winkel zufällig, mit und ohne
//! Boardausrichtung) mit je einem Abgleich mit Bewegung, einem ohne und einem,
//! der mitten im vorigen neu beginnt. Nach jedem Messwert werden `mag`,
//! `magCalProcessActive`, `didMovementStart`, `magZero` in PG 40, das Ereignis,
//! die LED und `is_calibrated` verglichen. Dazu eigene Tests für `driver_align`,
//! `read_interval_us` und `is_calibrated` gegen von Hand gerechnete Werte.

use bf_common::vector::Vector3;
use bf_config::gen_pg::{BoardAlignment as BoardAlignmentPg, CompassConfig};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use bf_sensors::alignment::{BoardAlignment, SensorAlign};
use bf_sensors::compass::{BiasEstimator, Compass, CompassEvent};

/// C-Funktionen des Originals für die Vergleichsseiten.
struct COracle {
    set: extern "C" fn(i16, i16, i16),
    update: extern "C" fn(u32) -> u32,
    start_calibration: extern "C" fn(),
}

fn oracle(fc: &Fc) -> COracle {
    // SAFETY: Signaturen aus drivers/compass/compass_virtual.h und sensors/compass.h.
    unsafe {
        COracle {
            set: fc.func("virtualMagSet"),
            update: fc.func("compassUpdate"),
            start_calibration: fc.func("compassStartCalibration"),
        }
    }
}

fn i16_at(pg: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([pg[off], pg[off + 1]])
}

/// `CompassConfig` aus den Bytes der PG 40 (Layout aus gen_pg.rs).
fn compass_config_from_pg(pg: &[u8]) -> CompassConfig {
    assert_eq!(pg.len(), 22, "Länge der CompassConfig");
    CompassConfig {
        mag_alignment: pg[0],
        mag_hardware: pg[1],
        mag_busType: pg[2],
        mag_i2c_device: pg[3],
        mag_i2c_address: pg[4],
        mag_spi_device: pg[5],
        mag_spi_csn: pg[6],
        interruptTag: pg[7],
        magZero_values_roll: i16_at(pg, 8),
        magZero_values_pitch: i16_at(pg, 10),
        magZero_values_yaw: i16_at(pg, 12),
        magZero_values_calibrationCompleted: i16_at(pg, 14),
        mag_customAlignment_roll: i16_at(pg, 16),
        mag_customAlignment_pitch: i16_at(pg, 18),
        mag_customAlignment_yaw: i16_at(pg, 20),
    }
}

/// Boardausrichtung in Grad aus den Bytes der PG 2 (`PG_BOARD_ALIGNMENT`).
fn board_degrees_from_pg(pg: &[u8]) -> [i32; 3] {
    assert_eq!(pg.len(), 12, "Länge der BoardAlignment");
    [
        i32::from_le_bytes([pg[0], pg[1], pg[2], pg[3]]),
        i32::from_le_bytes([pg[4], pg[5], pg[6], pg[7]]),
        i32::from_le_bytes([pg[8], pg[9], pg[10], pg[11]]),
    ]
}

fn assert_estimator_eq(rust: &BiasEstimator, c: &BiasEstimator, run: u32, step: u32, what: &str) {
    assert_eq!(
        rust.lambda_min.to_bits(),
        c.lambda_min.to_bits(),
        "Ablauf {run} Schritt {step} {what}: lambda_min"
    );
    assert_eq!(
        rust.lambda.to_bits(),
        c.lambda.to_bits(),
        "Ablauf {run} Schritt {step} {what}: lambda"
    );
    for (i, (r, c)) in rust.b.iter().zip(c.b.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "Ablauf {run} Schritt {step} {what}: b[{i}]"
        );
    }
    for (i, (r, c)) in rust.theta.iter().zip(c.theta.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "Ablauf {run} Schritt {step} {what}: theta[{i}]"
        );
    }
    for (i, (r, c)) in rust.d.iter().zip(c.d.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "Ablauf {run} Schritt {step} {what}: d[{i}]"
        );
    }
    for (i, (rr, cr)) in rust.u.iter().zip(c.u.iter()).enumerate() {
        for (j, (r, c)) in rr.iter().zip(cr.iter()).enumerate() {
            assert_eq!(
                r.to_bits(),
                c.to_bits(),
                "Ablauf {run} Schritt {step} {what}: u[{i}][{j}]"
            );
        }
    }
}

/// Schätzer allein gegen `compassBiasEstimatorInit`, `…Update` und `…Apply`:
/// 200 Abläufe mit je 500 Messwerten auf einer verschobenen Kugel mit Rauschen,
/// alle Felder bitgleich; mitten im Lauf je ein `…Update`.
#[test]
fn estimator_matches_c() {
    let fc = Fc::full();
    // SAFETY: Signaturen aus sensors/compass.h. `BiasEstimator` ist `#[repr(C)]`
    // mit gleicher Feldreihenfolge wie `compassBiasEstimator_t`; der Vektor wird
    // als `[f32; 3]` übergeben, das entspricht `vector3_t`.
    let (init, update, apply) = unsafe {
        (
            fc.func::<extern "C" fn(*mut BiasEstimator, f32, f32)>("compassBiasEstimatorInit"),
            fc.func::<extern "C" fn(*mut BiasEstimator, f32, f32)>("compassBiasEstimatorUpdate"),
            fc.func::<extern "C" fn(*mut BiasEstimator, *const [f32; 3])>(
                "compassBiasEstimatorApply",
            ),
        )
    };
    let mut rng = Rng::new(1);
    for run in 0..200u32 {
        let lambda_min = rng.f32_range(0.90, 0.99);
        let p0 = rng.f32_range(1.0, 1000.0);
        let mut c_est = BiasEstimator::default();
        init(&mut c_est, lambda_min, p0);
        let mut r_est = BiasEstimator::new(lambda_min, p0);
        assert_estimator_eq(&r_est, &c_est, run, 0, "Init");
        // Kugel mit Radius um einen zufälligen Fehler (Bias)
        let center = [
            rng.f32_range(-400.0, 400.0),
            rng.f32_range(-400.0, 400.0),
            rng.f32_range(-400.0, 400.0),
        ];
        let radius = rng.f32_range(500.0, 1200.0);
        for n in 0..500u32 {
            if n == 250 {
                // reset / update mitten im Lauf für schnellere Konvergenz
                let lambda_min = rng.f32_range(0.90, 0.99);
                let p0 = rng.f32_range(1.0, 1000.0);
                update(&mut c_est, lambda_min, p0);
                r_est.update(lambda_min, p0);
                assert_estimator_eq(&r_est, &c_est, run, n, "Update");
            }
            let a = rng.f32_range(0.0, 6.3);
            let b = rng.f32_range(-1.5, 1.5);
            let mag = [
                center[0] + radius * a.cos() * b.cos() + rng.f32_range(-15.0, 15.0),
                center[1] + radius * a.sin() * b.cos() + rng.f32_range(-15.0, 15.0),
                center[2] + radius * b.sin() + rng.f32_range(-15.0, 15.0),
            ];
            apply(&mut c_est, &mag);
            r_est.apply(&Vector3 {
                x: mag[0],
                y: mag[1],
                z: mag[2],
            });
            assert_estimator_eq(&r_est, &c_est, run, n + 1, "Apply");
        }
    }
}

/// Ein Gespann aus C-Original und Rust-Port für einen Ablauf.
struct Rig {
    fc: Fc,
    c: COracle,
    compass: Compass,
    cfg: CompassConfig,
    us: u32,
    run: u32,
    n: u32,
    center: [f32; 3],
    radius: f32,
}

/// Bootet das C-Original mit der gegebenen Konfiguration und stellt das
/// Rust-Gespann aus dem Stand nach dem Boot auf: `validateAndFixConfig`
/// (config.c:337) überschreibt `mag_customAlignment` bei den Standard-
/// Ausrichtungen 1 bis 8, deshalb kommt die Rust-Konfiguration aus der PG.
/// Der virtuelle Kompass des Originals hat die Treiber-Ausrichtung 0 und
/// keine ODR (`odr_hz` = 0).
fn boot_rig(
    run: u32,
    align: u8,
    custom: [i16; 3],
    zero: [i16; 3],
    board_deg: [i32; 3],
    center: [f32; 3],
    radius: f32,
) -> Rig {
    let mut cfg = test_config();
    {
        let c = cfg.get_mut::<CompassConfig>();
        c.mag_hardware = 0; // MAG_DEFAULT: der virtuelle Kompass
        c.mag_alignment = align;
        c.mag_customAlignment_roll = custom[0];
        c.mag_customAlignment_pitch = custom[1];
        c.mag_customAlignment_yaw = custom[2];
        c.magZero_values_roll = zero[0];
        c.magZero_values_pitch = zero[1];
        c.magZero_values_yaw = zero[2];
    }
    {
        let b = cfg.get_mut::<BoardAlignmentPg>();
        b.rollDegrees = board_deg[0];
        b.pitchDegrees = board_deg[1];
        b.yawDegrees = board_deg[2];
    }
    let fc = Fc::full();
    fc.boot(&cfg);
    let pg = fc.pg(40).expect("CompassConfig");
    let rust_cfg = compass_config_from_pg(&pg);
    let bpg = fc.pg(2).expect("BoardAlignment");
    let board_deg = board_degrees_from_pg(&bpg);
    let compass = Compass::new(
        &rust_cfg,
        SensorAlign::Default,
        BoardAlignment::new(board_deg),
        0,
    );
    // Ohne ODR gilt die Task-Periode: 1000000 / 40 = 25000 us.
    assert_eq!(
        compass.read_interval_us(),
        25_000,
        "Ablauf {run}: Messabstand"
    );
    Rig {
        c: oracle(&fc),
        fc,
        compass,
        cfg: rust_cfg,
        us: 10_000_000,
        run,
        n: 0,
        center,
        radius,
    }
}

impl Rig {
    /// `compassStartCalibration` auf beiden Seiten zur gleichen Zeit.
    fn start_calibration(&mut self) {
        self.fc.set_time(u64::from(self.us));
        (self.c.start_calibration)();
        self.compass.start_calibration(self.us);
    }

    /// Ein Messwert auf beiden Seiten zur gleichen Zeit, danach alle Vergleiche.
    fn sample(&mut self, raw: [i16; 3], gyro: [f32; 3], phase: &str) -> Option<CompassEvent> {
        let run = self.run;
        let us = self.us;
        // C-Seite
        (self.c.set)(raw[0], raw[1], raw[2]);
        self.fc.write("gyroFilteredDownsampled", gyro);
        let active_before = self.fc.read::<bool>("compass.c:magCalProcessActive");
        let movement_before = self.fc.read::<bool>("compass.c:didMovementStart");
        self.fc.set_time(u64::from(us));
        let wait = (self.c.update)(us);
        // Rust-Seite
        let event = self.compass.sample(raw, gyro, &mut self.cfg, us);
        // Vergleiche nach dem Messwert
        assert_eq!(
            wait,
            self.compass.read_interval_us(),
            "Ablauf {run} {phase}: Wartezeit"
        );
        let c_mag: [f32; 4] = self.fc.read("mag");
        let field = self.compass.field();
        assert_eq!(
            field.x.to_bits(),
            c_mag[1].to_bits(),
            "Ablauf {run} {phase}: mag.x"
        );
        assert_eq!(
            field.y.to_bits(),
            c_mag[2].to_bits(),
            "Ablauf {run} {phase}: mag.y"
        );
        assert_eq!(
            field.z.to_bits(),
            c_mag[3].to_bits(),
            "Ablauf {run} {phase}: mag.z"
        );
        let active_after = self.fc.read::<bool>("compass.c:magCalProcessActive");
        let movement_after = self.fc.read::<bool>("compass.c:didMovementStart");
        assert_eq!(
            self.compass.is_calibrating(),
            active_after,
            "Ablauf {run} {phase}: magCalProcessActive"
        );
        assert_eq!(
            self.compass.did_movement_start(),
            movement_after,
            "Ablauf {run} {phase}: didMovementStart"
        );
        let pg = self.fc.pg(40).expect("CompassConfig");
        assert_eq!(
            self.cfg.magZero_values_roll,
            i16_at(&pg, 8),
            "Ablauf {run} {phase}: magZero.roll"
        );
        assert_eq!(
            self.cfg.magZero_values_pitch,
            i16_at(&pg, 10),
            "Ablauf {run} {phase}: magZero.pitch"
        );
        assert_eq!(
            self.cfg.magZero_values_yaw,
            i16_at(&pg, 12),
            "Ablauf {run} {phase}: magZero.yaw"
        );
        assert_eq!(
            self.cfg.magZero_values_calibrationCompleted,
            i16_at(&pg, 14),
            "Ablauf {run} {phase}: magZero.calibrationCompleted"
        );
        // Ereignis aus den C-Zuständen ableiten: Bewegung begann in diesem
        // Messwert, oder der aktive Abgleich endete mit bzw. ohne Bewegung.
        let expected = if !movement_before && movement_after {
            Some(CompassEvent::Started)
        } else if active_before && !active_after {
            if movement_after {
                Some(CompassEvent::Finished)
            } else {
                Some(CompassEvent::Failed)
            }
        } else {
            None
        };
        assert_eq!(event, expected, "Ablauf {run} {phase}: Ereignis");
        // LED0_ON lief genau dann, wenn der Schätzer in diesem Messwert lief:
        // aktiv, Bewegung gestartet und die Endzeit lag noch in der Zukunft.
        let end_after = self.fc.read::<u32>("compass.c:magCalEndTime");
        let led_expected =
            active_before && movement_after && (end_after.wrapping_sub(us)) as i32 > 0;
        assert_eq!(
            self.compass.calibration_led(),
            led_expected,
            "Ablauf {run} {phase}: LED0"
        );
        // compassHasBeenCalibrated && compassIsHealthy() auf der C-Seite
        let calibrated_c = self.fc.read::<bool>("compass.c:compassHasBeenCalibrated")
            && c_mag[1..].iter().any(|v| *v != 0.0);
        assert_eq!(
            self.compass.is_calibrated(),
            calibrated_c,
            "Ablauf {run} {phase}: is_calibrated"
        );
        self.us = us.wrapping_add(wait);
        event
    }
}

/// Nächster Rohwert auf einer Kugel mit Radius um den Fehler, mit Rauschen.
fn next_raw(rig: &mut Rig, rng: &mut Rng) -> [i16; 3] {
    let n = rig.n;
    rig.n += 1;
    let a = n as f32 * 0.31;
    let b = n as f32 * 0.07;
    let c = rig.center;
    let r = rig.radius;
    [
        (c[0] + r * a.cos() * b.cos() + rng.f32_range(-15.0, 15.0)) as i16,
        (c[1] + r * a.sin() * b.cos() + rng.f32_range(-15.0, 15.0)) as i16,
        (c[2] + r * b.sin() + rng.f32_range(-15.0, 15.0)) as i16,
    ]
}

/// Drehrate mit gegebenem Betrag, Richtung zufällig auf alle Achsen verteilt.
fn gyro_with_norm(rng: &mut Rng, target: f32) -> [f32; 3] {
    let d = [
        rng.f32_range(-1.0, 1.0),
        rng.f32_range(-1.0, 1.0),
        rng.f32_range(-1.0, 1.0),
    ];
    let norm = ((d[0] as f64).powi(2) + (d[1] as f64).powi(2) + (d[2] as f64).powi(2)).sqrt();
    if norm < 1e-6 {
        return [target, 0.0, 0.0];
    }
    let s = target / norm as f32;
    [d[0] * s, d[1] * s, d[2] * s]
}

/// Drehrate sicher unter der Schwelle von 350 °/s.
fn gyro_below(rng: &mut Rng) -> [f32; 3] {
    let target = rng.f32_range(0.0, 300.0);
    gyro_with_norm(rng, target)
}

/// Drehrate sicher über der Schwelle von 350 °/s.
fn gyro_above(rng: &mut Rng) -> [f32; 3] {
    let target = rng.f32_range(360.0, 500.0);
    gyro_with_norm(rng, target)
}

/// Drehrate um die Schwelle von 350 °/s herum, auch genau darauf.
fn gyro_near_threshold(rng: &mut Rng) -> [f32; 3] {
    let target = match rng.next_u32() % 4 {
        0 => 350.0,
        1 => 349.0,
        2 => 351.0,
        _ => rng.f32_range(250.0, 450.0),
    };
    gyro_with_norm(rng, target)
}

/// Abgleich mit Bewegung: erst wartet er unter der Schwelle, dann läuft er
/// 30 s ab Beginn der Bewegung und endet mit `Finished`.
fn scenario_movement(rig: &mut Rig, rng: &mut Rng) {
    rig.start_calibration();
    for _ in 0..3 {
        let raw = next_raw(rig, rng);
        rig.sample(raw, gyro_below(rng), "A wartet");
    }
    let raw = next_raw(rig, rng);
    let ev = rig.sample(raw, gyro_above(rng), "A Beginn");
    assert_eq!(
        ev,
        Some(CompassEvent::Started),
        "Ablauf {}: Beginn der Bewegung",
        rig.run
    );
    let mut guard = 0;
    loop {
        let raw = next_raw(rig, rng);
        let ev = rig.sample(raw, gyro_near_threshold(rng), "A läuft");
        guard += 1;
        assert!(guard < 2000, "Ablauf {}: Abgleich läuft zu lange", rig.run);
        match ev {
            None => {}
            Some(CompassEvent::Finished) => break,
            other => panic!("Ablauf {}: unerwartetes Ereignis {other:?}", rig.run),
        }
    }
}

/// Abgleich ohne Bewegung: 15 s unter der Schwelle, dann `Failed`.
fn scenario_no_movement(rig: &mut Rig, rng: &mut Rng) {
    rig.start_calibration();
    let mut guard = 0;
    loop {
        let raw = next_raw(rig, rng);
        let ev = rig.sample(raw, gyro_below(rng), "B ohne Bewegung");
        guard += 1;
        assert!(guard < 2000, "Ablauf {}: Abgleich läuft zu lange", rig.run);
        if ev.is_some() {
            assert_eq!(
                ev,
                Some(CompassEvent::Failed),
                "Ablauf {}: ohne Bewegung",
                rig.run
            );
            break;
        }
    }
}

/// Ein Abgleich, der mitten im vorigen neu beginnt: Bewegung startet, nach
/// wenigen Messwerten beginnt ein neuer Abgleich, der ohne Bewegung mit
/// `Failed` endet.
fn scenario_restart(rig: &mut Rig, rng: &mut Rng) {
    rig.start_calibration();
    let raw = next_raw(rig, rng);
    let ev = rig.sample(raw, gyro_above(rng), "C Beginn");
    assert_eq!(
        ev,
        Some(CompassEvent::Started),
        "Ablauf {}: Beginn der Bewegung",
        rig.run
    );
    for _ in 0..10 {
        let raw = next_raw(rig, rng);
        rig.sample(raw, gyro_near_threshold(rng), "C mitten");
    }
    rig.start_calibration();
    let mut guard = 0;
    loop {
        let raw = next_raw(rig, rng);
        let ev = rig.sample(raw, gyro_below(rng), "C neu");
        guard += 1;
        assert!(guard < 2000, "Ablauf {}: Abgleich läuft zu lange", rig.run);
        if ev.is_some() {
            assert_eq!(
                ev,
                Some(CompassEvent::Failed),
                "Ablauf {}: nach Neustart ohne Bewegung",
                rig.run
            );
            break;
        }
    }
}

/// `Compass` gegen `compassUpdate`: 60 Konfigurationen mit Ausrichtungen 0 bis 9,
/// eigenen Winkeln zufällig, mit und ohne Boardausrichtung; je Konfiguration ein
/// Abgleich mit Bewegung, einer ohne und einer mit Neustart mitten drin.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    for run in 0..60u32 {
        let align = (run % 10) as u8;
        let decidegrees = |rng: &mut Rng| ((rng.next_u32() % 7201) as i16) - 3600;
        let custom = [
            decidegrees(&mut rng),
            decidegrees(&mut rng),
            decidegrees(&mut rng),
        ];
        let degrees = |rng: &mut Rng| ((rng.next_u32() % 361) as i32) - 180;
        let board_deg = if run % 2 == 0 {
            [0, 0, 0]
        } else {
            [degrees(&mut rng), degrees(&mut rng), degrees(&mut rng)]
        };
        let zero = if run % 3 == 0 {
            [0, 0, 0]
        } else {
            let z = |rng: &mut Rng| ((rng.next_u32() % 601) as i16) - 300;
            [z(&mut rng), z(&mut rng), z(&mut rng)]
        };
        let center = [
            rng.f32_range(-400.0, 400.0),
            rng.f32_range(-400.0, 400.0),
            rng.f32_range(-400.0, 400.0),
        ];
        let radius = rng.f32_range(500.0, 1200.0);
        let mut rig = boot_rig(run, align, custom, zero, board_deg, center, radius);
        scenario_movement(&mut rig, &mut rng);
        scenario_no_movement(&mut rig, &mut rng);
        scenario_restart(&mut rig, &mut rng);
    }
}

/// Eine Konfiguration für die eigenen Tests (ohne C-Gegenseite).
fn own_cfg() -> CompassConfig {
    let mut cfg = *test_config().get::<CompassConfig>();
    cfg.mag_alignment = 0;
    cfg.magZero_values_roll = 0;
    cfg.magZero_values_pitch = 0;
    cfg.magZero_values_yaw = 0;
    cfg.mag_customAlignment_roll = 0;
    cfg.mag_customAlignment_pitch = 0;
    cfg.mag_customAlignment_yaw = 0;
    cfg
}

/// `read_interval_us` gegen von Hand gerechnete Werte: ohne ODR gilt die
/// Task-Periode 1000000/40 = 25000 us, sonst `odrInterval - 2*1000 - odrInterval/20`
/// mit `odrInterval = (1000*1000)/odr` als `u16` abgeschnitten.
#[test]
fn read_interval_us_hand_computed() {
    let cfg = own_cfg();
    let board = BoardAlignment::new([0, 0, 0]);
    for (odr, want) in [
        (0u16, 25_000u32),
        (50, 17_000),
        (75, 10_667),
        (80, 9_875),
        (100, 7_500),
        (200, 2_750),
    ] {
        let compass = Compass::new(&cfg, SensorAlign::Default, board, odr);
        assert_eq!(compass.read_interval_us(), want, "odr {odr}");
    }
    // Abschneiden auf u16: 1000000/10 = 100000 -> 34464; 34464 - 2000 - 1723 = 30741
    let compass = Compass::new(&cfg, SensorAlign::Default, board, 10);
    assert_eq!(compass.read_interval_us(), 30_741, "odr 10");
}

/// `driver_align` gilt bei `mag_alignment == 0`, die Konfiguration überschreibt
/// ihn. Von Hand gerechnet mit Rohwert (1000, 2000, 3000) ohne Abgleich.
#[test]
fn driver_align_hand_computed() {
    let cfg = own_cfg();
    let board = BoardAlignment::new([0, 0, 0]);
    // Treiber Cw90: (x, y, z) -> (y, -x, z)
    let mut compass = Compass::new(&cfg, SensorAlign::Cw90, board, 0);
    let mut cfg = cfg;
    let ev = compass.sample([1000, 2000, 3000], [0.0; 3], &mut cfg, 1_000_000);
    assert_eq!(ev, None);
    let f = compass.field();
    assert_eq!(
        (f.x.to_bits(), f.y.to_bits(), f.z.to_bits()),
        (
            2000.0f32.to_bits(),
            (-1000.0f32).to_bits(),
            3000.0f32.to_bits()
        ),
        "Cw90"
    );
    // Konfiguration Cw180 überschreibt den Treiber: (x, y, z) -> (-x, -y, z)
    let mut cfg = own_cfg();
    cfg.mag_alignment = 3; // CW180_DEG
    let mut compass = Compass::new(&cfg, SensorAlign::Cw90, board, 0);
    let ev = compass.sample([1000, 2000, 3000], [0.0; 3], &mut cfg, 1_000_000);
    assert_eq!(ev, None);
    let f = compass.field();
    assert_eq!(
        (f.x.to_bits(), f.y.to_bits(), f.z.to_bits()),
        (
            (-1000.0f32).to_bits(),
            (-2000.0f32).to_bits(),
            3000.0f32.to_bits()
        ),
        "Cw180"
    );
    // Treiber Default bei mag_alignment 0: unverändert
    let mut cfg = own_cfg();
    let mut compass = Compass::new(&cfg, SensorAlign::Default, board, 0);
    let ev = compass.sample([1000, 2000, 3000], [0.0; 3], &mut cfg, 1_000_000);
    assert_eq!(ev, None);
    let f = compass.field();
    assert_eq!(
        (f.x.to_bits(), f.y.to_bits(), f.z.to_bits()),
        (
            1000.0f32.to_bits(),
            2000.0f32.to_bits(),
            3000.0f32.to_bits()
        ),
        "Default"
    );
}

/// `is_calibrated` ist `compassHasBeenCalibrated && compassIsHealthy()`:
/// bei Messwert 0/0/0 im Feld ist er falsch, auch wenn ein Abgleich vorliegt.
#[test]
fn is_calibrated_at_zero_field() {
    let board = BoardAlignment::new([0, 0, 0]);
    // Abgleich vorhanden, Messwert gleich dem Abgleich -> Feld 0/0/0
    let mut cfg = own_cfg();
    cfg.magZero_values_roll = 100;
    cfg.magZero_values_pitch = -50;
    cfg.magZero_values_yaw = 30;
    let mut compass = Compass::new(&cfg, SensorAlign::Default, board, 0);
    compass.sample([100, -50, 30], [0.0; 3], &mut cfg, 1_000_000);
    assert!(!compass.is_calibrated(), "Feld 0/0/0 trotz Abgleich");
    // Messwert ungleich dem Abgleich -> Feld nicht null -> kalibriert
    compass.sample([0, 0, 0], [0.0; 3], &mut cfg, 1_025_000);
    assert!(compass.is_calibrated(), "Feld ungleich null");
    // Bewegung startet den Abgleich und nullt magZero, has_been_calibrated
    // bleibt; Messwert 0/0/0 ergibt Feld 0/0/0 -> falsch
    let mut cfg = own_cfg();
    cfg.magZero_values_roll = 100;
    cfg.magZero_values_pitch = -50;
    cfg.magZero_values_yaw = 30;
    let mut compass = Compass::new(&cfg, SensorAlign::Default, board, 0);
    compass.start_calibration(2_000_000);
    let ev = compass.sample([500, 500, 500], [400.0, 0.0, 0.0], &mut cfg, 2_000_000);
    assert_eq!(ev, Some(CompassEvent::Started));
    assert!(compass.is_calibrating());
    let ev = compass.sample([0, 0, 0], [0.0; 3], &mut cfg, 2_025_000);
    assert_eq!(ev, None);
    assert!(
        !compass.is_calibrated(),
        "Messwert 0/0/0 während des Abgleichs"
    );
}
