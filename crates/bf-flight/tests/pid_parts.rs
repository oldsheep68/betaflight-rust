// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

//! Vergleichstests der Regler-Bausteine gegen den C-Originalcode (`bf-oracle-fc`).
//! Jeder Baustein läuft über 10000 Schritte; Zustand läuft auf beiden Seiten
//! mit (C-`static`-Variablen in `PidParts`, C-`pidRuntime` in `PidRuntime`).

use bf_config::gen_pg::PidProfiles;
use bf_config::pg::Config;
use bf_flight::pid_init::{AxisFilter, PidRuntime};
use bf_flight::pid_parts::{
    apply_thrust_linearization, compensate_thrust_linearization, dyn_lpf_cutoff,
    dyn_lpf_dterm_update, iterm_relax, rotate_iterm, tpa_for, PidParts, Term, DYN_LPF_NONE,
    DYN_LPF_SVF, ITERM_RELAX_GYRO, ITERM_RELAX_RP, ITERM_RELAX_RPY, ITERM_RELAX_RPY_INC,
    ITERM_RELAX_RP_INC, ITERM_RELAX_SETPOINT,
};
use bf_flight::shared::{mode, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::c_void;

const STEPS: usize = 10_000;

fn boot() -> Fc {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    fc
}

fn boot_with(edit: impl FnOnce(&mut Config)) -> Fc {
    let mut cfg = test_config();
    edit(&mut cfg);
    let fc = Fc::new();
    fc.boot(&cfg);
    fc
}

// C: src/main/flight/pid_init.c:390 (pidInit) — looptime aus `pidRuntime.dT`
fn boot_looptime_us(fc: &Fc) -> u32 {
    (fc.field("pidRuntime.dT") * 1e6).round() as u32
}

/// Profil so, wie der C-Code es nach der Validierung beim Boot nutzt
/// (ergänzt `tests/pid_init.rs`).
fn readback_profile(fc: &Fc) -> PidProfiles {
    let bytes = fc.pg(14).expect("PidProfiles fehlt in C");
    assert!(
        bytes.len() >= std::mem::size_of::<PidProfiles>(),
        "pg(14) zu kurz: {} Bytes",
        bytes.len()
    );
    let size = std::mem::size_of::<PidProfiles>();
    let mut buf = [0u8; 234];
    buf.copy_from_slice(&bytes[..size]);
    // SAFETY: `PidProfiles` ist `#[repr(C)]` und enthält nur Ganzzahlen;
    // `gen_pg` prüft Größe und Offsets (234 Bytes). Jedes Bitmuster ist gültig.
    unsafe { std::mem::transmute_copy(&buf) }
}

fn runtime(fc: &Fc) -> PidRuntime {
    let profile = readback_profile(fc);
    PidRuntime::new(&profile, boot_looptime_us(fc), true, 9) // CRSF, ACC vorhanden
}

fn assert_bits(what: &str, rust: f32, c: f64, step: usize) {
    // C `float` wird in f64 exakt abgebildet; Bitvergleich.
    let c32 = c as f32;
    assert_eq!(
        rust.to_bits(),
        c32.to_bits(),
        "{what} Schritt {step}: Rust={rust:?} ({:#x}) C={c32:?} ({:#x})",
        rust.to_bits(),
        c32.to_bits()
    );
}

// ---------- TPA ----------

#[test]
fn tpa_update_matches_c() {
    // Mindestens drei Profile: Standard, TPA unten aktiv mit und ohne
    // `tpa_low_always`.
    struct TpaCfg {
        name: &'static str,
        tpa_rate: u8,
        tpa_breakpoint: u16,
        tpa_low_rate: i8,
        tpa_low_breakpoint: u16,
        tpa_low_always: u8,
    }
    let configs = [
        TpaCfg {
            name: "Standard",
            tpa_rate: 65,
            tpa_breakpoint: 1350,
            tpa_low_rate: 20,
            tpa_low_breakpoint: 1050,
            tpa_low_always: 0,
        },
        TpaCfg {
            name: "TPA unten aktiv ohne tpa_low_always",
            tpa_rate: 65,
            tpa_breakpoint: 1350,
            tpa_low_rate: 50,
            tpa_low_breakpoint: 1200,
            tpa_low_always: 0,
        },
        TpaCfg {
            name: "TPA unten aktiv mit tpa_low_always",
            tpa_rate: 65,
            tpa_breakpoint: 1350,
            tpa_low_rate: 50,
            tpa_low_breakpoint: 1200,
            tpa_low_always: 1,
        },
    ];
    for c in &configs {
        let fc = boot_with(|cfg| {
            // alle vier Profile gleich, `currentPidProfile` zeigt auf eines davon
            for i in 0..4 {
                let p = cfg.get_at_mut::<PidProfiles>(i);
                p.tpa_rate = c.tpa_rate;
                p.tpa_breakpoint = c.tpa_breakpoint;
                p.tpa_low_rate = c.tpa_low_rate;
                p.tpa_low_breakpoint = c.tpa_low_breakpoint;
                p.tpa_low_always = c.tpa_low_always;
            }
        });
        let rt = runtime(&fc);
        let profile = readback_profile(&fc);
        assert_eq!(profile.tpa_low_always, c.tpa_low_always, "{}", c.name);
        assert!(
            rt.tpa_low_breakpoint > 0.01,
            "{}: untere Schwelle muss über 0,01 liegen",
            c.name
        );
        let mut parts = PidParts::new();
        // SAFETY: Signatur aus pid.c:459.
        let update = unsafe { fc.func::<extern "C" fn(f32)>("pidUpdateTpaFactor") };
        let mut rng = Rng::new(42);
        // Zweige deterministisch anfahren: erst unter der unteren Schwelle
        // (Low-Zweig), dann darueber (klassisch, setzt `isTpaLowFaded`), dann
        // wieder darunter.
        let prefix = [0.0f32, 0.0, 1.0, 0.0, 0.5, 1.0, 0.25, 0.0];
        let mut faded = false;
        let mut low_branch = 0u32;
        let mut classic_branch = 0u32;
        for step in 0..STEPS {
            let throttle = if step < prefix.len() {
                prefix[step]
            } else {
                rng.f32_range(-0.5, 1.5)
            };
            // Zweigzaehler: Spiegel der C-Logik, nur zum Nachweisen, dass beide
            // Zweige liefen.
            let t = throttle.clamp(0.0, 1.0);
            let past = t >= rt.tpa_low_breakpoint || rt.tpa_low_breakpoint <= 0.01;
            if past || faded {
                classic_branch += 1;
                if !rt.tpa_low_always && !faded {
                    faded = true;
                }
            } else {
                low_branch += 1;
            }
            update(throttle);
            parts.update_tpa(&rt, throttle);
            assert_bits(
                &format!("tpaFactor ({})", c.name),
                parts.tpa_factor,
                fc.field("pidRuntime.tpaFactor"),
                step,
            );
        }
        assert!(low_branch > 0, "{}: Low-Zweig nie genommen", c.name);
        assert!(
            classic_branch > 0,
            "{}: klassischer Zweig nie genommen",
            c.name
        );
        if c.tpa_low_always != 0 {
            assert!(
                !faded,
                "{}: isTpaLowFaded bei tpa_low_always gesetzt",
                c.name
            );
        } else {
            assert!(faded, "{}: isTpaLowFaded wurde nie gesetzt", c.name);
        }
    }
}

#[test]
fn tpa_for_matches_c() {
    // `getTpaFactor` liest `tpa_mode` aus dem Profil und `tpaFactor` aus
    // `pidRuntime`; ohne `USE_WING` ist `axis` wirkungslos.
    for (mode_idx, &tpa_mode) in [0u8, 1, 2, 3, 255].iter().enumerate() {
        let fc = boot_with(|cfg| {
            for i in 0..4 {
                cfg.get_at_mut::<PidProfiles>(i).tpa_mode = tpa_mode;
            }
        });
        let profile_ptr = fc.read::<*mut c_void>("currentPidProfile");
        assert!(!profile_ptr.is_null(), "currentPidProfile ist null");
        // SAFETY: Signatur aus pid.c:1065 (statisch, daher Dateipraefix).
        let get =
            unsafe { fc.func::<extern "C" fn(*const u8, i32, u8) -> f32>("pid.c:getTpaFactor") };
        let mut rng = Rng::new(7);
        let mut counts = [[0u32; 2]; 5]; // [tpa_mode][Term: 0 = P, 1 = D]
        for step in 0..STEPS {
            let factor = rng.f32_range(0.5, 1.5);
            fc.set_field("pidRuntime.tpaFactor", factor as f64);
            let axis = (rng.next_u32() % 5) as i32;
            let term_idx = (rng.next_u32() % 2) as usize;
            let (term, c_term) = if term_idx == 0 {
                (Term::P, 0u8) // TERM_P
            } else {
                (Term::D, 2u8) // TERM_D
            };
            let c = get(profile_ptr as *const u8, axis, c_term);
            let r = tpa_for(tpa_mode, factor, term);
            assert_bits(
                &format!("getTpaFactor (tpa_mode={tpa_mode})"),
                r,
                c as f64,
                step,
            );
            counts[mode_idx][term_idx] += 1;
        }
        for (term_idx, n) in counts[mode_idx].iter().enumerate() {
            assert!(*n > 0, "tpa_mode={tpa_mode}, Term {term_idx} nie geprueft");
        }
    }
}

// ---------- Anti-Gravity ----------

#[test]
fn anti_gravity_matches_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    let mut parts = PidParts::new();
    // SAFETY: Signatur aus pid.c:512.
    let update = unsafe { fc.func::<extern "C" fn(f32)>("pidUpdateAntiGravityThrottleFilter") };
    let mut rng = Rng::new(3);
    // steigendes und fallendes Gas abwechseln (beide Zweige des C-`if`)
    let prefix = [0.0f32, 1.0, 0.0, 0.5, 0.5, 0.25, 1.0, 0.0];
    let mut prev_throttle = 0.0f32; // Spiegel von `previousThrottle` (C: BSS-Null)
    let mut rising = 0u32;
    let mut falling = 0u32;
    for step in 0..STEPS {
        let throttle = if step < prefix.len() {
            prefix[step]
        } else {
            rng.f32_range(-0.2, 1.2)
        };
        if throttle > prev_throttle {
            rising += 1;
        } else {
            falling += 1;
        }
        prev_throttle = throttle;
        update(throttle);
        parts.update_anti_gravity(&mut rt, throttle);
        assert_bits(
            "antiGravityThrottleD",
            rt.anti_gravity_throttle_d,
            fc.field("pidRuntime.antiGravityThrottleD"),
            step,
        );
        assert_eq!(
            parts.anti_gravity_throttle_d.to_bits(),
            rt.anti_gravity_throttle_d.to_bits(),
            "PidParts und PidRuntime weichen ab (Schritt {step})"
        );
    }
    assert!(
        rising > 0 && falling > 0,
        "beide Gasrichtungen nicht geprueft"
    );
}

