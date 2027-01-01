// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{BlackboxConfig, GpsConfig};
use bf_config::pg::find;
use bf_config::view::PgView;
use bf_io::blackbox::encoding::{signed_vb, unsigned_vb};
use bf_io::blackbox::frames::{Frames, Layout};
use bf_io::blackbox::{condition, field, Conditions, MainState, SlowState};
use bf_io::data::GpsData;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::blackbox::{boot, c_main_state, CMainState};
use common::{apply, assert_bytes, random_data, PORT};
use std::mem::size_of;

/// Zufallswert mit häufigen Grenzwerten, wie in `common::random_data`.
fn pick(rng: &mut Rng, lo: i64, hi: i64) -> i64 {
    match rng.next_u32() % 8 {
        0 => lo,
        1 => hi,
        2 if lo <= 0 && hi >= 0 => 0,
        _ => lo + ((u64::from(rng.next_u32()) * (hi - lo + 1) as u64) >> 32) as i64,
    }
}

fn next_u64(rng: &mut Rng) -> u64 {
    u64::from(rng.next_u32()) | u64::from(rng.next_u32()) << 32
}

fn i16_array<const N: usize>(rng: &mut Rng, lo: i64, hi: i64) -> [i16; N] {
    core::array::from_fn(|_| pick(rng, lo, hi) as i16)
}

fn i32_array<const N: usize>(rng: &mut Rng, lo: i64, hi: i64) -> [i32; N] {
    core::array::from_fn(|_| pick(rng, lo, hi) as i32)
}

/// Zufälliger Messpunkt; `small`: alle Werte um null (±3), sonst über den ganzen Bereich.
fn random_state(rng: &mut Rng, small: bool) -> MainState {
    let (s16lo, s16hi) = if small { (-3, 3) } else { (-32768, 32767) };
    let (s32lo, s32hi) = if small {
        (-3, 3)
    } else {
        (i64::from(i32::MIN), i64::from(i32::MAX))
    };
    let (u16hi, u32hi) = if small {
        (3, 3)
    } else {
        (65535, i64::from(u32::MAX))
    };
    MainState {
        time: pick(rng, 0, u32hi) as u32,
        pid_p: i32_array(rng, s32lo, s32hi),
        pid_i: i32_array(rng, s32lo, s32hi),
        pid_d: i32_array(rng, s32lo, s32hi),
        pid_f: i32_array(rng, s32lo, s32hi),
        // USE_WING entfällt; weder C noch Rust schreiben die S-Anteile
        pid_s: i32_array(rng, s32lo, s32hi),
        rc_command: i16_array(rng, s16lo, s16hi),
        setpoint: i16_array(rng, s16lo, s16hi),
        gyro: i16_array(rng, s16lo, s16hi),
        gyro_unfiltered: i16_array(rng, s16lo, s16hi),
        acc: i16_array(rng, s16lo, s16hi),
        quaternion: i16_array(rng, s16lo, s16hi),
        debug: i16_array(rng, s16lo, s16hi),
        motor: i16_array(rng, s16lo, s16hi),
        servo: i16_array(rng, s16lo, s16hi),
        erpm: i16_array(rng, s16lo, s16hi),
        vbat: pick(rng, 0, u16hi) as u16,
        amperage: pick(rng, s32lo, s32hi) as i32,
        baro_alt: pick(rng, s32lo, s32hi) as i32,
        mag: i16_array(rng, s16lo, s16hi),
        rssi: pick(rng, 0, u16hi) as u16,
        surface: pick(rng, s32lo, s32hi) as i32,
    }
}

/// Schreibt den Messpunkt an die Stelle, auf die C `blackboxHistory[0]` zeigt.
fn write_c_state(fc: &Fc, state: &MainState) {
    let bytes = c_main_state(state);
    let addr: usize = fc.read("blackbox.c:blackboxHistory");
    // SAFETY: `addr` ist ein Platz im `blackboxHistoryRing`; `c_main_state` liefert genau
    // die Grösse des C-`blackboxMainState_t`.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len()) };
}

