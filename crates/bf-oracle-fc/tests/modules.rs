// SPDX-License-Identifier: GPL-3.0-or-later
//! Zeigt, wie Pieper, Barometer, Kompass, Servos und Verstellung im Flug im C-Code laufen.
//! Vorlage für die Vergleichstests dieser Module.
use bf_config::gen_pg::*;
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

fn boot(edit: impl FnOnce(&mut Config)) -> Fc {
    let mut cfg = test_config();
    edit(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    fc
}

/// Ein Durchgang einer Aufgabe zur Zeit `us`; zurück kommt die Wartezeit in µs.
fn update(fc: &Fc, name: &str, us: u32) -> u32 {
    fc.set_time(us.into());
    // SAFETY: `uint32_t baroUpdate(timeUs_t)`, `uint32_t compassUpdate(timeUs_t)`.
    unsafe { fc.func::<extern "C" fn(u32) -> u32>(name)(us) }
}

#[test]
fn beeper() {
    let fc = boot(|_| {});
    fc.call("beeperSilence");
    // SAFETY: Signaturen aus io/beeper.h (`beeperMode_e` ist ein int).
    let (beeper, update) = unsafe {
        (
            fc.func::<extern "C" fn(i32)>("beeper"),
            fc.func::<extern "C" fn(u32)>("beeperUpdate"),
        )
    };
    beeper(5); // BEEPER_ARMING: 300 ms ein, 50 aus, 50 ein, 50 aus
    let mut on = Vec::new();
    for ms in 0..500u32 {
        fc.set_time(10_000_000 + u64::from(ms) * 1000);
        update(10_000_000 + ms * 1000);
        on.push(fc.read::<bool>("beeper.c:beeperIsOn"));
    }
    assert_eq!(on.iter().filter(|x| **x).count(), 350);
    assert_eq!(fc.read::<u32>("beeper.c:armingBeepTimeMicros"), 10_000_000);
    // Ruhe: kein laufender Eintrag
    assert_eq!(fc.read::<usize>("beeper.c:currentBeeperEntry"), 0);
    // Schalter BEEPER (Funktion 15) setzt den Dauerton und bei Empfang das Signal der ESC
    let _: u32 = fc.read("beeper.c:lastDshotBeaconCommandTimeUs");
}

#[test]
fn barometer() {
    let fc = boot(|c| c.get_mut::<BarometerConfig>().baroTempDriftCmPer10C = 50);
    // Das simulierte Barometer gilt sonst als „virtuell" und wird weder abgeglichen noch korrigiert
    let mut found: [u8; 7] = fc.read("detectedSensors");
    found[2] = 6;
    fc.write("detectedSensors", found);
    // SAFETY: Signatur aus drivers/barometer/barometer_virtual.h.
    let set = unsafe { fc.func::<extern "C" fn(i32, i32)>("virtualBaroSet") };
    fc.call("baroStartCalibration");
    let mut us = 10_000_000;
    let mut samples = 0;
    for n in 0..500 {
        set(100_000 + n % 7, 2500);
        us += update(&fc, "baroUpdate", us);
        samples += 1;
        if fc.read::<bool>("barometer.c:baroCalibrated") {
            break;
        }
    }
    // Drei Zustände je Messung, 100 Messungen
    assert!((290..=310).contains(&samples), "{samples}");
    set(99_000, 3500);
    for _ in 0..3 {
        us += update(&fc, "baroUpdate", us);
    }
    // SAFETY: Signatur aus sensors/barometer.h.
    let altitude = unsafe { fc.func::<extern "C" fn() -> f32>("getBaroAltitude")() };
    // rund 84 m, davon 0,5 m Temperaturkorrektur
    assert!((8300.0..8500.0).contains(&altitude), "{altitude}");
}

#[test]
fn compass() {
    let fc = boot(|c| c.get_mut::<CompassConfig>().mag_hardware = 0);
    // SAFETY: Signaturen aus sensors/compass.h und drivers/compass/compass_virtual.h.
    let set = unsafe { fc.func::<extern "C" fn(i16, i16, i16)>("virtualMagSet") };
    fc.set_time(10_000_000);
    fc.call("compassStartCalibration");
    fc.write("gyroFilteredDownsampled", [400.0f32, 0.0, 0.0]); // °/s, über der Schwelle
    let mut us = 10_000_000;
    let mut n = 0u32;
    while fc.read::<bool>("compass.c:magCalProcessActive") {
        // Kugel mit Radius 1000 um den Fehler (100, -50, 30)
        let (a, b) = (n as f32 * 0.3, n as f32 * 0.07);
        set(
            (100.0 + 1000.0 * a.cos() * b.cos()) as i16,
            (-50.0 + 1000.0 * a.sin() * b.cos()) as i16,
            (30.0 + 1000.0 * b.sin()) as i16,
        );
        us += update(&fc, "compassUpdate", us);
        n += 1;
        assert!(n < 20_000);
    }
    let zero = fc.pg(40).expect("CompassConfig");
    let axis = |i: usize| i16::from_le_bytes([zero[8 + 2 * i], zero[9 + 2 * i]]);
    for (i, want) in [100, -50, 30].into_iter().enumerate() {
        assert!((axis(i) - want).abs() <= 2, "Achse {i}: {}", axis(i));
    }
    // mag: Merker, danach drei f32 ab Byte 4
    let mag: [f32; 4] = fc.read("mag");
    assert!(mag[1..].iter().any(|v| *v != 0.0));
}

#[test]
fn servos() {
    let fc = boot(|c| {
        c.get_mut::<MixerConfig>().mixerMode = 14; // MIXER_AIRPLANE
    });
    fc.call("servosFilterInit");
    fc.write("rcData", [0.0f32; 18]); // Knüppel in der Mitte, Bereich -1 bis 1
    fc.write("rcCommand", [0.2f32, 0.0, 0.0, 0.0]);
    fc.write("flightModeFlags", 1u16 << 8); // PASSTHRU
    fc.call("writeServos");
    let servo: [i16; 8] = fc.read("servo");
    // Querruder folgen dem Knüppel: 0,2 · 500 = 100 µs
    assert_eq!((servo[3], servo[4], servo[5]), (1600, 1600, 1500));
    // SAFETY: Signatur aus shim/platform.c; das Feld hat acht Werte.
    let out = unsafe { *fc.func::<extern "C" fn() -> *const [f32; 8]>("bf_servo_values")() };
    // Ausgänge der Reihe nach ab SERVO_FLAPS (2)
    assert_eq!(out[1], 1600.0);
}

#[test]
fn adjustments() {
    let fc = boot(|c| {
        let a = c.get_at_mut::<AdjustmentRanges>(0);
        (a.range_startStep, a.range_endStep) = (0, 48);
        a.adjustmentConfig = 15; // ADJUSTMENT_PITCH_P
        a.auxSwitchChannelIndex = 5;
    });
    fc.call("activeAdjustmentRangeReset");
    fc.write("rxSignalReceived", true);
    let before = fc.pg(14).expect("PidProfiles");
    let mut raw: [f32; 18] = fc.read("rcData");
    raw[9] = 1.0;
    fc.write("rcData", raw);
    // SAFETY: Signatur aus fc/rc_adjustments.h; der Zeiger stammt aus C.
    let run = || unsafe {
        let profile: *mut u8 = fc.read("currentControlRateProfile");
        fc.func::<extern "C" fn(*mut u8)>("processRcAdjustments")(profile);
    };
    // Schalter gehalten: alle 500 ms ein Schritt
    for i in 0..5u64 {
        fc.set_time(20_000_000 + i * 600_000);
        run();
    }
    let after = fc.pg(14).expect("PidProfiles");
    let changed: Vec<_> = (0..after.len())
        .filter(|i| before[*i] != after[*i])
        .map(|i| (i, before[i], after[i]))
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0].2, changed[0].1 + 5);
}