// ---------- Acceleration Limit ----------

#[test]
fn acceleration_limit_matches_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    // `maxVelocity` auf beiden Seiten unterschiedlich je Achse setzen
    let max_v = [50.0f32, 250.0, 125.0];
    for (axis, &v) in max_v.iter().enumerate() {
        fc.set_field(&format!("pidRuntime.maxVelocity[{axis}]"), v as f64);
        rt.max_velocity[axis] = v;
    }
    let mut parts = PidParts::new();
    // SAFETY: Signatur aus pid.c:903 (statisch, daher Dateipraefix).
    let limit = unsafe { fc.func::<extern "C" fn(i32, f32) -> f32>("pid.c:accelerationLimit") };
    let mut rng = Rng::new(5);
    let mut prev = [0.0f32; 3]; // Spiegel von `previousSetpoint`
    let mut limited = 0u32;
    let mut free = 0u32;
    for step in 0..STEPS {
        let axis = (rng.next_u32() % 3) as usize;
        let setpoint = rng.f32_range(-300.0, 300.0);
        let before = prev[axis];
        let c = limit(axis as i32, setpoint);
        let r = parts.acceleration_limit(&rt, axis, setpoint);
        assert_bits("accelerationLimit", r, c as f64, step);
        if (setpoint - before).abs() > max_v[axis] {
            limited += 1;
        } else {
            free += 1;
        }
        prev[axis] = r; // C speichert den (begrenzten) Setpoint
    }
    assert!(limited > 0, "Begrenzungszweig nie genommen");
    assert!(free > 0, "Freigabezweig nie genommen");
}

