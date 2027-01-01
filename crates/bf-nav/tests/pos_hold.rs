// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich von `updatePosHold` gegen `pos_hold_multirotor.c`: Einschalten,
//! Sensoren prüfen, Knüppel und Neu-Ankern nach einem Ausfall. Der Test treibt
//! auf beiden Seiten denselben simulierten Flug (`common::Flight`): C rechnet
//! `positionUpdate` und danach `updatePosHold`, Rust `Position::update` und
//! danach `PosHold::update`. Nach jedem Schritt müssen `autopilotAngle`,
//! `autopilotGetYawRate`, `autopilotYawControlActive`, `isAutopilotInControl`,
//! `posHoldFailure` und `posHoldReady` bitgleich sein.
//!
//! Zum Kurs gilt wie in `tests/ap_position.rs`: `libm::sinf`/`cosf` und die
//! C-libm (glibc, gegen die der Shim gelinkt ist) runden die Argumentreduktion
//! an rund 1 % der möglichen Kurswerte um 1 ulp verschieden. An diesen Kursen
//! ist ein bitweiser Vergleich in dieser Umgebung unmöglich, darum wandert der
//! Kurs nur über die bitweise sicheren Werte ([`safe_heading`]).
mod common;

use bf_config::gen_pg::{AutopilotConfig, PosHoldConfig, PositionConfig, RcControlsConfig};
use bf_flight::shared::{mode, Shared, PITCH, ROLL, YAW};
use bf_io::data::{arming_flag, sensors, state_flag};
use bf_nav::ap_altitude::task_interval_us;
use bf_nav::ap_position::PositionControl;
use bf_nav::ap_yaw::YawControl;
use bf_nav::estimator::{Consumer, Position};
use bf_nav::input::{EAST, NORTH};
use bf_nav::pos_hold::{PosHold, PosHoldInputs};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, assert_estimate, boot, c_estimate, pick, set_heading_valid, set_interval,
    shared_to_c, Flight,
};

/// Nennzeit des POSHOLD-Tasks: `TASK_PERIOD_HZ(POSHOLD_TASK_RATE_HZ)` mit 100 Hz
/// (`src/main/flight/autopilot_multirotor.c:106`, `src/main/scheduler/scheduler.h:27`).
const POSHOLD_NOMINAL_US: u32 = 10_000;

extern "C" {
    fn sinf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
}

/// Kurs in 0,1 Grad, an dem `libm::sinf`/`cosf` bitgleich zur C-libm sind; wie
/// in `tests/ap_position.rs` (dort steht die Begründung). Um höchstens 1 Grad
/// weitergeschaltet, terminiert spätestens bei Kurs 0.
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

/// C: `updatePosHold(timeUs_t)` (`src/main/flight/pos_hold_multirotor.h`).
fn c_update_pos_hold(fc: &Fc, now_us: u32) {
    // SAFETY: Signatur aus pos_hold_multirotor.h, `timeUs_t` ist `uint32_t`.
    unsafe { fc.func::<extern "C" fn(u32)>("updatePosHold")(now_us) };
}

/// C-Anfragen ohne Argument und mit `bool`-Rückgabe: `isAutopilotInControl`,
/// `posHoldFailure`, `posHoldReady` (pos_hold_multirotor.h) und
/// `autopilotYawControlActive` (autopilot_multirotor.h).
fn c_flag(fc: &Fc, name: &str) -> bool {
    // SAFETY: alle vier sind `bool f(void)` gemäß den Headern.
    unsafe { fc.func::<extern "C" fn() -> bool>(name)() }
}

/// C: `autopilotGetYawRate` (`src/main/flight/autopilot_multirotor.h`).
fn c_yaw_rate(fc: &Fc) -> f32 {
    // SAFETY: Signatur `float f(void)` aus autopilot_multirotor.h.
    unsafe { fc.func::<extern "C" fn() -> f32>("autopilotGetYawRate")() }
}

/// C: `pitchForwardOverride` (`src/main/flight/autopilot_multirotor.c:528`),
/// setzt `headingRecovery` über `autopilotHeadingRecovery` (`:522`), wie
/// `gps_rescue_multirotor.c:638` es beim Nase-vorn-Manöver tut.
fn c_pitch_forward(fc: &Fc, on: bool) {
    // SAFETY: Signatur `void pitchForwardOverride(bool)` aus autopilot_multirotor.h:46.
    unsafe { fc.func::<extern "C" fn(bool)>("pitchForwardOverride")(on) };
}

