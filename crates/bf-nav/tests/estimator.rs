// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des gesamten Schätzers gegen C: Höhe und Ebene zusammen
//! (`positionEstimatorUpdate`) mit der Höhenaufbereitung aus `position.c`
//! (`positionUpdate`). Nach jedem Schritt müssen Schätzung, geglättete Höhe,
//! Steigrate, Anzeige, Vario und Verfügbarkeit bitgleich sein.
mod common;

use bf_config::gen_pg::{PosHoldConfig, PositionConfig};
use bf_io::data::{arming_flag, flight_mode, sensors, state_flag};
use bf_nav::estimator::{Consumer, Position};
use bf_nav::input::UP;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_estimate, boot, c_estimate, pick, Flight, Scene};

/// Alles, was `positionUpdate` in C sichtbar macht, gegen Rust prüfen:
/// die Schätzung, die geglättete Höhe und Steigrate, Anzeige und Vario aus
/// `position.c`, die Verfügbarkeit und die Reglerwerte (in Rust die UP-Achse
/// der Schätzung).
fn compare(fc: &Fc, pos: &Position, what: &str) {
    let c_est = c_estimate(fc);
    assert_estimate(&c_est, pos.estimate(), what);

    // SAFETY: Signaturen aus `src/main/flight/position.h`.
    unsafe {
        let c_alt = fc.func::<extern "C" fn() -> f32>("getAltitudeCm")();
        assert_eq!(
            c_alt.to_bits(),
            pos.altitude_cm().to_bits(),
            "{what}: getAltitudeCm: C {c_alt}, Rust {}",
            pos.altitude_cm()
        );
        let c_rate = fc.func::<extern "C" fn() -> f32>("getAltitudeDerivative")();
        assert_eq!(
            c_rate.to_bits(),
            pos.altitude_rate().to_bits(),
            "{what}: getAltitudeDerivative: C {c_rate}, Rust {}",
            pos.altitude_rate()
        );
        let c_display = fc.func::<extern "C" fn() -> i32>("getEstimatedAltitudeCm")();
        assert_eq!(
            c_display,
            pos.display_altitude_cm(),
            "{what}: getEstimatedAltitudeCm"
        );
        let c_vario = fc.func::<extern "C" fn() -> i16>("getEstimatedVario")();
        assert_eq!(c_vario, pos.vario(), "{what}: getEstimatedVario");
        let c_avail = fc.func::<extern "C" fn() -> bool>("isAltitudeAvailable")();
        assert_eq!(
            c_avail,
            pos.estimate().valid_z,
            "{what}: isAltitudeAvailable"
        );

        // Die Reglerwerte aus position.c sind in Rust die UP-Achse der Schätzung.
        let est = pos.estimate();
        for (name, rust) in [
            ("getAltitudeCmControl", est.position[UP]),
            ("getAltitudeDerivativeControl", est.velocity[UP]),
            ("getAltitudeAccelerationControl", est.acceleration[UP]),
        ] {
            let c = fc.func::<extern "C" fn() -> f32>(name)();
            assert_eq!(
                c.to_bits(),
                rust.to_bits(),
                "{what}: {name}: C {c}, Rust {rust}"
            );
        }
    }
}

/// Ein Schritt für beide Seiten: Simulation weiter, `edit` darf die Lage noch
/// ändern, dann C `positionUpdate` und Rust `Position::update`, danach Vergleich.
/// Den Wechsel des Scharfschalters Behandlung übernimmt `positionUpdate` auf
/// beiden Seiten selbst (Reset vor dem Durchlauf).
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    f: &mut Flight,
    rng: &mut Rng,
    pos: &mut Position,
    pos_cfg: &PositionConfig,
    hold_cfg: &PosHoldConfig,
    what: &str,
    edit: impl FnOnce(&mut Scene),
) {
    f.step(rng);
    edit(&mut f.scene);
    f.scene.sync();

    f.scene.write_c(fc);
    fc.call("positionUpdate");

    let inputs = f.scene.inputs();
    let sh = f.scene.shared();
    pos.update(&inputs, &sh, pos_cfg, hold_cfg);
    compare(fc, pos, what);
}

