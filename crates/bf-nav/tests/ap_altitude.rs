// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Höhenreglers und der Landung mit `autopilot_multirotor.c`.
//! Nach jedem Schritt müssen `throttleOut`, `altitudeI` und der Landungszustand
//! bitgleich sein.
mod common;

use bf_config::gen_pg::{AutopilotConfig, RxConfig, PG_META};
use bf_config::pg::Config;
use bf_nav::ap_altitude::{
    below_landing_altitude, task_interval_us, AltInputs, AltitudeControl, LandingProfile,
};
use bf_nav::input::{Estimate, UP};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bits, boot, pick, set_c_estimate, set_interval, Scene};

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

/// Zufällige Messwerte: Höhe −500 bis 15 000 cm, Steigrate bis ±2000 cm/s.
fn random_est(rng: &mut Rng) -> Estimate {
    Estimate {
        position: [
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-500.0, 15000.0),
        ],
        velocity: [
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
        ],
        acceleration: [
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
        ],
        trust_xy: 1.0,
        trust_z: 1.0,
        valid_xy: true,
        valid_z: true,
    }
}

/// Stellt die Messwerte eines Schritts auf beiden Seiten ein: Uhr und `rMat`
/// (daraus liest `getCosTiltAngle()` das Element m[2][2]) über `Scene`, die Höhe
/// für den Regler über `set_c_estimate`. Liefert die Rust-Eingaben.
fn set_step<'a>(
    fc: &Fc,
    now_us: u32,
    cos_tilt: f32,
    est: &'a Estimate,
    cfg: &'a AutopilotConfig,
    mincheck: u16,
) -> AltInputs<'a> {
    let mut scene = Scene::new(now_us);
    scene.raw.r_mat[8] = cos_tilt; // m[2][2] in der zeilenweisen Ablage
    scene.write_c(fc);
    set_c_estimate(fc, est);
    AltInputs {
        now_us,
        est,
        cos_tilt,
        cfg,
        mincheck,
    }
}

/// Vergleicht Gas und I-Anteil nach einem Regelschritt.
fn compare_output(fc: &Fc, ctrl: &AltitudeControl, what: &str) {
    let c = [
        fc.read::<f32>("autopilot_multirotor.c:throttleOut"),
        fc.read::<f32>("autopilot_multirotor.c:altitudeI"),
    ];
    assert_bits(&c, &[ctrl.throttle(), ctrl.altitude_i], what);
}

/// Vergleicht den Landungszustand bei `now_us`: Zielhöhe und ob eine Landung
/// läuft. Ruft auf beiden Seiten die lesenden Funktionen mit derselben Uhr;
/// beide frischen den Auftrag dabei wie in C auf. Liefert den Rust-Wert.
fn compare_landing(fc: &Fc, ctrl: &mut AltitudeControl, now_us: u32, what: &str) -> bool {
    fc.set_time(u64::from(now_us));
    // SAFETY: Signaturen aus autopilot_multirotor.h.
    unsafe {
        let c_target = fc.func::<extern "C" fn() -> f32>("autopilotLandingTargetAltitudeCm")();
        assert_eq!(
            c_target.to_bits(),
            ctrl.landing_target_cm().to_bits(),
            "{what}: Zielhöhe: C {c_target}, Rust {}",
            ctrl.landing_target_cm()
        );
        let c_landing = fc.func::<extern "C" fn() -> bool>("autopilotIsLanding")();
        let rust_landing = ctrl.is_landing(now_us);
        assert_eq!(
            c_landing, rust_landing,
            "{what}: Landung läuft: C {c_landing}, Rust {rust_landing}"
        );
        rust_landing
    }
}