/// Alle sechs Vergleichswerte nach einem Schritt.
#[allow(clippy::too_many_arguments)]
fn compare(
    fc: &Fc,
    pos_hold: &PosHold,
    ctl: &PositionControl,
    yaw: &YawControl,
    sh: &Shared,
    inp: &PosHoldInputs,
    pos: &Position,
    what: &str,
) {
    let c_angle: [f32; 2] = fc.read("autopilotAngle");
    assert_bits(&c_angle, &ctl.angle(), &format!("{what}: autopilotAngle"));
    assert_bits(
        &[c_yaw_rate(fc)],
        &[yaw.rate()],
        &format!("{what}: autopilotGetYawRate"),
    );
    assert_eq!(
        c_flag(fc, "autopilotYawControlActive"),
        yaw.active(sh),
        "{what}: autopilotYawControlActive"
    );
    assert_eq!(
        c_flag(fc, "isAutopilotInControl"),
        pos_hold.in_control(),
        "{what}: isAutopilotInControl"
    );
    assert_eq!(
        c_flag(fc, "posHoldFailure"),
        pos_hold.failure(sh),
        "{what}: posHoldFailure"
    );
    assert_eq!(
        c_flag(fc, "posHoldReady"),
        pos_hold.ready(inp, pos),
        "{what}: posHoldReady"
    );
}

/// Ein Schritt für beide Seiten: erst C (`positionUpdate`, dann
/// `updatePosHold`), dann Rust (`Position::update`, dann `PosHold::update`),
/// danach der Vergleich. `sh` trägt die Lage aus `scene` plus die Knüppelwerte;
/// `heading_valid` und `measured_us` gelten für beide Seiten.
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    f: &Flight,
    pos: &mut Position,
    pos_hold: &mut PosHold,
    ctl: &mut PositionControl,
    yaw: &mut YawControl,
    sh: &Shared,
    pos_cfg: &PositionConfig,
    hold_cfg: &PosHoldConfig,
    ap_cfg: &AutopilotConfig,
    yaw_reversed: bool,
    heading_valid: bool,
    measured_us: i32,
    what: &str,
) {
    let inputs = f.scene.inputs();
    let flow_present = f.scene.has(sensors::OPTICALFLOW);

    // C: erst die Rohwerte, danach Knüppel und Flags — `shared_to_c` muss nach
    // `write_c` laufen, sonst überschreibt `bf_nav_apply` die Flags.
    f.scene.write_c(fc);
    shared_to_c(fc, sh);
    set_heading_valid(fc, heading_valid);
    set_interval(fc, measured_us);
    fc.call("positionUpdate");
    c_update_pos_hold(fc, f.scene.now_us);

    // Rust: dieselbe Folge mit denselben Eingaben.
    pos.update(&inputs, sh, pos_cfg, hold_cfg);
    let inp = PosHoldInputs {
        nav: inputs,
        sh,
        ap: ap_cfg,
        cfg: hold_cfg,
        interval_us: task_interval_us(measured_us, POSHOLD_NOMINAL_US),
        yaw_reversed,
        heading_valid,
        flow_present,
    };
    pos_hold.update(&inp, pos, ctl, yaw);

    compare(fc, pos_hold, ctl, yaw, sh, &inp, pos, what);
}

