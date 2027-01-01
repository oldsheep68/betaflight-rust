// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Positionsregelung mit `autopilot_multirotor.c`: `positionControl()`
//! und `autopilotAngle`. Nach jedem Schritt müssen der Rückgabewert und beide
//! Winkel (Roll, Nick) bitgleich sein. Die Schätzung erzeugt der Test selbst:
//! Position und Geschwindigkeit laufen weich, dazwischen gibt es Sprünge.
//!
//! Zum Kurs: Der Winkel geht durch `libm::sinf`/`cosf` des Kurses. Die
//! `libm`-Crate und die C-libm (glibc, gegen die der Shim gelinkt ist) runden
//! die Argumentreduktion an rund 1 % der möglichen Kurswerte um 1 ulp
//! verschieden — siehe `libm_sincos_within_tolerance`. An diesen Kursen ist
//! ein bitweiser Vergleich in dieser Umgebung unmöglich, darum wandert der
//! Kurs in den Zufallsflügen nur über die bitweise sicheren Werte
//! ([`safe_heading`]); alle übrigen Rechenschritte (Grundrechenarten,
//! `sqrtf`, `fabsf`, `fminf`/`fmaxf`, `fmodf`) sind in beiden Bibliotheken
//! bitgleich, wie die Tests in `bf-common` zeigen.
mod common;

use bf_config::gen_pg::{AutopilotConfig, RcControlsConfig};
use bf_config::pg::Config;
use bf_flight::shared::{arming, mode, Shared, PITCH, YAW};
use bf_nav::ap_altitude::task_interval_us;
use bf_nav::ap_position::{PosInputs, PositionControl};
use bf_nav::ap_yaw::YawControl;
use bf_nav::input::{Estimate, EAST, NORTH};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, boot, pick, set_c_estimate, set_heading_valid, set_interval, shared_to_c,
};

/// Nennzeit des POSHOLD-Tasks: `TASK_PERIOD_HZ(POSHOLD_TASK_RATE_HZ)` mit 100 Hz
/// (`src/main/flight/autopilot_multirotor.c:106`, `src/main/scheduler/scheduler.h:27`).
const POSHOLD_NOMINAL_US: u32 = 10_000;

/// Intervall, bei dem `us as f32 * 1e-6` exakt 0,015625 s (2^-6) ergibt. 64
/// Additionen laufen in f32 exakt auf 1,0 s, 640 exakt auf 10,0 s — so lassen
/// sich die strikten Vergleiche `> SANITY_VIOLATION_LATCH_S` (1,0 s) und
/// `> SANITY_RETRY_REPLENISH_S` (10,0 s) an der Grenze treffen: ein `>=` an
/// ihrer Stelle würde einen Schritt früher auslösen als C.
const FENCE_DT_US: i32 = 15_625;

/// Grenzvorbedingung der Zaun-Tests in f32 nachrechnen (dieselbe Rechnung wie
/// `us_to_interval` und die Uhren in `ap_position.rs`), damit die Tests nicht
/// ins Leere laufen, wenn sich die f32-Rundung ändert.
fn fence_dt_preconditions() {
    let dt = FENCE_DT_US as f32 * 1e-6f32;
    assert_eq!(
        dt.to_bits(),
        0.015625f32.to_bits(),
        "FENCE_DT_US muss exakt 2^-6 s ergeben"
    );
    let mut s = 0.0f32;
    for _ in 0..64 {
        s += dt;
    }
    assert_eq!(
        s.to_bits(),
        1.0f32.to_bits(),
        "64 Schritte müssen exakt 1,0 s ergeben"
    );
    s += dt;
    assert!(s > 1.0, "65 Schritte müssen über 1,0 s liegen");
    let mut s = 0.0f32;
    for _ in 0..639 {
        s += dt;
    }
    assert!(s < 10.0, "639 Schritte müssen unter 10,0 s liegen");
    s += dt;
    assert_eq!(
        s.to_bits(),
        10.0f32.to_bits(),
        "640 Schritte müssen exakt 10,0 s ergeben"
    );
}

extern "C" {
    fn sinf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
}

/// Kurs in 0,1 Grad, an dem `libm::sinf`/`cosf` bitgleich zur C-libm sind.
/// Die Zufallsflüge wandern nur über solche Kurse, damit der Winkelvergleich
/// bitweise bleiben kann (siehe Dateikopf). Um höchstens 1 Grad weitergeschaltet,
/// terminiert spätestens bei Kurs 0, der nachweislich sicher ist.
#[allow(clippy::excessive_precision)] // Literal wie in C
fn safe_heading(mut yaw_ddeg: i16) -> i16 {
    loop {
        let rad = f32::from(yaw_ddeg) / 10.0 * 0.0174532925;
        // SAFETY: C-Signaturen `float sinf(float)`/`float cosf(float)` aus der
        // System-libm, dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        let safe = unsafe {
            libm::sinf(rad).to_bits() == sinf(rad).to_bits()
                && libm::cosf(rad).to_bits() == cosf(rad).to_bits()
        };
        if safe {
            return yaw_ddeg;
        }
        yaw_ddeg = (yaw_ddeg + 1).rem_euclid(3600);
    }
}

/// C-Seite eines Regelschritts: `positionControl()` und danach `autopilotAngle`.
/// `autopilotAngle` ist in C eine globale Variable (`extern` im Header,
/// `src/main/flight/autopilot_multirotor.h:32`), kein `static` — darum ohne
/// Dateiprefix, der nur für modulinterne Namen auflösbar ist.
fn c_step(fc: &Fc) -> (bool, [f32; 2]) {
    // SAFETY: Signatur aus autopilot_multirotor.h (`bool positionControl(void)`).
    let ok = unsafe { fc.func::<extern "C" fn() -> bool>("positionControl")() };
    (ok, fc.read("autopilotAngle"))
}

/// Stellt die Werte nach C, die `autopilotInit` und `resetPositionControl`
/// stehen lassen, ein frisches `PositionControl`/`YawControl` aber bei 0
/// starten (vgl. `reset_c_yaw` im Gier-Test).
fn reset_c_position(fc: &Fc) {
    fc.write("autopilot_multirotor.c:isPositionHeld", false);
    fc.write("autopilot_multirotor.c:headingRecoveryPitchDeg", 0.0f32);
    fc.write("autopilotAngle", [0.0f32; 2]);
    fc.write("autopilot_multirotor.c:apYawHoldHeadingDeg", 0.0f32);
    fc.write("autopilot_multirotor.c:apExternalYawTargetDeg", 0.0f32);
}

/// `positionEstimatorEnableXY(true)` einmal zu Testbeginn: Der Aufrufer von
/// `reset` hat das in echt schon erledigt. Ohne es würde C beim ersten
/// `resetPositionControl` die Schätzung auf 0 setzen, weil XY noch aus ist.
fn enable_c_xy(fc: &Fc) {
    // SAFETY: Signatur aus position_estimator.h (`void positionEstimatorEnableXY(bool)`).
    unsafe { fc.func::<extern "C" fn(bool)>("positionEstimatorEnableXY")(true) };
}

/// Knüppelstatus auf beiden Seiten. C: `setSticksActiveStatus`.
fn set_sticks_both(fc: &Fc, ctrl: &mut PositionControl, on: bool) {
    // SAFETY: Signatur aus autopilot_multirotor.h (`void setSticksActiveStatus(bool)`).
    unsafe { fc.func::<extern "C" fn(bool)>("setSticksActiveStatus")(on) };
    ctrl.set_sticks_active(on);
}

/// Zielgeschwindigkeit auf beiden Seiten. C: `setTargetVelocity`.
fn set_target_velocity_both(fc: &Fc, ctrl: &mut PositionControl, ef: [f32; 2], abort: bool) {
    // SAFETY: `vector2_t` ist zwei float (Ost, Nord); Signatur aus autopilot_multirotor.h.
    unsafe { fc.func::<extern "C" fn(*const [f32; 2], bool)>("setTargetVelocity")(&ef, abort) };
    ctrl.set_target_velocity(ef, abort);
}

