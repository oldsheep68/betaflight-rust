// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Höhe-Haltens mit `alt_hold_multirotor.c`: Nach jedem
//! Schritt müssen Betriebsart und Zielhöhe aus `altHold`, das Gas über
//! `getAutopilotThrottle` sowie I-Anteil und gemerktes Schwebegas des
//! Reglers bitgleich sein.
mod common;

use bf_config::gen_pg::{AltHoldConfig, AutopilotConfig, PG_META};
use bf_flight::shared::{mode, rc_us_to_norm, rc_us_to_throttle, Shared, THROTTLE};
use bf_nav::alt_hold::{AltHold, AltHoldInputs};
use bf_nav::ap_altitude::{task_interval_us, AltInputs, AltitudeControl};
use bf_nav::input::{Estimate, UP};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, boot, pick, set_c_estimate, set_failsafe, set_interval, shared_to_c, Scene,
};

/// C-Zustand `altHold` aus alt_hold_multirotor.c, Aufbau wie `altHoldState_t`
/// (`src/main/flight/alt_hold_multirotor.c:53`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CAltHold {
    is_active: bool,
    target_altitude_cm: f32,
    max_climb_rate: f32,
    target_velocity: f32,
    deadband: f32,
    allow_stick_adjustment: bool,
    emergency_descent_rate_cm_s: f32,
}

/// `rxConfig()->mincheck`, wie C es nach dem Übertragen der Konfiguration sieht.
fn c_mincheck(fc: &Fc) -> u16 {
    let meta = PG_META
        .iter()
        .find(|m| m.name == "rxConfig")
        .expect("rxConfig in PG_META");
    let bytes = fc.pg(meta.pgn).expect("rxConfig in C");
    // Offset aus `offset_of!(RxConfig, mincheck) == 20` in gen_pg.rs.
    u16::from_le_bytes([bytes[20], bytes[21]])
}

/// C: `calculateThrottleStatus() == THROTTLE_LOW`
/// (`src/main/fc/rc_controls.c:121`) ohne `FEATURE_3D`:
/// `rcData[THROTTLE] < rcUsToNorm(rxConfig()->mincheck)`.
fn throttle_low(sh: &Shared, mincheck: u16) -> bool {
    sh.rc_data[THROTTLE] < rc_us_to_norm(f32::from(mincheck))
}

/// Vergleicht nach einem Schritt den C-Zustand mit Rust: Betriebsart und
/// Zielhöhe aus `altHold`, Gas über `getAutopilotThrottle`, dazu I-Anteil
/// und gemerktes Schwebegas des Reglers. Liefert den C-Zustand für Zähler.
fn compare(fc: &Fc, ah: &AltHold, ctl: &AltitudeControl, what: &str) -> CAltHold {
    let c = fc.read::<CAltHold>("altHold");
    assert_eq!(
        c.is_active,
        ah.active(),
        "{what}: aktiv: C {}, Rust {}",
        c.is_active,
        ah.active()
    );
    assert_eq!(
        c.target_altitude_cm.to_bits(),
        ah.target_cm().to_bits(),
        "{what}: Zielhöhe: C {}, Rust {}",
        c.target_altitude_cm,
        ah.target_cm()
    );
    // SAFETY: Signatur aus autopilot_multirotor.h: `float getAutopilotThrottle(void)`.
    let c_throttle = unsafe { fc.func::<extern "C" fn() -> f32>("getAutopilotThrottle")() };
    let c_i = fc.read::<f32>("autopilot_multirotor.c:altitudeI");
    assert_bits(
        &[c_throttle, c_i],
        &[ctl.throttle(), ctl.altitude_i],
        &format!("{what}: Gas und I-Anteil"),
    );
    let c_hover = fc.read::<u16>("autopilot_multirotor.c:altHoldCapturedHoverPwm");
    assert_eq!(
        c_hover, ctl.captured_hover_pwm,
        "{what}: Schwebegas: C {c_hover}, Rust {}",
        ctl.captured_hover_pwm
    );
    c
}