/// 100 Flüge zu 2000 Schritten: POS_HOLD und GPS_RESCUE ein und aus (auch
/// direkte Wechsel ineinander), Knüppel um das Totband (exakt darauf, knapp
/// darüber und darunter), Ausfall aller Sensoren für 3 s, Kurs gültig und
/// ungültig, `positionSource` 0 bis 2 je Flug, `failsafe_active`, scharf und
/// entschärft. Nach jedem Schritt müssen alle sechs Werte bitgleich sein.
/// Regler, Gierregler und Betriebsart laufen über die Flüge weiter; der
/// Schätzer startet je Flug frisch wie `positionInit` auf beiden Seiten.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1558);

    let pos_cfg = *cfg.get::<PositionConfig>();
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    // Nach `boot` stehen alle C-Statics auf 0 (frisch geladene Bibliothek) wie
    // die frischen Rust-Werte; `autopilotInit` hat den Gierregler abgestellt.
    let mut ctl = PositionControl::new(&ap_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable();
    let mut pos_hold = PosHold::new(cfg.get::<PosHoldConfig>());

    // Nachweise, dass die geforderten Fälle wirklich vorkamen
    // (spec/oracle-fc.md: Zähler je Zweig > 0).
    let mut count_engaged = 0u32;
    let mut count_failure = 0u32;
    let mut count_ready = 0u32;
    let mut count_not_ready = 0u32;
    let mut count_yaw_active = 0u32;
    let mut count_sticks = 0u32;
    let mut count_dropout = 0u32;
    let mut count_recover = 0u32;
    let mut count_heading_bad = 0u32;
    let mut count_failsafe = 0u32;
    let mut count_rescue_start = 0u32;
    let mut count_mode_switch = 0u32;

    let mut sh = Shared::new();

    for flight in 0..100u32 {
        // `positionSource` 0 bis 2 je Flug; C liest die Einstellung live aus
        // der Konfigurationsgruppe, Rust bekommt sie über die Eingaben.
        cfg.get_mut::<PosHoldConfig>().positionSource = (flight % 3) as u8;
        fc.set_config(&cfg);
        let hold_cfg = *cfg.get::<PosHoldConfig>();
        let deadband = f32::from(hold_cfg.deadband) * 0.01;

        let mut f = Flight::new(1_000_000u32.wrapping_add(flight.wrapping_mul(20_000_000)));
        // Frischer Schätzer auf beiden Seiten wie `positionInit`; die Lage
        // steht schon in C, damit `wasArmed` auf beiden Seiten gleich ist.
        f.scene.write_c(&fc);
        fc.call("positionInit");
        let mut pos = Position::new(&pos_cfg, false);

        let base_sensors = f.scene.raw.sensors;
        let base_state = f.scene.raw.state_flags;
        let mut dropout_until = 0u32;
        let mut was_in_dropout = false;
        let mut heading_valid = true;
        let mut armed = false;
        let mut prev_mode = 0u16;

        for step in 0..2000u32 {
            let what = format!("Flug {flight}, Schritt {step}");
            f.step(&mut rng);

            // Scharfschalten früh im Flug, gelegentlich wieder entschärfen.
            if !armed && pick(&mut rng, 0, 30) == 0 {
                armed = true;
            } else if armed && pick(&mut rng, 0, 400) == 0 {
                armed = false;
            }
            f.scene.raw.arming_flags = if armed { arming_flag::ARMED } else { 0 };

            // Betriebsart: keine, POS_HOLD, GPS_RESCUE oder beide, mit
            // direkten Wechseln ineinander.
            if pick(&mut rng, 0, 24) == 0 {
                let new_mode = match pick(&mut rng, 0, 3) {
                    0 => 0,
                    1 => mode::POS_HOLD,
                    2 => mode::GPS_RESCUE,
                    _ => mode::POS_HOLD | mode::GPS_RESCUE,
                };
                if (prev_mode == mode::POS_HOLD && new_mode == mode::GPS_RESCUE)
                    || (prev_mode == mode::GPS_RESCUE && new_mode == mode::POS_HOLD)
                {
                    count_mode_switch += 1;
                }
                if new_mode & mode::GPS_RESCUE != 0 && prev_mode & mode::GPS_RESCUE == 0 {
                    count_rescue_start += 1;
                }
                prev_mode = new_mode;
                f.scene.raw.flight_mode = new_mode;
            }

            // Ausfall aller Sensoren für 3 s (300 Schritte zu 10 ms); die
            // XY-Messungen laufen nach 2 s in die Stale-Grenze
            // (`MEASUREMENT_TIMEOUT_US`), darum wird `valid_xy` darin falsch.
            if pick(&mut rng, 0, 600) == 0 {
                dropout_until = step + 300;
            }
            let in_dropout = step < dropout_until;
            if in_dropout {
                count_dropout += 1;
                f.scene.raw.sensors = base_sensors
                    & !(sensors::GPS | sensors::BARO | sensors::RANGEFINDER | sensors::OPTICALFLOW);
                f.scene.raw.state_flags = base_state & !state_flag::GPS_FIX;
            } else if was_in_dropout {
                count_recover += 1;
            }
            was_in_dropout = in_dropout;

            // Kurs gelegentlich ungültig.
            if pick(&mut rng, 0, 40) == 0 {
                heading_valid = !heading_valid;
            }
            if !heading_valid {
                count_heading_bad += 1;
            }

            // Kurs wandert über bitweise sichere Werte (siehe Dateikopf).
            let yaw_ddeg = safe_heading(
                (i32::from(f.scene.raw.attitude[YAW]) + pick(&mut rng, -400, 400)).rem_euclid(3600)
                    as i16,
            );
            f.scene.set_attitude(0, 0, yaw_ddeg);

            // Flags aus `raw` in `sh` übernehmen, dann die Werte, die nur in
            // `sh` leben: Knüppel um das Totband, Sollwerte, Raten, Failsafe.
            f.scene.write_shared(&mut sh);
            let deflection = |rng: &mut Rng| match pick(rng, 0, 5) {
                0 => deadband,
                1 => deadband + 0.001,
                2 => (deadband - 0.001).max(0.0),
                _ => rng.f32_range(0.0, 0.6),
            };
            sh.rc_deflection_abs[ROLL] = deflection(&mut rng);
            sh.rc_deflection_abs[PITCH] = deflection(&mut rng);
            if sh.rc_deflection_abs[ROLL] > deadband || sh.rc_deflection_abs[PITCH] > deadband {
                count_sticks += 1;
            }
            sh.setpoint = [
                rng.f32_range(-500.0, 500.0),
                rng.f32_range(-500.0, 500.0),
                rng.f32_range(-500.0, 500.0),
            ];
            sh.rc_command = [0.0, 0.0, rng.f32_range(-500.0, 500.0), 0.0];
            // ungleich 0, denn `sticksSetTargetVelocity` dividiert durch sie
            sh.max_rc_rate = [
                rng.f32_range(100.0, 1000.0),
                rng.f32_range(100.0, 1000.0),
                500.0,
            ];
            if pick(&mut rng, 0, 100) == 0 {
                sh.failsafe_active = !sh.failsafe_active;
            }
            if sh.failsafe_active {
                count_failsafe += 1;
            }

            let measured_us = pick(&mut rng, 8_000, 12_000);
            run_step(
                &fc,
                &f,
                &mut pos,
                &mut pos_hold,
                &mut ctl,
                &mut yaw,
                &sh,
                &pos_cfg,
                &hold_cfg,
                &ap_cfg,
                yaw_reversed,
                heading_valid,
                measured_us,
                &what,
            );

            if c_flag(&fc, "isAutopilotInControl") {
                count_engaged += 1;
            }
            if c_flag(&fc, "posHoldFailure") {
                count_failure += 1;
            }
            if c_flag(&fc, "posHoldReady") {
                count_ready += 1;
            } else {
                count_not_ready += 1;
            }
            if c_flag(&fc, "autopilotYawControlActive") {
                count_yaw_active += 1;
            }
        }
    }

    assert!(count_engaged > 0, "isAutopilotInControl nie true");
    assert!(count_failure > 0, "posHoldFailure nie true");
    assert!(count_ready > 0, "posHoldReady nie true");
    assert!(count_not_ready > 0, "posHoldReady nie false");
    assert!(count_yaw_active > 0, "Gierregler nie aktiv");
    assert!(count_sticks > 0, "Knüppel nie über dem Totband");
    assert!(count_dropout > 0, "Sensorausfall nie aktiv");
    assert!(count_recover > 0, "Sensoren nie zurückgekehrt");
    assert!(count_heading_bad > 0, "Kurs nie ungültig");
    assert!(count_failsafe > 0, "Failsafe nie aktiv");
    assert!(count_rescue_start > 0, "GPS Rescue nie frisch gestartet");
    assert!(
        count_mode_switch > 0,
        "kein direkter Wechsel POS_HOLD <-> GPS_RESCUE"
    );
}