/// Nase nach vorn auf beiden Seiten. C: `pitchForwardOverride`.
fn set_pitch_forward_both(fc: &Fc, ctrl: &mut PositionControl, on: bool) {
    // SAFETY: Signatur aus autopilot_multirotor.h (`void pitchForwardOverride(bool)`).
    unsafe { fc.func::<extern "C" fn(bool)>("pitchForwardOverride")(on) };
    ctrl.set_pitch_forward(on);
}

/// Flugbeginn auf beiden Seiten: neue Einstellung, `autopilotInit` und
/// `resetPositionControl` in C, `new` und `reset` in Rust. Die Schätzung steht
/// vorher auf `est0`, denn C liest sie in `resetPositionControl`; XY ist schon
/// enabled ([`enable_c_xy`]), darum verändert der Aufruf sie nicht mehr.
fn start_flight(
    fc: &Fc,
    cfg: &Config,
    ap_cfg: &AutopilotConfig,
    est0: &Estimate,
) -> (PositionControl, YawControl) {
    fc.set_config(cfg);
    fc.call("autopilotInit");
    set_c_estimate(fc, est0);
    // SAFETY: Signatur aus autopilot_multirotor.h (`void resetPositionControl(unsigned)`).
    unsafe { fc.func::<extern "C" fn(u32)>("resetPositionControl")(100) };
    reset_c_position(fc);
    let mut ctrl = PositionControl::new(ap_cfg);
    ctrl.reset(est0, ap_cfg);
    let mut yaw = YawControl::new(ap_cfg);
    // Wie der Aufrufer in echt nach `reset`: den Gierregler abstellen
    // (C erledigt das in `resetPositionControl` selbst).
    yaw.disable();
    (ctrl, yaw)
}

/// Ein Regelschritt auf beiden Seiten mit anschließendem bitweisen Vergleich
/// von Rückgabewert und Winkel. Liefert das Rust-Ergebnis.
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    ctrl: &mut PositionControl,
    yaw: &mut YawControl,
    ap_cfg: &AutopilotConfig,
    est: &Estimate,
    sh: &Shared,
    measured_us: i32,
    heading_valid: bool,
    yaw_reversed: bool,
    what: &str,
) -> bool {
    set_c_estimate(fc, est);
    shared_to_c(fc, sh);
    set_heading_valid(fc, heading_valid);
    set_interval(fc, measured_us);
    let (c_ok, c_angle) = c_step(fc);
    let inp = PosInputs {
        est,
        sh,
        cfg: ap_cfg,
        interval_us: task_interval_us(measured_us, POSHOLD_NOMINAL_US),
        yaw_reversed,
        heading_valid,
    };
    let r_ok = ctrl.update(&inp, yaw);
    assert_eq!(c_ok, r_ok, "{what}: Rückgabe: C {c_ok}, Rust {r_ok}");
    assert_bits(&c_angle, &ctrl.angle(), what);
    r_ok
}

/// Simulierte Lage für die Schätzung. Der Test erzeugt sie selbst; beide
/// Seiten bekommen denselben Wert.
struct Craft {
    pos: [f32; 3],
    vel: [f32; 3],
    acc: [f32; 3],
}

impl Craft {
    fn new() -> Self {
        Self {
            pos: [0.0; 3],
            vel: [0.0; 3],
            acc: [0.0; 3],
        }
    }

    fn estimate(&self, valid_xy: bool) -> Estimate {
        Estimate {
            position: self.pos,
            velocity: self.vel,
            acceleration: self.acc,
            trust_xy: 1.0,
            trust_z: 1.0,
            valid_xy,
            valid_z: true,
        }
    }

    /// Weicher Schritt auf der Ebene: Beschleunigung wandert, Geschwindigkeit
    /// und Position folgen.
    fn step(&mut self, rng: &mut Rng, dt: f32) {
        for axis in [EAST, NORTH] {
            self.acc[axis] =
                (self.acc[axis] + rng.f32_range(-400.0, 400.0) * dt).clamp(-1500.0, 1500.0);
            self.vel[axis] = (self.vel[axis] + self.acc[axis] * dt).clamp(-2000.0, 2000.0);
            self.pos[axis] += self.vel[axis] * dt;
        }
    }

    /// Sprung in Position und Geschwindigkeit (Ausreisser, Umkehr, Flyaway).
    fn jump(&mut self, rng: &mut Rng) {
        self.pos[EAST] += rng.f32_range(-6000.0, 6000.0);
        self.pos[NORTH] += rng.f32_range(-6000.0, 6000.0);
        self.vel[EAST] = rng.f32_range(-1500.0, 1500.0);
        self.vel[NORTH] = rng.f32_range(-1500.0, 1500.0);
    }
}

/// ruhige Lage für gerichtete Tests: scharf, POS_HOLD, Knüppel in der Mitte,
/// Kurs 0 (bitweise sicher, siehe [`safe_heading`]). `max_rc_rate` muss
/// ungleich 0 sein, denn `sticksSetTargetVelocity` rechnet auch in der
/// Bremsphase mit ihm.
fn directed_shared() -> Shared {
    let mut sh = Shared::new();
    sh.arming_flags = arming::ARMED;
    sh.set_mode(mode::POS_HOLD, true);
    sh.max_rc_rate = [500.0, 500.0, 500.0];
    sh
}

/// Mittlere Einstellung für die gerichteten Tests.
fn directed_config(cfg: &mut Config) {
    let ap = cfg.get_mut::<AutopilotConfig>();
    ap.positionP = 100;
    ap.positionI = 50;
    ap.positionD = 80;
    ap.positionA = 40;
    ap.positionF = 60;
    ap.positionCutoff = 30;
    ap.stopThreshold = 50;
    ap.maxAngle = 45;
    ap.velocityDragCoeff = 100;
    ap.maxVelocity = 1000;
    ap.stickDeadband = 50;
    ap.yawP = 100;
    ap.maxYawRate = 200;
}

/// `libm::sinf`/`cosf` gegen das C-`sinf`/`cosf` über alle Kurswerte, die
/// `DECIDEGREES_TO_RADIANS` aus einem i16 erzeugen kann. Bitweise Gleichheit
/// gilt nicht überall (beide Bibliotheken runden die Argumentreduktion
/// unterschiedlich), darum prüft der Test die garantierte Eigenschaft aus den
/// Portierungsregeln: relative Abweichung höchstens 1e-5. Gezählt wird, an wie
/// vielen Werten sie bitweise verschieden sind — genau diese Kurse schließt
/// [`safe_heading`] von den Zufallsflügen aus. Für Kurs 0 — die Lage der
/// gerichteten Tests — muss die Gleichheit bitweise sein.
#[test]
#[allow(clippy::excessive_precision)] // Literal wie in C
fn libm_sincos_within_tolerance() {
    let mut bit_mismatch = 0u32;
    for yaw in -32768i32..=32767 {
        let rad = yaw as f32 / 10.0 * 0.0174532925;
        // SAFETY: C-Signatur `float sinf(float)` aus der libm des Systems,
        // dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        unsafe {
            for (rust, c) in [(libm::sinf(rad), sinf(rad)), (libm::cosf(rad), cosf(rad))] {
                if rust.to_bits() != c.to_bits() {
                    bit_mismatch += 1;
                }
                assert!(
                    rust == c || (rust - c).abs() <= 1e-5 * rust.abs().max(c.abs()),
                    "libm weicht bei Kurs {yaw} (rad {rad}) zu stark ab: Rust {rust}, C {c}"
                );
            }
        }
    }
    assert_eq!(libm::sinf(0.0f32).to_bits(), 0.0f32.to_bits());
    assert_eq!(libm::cosf(0.0f32).to_bits(), 1.0f32.to_bits());
    eprintln!("libm sinf/cosf: {bit_mismatch} von 131072 Werten bitweise verschieden");
}