/// Gasstellung für einen Schritt: 0 bis 1, dabei regelmässig genau die
/// Grenzen des Totbands und der Gas-null-Schwelle (`mincheck`) und knapp
/// daneben, damit jeder Vergleich in C auch an der Grenze fällt.
fn stick(
    rng: &mut Rng,
    ctl: &AltitudeControl,
    ap_cfg: &AutopilotConfig,
    deadband: u8,
    mincheck: u16,
) -> f32 {
    let hover = rc_us_to_throttle(f32::from(ctl.hover_pwm(ap_cfg)));
    let d = f32::from(deadband) / 100.0;
    let low = hover - d * hover;
    let high = hover + d * (1.0 - hover);
    // Gas-null-Schwelle als Gasstellung: rcData = 2t-1 gegen rcUsToNorm(mincheck).
    let gate = (rc_us_to_norm(f32::from(mincheck)) + 1.0) / 2.0;
    let t = match pick(rng, 0, 11) {
        0 => 0.0,
        1 => 1.0,
        2 => low,
        3 => high,
        4 => low - rng.f32_range(0.001, 0.05),
        5 => high + rng.f32_range(0.001, 0.05),
        6 => gate,
        7 => gate - rng.f32_range(0.001, 0.02),
        8 => gate + rng.f32_range(0.001, 0.02),
        _ => rng.f32_range(0.0, 1.0),
    };
    t.clamp(0.0, 1.0)
}

/// Ein einfacher senkrechter Flug: Das Gas des letzten Schritts treibt über
/// dem Schwebegas die Steigrate an, die Höhe folgt, Böen kommen dazu. Nur die
/// UP-Achse interessiert den Höhe-Halter. Dieselbe Schätzung geht auf beiden
/// Seiten ein, darum ist das Modell frei wählbar.
#[derive(Clone, Copy, Debug)]
struct Copter {
    z_cm: f32,
    vz_cm_s: f32,
    az_cm_s2: f32,
}

impl Copter {
    /// Einen Schritt weiter mit dem Gas `throttle` (0..1) des letzten
    /// Regelschritts und `hover` als Schwebegas (0..1).
    fn step(&mut self, rng: &mut Rng, interval_us: u32, throttle: f32, hover: f32) {
        let dt_s = interval_us as f32 * 1e-6;
        let az = ((throttle - hover) * 4000.0 + rng.f32_range(-150.0, 150.0)).clamp(-800.0, 800.0);
        self.az_cm_s2 = az;
        self.vz_cm_s = (self.vz_cm_s + az * dt_s).clamp(-1500.0, 1500.0);
        self.z_cm += self.vz_cm_s * dt_s;
        if self.z_cm < 0.0 {
            self.z_cm = 0.0;
            self.vz_cm_s = 0.0;
        }
    }

    fn estimate(&self) -> Estimate {
        Estimate {
            position: [0.0, 0.0, self.z_cm],
            velocity: [0.0, 0.0, self.vz_cm_s],
            acceleration: [0.0, 0.0, self.az_cm_s2],
            trust_xy: 1.0,
            trust_z: 1.0,
            valid_xy: true,
            valid_z: true,
        }
    }
}

/// Stellt C und Rust nach einem Konfigurationswechsel frisch wie nach
/// `autopilotInit` + `altHoldInit`: Regler und gemerkte Werte leer, Zielhöhe
/// aus `est`. Liefert Regler und Höhe-Halter für Rust.
fn reset_both(fc: &Fc, cfg: &bf_config::pg::Config, est: &Estimate) -> (AltitudeControl, AltHold) {
    fc.set_config(cfg);
    set_c_estimate(fc, est);
    fc.call("autopilotInit");
    fc.call("altHoldInit");
    fc.call("autopilotClearAltHoldHoverThrottle");
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let ah_cfg = *cfg.get::<AltHoldConfig>();
    (AltitudeControl::new(&ap_cfg), AltHold::new(&ah_cfg, est))
}