/// C-Wert des Abnehmers, fest aus `position_estimator.h` verdrahtet
/// (`POS_EST_CONSUMER_ALTHOLD = 0`, `POS_EST_CONSUMER_POSHOLD = 1`) und nicht
/// aus dem Rust-Enum abgeleitet: Ein falscher Discriminant auf der Rust-Seite
/// darf die C-Abfrage nicht mitverfälschen, sonst vergleichen beide Seiten
/// denselben falschen Wert miteinander.
fn c_consumer(consumer: Consumer) -> u8 {
    match consumer {
        Consumer::AltHold => 0,
        Consumer::PosHold => 1,
    }
}

/// C: `positionEstimatorTakeUpdate` (`position_estimator.c:1409`)
fn c_take_update(fc: &Fc, consumer: Consumer) -> bool {
    // SAFETY: Signatur aus position_estimator.h:
    // `bool positionEstimatorTakeUpdate(positionEstimatorConsumer_e)`;
    // das Enum ist mit `-fshort-enums` ein Byte.
    unsafe {
        fc.func::<extern "C" fn(u8) -> bool>("positionEstimatorTakeUpdate")(c_consumer(consumer))
    }
}

/// `take_update` für beide Abnehmer in zufälliger Folge gegen C prüfen, zwei
/// Runden: Nach dem Nehmen muss der zweite Zugriff false liefern, bis der
/// nächste Durchlauf wieder publiziert.
fn take_update_round(fc: &Fc, pos: &mut Position, rng: &mut Rng, what: &str) {
    let order = if pick(rng, 0, 1) == 0 {
        [Consumer::AltHold, Consumer::PosHold]
    } else {
        [Consumer::PosHold, Consumer::AltHold]
    };
    for round in 0..2 {
        for consumer in order {
            let c_take = c_take_update(fc, consumer);
            let r_take = pos.take_update(consumer);
            assert_eq!(
                c_take, r_take,
                "{what}: take_update {consumer:?} (Runde {round})"
            );
        }
    }
}

/// Frisch gestartet, vor dem ersten Durchlauf: Nach `positionInit` ist in C
/// alles genullt — die Schätzung (`positionEstimatorInit`,
/// `position_estimator.c:509`), die geglättete Höhe und die Reglerwerte
/// (`positionResetAltitudeState`, `position.c:70`), die Update-Maske
/// (`position_estimator.c:526`) und `estimatedVario` (statisch mit 0
/// initialisiert, `positionInit` fasst es nicht an, `position.c:67`). Rust muss
/// im selben Zustand sein: Kein Abnehmer darf ein Update bekommen, das kein
/// Durchlauf publiziert hat, und Anzeige und Vario dürfen keine Werte aus der
/// Initialisierung erfinden. Bisher wurde erst nach dem ersten Durchlauf
/// verglichen, darum fielen falsche Anfangswerte nicht auf.
#[test]
fn init_state_matches_c() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let mut pos = Position::new(&pos_cfg, false);

    let what = "nach positionInit, vor dem ersten Durchlauf";
    compare(&fc, &pos, what);

    // Kein Durchlauf hat publiziert: Jeder Abnehmer muss false bekommen,
    // zweimal je Abnehmer, damit auch das Löschen eines gesetzten Bits
    // geprüft ist.
    for consumer in [Consumer::AltHold, Consumer::PosHold] {
        for round in 0..2 {
            let c_take = c_take_update(&fc, consumer);
            let r_take = pos.take_update(consumer);
            assert_eq!(
                c_take, r_take,
                "{what}: take_update {consumer:?} (Runde {round})"
            );
            assert!(!r_take, "{what}: take_update {consumer:?} ohne Durchlauf");
        }
    }
}