/// Ein Landungsaufruf auf beiden Seiten mit anschließendem Vergleich.
#[allow(clippy::too_many_arguments)]
fn land_step(
    fc: &Fc,
    ctrl: &mut AltitudeControl,
    cfg: &AutopilotConfig,
    mincheck: u16,
    rng: &mut Rng,
    now_us: u32,
    interval_us: u32,
    profile: &LandingProfile,
    profile_c: &[f32; 2],
    start_cm: f32,
    what: &str,
) {
    let est = random_est(rng);
    let cos_tilt = rng.f32_range(-1.0, 1.0);
    let inp = set_step(fc, now_us, cos_tilt, &est, cfg, mincheck);
    // SAFETY: Signatur aus autopilot_multirotor.h; `profile_c` hat den Aufbau
    // von `landingProfile_t` (zwei float).
    unsafe {
        fc.func::<extern "C" fn(*const [f32; 2], f32, u32)>("autopilotLand")(
            profile_c,
            start_cm,
            interval_us,
        )
    };
    ctrl.land(&inp, profile, start_cm, interval_us);
    compare_output(fc, ctrl, what);
    compare_landing(fc, ctrl, now_us, what);
}

/// 300 Folgen zu 200 Schritten mit zufälliger Einstellung (`altitudeD` und
/// `hoverThrottle` auch 0, `throttleMin` manchmal über `throttleMax`) und
/// zufälligen Messwerten: Höhe −500 bis 15 000 cm, Steigrate bis ±2000 cm/s,
/// Ziel ±1000 cm daneben, Grenzwert 0, 1 oder 500 cm/s. Nach jedem Schritt
/// müssen `throttleOut` und `altitudeI` bitgleich sein.
#[test]
fn matches_c_over_sequences() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1550);

    for seq in 0..300u32 {
        {
            let ap = cfg.get_mut::<AutopilotConfig>();
            ap.altitudeP = pick(&mut rng, 0, 255) as u8;
            ap.altitudeI = pick(&mut rng, 0, 255) as u8;
            ap.altitudeD = if seq % 7 == 0 {
                0
            } else {
                pick(&mut rng, 0, 255) as u8
            };
            ap.altitudeA = pick(&mut rng, 0, 255) as u8;
            ap.altitudeF = pick(&mut rng, 0, 255) as u8;
            ap.hoverThrottle = if seq % 5 == 0 {
                0
            } else {
                pick(&mut rng, 1000, 2000) as u16
            };
            ap.landingAltitudeM = pick(&mut rng, 0, 255) as u8;
            if seq % 3 == 0 {
                // Auch verkehrte Grenzen: `constrainf` muss wie C reagieren.
                ap.throttleMin = pick(&mut rng, 0, 65535) as u16;
                ap.throttleMax = pick(&mut rng, 0, 65535) as u16;
            } else {
                ap.throttleMin = pick(&mut rng, 1000, 1400) as u16;
                ap.throttleMax = pick(&mut rng, 1600, 2000) as u16;
            }
            cfg.get_mut::<RxConfig>().mincheck = pick(&mut rng, 800, 2100) as u16;
        }
        fc.set_config(&cfg);
        // Wie ein Neustart: Verstärkungen neu aus der Einstellung, Regler und
        // gemerkte Schwebegas gelöscht. `hoverThrottle`, `throttleMin`,
        // `throttleMax` und `mincheck` liest C bei jedem Aufruf live.
        fc.call("autopilotInit");
        fc.call("resetAltitudeControl");
        fc.call("autopilotClearAltHoldHoverThrottle");

        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let mincheck = c_mincheck(&fc);
        let mut ctrl = AltitudeControl::new(&ap_cfg);
        let mut now_us = 1_000_000u32.wrapping_add(seq.wrapping_mul(10_000_000));

        for step in 0..200u32 {
            let what = format!("Folge {seq}, Schritt {step}");
            let interval_us = pick(&mut rng, 1, 50_000) as u32;
            now_us = now_us.wrapping_add(interval_us);
            let est = random_est(&mut rng);
            let target_cm = est.position[UP] + rng.f32_range(-1000.0, 1000.0);
            let target_vel = rng.f32_range(-2000.0, 2000.0);
            let vel_limit = match pick(&mut rng, 0, 2) {
                0 => 0.0f32,
                1 => 1.0,
                _ => 500.0,
            };
            let cos_tilt = if step % 11 == 0 {
                0.5
            } else {
                rng.f32_range(-1.0, 1.0)
            };

            let inp = set_step(&fc, now_us, cos_tilt, &est, &ap_cfg, mincheck);
            // SAFETY: Signatur aus autopilot_multirotor.h.
            unsafe {
                fc.func::<extern "C" fn(f32, u32, f32, f32)>("altitudeControl")(
                    target_cm,
                    interval_us,
                    target_vel,
                    vel_limit,
                )
            };
            ctrl.control(&inp, target_cm, interval_us, target_vel, vel_limit);
            compare_output(&fc, &ctrl, &what);
        }
    }
}