// ---------- I-Term-Rotation ----------

#[test]
fn rotate_iterm_matches_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    // SAFETY: Signatur aus pid.c:929 (STATIC_UNIT_TESTED, global exportiert).
    let rotate = unsafe { fc.func::<extern "C" fn()>("rotateItermAndAxisError") };
    let mut sh = Shared::new();
    let mut rng = Rng::new(9);
    let mut on_count = 0u32;
    let mut off_count = 0u32;
    for step in 0..STEPS {
        let rotation_on = rng.next_u32().is_multiple_of(2);
        fc.set_field("pidRuntime.itermRotation", rotation_on as u8 as f64);
        rt.iterm_rotation = rotation_on;
        let mut gyro = [0.0f32; 3];
        let mut iterm = [0.0f32; 3];
        for i in 0..3 {
            gyro[i] = rng.f32_range(-2000.0, 2000.0);
            iterm[i] = rng.f32_range(-500.0, 500.0);
            fc.set_field(&format!("gyro.gyroADCf[{i}]"), gyro[i] as f64);
            fc.set_field(&format!("pidData[{i}].I"), iterm[i] as f64);
            sh.gyro[i] = gyro[i];
            sh.pid[i].i = iterm[i];
        }
        rotate();
        rotate_iterm(&rt, &mut sh);
        for i in 0..3 {
            assert_bits(
                &format!("pidData[{i}].I"),
                sh.pid[i].i,
                fc.field(&format!("pidData[{i}].I")),
                step,
            );
        }
        if rotation_on {
            on_count += 1;
        } else {
            off_count += 1;
        }
    }
    assert!(on_count > 0, "Rotationszweig nie genommen");
    assert!(off_count > 0, "Aus-Zweig nie genommen");
}

// ---------- I-Term-Relax ----------

#[test]
fn iterm_relax_matches_c() {
    // `iterm_relax` 0..4 mit beiden Arten (GYRO, SETPOINT) und einem
    // ungueltigen Typ (liefert 0.0).
    for relax in 0..=4u8 {
        for rtype in 0..=2u8 {
            let fc = boot_with(|cfg| {
                for i in 0..4 {
                    let p = cfg.get_at_mut::<PidProfiles>(i);
                    p.iterm_relax = relax;
                    p.iterm_relax_type = rtype;
                    p.iterm_relax_cutoff = 50;
                }
            });
            let profile = readback_profile(&fc);
            assert_eq!(
                profile.iterm_relax, relax,
                "Validierung hat iterm_relax geaendert"
            );
            assert_eq!(
                profile.iterm_relax_type, rtype,
                "Validierung hat iterm_relax_type geaendert"
            );
            let mut rt = PidRuntime::new(&profile, boot_looptime_us(&fc), true, 9);
            let mut sh = Shared::new();
            let apply = unsafe {
                fc.func::<extern "C" fn(i32, f32, f32, *mut f32, *mut f32)>("applyItermRelax")
            };
            let mut rng = Rng::new(1000 + relax as u32 * 10 + rtype as u32);
            // Zweigzaehler: 0 = relax aus, 1 = Achse uebersprungen,
            // 2 = decreasing I, 3 = SETPOINT multipliziert, 4 = GYRO-Deadband,
            // 5 = auf 0 gesetzt, 6 = ANGLE_MODE (Schwelle x 0,2)
            let mut counters = [0u32; 7];
            for step in 0..STEPS {
                let axis = (rng.next_u32() % 3) as usize;
                let iterm = rng.f32_range(-100.0, 100.0);
                let gyro_rate = rng.f32_range(-2000.0, 2000.0);
                let error_rate = rng.f32_range(-500.0, 500.0);
                let setpoint = rng.f32_range(-1000.0, 1000.0);
                let angle = rng.next_u32().is_multiple_of(2);
                sh.set_mode(mode::ANGLE, angle);
                fc.write::<u16>("flightModeFlags", sh.flight_mode);
                let mut c_err = error_rate;
                let mut c_set = setpoint;
                apply(axis as i32, iterm, gyro_rate, &mut c_err, &mut c_set);
                let r = iterm_relax(&mut rt, &sh, axis, iterm, gyro_rate, error_rate, setpoint);
                assert_eq!(
                    c_set.to_bits(),
                    setpoint.to_bits(),
                    "C schreibt currentPidSetpoint nicht (Schritt {step})"
                );
                assert_bits(
                    &format!("itermErrorRate (relax={relax}, type={rtype})"),
                    r,
                    c_err as f64,
                    step,
                );
                // Zweigzaehler: Spiegel der C-Bedingungen
                if rt.iterm_relax == 0 {
                    counters[0] += 1;
                } else if axis >= 2
                    && rt.iterm_relax != ITERM_RELAX_RPY
                    && rt.iterm_relax != ITERM_RELAX_RPY_INC
                {
                    counters[1] += 1;
                } else {
                    let decreasing =
                        (iterm > 0.0 && error_rate < 0.0) || (iterm < 0.0 && error_rate > 0.0);
                    if rt.iterm_relax >= ITERM_RELAX_RP_INC && decreasing {
                        counters[2] += 1;
                    } else if rt.iterm_relax_type == ITERM_RELAX_SETPOINT {
                        counters[3] += 1;
                    } else if rt.iterm_relax_type == ITERM_RELAX_GYRO {
                        counters[4] += 1;
                    } else {
                        counters[5] += 1;
                    }
                    if angle {
                        counters[6] += 1;
                    }
                }
            }
            assert_eq!(
                counters[0] + counters[1] + counters[2] + counters[3] + counters[4] + counters[5],
                STEPS as u32,
                "jeder Schritt muss genau einem Zweig zugeordnet sein"
            );
            if relax == 0 {
                assert_eq!(counters[0], STEPS as u32, "relax=0: nicht alle aus");
            } else {
                assert_eq!(counters[0], 0, "relax != 0: Aus-Zweig gelaufen");
                if relax == ITERM_RELAX_RP || relax == ITERM_RELAX_RP_INC {
                    assert!(counters[1] > 0, "relax={relax}: Achsen-Zweig nie");
                } else {
                    assert_eq!(counters[1], 0, "relax={relax}: Achsen-Zweig gelaufen");
                }
                match rtype {
                    ITERM_RELAX_SETPOINT => assert!(counters[3] > 0, "SETPOINT-Zweig nie"),
                    ITERM_RELAX_GYRO => assert!(counters[4] > 0, "GYRO-Zweig nie"),
                    _ => assert!(counters[5] > 0, "Null-Zweig nie"),
                }
                if relax >= ITERM_RELAX_RP_INC {
                    assert!(counters[2] > 0, "relax={relax}: decreasing-I nie");
                }
                assert!(counters[6] > 0, "ANGLE_MODE-Zweig nie");
            }
        }
    }
}