/// `take_update` über mehrere Durchläufe gegen C: Nach jedem Durchlauf
/// publiziert C genau die Bits beider Abnehmer
/// (`pendingUpdateMask = (1 << POS_EST_CONSUMER_COUNT) - 1`,
/// `position_estimator.c:1406`), jeder Abnehmer bekommt sein Update genau
/// einmal, und das Nehmen des einen lässt das Bit des anderen stehen. Die
/// C-Abfrage benutzt die fest verdrahteten Enum-Werte aus
/// `position_estimator.h`, die Maske wird zusätzlich direkt aus dem C-Static
/// gelesen.
#[test]
fn take_update_matches_c() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let mut rng = Rng::new(1550);

    let mut f = Flight::new(2_000_000);
    f.scene.write_c(&fc);
    fc.call("positionInit");
    let mut pos = Position::new(&pos_cfg, false);

    for step in 0..60u32 {
        let what = format!("take_update, Schritt {step}");
        if pick(&mut rng, 0, 9) == 0 {
            f.scene.raw.arming_flags ^= arming_flag::ARMED;
        }
        run_step(
            &fc,
            &mut f,
            &mut rng,
            &mut pos,
            &pos_cfg,
            &hold_cfg,
            &what,
            |_| {},
        );

        // C-Maske direkt aus dem Static: nach dem Durchlauf genau die beiden
        // Abnehmer-Bits, egal was vorher genommen wurde.
        assert_eq!(
            fc.read::<u8>("position_estimator.c:pendingUpdateMask"),
            0b11,
            "{what}: C-Maske nach dem Durchlauf"
        );

        let order = if step % 2 == 0 {
            [Consumer::AltHold, Consumer::PosHold]
        } else {
            [Consumer::PosHold, Consumer::AltHold]
        };
        // Erste Runde: beide bekommen ihr Update, in beiderlei Reihenfolge.
        for consumer in order {
            assert!(c_take_update(&fc, consumer), "{what}: C {consumer:?}");
            assert!(pos.take_update(consumer), "{what}: Rust {consumer:?}");
        }
        assert_eq!(
            fc.read::<u8>("position_estimator.c:pendingUpdateMask"),
            0,
            "{what}: C-Maske nach beiden Abnehmern"
        );
        // Zweite Runde: nichts mehr, bis der nächste Durchlauf publiziert.
        for consumer in order {
            assert!(
                !c_take_update(&fc, consumer),
                "{what}: C {consumer:?} zweites Mal"
            );
            assert!(
                !pos.take_update(consumer),
                "{what}: Rust {consumer:?} zweites Mal"
            );
        }
    }
}