/// 200 Flüge zu 1000 Schritten mit zufälliger `AutopilotConfig` (auch
/// `stopThreshold` 0 und 100, `velocityDragCoeff` 0 und 255, `maxAngle` 0),
/// Abstand 5 bis 40 ms, Knüppel aktiv und losgelassen, Betriebsarten POS_HOLD
/// und GPS_RESCUE mit `setTargetVelocity`, dazu Abbruch, ungültige Schätzung
/// und Nase nach vorn. Nach jedem Schritt müssen Rückgabewert und Winkel
/// bitgleich sein. Der Kurs wandert über die bitweise sicheren Werte
/// ([`safe_heading`]), siehe Dateikopf. Die Zähler am Ende zeigen, dass jeder
/// Zweig wirklich vorkam.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let mut rng = Rng::new(1554);

    let mut count_sticks = 0u32;
    let mut count_rescue = 0u32;
    let mut count_invalid = 0u32;
    let mut count_pitch_fwd = 0u32;
    let mut count_abort = 0u32;
    let mut count_false = 0u32;
    let mut count_hold = 0u32;

    for flight in 0..200u32 {
        {
            let ap = cfg.get_mut::<AutopilotConfig>();
            ap.positionP = pick(&mut rng, 0, 255) as u8;
            ap.positionI = pick(&mut rng, 0, 255) as u8;
            ap.positionD = pick(&mut rng, 0, 255) as u8;
            ap.positionA = pick(&mut rng, 0, 255) as u8;
            ap.positionF = pick(&mut rng, 0, 255) as u8;
            ap.positionCutoff = pick(&mut rng, 0, 255) as u8;
            ap.stopThreshold = match flight % 4 {
                0 => 0,
                1 => 100,
                _ => pick(&mut rng, 0, 100) as u8,
            };
            ap.maxAngle = if flight % 5 == 0 {
                0
            } else {
                pick(&mut rng, 0, 90) as u8
            };
            ap.velocityDragCoeff = match flight % 4 {
                2 => 0,
                3 => 255,
                _ => pick(&mut rng, 0, 255) as u8,
            };
            ap.maxVelocity = pick(&mut rng, 0, 3000) as u16;
            ap.stickDeadband = pick(&mut rng, 0, 600) as u16;
            ap.yawP = pick(&mut rng, 0, 255) as u8;
            ap.maxYawRate = pick(&mut rng, 0, 255) as u8;
            cfg.get_mut::<RcControlsConfig>().yaw_control_reversed = pick(&mut rng, 0, 1) as u8;
        }
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

        // Flugbeginn mit Anfangsgeschwindigkeit, damit das Bremsen auch vom
        // Start weg läuft.
        let mut craft = Craft::new();
        craft.vel[EAST] = rng.f32_range(-800.0, 800.0);
        craft.vel[NORTH] = rng.f32_range(-800.0, 800.0);
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);

        let mut sh = directed_shared();
        let mut sticks_on = false;
        let mut pitch_fwd = false;

        for step in 0..1000u32 {
            let what = format!("Flug {flight}, Schritt {step}");
            let measured_us = pick(&mut rng, 5_000, 40_000);
            let dt = measured_us as f32 * 1e-6;

            craft.step(&mut rng, dt);
            if step % 97 == 96 {
                craft.jump(&mut rng);
            }

            // Knüppel aktiv und losgelassen.
            if step % 31 == 30 {
                sticks_on = !sticks_on;
                set_sticks_both(&fc, &mut ctrl, sticks_on);
            }
            if sticks_on && !sh.in_mode(mode::GPS_RESCUE) {
                count_sticks += 1;
            }

            // Betriebsart: POS_HOLD, GPS_RESCUE mit Zielgeschwindigkeit, oder keine.
            sh.flight_mode = match pick(&mut rng, 0, 5) {
                0..=2 => mode::POS_HOLD,
                3..=4 => mode::GPS_RESCUE,
                _ => 0,
            };
            if sh.in_mode(mode::GPS_RESCUE) {
                count_rescue += 1;
            }
            if sh.in_mode(mode::GPS_RESCUE) && step % 7 == 6 {
                let ef = [
                    rng.f32_range(-1000.0, 1000.0),
                    rng.f32_range(-1000.0, 1000.0),
                ];
                let abort = pick(&mut rng, 0, 9) == 0;
                if abort {
                    count_abort += 1;
                }
                set_target_velocity_both(&fc, &mut ctrl, ef, abort);
            }

            // Nase nach vorn gelegentlich an und aus.
            if step % 89 == 88 {
                pitch_fwd = !pitch_fwd;
                set_pitch_forward_both(&fc, &mut ctrl, pitch_fwd);
            }
            if pitch_fwd {
                count_pitch_fwd += 1;
            }

            // Kurs wandert über bitweise sichere Werte, Knüppelwerte für
            // `sticksSetTargetVelocity`.
            let yaw_ddeg = safe_heading(
                (i32::from(sh.attitude[YAW]) + pick(&mut rng, -300, 300)).rem_euclid(3600) as i16,
            );
            sh.attitude = [0, 0, yaw_ddeg];
            sh.setpoint = [
                rng.f32_range(-500.0, 500.0),
                rng.f32_range(-500.0, 500.0),
                rng.f32_range(-500.0, 500.0),
            ];
            sh.max_rc_rate = [
                rng.f32_range(100.0, 1000.0),
                rng.f32_range(100.0, 1000.0),
                500.0,
            ];

            let valid_xy = pick(&mut rng, 0, 19) > 0;
            if !valid_xy {
                count_invalid += 1;
            }
            let heading_valid = pick(&mut rng, 0, 9) > 0;
            let est = craft.estimate(valid_xy);

            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                measured_us,
                heading_valid,
                yaw_reversed,
                &what,
            );
            if ok {
                count_hold += 1;
            } else {
                count_false += 1;
            }
        }
    }
    // Jeder Zweig muss wirklich vorgekommen sein (spec/oracle-fc.md).
    assert!(count_sticks > 0, "Knüppel-Zweig nie aktiv");
    assert!(count_rescue > 0, "Rescue-Zweig nie aktiv");
    assert!(count_invalid > 0, "ungültige Schätzung nie vorgekommen");
    assert!(count_pitch_fwd > 0, "Nase nach vorn nie aktiv");
    assert!(count_abort > 0, "Abbruch nie angefordert");
    assert!(count_false > 0, "Fehlerpfad nie genommen");
    assert!(count_hold > 0, "Haltepfad nie genommen");
}

/// Bremsen mit drei Enden: Stillstand (Geschwindigkeit unter die Austrittsschwelle),
/// Umkehr (Geschwindigkeitsvektor gegen die Eintrittsrichtung) und Timeout
/// (1,2 s). Jeder Schritt bitweise gegen C verglichen.
#[test]
fn braking_ends_match_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let sh = directed_shared();

    for scenario in 0..3u32 {
        // Start mit 600 cm/s nach Osten: Austrittsschwelle max(1, 600*50*0.01) = 300.
        let mut craft = Craft::new();
        craft.vel[EAST] = 600.0;
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        let what = format!("Bremsen {scenario}");
        let mut triggered = false;

        for step in 0..150u32 {
            let dt = 0.01f32;
            match scenario {
                // Stillstand: Geschwindigkeit klingt ab, unter 300 cm/s fängt der Fangpunkt.
                0 => {
                    craft.vel[EAST] *= 0.8;
                    craft.pos[EAST] += craft.vel[EAST] * dt;
                    triggered |= craft.vel[EAST].abs() < 300.0;
                }
                // Umkehr: erst geradeaus, dann gegen die Eintrittsrichtung.
                1 => {
                    if step == 10 {
                        craft.vel[EAST] = -200.0;
                    }
                    craft.pos[EAST] += craft.vel[EAST] * dt;
                    triggered |= craft.vel[EAST] < 0.0;
                }
                // Timeout: Geschwindigkeit bleibt, nach 1,2 s gibt das Bremsen auf.
                _ => {
                    craft.pos[EAST] += craft.vel[EAST] * dt;
                    triggered |= step >= 120; // 120 Schritte zu 10 ms = 1,2 s
                }
            }
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("{what}, Schritt {step}"),
            );
            assert!(ok, "{what}, Schritt {step}: Rückgabe muss true bleiben");
        }
        assert!(triggered, "{what}: auslösender Zustand wurde nie erreicht");
    }
}

