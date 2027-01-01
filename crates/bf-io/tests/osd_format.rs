// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Textformate aus `bf_io::osd::format` mit den C-Funktionen des Originals.
mod common;
use common::osd::*;

use bf_io::osd::{format, symbol, Text};
use bf_oracle::Rng;
use common::apply;
use std::ffi::{c_char, CStr};

/// Zufallswert in `[lo, hi]`; die Grenzen und die 0 kommen gehäuft vor.
fn rand_range(rng: &mut Rng, lo: i32, hi: i32) -> i32 {
    match rng.next_u32() % 8 {
        0 => lo,
        1 => hi,
        2 if lo <= 0 && hi >= 0 => 0,
        _ => lo + ((u64::from(rng.next_u32()) * (hi - lo + 1) as u64) >> 32) as i32,
    }
}

/// Vergleicht einen Rust-Text mit dem, den eine C-Funktion nach `char *` schreibt.
fn assert_text(rust: &Text, c: &Text, what: &str) {
    assert_eq!(rust.as_bytes(), c.as_bytes(), "{what}");
}

#[test]
fn float_matches_c() {
    let (fc, _cfg) = boot_osd(|_| {});
    // SAFETY: `int osdPrintFloat(char *, char, float, char *, unsigned, bool, char)`, osd.c:240
    let c_print = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, u8, f32, *const c_char, u32, bool, u8) -> i32>(
            "osdPrintFloat",
        )
    };
    let fmts: [(&str, &CStr); 5] = [
        ("", c""),
        ("%3u", c"%3u"),
        (" -%u", c" -%u"),
        ("-%2u", c"-%2u"),
        (" %02u", c" %02u"),
    ];
    let frames = [
        (0u8, 0u8),
        (symbol::ALTITUDE, symbol::VOLT),
        (b'-', b' '),
        (symbol::LAT, 0),
    ];
    let mut rng = Rng::new(11);
    let check = |value: f32,
                 decimals: u32,
                 round: bool,
                 fmt: (&str, &CStr),
                 lead: u8,
                 trail: u8| {
        let mut t = Text::new();
        format::float(&mut t, lead, value, fmt.0, decimals, round, trail);
        let c = c_text(|p| {
            unsafe { c_print(p, lead, value, fmt.1.as_ptr(), decimals, round, trail) };
        });
        assert_text(
            &t,
            &c,
            &format!(
                "float value={value:?} decimals={decimals} round={round} fmt={:?} lead={lead:#04x} trail={trail:#04x}",
                fmt.0
            ),
        );
    };
    // Genau an den Rundungsgrenzen, auch mit Vorzeichen und -0.0
    for value in [
        0.0f32, -0.0, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.05, -0.05, 0.005, -0.005, 0.4999, -0.4999,
        99.995, -99.995,
    ] {
        for decimals in 0..4 {
            for round in [false, true] {
                for (lead, trail) in frames {
                    check(value, decimals, round, fmts[0], lead, trail);
                }
            }
        }
    }
    // 20000 zufällige Aufrufe: grosse Werte und solche knapp um 0
    for i in 0..20_000 {
        let value = if i % 2 == 0 {
            rng.f32_range(-100_000.0, 100_000.0)
        } else {
            rng.f32_range(-2.0, 2.0)
        };
        let decimals = rng.next_u32() % 4;
        let round = rng.next_u32().is_multiple_of(2);
        let fmt = fmts[(rng.next_u32() % fmts.len() as u32) as usize];
        let (lead, trail) = frames[(rng.next_u32() % frames.len() as u32) as usize];
        check(value, decimals, round, fmt, lead, trail);
    }
}