/// Landung über mehrere Aufrufe mit fallender Sinkrate: Die Zielhöhe sinkt mit
/// der profilabhängigen Rate. Ein Unterbruch von 99 999 µs lässt die Landung
/// weiterlaufen und wird fortgesetzt, 100 000 µs und ein `altitudeControl`
/// dazwischen beenden sie, der nächste Aufruf startet neu von `start_cm`.
#[test]
fn landing_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1551);

    for run in 0..40u32 {
        {
            let ap = cfg.get_mut::<AutopilotConfig>();
            ap.altitudeP = pick(&mut rng, 0, 255) as u8;
            ap.altitudeI = pick(&mut rng, 0, 255) as u8;
            ap.altitudeD = pick(&mut rng, 0, 255) as u8;
            ap.altitudeA = pick(&mut rng, 0, 255) as u8;
            ap.altitudeF = pick(&mut rng, 0, 255) as u8;
            ap.hoverThrottle = if run % 2 == 0 {
                0
            } else {
                pick(&mut rng, 1000, 2000) as u16
            };
            ap.throttleMin = pick(&mut rng, 1000, 1400) as u16;
            ap.throttleMax = pick(&mut rng, 1600, 2000) as u16;
        }
        fc.set_config(&cfg);
        fc.call("autopilotInit");
        fc.call("resetAltitudeControl");
        fc.call("autopilotClearAltHoldHoverThrottle");

        let ap_cfg = *cfg.get::<AutopilotConfig>();
        let mincheck = c_mincheck(&fc);
        let mut ctrl = AltitudeControl::new(&ap_cfg);
        let profile = LandingProfile {
            touchdown_cm_s: rng.f32_range(10.0, 200.0),
            max_cm_s: rng.f32_range(200.0, 1500.0),
        };
        let profile_c = [profile.touchdown_cm_s, profile.max_cm_s];
        let start_cm = rng.f32_range(-500.0, 15000.0);
        let mut now_us = 2_000_000u32.wrapping_add(run.wrapping_mul(10_000_000));

        // Mehrere Aufrufe: jeder führt die begonnene Landung fort.
        for step in 0..20u32 {
            let what = format!("Lauf {run}, Landung {step}");
            let interval_us = pick(&mut rng, 1, 50_000) as u32;
            now_us = now_us.wrapping_add(interval_us);
            land_step(
                &fc,
                &mut ctrl,
                &ap_cfg,
                mincheck,
                &mut rng,
                now_us,
                interval_us,
                &profile,
                &profile_c,
                start_cm,
                &what,
            );
        }

        // Unterbruch von 99 999 µs: die Landung läuft noch.
        let last_us = now_us;
        now_us = last_us.wrapping_add(99_999);
        let what = format!("Lauf {run}, Unterbruch 99999");
        assert!(
            compare_landing(&fc, &mut ctrl, now_us, &what),
            "{what}: Landung muss noch laufen"
        );
        // Der nächste Aufruf innerhalb der Frist setzt die Landung fort,
        // nicht neu von `start_cm`.
        land_step(
            &fc, &mut ctrl, &ap_cfg, mincheck, &mut rng, now_us, 10_000, &profile, &profile_c,
            start_cm, &what,
        );

        // Unterbruch von 100 000 µs: die Landung ist vorbei.
        now_us = now_us.wrapping_add(100_000);
        let what = format!("Lauf {run}, Unterbruch 100000");
        assert!(
            !compare_landing(&fc, &mut ctrl, now_us, &what),
            "{what}: Landung muss beendet sein"
        );
        // Der nächste Aufruf startet neu von `start_cm`.
        land_step(
            &fc, &mut ctrl, &ap_cfg, mincheck, &mut rng, now_us, 10_000, &profile, &profile_c,
            start_cm, &what,
        );

        // Ein `altitudeControl` dazwischen beendet die Landung ebenfalls.
        let interval_us = pick(&mut rng, 1, 50_000) as u32;
        now_us = now_us.wrapping_add(interval_us);
        let what = format!("Lauf {run}, altitudeControl dazwischen");
        let est = random_est(&mut rng);
        let inp = set_step(&fc, now_us, 1.0, &est, &ap_cfg, mincheck);
        // SAFETY: Signatur aus autopilot_multirotor.h.
        unsafe {
            fc.func::<extern "C" fn(f32, u32, f32, f32)>("altitudeControl")(
                est.position[UP],
                interval_us,
                0.0,
                0.0,
            )
        };
        ctrl.control(&inp, est.position[UP], interval_us, 0.0, 0.0);
        compare_output(&fc, &ctrl, &what);
        assert!(
            !compare_landing(&fc, &mut ctrl, now_us, &what),
            "{what}: Landung muss beendet sein"
        );
        // Der nächste Landungsaufruf startet wieder von `start_cm`.
        now_us = now_us.wrapping_add(10_000);
        land_step(
            &fc, &mut ctrl, &ap_cfg, mincheck, &mut rng, now_us, 10_000, &profile, &profile_c,
            start_cm, &what,
        );
    }
}

