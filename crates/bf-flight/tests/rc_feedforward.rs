// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc.c
//! Vergleichstest: Sollraten und Vorsteuerung je Paket gegen `processRcCommand`
//! des C-Originals (3000 Pakete mit je 32 Reglertakten).

use bf_config::gen_pg::{ControlRateProfiles, PidProfiles, RxConfig};
use bf_config::pg::Config;
use bf_flight::pid_init::FfParams;
use bf_flight::rc_feedforward::RcProcessor;
use bf_flight::shared::{mode, BoxId, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

/// C: `serialrx_type_e` (src/main/rx/rx.h)
const SERIALRX_SBUS: u8 = 2;
const SERIALRX_CRSF: u8 = 9;

/// PGN-Nummern der zurückzulesenden Gruppen (PG_META in bf-config).
const PG_CONTROL_RATE_PROFILES: u16 = 12;
const PG_RX_CONFIG: u16 = 24;

const PACKETS: usize = 3000;
const TICKS: usize = 32;

fn assert_bits(actual: f32, expected: f32, what: &str, case: &str, packet: usize, tick: usize) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what} in {case}, Paket {packet}, Takt {tick}: {actual:?} != {expected:?}"
    );
}

/// Liest eine Konfigurationsgruppe aus dem C-Code zurück; `boot` kann C sie
/// validiert haben. `T` ist `#[repr(C)]` und enthält nur Ganzzahlen.
fn readback_pg<T: Copy>(fc: &Fc, pgn: u16) -> T {
    let bytes = fc.pg(pgn).expect("Gruppe fehlt in C");
    let size = core::mem::size_of::<T>();
    assert!(
        bytes.len() >= size,
        "pg({pgn}) zu kurz: {} < {size}",
        bytes.len()
    );
    // SAFETY: `T` ist `#[repr(C)]`, enthält nur Ganzzahlen; `gen_pg` prüft
    // Größe und Offsets. Jedes Bitmuster ist gültig.
    unsafe { (bytes.as_ptr() as *const T).read_unaligned() }
}

/// Die Feedforward-Parameter so, wie der C-Code sie in `pidRuntime` hat
/// (`pidInitConfig`); so sind Rust und C mit identischen Eingaben gefahren.
fn ff_params(fc: &Fc) -> FfParams {
    FfParams {
        averaging: fc.field("pidRuntime.feedforwardAveraging") as u8,
        smooth_factor: fc.field("pidRuntime.feedforwardSmoothFactor") as f32,
        jitter_factor_inv: fc.field("pidRuntime.feedforwardJitterFactorInv") as f32,
        boost_factor: fc.field("pidRuntime.feedforwardBoostFactor") as f32,
        transition: fc.field("pidRuntime.feedforwardTransition") as f32,
        transition_inv: fc.field("pidRuntime.feedforwardTransitionInv") as f32,
        max_rate_limit: fc.field("pidRuntime.feedforwardMaxRateLimit") as u8,
        yaw_hold_gain: fc.field("pidRuntime.feedforwardYawHoldGain") as f32,
        yaw_hold_time: fc.field("pidRuntime.feedforwardYawHoldTime") as f32,
        interpolate: fc.field("pidRuntime.feedforwardInterpolate") != 0.0,
    }
}

fn case_config(
    rc_smoothing: u8,
    averaging: u8,
    transition: u8,
    provider: u8,
    cam_angle: u8,
) -> Config {
    let mut cfg = test_config();
    {
        let pid = cfg.get_at_mut::<PidProfiles>(0);
        pid.feedforward_averaging = averaging;
        pid.feedforward_transition = transition;
        pid.feedforward_smooth_factor = 25;
        pid.feedforward_jitter_factor = 10;
        pid.feedforward_boost = 50;
        pid.feedforward_max_rate_limit = 50;
        pid.feedforward_yaw_hold_gain = 100;
        pid.feedforward_yaw_hold_time = 200;
    }
    {
        let rx = cfg.get_mut::<RxConfig>();
        rx.serialrx_provider = provider;
        rx.fpvCamAngleDegrees = cam_angle;
        rx.rc_smoothing = rc_smoothing;
        rx.rc_smoothing_setpoint_cutoff = 0;
        rx.rc_smoothing_throttle_cutoff = 0;
        rx.rc_smoothing_auto_factor_rpy = 5;
        rx.rc_smoothing_auto_factor_throttle = 3;
    }
    {
        let rates = cfg.get_at_mut::<ControlRateProfiles>(0);
        rates.rates_type = 0; // RATES_TYPE_BETAFLIGHT
        rates.rcRates = [80, 80, 70];
        rates.rcExpo = [20, 20, 10];
        rates.rates = [60, 60, 50];
        rates.rate_limit = [1998, 1998, 1998];
    }
    cfg
}