#[test]
fn units_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: Signaturen aus osd_elements.c:345,661,674,688,702,713,724
    let (c_meters, c_meters_sym, c_speed, c_speed_sym, c_vario_sym, c_temp, c_temp_sym) = unsafe {
        (
            fc.func::<unsafe extern "C" fn(i32) -> f32>("osdGetMetersToSelectedUnit"),
            fc.func::<unsafe extern "C" fn() -> u8>("osdGetMetersToSelectedUnitSymbol"),
            fc.func::<unsafe extern "C" fn(i32) -> i32>("osdGetSpeedToSelectedUnit"),
            fc.func::<unsafe extern "C" fn() -> u8>("osdGetSpeedToSelectedUnitSymbol"),
            fc.func::<unsafe extern "C" fn() -> u8>(
                "osd_elements.c:osdGetVarioToSelectedUnitSymbol",
            ),
            fc.func::<unsafe extern "C" fn(i32) -> i32>("osdConvertTemperatureToSelectedUnit"),
            fc.func::<unsafe extern "C" fn() -> u8>("osdGetTemperatureSymbolForSelectedUnit"),
        )
    };
    let mut rng = Rng::new(12);
    let (d, v) = random_scene(&fc, &mut rng);
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        let input = osd_input(&cfg, &d, &v);
        for _ in 0..2000 {
            let m = rand_range(&mut rng, -100_000, 1_000_000);
            assert_eq!(
                format::meters(&input, m).to_bits(),
                unsafe { c_meters(m) }.to_bits(),
                "meters {m} units {units}"
            );
            assert_eq!(
                format::meters_symbol(&input),
                unsafe { c_meters_sym() },
                "meters_symbol units {units}"
            );
            let s = rand_range(&mut rng, -100_000, 100_000);
            assert_eq!(
                format::speed(&input, s),
                unsafe { c_speed(s) },
                "speed {s} units {units}"
            );
            assert_eq!(
                format::speed_symbol(&input),
                unsafe { c_speed_sym() },
                "speed_symbol units {units}"
            );
            assert_eq!(
                format::vario_symbol(&input),
                unsafe { c_vario_sym() },
                "vario_symbol units {units}"
            );
            let t = rand_range(&mut rng, -10_000, 10_000);
            assert_eq!(
                format::temperature(&input, t),
                unsafe { c_temp(t) },
                "temperature {t} units {units}"
            );
            assert_eq!(
                format::temperature_symbol(&input),
                unsafe { c_temp_sym() },
                "temperature_symbol units {units}"
            );
        }
    }
}

#[test]
fn distance_matches_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `void osdFormatDistanceString(char *, int, char)`, osd_elements.c:465
    let c_distance =
        unsafe { fc.func::<unsafe extern "C" fn(*mut u8, i32, u8)>("osdFormatDistanceString") };
    let mut rng = Rng::new(13);
    let (d, v) = random_scene(&fc, &mut rng);
    let fixed = [0, 999, 1000, 1609, 1610, 9999, 10000, 65535];
    let leads = [0u8, symbol::TOTAL_DISTANCE, b' '];
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        let input = osd_input(&cfg, &d, &v);
        for round in 0..2008 {
            let meters = if round < fixed.len() {
                fixed[round]
            } else {
                rand_range(&mut rng, -100_000, 10_000_000)
            };
            for lead in leads {
                let mut t = Text::new();
                format::distance(&mut t, &input, meters, lead);
                let c = c_text(|p| {
                    unsafe { c_distance(p, meters, lead) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("distance {meters} units {units} lead {lead:#04x}"),
                );
            }
        }
    }
}

