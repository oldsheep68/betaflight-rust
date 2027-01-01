// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/barometer.c
//! Vergleich von Höhe, Abgleich und Messabstand gegen den C-Code des Originals:
//! 100 Abläufe mit je 600 Messungen, dazwischen zufällige neue Abgleiche
//! (auch mitten im Abgleich), die Zeit läuft über den Überlauf von `u32` hinweg.
//! Dazu Grenzfälle gegen das C-Original und die Verträge: frischer Zustand ohne
//! Abgleich, Temperaturmittel des Abgleichs, Druck 1/0/negativ, Messabstand
//! 1/0/negativ/Überlauf.

use bf_config::gen_pg::BarometerConfig;
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use bf_sensors::barometer::BaroAltitude;

/// `BARO_STATE_PRESSURE_START` aus src/main/sensors/barometer.c:426.
const BARO_STATE_PRESSURE_START: u8 = 2;

/// Ein Durchgang von `baroUpdate` zur Zeit `us`; zurück kommt die Wartezeit in µs.
fn update(fc: &Fc, us: u32) -> u32 {
    fc.set_time(u64::from(us));
    // SAFETY: `uint32_t baroUpdate(timeUs_t)` aus sensors/barometer.h.
    unsafe { fc.func::<extern "C" fn(u32) -> u32>("baroUpdate")(us) }
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    for run in 0..100 {
        let drift: i16 = (-500 + (rng.next_u32() % 1001) as i32) as i16;
        let mut cfg = test_config();
        cfg.get_mut::<BarometerConfig>().baroTempDriftCmPer10C = drift;
        let fc = Fc::full();
        fc.boot(&cfg);
        // Das simulierte Barometer gilt sonst als „virtuell" (BARO_VIRTUAL = 13)
        // und wird weder abgeglichen noch korrigiert; 6 ist BARO_QMP6988,
        // Index 2 ist SENSOR_INDEX_BARO.
        let mut found: [u8; 7] = fc.read("detectedSensors");
        found[2] = 6;
        fc.write("detectedSensors", found);
        // fc/init.c:877 startet den Abgleich beim Booten; wegen des dann noch
        // „virtuellen" Barometers mit vorzeitigem Ende. Nach dem Umstellen auf
        // echte Hardware starten beide Seiten den Abgleich neu.
        fc.call("baroStartCalibration");

        let mut baro = BaroAltitude::new();
        baro.start_calibration();
        let baro_cfg = cfg.get::<BarometerConfig>();

        // SAFETY: Signaturen aus drivers/barometer/barometer_virtual.h und
        // sensors/barometer.h.
        let (set, c_altitude, c_latest, c_interval) = unsafe {
            (
                fc.func::<extern "C" fn(i32, i32)>("virtualBaroSet"),
                fc.func::<extern "C" fn() -> f32>("getBaroAltitude"),
                fc.func::<extern "C" fn() -> u32>("getBaroLatestSampleTimeUs"),
                fc.func::<extern "C" fn() -> i32>("getBaroSampleIntervalUs"),
            )
        };

        // Jeder zweite Ablauf beginnt kurz vor dem Überlauf von `u32`.
        let mut us: u32 = if run % 2 == 0 {
            10_000_000
        } else {
            u32::MAX - 3_000_000
        };
        // Vor der ersten Messung steht die Zustandsmaschine am Zyklusbeginn;
        // darunter liegen je drei Aufrufe von `baroUpdate` je Messung.
        assert_eq!(
            fc.read::<u8>("barometer.c:state"),
            BARO_STATE_PRESSURE_START,
            "Ablauf {run}: unerwarteter Zustand zu Beginn"
        );

        let mut base: i32 = 101_325;
        for _ in 0..600 {
            // Zwischen den Messungen neu abgleichen, auch mitten im Abgleich.
            match rng.next_u32() % 64 {
                0 => {
                    fc.call("baroStartCalibration");
                    baro.start_calibration();
                }
                1 => {
                    fc.call("baroSetGroundLevel");
                    baro.set_ground_level();
                }
                _ => {}
            }
            // Druck 30000 bis 110000 Pa mit Sprüngen und Rauschen,
            // manchmal 0 oder negativ.
            if rng.next_u32().is_multiple_of(16) {
                base = 30_000 + (rng.next_u32() % 80_001) as i32;
            }
            let mut pressure = base + (rng.next_u32() % 201) as i32 - 100;
            match rng.next_u32() % 32 {
                0 => pressure = 0,
                1 => pressure = -((rng.next_u32() % 1000) as i32),
                _ => {}
            }
            let temperature = -2000 + (rng.next_u32() % 10_501) as i32;
            set(pressure, temperature);
            // Eine Messung sind drei Aufrufe von `baroUpdate`; gemessen wird
            // im dritten, `sample` bekommt dessen Zeit.
            us = us.wrapping_add(update(&fc, us));
            us = us.wrapping_add(update(&fc, us));
            let sample_us = us;
            us = us.wrapping_add(update(&fc, us));
            baro.sample(pressure, temperature, baro_cfg, sample_us);

            let altitude = c_altitude();
            assert!(
                (baro.altitude_cm() - altitude).abs() <= 1.5,
                "Ablauf {run}: Höhe {} cm statt {altitude} cm \
                 (Druck {pressure} Pa, Temperatur {temperature})",
                baro.altitude_cm()
            );
            let calibrated = fc.read::<bool>("barometer.c:baroCalibrated");
            assert_eq!(baro.is_calibrated(), calibrated, "Ablauf {run}: Abgleich");
            assert_eq!(
                baro.last_sample_us(),
                c_latest(),
                "Ablauf {run}: Zeitstempel"
            );
            assert_eq!(
                baro.interval_us(),
                c_interval(),
                "Ablauf {run}: Messabstand"
            );
            if calibrated {
                // Nach dem Abgleich ist der Zähler in C zurückgesetzt.
                assert_eq!(
                    fc.read::<u16>("barometer.c:calibrationCycleCount"),
                    0,
                    "Ablauf {run}: Zähler nach dem Abgleich"
                );
            }
        }
    }
}