/// 200 Flüge zu 1000 Schritten gegen C: Betriebsart ein und aus, Gas 0 bis 1
/// mit allen Grenzen des Totbands und der Gas-null-Schwelle, `deadband`
/// 0, 20, 90, `climbRate` 0, 50, 200, `hoverThrottle` 0 und 1300, Failsafe
/// aktiv und Failsafe-Landung. Der Kopter fliegt auf das Gas des letzten
/// Schritts. Nach jedem Schritt müssen Zielhöhe und Gas bitgleich sein.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1556);

    // Zähler gegen vakuoses Bestehen: Die geforderten Pfade müssen
    // wirklich durchlaufen worden sein.
    let mut activations = 0u32;
    let mut moving_steps = 0u32;
    let mut landing_steps = 0u32;

    for flight in 0..200u32 {
        // Alle 18 Kombinationen der geforderten Einstellungswerte durchlaufen.
        let deadband = match flight % 3 {
            0 => 0u8,
            1 => 20,
            _ => 90,
        };
        let climb_rate = match (flight / 3) % 3 {
            0 => 0u8,
            1 => 50,
            _ => 200,
        };
        let hover_throttle = if (flight / 9) % 2 == 0 { 0u16 } else { 1300 };
        {
            let ah = cfg.get_mut::<AltHoldConfig>();
            ah.deadband = deadband;
            ah.climbRate = climb_rate;
            cfg.get_mut::<AutopilotConfig>().hoverThrottle = hover_throttle;
        }
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let ah_cfg = *cfg.get::<AltHoldConfig>();

        let mut copter = Copter {
            z_cm: rng.f32_range(0.0, 5000.0),
            vz_cm_s: 0.0,
            az_cm_s2: 0.0,
        };
        let (mut ctl, mut ah) = reset_both(&fc, &cfg, &copter.estimate());
        let mincheck = c_mincheck(&fc);

        let mut now_us = 1_000_000u32.wrapping_add(flight.wrapping_mul(100_000_000));
        let mut throttle_prev = 0.0f32;
        let mut mode_on = false;
        let mut failsafe_active = false;
        // `failsafePhase_e`: 1 = RX_LOSS_DETECTED, 2 = LANDING
        // (`src/main/flight/failsafe.h:53`).
        let mut failsafe_phase = 0u8;

        for step in 0..1000u32 {
            let what = format!("Flug {flight}, Schritt {step}");
            let measured_us = pick(&mut rng, 1, 50_000);
            let interval_us = task_interval_us(measured_us, 10_000);
            now_us = now_us.wrapping_add(interval_us);

            // Kopter mit dem Gas des letzten Schritts weiterfliegen.
            let hover_norm = rc_us_to_throttle(f32::from(ctl.hover_pwm(&ap_cfg)));
            copter.step(&mut rng, interval_us, throttle_prev, hover_norm);
            let est = copter.estimate();

            // Gasstellung, Betriebsart und Failsafe würfeln.
            let t = stick(&mut rng, &ctl, &ap_cfg, ah_cfg.deadband, mincheck);
            if pick(&mut rng, 0, 19) == 0 {
                mode_on = !mode_on;
            }
            if pick(&mut rng, 0, 29) == 0 {
                match (failsafe_active, failsafe_phase) {
                    (false, _) => {
                        failsafe_active = true;
                        failsafe_phase = 1;
                    }
                    (true, 1) => failsafe_phase = 2,
                    _ => {
                        failsafe_active = false;
                        failsafe_phase = 0;
                    }
                }
            }
            let cos_tilt = if step % 11 == 0 {
                0.5
            } else {
                rng.f32_range(-1.0, 1.0)
            };

            // Beide Seiten mit denselben Werten füttern. `Scene::write_c`
            // zuerst, sonst überschreibt es Lage und Flags (siehe
            // `shared_to_c`).
            let mut scene = Scene::new(now_us);
            scene.raw.r_mat[8] = cos_tilt; // m[2][2], daraus liest C getCosTiltAngle()
            scene.write_c(&fc);
            let mut sh = Shared::new();
            sh.flight_mode = if mode_on { mode::ALT_HOLD } else { 0 };
            sh.rc_data[THROTTLE] = 2.0 * t - 1.0;
            sh.rc_command[THROTTLE] = t;
            sh.failsafe_active = failsafe_active;
            shared_to_c(&fc, &sh);
            if failsafe_phase != 0 {
                set_failsafe(&fc, failsafe_active, failsafe_phase);
            }
            set_c_estimate(&fc, &est);
            set_interval(&fc, measured_us);

            // C: `updateAltHold(timeUs_t)`.
            // SAFETY: Signatur aus alt_hold_multirotor.h.
            unsafe { fc.func::<extern "C" fn(u32)>("updateAltHold")(now_us) };
            let inp = AltHoldInputs {
                alt: AltInputs {
                    now_us,
                    est: &est,
                    cos_tilt,
                    cfg: &ap_cfg,
                    mincheck,
                },
                sh: &sh,
                cfg: &ah_cfg,
                throttle_low: throttle_low(&sh, mincheck),
                failsafe_landing: failsafe_phase == 2,
                interval_us,
            };
            let was_active = ah.active();
            ah.update(&inp, &mut ctl);

            let c = compare(&fc, &ah, &ctl, &what);
            if c.is_active && !was_active {
                activations += 1;
            }
            if c.target_velocity != 0.0 {
                moving_steps += 1;
            }
            if c.is_active && failsafe_phase == 2 && climb_rate != 0 {
                landing_steps += 1;
            }
            throttle_prev = ctl.throttle();
        }
    }

    assert!(
        activations > 500,
        "zu wenige Einschaltungen des Höhe-Haltens: {activations}"
    );
    assert!(
        moving_steps > 1000,
        "zu wenige Schritte mit Stick-Verstellung: {moving_steps}"
    );
    assert!(
        landing_steps > 500,
        "zu wenige Failsafe-Landeschritte: {landing_steps}"
    );
}