/// `due` gegen C `posHoldUpdateCheck`: das genommene Update schlägt jeden
/// fallback, sonst entscheidet die Grenze bei 20 000 µs
/// (`POSHOLD_FALLBACK_PERIOD_US` = 2 Taskperioden zu 100 Hz) — 19 999 µs
/// reichen nicht, 20 000 µs gerade. Der C-Aufruf nimmt dabei dasselbe
/// Update-Bit wie `Position::take_update(Consumer::PosHold)` auf der
/// Rust-Seite, darum stehen beide Abfragen hier Seite an Seite.
#[test]
fn due_matches_c() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let mut rng = Rng::new(1558);

    // Die Grenzwerte selbst, ohne C.
    assert!(
        !PosHold::due(false, 19_999),
        "19 999 µs müssen zu früh sein"
    );
    assert!(PosHold::due(false, 20_000), "20 000 µs müssen reichen");
    assert!(PosHold::due(true, 0), "ein Update schlägt jeden Fallback");

    let mut f = Flight::new(1_000_000);
    f.scene.write_c(&fc);
    fc.call("positionInit");
    let mut pos = Position::new(&pos_cfg, false);

    for step in 0..60u32 {
        let what = format!("due, Schritt {step}");
        f.step(&mut rng);
        f.scene.write_c(&fc);
        fc.call("positionUpdate");
        let inputs = f.scene.inputs();
        let sh = f.scene.shared();
        pos.update(&inputs, &sh, &pos_cfg, &hold_cfg);

        // Vier Abfragen hintereinander: die erste nimmt das publizierte
        // Update (beide Seiten), die folgenden laufen in den Fallback.
        for delta in [0, 19_999, 20_000, 25_000] {
            // SAFETY: Signatur aus pos_hold_multirotor.h:
            // `bool posHoldUpdateCheck(timeUs_t, timeDelta_t)` mit
            // `timeUs_t = uint32_t`, `timeDelta_t = int32_t`.
            let c_due = unsafe {
                fc.func::<extern "C" fn(u32, i32) -> bool>("posHoldUpdateCheck")(
                    f.scene.now_us,
                    delta,
                )
            };
            let updated = pos.take_update(Consumer::PosHold);
            let r_due = PosHold::due(updated, delta);
            assert_eq!(
                c_due, r_due,
                "{what}: delta {delta}: C {c_due}, Rust {r_due} (Update {updated})"
            );
        }
    }
}