#[allow(clippy::too_many_arguments)]
fn run_case(rc_smoothing: u8, averaging: u8, transition: u8, provider: u8, cam_angle: u8) {
    let case = format!(
        "smoothing {rc_smoothing}, averaging {averaging}, transition {transition}, provider {provider}, cam {cam_angle}"
    );
    let cfg = case_config(rc_smoothing, averaging, transition, provider, cam_angle);
    let fc = Fc::new();
    fc.boot(&cfg);

    // Nach `boot` zurücklesen, was C tatsächlich verwendet.
    let rates: ControlRateProfiles = readback_pg(&fc, PG_CONTROL_RATE_PROFILES);
    let rx: RxConfig = readback_pg(&fc, PG_RX_CONFIG);
    let ff = ff_params(&fc);
    let pid_dt = fc.read::<u32>("targetPidLooptime") as f32 * 1e-6;

    let mut sh = Shared::new();
    sh.rx_receiving = true;
    sh.flight_mode = 0; // kein HEADFREE
    fc.write::<u16>("flightModeFlags", 0);

    let mut rust = RcProcessor::new(&rates, &rx, &ff, &mut sh);

    // Anfangszustand nach `initRcProcessing`: `maxRcRate` ist berechnet,
    // `rawSetpoint`/`feedforwardRaw`/`feedforwardSmoothed` sind 0.
    let c_max_rc_rate: [f32; 3] = fc.read("maxRcRate");
    let c_raw: [f32; 3] = fc.read("rawSetpoint");
    let c_ff_raw: [f32; 3] = fc.read("feedforwardRaw");
    let c_ff_smooth: [f32; 3] = fc.read("feedforwardSmoothed");
    for axis in 0..3 {
        assert_eq!(
            sh.max_rc_rate[axis].to_bits(),
            c_max_rc_rate[axis].to_bits(),
            "maxRcRate Achse {axis} in {case}"
        );
        assert_eq!(
            rust.raw_setpoint[axis].to_bits(),
            c_raw[axis].to_bits(),
            "rawSetpoint Achse {axis} in {case}"
        );
        assert_eq!(
            rust.feedforward_raw[axis].to_bits(),
            c_ff_raw[axis].to_bits(),
            "feedforwardRaw Achse {axis} in {case}"
        );
        assert_eq!(
            sh.feedforward[axis].to_bits(),
            c_ff_smooth[axis].to_bits(),
            "feedforwardSmoothed Achse {axis} in {case}"
        );
    }

    // C-Funktionen und Variablen einmal auflösen (kein dlsym in der Schleife).
    // SAFETY: Signatur aus src/main/fc/rc.c.
    let process_rc = unsafe { fc.func::<extern "C" fn()>("processRcCommand") };
    let c_raw_setpoint = fc.addr("rawSetpoint") as *const [f32; 3];
    let c_feedforward_raw = fc.addr("feedforwardRaw") as *const [f32; 3];
    let c_setpoint_rate = fc.addr("setpointRate") as *const [f32; 3];
    let c_feedforward_smooth = fc.addr("feedforwardSmoothed") as *const [f32; 3];
    let c_rc_deflection = fc.addr("rcDeflection") as *const [f32; 3];
    let c_rc_deflection_smooth = fc.addr("rcDeflectionSmoothed") as *const [f32; 3];
    let c_max_defl = fc.addr("maxRcDeflectionAbs") as *const f32;
    // `getSetpointRate`/`getFeedforward`/`getRcDeflection` (rc.c:112-160) wählen
    // je nach `rc_smoothing` zwischen Roh- und Geglätteten Wert.
    let smoothing_on = rx.rc_smoothing != 0;

    let mut rng = Rng::new(1);
    let mut prev_cmd = [0.0f32; 4];
    let mut duplicates = 0usize;
    let mut movements = 0usize;
    let mut scale_on = 0usize;
    let mut scale_off = 0usize;
    let mut transition_on = 0usize;

    for packet in 0..PACKETS {
        // Zufällige Bewegung mit Dopplern: mit Wahrscheinlichkeit wiederholen wir
        // den vorherigen Knüppelwert je Achse (Duplicate-Paket).
        let mut cmd = [0.0f32; 4];
        let mut duplicated = false;
        for (axis, slot) in cmd.iter_mut().enumerate() {
            if axis < 3 && rng.next_u32().is_multiple_of(4) {
                *slot = prev_cmd[axis];
                duplicated = true;
            } else if axis < 3 {
                *slot = rng.f32_range(-1.0, 1.0);
            } else {
                *slot = rng.f32_range(0.0, 1.0);
            }
        }
        if duplicated {
            duplicates += 1;
        } else {
            movements += 1;
        }
        prev_cmd = cmd;
        // Paketintervall mit Jitter (1000..19999 us).
        let interval_us = 1000 + (rng.next_u32() % 19_000) as u16;
        let rate_hz = 1e6 / interval_us as f32;

        // Kamerawinkel-Zweige: bei gesetztem Winkel wechseln Box und HEADFREE,
        // damit alle drei Bedingungen der Mischung (rc.c:694) vorkommen.
        let (box_on, headfree) = if cam_angle != 0 {
            match packet % 3 {
                0 => (true, false),  // Mischung aktiv
                1 => (false, false), // BOXFPVANGLEMIX aus
                _ => (true, true),   // HEADFREE an
            }
        } else {
            (false, false)
        };
        if cam_angle != 0 {
            fc.write(
                "rcModeActivationMask",
                if box_on {
                    1u64 << (BoxId::FpvAngleMix as u8)
                } else {
                    0
                },
            );
            sh.boxes.set(BoxId::FpvAngleMix as u8, box_on);
            let flags = if headfree { mode::HEADFREE } else { 0 };
            fc.write::<u16>("flightModeFlags", flags);
            sh.flight_mode = flags;
            if box_on && !headfree {
                scale_on += 1;
            } else {
                scale_off += 1;
            }
        }

        // Transition-Zweig: |Knüppel| unter der Transition-Schwelle.
        if ff.transition != 0.0 && cmd[..3].iter().any(|c| c.abs() < ff.transition) {
            transition_on += 1;
        }

        // C: Paketwerte setzen (rc.c: `rcCommand`, `isRxDataNew`, Paketrate).
        fc.write("rcCommand", cmd);
        fc.write("isRxDataNew", true);
        fc.write("currentRxIntervalUs", interval_us);
        fc.write("currentRxRateHz", rate_hz);
        fc.write("isRxRateValid", true);
        fc.write("rxSignalReceived", true);
        // Rust: derselbe Zustand.
        sh.rc_command = cmd;
        sh.rx_receiving = true;
        rust.rate.interval_us = interval_us;
        rust.rate.rate_hz = rate_hz;
        rust.rate.valid = true;

        for tick in 0..TICKS {
            process_rc();
            rust.process(&mut sh, tick == 0, &rates, &rx, &ff, pid_dt);
            // SAFETY: Adressen aus der C-Bibliothek; Typen nach Vertrag gleich.
            let c_raw: [f32; 3] = unsafe { *c_raw_setpoint };
            let c_ffraw: [f32; 3] = unsafe { *c_feedforward_raw };
            let c_setpoint: [f32; 3] = if smoothing_on {
                unsafe { *c_setpoint_rate }
            } else {
                c_raw
            };
            let c_ff: [f32; 3] = if smoothing_on {
                unsafe { *c_feedforward_smooth }
            } else {
                c_ffraw
            };
            let c_defl: [f32; 3] = if smoothing_on {
                unsafe { *c_rc_deflection_smooth }
            } else {
                unsafe { *c_rc_deflection }
            };
            let c_maxdefl: f32 = unsafe { *c_max_defl };
            for axis in 0..3 {
                assert_bits(
                    rust.raw_setpoint[axis],
                    c_raw[axis],
                    "rawSetpoint",
                    &case,
                    packet,
                    tick,
                );
                assert_bits(
                    rust.feedforward_raw[axis],
                    c_ffraw[axis],
                    "feedforwardRaw",
                    &case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.setpoint[axis],
                    c_setpoint[axis],
                    "getSetpointRate",
                    &case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.feedforward[axis],
                    c_ff[axis],
                    "getFeedforward",
                    &case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.rc_deflection[axis],
                    c_defl[axis],
                    "getRcDeflection",
                    &case,
                    packet,
                    tick,
                );
            }
            assert_bits(
                sh.max_rc_deflection_abs,
                c_maxdefl,
                "maxRcDeflectionAbs",
                &case,
                packet,
                tick,
            );
        }
    }

    // Die geprüften Zweige müssen vorkommen.
    assert!(duplicates > 0 && movements > 0, "Bewegung in {case}");
    if cam_angle != 0 {
        assert!(
            scale_on > 0 && scale_off > 0,
            "Kamerawinkel-Zweige in {case}"
        );
    }
    if transition != 0 {
        assert!(transition_on > 0, "Transition-Zweig in {case}");
    }
}