/// 3000 Folgen zu je 1 I- und 5 P-Rahmen gegen C; zweiter Durchgang mit Motorzahl 1 bis 8.
#[test]
fn i_p_frames_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    // Öffnet die Schnittstelle selbst; ein zweites `blackboxStart` schlüge fehl.
    fc.call("blackbox.c:blackboxStart");
    fc.serial_tx(PORT);
    let bb_idx = find(BlackboxConfig::PGN).unwrap();
    let mut frames = Frames::new();
    frames.start();

    for pass in 0..2 {
        // Gleicher Startwert: beide Durchgänge prüfen dieselben Folgen.
        let rng = &mut Rng::new(0x5EED);
        for seq in 0..3000u32 {
            let motor_count = if pass == 0 { 4 } else { 1 + (seq % 8) as u8 };
            let small = rng.next_u32() & 1 == 0;
            let cond = match rng.next_u32() % 16 {
                0 => u64::MAX, // alle Bedingungen
                1 => 0,        // keine
                _ => next_u64(rng),
            };

            let states: [MainState; 6] = core::array::from_fn(|_| random_state(rng, small));
            // `motor[0]` nie unter `motor_output_low`: Der PC-Build von C wandelt negative
            // float-Werte bei `motor[0] - getMotorOutputLow()` anders um als Board und Rust.
            let min_motor0 = states.iter().fold(f32::INFINITY, |m, s| {
                let v = f32::from(s.motor[0]);
                if v < m {
                    v
                } else {
                    m
                }
            });
            let low = match rng.next_u32() % 4 {
                0 => min_motor0, // Differenz genau 0
                _ => min_motor0 - rng.f32_range(0.0, 5000.0),
            };
            let vbat_reference = pick(rng, 0, 65535) as u16;
            let iteration = rng.next_u32();

            fc.write("blackbox.c:blackboxConditionCache", cond);
            fc.write("blackbox.c:vbatReference", vbat_reference);
            fc.set_field("mixerRuntime.motorCount", f64::from(motor_count));
            fc.set_field("mixerRuntime.motorOutputLow", f64::from(low));
            // C fragt die Feldgruppe Motoren über `fields_disabled_mask` ab, Rust über die
            // Bedingung AT_LEAST_MOTORS_1; beide müssen übereinstimmen. RPM bleibt an.
            cfg.get_mut::<BlackboxConfig>().fields_disabled_mask =
                if cond >> condition::AT_LEAST_MOTORS_1 & 1 != 0 {
                    0
                } else {
                    1u32 << field::MOTOR
                };
            assert!(fc.set_pg(BlackboxConfig::PGN, cfg.bytes(bb_idx)));

            let layout = Layout {
                conditions: Conditions(cond),
                motor_count,
                motor_output_low: low,
                vbat_reference,
            };

            fc.write("blackbox.c:blackboxIteration", iteration);
            for (i, state) in states.iter().enumerate() {
                write_c_state(&fc, state);
                fc.serial_tx(PORT);
                let c_bytes = if i == 0 {
                    fc.call("blackbox.c:writeIntraframe");
                    fc.serial_tx(PORT)
                } else {
                    fc.call("blackbox.c:writeInterframe");
                    fc.serial_tx(PORT)
                };

                *frames.current() = *state;
                let mut r_bytes = Vec::new();
                if i == 0 {
                    frames.intra(&mut |b| r_bytes.push(b), &layout, iteration);
                } else {
                    frames.inter(&mut |b| r_bytes.push(b), &layout);
                }
                assert_bytes(
                    &r_bytes,
                    &c_bytes,
                    &format!("Folge {seq} Rahmen {i}, Durchgang {pass}, Motoren {motor_count}"),
                );
            }
        }
    }
}