/// Knüppel neutral: innerhalb des Totbands, Sollwerte 0, Raten ungleich 0
/// (sonst dividiert `sticksSetTargetVelocity` durch 0), kein Failsafe.
fn neutral_sticks(sh: &mut Shared) {
    sh.rc_deflection_abs = [0.0; 3];
    sh.setpoint = [0.0; 3];
    sh.rc_command = [0.0; 4];
    sh.max_rc_rate = [500.0, 500.0, 500.0];
    sh.failsafe_active = false;
}

/// `steps` Schritte mit [`run_step`]; liefert die Anzahlen der C-seitigen
/// `posHoldReady`-, `isAutopilotInControl`- und `posHoldFailure`-True-Werte
/// als Nachweis, dass die geforderten Fälle wirklich vorkamen.
#[allow(clippy::too_many_arguments)]
fn fly_steps(
    fc: &Fc,
    f: &mut Flight,
    rng: &mut Rng,
    pos: &mut Position,
    pos_hold: &mut PosHold,
    ctl: &mut PositionControl,
    yaw: &mut YawControl,
    sh: &mut Shared,
    pos_cfg: &PositionConfig,
    hold_cfg: &PosHoldConfig,
    ap_cfg: &AutopilotConfig,
    yaw_reversed: bool,
    heading_valid: bool,
    steps: u32,
    tag: &str,
) -> (u32, u32, u32) {
    let mut ready = 0;
    let mut in_control = 0;
    let mut failure = 0;
    for step in 0..steps {
        let what = format!("{tag}, Schritt {step}");
        f.step(rng);
        f.scene.write_shared(sh);
        neutral_sticks(sh);
        run_step(
            fc,
            f,
            pos,
            pos_hold,
            ctl,
            yaw,
            sh,
            pos_cfg,
            hold_cfg,
            ap_cfg,
            yaw_reversed,
            heading_valid,
            10_000,
            &what,
        );
        if c_flag(fc, "posHoldReady") {
            ready += 1;
        }
        if c_flag(fc, "isAutopilotInControl") {
            in_control += 1;
        }
        if c_flag(fc, "posHoldFailure") {
            failure += 1;
        }
    }
    (ready, in_control, failure)
}