/// Die Zielhöhe läuft dem Kopter höchstens eine Sekunde Steigrate davon
/// (C-Kommentar in `altHoldUpdateTargetAltitude`,
/// `src/main/flight/alt_hold_multirotor.c:142`): C bewegt sie nur, solange
/// der Abstand strikt unter `maxClimbRate` liegt, und dann um höchstens
/// `maxClimbRate * dt` pro Schritt. Geprüft mit einem Kopter, der der
/// Zielhöhe mit zufälliger Rate bis `maxClimbRate` folgt, und durchlaufenem
/// Gashebel — auf beiden Seiten, ohne Failsafe (die Landung senkt die
/// Zielhöhe dauerhaft mit `maxClimbRate` und gehört nicht zu dieser Leine).
#[test]
fn target_altitude_stays_within_one_second_of_climb_rate() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1557);

    for deadband in [0u8, 20, 90] {
        for climb_rate in [0u8, 50, 200] {
            {
                let ah = cfg.get_mut::<AltHoldConfig>();
                ah.deadband = deadband;
                ah.climbRate = climb_rate;
                cfg.get_mut::<AutopilotConfig>().hoverThrottle = 1300;
            }
            let ap_cfg = *cfg.get::<AutopilotConfig>();
            let ah_cfg = *cfg.get::<AltHoldConfig>();
            let mincheck = c_mincheck(&fc);
            let max_climb_rate = f32::from(climb_rate) * 10.0;
            // Start auf 10 m, stehend.
            let mut z_cm = 1000.0f32;
            let est = |z_cm: f32| Estimate {
                position: [0.0, 0.0, z_cm],
                trust_xy: 1.0,
                trust_z: 1.0,
                valid_xy: true,
                valid_z: true,
                ..Estimate::default()
            };
            let (mut ctl, mut ah) = reset_both(&fc, &cfg, &est(z_cm));

            let mut now_us = 5_000_000u32;
            let mut sh = Shared::new();
            sh.flight_mode = mode::ALT_HOLD;
            let mut target_min = f32::INFINITY;
            let mut target_max = f32::NEG_INFINITY;
            for step in 0..500u32 {
                let what = format!("deadband {deadband}, climbRate {climb_rate}, Schritt {step}");
                let interval_us = 10_000u32;
                let dt_s = interval_us as f32 * 1e-6;
                now_us = now_us.wrapping_add(interval_us);

                // Kopter folgt der Zielhöhe mit zufälliger Rate bis maxClimbRate.
                let chase = rng.f32_range(0.0, 1.0) * max_climb_rate * dt_s;
                z_cm += (ah.target_cm() - z_cm).clamp(-chase, chase);
                let e = est(z_cm);

                // Gashebel läuft von 0 nach 1 und zurück.
                let phase = step % 400;
                let t = if phase < 200 {
                    phase as f32 / 199.0
                } else {
                    (399 - phase) as f32 / 199.0
                };
                sh.rc_data[THROTTLE] = 2.0 * t - 1.0;
                sh.rc_command[THROTTLE] = t;

                // Waagrechte Lage (Einheitsmatrix aus `Scene::new`), cos_tilt 1.
                let scene = Scene::new(now_us);
                scene.write_c(&fc);
                shared_to_c(&fc, &sh);
                set_c_estimate(&fc, &e);
                set_interval(&fc, interval_us as i32);

                // SAFETY: Signatur aus alt_hold_multirotor.h.
                unsafe { fc.func::<extern "C" fn(u32)>("updateAltHold")(now_us) };
                let inp = AltHoldInputs {
                    alt: AltInputs {
                        now_us,
                        est: &e,
                        cos_tilt: 1.0,
                        cfg: &ap_cfg,
                        mincheck,
                    },
                    sh: &sh,
                    cfg: &ah_cfg,
                    throttle_low: throttle_low(&sh, mincheck),
                    failsafe_landing: false,
                    interval_us,
                };
                ah.update(&inp, &mut ctl);

                // Beide Seiten bitgleich, und der Abstand zur aktuellen Höhe
                // bleibt innerhalb der Leine: maxClimbRate * (1 s + ein
                // Schritt) plus 1 cm Spielraum für die f32-Rundung.
                let c_target = fc.read::<CAltHold>("altHold").target_altitude_cm;
                assert_eq!(
                    c_target.to_bits(),
                    ah.target_cm().to_bits(),
                    "{what}: Zielhöhe: C {c_target}, Rust {}",
                    ah.target_cm()
                );
                let bound = max_climb_rate * (1.0 + dt_s) + 1.0;
                for (side, target) in [("C", c_target), ("Rust", ah.target_cm())] {
                    let d = libm::fabsf(target - e.position[UP]);
                    assert!(
                        d <= bound,
                        "{what}: {side}-Zielhöhe läuft davon: Abstand {d} cm > {bound} cm \
                         (maxClimbRate {max_climb_rate} cm/s)"
                    );
                }
                target_min = target_min.min(ah.target_cm());
                target_max = target_max.max(ah.target_cm());
            }

            // Gegen vakuoses Bestehen: Bei Totband und Steigrate ungleich 0
            // muss der Gashebel die Zielhöhe spürbar bewegt haben.
            if deadband != 0 && climb_rate != 0 {
                let moved = target_max - target_min;
                assert!(
                    moved > 10.0,
                    "deadband {deadband}, climbRate {climb_rate}: Zielhöhe hat sich nur \
                     um {moved} cm bewegt"
                );
            }
        }
    }
}