/// 3000 S-Rahmen gegen C; `slowHistory` ist gepackt 8 Byte gross.
#[test]
fn slow_frames_like_c() {
    let (fc, _cfg) = boot(|_| {});
    fc.call("blackbox.c:blackboxStart");
    fc.serial_tx(PORT);
    let rng = &mut Rng::new(0x5103);
    for round in 0..3000u32 {
        let state = SlowState {
            flight_mode_flags: pick(rng, 0, i64::from(u32::MAX)) as u32,
            state_flags: pick(rng, 0, 255) as u8,
            failsafe_phase: if rng.next_u32() & 1 != 0 {
                pick(rng, 0, 3) as u8
            } else {
                pick(rng, 0, 255) as u8
            },
            rx_signal: rng.next_u32() & 1 != 0,
            rx_channels_valid: rng.next_u32() & 1 != 0,
        };
        // Gepackter Aufbau von C: u32, u8, u8, bool, bool
        let mut packed = [0u8; 8];
        packed[..4].copy_from_slice(&state.flight_mode_flags.to_le_bytes());
        packed[4] = state.state_flags;
        packed[5] = state.failsafe_phase;
        packed[6] = u8::from(state.rx_signal);
        packed[7] = u8::from(state.rx_channels_valid);
        fc.write("blackbox.c:slowHistory", packed);
        fc.serial_tx(PORT);
        fc.call("blackbox.c:writeSlowFrame");
        let c_bytes = fc.serial_tx(PORT);

        let mut r_bytes = Vec::new();
        Frames::slow(&mut |b| r_bytes.push(b), &state);
        assert_bytes(&r_bytes, &c_bytes, &format!("S-Rahmen {round}"));
    }
}

/// H- und G-Rahmen gegen C, mit `gps_use_3d_speed` 0 und 1 und zufälligem Flugzustand.
#[test]
fn gps_frames_like_c() {
    let (fc, mut cfg) = boot(|c| {
        // Motoren abstellen: C fragt die Feldgruppe über die Maske ab, der vorbereitende
        // I-Rahmen soll auf beiden Seiten keine Motorwerte schreiben.
        c.get_mut::<BlackboxConfig>().fields_disabled_mask = 1u32 << field::MOTOR;
    });
    fc.call("blackbox.c:blackboxStart");
    fc.serial_tx(PORT);
    let gps_idx = find(GpsConfig::PGN).unwrap();
    let mut frames = Frames::new();
    frames.start();
    let rng = &mut Rng::new(0x6A05);
    for round in 0..3000u32 {
        let d = random_data(rng);
        apply(&fc, &d);
        let gps = d.gps;

        let use_3d = rng.next_u32() & 1 != 0;
        cfg.get_mut::<GpsConfig>().gps_use_3d_speed = u8::from(use_3d);
        assert!(fc.set_pg(GpsConfig::PGN, cfg.bytes(gps_idx)));

        let cond = if rng.next_u32() & 1 != 0 {
            1u64 << condition::NOT_LOGGING_EVERY_FRAME
        } else {
            0
        };
        fc.write("blackbox.c:blackboxConditionCache", cond);
        let layout = Layout {
            conditions: Conditions(cond),
            ..Layout::default()
        };

        // Bekannte Historie, damit die Zeitvorhersage des G-Rahmens auf beiden Seiten
        // denselben vorherigen Messpunkt sieht.
        let small = rng.next_u32() & 1 == 0;
        let state = random_state(rng, small);
        let iteration = rng.next_u32();
        write_c_state(&fc, &state);
        fc.write("blackbox.c:blackboxIteration", iteration);
        fc.serial_tx(PORT);
        fc.call("blackbox.c:writeIntraframe");
        let c_bytes = fc.serial_tx(PORT);
        *frames.current() = state;
        let mut r_bytes = Vec::new();
        frames.intra(&mut |b| r_bytes.push(b), &layout, iteration);
        assert_bytes(&r_bytes, &c_bytes, &format!("I-Rahmen {round}"));

        if rng.next_u32() & 1 != 0 {
            fc.serial_tx(PORT);
            fc.call("blackbox.c:writeGPSHomeFrame");
            let c_bytes = fc.serial_tx(PORT);
            let mut r_bytes = Vec::new();
            frames.gps_home(&mut |b| r_bytes.push(b), &gps);
            assert_bytes(&r_bytes, &c_bytes, &format!("H-Rahmen {round}"));
        }

        let now_us = rng.next_u32();
        fc.serial_tx(PORT);
        // SAFETY: Signatur aus blackbox.c: writeGPSFrame(timeUs_t).
        unsafe { fc.func::<extern "C" fn(u64)>("blackbox.c:writeGPSFrame")(u64::from(now_us)) };
        let c_bytes = fc.serial_tx(PORT);
        let mut r_bytes = Vec::new();
        frames.gps(&mut |b| r_bytes.push(b), &layout, &gps, use_3d, now_us);
        assert_bytes(&r_bytes, &c_bytes, &format!("G-Rahmen {round}"));
    }
}