/// Schwebegas: gemerkt mit Gas 0 bis 1 (auf 1100..1700 µs begrenzt), gelöscht,
/// und fest eingestellt (`hoverThrottle` ungleich 0 schlägt das Merken aus).
#[test]
fn hover_throttle_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<AutopilotConfig>().hoverThrottle = 0;
    let fc = boot(&cfg);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let mut ctrl = AltitudeControl::new(&ap_cfg);
    let mut rng = Rng::new(1552);

    let c_captured = |fc: &Fc| fc.read::<u16>("autopilot_multirotor.c:altHoldCapturedHoverPwm");
    // SAFETY: Signaturen aus autopilot_multirotor.h.
    let c_effective = |fc: &Fc| unsafe {
        fc.func::<extern "C" fn() -> u16>("autopilotGetEffectiveHoverThrottlePwm")()
    };

    for i in 0..64u32 {
        let throttle = if i < 21 {
            i as f32 / 20.0
        } else {
            rng.f32_range(0.0, 1.0)
        };
        let what = format!("Gas {throttle}");
        // C: `rcCommand[THROTTLE]` (Index 3), dann merken.
        fc.write("rcCommand", [0.0f32, 0.0, 0.0, throttle]);
        fc.call("autopilotCaptureHoverThrottleForAltHold");
        ctrl.capture_hover(&ap_cfg, throttle);
        assert_eq!(
            c_captured(&fc),
            ctrl.captured_hover_pwm,
            "{what}: gemerkter Wert"
        );
        assert_eq!(
            c_effective(&fc),
            ctrl.hover_pwm(&ap_cfg),
            "{what}: wirksamer Wert"
        );
    }

    // Löschen: ohne Einstellung und ohne Merkwert gilt der Standard 1275.
    fc.call("autopilotClearAltHoldHoverThrottle");
    ctrl.clear_hover();
    assert_eq!(c_captured(&fc), 0, "gelöscht: gemerkter Wert");
    assert_eq!(ctrl.captured_hover_pwm, 0, "gelöscht: gemerkter Wert");
    assert_eq!(c_effective(&fc), 1275, "gelöscht: wirksamer Wert");
    assert_eq!(ctrl.hover_pwm(&ap_cfg), 1275, "gelöscht: wirksamer Wert");

    // Fest eingestellt: das Merken wird ausgeschlagen und löscht den Merkwert.
    cfg.get_mut::<AutopilotConfig>().hoverThrottle = 1300;
    fc.set_config(&cfg);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    fc.write("rcCommand", [0.0f32, 0.0, 0.0, 0.5]);
    fc.call("autopilotCaptureHoverThrottleForAltHold");
    ctrl.capture_hover(&ap_cfg, 0.5);
    assert_eq!(c_captured(&fc), 0, "fest: gemerkter Wert");
    assert_eq!(ctrl.captured_hover_pwm, 0, "fest: gemerkter Wert");
    assert_eq!(c_effective(&fc), 1300, "fest: wirksamer Wert");
    assert_eq!(ctrl.hover_pwm(&ap_cfg), 1300, "fest: wirksamer Wert");
}

