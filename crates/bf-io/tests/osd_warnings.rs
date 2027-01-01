// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Warnungen (`bf_io::osd::warnings`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::gen_pg::{FailsafeConfig, FeatureConfig, GpsConfig, OsdConfig};
use bf_config::pg::Config;
use bf_config::validate_rx::FEATURE_GPS;
use bf_io::data::{arming_flag, flight_mode, sensors, EscData, EscReading, FlightData};
use bf_io::osd::warnings::{craft_name, Warnings};
use bf_io::osd::{item, severity, warning, DshotValues, Element, Input, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};
use std::collections::BTreeMap;

/// C: `PG_PILOT_CONFIG` (src/main/pg/pg_ids.h)
const PG_PILOT: u16 = 47;

/// C: src/main/fc/rc_modes.h:68 (`BOXCRASHFLIP`)
const BOX_CRASH_FLIP: u8 = 31;

/// Warnungsbits, die der Vergleich gegen C auswertet. Kerntemperatur hat der C-Vergleichsbau
/// nicht, Positionshalte- und Autopiloten-Meldungen sind nicht Teil der Aufgabe.
const BITS: &[u32] = &[
    warning::ARMING_DISABLE,
    warning::BATTERY_NOT_FULL,
    warning::BATTERY_WARNING,
    warning::BATTERY_CRITICAL,
    warning::VISUAL_BEEPER,
    warning::CRASHFLIP,
    warning::ESC_FAIL,
    warning::FAIL_SAFE,
    warning::LAUNCH_CONTROL,
    warning::GPS_RESCUE_UNAVAILABLE,
    warning::GPS_RESCUE_FAILING,
    warning::RSSI,
    warning::LINK_QUALITY,
    warning::RSSI_DBM,
    warning::OVER_CAP,
    warning::RSNR,
    warning::LOAD,
];

/// Alle Texte, die der Vergleich gegen C erzeugen kann, ausser Kerntemperatur und Chirp.
/// Die Startsperren-Namen in der Reihenfolge der Bits, C: src/main/fc/runtime_config.c:38.
const EXPECTED: &[&[u8]] = &[
    b"NOGYRO",
    b"FAILSAFE",
    b"RXLOSS",
    b"NOT_DISARMED",
    b"BOXFAILSAFE",
    b"RUNAWAY",
    b"CRASH",
    b"THROTTLE",
    b"ANGLE",
    b"BOOTGRACE",
    b"NOPREARM",
    b"LOAD",
    b"CALIB",
    b"CLI",
    b"CMS",
    b"BST",
    b"MSP",
    b"PARALYZE",
    b"GPS",
    b"RESCUE_SW",
    b"DSHOT_TELEM",
    b"REBOOT_REQD",
    b"DSHOT_BBANG",
    b"NO_ACC_CAL",
    b"MOTOR_PROTO",
    b"FLIP_SWITCH",
    b"ALT_HOLD_SW",
    b"POS_HOLD_SW",
    b"AUTOPILOT_SW",
    b"ARM_SWITCH",
    b"RESCUE FAIL",
    b"FAIL SAFE",
    b" BEACON ON",
    b"RSSI LOW",
    b"RSSI DBM",
    b"RSNR LOW",
    b"LINK QUALITY",
    b" LAND NOW",
    b"CPU OVERLOAD",
    b"RESCUE N/A",
    b"HEADING N/A",
    b"HEADFREE",
    b"LOW BATTERY",
    b"OVER CAP",
    b"BATTERY CONT",
    b"BATT < FULL",
    b"  * * * *",
    b">CRASH FLIP<",
    b"CRASHFLIP SW",
    b"LAUNCH",
];

/// Zeichnet die Warnungen in C und in Rust und vergleicht das ganze Element inklusive Blinken.
/// Liefert das Rust-Element und ob der sichtbare Pieper auszuschalten ist.
fn compare(fc: &Fc, warnings: &mut Warnings, input: &Input, what: &str) -> (Element, bool) {
    let mut c = c_element(fc, item::WARNINGS, false, 0, 20, 10).expect("C hat das Element");
    c.blink = Some(c_blinks(fc, item::WARNINGS));
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    let beeper_off = warnings.draw(&mut e, input);
    assert_eq!(e, c, "{what}");
    // Der sichtbare Pieper: C schaltet ihn in demselben Fall aus, den Rust meldet.
    // SAFETY: `osdGetVisualBeeperState` ohne Argumente, siehe shim/osd.c.
    let c_beeper = unsafe { fc.func::<extern "C" fn() -> bool>("osdGetVisualBeeperState")() };
    assert_eq!(
        c_beeper,
        input.values.visual_beeper != 0 && !beeper_off,
        "{what}: sichtbarer Pieper"
    );
    (e, beeper_off)
}