/// H-Rahmen mit ungültigen Datum-Feldern gegen C: `gpsDateTimeToEpoch` (gps.c:2419)
/// verwirft Jahr vor 1980, Monat ausserhalb 1..12, Tag ausserhalb 1..31, Stunde über 23,
/// Minute über 59 und Sekunde über 60; `date_valid == 0` ergibt ebenfalls 0. Die
/// bisherigen Vergleiche erzeugen nur gültige Kalenderwerte.
#[test]
fn gps_home_invalid_dates_like_c() {
    let (fc, _cfg) = boot(|_| {});
    fc.call("blackbox.c:blackboxStart");
    fc.serial_tx(PORT);
    let mut frames = Frames::new();
    frames.start();
    let rng = &mut Rng::new(0xD478);

    // (Jahr, Monat, Tag, Stunde, Minute, Sekunde, date_valid): je ein Feld gerade
    // ungültig, eine gültige Grenze und `date_valid == 0`.
    let cases: [(u16, u8, u8, u8, u8, u8, u8); 10] = [
        (1979, 1, 1, 0, 0, 0, 1),      // Jahr vor 1980
        (1980, 0, 1, 0, 0, 0, 1),      // Monat 0
        (1980, 13, 1, 0, 0, 0, 1),     // Monat 13
        (1980, 1, 0, 0, 0, 0, 1),      // Tag 0
        (1980, 1, 32, 0, 0, 0, 1),     // Tag 32
        (1980, 1, 1, 24, 0, 0, 1),     // Stunde 24
        (1980, 1, 1, 0, 60, 0, 1),     // Minute 60
        (1980, 1, 1, 0, 0, 61, 1),     // Sekunde 61
        (1980, 12, 31, 23, 59, 60, 1), // gültige Grenze, Sekunde 60 erlaubt
        (2026, 6, 15, 12, 30, 30, 0),  // date_valid == 0
    ];
    for (i, (year, month, day, hour, min, sec, valid)) in cases.iter().enumerate() {
        let mut d = random_data(rng);
        d.gps.year = *year;
        d.gps.month = *month;
        d.gps.day = *day;
        d.gps.hour = *hour;
        d.gps.min = *min;
        d.gps.sec = *sec;
        d.gps.date_valid = *valid;
        let gps = d.gps;
        apply(&fc, &d);
        fc.serial_tx(PORT);
        fc.call("blackbox.c:writeGPSHomeFrame");
        let c_bytes = fc.serial_tx(PORT);
        let mut r_bytes = Vec::new();
        frames.gps_home(&mut |b| r_bytes.push(b), &gps);
        assert_bytes(
            &r_bytes,
            &c_bytes,
            &format!("H-Rahmen ungültiges Datum {i}"),
        );
    }
}

/// `home_changed` und `position_changed` gegen feste Erwartungen: je ein Feld geändert.
#[test]
fn gps_change_detection() {
    let mut frames = Frames::new();
    frames.start();
    let base = GpsData {
        lat: 40,
        lon: 50,
        alt_cm: 60,
        home_lat: 10,
        home_lon: 20,
        home_alt_cm: 30,
        num_sat: 7,
        ..GpsData::default()
    };
    let mut sink = Vec::new();
    frames.gps_home(&mut |b| sink.push(b), &base);
    frames.gps(&mut |b| sink.push(b), &Layout::default(), &base, false, 0);

    // Nichts geändert
    assert!(!frames.home_changed(&base));
    assert!(!frames.position_changed(&base));

    // Je ein Feld geändert; C vergleicht beim Startpunkt nur lat/lon, bei der Position
    // numSat/lat/lon, nie die Höhe.
    let mut g = base;
    g.home_lat += 1;
    assert!(frames.home_changed(&g));
    assert!(!frames.position_changed(&g));

    let mut g = base;
    g.home_lon += 1;
    assert!(frames.home_changed(&g));
    assert!(!frames.position_changed(&g));

    let mut g = base;
    g.home_alt_cm += 1;
    assert!(!frames.home_changed(&g));
    assert!(!frames.position_changed(&g));

    let mut g = base;
    g.lat += 1;
    assert!(!frames.home_changed(&g));
    assert!(frames.position_changed(&g));

    let mut g = base;
    g.lon += 1;
    assert!(!frames.home_changed(&g));
    assert!(frames.position_changed(&g));

    let mut g = base;
    g.alt_cm += 1;
    assert!(!frames.home_changed(&g));
    assert!(!frames.position_changed(&g));

    let mut g = base;
    g.num_sat += 1;
    assert!(!frames.home_changed(&g));
    assert!(frames.position_changed(&g));
}