#[test]
fn feedforward_matches_c() {
    for rc_smoothing in [0u8, 1] {
        for averaging in 0..=3u8 {
            for transition in [0u8, 50] {
                for provider in [SERIALRX_SBUS, SERIALRX_CRSF] {
                    for cam_angle in [0u8, 30] {
                        run_case(rc_smoothing, averaging, transition, provider, cam_angle);
                    }
                }
            }
        }
    }
}

/// Zufällige Bewegung mit Dopplern wie in `run_case`; `prev` ist das Paket davor.
fn random_cmd(rng: &mut Rng, prev: [f32; 4]) -> [f32; 4] {
    let mut cmd = [0.0f32; 4];
    for (axis, slot) in cmd.iter_mut().enumerate() {
        if axis < 3 && rng.next_u32().is_multiple_of(4) {
            *slot = prev[axis];
        } else if axis < 3 {
            *slot = rng.f32_range(-1.0, 1.0);
        } else {
            *slot = rng.f32_range(0.0, 1.0);
        }
    }
    cmd
}

/// Nachweis, dass die geprüften Zweige wirklich durchlaufen wurden.
struct Stats {
    /// Größter |rawSetpoint|-Wert über alle Achsen und Takte.
    max_abs_raw: f32,
    /// Mindestens eine Achse < 3 wiederholte den vorherigen Knüppelwert.
    saw_repeat: bool,
}