/// C-Funktionen des Originals für die Vergleichsseiten.
struct COracle {
    set: extern "C" fn(i32, i32),
    altitude: extern "C" fn() -> f32,
    latest: extern "C" fn() -> u32,
    interval: extern "C" fn() -> i32,
}

fn oracle(fc: &Fc) -> COracle {
    // SAFETY: Signaturen aus drivers/barometer/barometer_virtual.h und sensors/barometer.h.
    unsafe {
        COracle {
            set: fc.func("virtualBaroSet"),
            altitude: fc.func("getBaroAltitude"),
            latest: fc.func("getBaroLatestSampleTimeUs"),
            interval: fc.func("getBaroSampleIntervalUs"),
        }
    }
}

/// Bootet mit Drift `drift` und stellt das simulierte Barometer auf einen echten
/// Baustein (Index 2 = SENSOR_INDEX_BARO, 6 statt BARO_VIRTUAL), damit C abgleicht
/// und driftkorrigiert.
fn boot_baro(drift: i16) -> (Fc, Config, COracle) {
    let mut cfg = test_config();
    cfg.get_mut::<BarometerConfig>().baroTempDriftCmPer10C = drift;
    let fc = Fc::full();
    fc.boot(&cfg);
    let mut found: [u8; 7] = fc.read("detectedSensors");
    found[2] = 6;
    fc.write("detectedSensors", found);
    let c = oracle(&fc);
    (fc, cfg, c)
}

/// Eine Messung zur genauen Zeit `sample_us`: drei Aufrufe von `baroUpdate`, gemessen
/// wird im dritten (Zustand `BARO_STATE_PRESSURE_SAMPLE`, barometer.c:504).
fn measure_at(fc: &Fc, c: &COracle, pressure: i32, temperature: i32, sample_us: u32) {
    assert_eq!(
        fc.read::<u8>("barometer.c:state"),
        BARO_STATE_PRESSURE_START,
        "Zustandsmaschine nicht am Zyklusbeginn"
    );
    (c.set)(pressure, temperature);
    update(fc, sample_us.wrapping_sub(2000));
    update(fc, sample_us.wrapping_sub(1000));
    update(fc, sample_us);
}