/// `task_interval_us` gegen `autopilotTaskIntervalUs`: 0 und negativ ergibt die
/// Nennzeit, sonst wird auf ein Viertel bis das Vierfache begrenzt.
#[test]
fn task_interval_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus autopilot_multirotor.h.
    let c_interval = unsafe { fc.func::<extern "C" fn(u32) -> u32>("autopilotTaskIntervalUs") };

    for (measured, expected) in [
        (-1i32, 10_000u32),
        (0, 10_000),
        (1, 2_500),
        (2_499, 2_500),
        (2_500, 2_500),
        (40_000, 40_000),
        (40_001, 40_000),
    ] {
        set_interval(&fc, measured);
        let c = c_interval(10_000);
        let r = task_interval_us(measured, 10_000);
        assert_eq!(c, r, "gemessen {measured} µs: C {c}, Rust {r}");
        assert_eq!(r, expected, "gemessen {measured} µs");
    }

    // Andere Nennzeiten: die Grenzen skalieren mit.
    for nominal in [4_000u32, 20_000, 100_000] {
        let lo = (nominal / 4) as i32;
        let hi = (nominal * 4) as i32;
        for measured in [-1, 0, 1, lo - 1, lo, hi, hi + 1] {
            set_interval(&fc, measured);
            let c = c_interval(nominal);
            let r = task_interval_us(measured, nominal);
            assert_eq!(
                c, r,
                "Nennzeit {nominal}, gemessen {measured}: C {c}, Rust {r}"
            );
        }
    }
}

/// Ein Vergleich von `below_landing_altitude` mit `isBelowLandingAltitude`.
fn check_below(fc: &Fc, cfg: &mut Config, alt: f32, what: &str) {
    fc.set_config(cfg);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let est = Estimate {
        position: [0.0, 0.0, alt],
        valid_z: true,
        ..Estimate::default()
    };
    set_c_estimate(fc, &est);
    // SAFETY: Signatur aus autopilot_multirotor.h.
    let c = unsafe { fc.func::<extern "C" fn() -> bool>("isBelowLandingAltitude")() };
    let r = below_landing_altitude(&est, &ap_cfg);
    assert_eq!(c, r, "{what}: C {c}, Rust {r}");
}

/// `below_landing_altitude` gegen `isBelowLandingAltitude`, einschließlich der
/// Grenze genau bei `100 * landingAltitudeM`.
#[test]
fn below_landing_altitude_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1553);

    // Grenze genau treffen: gleiche Höhe wie die Schwelle und knapp daneben.
    for m in [0u8, 1, 7, 100, 255] {
        cfg.get_mut::<AutopilotConfig>().landingAltitudeM = m;
        let base = 100.0 * f32::from(m);
        for delta in [-1.0f32, -0.001, 0.0, 0.001, 1.0] {
            let what = format!("Schwelle {m} m, Höhe {}", base + delta);
            check_below(&fc, &mut cfg, base + delta, &what);
        }
    }

    // Zufällige Höhen und Schwellen.
    for i in 0..200u32 {
        cfg.get_mut::<AutopilotConfig>().landingAltitudeM = pick(&mut rng, 0, 255) as u8;
        let alt = rng.f32_range(-500.0, 15000.0);
        let what = format!("Zufall {i}, Höhe {alt}");
        check_below(&fc, &mut cfg, alt, &what);
    }
}