/// Treibt C und Rust über `packets` Pakete mit je `ticks` Reglertakten und
/// vergleicht alle Werte wie `run_case`, zusätzlich `rcDeflectionAbs` je Achse.
/// `cmd_fn` liefert die Knüppelwerte je Paket (`packet` ist die laufende Nummer).
#[allow(clippy::too_many_arguments)]
fn drive_compare(
    fc: &Fc,
    rust: &mut RcProcessor,
    sh: &mut Shared,
    rates: &ControlRateProfiles,
    rx: &RxConfig,
    ff: &FfParams,
    pid_dt: f32,
    packets: usize,
    ticks: usize,
    case: &str,
    packet0: usize,
    mut cmd_fn: impl FnMut(usize, &mut Rng, [f32; 4]) -> [f32; 4],
) -> Stats {
    // C-Funktionen und Variablen einmal auflösen (kein dlsym in der Schleife).
    // SAFETY: Signaturen aus src/main/fc/rc.c.
    let process_rc = unsafe { fc.func::<extern "C" fn()>("processRcCommand") };
    let c_raw_setpoint = fc.addr("rawSetpoint") as *const [f32; 3];
    let c_feedforward_raw = fc.addr("feedforwardRaw") as *const [f32; 3];
    let c_setpoint_rate = fc.addr("setpointRate") as *const [f32; 3];
    let c_feedforward_smooth = fc.addr("feedforwardSmoothed") as *const [f32; 3];
    let c_rc_deflection = fc.addr("rcDeflection") as *const [f32; 3];
    let c_rc_deflection_abs = fc.addr("rcDeflectionAbs") as *const [f32; 3];
    let c_rc_deflection_smooth = fc.addr("rcDeflectionSmoothed") as *const [f32; 3];
    let c_max_defl = fc.addr("maxRcDeflectionAbs") as *const f32;
    let smoothing_on = rx.rc_smoothing != 0;

    let mut stats = Stats {
        max_abs_raw: 0.0,
        saw_repeat: false,
    };
    let mut rng = Rng::new(1);
    let mut prev_cmd = [0.0f32; 4];
    for packet in packet0..packet0 + packets {
        let cmd = cmd_fn(packet, &mut rng, prev_cmd);
        if cmd[..3]
            .iter()
            .zip(prev_cmd[..3].iter())
            .any(|(a, b)| a == b)
        {
            stats.saw_repeat = true;
        }
        prev_cmd = cmd;
        // Paketintervall mit Jitter (1000..19999 us).
        let interval_us = 1000 + (rng.next_u32() % 19_000) as u16;
        let rate_hz = 1e6 / interval_us as f32;

        // C: Paketwerte setzen, Rust: derselbe Zustand.
        fc.write("rcCommand", cmd);
        fc.write("isRxDataNew", true);
        fc.write("currentRxIntervalUs", interval_us);
        fc.write("currentRxRateHz", rate_hz);
        fc.write("isRxRateValid", true);
        fc.write("rxSignalReceived", true);
        sh.rc_command = cmd;
        sh.rx_receiving = true;
        rust.rate.interval_us = interval_us;
        rust.rate.rate_hz = rate_hz;
        rust.rate.valid = true;

        for tick in 0..ticks {
            process_rc();
            rust.process(sh, tick == 0, rates, rx, ff, pid_dt);
            // SAFETY: Adressen aus der C-Bibliothek; Typen nach Vertrag gleich.
            let c_raw: [f32; 3] = unsafe { *c_raw_setpoint };
            let c_ffraw: [f32; 3] = unsafe { *c_feedforward_raw };
            let c_setpoint: [f32; 3] = if smoothing_on {
                unsafe { *c_setpoint_rate }
            } else {
                c_raw
            };
            let c_ff: [f32; 3] = if smoothing_on {
                unsafe { *c_feedforward_smooth }
            } else {
                c_ffraw
            };
            let c_defl: [f32; 3] = if smoothing_on {
                unsafe { *c_rc_deflection_smooth }
            } else {
                unsafe { *c_rc_deflection }
            };
            let c_defl_abs: [f32; 3] = unsafe { *c_rc_deflection_abs };
            let c_maxdefl: f32 = unsafe { *c_max_defl };
            for axis in 0..3 {
                let v = rust.raw_setpoint[axis].abs();
                if v > stats.max_abs_raw {
                    stats.max_abs_raw = v;
                }
                assert_bits(
                    rust.raw_setpoint[axis],
                    c_raw[axis],
                    "rawSetpoint",
                    case,
                    packet,
                    tick,
                );
                assert_bits(
                    rust.feedforward_raw[axis],
                    c_ffraw[axis],
                    "feedforwardRaw",
                    case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.setpoint[axis],
                    c_setpoint[axis],
                    "getSetpointRate",
                    case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.feedforward[axis],
                    c_ff[axis],
                    "getFeedforward",
                    case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.rc_deflection[axis],
                    c_defl[axis],
                    "getRcDeflection",
                    case,
                    packet,
                    tick,
                );
                assert_bits(
                    sh.rc_deflection_abs[axis],
                    c_defl_abs[axis],
                    "getRcDeflectionAbs",
                    case,
                    packet,
                    tick,
                );
            }
            assert_bits(
                sh.max_rc_deflection_abs,
                c_maxdefl,
                "maxRcDeflectionAbs",
                case,
                packet,
                tick,
            );
        }
    }
    stats
}