/// Der Zaun gegen eine davonlaufende Schätzung: Ausreisser von 0,9 s (alter
/// Winkel bleibt), 1,1 s (einmaliges Neu-Ankern), zweimal 1,1 s (Fehler,
/// waagrecht) und mit 10 s Ruhe dazwischen (Retry wieder frei).
#[test]
fn fence_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    /// Flug vorbereiten: Start in Ruhe, dann sitzt der Kopter 50 cm neben dem
    /// Fangpunkt, damit der Winkel ungleich 0 ist und das Einfrieren sichtbar wird.
    fn settled(
        fc: &Fc,
        cfg: &Config,
        ap_cfg: &AutopilotConfig,
        yaw_reversed: bool,
    ) -> (PositionControl, YawControl, Craft, Shared) {
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(fc, cfg, ap_cfg, &est0);
        let sh = directed_shared();
        // Zwei Schritte in Ruhe: erster fängt den Punkt (Bremsende durch
        // Stillstand), zweiter ist settled hold.
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                fc,
                &mut ctrl,
                &mut yaw,
                ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Vorlauf {step}"),
            );
        }
        // 50 cm neben den Fangpunkt setzen und einpendeln lassen.
        craft.pos[EAST] = 50.0;
        for step in 0..20 {
            let est = craft.estimate(true);
            run_step(
                fc,
                &mut ctrl,
                &mut yaw,
                ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Einpendeln {step}"),
            );
        }
        (ctrl, yaw, craft, sh)
    }

    // 0,9 s Ausreisser: der alte Winkel bleibt stehen, die Rückgabe true.
    {
        let (mut ctrl, mut yaw, mut craft, sh) = settled(&fc, &cfg, &ap_cfg, yaw_reversed);
        let frozen = ctrl.angle();
        assert!(
            frozen[0] != 0.0 || frozen[1] != 0.0,
            "Winkel vor dem Ausreisser ungleich 0"
        );
        craft.pos[EAST] = 5050.0; // 50 m vom Anker weg, Zaun bei 20 m
        for step in 0..90 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("0,9 s, Schritt {step}"),
            );
            assert!(ok, "0,9 s, Schritt {step}: Rückgabe muss true bleiben");
            assert_eq!(
                ctrl.angle().map(f32::to_bits),
                frozen.map(f32::to_bits),
                "0,9 s, Schritt {step}: Winkel muss eingefroren bleiben"
            );
        }
        // Zurück in den Zaun: normal weiterregeln.
        craft.pos[EAST] = 50.0;
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            "0,9 s, zurück",
        );
    }

    // 1,1 s Ausreisser: einmaliges Neu-Ankern, Rückgabe bleibt true.
    {
        let (mut ctrl, mut yaw, mut craft, sh) = settled(&fc, &cfg, &ap_cfg, yaw_reversed);
        let frozen = ctrl.angle();
        craft.pos[EAST] = 5050.0;
        let mut reanchored = false;
        for step in 0..115 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("1,1 s, Schritt {step}"),
            );
            assert!(ok, "1,1 s, Schritt {step}: Rückgabe muss true bleiben");
            if step < 95 {
                assert_eq!(
                    ctrl.angle().map(f32::to_bits),
                    frozen.map(f32::to_bits),
                    "1,1 s, Schritt {step}: Winkel muss noch eingefroren sein"
                );
            }
            if ctrl.angle().map(f32::to_bits) != frozen.map(f32::to_bits) {
                reanchored = true;
            }
        }
        assert!(
            reanchored,
            "1,1 s: nach dem Auslösen muss neu verankert werden"
        );
    }

    // Zweimal 1,1 s: beim zweiten Mal ist der Retry verbraucht — waagrecht und Fehler.
    {
        let (mut ctrl, mut yaw, mut craft, sh) = settled(&fc, &cfg, &ap_cfg, yaw_reversed);
        let frozen = ctrl.angle();
        craft.pos[EAST] = 5050.0;
        let mut reanchored_at = None;
        for step in 0..115 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("zweimal, erster Ausreisser {step}"),
            );
            if reanchored_at.is_none() && ctrl.angle().map(f32::to_bits) != frozen.map(f32::to_bits)
            {
                reanchored_at = Some(step);
            }
        }
        let first = reanchored_at.expect("erster Ausreisser muss neu verankern");
        // Zweiter Ausreisser ab dem neuen Anker.
        craft.pos[EAST] = 10050.0;
        let mut failed = false;
        for step in 0..115 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("zweimal, zweiter Ausreisser {step}"),
            );
            if !ok {
                failed = true;
                assert_eq!(
                    ctrl.angle().map(f32::to_bits),
                    [0.0f32.to_bits(); 2],
                    "zweimal: bei Fehler waagrecht"
                );
            }
        }
        assert!(
            failed,
            "zweimal: zweiter Ausreisser muss fehlschlagen (erster bei Schritt {first})"
        );
        // Danach schlägt jeder weitere Schritt sofort wieder fehl.
        for step in 0..5 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("zweimal, danach {step}"),
            );
            assert!(!ok, "zweimal, danach {step}: muss fehlschlagen");
        }
    }

    // 10 s Ruhe dazwischen: der Retry ist wieder frei, der zweite Ausreisser
    // verankert neu statt zu scheitern. Während der Ruhe steht der Kopter
    // 50 cm neben dem Anker, damit der Winkel ungleich 0 bleibt und das neue
    // Ankern sichtbar wird (am Anker selbst wäre der Winkel vorher wie
    // nachher 0).
    {
        let (mut ctrl, mut yaw, mut craft, sh) = settled(&fc, &cfg, &ap_cfg, yaw_reversed);
        let frozen = ctrl.angle();
        craft.pos[EAST] = 5050.0;
        let mut reanchored = false;
        for step in 0..115 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Ruhe, erster Ausreisser {step}"),
            );
            if ctrl.angle().map(f32::to_bits) != frozen.map(f32::to_bits) {
                reanchored = true;
            }
        }
        assert!(reanchored, "Ruhe: erster Ausreisser muss neu verankern");
        // 11 s ruhig, 50 cm neben dem neuen Anker (innerhalb des Zauns):
        // violationFreeS über 10 s füllt den Retry auf.
        craft.pos[EAST] = 5100.0;
        for step in 0..1100 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Ruhe, ruhig {step}"),
            );
            assert!(ok, "Ruhe, ruhig {step}: Rückgabe muss true bleiben");
        }
        let frozen2 = ctrl.angle();
        assert!(
            frozen2[0] != 0.0 || frozen2[1] != 0.0,
            "Ruhe: Winkel vor dem zweiten Ausreisser ungleich 0"
        );
        // Zweiter Ausreisser: Retry wieder frei, also neu verankern statt Fehler.
        craft.pos[EAST] = 10050.0;
        let mut reanchored2 = false;
        for step in 0..115 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Ruhe, zweiter Ausreisser {step}"),
            );
            assert!(ok, "Ruhe, zweiter Ausreisser {step}: Retry ist wieder frei");
            if ctrl.angle().map(f32::to_bits) != frozen2.map(f32::to_bits) {
                reanchored2 = true;
            }
        }
        assert!(reanchored2, "Ruhe: zweiter Ausreisser muss neu verankern");
    }
}