/// Zeichnet einen Zustand auf beiden Seiten und zählt den Text.
fn check(
    fc: &Fc,
    cfg: &Config,
    warnings: &mut Warnings,
    seen: &mut BTreeMap<Vec<u8>, u32>,
    d: &FlightData,
    v: &Values,
    what: &str,
) {
    let input = osd_input(cfg, d, v);
    let (e, _) = compare(fc, warnings, &input, what);
    *seen.entry(e.text.as_bytes().to_vec()).or_insert(0) += 1;
}

/// Wendet `d` an und würfelt Werte, bis `accept` sie annimmt (spätestens nach 200 Versuchen).
/// Danach führt `after` C-Schreibzugriffe und Wertänderungen aus, wendet die Werte erneut an
/// und stellt die Zeit auf `now`. Liefert die Werte, wie C sie danach sieht.
fn scene(
    fc: &Fc,
    rng: &mut Rng,
    d: &FlightData,
    now: u64,
    accept: impl Fn(&Values) -> bool,
    after: impl Fn(&Fc, &mut Values),
) -> Values {
    apply(fc, d);
    let mut tries = 0;
    let mut v = loop {
        let v = random_values(fc, rng);
        tries += 1;
        if accept(&v) || tries >= 200 {
            break v;
        }
    };
    after(fc, &mut v);
    // SAFETY: Signatur und Aufbau aus shim/osd.c.
    unsafe { fc.func::<extern "C" fn(*const Values)>("bf_osd_apply")(&v) };
    fc.set_time(now);
    values(fc)
}

/// Ein zufälliger Zustand: ein bis drei Warnungen, Startsperren-Bits 27 bis 29 und BOXARM
/// vom Test gesetzt, Zeit um 1 bis 700 ms weiter. Liefert die neue Zeit.
fn random_round(
    fc: &Fc,
    cfg: &mut Config,
    rng: &mut Rng,
    warnings: &mut Warnings,
    seen: &mut BTreeMap<Vec<u8>, u32>,
    round: u32,
    now: u64,
) -> u64 {
    // Ein bis drei Warnungen, sonst verdeckt die erste alle anderen
    let mut bits = BITS[round as usize % BITS.len()];
    for _ in 0..rng.next_u32() % 3 {
        bits |= BITS[rng.next_u32() as usize % BITS.len()];
    }
    set_osd(fc, cfg, |c| {
        random_osd_config(&mut Rng::new(round), c);
        // Sonst würde C den Text für den Modellnamen überschreiben
        c.osd_craftname_msgs = 0;
        c.enabledWarnings = bits;
    });
    let mut d = random_data(rng);
    // `random_data` setzt die Startsperren nur bis Bit 26; Bits 27 bis 29 und BOXARM
    // setzt der Test selbst, vor `apply`.
    if rng.next_u32().is_multiple_of(2) {
        d.arming_disable_flags |= 1u32 << (27 + rng.next_u32() % 3);
    }
    if rng.next_u32().is_multiple_of(2) {
        d.boxes |= 1; // BOXARM
    }
    apply(fc, &d);
    random_values(fc, rng);
    let now = now + u64::from(1 + rng.next_u32() % 700) * 1000;
    fc.set_time(now);
    let v = values(fc);
    check(fc, cfg, warnings, seen, &d, &v, &format!("Runde {round}"));
    now
}