// ---------- Thrust Linearization ----------

#[test]
fn thrust_linearization_matches_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    // SAFETY: Signaturen aus pid.c:556 und pid.c:570.
    let apply = unsafe { fc.func::<extern "C" fn(f32) -> f32>("pidApplyThrustLinearization") };
    let compensate =
        unsafe { fc.func::<extern "C" fn(f32) -> f32>("pidCompensateThrustLinearization") };
    let mut rng = Rng::new(13);
    let edges = [
        0.0f32,
        1.0,
        -0.5,
        1.5,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for &e in &[0.0f32, 0.35, 0.55, 1.5] {
        fc.set_field("pidRuntime.thrustLinearization", e as f64);
        rt.thrust_linearization = e;
        for step in 0..STEPS {
            let motor = if step < edges.len() {
                edges[step]
            } else {
                rng.f32_range(-0.5, 1.5)
            };
            assert_bits(
                &format!("pidApplyThrustLinearization (e={e})"),
                apply_thrust_linearization(&rt, motor),
                apply(motor) as f64,
                step,
            );
            let throttle = if step < edges.len() {
                edges[step]
            } else {
                rng.f32_range(-0.5, 1.5)
            };
            assert_bits(
                &format!("pidCompensateThrustLinearization (e={e})"),
                compensate_thrust_linearization(&rt, throttle),
                compensate(throttle) as f64,
                step,
            );
        }
    }
}

// ---------- Dynamisches D-Filter ----------

#[test]
fn dyn_lpf_cutoff_matches_c() {
    let fc = boot();
    // SAFETY: Signatur aus pid.c:1728.
    let cutoff_fn =
        unsafe { fc.func::<extern "C" fn(f32, u16, u16, u8) -> f32>("dynLpfCutoffFreq") };
    let mut rng = Rng::new(17);
    // Randfaelle: min > max (negative int-Differenz), min == max, expo 0/255,
    // NaN und Unendlichkeiten.
    let edges: [(f32, u16, u16, u8); 8] = [
        (0.0, 100, 400, 5),
        (1.0, 400, 100, 5), // min > max
        (0.5, 200, 200, 0),
        (-0.5, 0, 65535, 255),
        (1.5, 65535, 0, 1),
        (f32::NAN, 100, 400, 5),
        (f32::INFINITY, 100, 400, 0),
        (f32::NEG_INFINITY, 400, 100, 10),
    ];
    for (step, &(thr, min, max, expo)) in edges.iter().enumerate() {
        assert_bits(
            "dynLpfCutoffFreq (Randfall)",
            dyn_lpf_cutoff(thr, min, max, expo),
            cutoff_fn(thr, min, max, expo) as f64,
            step,
        );
    }
    for step in 0..STEPS {
        let thr = rng.f32_range(-0.5, 1.5);
        let min = (rng.next_u32() % 65536) as u16;
        let max = (rng.next_u32() % 65536) as u16;
        let expo = (rng.next_u32() % 256) as u8;
        assert_bits(
            "dynLpfCutoffFreq",
            dyn_lpf_cutoff(thr, min, max, expo),
            cutoff_fn(thr, min, max, expo) as f64,
            step,
        );
    }
}

/// Offset der C-`dtermLowpass`-Union je Achse relativ zu `pidRuntime`,
/// empirisch bestimmt: `set_field` schreibt an die registrierte Feldadresse
/// (Union-Offset 4), wir suchen die Marker-Bytes im Speicher von `pidRuntime`.
/// Die Originalwerte werden danach zurueckgeschrieben.
fn union_offsets(fc: &Fc) -> [usize; 3] {
    let base = fc.addr("pidRuntime") as usize;
    let name = |i: usize| format!("pidRuntime.dtermLowpass[{i}].pt1Filter.k");
    let orig: [f32; 3] = core::array::from_fn(|i| fc.field(&name(i)) as f32);
    // grosse, unwahrscheinliche Bitmuster (normale Floats, exakt als f64
    // darstellbar, daher exakter Rueckweg durch `set_field`)
    let markers = [
        f32::from_bits(0x7f7ffff0),
        f32::from_bits(0x7f7fffe0),
        f32::from_bits(0x7f7fffd0),
    ];
    for (i, m) in markers.iter().enumerate() {
        fc.set_field(&name(i), *m as f64);
    }
    // SAFETY: `pidRuntime` ist eine globale C-Struktur; die ersten 4096 Bytes
    // sind lesbar. Es wird nur gelesen.
    let mem = unsafe { core::slice::from_raw_parts(base as *const u8, 4096) };
    let mut offsets = [0usize; 3];
    for (i, m) in markers.iter().enumerate() {
        let needle = m.to_le_bytes();
        let pos = mem
            .windows(4)
            .position(|w| w == needle)
            .expect("Marker im pidRuntime-Speicher nicht gefunden");
        offsets[i] = pos - 4; // registriertes Feld liegt bei Union-Offset 4
    }
    for (i, o) in orig.iter().enumerate() {
        fc.set_field(&name(i), *o as f64);
    }
    assert!(
        offsets[0] < 4096 - 20,
        "Union-Offset ausserhalb des Fensters"
    );
    assert_eq!(
        offsets[1] - offsets[0],
        offsets[2] - offsets[1],
        "Achsen haben unterschiedliche Schrittweiten"
    );
    offsets
}