/// Fehlerpfade: Abbruch über `setTargetVelocity`, ungültige Schätzung und
/// Nase nach vorn (35 Grad Nick). Die Reihenfolge der Prüfungen ist wie in C:
/// erst die Schätzung, dann der Abbruch, dann die Kursbergung.
#[test]
fn failure_paths_match_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let sh = directed_shared();

    let mut craft = Craft::new();
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
    for step in 0..2 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Vorlauf {step}"),
        );
    }
    craft.pos[EAST] = 50.0;
    for step in 0..20 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Einpendeln {step}"),
        );
    }
    let held = ctrl.angle();
    assert!(
        held[0] != 0.0 || held[1] != 0.0,
        "Winkel vor den Fehlerpfaden ungleich 0"
    );

    // Abbruch: Rückgabe false, der Winkel bleibt stehen.
    set_target_velocity_both(&fc, &mut ctrl, [100.0, -50.0], true);
    let est = craft.estimate(true);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Abbruch",
    );
    assert!(!ok, "Abbruch: Rückgabe muss false sein");
    assert_eq!(
        ctrl.angle().map(f32::to_bits),
        held.map(f32::to_bits),
        "Abbruch: Winkel bleibt stehen"
    );
    // Ohne Abbruch-Flag läuft es weiter; der Winkel wird dabei neu gerechnet.
    set_target_velocity_both(&fc, &mut ctrl, [100.0, -50.0], false);
    let est = craft.estimate(true);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Abbruch zurückgenommen",
    );
    assert!(ok, "Abbruch zurückgenommen: Rückgabe muss true sein");
    let resumed = ctrl.angle();

    // Ungültige Schätzung: Rückgabe false, Winkel bleibt stehen.
    let est = craft.estimate(false);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Schätzung ungültig",
    );
    assert!(!ok, "Schätzung ungültig: Rückgabe muss false sein");
    assert_eq!(
        ctrl.angle().map(f32::to_bits),
        resumed.map(f32::to_bits),
        "Schätzung ungültig: Winkel bleibt stehen"
    );
    let est = craft.estimate(true);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Schätzung wieder gültig",
    );
    assert!(ok, "Schätzung wieder gültig: Rückgabe muss true sein");

    // Nase nach vorn: waagrecht in Roll, 35 Grad in Nick, Rückgabe true.
    set_pitch_forward_both(&fc, &mut ctrl, true);
    assert!(
        ctrl.pitch_forward(),
        "Nase nach vorn: pitch_forward muss stehen"
    );
    // SAFETY: Signatur aus autopilot_multirotor.h (`bool isHeadingRecoveryActive(void)`).
    let c_recovery = unsafe { fc.func::<extern "C" fn() -> bool>("isHeadingRecoveryActive")() };
    assert_eq!(
        c_recovery,
        ctrl.pitch_forward(),
        "Nase nach vorn: isHeadingRecoveryActive"
    );
    let est = craft.estimate(true);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Nase nach vorn",
    );
    assert!(ok, "Nase nach vorn: Rückgabe muss true sein");
    assert_eq!(
        ctrl.angle().map(f32::to_bits),
        [0.0f32.to_bits(), 35.0f32.to_bits()],
        "Nase nach vorn: Winkel [0, 35]"
    );
    // Die Gültigkeit der Schätzung geht vor: ungültig schlägt die Nase nach vorn.
    let est = craft.estimate(false);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Nase nach vorn, Schätzung ungültig",
    );
    assert!(!ok, "Nase nach vorn + ungültig: Rückgabe muss false sein");
    // Wieder gültig und Nase zurück: normaler Betrieb.
    set_pitch_forward_both(&fc, &mut ctrl, false);
    assert!(
        !ctrl.pitch_forward(),
        "Nase zurück: pitch_forward muss weg sein"
    );
    let est = craft.estimate(true);
    let ok = run_step(
        &fc,
        &mut ctrl,
        &mut yaw,
        &ap_cfg,
        &est,
        &sh,
        10_000,
        true,
        yaw_reversed,
        "Nase zurück",
    );
    assert!(ok, "Nase zurück: Rückgabe muss true sein");
}

/// Sättigung am größten Winkel: Begrenzung auf `maxAngle`, `maxAngle` 0 und
/// die Anti-Windup-Sperre im Anker-aus-Zweig (Knüppel fliegt).
#[test]
fn saturation_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    // Begrenzung: kleiner maximaler Winkel, großer Positionsfehler.
    {
        cfg.get_mut::<AutopilotConfig>().maxAngle = 10;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let sh = directed_shared();
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Sättigung Vorlauf {step}"),
            );
        }
        craft.pos[EAST] = 500.0; // 5 m neben dem Fangpunkt
        for step in 0..30 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Sättigung {step}"),
            );
            let mag = ctrl.angle()[0].hypot(ctrl.angle()[1]);
            assert!(
                mag <= 10.0 + 0.01,
                "Sättigung {step}: Winkel {mag} über maxAngle"
            );
        }
    }

    // maxAngle 0: alles wird auf null skaliert, Vorzeichen wie in C.
    {
        cfg.get_mut::<AutopilotConfig>().maxAngle = 0;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let sh = directed_shared();
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("maxAngle 0 Vorlauf {step}"),
            );
        }
        craft.pos[EAST] = 500.0;
        craft.vel[NORTH] = 300.0;
        for step in 0..30 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("maxAngle 0, Schritt {step}"),
            );
            assert_eq!(
                ctrl.angle()[0].abs(),
                0.0,
                "maxAngle 0, Schritt {step}: Roll null"
            );
            assert_eq!(
                ctrl.angle()[1].abs(),
                0.0,
                "maxAngle 0, Schritt {step}: Nick null"
            );
        }
    }

    // Anti-Windup im Anker-aus-Zweig: Knüppel fliegt mit kleiner Winkelgrenze,
    // der virtuelle Abstandsfehler darf bei Sättigung nicht weiter wachsen.
    {
        cfg.get_mut::<AutopilotConfig>().maxAngle = 5;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let mut sh = directed_shared();
        sh.setpoint[PITCH] = 800.0; // voller Nick-Knüppel
        let craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        set_sticks_both(&fc, &mut ctrl, true);
        for step in 0..40 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Anti-Windup {step}"),
            );
            let mag = ctrl.angle()[0].hypot(ctrl.angle()[1]);
            assert!(
                mag <= 5.0 + 0.01,
                "Anti-Windup {step}: Winkel {mag} über maxAngle"
            );
        }
    }
}

/// Die direkten Methoden mitten im Flug: `init_hold`, `reanchor` und `reset`
/// auf beiden Seiten, dazwischen normale Schritte. Danach bleibt alles
/// bitgleich, auch weil C manche Zustände über ein `reset` stehen lässt.
#[test]
fn direct_methods_match_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let sh = directed_shared();
    let mut rng = Rng::new(1556);

    let mut craft = Craft::new();
    craft.vel[EAST] = 200.0;
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);

    for step in 0..200u32 {
        craft.step(&mut rng, 0.01);
        let est = craft.estimate(true);
        match step % 40 {
            39 => {
                // C: `initPositionHold` liest die aktuelle Schätzung.
                set_c_estimate(&fc, &est);
                fc.call("initPositionHold");
                ctrl.init_hold(&est, &ap_cfg);
            }
            19 => {
                set_c_estimate(&fc, &est);
                fc.call("positionControlReanchor");
                ctrl.reanchor(&est, &ap_cfg);
            }
            29 => {
                set_c_estimate(&fc, &est);
                // SAFETY: Signatur aus autopilot_multirotor.h.
                unsafe { fc.func::<extern "C" fn(u32)>("resetPositionControl")(100) };
                ctrl.reset(&est, &ap_cfg);
                // Wie der Aufrufer in echt: den Gierregler abstellen.
                yaw.disable();
            }
            _ => {}
        }
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Methoden {step}"),
        );
    }

    // `level`: waagrecht stellen bei ausgefallenen Sensoren
    // (C: `updatePosHold`, src/main/flight/pos_hold_multirotor.c:153).
    craft.pos[EAST] = 500.0;
    for step in 0..10 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("vor level {step}"),
        );
    }
    ctrl.level();
    assert_eq!(
        ctrl.angle().map(f32::to_bits),
        [0.0f32.to_bits(); 2],
        "level: Winkel muss +0,0 sein"
    );
}