/// Gezielte Fälle: jede Warnung und jeder Startsperren-Grund einzeln, damit am Ende jeder
/// Text genug oft vorlag. Über den Fällen stehende, nicht über Bits schaltbare Meldungen
/// (Beacon, HEADFREE, BATTERY CONT) schaltet der Test aus.
fn dedicated_cases(
    fc: &Fc,
    cfg: &mut Config,
    rng: &mut Rng,
    warnings: &mut Warnings,
    seen: &mut BTreeMap<Vec<u8>, u32>,
    now: &mut u64,
) {
    // Über den Fällen stehende, nicht über Bits schaltbare Meldungen ausschalten
    let base = |d: &mut FlightData| {
        d.flight_mode_flags &= !(flight_mode::GPS_RESCUE | flight_mode::HEADFREE);
    };
    fn quiet(fc: &Fc, v: &mut Values) {
        fc.write("core.c:tryingToArm", 0i32);
        v.used_mah = 0;
    }
    let step = |rng: &mut Rng, now: &mut u64| -> u64 {
        *now += u64::from(1 + rng.next_u32() % 700) * 1000;
        *now
    };

    // Startsperre: jeder Grund einzeln, damit jeder Name genug oft erscheint
    for bit in 0..30u32 {
        set_osd(fc, cfg, |c| c.enabledWarnings = warning::ARMING_DISABLE);
        for _ in 0..12 {
            let mut d = random_data(rng);
            base(&mut d);
            d.boxes |= 1; // BOXARM
            d.arming_disable_flags = 1u32 << bit;
            let at = step(rng, now);
            let v = scene(fc, rng, &d, at, |_| true, quiet);
            check(
                fc,
                cfg,
                warnings,
                seen,
                &d,
                &v,
                &format!("Startsperre Bit {bit}"),
            );
        }
    }

    // Rettung fehlgeschlagen
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::GPS_RESCUE_UNAVAILABLE
    });
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.flight_mode_flags |= flight_mode::GPS_RESCUE;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |v| v.rescue_ok == 0, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "RESCUE FAIL");
    }

    // Rettung nicht verfügbar (frisch scharf geschaltet)
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags |= arming_flag::ARMED;
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |v| v.rescue_configured != 0 && v.rescue_available == 0,
            |fc, v| {
                quiet(fc, v);
                v.armed_time_us = 1_000_000;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "RESCUE N/A");
    }

    // Rettung: Kurs nicht verfügbar
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::GPS_RESCUE_FAILING);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags |= arming_flag::ARMED;
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |v| v.rescue_configured != 0 && v.rescue_heading_ok == 0,
            |fc, v| {
                quiet(fc, v);
                v.armed_time_us = 10_000_000;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "HEADING N/A");
    }

    // Failsafe
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::FAIL_SAFE);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.failsafe_active = 1;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "FAIL SAFE");
    }

    // DShot-Beacon: erste 0,5 s und Restzeit bis zum Scharfschalten
    set_osd(fc, cfg, |c| c.enabledWarnings = 0);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags &= !arming_flag::ARMED;
        let v = scene(
            fc,
            rng,
            &d,
            100_000,
            |_| true,
            |fc, v| {
                fc.write("core.c:tryingToArm", 1i32);
                v.used_mah = 0;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "BEACON ON");
    }
    for at in [600_000u64, 700_000, 800_000, 900_000, 1_000_000, 1_100_000]
        .iter()
        .cycle()
        .take(12)
    {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags &= !arming_flag::ARMED;
        let v = scene(
            fc,
            rng,
            &d,
            *at,
            |_| true,
            |fc, v| {
                fc.write("core.c:tryingToArm", 1i32);
                v.used_mah = 0;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "ARM IN");
    }

    // Regler über Draht: Alarmarten einzeln und zusammen
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::ESC_FAIL;
        c.esc_rpm_alarm = 30_000;
        c.esc_current_alarm = 10;
        c.esc_temp_alarm = 50;
    });
    let reading = |rpm: i16, current: i32, temperature: u8| EscReading {
        rpm,
        current,
        temperature,
        ..EscReading::default()
    };
    let none = EscReading::default();
    // Motoren 1 bis 4 und wie viele davon laufen müssen (für den Drehzahlararm)
    let esc_cases: [([EscReading; 4], usize); 6] = [
        ([reading(100, 0, 0), none, none, none], 1),
        ([reading(0, 25_000, 0), none, none, none], 0),
        ([reading(0, 0, 100), none, none, none], 0),
        ([reading(100, 25_000, 100), none, none, none], 1),
        ([reading(100, 0, 0), reading(100, 0, 0), none, none], 2),
        ([reading(100, 25_000, 100); 4], 4),
    ];
    for (motors, active) in esc_cases {
        for _ in 0..12 {
            let mut d = random_data(rng);
            base(&mut d);
            d.features |= 1 << 27; // FEATURE_ESC_SENSOR
            d.arming_flags |= arming_flag::ARMED;
            d.esc.motor_poles = 14;
            d.esc.motors = [EscReading::default(); 8];
            d.esc.motors[..4].copy_from_slice(&motors);
            let at = step(rng, now);
            let v = scene(
                fc,
                rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    v.dshot_enabled = 0;
                    let disarmed = v.motor_disarmed;
                    for motor in v.motor.iter_mut().take(active) {
                        *motor = disarmed + 100.0;
                    }
                },
            );
            check(fc, cfg, warnings, seen, &d, &v, "ESC über Draht");
        }
    }

    // Regler über DShot-Telemetrie
    let dshot_cases: [DshotValues; 3] = [
        DshotValues {
            erpm: 100,
            current: 200,
            temperature: 100,
            active: 1,
            has_temperature: 1,
            ..DshotValues::default()
        },
        // Temperatur ohne Temperatur-Bit zählt nicht
        DshotValues {
            erpm: 100,
            current: 0,
            temperature: 100,
            active: 1,
            has_temperature: 0,
            ..DshotValues::default()
        },
        // Keine Telemetrie: C liefert keine Daten
        DshotValues {
            erpm: 100,
            current: 200,
            temperature: 100,
            active: 0,
            has_temperature: 1,
            ..DshotValues::default()
        },
    ];
    for dshot in dshot_cases {
        for _ in 0..12 {
            let mut d = random_data(rng);
            base(&mut d);
            d.features &= !(1 << 27); // kein ESC-Sensor über Draht
            d.arming_flags |= arming_flag::ARMED;
            let at = step(rng, now);
            let v = scene(
                fc,
                rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    v.dshot_enabled = 1;
                    v.dshot[0] = dshot;
                    let disarmed = v.motor_disarmed;
                    v.motor[0] = disarmed + 100.0;
                },
            );
            check(fc, cfg, warnings, seen, &d, &v, "ESC über DShot");
        }
    }

    // Crashflip: aktiv und nur eingeschaltet
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::CRASHFLIP);
    for crash_flip in [true, false] {
        for _ in 0..12 {
            let mut d = random_data(rng);
            base(&mut d);
            d.boxes |= 1u64 << BOX_CRASH_FLIP;
            if !crash_flip {
                d.arming_flags &= !arming_flag::ARMED;
            }
            let at = step(rng, now);
            let v = scene(
                fc,
                rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    fc.write("core.c:crashFlipModeActive", crash_flip);
                },
            );
            check(fc, cfg, warnings, seen, &d, &v, "CRASHFLIP");
        }
    }

    // Startkontrolle: mit und ohne Lagesensor
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::LAUNCH_CONTROL);
    for with_acc in [true, false] {
        for _ in 0..12 {
            let mut d = random_data(rng);
            base(&mut d);
            if with_acc {
                d.sensors |= sensors::ACC;
                d.attitude[1] = 450;
            } else {
                d.sensors &= !sensors::ACC;
            }
            let at = step(rng, now);
            let v = scene(
                fc,
                rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    fc.write("core.c:launchControlState", 1u8);
                    v.pitch_trim = 0;
                },
            );
            check(fc, cfg, warnings, seen, &d, &v, "LAUNCH");
        }
    }

    // Empfang
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::RSSI;
        c.rssi_alarm = 100;
    });
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.rssi = 0;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "RSSI LOW");
    }
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::RSSI_DBM;
        c.rssi_dbm_alarm = 0;
    });
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |_| true,
            |fc, v| {
                quiet(fc, v);
                fc.write("rx.c:rssiDbm", -130i16);
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "RSSI DBM");
    }
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::RSNR;
        c.rsnr_alarm = 20;
    });
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |_| true,
            |fc, v| {
                quiet(fc, v);
                fc.write("rx.c:rsnr", -30i16);
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "RSNR LOW");
    }
    set_osd(fc, cfg, |c| {
        c.enabledWarnings = warning::LINK_QUALITY;
        c.link_quality_alarm = 100;
    });
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |_| true,
            |fc, v| {
                quiet(fc, v);
                fc.write("rx.c:linkQuality", 0u16);
                v.link_source = 1; // CRSF: Prozent gleich Rohwert
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "LINK QUALITY");
    }

    // Akku und Last
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::BATTERY_CRITICAL);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.battery.state = 2;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "LAND NOW");
    }
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::LOAD);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_disable_flags |= 1u32 << 11; // ARMING_DISABLED_LOAD
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "CPU OVERLOAD");
    }
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::BATTERY_WARNING);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.battery.state = 1;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "LOW BATTERY");
    }
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::OVER_CAP);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags |= arming_flag::ARMED;
        d.battery.capacity = 1000;
        d.battery.mah_drawn = 2000;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "OVER CAP");
    }
    set_osd(fc, cfg, |c| c.enabledWarnings = 0);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags = 0;
        d.battery.state = 0;
        d.battery.voltage = 100;
        d.battery.cell_count = 1;
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |_| true,
            |fc, v| {
                quiet(fc, v);
                v.used_mah = 1;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "BATTERY CONT");
    }
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::BATTERY_NOT_FULL);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.arming_flags = 0;
        d.battery.state = 0;
        d.battery.voltage = 100;
        d.battery.cell_count = 1;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "BATT < FULL");
    }

    // Sichtbarer Pieper
    set_osd(fc, cfg, |c| c.enabledWarnings = warning::VISUAL_BEEPER);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        let at = step(rng, now);
        let v = scene(
            fc,
            rng,
            &d,
            at,
            |_| true,
            |fc, v| {
                quiet(fc, v);
                v.visual_beeper = 1;
            },
        );
        check(fc, cfg, warnings, seen, &d, &v, "VISUAL BEEPER");
    }

    // Headfree (nicht über ein Bit schaltbar)
    set_osd(fc, cfg, |c| c.enabledWarnings = 0);
    for _ in 0..12 {
        let mut d = random_data(rng);
        base(&mut d);
        d.flight_mode_flags |= flight_mode::HEADFREE;
        let at = step(rng, now);
        let v = scene(fc, rng, &d, at, |_| true, quiet);
        check(fc, cfg, warnings, seen, &d, &v, "HEADFREE");
    }
}