/// Vergleicht Höhe (1,5 cm), Abgleich, Zeitstempel und Messabstand mit dem C-Original.
fn compare(fc: &Fc, baro: &BaroAltitude, c: &COracle, ctx: &str) {
    let altitude = (c.altitude)();
    assert!(
        (baro.altitude_cm() - altitude).abs() <= 1.5,
        "{ctx}: Höhe {} cm statt {altitude} cm",
        baro.altitude_cm()
    );
    assert_eq!(
        baro.is_calibrated(),
        fc.read::<bool>("barometer.c:baroCalibrated"),
        "{ctx}: Abgleich"
    );
    assert_eq!(baro.last_sample_us(), (c.latest)(), "{ctx}: Zeitstempel");
    assert_eq!(baro.interval_us(), (c.interval)(), "{ctx}: Messabstand");
}

#[test]
fn fresh_state_matches_c() {
    // Vertrag von `BaroAltitude::new`: wie die C-Statics bei Programmstart
    // (barometer.c:175-180), also ohne vorherigen Abgleich. Der Boot-Abgleich lief
    // gegen das noch virtuelle Barometer; alle Statics werden deshalb explizit auf
    // ihre Anfangswerte gesetzt.
    let (fc, cfg, c) = boot_baro(30_000);
    fc.write::<bool>("barometer.c:baroCalibrated", false);
    fc.write::<u16>("barometer.c:calibrationCycles", 0);
    fc.write::<u16>("barometer.c:calibrationCycleCount", 0);
    fc.write::<f32>("barometer.c:baroGroundAltitude", 0.0);
    fc.write::<i32>("barometer.c:baroTemperatureAtCalibration", 0);
    assert_eq!((c.altitude)(), 0.0);
    assert_eq!((c.latest)(), 0);
    assert_eq!((c.interval)(), 0);

    let baro_cfg = cfg.get::<BarometerConfig>();
    let mut baro = BaroAltitude::new();
    assert!(!baro.is_calibrated());
    assert_eq!(baro.altitude_cm(), 0.0);
    assert_eq!(baro.last_sample_us(), 0);
    assert_eq!(baro.interval_us(), 0);

    // Ungültiger Druck vor der ersten gültigen Messung: Höhe 0, kein Zeitstempel.
    measure_at(&fc, &c, 0, 2500, 1_000_000);
    baro.sample(0, 2500, baro_cfg, 1_000_000);
    compare(&fc, &baro, &c, "Druck 0 vor Abgleich");
    assert_eq!(baro.last_sample_us(), 0);

    // Erste gültige Messung: ein Abgleichzyklus genügt, denn calibrationCycles == 0
    // und der Zähler steht nach dem Erhöhen auf 1 (C: count >= calibrationCycles).
    measure_at(&fc, &c, 100_000, 2500, 1_025_000);
    baro.sample(100_000, 2500, baro_cfg, 1_025_000);
    compare(&fc, &baro, &c, "erster Zyklus");
    assert!(baro.is_calibrated());
    assert_eq!(baro.altitude_cm(), 0.0);

    // Dieselben Werte wiederholen: Ground und Temperaturmittel stammen aus genau
    // dieser Messung, die Höhe muss exakt 0 bleiben (kein powf-Unterschied).
    measure_at(&fc, &c, 100_000, 2500, 1_050_000);
    baro.sample(100_000, 2500, baro_cfg, 1_050_000);
    compare(&fc, &baro, &c, "Wiederholung");
    assert_eq!(baro.altitude_cm().to_bits(), 0.0f32.to_bits());
    assert_eq!(baro.altitude_cm().to_bits(), (c.altitude)().to_bits());

    // 10 °C wärmer bei Drift 30000: exakt 30000 cm Korrektur.
    measure_at(&fc, &c, 100_000, 3500, 1_075_000);
    baro.sample(100_000, 3500, baro_cfg, 1_075_000);
    compare(&fc, &baro, &c, "Drift");
    assert_eq!(baro.altitude_cm(), -30_000.0);

    // Druck 1 Pa ist gültig (C: baro.pressure > 0): Höhe und Zeitstempel ändern sich.
    measure_at(&fc, &c, 1, 2500, 1_100_000);
    baro.sample(1, 2500, baro_cfg, 1_100_000);
    compare(&fc, &baro, &c, "Druck 1 Pa");
    assert_eq!(baro.last_sample_us(), 1_100_000);

    // Druck 0 und negativ bei abgeglichenem Barometer: alles bleibt stehen.
    for (pressure, ctx) in [(0, "Druck 0"), (-500, "Druck negativ")] {
        measure_at(&fc, &c, pressure, 2500, 1_125_000);
        baro.sample(pressure, 2500, baro_cfg, 1_125_000);
        compare(&fc, &baro, &c, ctx);
        assert_eq!(baro.last_sample_us(), 1_100_000);
    }
}