/// Nur der Schätzer, ohne `updatePosHold`: C `positionUpdate`, Rust
/// [`Position::update`], danach Schätzungsvergleich. Bewusst ohne Pos-Hold-
/// Aufruf, damit dessen Zustand (die C-Statics und [`PosHold`]) frisch
/// bleibt.
fn estimator_step(
    fc: &Fc,
    f: &Flight,
    pos: &mut Position,
    sh: &Shared,
    pos_cfg: &PositionConfig,
    hold_cfg: &PosHoldConfig,
    what: &str,
) {
    f.scene.write_c(fc);
    shared_to_c(fc, sh);
    set_heading_valid(fc, true);
    set_interval(fc, 10_000);
    fc.call("positionUpdate");
    let inputs = f.scene.inputs();
    pos.update(&inputs, sh, pos_cfg, hold_cfg);
    assert_estimate(&c_estimate(fc), pos.estimate(), what);
}

/// Kurs erforderlich, aber ungültig: `sensorsOk` muss falsch liefern — für
/// `posHoldReady` (dort mit `allowHeadingRecovery = false`) und für den
/// laufenden Halt. Der optische Fluss fehlt absichtlich in der Sensorliste,
/// denn nur dann verlangt `positionEstimatorIsHeadingRequired` bei gültigem
/// XY und GPS-Fix einen Kurs (position_estimator.c:1459: mit gesundem Fluss
/// ist der Kurs optional). Im Zufallsflug über `matches_c_over_flights` ist
/// der Kurszweig unerreichbar — dort ist der Fluss immer dann da, wenn XY
/// gültig ist, und fehlt nur zusammen mit dem GPS-Fix.
///
/// Phasen: Kurs gültig (Bereitschaft und Halt müssen anlaufen), Kurs ungültig
/// (beides muss in jedem Schritt blockieren), Kurs wieder gültig (Neu-Ankern
/// und Weiterregeln).
#[test]
fn heading_required_blocks_ready_and_hold() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    // Quellwahl 0 (GPS und Fluss erlaubt): ohne Fluss bleibt nur GPS, und
    // dann ist der Kurs erforderlich (positionSource != OPTICALFLOW_ONLY).
    cfg.get_mut::<PosHoldConfig>().positionSource = 0;
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    // Scharf, GPS-Fix, POS_HOLD an, optischer Fluss abgemeldet.
    let mut f = Flight::new(1_000_000);
    f.scene.raw.sensors &= !sensors::OPTICALFLOW;
    f.scene.raw.arming_flags = arming_flag::ARMED;
    f.scene.raw.flight_mode = mode::POS_HOLD;
    f.scene.write_c(&fc);
    fc.call("positionInit");

    let mut pos = Position::new(&pos_cfg, true);
    let mut ctl = PositionControl::new(&ap_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable();
    let mut pos_hold = PosHold::new(&hold_cfg);
    let mut sh = Shared::new();
    let mut rng = Rng::new(1558);

    let (ready, in_control, _) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        true,
        150,
        "Kurs gültig",
    );
    assert!(ready > 0, "posHoldReady nie true: XY-Schätzung nie gültig");
    assert!(
        in_control > 0,
        "isAutopilotInControl nie true: Halt nie aktiv"
    );

    let (ready, in_control, failure) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        false,
        60,
        "Kurs ungültig",
    );
    assert_eq!(ready, 0, "posHoldReady trotz ungültigem Kurs true");
    assert_eq!(
        in_control, 0,
        "isAutopilotInControl trotz ungültigem Kurs true"
    );
    assert_eq!(failure, 60, "posHoldFailure nicht in jedem Schritt true");
    // Nachweis, dass die Blockade am Kurs liegt und nicht an XY: XY ist auf
    // beiden Seiten gültig, der Kurs wird verlangt (Fluss fehlt, GPS-Fix da).
    assert!(
        c_estimate(&fc).valid_xy,
        "C: XY ungültig, Kurszweig unerreicht"
    );
    assert!(
        pos.estimate().valid_xy,
        "Rust: XY ungültig, Kurszweig unerreicht"
    );

    let (_, in_control, _) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        true,
        60,
        "Kurs erholt",
    );
    assert!(
        in_control > 0,
        "Halt nach der Kurs-Erholung nicht wieder aktiv"
    );
}