/// 20000 zufällige Zustände in zeitlicher Folge, dazu die gezielten Fälle; am Ende muss
/// jeder Text ausser Kerntemperatur und Chirp mindestens zehnmal vorgekommen sein.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1344);
    // GPS-Rettung einrichten, damit C `gpsRescueIsConfigured()` wahr liefert (sonst ist
    // `rescue_configured` immer 0 und „RESCUE N/A“ wie „HEADING N/A“ auf beiden Seiten
    // unerreichbar). Die Prozedur 2 (FAILSAFE_PROCEDURE_GPS_RESCUE) überlebt das Laden nur
    // mit FEATURE_GPS und einem GPS-UART (config.c:275, 407). UART2 (52) ist frei, UART1 ist
    // der Empfänger, UART3 der Videosender.
    let (fc, mut cfg) = boot_osd(|cfg| {
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = 2;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
        cfg.get_mut::<GpsConfig>().gps_uart = 52;
    });
    let mut warnings = Warnings::new();
    let mut seen: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
    let mut now = 0u64;

    dedicated_cases(&fc, &mut cfg, &mut rng, &mut warnings, &mut seen, &mut now);

    for round in 0..20_000u32 {
        now = random_round(
            &fc,
            &mut cfg,
            &mut rng,
            &mut warnings,
            &mut seen,
            round,
            now,
        );
    }

    for text in EXPECTED {
        let count = seen.get(*text).copied().unwrap_or(0);
        assert!(
            count >= 10,
            "Text {:?} kam nur {count}-mal vor",
            String::from_utf8_lossy(text)
        );
    }
    // Familien mit variablem Inhalt
    for prefix in [
        b"ARM IN ".as_slice(),
        b"LAUNCH ".as_slice(),
        b"ESC".as_slice(),
    ] {
        let count: u32 = seen
            .iter()
            .filter(|(text, _)| text.starts_with(prefix))
            .map(|(_, count)| count)
            .sum();
        assert!(
            count >= 10,
            "Texte mit Präfix {:?} kamen nur {count}-mal vor",
            String::from_utf8_lossy(prefix)
        );
    }
}