/// Konfiguration mit extremen Raten, sodass `rate_limit` und die
/// Kamerawinkel-Begrenzung (SETPOINT_RATE_LIMIT) tatsächlich greifen.
fn extreme_config(cam_angle: u8, rate_limit: u16) -> Config {
    let mut cfg = test_config();
    {
        let pid = cfg.get_at_mut::<PidProfiles>(0);
        pid.feedforward_averaging = 2;
        pid.feedforward_transition = 50;
        pid.feedforward_smooth_factor = 25;
        pid.feedforward_jitter_factor = 10;
        pid.feedforward_boost = 50;
        pid.feedforward_max_rate_limit = 50;
        pid.feedforward_yaw_hold_gain = 100;
        pid.feedforward_yaw_hold_time = 200;
    }
    {
        let rx = cfg.get_mut::<RxConfig>();
        rx.serialrx_provider = SERIALRX_SBUS;
        rx.fpvCamAngleDegrees = cam_angle;
        rx.rc_smoothing = 1;
        rx.rc_smoothing_setpoint_cutoff = 0;
        rx.rc_smoothing_throttle_cutoff = 0;
        rx.rc_smoothing_auto_factor_rpy = 5;
        rx.rc_smoothing_auto_factor_throttle = 3;
    }
    {
        let rates = cfg.get_at_mut::<ControlRateProfiles>(0);
        rates.rates_type = 0; // RATES_TYPE_BETAFLIGHT
        rates.rcRates = [255, 255, 255];
        rates.rcExpo = [0, 0, 0];
        rates.rates = [255, 255, 255];
        rates.rate_limit = [rate_limit; 3];
    }
    cfg
}