/// Liest die 20 Bytes (`svfLowpassFilter_t`-Groesse) der C-`dtermLowpass`-Union
/// einer Achse. `offset` stammt aus [`union_offsets`].
fn read_union(base: usize, offset: usize) -> [f32; 5] {
    // SAFETY: `offset` liegt aus der Marker-Suche innerhalb von `pidRuntime`;
    // die Union ist 20 Bytes gross. Es wird nur gelesen.
    let bytes = unsafe { core::slice::from_raw_parts((base + offset) as *const u8, 20) };
    let mut words = [0.0; 5];
    for (i, w) in words.iter_mut().enumerate() {
        let b: [u8; 4] = bytes[i * 4..i * 4 + 4].try_into().expect("4 Bytes");
        *w = f32::from_le_bytes(b);
    }
    words
}

/// Vergleicht den Rust-Filter mit den rohen Union-Worten des C-Originals.
/// Nur die Woerter des aktiven Filtertyps haben eine Entsprechung; bei
/// `AxisFilter::None` (`nullFilterApply`) bleibt die Union unveraendert null.
fn assert_filter_matches_c(rust: AxisFilter, words: [f32; 5], what: &str, step: usize) {
    let check = |idx: usize, r: f32| {
        assert_eq!(
            r.to_bits(),
            words[idx].to_bits(),
            "{what} Schritt {step}, Wort {idx}: Rust={r:?} C={:?}",
            words[idx]
        );
    };
    match rust {
        AxisFilter::Pt1(f) => {
            check(0, f.state);
            check(1, f.k);
        }
        AxisFilter::Svf(f) => {
            check(0, f.f);
            check(1, f.a1);
            check(2, f.a2);
            check(3, f.ic1);
            check(4, f.ic2);
        }
        AxisFilter::Pt2(f) => {
            check(0, f.state);
            check(1, f.state1);
            check(2, f.k);
        }
        AxisFilter::Pt3(f) => {
            check(0, f.state);
            check(1, f.state1);
            check(2, f.state2);
            check(3, f.k);
        }
        AxisFilter::None => {
            for (idx, w) in words.iter().enumerate() {
                assert_eq!(
                    w.to_bits(),
                    0,
                    "{what} Schritt {step}, Wort {idx} nicht null"
                );
            }
        }
    }
}

#[test]
fn dyn_lpf_dterm_update_matches_c() {
    // Je Filtertyp (PT1, SVF, PT2, PT3) mit aktivem dynamischem Filter sowie
    // ein Profil ohne dynamischen Filter (`dynLpfFilter == DYN_LPF_NONE`).
    let configs = [(0u8, 100u16), (1, 100), (2, 100), (3, 100), (0, 0)];
    for (kind, dyn_min) in configs {
        let fc = boot_with(|cfg| {
            for i in 0..4 {
                let p = cfg.get_at_mut::<PidProfiles>(i);
                p.dterm_lpf1_type = kind;
                p.dterm_lpf1_dyn_min_hz = dyn_min;
                p.dterm_lpf1_dyn_max_hz = 400;
                p.dterm_lpf1_dyn_expo = 5;
            }
        });
        let profile = readback_profile(&fc);
        assert_eq!(profile.dterm_lpf1_type, kind);
        assert_eq!(profile.dterm_lpf1_dyn_min_hz, dyn_min);
        let mut rt = PidRuntime::new(&profile, boot_looptime_us(&fc), true, 9);
        let expected_filter = if dyn_min > 0 { kind + 1 } else { DYN_LPF_NONE };
        assert_eq!(rt.dyn_lpf_filter, expected_filter, "Filtertyp {kind}");
        assert_eq!(
            fc.field("pidRuntime.dynLpfFilter") as u8,
            expected_filter,
            "Filtertyp {kind}"
        );
        // Bei aktivem Filter muss der Achsen-Filter zum Profiltyp passen, sonst
        // waere der Vergleich leer.
        if dyn_min > 0 {
            for axis in 0..3 {
                let ok = matches!(
                    (kind, rt.dterm_lowpass[axis]),
                    (0, AxisFilter::Pt1(_))
                        | (1, AxisFilter::Svf(_))
                        | (2, AxisFilter::Pt2(_))
                        | (3, AxisFilter::Pt3(_))
                );
                assert!(ok, "Filtertyp {kind}, Achse {axis}: unerwarteter Filter");
            }
        }
        let offsets = union_offsets(&fc);
        let base = fc.addr("pidRuntime") as usize;
        // Boot-Zustand vor dem ersten Update vergleichen
        for (axis, &offset) in offsets.iter().enumerate() {
            assert_filter_matches_c(
                rt.dterm_lowpass[axis],
                read_union(base, offset),
                &format!("Boot Achse {axis} (Typ {kind})"),
                0,
            );
        }
        // SAFETY: Signatur aus pid.c:1691.
        let update = unsafe { fc.func::<extern "C" fn(f32)>("dynLpfDTermUpdate") };
        let mut rng = Rng::new(200 + kind as u32);
        let mut active_steps = 0u32;
        let mut inactive_steps = 0u32;
        let mut expo_steps = 0u32;
        let mut curve_steps = 0u32;
        let mut constrained = 0u32;
        let mut unconstrained = 0u32;
        for step in 0..STEPS {
            let throttle = rng.f32_range(-0.2, 1.2);
            // Min/Max/Expo zufaellig auf beiden Seiten setzen (min > max ist
            // dabei eingeschlossen: negative int-Differenz in C)
            let min = (rng.next_u32() % 65536) as u16;
            let max = (rng.next_u32() % 65536) as u16;
            let expo = (rng.next_u32() % 11) as u8;
            fc.set_field("pidRuntime.dynLpfMin", min as f64);
            fc.set_field("pidRuntime.dynLpfMax", max as f64);
            fc.set_field("pidRuntime.dynLpfCurveExpo", expo as f64);
            rt.dyn_lpf_min = min;
            rt.dyn_lpf_max = max;
            rt.dyn_lpf_curve_expo = expo;
            update(throttle);
            dyn_lpf_dterm_update(&mut rt, throttle);
            for (axis, &offset) in offsets.iter().enumerate() {
                assert_filter_matches_c(
                    rt.dterm_lowpass[axis],
                    read_union(base, offset),
                    &format!("Achse {axis} (Typ {kind})"),
                    step,
                );
            }
            if rt.dyn_lpf_filter == DYN_LPF_NONE {
                inactive_steps += 1;
            } else {
                active_steps += 1;
            }
            if expo > 0 {
                expo_steps += 1;
            } else {
                curve_steps += 1;
            }
            // SVF: Nyquist-Begrenzungszweig zaehlen (Spiegel der C-Rechnung)
            if rt.dyn_lpf_filter == DYN_LPF_SVF {
                let cutoff = if expo > 0 {
                    dyn_lpf_cutoff(throttle, min, max, expo)
                } else {
                    let x = throttle * (1.0 - (throttle * throttle) / 3.0) * 1.5;
                    libm::fmaxf(x * max as f32, min as f32)
                };
                if cutoff < 0.475 / rt.dt {
                    unconstrained += 1;
                } else {
                    constrained += 1;
                }
            }
        }
        if expected_filter == DYN_LPF_NONE {
            assert_eq!(active_steps, 0, "Typ {kind}: dynamischer Filter aktiv");
            assert_eq!(inactive_steps, STEPS as u32, "Typ {kind}: Aus-Zweig nie");
        } else {
            assert_eq!(inactive_steps, 0, "Typ {kind}: Aus-Zweig gelaufen");
            assert!(active_steps > 0, "Typ {kind}: Update-Zweig nie");
        }
        assert!(expo_steps > 0 && curve_steps > 0, "Typ {kind}: Expo-Zweige");
        if expected_filter == DYN_LPF_SVF {
            assert!(constrained > 0, "Typ SVF: Nyquist-Begrenzung nie");
            assert!(unconstrained > 0, "Typ SVF: unrestriktion nie");
        }
    }
}