/// Ein Lauf über den Überlauf der 32-Bit-Mikrosekunden: die Startsperren müssen
/// auch über den Sprung hinweg richtig weiterzählen.
#[test]
fn matches_c_time_overflow() {
    let mut rng = Rng::new(1345);
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut warnings = Warnings::new();
    let mut seen: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
    // Start kurz vor dem Überlauf von `micros()`
    let mut now = u64::from(u32::MAX) - 200_000;
    for round in 0..500u32 {
        now = random_round(
            &fc,
            &mut cfg,
            &mut rng,
            &mut warnings,
            &mut seen,
            round,
            now,
        );
    }
    assert!(
        now > u64::from(u32::MAX),
        "der Lauf muss über den Überlauf gehen"
    );
}

/// Kerntemperatur und Chirp hat der C-Vergleichsbau nicht; feste Texte ohne C.
#[test]
fn core_temperature_and_chirp() {
    let mut cfg = test_config();
    let d = FlightData::default();
    let mut warnings = Warnings::new();

    // Kerntemperatur, metrisch: `CORE z:  45` mit Einheit (z ist SYM_TEMPERATURE)
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.enabledWarnings = warning::CORE_TEMPERATURE;
        o.core_temp_alarm = 40;
        o.units = 1;
    }
    let v = Values {
        core_temperature: 45,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(e.text.as_bytes(), b"CORE z:  45\x0e".as_slice());
    assert_eq!(e.attr, severity::WARNING);
    assert_eq!(e.blink, Some(true));

    // Kerntemperatur, britisch-amerikanisch: umgerechnet und mit F
    cfg.get_mut::<OsdConfig>().units = 0;
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(e.text.as_bytes(), b"CORE z: 113\x0d".as_slice());

    // Unter dem Alarm und ohne Bit erscheint nichts
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.core_temp_alarm = 50;
        o.enabledWarnings = 0;
    }
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    assert!(!warnings.draw(&mut e, &input));
    assert!(e.text.is_empty());
    assert_eq!(e.attr, severity::NORMAL);
    assert_eq!(e.blink, Some(false));

    // Chirp: Anregung fertig
    let v = Values {
        chirp_repeat: 1,
        chirp_finished: 1,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(e.text.as_bytes(), b"CHIRP EXC FINISHED".as_slice());
    assert_eq!(e.attr, severity::INFO);
    assert_eq!(e.blink, Some(true));

    // Chirp: Serie fertig
    let v = Values {
        chirp_repeat: 3,
        chirp_current: 3,
        chirp_series_finished: 1,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(e.text.as_bytes(), b"CHIRP 3/3 FINISHED".as_slice());
    assert_eq!(e.blink, Some(true));

    // Chirp: eine Achse fertig, ohne Blinken
    for (axis, current, text) in [
        (0u8, 2u8, b"CHIRP R 1/3 DONE".as_slice()),
        (1, 2, b"CHIRP P 1/3 DONE".as_slice()),
        (2, 3, b"CHIRP Y 2/3 DONE".as_slice()),
    ] {
        let v = Values {
            chirp_repeat: 3,
            chirp_current: current,
            chirp_finished: 1,
            chirp_axis: axis,
            ..Values::default()
        };
        let input = osd_input(&cfg, &d, &v);
        let mut e = Element::new(item::WARNINGS, 0, 20, 10);
        assert!(!warnings.draw(&mut e, &input));
        assert_eq!(e.text.as_bytes(), text);
        assert_eq!(e.attr, severity::INFO);
        assert_eq!(e.blink, Some(false));
    }
}

/// Acht Motoren mit allen drei Alarmen: die mit '+' gekürzte Form. Ohne C, weil die
/// Testkonfiguration vier Motoren hat.
#[test]
fn esc_eight_motors() {
    let mut cfg = test_config();
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.enabledWarnings = warning::ESC_FAIL;
        o.esc_rpm_alarm = 30_000;
        o.esc_current_alarm = 10;
        o.esc_temp_alarm = 50;
    }
    let d = FlightData {
        features: 1 << 27, // FEATURE_ESC_SENSOR
        arming_flags: arming_flag::ARMED,
        motor_count: 8,
        esc: EscData {
            motor_poles: 14,
            motors: [EscReading {
                rpm: 100,
                current: 25_000,
                temperature: 100,
                ..EscReading::default()
            }; 8],
            ..EscData::default()
        },
        ..FlightData::default()
    };
    let v = Values {
        motor: [2047.0; 8],
        motor_disarmed: 0.0,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    let mut warnings = Warnings::new();
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(
        e.text.as_bytes(),
        b"ESC 1RCT 2RCT 3RCT 4RCT 5RCT+".as_slice()
    );
    assert_eq!(e.attr, severity::WARNING);
    assert_eq!(e.blink, Some(true));
}

/// Der Modellname mit `osd_craftname_msgs`: Text und Name gegen C.
#[test]
fn craft_name_matches_c() {
    const ORIGINAL: [u8; 17] = *b"ORIGINAL-NAME-423";
    let mut rng = Rng::new(1346);
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut warnings = Warnings::new();
    let mut now = 0u64;

    fn quiet(fc: &Fc, v: &mut Values) {
        fc.write("core.c:tryingToArm", 0i32);
        v.used_mah = 0;
        v.visual_beeper = 0;
    }

    let mut case = |what: &str,
                    bits: u32,
                    craftname_msgs: u8,
                    blink_state: bool,
                    blink_on: bool,
                    change: &dyn Fn(&mut FlightData),
                    after: &dyn Fn(&Fc, &mut Values)| {
        set_osd(&fc, &mut cfg, |c| {
            c.osd_craftname_msgs = craftname_msgs;
            c.enabledWarnings = bits;
        });
        set_pilot(&fc, &mut cfg, |p| p.craftName = ORIGINAL);
        fc.write("osd_elements.c:blinkState", blink_state);
        let mut d = random_data(&mut rng);
        d.flight_mode_flags &= !(flight_mode::GPS_RESCUE | flight_mode::HEADFREE);
        change(&mut d);
        now += 100_000;
        let v = scene(&fc, &mut rng, &d, now, |_| true, after);
        // C zeichnet; dabei landet der Text auch im Modellnamen
        let c = c_element(&fc, item::WARNINGS, false, 0, 20, 10).expect("C hat das Element");
        let pg = fc.pg(PG_PILOT).expect("Pilot-Konfiguration");
        // Rust
        let input = osd_input(&cfg, &d, &v);
        let mut e = Element::new(item::WARNINGS, 0, 20, 10);
        warnings.draw(&mut e, &input);
        let name = craft_name(&mut e, &input, blink_on);
        assert_eq!(e.text.as_bytes(), c.text.as_bytes(), "{what}: Text");
        match name {
            Some(name) => {
                assert_eq!(name.as_slice(), &pg[..15], "{what}: Modellname");
                assert_eq!(&pg[15..17], &ORIGINAL[15..17], "{what}: Bytes dahinter");
            }
            None => assert_eq!(
                &pg[..ORIGINAL.len()],
                ORIGINAL.as_slice(),
                "{what}: Name bleibt"
            ),
        }
    };

    // Warnung steht, Blinken aus: der Warnungstext bleibt und wird zum Modellnamen
    case(
        "Warnung, Blinken aus",
        warning::FAIL_SAFE,
        1,
        false,
        false,
        &|d: &mut FlightData| d.failsafe_active = 1,
        &quiet,
    );
    // Warnung steht, Blinken an: LQ und RSSI ersetzen den Text (CRSF)
    case(
        "Warnung, Blinken an",
        warning::FAIL_SAFE,
        1,
        true,
        true,
        &|d: &mut FlightData| d.failsafe_active = 1,
        &|fc: &Fc, v: &mut Values| {
            quiet(fc, v);
            fc.write("rx.c:linkQuality", 98u16);
            fc.write("rx.c:rfMode", 4u8);
            fc.write("rx.c:rssiDbm", -87i16);
            v.link_source = 1; // CRSF
        },
    );
    // Keine Warnung: LQ und RSSI füllen den leeren Text, Quelle Ghost
    case(
        "keine Warnung, Ghost",
        0,
        1,
        false,
        false,
        &|_: &mut FlightData| {},
        &|fc: &Fc, v: &mut Values| {
            quiet(fc, v);
            fc.write("rx.c:linkQuality", 7u16);
            fc.write("rx.c:rssiDbm", -100i16);
            v.link_source = 2; // Ghost
        },
    );
    // Keine Warnung, keine Quelle: einstellige Güte, über 9 wird zu 9 gekürzt
    case(
        "keine Warnung, ohne Quelle",
        0,
        1,
        false,
        false,
        &|_: &mut FlightData| {},
        &|fc: &Fc, v: &mut Values| {
            quiet(fc, v);
            fc.write("rx.c:linkQuality", 1023u16);
            v.link_source = 0;
        },
    );
    // Mit MAVLink als Quelle ebenso der else-Zweig
    case(
        "keine Warnung, MAVLink",
        0,
        1,
        true,
        true,
        &|_: &mut FlightData| {},
        &|fc: &Fc, v: &mut Values| {
            quiet(fc, v);
            fc.write("rx.c:linkQuality", 512u16);
            v.link_source = 3;
        },
    );
    // Ohne `osd_craftname_msgs` bleibt alles unverändert
    case(
        "ohne craftname msgs",
        warning::FAIL_SAFE,
        0,
        true,
        true,
        &|d: &mut FlightData| d.failsafe_active = 1,
        &quiet,
    );
}

/// Negative Roh-Drehzahlen: C wandelt `int16_t` in `uint32_t`, der Wert wird riesig
/// und der Drehzahlaralarm bleibt aus. Gegen C geprüft, über Draht und über DShot.
#[test]
fn esc_negative_rpm_matches_c() {
    let mut rng = Rng::new(1347);
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut warnings = Warnings::new();
    let mut seen: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
    let mut now = 0u64;
    let step = |rng: &mut Rng, now: &mut u64| -> u64 {
        *now += u64::from(1 + rng.next_u32() % 700) * 1000;
        *now
    };
    let quiet = |fc: &Fc, v: &mut Values| {
        fc.write("core.c:tryingToArm", 0i32);
        v.used_mah = 0;
    };
    set_osd(&fc, &mut cfg, |c| {
        c.enabledWarnings = warning::ESC_FAIL;
        c.esc_rpm_alarm = 30_000;
        c.esc_current_alarm = 10;
        c.esc_temp_alarm = 50;
    });
    let reading = |rpm: i16, current: i32, temperature: u8| EscReading {
        rpm,
        current,
        temperature,
        ..EscReading::default()
    };
    let none = EscReading::default();
    // Negative Drehzahl mit Strom- und Temperaturalarm: nur "ESC 1CT"
    let esc_cases: [([EscReading; 4], usize); 3] = [
        ([reading(-1, 25_000, 100), none, none, none], 1),
        ([reading(-32768, 0, 0), none, none, none], 1),
        ([reading(-1, 0, 0), none, none, none], 1),
    ];
    for (motors, active) in esc_cases {
        for _ in 0..12 {
            let mut d = random_data(&mut rng);
            d.features |= 1 << 27; // FEATURE_ESC_SENSOR
            d.arming_flags |= arming_flag::ARMED;
            d.esc.motor_poles = 14;
            d.esc.motors = [EscReading::default(); 8];
            d.esc.motors[..4].copy_from_slice(&motors);
            let at = step(&mut rng, &mut now);
            let v = scene(
                &fc,
                &mut rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    v.dshot_enabled = 0;
                    let disarmed = v.motor_disarmed;
                    for motor in v.motor.iter_mut().take(active) {
                        *motor = disarmed + 100.0;
                    }
                },
            );
            check(
                &fc,
                &cfg,
                &mut warnings,
                &mut seen,
                &d,
                &v,
                "ESC negative rpm",
            );
        }
    }
    // DShot: negative Roh-Drehzahl ebenso, Strom und Temperatur zählen weiter
    let dshot_cases: [DshotValues; 2] = [
        DshotValues {
            erpm: -1,
            current: 200,
            temperature: 100,
            active: 1,
            has_temperature: 1,
            ..DshotValues::default()
        },
        DshotValues {
            erpm: -32768,
            current: 0,
            temperature: 0,
            active: 1,
            has_temperature: 1,
            ..DshotValues::default()
        },
    ];
    for dshot in dshot_cases {
        for _ in 0..12 {
            let mut d = random_data(&mut rng);
            d.features &= !(1 << 27); // kein ESC-Sensor über Draht
            d.arming_flags |= arming_flag::ARMED;
            let at = step(&mut rng, &mut now);
            let v = scene(
                &fc,
                &mut rng,
                &d,
                at,
                |_| true,
                |fc, v| {
                    quiet(fc, v);
                    v.dshot_enabled = 1;
                    v.dshot[0] = dshot;
                    let disarmed = v.motor_disarmed;
                    v.motor[0] = disarmed + 100.0;
                },
            );
            check(
                &fc,
                &cfg,
                &mut warnings,
                &mut seen,
                &d,
                &v,
                "DShot negative erpm",
            );
        }
    }
}