#[test]
fn calibration_resets_temperature() {
    // `baroStartCalibration` und `baroSetGroundLevel` setzen
    // `baroTemperatureAtCalibration` auf 0 (barometer.c:403, 416). Die Temperatursummen
    // sind so gewählt, dass ein falscher Startwert 1 das Mittel um genau 1 verändert:
    // 99/100 = 0 gegen (1+99)/100 = 1 und 9/10 = 0 gegen (1+9)/10 = 1. Druck 101325 Pa
    // ergibt exakt 0 cm, die Drift 30000 macht eine Temperatureinheit als 30 cm sichtbar.
    let (fc, cfg, c) = boot_baro(30_000);
    fc.call("baroStartCalibration");
    let baro_cfg = cfg.get::<BarometerConfig>();
    let mut baro = BaroAltitude::new();
    baro.start_calibration();

    let mut us = 1_000_000u32;
    for k in 0..100 {
        let temperature = if k == 50 { 99 } else { 0 };
        measure_at(&fc, &c, 101_325, temperature, us);
        baro.sample(101_325, temperature, baro_cfg, us);
        compare(&fc, &baro, &c, "Abgleich");
        us = us.wrapping_add(25_000);
    }
    assert!(baro.is_calibrated());
    assert_eq!(fc.read::<u16>("barometer.c:calibrationCycleCount"), 0);

    // Temperatur 0 nach dem Abgleich mit Mittel 0: ohne Drift exakt 0 cm.
    measure_at(&fc, &c, 101_325, 0, us);
    baro.sample(101_325, 0, baro_cfg, us);
    compare(&fc, &baro, &c, "nach Abgleich");
    assert_eq!(baro.altitude_cm().to_bits(), 0.0f32.to_bits());
    assert_eq!(baro.altitude_cm().to_bits(), (c.altitude)().to_bits());
    us = us.wrapping_add(25_000);

    // Ground-Level-Abgleich: 10 Messungen, Summe 9, Mittel 0.
    fc.call("baroSetGroundLevel");
    baro.set_ground_level();
    for k in 0..10 {
        let temperature = if k == 5 { 9 } else { 0 };
        measure_at(&fc, &c, 101_325, temperature, us);
        baro.sample(101_325, temperature, baro_cfg, us);
        compare(&fc, &baro, &c, "Ground-Level");
        us = us.wrapping_add(25_000);
    }
    assert!(baro.is_calibrated());
    assert_eq!(fc.read::<u16>("barometer.c:calibrationCycleCount"), 0);

    measure_at(&fc, &c, 101_325, 0, us);
    baro.sample(101_325, 0, baro_cfg, us);
    compare(&fc, &baro, &c, "nach Ground-Level");
    assert_eq!(baro.altitude_cm().to_bits(), 0.0f32.to_bits());
    assert_eq!(baro.altitude_cm().to_bits(), (c.altitude)().to_bits());
}