/// Pitch-forward aktiv bei ungültigem Kurs: `sensorsOk` bekommt
/// `allowHeadingRecovery = isHeadingRecoveryActive()` (gesetzte über
/// `pitchForwardOverride`, gps_rescue_multirotor.c:638) und muss trotz
/// ungültigem Kurs true liefern, solange XY gültig ist; `posHoldReady` bleibt
/// mit `allowHeadingRecovery = false` blockiert. Der Zufallsflug über
/// `matches_c_over_flights` erreicht diesen Zweig nie, denn dort läuft keine
/// Rettung und `headingRecovery` bleibt auf beiden Seiten false.
///
/// Phasen: Kurs gültig (Halt läuft), Pitch-forward an und Kurs ungültig (Halt
/// regt mit 35 Grad Nick weiter, Bereitschaft bleibt blockiert), Pitch-forward
/// aus bei weiter ungültigem Kurs (Sensoren blockieren wieder), Kurs wieder
/// gültig (Neu-Ankern und Weiterregeln).
#[test]
fn pitch_forward_allows_hold_with_invalid_heading() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    // Wie in `heading_required_blocks_ready_and_hold`: ohne optischen Fluss
    // verlangt `positionEstimatorIsHeadingRequired` bei GPS-Fix einen Kurs.
    cfg.get_mut::<PosHoldConfig>().positionSource = 0;
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    let mut f = Flight::new(1_000_000);
    f.scene.raw.sensors &= !sensors::OPTICALFLOW;
    f.scene.raw.arming_flags = arming_flag::ARMED;
    f.scene.raw.flight_mode = mode::POS_HOLD;
    f.scene.write_c(&fc);
    fc.call("positionInit");

    let mut pos = Position::new(&pos_cfg, true);
    let mut ctl = PositionControl::new(&ap_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable();
    let mut pos_hold = PosHold::new(&hold_cfg);
    let mut sh = Shared::new();
    let mut rng = Rng::new(1558);

    let (ready, in_control, _) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        true,
        150,
        "Kurs gültig",
    );
    assert!(ready > 0, "posHoldReady nie true: XY-Schätzung nie gültig");
    assert!(
        in_control > 0,
        "isAutopilotInControl nie true: Halt nie aktiv"
    );

    // Pitch-forward an auf beiden Seiten, Kurs ungültig: `sensorsOk(true)`
    // muss den Halt weiterlaufen lassen, `posHoldReady` (dort false) nicht.
    c_pitch_forward(&fc, true);
    ctl.set_pitch_forward(true);
    let (ready, in_control, failure) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        false,
        60,
        "Pitch-forward, Kurs ungültig",
    );
    assert_eq!(ready, 0, "posHoldReady trotz ungültigem Kurs true");
    assert!(
        in_control > 0,
        "Halt trotz ungültigem Kurs nicht aktiv: sensorsOk mit allowHeadingRecovery falsch"
    );
    assert_eq!(failure, 0, "posHoldFailure während Pitch-forward true");

    // Pitch-forward aus, Kurs weiter ungültig: die Sensoren blockieren wieder,
    // `isControlOk` behält dabei seinen Wert wie in C.
    c_pitch_forward(&fc, false);
    ctl.set_pitch_forward(false);
    let (ready, in_control, failure) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        false,
        30,
        "Pitch-forward aus, Kurs ungültig",
    );
    assert_eq!(ready, 0, "posHoldReady trotz ungültigem Kurs true");
    assert_eq!(in_control, 0, "Halt trotz ungültigem Kurs aktiv");
    assert_eq!(failure, 30, "posHoldFailure nicht in jedem Schritt true");

    // Kurs wieder gültig: Neu-Ankern und Weiterregeln.
    let (_, in_control, _) = fly_steps(
        &fc,
        &mut f,
        &mut rng,
        &mut pos,
        &mut pos_hold,
        &mut ctl,
        &mut yaw,
        &mut sh,
        &pos_cfg,
        &hold_cfg,
        &ap_cfg,
        yaw_reversed,
        true,
        60,
        "Kurs erholt",
    );
    assert!(
        in_control > 0,
        "Halt nach der Kurs-Erholung nicht wieder aktiv"
    );
}