// ---------- Gegenprüfung T-4805: zusätzliche Zweige und Grenzfälle ----------
// Rein additiv; die bestehenden Tests oben bleiben unverändert.

/// F-006: `tpa_breakpoint = 1000` (CLI-gültig) ergibt `tpaBreakpoint = 0` und
/// damit `tpaLowBreakpoint = MIN(..., 0) = 0`. `getTpaFactorClassic` nimmt dann
/// wegen `tpaLowBreakpoint <= 0.01f` immer den klassischen Zweig; der
/// Low-Multiplikator ist NaN (0/0) bzw. unendlich und wird nie benutzt.
#[test]
fn tpa_low_breakpoint_zero_matches_c() {
    struct Cfg {
        tpa_low_rate: i8,
        tpa_low_always: u8,
    }
    let configs = [
        Cfg {
            tpa_low_rate: 0,
            tpa_low_always: 0,
        }, // 0 / 0 -> NaN
        Cfg {
            tpa_low_rate: 50,
            tpa_low_always: 1,
        }, // 50 / 0 -> +unendlich
    ];
    for c in &configs {
        let fc = boot_with(|cfg| {
            for i in 0..4 {
                let p = cfg.get_at_mut::<PidProfiles>(i);
                p.tpa_rate = 65;
                p.tpa_breakpoint = 1000;
                p.tpa_low_rate = c.tpa_low_rate;
                p.tpa_low_breakpoint = 1000;
                p.tpa_low_always = c.tpa_low_always;
            }
        });
        let profile = readback_profile(&fc);
        assert_eq!(
            profile.tpa_breakpoint, 1000,
            "Validierung hat tpa_breakpoint geaendert"
        );
        assert_eq!(
            profile.tpa_low_rate, c.tpa_low_rate,
            "Validierung hat tpa_low_rate geaendert"
        );
        let rt = runtime(&fc);
        // Beide Seiten stehen auf der unteren Schwelle 0: der Zweig
        // `tpa_low_breakpoint <= 0.01` muss greifen.
        let c_bp = fc.field("pidRuntime.tpaLowBreakpoint") as f32;
        assert_eq!(
            rt.tpa_low_breakpoint.to_bits(),
            c_bp.to_bits(),
            "tpaLowBreakpoint"
        );
        assert!(c_bp <= 0.01, "C-seitige Schwelle ueber 0,01");
        // Der unbenutzte Low-Multiplikator muss auf beiden Seiten bitgleich
        // sein (NaN bzw. unendlich, F-006).
        assert_eq!(
            rt.tpa_low_multiplier.to_bits(),
            (fc.field("pidRuntime.tpaLowMultiplier") as f32).to_bits(),
            "tpaLowMultiplier"
        );
        let mut parts = PidParts::new();
        // SAFETY: Signatur aus pid.c:459.
        let update = unsafe { fc.func::<extern "C" fn(f32)>("pidUpdateTpaFactor") };
        let mut rng = Rng::new(77);
        let edges = [
            0.0f32,
            1.0,
            0.5,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -0.0,
            1.5,
            f32::NAN,
        ];
        let mut low_branch = 0u32;
        for step in 0..STEPS {
            let throttle = if step < edges.len() {
                edges[step]
            } else {
                rng.f32_range(-0.5, 1.5)
            };
            // Spiegel der Zweigbedingung aus getTpaFactorClassic (pid.c:444);
            // clamp laesst NaN wie constrainf durch, fuer die Vergleiche ist
            // das Vorzeichen der Null egal.
            let t = throttle.clamp(0.0, 1.0);
            if !(t >= rt.tpa_low_breakpoint || rt.tpa_low_breakpoint <= 0.01) {
                low_branch += 1;
            }
            update(throttle);
            parts.update_tpa(&rt, throttle);
            assert_bits(
                "tpaFactor (tpaLowBreakpoint=0)",
                parts.tpa_factor,
                fc.field("pidRuntime.tpaFactor"),
                step,
            );
        }
        assert_eq!(low_branch, 0, "Low-Zweig bei Schwelle 0 genommen");
    }
}