#[test]
fn pressure_boundary_during_calibration() {
    // Druck 1 Pa ist gültig (C: baro.pressure > 0) und zählt beim Abgleich mit,
    // Druck 0 und negativ nicht.
    let (fc, cfg, c) = boot_baro(50);
    fc.call("baroStartCalibration");
    let baro_cfg = cfg.get::<BarometerConfig>();
    let mut baro = BaroAltitude::new();
    baro.start_calibration();

    let mut us = 1_000_000u32;
    for _ in 0..99 {
        measure_at(&fc, &c, 101_325, 2500, us);
        baro.sample(101_325, 2500, baro_cfg, us);
        compare(&fc, &baro, &c, "Abgleich");
        us = us.wrapping_add(25_000);
    }
    assert!(!baro.is_calibrated());

    // Ungültige Drücke zählen nicht mit: der Abgleich bleibt offen.
    for pressure in [0, -100] {
        measure_at(&fc, &c, pressure, 2500, us);
        baro.sample(pressure, 2500, baro_cfg, us);
        compare(&fc, &baro, &c, "ungueltiger Druck");
        assert!(!baro.is_calibrated());
        us = us.wrapping_add(25_000);
    }

    // Die 100. gültige Messung mit 1 Pa schließt den Abgleich ab.
    measure_at(&fc, &c, 1, 2500, us);
    baro.sample(1, 2500, baro_cfg, us);
    compare(&fc, &baro, &c, "Druck 1 Pa im Abgleich");
    assert!(baro.is_calibrated());
    assert_eq!(fc.read::<u16>("barometer.c:calibrationCycleCount"), 0);
    us = us.wrapping_add(25_000);

    // Der Ground-Wert enthält altitude(1 Pa)/100 (rund 39000 cm), die Höhe ist
    // danach deutlich negativ.
    measure_at(&fc, &c, 101_325, 2500, us);
    baro.sample(101_325, 2500, baro_cfg, us);
    compare(&fc, &baro, &c, "nach Druck 1 Pa");
    assert!(baro.altitude_cm() < -1000.0, "{}", baro.altitude_cm());
}

#[test]
fn sample_interval_boundaries() {
    // Der Messabstand wird nur bei positivem `cmpTimeUs` übernommen
    // (barometer.c:536-539). Grenzfälle: genau 1 µs, genau 0, negative Differenz,
    // Überlauf von `u32`.
    let (fc, cfg, c) = boot_baro(50);
    fc.call("baroStartCalibration");
    let baro_cfg = cfg.get::<BarometerConfig>();
    let mut baro = BaroAltitude::new();
    baro.start_calibration();

    let mut us = 1_000_000u32;
    for _ in 0..100 {
        measure_at(&fc, &c, 101_325, 2500, us);
        baro.sample(101_325, 2500, baro_cfg, us);
        us = us.wrapping_add(25_000);
    }
    assert!(baro.is_calibrated());
    assert_eq!(baro.interval_us(), 25_000);
    let mut prev = us.wrapping_sub(25_000);

    // Abstand genau 1 µs: positiv, wird übernommen.
    let t = prev.wrapping_add(1);
    measure_at(&fc, &c, 101_325, 2500, t);
    baro.sample(101_325, 2500, baro_cfg, t);
    compare(&fc, &baro, &c, "Abstand 1");
    assert_eq!(baro.interval_us(), 1);
    prev = t;

    // Abstand genau 0: nicht positiv, der alte Wert bleibt.
    measure_at(&fc, &c, 101_325, 2500, prev);
    baro.sample(101_325, 2500, baro_cfg, prev);
    compare(&fc, &baro, &c, "Abstand 0");
    assert_eq!(baro.interval_us(), 1);

    // Negative Differenz (Uhr zurückgestellt): bleibt ebenfalls.
    let t = prev.wrapping_sub(5);
    measure_at(&fc, &c, 101_325, 2500, t);
    baro.sample(101_325, 2500, baro_cfg, t);
    compare(&fc, &baro, &c, "Abstand negativ");
    assert_eq!(baro.interval_us(), 1);

    // Großer Sprung, als i32 negativ: nicht übernommen.
    let t = u32::MAX - 10;
    measure_at(&fc, &c, 101_325, 2500, t);
    baro.sample(101_325, 2500, baro_cfg, t);
    compare(&fc, &baro, &c, "Sprung zu MAX");
    assert_eq!(baro.interval_us(), 1);

    // Überlauf von u32: (MAX - 10) → 5 ergibt 16 µs, wird übernommen.
    let t = 5u32;
    measure_at(&fc, &c, 101_325, 2500, t);
    baro.sample(101_325, 2500, baro_cfg, t);
    compare(&fc, &baro, &c, "Überlauf");
    assert_eq!(baro.interval_us(), 16);
}