/// Das erste Einschalten muss über `resetPositionControl` die XY-Schätzung
/// löschen: `positionEstimatorEnableXY(true)` nullt beim Übergang aus→an die
/// Ost/Nord-Felder von `estimate` (position_estimator.c:594). Der Zufallsflug
/// wäscht den Anfangszustand weg, weil sein erster Schritt selten mit
/// eingeschaltetem Modus startet und der Enable-Zweig dann ohnehin läuft.
///
/// Hier läuft der Schätzer erst allein (scharf, kein Modus, Kopter bewegt
/// sich → Filterwerte ungleich 0, XY gültig), dann wird entschärft (XY aus,
/// Filterwerte bleiben stehen) und POS_HOLD eingeschaltet — der erste
/// `updatePosHold`-Aufruf überhaupt. C nullt dabei Ost/Nord der Schätzung.
/// Die sechs Reglerwerte sind in diesem Zustand auf beiden Seiten gleich
/// (Sensoren schlecht → waagrecht, Flags maskiert), der sichtbare
/// Unterschied ist die Schätzung selbst; darum vergleicht dieser Test sie
/// nach jedem Schritt.
#[test]
fn first_engage_zeroes_xy_estimate() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<PosHoldConfig>().positionSource = 0;
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;

    let mut f = Flight::new(1_000_000);
    f.scene.raw.sensors &= !sensors::OPTICALFLOW;
    f.scene.raw.arming_flags = arming_flag::ARMED;
    f.scene.raw.flight_mode = 0;
    f.scene.write_c(&fc);
    fc.call("positionInit");

    let mut pos = Position::new(&pos_cfg, true);
    let mut ctl = PositionControl::new(&ap_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable();
    let mut pos_hold = PosHold::new(&hold_cfg);
    let mut sh = Shared::new();
    let mut rng = Rng::new(1558);

    f.target_velocity = [300.0, 0.0, 0.0];
    for step in 0..120 {
        let what = format!("Schätzer allein, Schritt {step}");
        f.step(&mut rng);
        f.scene.write_shared(&mut sh);
        neutral_sticks(&mut sh);
        estimator_step(&fc, &f, &mut pos, &sh, &pos_cfg, &hold_cfg, &what);
    }
    assert!(pos.estimate().valid_xy, "XY nie gültig geworden");
    assert!(
        pos.estimate().position[EAST].abs() > 50.0,
        "Kopter zu wenig bewegt, Filterwerte wären 0"
    );

    // Entschärfen: Der Schätzer schaltet XY ab (kein Bedarf mehr), die
    // Filterwerte bleiben stehen und die Schätzung behält sie.
    f.scene.raw.arming_flags = 0;
    f.target_velocity = [0.0, 0.0, 0.0];
    for step in 0..5 {
        let what = format!("entschärft, Schritt {step}");
        f.step(&mut rng);
        f.scene.write_shared(&mut sh);
        neutral_sticks(&mut sh);
        estimator_step(&fc, &f, &mut pos, &sh, &pos_cfg, &hold_cfg, &what);
    }
    assert!(!pos.estimate().valid_xy, "XY muss entschärft ungültig sein");
    assert!(
        pos.estimate().position[EAST].abs() > 50.0,
        "Filterwerte müssen nach dem Abschalten stehen bleiben"
    );

    // POS_HOLD an (weiterhin entschärft): der erste updatePosHold-Aufruf.
    f.scene.raw.flight_mode = mode::POS_HOLD;
    for step in 0..10 {
        let what = format!("erstes Einschalten, Schritt {step}");
        f.step(&mut rng);
        f.scene.write_shared(&mut sh);
        neutral_sticks(&mut sh);
        run_step(
            &fc,
            &f,
            &mut pos,
            &mut pos_hold,
            &mut ctl,
            &mut yaw,
            &sh,
            &pos_cfg,
            &hold_cfg,
            &ap_cfg,
            yaw_reversed,
            true,
            10_000,
            &what,
        );
        assert_estimate(&c_estimate(&fc), pos.estimate(), &what);
    }
    // Nachweis, dass das Nullsetzen wirklich stattfand und die Werte nicht
    // schon vorher 0 waren (sonst wäre der Test gegen einen übersprungenen
    // Enable-Zweig blind).
    assert_eq!(
        c_estimate(&fc).position[EAST].to_bits(),
        0.0f32.to_bits(),
        "C: Ost-Position nicht genullt"
    );
    assert_eq!(
        pos.estimate().position[EAST].to_bits(),
        0.0f32.to_bits(),
        "Rust: Ost-Position nicht genullt"
    );
    assert_eq!(
        pos.estimate().velocity[NORTH].to_bits(),
        0.0f32.to_bits(),
        "Rust: Nord-Geschwindigkeit nicht genullt"
    );
}