/// Unter `motor_output_low` schreibt Rust 0; der PC-Build von C rechnet dort anders,
/// darum nur gegen die Board-Bedingung geprüft (C-Fund: Umwandlung float → uint32_t).
#[test]
fn motor_below_output_low_writes_zero() {
    let mut frames = Frames::new();
    frames.start();
    let layout = Layout {
        conditions: Conditions(1u64 << condition::AT_LEAST_MOTORS_1),
        motor_count: 3,
        motor_output_low: 10.0,
        vbat_reference: 0,
    };
    *frames.current() = MainState {
        time: 100,
        motor: [5, 7, 9, 0, 0, 0, 0, 0],
        ..MainState::default()
    };
    let mut bytes = Vec::new();
    frames.intra(&mut |b| bytes.push(b), &layout, 5);
    // 'I', Schleife 5, Zeit 100, motor[0] - low = -5 → 0, Differenzen 2 und 4
    assert_eq!(bytes, [b'I', 5, 100, 0, 4, 8]);
}

/// C-FIX(F-084): ohne Motoren schreibt der I-Rahmen keinen Motorwert, C schreibt
/// trotzdem `motor[0]`. Gegen C wäre der Vergleich genau an dieser Stelle unterschiedlich,
/// darum prüft der Test die Erwartung direkt.
#[test]
fn without_motors_writes_no_motor_value() {
    // Bedingungen, wie `blackboxBuildConditionCache` sie ohne Motoren erzeugen würde:
    // die Motor-Bits AT_LEAST_MOTORS_1 bis +7 sind aus.
    let cond = Conditions(!0x1FFu64 & !(1u64 << condition::RANGEFINDER));
    let layout = Layout {
        conditions: cond,
        motor_count: 0,
        motor_output_low: 0.0,
        vbat_reference: 0,
    };
    let base = MainState {
        time: 1000,
        ..MainState::default()
    };

    let mut frames = Frames::new();
    frames.start();
    *frames.current() = MainState {
        motor: [1, 2, 3, 4, 5, 6, 7, 8],
        ..base
    };
    let mut first: Vec<u8> = Vec::new();
    frames.intra(&mut |byte| first.push(byte), &layout, 1);

    let mut frames = Frames::new();
    frames.start();
    *frames.current() = MainState {
        motor: [-8, -7, -6, -5, -4, -3, -2, -1],
        erpm: [11, 12, 13, 14, 15, 16, 17, 18],
        ..base
    };
    let mut second: Vec<u8> = Vec::new();
    frames.intra(&mut |byte| second.push(byte), &layout, 1);

    // Gleiche Ausgabe: Motor- und Drehzahlwerte hinterlassen keine Bytes.
    assert_eq!(first, second);
    assert!(!first.is_empty());
}