/// `due` gegen C `altHoldUpdateCheck`: Mit Update des Schätzers immer true,
/// sonst True ab 20 000 µs seit dem letzten Lauf — 19 999 µs knapp darunter.
#[test]
fn due_matches_c() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    // SAFETY: Signatur aus alt_hold_multirotor.h:
    // `bool altHoldUpdateCheck(timeUs_t, timeDelta_t)`.
    let c_check = unsafe { fc.func::<extern "C" fn(u32, i32) -> bool>("altHoldUpdateCheck") };

    for updated in [false, true] {
        for delta in [-1, 0, 19_999, 20_000, 20_001, 100_000] {
            // C: Update-Maske des Schätzers setzen (`pendingUpdateMask`,
            // position_estimator.c:441); ALTHOLD ist Bit 0, POSHOLD Bit 1.
            let mask = if updated { 0b11u8 } else { 0b10u8 };
            fc.write("position_estimator.c:pendingUpdateMask", mask);
            let c = c_check(0, delta);
            let r = AltHold::due(updated, delta);
            assert_eq!(c, r, "updated {updated}, Delta {delta} µs: C {c}, Rust {r}");
        }
    }

    // Die Grenzen direkt.
    assert!(!AltHold::due(false, 19_999));
    assert!(AltHold::due(false, 20_000));
    assert!(AltHold::due(true, 0));
    assert!(AltHold::due(true, -1));
}