/// 40 Flüge zu 3000 Schritten mit zufälliger Zielgeschwindigkeit, Scharfschalten
/// und Entschärfen, Ausfällen von GPS, Barometer, Abstandssensor und optischem
/// Fluss für 0,1 bis 5 s, umgeschalteten Betriebsarten, allen Werten von
/// `altitude_source` (0 bis 4) und `positionSource` (0 bis 2) sowie
/// `altitude_lpf` und `altitude_d_lpf` je 10, 300 und 1000. Nach jedem Schritt
/// bitgleich mit C, dazu `take_update` in zufälliger Folge und direkte
/// `enable_xy`-Aufrufe wie der Beginn von Positionshalten.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1548);

    const LPF: [u16; 3] = [10, 300, 1000];

    // Nachweise, dass die geforderten Fälle wirklich vorkamen.
    let mut arm_changes = 0u32;
    let mut take_rounds = 0u32;
    let mut direct_enables = 0u32;

    for flight in 0..40u32 {
        {
            let pos = cfg.get_mut::<PositionConfig>();
            pos.altitude_source = (flight % 5) as u8;
            pos.altitude_lpf = LPF[(flight % 3) as usize];
            pos.altitude_d_lpf = LPF[((flight / 3) % 3) as usize];
            cfg.get_mut::<PosHoldConfig>().positionSource = ((flight / 5) % 3) as u8;
        }
        let pos_cfg = *cfg.get::<PositionConfig>();
        let hold_cfg = *cfg.get::<PosHoldConfig>();
        fc.set_config(&cfg);

        let mut f = Flight::new(1_000_000u32.wrapping_add(flight.wrapping_mul(10_000_000)));
        f.target_velocity[0] = rng.f32_range(-800.0, 800.0);
        f.target_velocity[1] = rng.f32_range(-800.0, 800.0);
        f.target_velocity[2] = rng.f32_range(-300.0, 800.0);

        // Frischer Start wie `positionInit`: erst die Lage nach C, damit
        // `wasArmed` auf beiden Seiten vom selben Scharfschalter steht.
        f.scene.write_c(&fc);
        fc.call("positionInit");
        let mut pos = Position::new(&pos_cfg, false);

        let base_sensors = f.scene.raw.sensors;
        let base_state = f.scene.raw.state_flags;
        // Ausfälle: Endzeitpunkt je Sensor, 0 = keiner; gps_kind: 0 Sensor weg,
        // 1 Fix weg, 2 beides.
        let mut gps_until = 0u32;
        let mut gps_kind = 0i32;
        let mut baro_until = 0u32;
        let mut range_until = 0u32;
        let mut flow_until = 0u32;

        for step in 0..3000u32 {
            let what = format!("Flug {flight}, Schritt {step}");

            if pick(&mut rng, 0, 299) == 0 {
                f.scene.raw.arming_flags ^= arming_flag::ARMED;
                arm_changes += 1;
            }
            if pick(&mut rng, 0, 249) == 0 {
                let until = f
                    .scene
                    .now_us
                    .wrapping_add(pick(&mut rng, 100, 5000) as u32 * 1000);
                match pick(&mut rng, 0, 3) {
                    0 => {
                        gps_until = until;
                        gps_kind = pick(&mut rng, 0, 2);
                    }
                    1 => baro_until = until,
                    2 => range_until = until,
                    _ => flow_until = until,
                }
            }
            // Betriebsarten umschalten (Zweige von WantXYFusion)
            if pick(&mut rng, 0, 299) == 0 {
                f.scene.raw.flight_mode ^= flight_mode::POS_HOLD | flight_mode::GPS_RESCUE;
            }
            // Höhe in 0 bis 600 cm halten, Zielgeschwindigkeit waagrecht neu würfeln
            if f.position[2] > 550.0 {
                f.target_velocity[2] = -200.0;
            } else if f.position[2] < 50.0 {
                f.target_velocity[2] = 200.0;
            }
            if pick(&mut rng, 0, 199) == 0 {
                f.target_velocity[0] = rng.f32_range(-800.0, 800.0);
                f.target_velocity[1] = rng.f32_range(-800.0, 800.0);
            }

            run_step(
                &fc,
                &mut f,
                &mut rng,
                &mut pos,
                &pos_cfg,
                &hold_cfg,
                &what,
                |scene| {
                    let now_us = scene.now_us;
                    // Ausgangszustand der Schalter, dann aktive Ausfälle darüberlegen
                    scene.raw.sensors = base_sensors;
                    scene.raw.state_flags = base_state;
                    if now_us < gps_until {
                        if gps_kind != 1 {
                            scene.raw.sensors &= !sensors::GPS;
                        }
                        if gps_kind != 0 {
                            scene.raw.state_flags &= !state_flag::GPS_FIX;
                        }
                    }
                    if now_us < baro_until {
                        scene.raw.sensors &= !sensors::BARO;
                    }
                    if now_us < range_until {
                        scene.raw.range_cm = -1;
                    }
                    if now_us < flow_until {
                        scene.raw.sensors &= !sensors::OPTICALFLOW;
                    }
                },
            );

            if pick(&mut rng, 0, 3) == 0 {
                take_update_round(&fc, &mut pos, &mut rng, &what);
                take_rounds += 1;
            }
            // Direkter Aufruf wie der Beginn von Positionshalten; der C-Zustand
            // entspricht noch `f.scene` (letztes write_c).
            if pick(&mut rng, 0, 119) == 0 {
                let inputs = f.scene.inputs();
                // SAFETY: Signatur aus position_estimator.h:
                // `void positionEstimatorEnableXY(bool)`.
                unsafe { fc.func::<extern "C" fn(bool)>("positionEstimatorEnableXY")(true) };
                pos.enable_xy(inputs.gps.as_ref());
                compare(&fc, &pos, &format!("{what}: enable_xy"));
                direct_enables += 1;
            }
        }
    }
    assert!(
        arm_changes > 0,
        "Scharfschalten/Entschärfen nie vorgekommen"
    );
    assert!(take_rounds > 0, "take_update nie aufgerufen");
    assert!(direct_enables > 0, "direktes enable_xy nie aufgerufen");
}