/// Setzt `fpvCamAngleDegrees` mitten im Strom in der laufenden C-Konfiguration
/// und liefert die geänderte Gruppe für die Rust-Seite.
fn set_cam_angle(fc: &Fc, angle: u8) -> RxConfig {
    let mut rx: RxConfig = readback_pg(fc, PG_RX_CONFIG);
    rx.fpvCamAngleDegrees = angle;
    let mut bytes = fc.pg(PG_RX_CONFIG).expect("rxConfig PG");
    // SAFETY: `RxConfig` ist #[repr(C)] und enthält nur Ganzzahlen; die
    // Struktur liegt am Anfang der Gruppe (readback_pg prüft die Größe).
    let src = unsafe {
        core::slice::from_raw_parts(
            (&rx as *const RxConfig) as *const u8,
            core::mem::size_of::<RxConfig>(),
        )
    };
    bytes[..src.len()].copy_from_slice(src);
    assert!(fc.set_pg(PG_RX_CONFIG, &bytes), "rxConfig schreiben");
    rx
}

/// `reinit` mitten im Strom gegen C `initRcProcessing`, dazu die Begrenzungen
/// auf `rate_limit` und SETPOINT_RATE_LIMIT sowie der Kamerawinkel-Wechsel,
/// die im Bestandstest nie vorkommen.
#[test]
fn reinit_and_clamps_match_c() {
    let case = "reinit/clamps";
    let cfg = extreme_config(0, 1500);
    let fc = Fc::new();
    fc.boot(&cfg);

    let rates: ControlRateProfiles = readback_pg(&fc, PG_CONTROL_RATE_PROFILES);
    let rx: RxConfig = readback_pg(&fc, PG_RX_CONFIG);
    let ff = ff_params(&fc);
    let pid_dt = fc.read::<u32>("targetPidLooptime") as f32 * 1e-6;
    assert_eq!(rates.rate_limit, [1500, 1500, 1500], "rate_limit in C");

    let mut sh = Shared::new();
    sh.rx_receiving = true;
    let mut rust = RcProcessor::new(&rates, &rx, &ff, &mut sh);

    // Phase A (Kamerawinkel 0): volle Ausschläge mit wechselndem Vorzeichen.
    // angleRate (~210940) übersteigt rate_limit (1500) deutlich; ohne
    // Klemmung wären die Werte riesig, mit falscher Grenze nicht 1500.
    let stats_a = drive_compare(
        &fc,
        &mut rust,
        &mut sh,
        &rates,
        &rx,
        &ff,
        pid_dt,
        20,
        32,
        case,
        0,
        |packet, _rng, _prev| {
            let s = if packet % 2 == 0 { 1.0 } else { -1.0 };
            [s, 0.5 * s, -s, 0.5]
        },
    );
    assert_eq!(
        stats_a.max_abs_raw.to_bits(),
        1500.0f32.to_bits(),
        "rate_limit-Klemmung muss in Phase A greifen ({case})"
    );

    // Phase B: Kamerawinkel 30 Grad, Mischung aktiv. Die gemischten
    // Roll/Gier-Werte 1500*(cos+sin) ~ 2049 übersteigen SETPOINT_RATE_LIMIT
    // (1998); Nick bleibt bei 1500 (rate_limit), ist also unterscheidbar.
    let rx30 = set_cam_angle(&fc, 30);
    fc.write("rcModeActivationMask", 1u64 << (BoxId::FpvAngleMix as u8));
    sh.boxes.set(BoxId::FpvAngleMix as u8, true);
    let stats_b = drive_compare(
        &fc,
        &mut rust,
        &mut sh,
        &rates,
        &rx30,
        &ff,
        pid_dt,
        20,
        32,
        case,
        20,
        |packet, _rng, _prev| {
            let s = if packet % 2 == 0 { 1.0 } else { -1.0 };
            [s, 0.5 * s, -s, 0.5]
        },
    );
    assert_eq!(
        stats_b.max_abs_raw.to_bits(),
        1998.0f32.to_bits(),
        "SETPOINT_RATE_LIMIT-Klemmung muss in Phase B greifen ({case})"
    );

    // Neueinrichtung mitten im Strom: C `initRcProcessing` gegen Rust `reinit`.
    fc.call("initRcProcessing");
    rust.reinit(&rates, &rx30, &ff, &mut sh);

    // Zustand direkt nach der Neueinrichtung: Was C zurücksetzt (feedforwardRaw,
    // feedforwardSmoothed, maxRcRate neu, yawHoldLpf) und was es erhält
    // (rawSetpoint, setpointRate, rcDeflectionSmoothed, feedforwardData),
    // muss Rust genauso behandeln.
    let c_max_rc_rate: [f32; 3] = fc.read("maxRcRate");
    let c_raw: [f32; 3] = fc.read("rawSetpoint");
    let c_ffraw: [f32; 3] = fc.read("feedforwardRaw");
    // SAFETY: Signaturen aus src/main/fc/rc.c.
    let get_ff = unsafe { fc.func::<extern "C" fn(i32) -> f32>("getFeedforward") };
    let get_sp = unsafe { fc.func::<extern "C" fn(i32) -> f32>("getSetpointRate") };
    let get_defl = unsafe { fc.func::<extern "C" fn(i32) -> f32>("getRcDeflection") };
    let get_defl_abs = unsafe { fc.func::<extern "C" fn(i32) -> f32>("getRcDeflectionAbs") };
    let get_max_defl = unsafe { fc.func::<extern "C" fn() -> f32>("getMaxRcDeflectionAbs") };
    for axis in 0..3 {
        assert_eq!(
            sh.max_rc_rate[axis].to_bits(),
            c_max_rc_rate[axis].to_bits(),
            "maxRcRate Achse {axis} nach reinit in {case}"
        );
        assert_eq!(
            rust.raw_setpoint[axis].to_bits(),
            c_raw[axis].to_bits(),
            "rawSetpoint Achse {axis} nach reinit in {case}"
        );
        assert_eq!(
            rust.feedforward_raw[axis].to_bits(),
            c_ffraw[axis].to_bits(),
            "feedforwardRaw Achse {axis} nach reinit in {case}"
        );
        assert_bits(
            sh.setpoint[axis],
            get_sp(axis as i32),
            "getSetpointRate nach reinit",
            case,
            40,
            0,
        );
        assert_bits(
            sh.feedforward[axis],
            get_ff(axis as i32),
            "getFeedforward nach reinit",
            case,
            40,
            0,
        );
        assert_bits(
            sh.rc_deflection[axis],
            get_defl(axis as i32),
            "getRcDeflection nach reinit",
            case,
            40,
            0,
        );
        assert_bits(
            sh.rc_deflection_abs[axis],
            get_defl_abs(axis as i32),
            "getRcDeflectionAbs nach reinit",
            case,
            40,
            0,
        );
    }
    assert_bits(
        sh.max_rc_deflection_abs,
        get_max_defl(),
        "maxRcDeflectionAbs nach reinit",
        case,
        40,
        0,
    );

    // Phase C: zufällige Bewegung mit Dopplern; der über reinit erhaltene
    // Vorwerte-Zustand (feedforwardData, Filterzustände) muss weiterwirken.
    let stats_c = drive_compare(
        &fc,
        &mut rust,
        &mut sh,
        &rates,
        &rx30,
        &ff,
        pid_dt,
        100,
        32,
        case,
        40,
        |_packet, rng, prev| random_cmd(rng, prev),
    );
    assert!(stats_c.saw_repeat, "Duplikate in Phase C ({case})");

    // Phase D: Kamerawinkel mitten im Strom ändern (30 -> 45 Grad) mit
    // mäßigen Ausschlägen: angleRate ~527 dps (C validiert die Super-Rates
    // auf 100), also weder rate_limit noch SETPOINT_RATE_LIMIT erreicht.
    // Die Mischung liefert ~746 statt ~720 bei 30 Grad; die sin/cos-
    // Neuberechnung muss also gegriffen haben, und die Werte sind
    // unverklemmt (unter 1500), damit sich die Winkel unterscheiden.
    let rx45 = set_cam_angle(&fc, 45);
    let stats_d = drive_compare(
        &fc,
        &mut rust,
        &mut sh,
        &rates,
        &rx45,
        &ff,
        pid_dt,
        20,
        32,
        case,
        140,
        |packet, _rng, _prev| {
            let s = if packet % 2 == 0 { 1.0 } else { -1.0 };
            [0.2 * s, 0.1 * s, -0.2 * s, 0.5]
        },
    );
    assert!(
        stats_d.max_abs_raw > 600.0 && stats_d.max_abs_raw < 1500.0,
        "Phase D muss unverklemmte Mischwerte vergleichen ({case}), max={}",
        stats_d.max_abs_raw
    );
}