/// Konfigurationswechsel nach `altHoldInit`: C liest `altHoldConfig()->climbRate`
/// und `autopilotConfig()->hoverThrottle` bei jedem Durchlauf live, `deadband`,
/// `allowStickAdjustment` und `maxClimbRate` dagegen nur in `altHoldInit`
/// (`src/main/flight/alt_hold_multirotor.c:85-92`). Der Test ändert die
/// Einstellung mitten im Flug, ohne `altHoldInit` erneut aufzurufen, und
/// vergleicht jeden Schritt bitgleich. Die Phasen treffen genau die Stelle,
/// an der live und gemerkt auseinanderfallen:
/// - Phase 1: `climbRate` live 0 — die Verstellung friert ein, das alte
///   `targetVelocity` aus Phase 0 bleibt stehen.
/// - Phase 2: `climbRate` live 200 und `hoverThrottle` live 1300 — gerechnet
///   wird weiter mit dem gemerkten `maxClimbRate` 500; Failsafe ohne Landung
///   blockiert die Stick-Verstellung trotz vollem Stick.
/// - Phase 3: `deadband` in der Einstellung 0 — gemerkt bleiben 0.2 und
///   `allowStickAdjustment` true, die Verstellung läuft weiter.
/// - Phase 4: Failsafe-Landung mit dem gemerkten `maxClimbRate` 500, obwohl
///   `climbRate` live 0 ist.
#[test]
fn config_change_after_init_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1558);

    {
        let ah = cfg.get_mut::<AltHoldConfig>();
        ah.deadband = 20;
        ah.climbRate = 50;
        cfg.get_mut::<AutopilotConfig>().hoverThrottle = 0;
    }
    let est = |z_cm: f32| Estimate {
        position: [0.0, 0.0, z_cm],
        trust_xy: 1.0,
        trust_z: 1.0,
        valid_xy: true,
        valid_z: true,
        ..Estimate::default()
    };
    let (mut ctl, mut ah) = reset_both(&fc, &cfg, &est(1000.0));
    let mincheck = c_mincheck(&fc);

    let mut now_us = 3_000_000u32;
    let mut z_cm = 1000.0f32;
    let mut sh = Shared::new();
    sh.flight_mode = mode::ALT_HOLD;

    // (deadband, climbRate, hoverThrottle) je Phase, ab dem ersten Schritt
    // gültig, ohne erneutes `altHoldInit`.
    let phases = [
        (20u8, 50u8, 0u16),
        (20, 0, 0),
        (90, 200, 1300),
        (0, 50, 0),
        (90, 0, 1300),
    ];

    let mut comparisons = 0u32;
    let mut moving = 0u32;
    let mut moving_phase3 = 0u32;
    let mut landing_steps = 0u32;

    for (phase, &(deadband, climb_rate, hover_throttle)) in phases.iter().enumerate() {
        {
            let ah_cfg = cfg.get_mut::<AltHoldConfig>();
            ah_cfg.deadband = deadband;
            ah_cfg.climbRate = climb_rate;
            cfg.get_mut::<AutopilotConfig>().hoverThrottle = hover_throttle;
        }
        fc.set_config(&cfg);
        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let ah_cfg = *cfg.get::<AltHoldConfig>();

        for step in 0..200u32 {
            let what = format!("Phase {phase}, Schritt {step}");
            let interval_us = 10_000u32;
            now_us = now_us.wrapping_add(interval_us);

            // Die Höhe folgt der Zielhöhe langsam, die Leine bleibt meist offen.
            z_cm += (ah.target_cm() - z_cm) * 0.05;
            let e = est(z_cm);

            // Voller Stick am Ende von Phase 0 (das alte targetVelocity bleibt
            // in Phase 1 stehen) und während des Failsafe in Phase 2 (blockiert).
            let blocked = phase == 2 && (150..170).contains(&step);
            let t = if (phase == 0 && step == 199) || blocked {
                1.0
            } else {
                match step % 8 {
                    0 => 0.0,
                    1 => 1.0,
                    2 => 0.5,
                    3 => 0.25,
                    4 => 0.75,
                    5 => 0.1,
                    6 => 0.9,
                    _ => rng.f32_range(0.0, 1.0),
                }
            };
            sh.rc_data[THROTTLE] = 2.0 * t - 1.0;
            sh.rc_command[THROTTLE] = t;

            // In jeder Phase zwischendurch aus- und wieder einschalten: Beim
            // Wiedereinschalten liest C die gemerkten Werte nicht neu.
            if step == 100 {
                sh.flight_mode = 0;
            } else if step == 120 {
                sh.flight_mode = mode::ALT_HOLD;
            }

            // Failsafe: Phase 2 aktiv ohne Landung, Phase 4 die Landung.
            // `failsafePhase_e`: 1 = RX_LOSS_DETECTED, 2 = LANDING.
            let (fs_active, fs_phase) = if blocked {
                (true, 1u8)
            } else if phase == 4 && step >= 50 {
                (true, 2u8)
            } else {
                (false, 0u8)
            };
            sh.failsafe_active = fs_active;
            let failsafe_landing = fs_phase == 2;

            let scene = Scene::new(now_us);
            scene.write_c(&fc);
            shared_to_c(&fc, &sh);
            if fs_phase != 0 {
                set_failsafe(&fc, fs_active, fs_phase);
            }
            set_c_estimate(&fc, &e);
            set_interval(&fc, interval_us as i32);

            // C: `updateAltHold(timeUs_t)`.
            // SAFETY: Signatur aus alt_hold_multirotor.h.
            unsafe { fc.func::<extern "C" fn(u32)>("updateAltHold")(now_us) };
            let inp = AltHoldInputs {
                alt: AltInputs {
                    now_us,
                    est: &e,
                    cos_tilt: 1.0,
                    cfg: &ap_cfg,
                    mincheck,
                },
                sh: &sh,
                cfg: &ah_cfg,
                throttle_low: throttle_low(&sh, mincheck),
                failsafe_landing,
                interval_us,
            };
            ah.update(&inp, &mut ctl);

            let c = compare(&fc, &ah, &ctl, &what);
            comparisons += 1;
            if c.target_velocity != 0.0 {
                moving += 1;
                if phase == 3 {
                    moving_phase3 += 1;
                }
            }
            if c.is_active && failsafe_landing {
                landing_steps += 1;
            }
            // Der Failsafe in Phase 2 muss die Verstellung trotz vollem Stick
            // blockieren (C-Seite; die Gleichheit mit Rust sichert `compare`
            // über Zielhöhe und Gas).
            if blocked {
                assert_eq!(
                    c.target_velocity.to_bits(),
                    0.0f32.to_bits(),
                    "{what}: Failsafe blockiert die Verstellung nicht"
                );
            }
        }
    }

    assert_eq!(comparisons, 1000);
    assert!(
        moving > 100,
        "zu wenige Schritte mit Stick-Verstellung: {moving}"
    );
    assert!(
        moving_phase3 > 10,
        "Phase 3 (deadband in der Einstellung 0) ohne Verstellung: {moving_phase3}"
    );
    assert!(
        landing_steps > 50,
        "zu wenige Landeschritte mit gemerktem maxClimbRate: {landing_steps}"
    );
}