/// `PositionControl::new` ohne `reset` gegen C nach `autopilotInit` ohne
/// `resetPositionControl`: `new` bildet den Ebenen-Teil von `autopilotInit`
/// (`src/main/flight/autopilot_multirotor.c:349`) ab, das u. a.
/// `ap.sticksActive = false` und `ap.isPosHoldBraking = false` setzt. Ein
/// frischer Regler darf darum weder mit aktivem Knüppel noch mit Bremse
/// starten; beides würde den ersten Durchlauf in einen anderen Modus schicken.
/// D und F stehen hier auf 0, damit allein der P-Term im Anker-aus-Zweig
/// entscheidet und nichts in die Sättigung läuft.
#[test]
fn init_without_reset_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    cfg.get_mut::<AutopilotConfig>().positionD = 0;
    cfg.get_mut::<AutopilotConfig>().positionF = 0;
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    // Wie nach `autopilotInit`: kein `resetPositionControl`, das ruft der
    // Aufrufer erst beim Scharfschalten. Die Statics stehen in einem frischen
    // Orakel auf 0; zur Eindeutigkeit trotzdem wie in `start_flight` schreiben.
    reset_c_position(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    let mut sh = directed_shared();
    sh.setpoint[PITCH] = 50.0; // Knüppel aus der Mitte: Zielgeschwindigkeit ungleich 0
    let mut craft = Craft::new();
    craft.pos[EAST] = 50.0;
    let est = craft.estimate(true);

    // Rust-Seite: nur `new`, kein `reset` — wie C nur `autopilotInit`.
    let mut ctrl = PositionControl::new(&ap_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable(); // C: `autopilotInit` ruft `disableYawControl`

    for step in 0..3 {
        set_c_estimate(&fc, &est);
        shared_to_c(&fc, &sh);
        set_heading_valid(&fc, true);
        set_interval(&fc, 10_000);
        let (c_ok, c_angle) = c_step(&fc);
        let inp = PosInputs {
            est: &est,
            sh: &sh,
            cfg: &ap_cfg,
            interval_us: task_interval_us(10_000, POSHOLD_NOMINAL_US),
            yaw_reversed,
            heading_valid: true,
        };
        let r_ok = ctrl.update(&inp, &mut yaw);
        let what = format!("Init ohne Reset {step}");
        assert_eq!(c_ok, r_ok, "{what}: Rückgabe: C {c_ok}, Rust {r_ok}");
        assert_bits(&c_angle, &ctrl.angle(), &what);
    }
    // Gegenprobe, dass der Test etwas prüft: bei korrektem Start (Knüppel aus,
    // Bremse endet durch Stillstand) bleibt der Winkel 0; mit fälschlich
    // aktivem Knüppel ab `new` entstünde über den virtuellen Abstandsfehler ein
    // Winkel ungleich 0 — dann wäre der Vergleich oben bereits angesprungen.
    assert_eq!(
        ctrl.angle().map(f32::to_bits),
        [(-0.0f32).to_bits(), 0.0f32.to_bits()],
        "Init ohne Reset: Winkel muss bei ruhender Lage 0 bleiben"
    );
}

/// `reset` mitten im Flug: C lässt `isPositionHeld` stehen und setzt
/// `ap.wasSticksActive = false` (`resetPositionControl`,
/// `src/main/flight/autopilot_multirotor.c:626`). Der erste Schritt danach in
/// GPS Rescue mit zwischen Reset und Schritt bewegter Schätzung zeigt, ob die
/// Knüppel-Historie wirklich gelöscht wurde: mit stehendem `wasSticksActive`
/// würde der Loslass-Zweig das Halteziel auf die neue Position ziehen statt
/// auf die beim Reset erfasste — der Abstandsfehler und damit der Winkel
/// wären anders.
#[test]
fn reset_clears_sticks_history_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let mut sh = directed_shared();

    let mut craft = Craft::new();
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
    // Zwei Schritte in Ruhe: der Regler läuft, `isPositionHeld` steht auf
    // beiden Seiten (C: `resetPositionControl` löscht es nicht).
    for step in 0..2 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Reset-Historie Vorlauf {step}"),
        );
    }

    // Reset mitten im Flug an Position A …
    craft.pos[EAST] = 1000.0;
    let est_a = craft.estimate(true);
    set_c_estimate(&fc, &est_a);
    // SAFETY: Signatur aus autopilot_multirotor.h (`void resetPositionControl(unsigned)`).
    unsafe { fc.func::<extern "C" fn(u32)>("resetPositionControl")(100) };
    ctrl.reset(&est_a, &ap_cfg);
    yaw.disable(); // wie der Aufrufer in echt; C erledigt es im Reset selbst

    // … und die ersten Schritte danach in GPS Rescue an Position B ungleich A.
    // Rescue führt das Halteziel mit der (hier 0) Zielgeschwindigkeit fort; der
    // Abstandsfehler muss sich aus Reset-Position A und aktueller Position B
    // ergeben, nicht aus B und B.
    sh.flight_mode = mode::GPS_RESCUE;
    craft.pos[EAST] = 1010.0;
    for step in 0..3 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Reset-Historie Rescue {step}"),
        );
    }
    // Gegenprobe: der Winkel muss ungleich 0 sein, sonst hat der Rescue-Schritt
    // den Abstandsfehler nie gesehen und der Test prüft nichts.
    assert!(
        ctrl.angle()[0] != 0.0 || ctrl.angle()[1] != 0.0,
        "Reset-Historie: Winkel muss aus dem Abstandsfehler A→B entstehen"
    );
}

/// Trend und "slowing" steuern den Zaun in der Bremsphase
/// (`xyBrakingUpdate`, `src/main/flight/autopilot_multirotor.c:1126`): solange
/// der Kopter wirklich langsamer wird, läuft der Zaun voraus, sonst läuft die
/// Verletzungsuhr wie beim settled hold. Der Test stellt den Trend durch lange
/// konstante Fahrt auf einen bekannten Wert ein (GPS Rescue kennt keinen
/// Zaun), macht dann die Bremse scharf und schickt einen Positions-Ausreisser
/// hinterher. Bei konstanter Geschwindigkeit ist "slowing" falsch → Uhr läuft,
/// nach über 1 s löst der Zaun aus und die Neu-Verankerung startet die
/// Bremszeit von vorn; mit gekipptem "slowing" oder falschem Trend-Faktor
/// läuft der Zaun voraus, löst nie aus und endet erst über den Timeout — ab
/// dann regeln beide Seiten verschiedene Modi und die Winkel laufen auseinander.
#[test]
fn braking_fence_slowing_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    // D und I klein halten, damit der Winkel in der Bremsphase unter maxAngle
    // bleibt: in der Sättigung würden die Winkel beider Seiten auf dasselbe
    // Bitmuster skaliert und der Moduswechsel ab dem Timeout unsichtbar.
    cfg.get_mut::<AutopilotConfig>().positionD = 1;
    cfg.get_mut::<AutopilotConfig>().positionI = 5;
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let mut sh = directed_shared();

    let mut craft = Craft::new();
    craft.vel[EAST] = 600.0;
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);

    // Trend einstellen: 1000 Schritte bei 600 cm/s, dann 200 bei 400 cm/s.
    // Danach steht der Trend bei etwa 404 cm/s — unter 400 + 20, also ist
    // "slowing" bei 400 cm/s falsch (ein `-` zu `+` oder `/` zu `*` kippt das).
    sh.flight_mode = mode::GPS_RESCUE;
    for (steps, speed) in [(1000, 600.0f32), (200, 400.0f32)] {
        craft.vel[EAST] = speed;
        for step in 0..steps {
            craft.pos[EAST] += speed * 0.01;
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Bremszaun Trend {speed} {step}"),
            );
        }
    }

    // Bremse scharf machen wie `initPositionHold` beim Betriebsartenwechsel.
    sh.flight_mode = mode::POS_HOLD;
    let est_c = craft.estimate(true);
    set_c_estimate(&fc, &est_c);
    fc.call("initPositionHold");
    ctrl.init_hold(&est_c, &ap_cfg);

    // Ausreisser um 50 m bei konstanter Geschwindigkeit 400 cm/s.
    craft.pos[EAST] += 5000.0;
    for step in 0..130 {
        craft.pos[EAST] += 400.0 * 0.01;
        let est = craft.estimate(true);
        let ok = run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            10_000,
            true,
            yaw_reversed,
            &format!("Bremszaun Ausreisser {step}"),
        );
        assert!(
            ok,
            "Bremszaun Ausreisser {step}: Rückgabe muss true bleiben"
        );
    }
}