/// Der Abstandssensor allein: Stelle im Rahmen und Kodierung, Erwartung aus `encoding`.
#[test]
fn surface_frame_rust_only() {
    let mut frames = Frames::new();
    frames.start();
    let layout = Layout {
        conditions: Conditions(1u64 << condition::RANGEFINDER),
        ..Layout::default()
    };
    *frames.current() = MainState {
        time: 1000,
        surface: 12345,
        ..MainState::default()
    };
    let mut bytes = Vec::new();
    frames.intra(&mut |b| bytes.push(b), &layout, 7);
    let mut expected = vec![b'I'];
    unsigned_vb(&mut |b| expected.push(b), 7);
    unsigned_vb(&mut |b| expected.push(b), 1000);
    signed_vb(&mut |b| expected.push(b), 12345);
    assert_eq!(bytes, expected);

    // P-Rahmen: Differenz zum letzten Messpunkt im gemeinsamen tag8_8svb
    *frames.current() = MainState {
        time: 2000,
        surface: 12000,
        ..MainState::default()
    };
    let mut bytes = Vec::new();
    frames.inter(&mut |b| bytes.push(b), &layout);
    let mut expected = vec![b'P'];
    // Zeit: 2000 - 2*1000 + 1000 (nach dem I-Rahmen stehen beide Historien auf 1000)
    signed_vb(&mut |b| expected.push(b), 1000);
    signed_vb(&mut |b| expected.push(b), 12000 - 12345);
    assert_eq!(bytes, expected);

    // Stelle wie in C: nach baroAlt, vor rssi
    let mut frames = Frames::new();
    frames.start();
    let layout = Layout {
        conditions: Conditions(
            1u64 << condition::BARO | 1u64 << condition::RANGEFINDER | 1u64 << condition::RSSI,
        ),
        ..Layout::default()
    };
    *frames.current() = MainState {
        time: 1000,
        baro_alt: 77,
        surface: 12345,
        rssi: 42,
        ..MainState::default()
    };
    let mut bytes = Vec::new();
    frames.intra(&mut |b| bytes.push(b), &layout, 7);
    let mut expected = vec![b'I'];
    unsigned_vb(&mut |b| expected.push(b), 7);
    unsigned_vb(&mut |b| expected.push(b), 1000);
    signed_vb(&mut |b| expected.push(b), 77);
    signed_vb(&mut |b| expected.push(b), 12345);
    unsigned_vb(&mut |b| expected.push(b), 42);
    assert_eq!(bytes, expected);
}