/// `feedforwardMaxRateLimit == 0`: C überspringt die Ratenbegrenzung ganz;
/// der Zweig ist im Bestandstest nie aktiv (dort steht 50).
#[test]
fn max_rate_limit_zero_matches_c() {
    let case = "max_rate_limit 0";
    let mut cfg = case_config(0, 1, 50, SERIALRX_SBUS, 0);
    cfg.get_at_mut::<PidProfiles>(0).feedforward_max_rate_limit = 0;
    let fc = Fc::new();
    fc.boot(&cfg);

    let rates: ControlRateProfiles = readback_pg(&fc, PG_CONTROL_RATE_PROFILES);
    let rx: RxConfig = readback_pg(&fc, PG_RX_CONFIG);
    let ff = ff_params(&fc);
    assert_eq!(ff.max_rate_limit, 0, "feedforwardMaxRateLimit in C");
    let pid_dt = fc.read::<u32>("targetPidLooptime") as f32 * 1e-6;

    let mut sh = Shared::new();
    sh.rx_receiving = true;
    let mut rust = RcProcessor::new(&rates, &rx, &ff, &mut sh);
    let stats = drive_compare(
        &fc,
        &mut rust,
        &mut sh,
        &rates,
        &rx,
        &ff,
        pid_dt,
        60,
        32,
        case,
        0,
        |_packet, rng, prev| random_cmd(rng, prev),
    );
    assert!(stats.saw_repeat, "Duplikate ({case})");
}