/// Zaun-Grenze exakt treffen: bei [`FENCE_DT_US`] laufen 64 Additionen in f32
/// exakt auf 1,0 s — der strikte Vergleich `> SANITY_VIOLATION_LATCH_S` löst
/// erst bei 65 Schritten aus, ein `>=` einen Schritt früher. Block 1 fährt den
/// settled hold an die Grenze (Ausreisser,alter Winkel bleibt bis einschließlich
/// Schritt 65 stehen), Block 2 die Bremsphase (die Uhr läuft hier ohne
/// Halteprevious, der Winkel wird also jeden Schritt neu gerechnet — der
/// Auslöseschritt friert ihn genau einen Schritt ein).
#[test]
fn fence_latch_boundary_matches_c() {
    fence_dt_preconditions();
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let dt = FENCE_DT_US as f32 * 1e-6f32;

    // Block 1: settled hold. Schritt 1 endet das Bremsen durch Stillstand, ab
    // Schritt 2 ist settled hold aktiv.
    {
        let sh = directed_shared();
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                FENCE_DT_US,
                true,
                yaw_reversed,
                &format!("Grenze settled Vorlauf {step}"),
            );
        }
        // 50 cm neben den Anker: Winkel ungleich 0, Integral baut sich auf.
        craft.pos[EAST] = 50.0;
        for step in 0..20 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                FENCE_DT_US,
                true,
                yaw_reversed,
                &format!("Grenze settled Offset {step}"),
            );
        }
        let frozen = ctrl.angle();
        assert!(
            frozen[0] != 0.0 || frozen[1] != 0.0,
            "Grenze settled: Winkel vor dem Ausreisser ungleich 0"
        );
        // Ausreisser 50 m weg; die Uhr läuft ab dem ersten Excursion-Schritt.
        craft.pos[EAST] = 5050.0;
        for step in 1..=70 {
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                FENCE_DT_US,
                true,
                yaw_reversed,
                &format!("Grenze settled Excursion {step}"),
            );
            assert!(ok, "Grenze settled Excursion {step}: Rückgabe true");
            if step <= 65 {
                // Bis einschließlich 65 (Uhr <= 1,0 s bzw. Auslöseschritt, der
                // vor dem Rechnen zurückkehrt) muss der alte Winkel stehen.
                assert_eq!(
                    ctrl.angle().map(f32::to_bits),
                    frozen.map(f32::to_bits),
                    "Grenze settled Excursion {step}: Winkel muss eingefroren bleiben"
                );
            }
        }
        // Gegenprobe: nach dem Auslösen und Neu-Verankern wird wieder gerechnet.
        assert_ne!(
            ctrl.angle().map(f32::to_bits),
            frozen.map(f32::to_bits),
            "Grenze settled: nach dem Auslösen muss neu verankert werden"
        );
    }

    // Block 2: Bremsphase. Die Geschwindigkeit wächst je Schritt, damit sich
    // der Winkel bei jedem gerechneten Schritt ändert und ein eingefrorener
    // Winkel sofort sichtbar wird. D, I, A und F stehen hier auf kleinen
    // Werten, damit der Winkel unter `maxAngle` bleibt: in der Sättigung
    // würden aufeinanderfolgende Winkel auf dasselbe Bitmuster skaliert und
    // ein eingefrorener Winkel wäre unsichtbar.
    {
        cfg.get_mut::<AutopilotConfig>().positionD = 1;
        cfg.get_mut::<AutopilotConfig>().positionI = 0;
        cfg.get_mut::<AutopilotConfig>().positionA = 0;
        cfg.get_mut::<AutopilotConfig>().positionF = 0;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let sh = directed_shared();
        let mut craft = Craft::new();
        craft.vel[EAST] = 600.0;
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        let mut angle64 = [0u32; 2];
        let mut angle65 = [0u32; 2];
        let mut angle66 = [0u32; 2];
        for step in 1..=70i32 {
            craft.vel[EAST] = 600.0 + 10.0 * step as f32;
            craft.pos[EAST] += craft.vel[EAST] * dt;
            if step == 2 {
                craft.pos[EAST] += 5000.0; // Ausreisser mitten in der Bremsphase
            }
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                FENCE_DT_US,
                true,
                yaw_reversed,
                &format!("Grenze Bremse {step}"),
            );
            assert!(ok, "Grenze Bremse {step}: Rückgabe muss true bleiben");
            let bits = ctrl.angle().map(f32::to_bits);
            match step {
                64 => angle64 = bits,
                65 => angle65 = bits,
                66 => angle66 = bits,
                _ => {}
            }
        }
        // Gegenprobe: Schritt 65 wird noch gerechnet (Uhr exakt 1,0 s, nicht
        // darüber), Schritt 66 löst aus und kehrt vor dem Rechnen zurück —
        // genau dort friert der Winkel einen Schritt ein. Ohne Auslöser wäre
        // Schritt 66 wie jeder andere gerechnet worden.
        assert_ne!(
            angle65, angle64,
            "Grenze Bremse: Schritt 65 muss noch gerechnet werden"
        );
        assert_eq!(
            angle66, angle65,
            "Grenze Bremse: Schritt 66 muss der Auslöseschritt sein (Winkel eingefroren)"
        );
    }
}

/// Die Retry-Aufladung an der 10-s-Grenze: `violationFreeS > 10.0` gibt den
/// einmaligen Neu-Verankerungs-Versuch zurück, `>=` einen Schritt früher.
/// Bei [`FENCE_DT_US`] steht die Uhr nach genau 640 ruhigen settled-Schritten
/// exakt auf 10,0 s. Der Test verbraucht den Retry mit einem ersten Ausreisser,
/// lässt die Uhr auf exakt 10,0 s laufen und schickt sofort den zweiten
/// Ausreisser hinterher: C (strikt `>`) hat den Retry noch verbraucht und
/// meldet Fehler, ein `>=` würde neu verankern und true melden.
#[test]
fn fence_replenish_boundary_matches_c() {
    fence_dt_preconditions();
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let sh = directed_shared();

    let mut craft = Craft::new();
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
    for step in 0..2 {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            FENCE_DT_US,
            true,
            yaw_reversed,
            &format!("Retry-Grenze Vorlauf {step}"),
        );
    }

    // Erster Ausreisser: verbraucht den Retry (Neu-Verankerung, Rückgabe true).
    craft.pos[EAST] = 5050.0;
    for step in 1..=65 {
        let est = craft.estimate(true);
        let ok = run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            FENCE_DT_US,
            true,
            yaw_reversed,
            &format!("Retry-Grenze erster Ausreisser {step}"),
        );
        assert!(ok, "Retry-Grenze erster Ausreisser {step}: Rückgabe true");
    }
    // Ein Schritt Bremsen, das durch Stillstand endet und den Punkt erfasst.
    {
        let est = craft.estimate(true);
        let ok = run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            FENCE_DT_US,
            true,
            yaw_reversed,
            "Retry-Grenze Bremsende",
        );
        assert!(ok, "Retry-Grenze Bremsende: Rückgabe true");
    }
    // Genau 640 ruhige settled-Schritte: die Uhr steht danach exakt auf 10,0 s.
    for step in 1..=640 {
        let est = craft.estimate(true);
        let ok = run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            FENCE_DT_US,
            true,
            yaw_reversed,
            &format!("Retry-Grenze ruhig {step}"),
        );
        assert!(ok, "Retry-Grenze ruhig {step}: Rückgabe true");
    }
    // Sofort der zweite Ausreisser (kein weiterer ruhiger Schritt dazwischen,
    // der die Uhr über 10,0 s heben würde): C meldet Fehler, weil der Retry
    // bei exakt 10,0 s noch nicht zurückgegeben ist.
    craft.pos[EAST] = 10050.0;
    for step in 1..=70 {
        let est = craft.estimate(true);
        let ok = run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            FENCE_DT_US,
            true,
            yaw_reversed,
            &format!("Retry-Grenze zweiter Ausreisser {step}"),
        );
        if step <= 64 {
            assert!(
                ok,
                "Retry-Grenze zweiter Ausreisser {step}: Uhr unter 1,0 s"
            );
        } else {
            assert!(
                !ok,
                "Retry-Grenze zweiter Ausreisser {step}: Retry verbraucht, muss fehlschlagen"
            );
            assert_eq!(
                ctrl.angle().map(f32::to_bits),
                [0.0f32.to_bits(); 2],
                "Retry-Grenze zweiter Ausreisser {step}: bei Fehler waagrecht"
            );
        }
    }
}