/// NaN- und Unendlichkeits-Kanten: `MAX(0, 1 - setpointHpf / threshold)` als
/// C-Makro `(0 > x) ? 0 : x` (NaN bleibt NaN), `fapplyDeadband` mit
/// NaN-Dämpfung, Vorzeichenvergleiche mit NaN. Der windupLpf-Zustand läuft auf
/// beiden Seiten mit (ein NaN bleibt dort stehen, wie in C).
#[test]
fn iterm_relax_edges_match_c() {
    for relax in [
        ITERM_RELAX_RP,
        ITERM_RELAX_RPY,
        ITERM_RELAX_RP_INC,
        ITERM_RELAX_RPY_INC,
    ] {
        for rtype in [ITERM_RELAX_GYRO, ITERM_RELAX_SETPOINT, 2u8] {
            let fc = boot_with(|cfg| {
                for i in 0..4 {
                    let p = cfg.get_at_mut::<PidProfiles>(i);
                    p.iterm_relax = relax;
                    p.iterm_relax_type = rtype;
                    p.iterm_relax_cutoff = 50;
                }
            });
            let profile = readback_profile(&fc);
            assert_eq!(profile.iterm_relax, relax);
            assert_eq!(profile.iterm_relax_type, rtype);
            let mut rt = PidRuntime::new(&profile, boot_looptime_us(&fc), true, 9);
            let mut sh = Shared::new();
            // SAFETY: Signatur aus pid.c:951.
            let apply = unsafe {
                fc.func::<extern "C" fn(i32, f32, f32, *mut f32, *mut f32)>("applyItermRelax")
            };
            let mut rng = Rng::new(5000 + relax as u32 * 10 + rtype as u32);
            // (setpoint, error_rate, iterm, gyro_rate)
            let edges = [
                (f32::NAN, f32::NAN, f32::NAN, f32::NAN),
                (f32::INFINITY, 1.0, 1.0, 1.0),
                (f32::NEG_INFINITY, -1.0, -1.0, -1.0),
                (0.0, 0.0, 0.0, 0.0),
                (-0.0, -0.0, -0.0, -0.0),
                (1e30, -1e30, 1e30, -1e30),
                (f32::NAN, 1.0, -1.0, 2.0),  // NaN nur im Setpoint
                (100.0, f32::NAN, 1.0, 2.0), // NaN nur im Fehler
            ];
            let mut nan_steps = 0u32;
            for step in 0..STEPS {
                let (setpoint, error_rate, iterm, gyro_rate) = if step < edges.len() {
                    edges[step]
                } else {
                    (
                        rng.f32_range(-1000.0, 1000.0),
                        rng.f32_range(-500.0, 500.0),
                        rng.f32_range(-100.0, 100.0),
                        rng.f32_range(-2000.0, 2000.0),
                    )
                };
                // Kanten auf festen Achsen (Schritt % 3), damit der NaN-Setpoint
                // aus Schritt 0 sicher Achse 0 vergiftet.
                let axis = if step < edges.len() {
                    step % 3
                } else {
                    (rng.next_u32() % 3) as usize
                };
                let angle = rng.next_u32().is_multiple_of(2);
                sh.set_mode(mode::ANGLE, angle);
                fc.write::<u16>("flightModeFlags", sh.flight_mode);
                let mut c_err = error_rate;
                let mut c_set = setpoint;
                apply(axis as i32, iterm, gyro_rate, &mut c_err, &mut c_set);
                let r = iterm_relax(&mut rt, &sh, axis, iterm, gyro_rate, error_rate, setpoint);
                assert_eq!(
                    c_set.to_bits(),
                    setpoint.to_bits(),
                    "C schreibt currentPidSetpoint nicht (Schritt {step})"
                );
                assert_bits(
                    &format!("itermErrorRate Kanten (relax={relax}, type={rtype})"),
                    r,
                    c_err as f64,
                    step,
                );
                if r.is_nan() {
                    nan_steps += 1;
                }
            }
            // Bei ungueltigem Typ setzt C den Fehlerwert immer auf 0.0; NaN
            // kann dort nur ueber den uebersprungenen Achsen-Zweig erscheinen.
            if rtype != 2 {
                assert!(nan_steps > 0, "relax={relax}, type={rtype}: nie NaN");
            }
        }
    }
}

/// NaN-/Unendlichkeits-Kanten für TPA und Anti-Gravity: `constrainf` lässt NaN
/// durch, `fmaxf(NaN, 0)` liefert wie in C 0, die Gasrichtungsvergleiche mit
/// NaN sind falsch. Zustand (isTpaLowFaded, previousThrottle, PT2) läuft auf
/// beiden Seiten mit.
#[test]
fn tpa_and_anti_gravity_edges_match_c() {
    let fc = boot_with(|cfg| {
        for i in 0..4 {
            let p = cfg.get_at_mut::<PidProfiles>(i);
            p.tpa_rate = 65;
            p.tpa_breakpoint = 1350;
            p.tpa_low_rate = 20;
            p.tpa_low_breakpoint = 1050;
            p.tpa_low_always = 0;
        }
    });
    let mut rt = runtime(&fc);
    assert!(
        rt.tpa_low_breakpoint > 0.01,
        "Low-Zweig muss erreichbar sein"
    );
    // --- TPA ---
    {
        let mut parts = PidParts::new();
        // SAFETY: Signatur aus pid.c:459.
        let update = unsafe { fc.func::<extern "C" fn(f32)>("pidUpdateTpaFactor") };
        let mut rng = Rng::new(31);
        // NaN zuerst (Low-Zweig, isTpaLowFaded noch false), dann erneut NaN
        // nach dem Überschreiten (klassischer Zweig, fmaxf(NaN, 0) = 0).
        let edges = [
            f32::NAN,
            1.0,
            0.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -0.0,
            0.5,
            f32::NAN,
        ];
        let mut faded = false;
        let mut nan_low = 0u32;
        let mut nan_classic = 0u32;
        for step in 0..STEPS {
            let throttle = if step < edges.len() {
                edges[step]
            } else {
                rng.f32_range(-0.5, 1.5)
            };
            let t = throttle.clamp(0.0, 1.0);
            let past = t >= rt.tpa_low_breakpoint || rt.tpa_low_breakpoint <= 0.01;
            if throttle.is_nan() {
                if past || faded {
                    nan_classic += 1;
                } else {
                    nan_low += 1;
                }
            }
            if past && !faded && !rt.tpa_low_always {
                faded = true;
            }
            update(throttle);
            parts.update_tpa(&rt, throttle);
            assert_bits(
                "tpaFactor Kanten",
                parts.tpa_factor,
                fc.field("pidRuntime.tpaFactor"),
                step,
            );
        }
        assert!(nan_low > 0, "NaN im Low-Zweig nie geprueft");
        assert!(nan_classic > 0, "NaN im klassischen Zweig nie geprueft");
    }
    // --- Anti-Gravity ---
    {
        let mut parts = PidParts::new();
        // SAFETY: Signatur aus pid.c:512.
        let update = unsafe { fc.func::<extern "C" fn(f32)>("pidUpdateAntiGravityThrottleFilter") };
        let mut rng = Rng::new(32);
        let edges = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            1.0,
            f32::NAN,
            0.5,
            -0.0,
        ];
        let mut nan_steps = 0u32;
        for step in 0..STEPS {
            let throttle = if step < edges.len() {
                edges[step]
            } else {
                rng.f32_range(-0.2, 1.2)
            };
            update(throttle);
            parts.update_anti_gravity(&mut rt, throttle);
            assert_bits(
                "antiGravityThrottleD Kanten",
                rt.anti_gravity_throttle_d,
                fc.field("pidRuntime.antiGravityThrottleD"),
                step,
            );
            if rt.anti_gravity_throttle_d.is_nan() {
                nan_steps += 1;
            }
        }
        assert!(nan_steps > 0, "NaN in der Gasableitung nie geprueft");
    }
}