#[test]
fn altitude_and_coordinate_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `static void osdFormatAltitudeString(char *, int32_t, osdElementType_e)`, osd_elements.c:355
    let c_altitude = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, i32, u32)>("osd_elements.c:osdFormatAltitudeString")
    };
    // SAFETY: `static void osdFormatCoordinate(char *, gpsCoordinateType_e, osdElementType_e)`, osd_elements.c:380
    let c_coordinate = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, u32, u32)>("osd_elements.c:osdFormatCoordinate")
    };
    let mut rng = Rng::new(14);
    for round in 0..2000 {
        if round % 7 == 0 {
            let units = (rng.next_u32() % 3) as u8;
            set_osd(&fc, &mut cfg, |c| c.units = units);
        }
        let (d, v) = random_scene(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        for kind in 0..4u8 {
            let mut t = Text::new();
            format::altitude(&mut t, &input, d.altitude_cm, kind);
            let c = c_text(|p| {
                unsafe { c_altitude(p, d.altitude_cm, u32::from(kind)) };
            });
            assert_text(&t, &c, &format!("altitude kind {kind} round {round}"));
        }
        // kind 3 ist der Open Location Code, der erst später folgt
        for kind in 0..3u8 {
            for longitude in [false, true] {
                let mut t = Text::new();
                format::coordinate(&mut t, &input, longitude, kind);
                let c = c_text(|p| {
                    unsafe { c_coordinate(p, u32::from(longitude), u32::from(kind)) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("coordinate kind {kind} longitude {longitude} round {round}"),
                );
            }
        }
    }
}

#[test]
fn time_and_timer_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `void osdFormatTime(char *, osd_timer_precision_e, timeUs_t)`, osd_elements.c:544
    let c_time = unsafe { fc.func::<unsafe extern "C" fn(*mut u8, u32, u32)>("osdFormatTime") };
    // SAFETY: `void osdFormatTimer(char *, bool, bool, int)`, osd_elements.c:607
    let c_timer =
        unsafe { fc.func::<unsafe extern "C" fn(*mut u8, bool, bool, i32)>("osdFormatTimer") };
    // SAFETY: `static timeUs_t osdGetTimerValue(osd_timer_source_e)`, osd_elements.c:587
    let c_timer_value =
        unsafe { fc.func::<unsafe extern "C" fn(u32) -> u32>("osd_elements.c:osdGetTimerValue") };
    let mut rng = Rng::new(15);

    // 5000 Werte bis u32::MAX in allen Genauigkeiten, auch im default-Zweig von C
    for i in 0..5000u32 {
        let us = match i % 5 {
            0 => 0,
            1 => u32::MAX,
            _ => rng.next_u32(),
        };
        for precision in [0u8, 1, 2, 3, 255] {
            let mut t = Text::new();
            format::time(&mut t, precision, us);
            let c = c_text(|p| {
                unsafe { c_time(p, u32::from(precision), us) };
            });
            assert_text(&t, &c, &format!("time {us} precision {precision}"));
        }
    }

    // Quellen 0 bis 5 (5 ist der default-Zweig), beide Zähler, alle Genauigkeiten
    for index in 0..2usize {
        for source in 0..6u8 {
            for precision in 0..3u8 {
                let timer = u16::from(source) | (u16::from(precision) << 4);
                set_osd(&fc, &mut cfg, |c| c.timers[index] = timer);
                let (d, v) = random_scene(&fc, &mut rng);
                let input = osd_input(&cfg, &d, &v);
                assert_eq!(
                    format::timer_value(&input, source),
                    unsafe { c_timer_value(u32::from(source)) },
                    "timer_value source {source}"
                );
                for show_symbol in [false, true] {
                    for use_precision in [false, true] {
                        let mut t = Text::new();
                        format::timer(&mut t, &input, show_symbol, use_precision, index);
                        let c = c_text(|p| {
                            unsafe { c_timer(p, show_symbol, use_precision, index as i32) };
                        });
                        assert_text(
                            &t,
                            &c,
                            &format!(
                                "timer index {index} source {source} precision {precision} show {show_symbol} use {use_precision}"
                            ),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn direction_matches_c() {
    let (fc, _cfg) = boot_osd(|_| {});
    // SAFETY: `static uint8_t osdGetHeadingIntoDiscreteDirections(int, unsigned)`, osd_elements.c:630
    let c_direction = unsafe {
        fc.func::<unsafe extern "C" fn(i32, u32) -> u8>(
            "osd_elements.c:osdGetHeadingIntoDiscreteDirections",
        )
    };
    // SAFETY: `uint8_t osdGetDirectionSymbolFromHeading(int)`, osd_elements.c:644
    let c_symbol =
        unsafe { fc.func::<unsafe extern "C" fn(i32) -> u8>("osdGetDirectionSymbolFromHeading") };
    for heading in -720..=720 {
        assert_eq!(
            format::direction(heading, 16),
            unsafe { c_direction(heading, 16) },
            "direction {heading}"
        );
        assert_eq!(
            format::direction_symbol(heading),
            unsafe { c_symbol(heading) },
            "direction_symbol {heading}"
        );
    }
}

#[test]
fn float_conversion_extremes_match_c() {
    let (fc, _cfg) = boot_osd(|_| {});
    // SAFETY: `int osdPrintFloat(char *, char, float, char *, unsigned, bool, char)`, osd.c:240
    let c_print = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, u8, f32, *const c_char, u32, bool, u8) -> i32>(
            "osdPrintFloat",
        )
    };
    // Ausserhalb von i32 begrenzt der Chip wie `as i32`; der PC-Vergleichsbau rechnet dort anders.
    for (value, want) in [
        (f32::NAN, "0"),
        (3.0e9, "2147483647"),
        (f32::INFINITY, "2147483647"),
    ] {
        for round in [false, true] {
            let mut t = Text::new();
            format::float(&mut t, 0, value, "", 0, round, 0);
            assert_eq!(t.as_bytes(), want.as_bytes(), "{value:?}");
        }
    }
    let values = [2.0e6f32, -2.0e6, 2147483.0, -2147483.0, 1.0e6, -1.0e6];
    for value in values {
        for decimals in 0..4u32 {
            for round in [false, true] {
                let mut t = Text::new();
                format::float(&mut t, 0, value, "", decimals, round, 0);
                let c = c_text(|p| {
                    unsafe { c_print(p, 0, value, c"".as_ptr(), decimals, round, 0) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("float extreme value={value:?} decimals={decimals} round={round}"),
                );
            }
        }
    }
    // Dezimalstellen 4 bis 9: `mask[7]` in C reicht hier, der Multiplikator passt in i32.
    for value in [0.5f32, -0.5, 1.234567, -1.234567, 0.0, 2.0] {
        for decimals in 4..10u32 {
            for round in [false, true] {
                let mut t = Text::new();
                format::float(&mut t, 0, value, "", decimals, round, 0);
                let c = c_text(|p| {
                    unsafe { c_print(p, 0, value, c"".as_ptr(), decimals, round, 0) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("float decimals value={value:?} decimals={decimals} round={round}"),
                );
            }
        }
    }
}

#[test]
fn temperature_extremes_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `int osdConvertTemperatureToSelectedUnit(int)`, osd_elements.c:345
    let c_temp = unsafe {
        fc.func::<unsafe extern "C" fn(i32) -> i32>("osdConvertTemperatureToSelectedUnit")
    };
    let (d, v) = random_scene(&fc, &mut Rng::new(18));
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        let input = osd_input(&cfg, &d, &v);
        for t in [1_100_000_000, -1_100_000_000, 100_000_000, -100_000_000] {
            assert_eq!(
                format::temperature(&input, t),
                unsafe { c_temp(t) },
                "temperature extreme {t} units {units}"
            );
        }
    }
}

#[test]
fn altitude_asl_extremes_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `static void osdFormatAltitudeString(char *, int32_t, osdElementType_e)`, osd_elements.c:355
    let c_altitude = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, i32, u32)>("osd_elements.c:osdFormatAltitudeString")
    };
    let (mut d, v) = random_scene(&fc, &mut Rng::new(19));
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        for alt in [
            2_147_483_520,
            i32::MIN,
            16_777_216,
            16_777_217,
            -16_777_217,
            100_000_000,
            -100_000_000,
        ] {
            d.altitude_cm = alt;
            d.gps.alt_cm = alt;
            apply(&fc, &d);
            let input = osd_input(&cfg, &d, &v);
            for kind in 0..4u8 {
                let mut t = Text::new();
                format::altitude(&mut t, &input, alt, kind);
                let c = c_text(|p| {
                    unsafe { c_altitude(p, alt, u32::from(kind)) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("altitude extreme alt {alt} kind {kind} units {units}"),
                );
            }
        }
    }
}

#[test]
fn coordinate_extremes_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `static void osdFormatCoordinate(char *, gpsCoordinateType_e, osdElementType_e)`, osd_elements.c:380
    let c_coordinate = unsafe {
        fc.func::<unsafe extern "C" fn(*mut u8, u32, u32)>("osd_elements.c:osdFormatCoordinate")
    };
    let (mut d, v) = random_scene(&fc, &mut Rng::new(20));
    d.state_flags |= 1 << 2; // GPS_FIX_EVER
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        for coord in [
            i32::MAX,
            i32::MIN,
            900_000_000,
            -900_000_000,
            10_000_000,
            -10_000_000,
            9_999_999,
            -9_999_999,
            1,
            -1,
            0,
        ] {
            d.gps.lat = coord;
            d.gps.lon = coord;
            apply(&fc, &d);
            let input = osd_input(&cfg, &d, &v);
            for kind in 0..3u8 {
                for longitude in [false, true] {
                    let mut t = Text::new();
                    format::coordinate(&mut t, &input, longitude, kind);
                    let c = c_text(|p| {
                        unsafe { c_coordinate(p, u32::from(longitude), u32::from(kind)) };
                    });
                    assert_text(
                        &t,
                        &c,
                        &format!("coordinate extreme coord {coord} kind {kind} longitude {longitude} units {units}"),
                    );
                }
            }
        }
    }
}

#[test]
fn direction_extremes_match_c() {
    let (fc, _cfg) = boot_osd(|_| {});
    // SAFETY: `static uint8_t osdGetHeadingIntoDiscreteDirections(int, unsigned)`, osd_elements.c:630
    let c_direction = unsafe {
        fc.func::<unsafe extern "C" fn(i32, u32) -> u8>(
            "osd_elements.c:osdGetHeadingIntoDiscreteDirections",
        )
    };
    // SAFETY: `uint8_t osdGetDirectionSymbolFromHeading(int)`, osd_elements.c:644
    let c_symbol =
        unsafe { fc.func::<unsafe extern "C" fn(i32) -> u8>("osdGetDirectionSymbolFromHeading") };
    for heading in [
        i32::MAX,
        i32::MIN,
        -360,
        -361,
        -720,
        360,
        720,
        1000,
        -1000,
        0,
        359,
    ] {
        for directions in [1u32, 2, 3, 4, 16, 255, 256, 360, 1000] {
            assert_eq!(
                format::direction(heading, directions),
                unsafe { c_direction(heading, directions) },
                "direction extreme heading {heading} directions {directions}"
            );
        }
        assert_eq!(
            format::direction_symbol(heading),
            unsafe { c_symbol(heading) },
            "direction_symbol extreme heading {heading}"
        );
    }
}

#[test]
fn speed_extremes_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `int32_t osdGetSpeedToSelectedUnit(int32_t)`, osd_elements.c:688
    let c_speed =
        unsafe { fc.func::<unsafe extern "C" fn(i32) -> i32>("osdGetSpeedToSelectedUnit") };
    let (d, v) = random_scene(&fc, &mut Rng::new(21));
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        let input = osd_input(&cfg, &d, &v);
        for cm_s in [
            i32::MAX,
            i32::MIN,
            1_000_000_000,
            -1_000_000_000,
            5080,
            -5080,
        ] {
            assert_eq!(
                format::speed(&input, cm_s),
                unsafe { c_speed(cm_s) },
                "speed extreme {cm_s} units {units}"
            );
        }
    }
}

#[test]
fn distance_extremes_match_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `void osdFormatDistanceString(char *, int, char)`, osd_elements.c:465
    let c_distance =
        unsafe { fc.func::<unsafe extern "C" fn(*mut u8, i32, u8)>("osdFormatDistanceString") };
    let (d, v) = random_scene(&fc, &mut Rng::new(22));
    for units in 0..3u8 {
        set_osd(&fc, &mut cfg, |c| c.units = units);
        let input = osd_input(&cfg, &d, &v);
        for meters in [
            i32::MAX,
            i32::MIN,
            1_000_000_000,
            -1_000_000_000,
            5280,
            -5280,
            1000,
            -1000,
        ] {
            for lead in [0u8, symbol::TOTAL_DISTANCE] {
                let mut t = Text::new();
                format::distance(&mut t, &input, meters, lead);
                let c = c_text(|p| {
                    unsafe { c_distance(p, meters, lead) };
                });
                assert_text(
                    &t,
                    &c,
                    &format!("distance extreme {meters} units {units} lead {lead:#04x}"),
                );
            }
        }
    }
}

#[test]
fn battery_symbol_matches_c() {
    let (fc, cfg) = boot_osd(|_| {});
    // SAFETY: `static char osdGetBatterySymbol(int)`, osd_elements.c:619
    let c_battery =
        unsafe { fc.func::<unsafe extern "C" fn(i32) -> u8>("osd_elements.c:osdGetBatterySymbol") };
    let mut rng = Rng::new(17);
    let (d, v) = random_scene(&fc, &mut rng);
    let mut d = d;
    for state in 0..5u8 {
        // Grenzspannungen: normal, zufällig, vertauscht. Gleiche Werte lassen C in
        // `scaleRange` durch 0 teilen, das prüft der Test nicht gegen C.
        let (min, max) = match rng.next_u32() % 3 {
            0 => (330u16, 430u16),
            1 => (
                300 + (rng.next_u32() % 100) as u16,
                400 + (rng.next_u32() % 100) as u16,
            ),
            _ => (430, 330),
        };
        d.battery.state = state;
        d.battery.vbat_min_cell = min;
        d.battery.vbat_max_cell = max;
        apply(&fc, &d);
        let input = osd_input(&cfg, &d, &v);
        for cell in 0..=500i32 {
            assert_eq!(
                format::battery_symbol(&input, cell),
                unsafe { c_battery(cell) },
                "battery_symbol state {state} min {min} max {max} cell {cell}"
            );
        }
    }
}