/// Die F-Filter-Verstärkung wird nur bei über 5 % Intervallabweichung
/// nachgestellt (`updatePidLpfGains`, `src/main/flight/autopilot_multirotor.c:331`).
/// Bei exakt 5 % stellt der strikte Vergleich `<` noch nach, ein `<=` nicht
/// mehr. Der Test stellt zuerst auf 17200 µs nach und fährt dann mit 18060 µs
/// fort — in f32 exakt 5 % über 17200 µs — bei aktivem Knüppel, damit der
/// F-Term ungleich 0 ist und die Filterverstärkung im Winkel sichtbar wird.
/// Die Vorsicherung rechnet die Grenzbedingung in f32 nach.
#[test]
fn lpf_gain_boundary_matches_c() {
    let us1 = 17_200i32;
    let us2 = 18_060i32;
    let dt1 = us1 as f32 * 1e-6f32;
    let dt2 = us2 as f32 * 1e-6f32;
    // posLpfDtS nach `autopilotInit`: HZ_TO_INTERVAL(100) = 1.0f/100.
    let base = 1.0f32 / 100.0f32;
    assert_eq!(base.to_bits(), 0.01f32.to_bits());
    assert!(
        libm::fabsf(dt1 - base) >= 0.05f32 * base,
        "erster Schritt muss die Nachstellung auslösen"
    );
    assert_eq!(
        libm::fabsf(dt2 - dt1).to_bits(),
        (0.05f32 * dt1).to_bits(),
        "zweiter Schritt muss exakt 5 % über dt1 liegen"
    );

    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let mut sh = directed_shared();
    sh.setpoint[PITCH] = 25.0; // Zielgeschwindigkeit ungleich 0 → F-Term ungleich 0

    let craft = Craft::new();
    let est0 = craft.estimate(true);
    let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
    set_sticks_both(&fc, &mut ctrl, true);

    for (step, us) in [(1, us1), (2, us2), (3, us2), (4, us2)] {
        let est = craft.estimate(true);
        run_step(
            &fc,
            &mut ctrl,
            &mut yaw,
            &ap_cfg,
            &est,
            &sh,
            us,
            true,
            yaw_reversed,
            &format!("Filtergrenze {step}"),
        );
    }
    // Gegenprobe: der F-Term muss im Winkel angekommen sein, sonst prüft der
    // Test die Filterverstärkung ins Leere.
    assert!(
        ctrl.angle()[0] != 0.0 || ctrl.angle()[1] != 0.0,
        "Filtergrenze: Winkel muss ungleich 0 sein"
    );
}

/// Geschwindigkeitsgrenzen des Bremsens exakt treffen, die die Zufallsflüge
/// nie erreichen: die Eintrittsrichtung bei exakt `BRAKING_EXIT_SPEED_MIN`
/// (1,0 cm/s, striktes `>` in `setBrakingMode`, C :575) und der Stillstand bei
/// exakt der Austrittsschwelle (striktes `<` in `xyBrakingUpdate`, C :1149).
/// Ein `>=` oder `<=` an ihrer Stelle wäre hier sichtbar. Während des Bremsens
/// bei konstanter Geschwindigkeit bleibt der Winkel konstant (nur der D-Term,
/// Abstandsfehler 0, Integral eingefroren, F gefiltert auf 0); ein
/// Moduswechsel ändert ihn sofort. D ist klein, damit der Winkel unter
/// `maxAngle` bleibt und ein Wechsel nicht in der Sättigung unsichtbar wird.
#[test]
fn braking_speed_boundaries_match_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    directed_config(&mut cfg);
    {
        let ap = cfg.get_mut::<AutopilotConfig>();
        ap.positionD = 1;
        ap.positionA = 0;
        ap.positionF = 0;
    }
    let fc = boot(&cfg);
    enable_c_xy(&fc);
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    let sh = directed_shared();

    // Block 1: Eintrittsrichtung bei exakt 1,0 cm/s nach Osten. C nunllt sie
    // (1,0 > 1,0 ist falsch); mit fälschlich [1,0] würde die folgende Fahrt
    // nach Westen die Umkehr auslösen und das Bremsen sofort beenden.
    {
        cfg.get_mut::<AutopilotConfig>().stopThreshold = 50;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        // Zwei Schritte in Ruhe: der erste beendet das anfängliche Bremsen
        // durch Stillstand, der zweite ist settled hold; isPositionHeld steht.
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Richtungsgrenze Vorlauf {step}"),
            );
        }
        // Direktes initPositionHold bei exakt 1,0 cm/s nach Osten.
        craft.vel[EAST] = 1.0;
        let est_entry = craft.estimate(true);
        set_c_estimate(&fc, &est_entry);
        fc.call("initPositionHold");
        ctrl.init_hold(&est_entry, &ap_cfg);
        // Fahrt mit 500 cm/s nach Westen: bei genullter Eintrittsrichtung ist
        // das Skalarprodukt 0,0 und das Bremsen läuft weiter.
        craft.vel[EAST] = -500.0;
        let mut first_angle = None;
        for step in 0..10 {
            craft.pos[EAST] -= 500.0 * 0.01;
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Richtungsgrenze {step}"),
            );
            assert!(ok, "Richtungsgrenze {step}: Rückgabe muss true bleiben");
            let angle = ctrl.angle().map(f32::to_bits);
            match first_angle {
                None => first_angle = Some(angle),
                Some(a) => assert_eq!(
                    angle, a,
                    "Richtungsgrenze {step}: Winkel muss während des Bremsens konstant bleiben"
                ),
            }
        }
    }

    // Block 2: Stillstand bei exakt der Austrittsschwelle. stopThreshold 0
    // macht die Schwelle exakt 1,0 cm/s (MAX(1,0; 600*0*0,01)); Fahrt mit exakt
    // 1,0 cm/s darf das Bremsen nicht über den Stillstand beenden (1,0 < 1,0
    // ist falsch). Mit `<=` würde es ab Schritt 1 in den settled hold wechseln
    // und der wachsende Abstandsfehler den Winkel ändern.
    {
        cfg.get_mut::<AutopilotConfig>().stopThreshold = 0;
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let mut craft = Craft::new();
        let est0 = craft.estimate(true);
        let (mut ctrl, mut yaw) = start_flight(&fc, &cfg, &ap_cfg, &est0);
        for step in 0..2 {
            let est = craft.estimate(true);
            run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Stillstandsgrenze Vorlauf {step}"),
            );
        }
        // Direktes initPositionHold bei 600 cm/s nach Osten: Schwelle exakt
        // 1,0 cm/s, Eintrittsrichtung [1,0].
        craft.vel[EAST] = 600.0;
        let est_entry = craft.estimate(true);
        set_c_estimate(&fc, &est_entry);
        fc.call("initPositionHold");
        ctrl.init_hold(&est_entry, &ap_cfg);
        craft.vel[EAST] = 1.0;
        let mut first_angle = None;
        for step in 0..30 {
            craft.pos[EAST] += 1.0 * 0.01;
            let est = craft.estimate(true);
            let ok = run_step(
                &fc,
                &mut ctrl,
                &mut yaw,
                &ap_cfg,
                &est,
                &sh,
                10_000,
                true,
                yaw_reversed,
                &format!("Stillstandsgrenze {step}"),
            );
            assert!(ok, "Stillstandsgrenze {step}: Rückgabe muss true bleiben");
            let angle = ctrl.angle().map(f32::to_bits);
            match first_angle {
                None => first_angle = Some(angle),
                Some(a) => assert_eq!(
                    angle, a,
                    "Stillstandsgrenze {step}: Winkel muss während des Bremsens konstant bleiben"
                ),
            }
        }
    }
}