/// Kanten für `accelerationLimit`: negatives, nulles und NaN-`maxVelocity`
/// (C: `fabsf(currentVelocity) > maxVelocity[axis]` ist bei NaN falsch, bei
/// negativem Limit fast immer wahr) sowie NaN-/unendliche Setpoints.
/// `previousSetpoint` läuft auf beiden Seiten mit.
#[test]
fn acceleration_limit_edges_match_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    // Achse 0: negatives Limit, Achse 1: Null, Achse 2: NaN
    let max_v = [-5.0f32, 0.0, f32::NAN];
    for (axis, &v) in max_v.iter().enumerate() {
        fc.set_field(&format!("pidRuntime.maxVelocity[{axis}]"), v as f64);
        rt.max_velocity[axis] = v;
    }
    let mut parts = PidParts::new();
    // SAFETY: Signatur aus pid.c:903 (statisch, daher Dateipraefix).
    let limit = unsafe { fc.func::<extern "C" fn(i32, f32) -> f32>("pid.c:accelerationLimit") };
    let mut rng = Rng::new(33);
    // Kanten auf festen Achsen (Schritt % 3), NaN erst zuletzt, damit die
    // Limit-Zweige vorher mit endlichen Werten laufen.
    let edges = [
        100.0f32,
        -100.0,
        0.0,
        -0.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::NAN,
    ];
    let mut prev_mirror = [0.0f32; 3];
    let mut limited = [0u32; 3];
    for step in 0..STEPS {
        let axis = if step < edges.len() {
            step % 3
        } else {
            (rng.next_u32() % 3) as usize
        };
        let setpoint = if step < edges.len() {
            edges[step]
        } else {
            rng.f32_range(-300.0, 300.0)
        };
        // Spiegel der C-Bedingung (pid.c:906)
        let cv = setpoint - prev_mirror[axis];
        if cv.abs() > max_v[axis] {
            limited[axis] += 1;
        }
        let c = limit(axis as i32, setpoint);
        let r = parts.acceleration_limit(&rt, axis, setpoint);
        assert_bits("accelerationLimit Kanten", r, c as f64, step);
        prev_mirror[axis] = r; // C speichert den (begrenzten) Setpoint
    }
    assert!(limited[0] > 0, "negatives Limit nie begrenzt");
    assert!(limited[1] > 0, "Null-Limit nie begrenzt");
    assert_eq!(limited[2], 0, "NaN-Limit hat begrenzt");
}

/// Kanten für `rotateItermAndAxisError`: NaN-/unendliche Gyro- und I-Term-Werte
/// im Rotationszweig. `rotateVector` überschreibt `v` während der Schleife;
/// die NaN-/Inf-Ausbreitung muss bitgleich bleiben.
#[test]
fn rotate_iterm_edges_match_c() {
    let fc = boot();
    let mut rt = runtime(&fc);
    rt.iterm_rotation = true;
    fc.set_field("pidRuntime.itermRotation", true as u8 as f64);
    // SAFETY: Signatur aus pid.c:929 (STATIC_UNIT_TESTED, global exportiert).
    let rotate = unsafe { fc.func::<extern "C" fn()>("rotateItermAndAxisError") };
    let mut sh = Shared::new();
    let mut rng = Rng::new(34);
    let edges: [([f32; 3], [f32; 3]); 4] = [
        ([f32::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]),
        (
            [f32::INFINITY, 1.0, -1.0],
            [1.0, f32::INFINITY, f32::NEG_INFINITY],
        ),
        ([0.0, 0.0, 0.0], [f32::NAN, f32::INFINITY, 0.0]),
        ([1.0, 2.0, 3.0], [f32::NEG_INFINITY, 0.0, f32::NAN]),
    ];
    let mut nan_steps = 0u32;
    for step in 0..STEPS {
        let (gyro, iterm) = if step < edges.len() {
            edges[step]
        } else {
            let mut g = [0.0f32; 3];
            let mut it = [0.0f32; 3];
            for i in 0..3 {
                g[i] = rng.f32_range(-2000.0, 2000.0);
                it[i] = rng.f32_range(-500.0, 500.0);
            }
            (g, it)
        };
        for i in 0..3 {
            fc.set_field(&format!("gyro.gyroADCf[{i}]"), gyro[i] as f64);
            fc.set_field(&format!("pidData[{i}].I"), iterm[i] as f64);
            sh.gyro[i] = gyro[i];
            sh.pid[i].i = iterm[i];
        }
        rotate();
        rotate_iterm(&rt, &mut sh);
        for i in 0..3 {
            assert_bits(
                &format!("pidData[{i}].I Kanten"),
                sh.pid[i].i,
                fc.field(&format!("pidData[{i}].I")),
                step,
            );
            if sh.pid[i].i.is_nan() {
                nan_steps += 1;
            }
        }
    }
    assert!(nan_steps > 0, "NaN im Rotationszweig nie geprueft");
}