/// P-Rahmen ab dem allerersten Rahmen nach dem Start gegen C. `blackboxStart` löscht den
/// History-Ring nicht (blackbox.c:1136), der Ring ist statisch genullt (blackbox.c:478):
/// Ein P-Rahmen als erster Rahmen liest auf beiden Seiten die unbeschriebenen Plätze.
/// `i_p_frames_like_c` beginnt mit einem I-Rahmen, nach dem die Geschichte nur noch
/// beschriebene Plätze enthält – die Anfangswerte der Historie blieben so ungeprüft.
#[test]
fn p_frame_first_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    fc.call("blackbox.c:blackboxStart");
    fc.serial_tx(PORT);
    let bb_idx = find(BlackboxConfig::PGN).unwrap();

    // Statischen Anfangszustand des Rings herstellen (blackbox.c:478): genullt.
    // `blackboxStart` löscht ihn nicht (blackbox.c:1136), darum explizit, damit der
    // Vergleich nicht von Boot-Nebenwirkungen abhängt.
    let ring: usize = fc.read("blackbox.c:blackboxHistory");
    // SAFETY: `ring` ist `&blackboxHistoryRing[0]` (blackbox.c:1130); der Ring hat drei
    // Plätze zu je `size_of::<CMainState>()` Byte (blackbox.c:478).
    unsafe { std::ptr::write_bytes(ring as *mut u8, 0, 3 * size_of::<CMainState>()) };

    let mut frames = Frames::new();
    frames.start();

    // Eine Runde: Messpunkt auf beiden Seiten eintragen, P-Rahmen byteweise vergleichen.
    let mut round =
        |frames: &mut Frames, state: &MainState, cond: u64, motor_count: u8, what: &str| {
            fc.write("blackbox.c:blackboxConditionCache", cond);
            fc.set_field("mixerRuntime.motorCount", f64::from(motor_count));
            // Wie in `i_p_frames_like_c`: Feldgruppe Motoren und Bedingung AT_LEAST_MOTORS_1
            // müssen übereinstimmen; RPM bleibt an.
            cfg.get_mut::<BlackboxConfig>().fields_disabled_mask =
                if cond >> condition::AT_LEAST_MOTORS_1 & 1 != 0 {
                    0
                } else {
                    1u32 << field::MOTOR
                };
            assert!(fc.set_pg(BlackboxConfig::PGN, cfg.bytes(bb_idx)));

            let layout = Layout {
                conditions: Conditions(cond),
                motor_count,
                // Im P-Rahmen ungenutzt
                motor_output_low: 0.0,
                vbat_reference: 0,
            };

            write_c_state(&fc, state);
            fc.serial_tx(PORT);
            fc.call("blackbox.c:writeInterframe");
            let c_bytes = fc.serial_tx(PORT);

            *frames.current() = *state;
            let mut r_bytes = Vec::new();
            frames.inter(&mut |b| r_bytes.push(b), &layout);
            assert_bytes(&r_bytes, &c_bytes, what);
        };

    // Alle Bedingungen an:
    // Im ersten Rahmen fällt jeder gelesene Anfangswert der Historie auf.
    let all = u64::MAX;

    // Markante Werte in jedem Feld
    let distinctive = MainState {
        time: 1_000_000,
        pid_p: [11, 12, 13],
        pid_i: [21, 22, 23],
        pid_d: [31, 32, 33],
        pid_f: [41, 42, 43],
        pid_s: [51, 52, 53],
        rc_command: [101, 102, 103, 104],
        setpoint: [201, 202, 203, 204],
        gyro: [301, 302, 303],
        gyro_unfiltered: [401, 402, 403],
        acc: [501, 502, 503],
        quaternion: [601, 602, 603],
        debug: [701, 702, 703, 704, 705, 706, 707, 708],
        motor: [801, 802, 803, 804, 805, 806, 807, 808],
        servo: [901, 902, 903, 904, 905, 906, 907, 908],
        erpm: [1001, 1002, 1003, 1004, 1005, 1006, 1007, 1008],
        vbat: 4200,
        amperage: 123,
        baro_alt: -456,
        mag: [111, 112, 113],
        rssi: 77,
        surface: 999,
    };
    // Grenzwerte: alles Minimum, alles Maximum
    let minima = MainState {
        time: u32::MAX,
        pid_p: [i32::MIN; 3],
        pid_i: [i32::MIN; 3],
        pid_d: [i32::MIN; 3],
        pid_f: [i32::MIN; 3],
        pid_s: [i32::MIN; 3],
        rc_command: [i16::MIN; 4],
        setpoint: [i16::MIN; 4],
        gyro: [i16::MIN; 3],
        gyro_unfiltered: [i16::MIN; 3],
        acc: [i16::MIN; 3],
        quaternion: [i16::MIN; 3],
        debug: [i16::MIN; 8],
        motor: [i16::MIN; 8],
        servo: [i16::MIN; 8],
        erpm: [i16::MIN; 8],
        vbat: 0,
        amperage: i32::MIN,
        baro_alt: i32::MIN,
        mag: [i16::MIN; 3],
        rssi: 0,
        surface: i32::MIN,
    };
    let maxima = MainState {
        time: 0,
        pid_p: [i32::MAX; 3],
        pid_i: [i32::MAX; 3],
        pid_d: [i32::MAX; 3],
        pid_f: [i32::MAX; 3],
        pid_s: [i32::MAX; 3],
        rc_command: [i16::MAX; 4],
        setpoint: [i16::MAX; 4],
        gyro: [i16::MAX; 3],
        gyro_unfiltered: [i16::MAX; 3],
        acc: [i16::MAX; 3],
        quaternion: [i16::MAX; 3],
        debug: [i16::MAX; 8],
        motor: [i16::MAX; 8],
        servo: [i16::MAX; 8],
        erpm: [i16::MAX; 8],
        vbat: u16::MAX,
        amperage: i32::MAX,
        baro_alt: i32::MAX,
        mag: [i16::MAX; 3],
        rssi: u16::MAX,
        surface: i32::MAX,
    };
    // Kleine ungerade Werte: der Mittelwert-Prädiktor rundet bei ungeraden Summen zur Null
    let odd = MainState {
        time: 7,
        pid_p: [-1, 0, 1],
        pid_i: [1, -1, 0],
        pid_d: [0, 1, -1],
        pid_f: [-3, 3, -2],
        pid_s: [0; 3],
        rc_command: [-1, 0, 1, 2],
        setpoint: [3, -3, 1, -1],
        gyro: [-1, 0, 1],
        gyro_unfiltered: [1, -1, 0],
        acc: [0, 1, -1],
        quaternion: [-1, 1, 0],
        debug: [-1, 0, 1, -1, 0, 1, -1, 0],
        motor: [1, -1, 0, 1, -1, 0, 1, -1],
        servo: [0, 1, -1, 0, 1, -1, 0, 1],
        erpm: [-1, 1, 0, -1, 1, 0, -1, 1],
        vbat: 1,
        amperage: -1,
        baro_alt: 1,
        mag: [-1, 0, 1],
        rssi: 1,
        surface: -1,
    };

    for (i, state) in [distinctive, minima, maxima, odd].iter().enumerate() {
        round(
            &mut frames,
            state,
            all,
            8,
            &format!("P-Rahmen {i} mit allen Bedingungen"),
        );
    }

    // Zufallsfolgen: Bedingungen zufällig (auch alle und keine), Werte klein oder voll,
    // Motorzahl 1 bis 8. Die Historie läuft über die Runden weiter, wie der Ring in C.
    let rng = &mut Rng::new(0x9A11);
    for seq in 0..3000u32 {
        let small = rng.next_u32() & 1 == 0;
        let cond = match rng.next_u32() % 16 {
            0 => u64::MAX, // alle Bedingungen
            1 => 0,        // keine
            _ => next_u64(rng),
        };
        let motor_count = 1 + (seq % 8) as u8;
        let state = random_state(rng, small);
        round(
            &mut frames,
            &state,
            cond,
            motor_count,
            &format!("P-Folge {seq}"),
        );
    }
}