/// Die `+`-Grenze bei genau `OSD_WARNINGS_MAX_SIZE` (31): fünfe Motoren mit "RCT"
/// ergeben 28 Zeichen, der sechste mit nur "R" braucht 3 und trifft 31 genau.
/// C hängt dann ein `+` an statt den Motor anzufügen.
#[test]
fn esc_plus_boundary_at_31() {
    let mut cfg = test_config();
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.enabledWarnings = warning::ESC_FAIL;
        o.esc_rpm_alarm = 30_000;
        o.esc_current_alarm = 10;
        o.esc_temp_alarm = 50;
    }
    let d = FlightData {
        features: 1 << 27, // FEATURE_ESC_SENSOR
        arming_flags: arming_flag::ARMED,
        motor_count: 8,
        esc: EscData {
            motor_poles: 14,
            motors: [
                EscReading {
                    rpm: 100,
                    current: 25_000,
                    temperature: 100,
                    ..EscReading::default()
                },
                EscReading {
                    rpm: 100,
                    current: 25_000,
                    temperature: 100,
                    ..EscReading::default()
                },
                EscReading {
                    rpm: 100,
                    current: 25_000,
                    temperature: 100,
                    ..EscReading::default()
                },
                EscReading {
                    rpm: 100,
                    current: 25_000,
                    temperature: 100,
                    ..EscReading::default()
                },
                EscReading {
                    rpm: 100,
                    current: 25_000,
                    temperature: 100,
                    ..EscReading::default()
                },
                EscReading {
                    rpm: 100,
                    ..EscReading::default()
                },
                EscReading::default(),
                EscReading::default(),
            ],
            ..EscData::default()
        },
        ..FlightData::default()
    };
    let v = Values {
        motor: [2047.0; 8],
        motor_disarmed: 0.0,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::WARNINGS, 0, 20, 10);
    let mut warnings = Warnings::new();
    assert!(!warnings.draw(&mut e, &input));
    assert_eq!(
        e.text.as_bytes(),
        b"ESC 1RCT 2RCT 3RCT 4RCT 5RCT+".as_slice()
    );
    assert_eq!(e.attr, severity::WARNING);
    assert_eq!(e.blink, Some(true));
}