/// Überlauf der Uhr bei 2^32 µs mitten im Flug: Start 25 s vor dem Überlauf,
/// 3000 Schritte zu 10 ms, darum liegt der Überlauf bei Schritt 2500. Nach
/// jedem Schritt bitgleich mit C.
#[test]
fn matches_c_over_clock_wrap() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    fc.set_config(&cfg);
    let mut rng = Rng::new(1549);

    let mut f = Flight::new(0u32.wrapping_sub(25_000_000));
    f.target_velocity[0] = 300.0;
    f.target_velocity[1] = -200.0;
    f.target_velocity[2] = 100.0;
    f.scene.raw.arming_flags |= arming_flag::ARMED;

    f.scene.write_c(&fc);
    fc.call("positionInit");
    let mut pos = Position::new(&pos_cfg, true);

    let base_sensors = f.scene.raw.sensors;
    let base_state = f.scene.raw.state_flags;
    let mut prev_now = f.scene.now_us;
    let mut wrapped = false;

    for step in 0..3000u32 {
        let what = format!("Wrap, Schritt {step}");

        if pick(&mut rng, 0, 299) == 0 {
            f.scene.raw.arming_flags ^= arming_flag::ARMED;
        }
        if pick(&mut rng, 0, 299) == 0 {
            f.scene.raw.flight_mode ^= flight_mode::POS_HOLD | flight_mode::GPS_RESCUE;
        }
        if f.position[2] > 550.0 {
            f.target_velocity[2] = -200.0;
        } else if f.position[2] < 50.0 {
            f.target_velocity[2] = 200.0;
        }

        run_step(
            &fc,
            &mut f,
            &mut rng,
            &mut pos,
            &pos_cfg,
            &hold_cfg,
            &what,
            |scene| {
                if scene.now_us < prev_now {
                    wrapped = true;
                }
                prev_now = scene.now_us;
                scene.raw.sensors = base_sensors;
                scene.raw.state_flags = base_state;
            },
        );
    }
    assert!(wrapped, "Uhrüberlauf bei 2^32 µs nicht erreicht");
}

/// `heading_required` für alle Kombinationen von `positionSource` (0 bis 2),
/// vorhandenem optischen Fluss, gültiger XY-Schätzung und GPS-Fix gegen C.
#[test]
fn heading_required_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();

    for valid_xy in [false, true] {
        // Frischer Stand auf beiden Seiten, wie `positionInit`.
        let mut f = Flight::new(3_000_000);
        f.scene.write_c(&fc);
        fc.call("positionInit");
        let mut pos = Position::new(&pos_cfg, false);

        if valid_xy {
            // Ein Durchlauf mit Fix und Positionshalten macht die XY-Schätzung
            // auf beiden Seiten gültig.
            f.scene.raw.arming_flags |= arming_flag::ARMED;
            f.scene.raw.flight_mode |= flight_mode::POS_HOLD;
            f.scene.write_c(&fc);
            fc.call("positionUpdate");
            let hold_cfg = *cfg.get::<PosHoldConfig>();
            let inputs = f.scene.inputs();
            let sh = f.scene.shared();
            pos.update(&inputs, &sh, &pos_cfg, &hold_cfg);
            assert!(
                pos.estimate().valid_xy,
                "XY-Schätzung nicht gültig geworden"
            );
            assert!(c_estimate(&fc).valid_xy, "C: XY-Schätzung nicht gültig");
        }

        for source in 0..3u8 {
            cfg.get_mut::<PosHoldConfig>().positionSource = source;
            fc.set_config(&cfg);
            let hold_cfg = *cfg.get::<PosHoldConfig>();

            for flow_present in [false, true] {
                for gps_fix in [false, true] {
                    // Nur die C-Seite braucht die Sensoren und den Fix gesetzt;
                    // Rust bekommt sie als Parameter. Kein Durchlauf dazwischen,
                    // darum bleibt die Gültigkeit von oben stehen.
                    let mut scene = f.scene;
                    scene.raw.sensors &= !(sensors::OPTICALFLOW | sensors::GPS);
                    scene.raw.state_flags &= !state_flag::GPS_FIX;
                    if flow_present {
                        scene.raw.sensors |= sensors::OPTICALFLOW;
                    }
                    if gps_fix {
                        scene.raw.sensors |= sensors::GPS;
                        scene.raw.state_flags |= state_flag::GPS_FIX;
                    }
                    scene.write_c(&fc);

                    let what = format!(
                        "heading_required: valid_xy {valid_xy}, Quelle {source}, \
                         Fluss {flow_present}, Fix {gps_fix}"
                    );
                    // SAFETY: Signatur aus position_estimator.h:
                    // `bool positionEstimatorIsHeadingRequired(void)`.
                    let c = unsafe {
                        fc.func::<extern "C" fn() -> bool>("positionEstimatorIsHeadingRequired")()
                    };
                    assert_eq!(
                        c,
                        pos.heading_required(&hold_cfg, flow_present, gps_fix),
                        "{what}"
                    );
                }
            }
        }
    }
}