/// `start` mitten in der Aufzeichnung gegen den Vertrag: Zeiger zurück auf (0, 1, 2),
/// gpsHistory gelöscht, Messpunkte bleiben (C: blackbox.c:1127-1136). Beobachtbar über
/// den P-Rahmen, dessen Zeitdifferenz alle drei Historieplätze liest.
#[test]
fn start_resets_pointers_keeps_history() {
    let mut frames = Frames::new();
    frames.start();
    let mut sink = Vec::new();
    // Drei Messpunkte mit verschiedener Zeit eintragen; danach stehen die Zeiger auf
    // (cur, prev1, prev2) = (0, 2, 1) und die Plätze halten die Zeiten 100, 200, 300.
    for time in [100u32, 200, 300] {
        *frames.current() = MainState {
            time,
            ..MainState::default()
        };
        frames.inter(&mut |b| sink.push(b), &Layout::default());
    }
    sink.clear();

    frames.start();

    // Neuer Messpunkt über current(): landet auf Platz cur. Nach dem Zurücksetzen ist
    // cur = 0, und die Zeitdifferenz des P-Rahmens liest (cur, prev1, prev2) = (0, 1, 2),
    // also die Zeiten 400, 200, 300: 400 - 2*200 + 300 = 300. Stehen die Zeiger falsch
    // oder wurden die Messpunkte gelöscht, ergibt sich ein anderer Wert.
    *frames.current() = MainState {
        time: 400,
        ..MainState::default()
    };
    let mut bytes = Vec::new();
    frames.inter(&mut |b| bytes.push(b), &Layout::default());
    let mut expected = vec![b'P'];
    signed_vb(&mut |b| expected.push(b), 300);
    // Ohne Bedingungen schreibt der P-Rahmen nur den Buchstaben und die Zeitdifferenz;
    // tag8_8svb schreibt bei leerer Werteliste nichts.
    assert_eq!(bytes, expected);

    // gpsHistory ist gelöscht: alte Startpunkt- und Positionsdaten gelten nicht mehr.
    let gps = GpsData {
        lat: 30,
        lon: 40,
        home_lat: 10,
        home_lon: 20,
        num_sat: 5,
        ..GpsData::default()
    };
    frames.gps_home(&mut |b| sink.push(b), &gps);
    frames.gps(&mut |b| sink.push(b), &Layout::default(), &gps, false, 0);
    assert!(!frames.home_changed(&gps));
    assert!(!frames.position_changed(&gps));

    frames.start();
    assert!(frames.home_changed(&gps));
    assert!(frames.position_changed(&gps));
}
