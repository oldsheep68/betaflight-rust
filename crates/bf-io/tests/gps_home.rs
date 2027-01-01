// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{GpsConfig, PG_META};
use bf_io::data::{arming_flag, state_flag};
use bf_io::gps::home::{Home, Location};
use bf_io::gps::GpsState;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::boot_gps;

/// C: `gpsLocation_t` (src/main/io/gps.h:225) als Struktur für die Funktionsaufrufe.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CLocation {
    lat: i32,
    lon: i32,
    alt_cm: i32,
}

/// C: `gpsSolutionData_t`, gleicher Aufbau wie in `common::gps_state`; nur zum Schreiben nach C.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Sol {
    llh: [i32; 3],
    dop: [u16; 3],
    acc: [u32; 4],
    velocity: [i16; 3],
    speed_3d: u16,
    ground_speed: u16,
    ground_course: u16,
    num_sat: u8,
    _in_view: u8,
    time: u32,
    nav_interval_ms: u32,
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    min: u8,
    sec: u8,
    millis: u16,
    valid: u8,
}

/// Breite in Grad mal 10^7, −85 bis 85 Grad, gehäuft an den Grenzen.
fn random_lat(rng: &mut Rng) -> i32 {
    match rng.next_u32() % 8 {
        0 => -850_000_000,
        1 => 850_000_000,
        2 => 0,
        _ => ((rng.next_u32() % 1_700_000_001) as i64 - 850_000_000) as i32,
    }
}

/// Länge in Grad mal 10^7, −180 bis 180 Grad, gehäuft an den Grenzen und am 180. Längengrad.
fn random_lon(rng: &mut Rng) -> i32 {
    match rng.next_u32() % 8 {
        0 => -1_800_000_000,
        1 => 1_800_000_000,
        2 => 0,
        3 => 1_800_000_000 - (rng.next_u32() % 200_000_001) as i32,
        4 => -1_800_000_000 + (rng.next_u32() % 200_000_001) as i32,
        _ => ((rng.next_u32() % 3_600_000_001) as i64 - 1_800_000_000) as i32,
    }
}

/// Höhe in cm.
fn random_alt(rng: &mut Rng) -> i32 {
    (rng.next_u32() % 950_001) as i32 - 50_000
}

/// Länge auf −180 bis 180 Grad umbrechen (360 Grad = 3,6 Mrd. Einheiten).
fn wrap_lon(lon: i64) -> i32 {
    ((lon + 1_800_000_000).rem_euclid(3_600_000_000) - 1_800_000_000) as i32
}

/// Ein Paar Punkte mit zufälliger Höhe: nah (bis etwa 5 km), fern, beiderseits des
/// 180. Längengrads oder gleich; dazu, ob die Höhe in die Entfernung eingeht.
fn random_pair(rng: &mut Rng) -> (CLocation, CLocation, bool) {
    let with_altitude = rng.next_u32() & 1 != 0;
    let mut from = CLocation {
        lat: random_lat(rng),
        lon: random_lon(rng),
        alt_cm: random_alt(rng),
    };
    let to = match rng.next_u32() % 8 {
        // Nah: Versatz bis etwa 5 km (5 km ≈ 449166 Einheiten der Breite)
        0..=2 => {
            let d = |rng: &mut Rng| -> i32 {
                match rng.next_u32() % 4 {
                    0 => 0,
                    1 => 450_000,
                    2 => -450_000,
                    _ => (rng.next_u32() % 900_001) as i32 - 450_000,
                }
            };
            CLocation {
                lat: (from.lat + d(rng)).clamp(-850_000_000, 850_000_000),
                lon: wrap_lon(i64::from(from.lon) + i64::from(d(rng))),
                alt_cm: from.alt_cm + d(rng) / 100,
            }
        }
        // Fern: beliebiger anderer Punkt
        3..=4 => CLocation {
            lat: random_lat(rng),
            lon: random_lon(rng),
            alt_cm: random_alt(rng),
        },
        // Beiderseits des 180. Längengrads, einmal mit vollem Unterschied (überläuft
        // in C das int32_t), einmal ab einem der Pole der Länge
        5..=6 => {
            let near = |rng: &mut Rng| (rng.next_u32() % 200_000_001) as i32;
            if rng.next_u32() & 1 == 0 {
                from.lon = 1_800_000_000 - near(rng);
                CLocation {
                    lat: random_lat(rng),
                    lon: -1_800_000_000 + near(rng),
                    alt_cm: random_alt(rng),
                }
            } else {
                from.lon = -1_800_000_000;
                CLocation {
                    lat: random_lat(rng),
                    lon: random_lon(rng),
                    alt_cm: random_alt(rng),
                }
            }
        }
        // Gleiche Punkte
        _ => from,
    };
    (from, to, with_altitude)
}

/// `distance_bearing` und `distance_2d` gegen `GPS_distance_cm_bearing` und
/// `GPS_distance2d`: 100000 Paare, nah und fern, alle Breiten −85 bis 85 Grad,
/// beide Seiten des 180. Längengrads und gleiche Punkte. `GPS_cosLat` steht in C
/// über `GPS_calc_longitude_scaling`, in Rust über `reset` auf der Breite von `from`.
#[test]
fn distance_bearing_und_2d_gegen_c() {
    let (fc, cfg) = boot_gps(0, |_| {});
    // SAFETY: Signaturen aus io/gps.h:411-421.
    let (c_min_sats, c_scaling, c_bearing, c_2d) = unsafe {
        (
            fc.func::<extern "C" fn() -> u8>("gnssGetMinSats"),
            fc.func::<extern "C" fn(i32)>("GPS_calc_longitude_scaling"),
            fc.func::<extern "C" fn(*const CLocation, *const CLocation, bool, *mut u32, *mut i32)>(
                "GPS_distance_cm_bearing",
            ),
            fc.func::<extern "C" fn(*const CLocation, *const CLocation, *mut [f32; 2])>(
                "GPS_distance2d",
            ),
        )
    };
    let min_sats = c_min_sats();
    let gps_cfg = *cfg.get::<GpsConfig>();
    let mut rng = Rng::new(21);
    for i in 0..100_000 {
        let (c_from, c_to, with_altitude) = random_pair(&mut rng);
        let from = Location {
            lat: c_from.lat,
            lon: c_from.lon,
            alt_cm: c_from.alt_cm,
        };
        let to = Location {
            lat: c_to.lat,
            lon: c_to.lon,
            alt_cm: c_to.alt_cm,
        };
        // Skalierung der Längengrade wie beim Setzen des Startpunkts auf `from`:
        // in C direkt, in Rust über `reset` (braucht Fix und genug Satelliten).
        c_scaling(from.lat);
        let mut home = Home::new();
        let mut state = GpsState::new();
        state.fix = true;
        state.data.num_sat = min_sats;
        state.data.lat = from.lat;
        state.data.lon = from.lon;
        state.data.alt_cm = from.alt_cm;
        home.reset(&mut state, &gps_cfg, min_sats);
        assert!(home.is_set(), "Paar {i}: kein Startpunkt bei {from:?}");

        let (mut c_dist, mut c_dir) = (0u32, 0i32);
        c_bearing(&c_from, &c_to, with_altitude, &mut c_dist, &mut c_dir);
        let (dist, dir) = home.distance_bearing(&from, &to, with_altitude);
        assert_eq!(
            (dist, dir),
            (c_dist, c_dir),
            "Paar {i}: {from:?} -> {to:?}, Höhe {with_altitude}"
        );

        let mut c_v = [0.0f32; 2];
        c_2d(&c_from, &c_to, &mut c_v);
        let v = home.distance_2d(&from, &to);
        assert_eq!(
            v.x.to_bits(),
            c_v[0].to_bits(),
            "Paar {i} Osten: {from:?} -> {to:?}"
        );
        assert_eq!(
            v.y.to_bits(),
            c_v[1].to_bits(),
            "Paar {i} Norden: {from:?} -> {to:?}"
        );
    }
}

/// Vergleicht nach jedem Schritt die Werte, die C in seinen globalen Variablen hält.
fn compare(
    fc: &Fc,
    home: &Home,
    state: &GpsState,
    c_interval: extern "C" fn() -> f32,
    c_frequency: extern "C" fn() -> f32,
    c_cos_lat: extern "C" fn() -> f32,
    what: &str,
) {
    assert_eq!(
        state.data.distance_to_home,
        fc.read::<u16>("GPS_distanceToHome"),
        "{what}: Entfernung in m"
    );
    assert_eq!(
        home.distance_cm(),
        fc.read::<u32>("GPS_distanceToHomeCm"),
        "{what}: Entfernung in cm"
    );
    assert_eq!(
        state.data.direction_to_home,
        fc.read::<i16>("GPS_directionToHome"),
        "{what}: Richtung"
    );
    assert_eq!(
        home.flown_cm(),
        fc.read::<u32>("GPS_distanceFlownInCm"),
        "{what}: geflogene Strecke"
    );
    assert_eq!(
        [
            state.data.home_lat,
            state.data.home_lon,
            state.data.home_alt_cm
        ],
        fc.read::<[i32; 3]>("GPS_home_llh"),
        "{what}: Startpunkt"
    );
    assert_eq!(
        home.stamp(),
        fc.read::<u16>("gps.c:currentGpsStamp"),
        "{what}: Stempel"
    );
    assert_eq!(
        home.interval_s().to_bits(),
        c_interval().to_bits(),
        "{what}: Abstand der Lösungen"
    );
    assert_eq!(
        home.frequency_hz().to_bits(),
        c_frequency().to_bits(),
        "{what}: Frequenz"
    );
    assert_eq!(
        home.cos_lat().to_bits(),
        c_cos_lat().to_bits(),
        "{what}: cosLat"
    );
    assert_eq!(
        home.is_set(),
        fc.read::<u8>("stateFlags") & state_flag::GPS_FIX_HOME != 0,
        "{what}: Startpunkt gesetzt"
    );
}

/// 200 Abläufe mit je 300 Lösungen gegen C: Fix kommt und geht, Satelliten 0 bis 20,
/// scharf und unscharf, Tempo 0 bis 5000 cm/s, `gps_set_home_point_once`,
/// `gps_use_3d_speed` und Abstand 50 bis 2500 ms wechseln; nach jedem Schritt
/// sind Entfernung, Richtung, Strecke, Startpunkt, Stempel, Abstand, Frequenz und
/// `GPS_cosLat` auf beiden Seiten gleich.
#[test]
fn abläufe_mit_lösungen_gegen_c() {
    let (fc, mut cfg) = boot_gps(0, |_| {});
    // SAFETY: Signaturen aus io/gps.h:411 und io/gps.h:426-428.
    let (c_min_sats, c_interval, c_frequency, c_cos_lat) = unsafe {
        (
            fc.func::<extern "C" fn() -> u8>("gnssGetMinSats"),
            fc.func::<extern "C" fn() -> f32>("getGpsDataIntervalSeconds"),
            fc.func::<extern "C" fn() -> f32>("getGpsDataFrequencyHz"),
            fc.func::<extern "C" fn() -> f32>("getGpsCosLat"),
        )
    };
    let min_sats = c_min_sats();
    let pg = PG_META.iter().position(|m| m.pgn == 30).expect("gpsConfig");
    let mut rng = Rng::new(22);
    let mut home = Home::new();
    let mut state = GpsState::new();
    state.data.lat = random_lat(&mut rng);
    state.data.lon = random_lon(&mut rng);
    state.data.alt_cm = random_alt(&mut rng);

    // Gleich nach dem Start müssen beide Seiten übereinstimmen.
    compare(
        &fc,
        &home,
        &state,
        c_interval,
        c_frequency,
        c_cos_lat,
        "Start",
    );

    // Damit der Lauf nicht zufällig an den interessanten Stellen vorbeigeht.
    let (mut fix_wechsel, mut home_gesetzt, mut scharf, mut strecke, mut schwelle) =
        (0u32, 0u32, 0u32, 0u32, 0u32);

    for ablauf in 0..200 {
        for schritt in 0..300 {
            let what = format!("Ablauf {ablauf} Schritt {schritt}");
            // Konfiguration des Schritts auf beiden Seiten: gpsConfig ist PGN 30.
            let (once, use_3d) = ((rng.next_u32() & 1) as u8, (rng.next_u32() & 1) as u8);
            {
                let g = cfg.get_mut::<GpsConfig>();
                g.gps_set_home_point_once = once;
                g.gps_use_3d_speed = use_3d;
            }
            assert!(fc.set_pg(30, cfg.bytes(pg)), "{what}: gpsConfig in C");
            let gps_cfg = *cfg.get::<GpsConfig>();

            // Neue Lösung: Fix kommt und geht, Satelliten 0 bis 20, Tempo 0 bis 5000 cm/s.
            let was_fix = state.fix;
            let fix = !rng.next_u32().is_multiple_of(4);
            let num_sat = (rng.next_u32() % 21) as u8;
            let armed = rng.next_u32() & 1 != 0;
            let ground_speed = (rng.next_u32() % 5001) as u16;
            let speed_3d = (rng.next_u32() % 5001) as u16;
            let nav_interval_ms = 50 + rng.next_u32() % 2451;
            // Position: bei neuem Fix ein neuer Ort, sonst ein kleiner Schritt.
            if fix && !was_fix {
                state.data.lat = random_lat(&mut rng);
                state.data.lon = random_lon(&mut rng);
                state.data.alt_cm = random_alt(&mut rng);
            } else {
                let step = |rng: &mut Rng| (rng.next_u32() % 2001) as i32 - 1000;
                state.data.lat = (state.data.lat + step(&mut rng)).clamp(-850_000_000, 850_000_000);
                state.data.lon = wrap_lon(i64::from(state.data.lon) + i64::from(step(&mut rng)));
                state.data.alt_cm =
                    (state.data.alt_cm + step(&mut rng) / 10).clamp(-50_000, 900_000);
            }
            let (lat, lon, alt) = (state.data.lat, state.data.lon, state.data.alt_cm);

            // C: Lösung, Flags und Scharfschaltung schreiben.
            fc.write(
                "gpsSol",
                Sol {
                    llh: [lat, lon, alt],
                    num_sat,
                    speed_3d,
                    ground_speed,
                    nav_interval_ms,
                    ..Default::default()
                },
            );
            let mut flags: u8 = fc.read("stateFlags");
            flags &= !(state_flag::GPS_FIX | state_flag::GPS_FIX_EVER);
            if fix {
                flags |= state_flag::GPS_FIX | state_flag::GPS_FIX_EVER;
            }
            fc.write("stateFlags", flags);
            fc.write("armingFlags", if armed { arming_flag::ARMED } else { 0 });

            // Rust: dieselben Eingaben; Startpunkt und Entfernung bleiben erhalten.
            state.data.num_sat = num_sat;
            state.data.speed_3d = speed_3d;
            state.data.ground_speed = ground_speed;
            state.nav_interval_ms = nav_interval_ms;
            state.fix = fix;
            state.fix_ever |= fix;

            let flown_vorher = home.flown_cm();
            // Gelegentlich den Startpunkt neu setzen, auf beiden Seiten gleich.
            if rng.next_u32().is_multiple_of(8) {
                fc.call("GPS_reset_home_position");
                home.reset(&mut state, &gps_cfg, min_sats);
            }
            // Neue Lösung verrechnen.
            fc.call("onGpsNewData");
            home.update(&mut state, &gps_cfg, armed);

            compare(
                &fc,
                &home,
                &state,
                c_interval,
                c_frequency,
                c_cos_lat,
                &what,
            );

            fix_wechsel += u32::from(fix != was_fix);
            home_gesetzt += u32::from(home.is_set());
            scharf += u32::from(armed);
            strecke += u32::from(home.flown_cm() != flown_vorher);
            let speed = if use_3d != 0 { speed_3d } else { ground_speed };
            schwelle += u32::from(home.is_set() && armed && (15..=16).contains(&speed));
        }
    }
    assert!(
        fix_wechsel > 0 && home_gesetzt > 0 && scharf > 0 && strecke > 0 && schwelle > 0,
        "nicht alles vorgekommen: Fix {fix_wechsel}, Startpunkt {home_gesetzt}, scharf {scharf}, Strecke {strecke}, Schwelle {schwelle}"
    );
}

/// Grenzfälle, die der Zufallstest oben nicht trifft: der Überlauf des Stempels
/// (`uint16_t`) nach 65536 Lösungen und die Abstände 0 und u32::MAX (Division
/// durch null in f32 beziehungsweise Rundung bei `uint32_t` nach `float`).
/// Ohne Startpunkt und unscharf bleiben dabei alle Werte auf beiden Seiten 0.
#[test]
fn grenzfaelle_stempel_und_abstand_gegen_c() {
    let (fc, cfg) = boot_gps(0, |_| {});
    // SAFETY: Signaturen aus io/gps.h:426-428.
    let (c_interval, c_frequency, c_cos_lat) = unsafe {
        (
            fc.func::<extern "C" fn() -> f32>("getGpsDataIntervalSeconds"),
            fc.func::<extern "C" fn() -> f32>("getGpsDataFrequencyHz"),
            fc.func::<extern "C" fn() -> f32>("getGpsCosLat"),
        )
    };
    let gps_cfg = *cfg.get::<GpsConfig>();
    let mut home = Home::new();
    let mut state = GpsState::new();
    state.fix = true;
    state.data.num_sat = 20;
    // C: Fix setzen, damit onGpsNewData nicht früh zurückkehrt.
    let mut flags: u8 = fc.read("stateFlags");
    flags |= state_flag::GPS_FIX | state_flag::GPS_FIX_EVER;
    fc.write("stateFlags", flags);

    for schritt in 0..70_000u32 {
        let nav_interval_ms = match schritt % 3 {
            0 => 0,
            1 => u32::MAX,
            _ => 100,
        };
        state.nav_interval_ms = nav_interval_ms;
        fc.write(
            "gpsSol",
            Sol {
                num_sat: 20,
                nav_interval_ms,
                ..Default::default()
            },
        );
        fc.call("onGpsNewData");
        home.update(&mut state, &gps_cfg, false);
        compare(
            &fc,
            &home,
            &state,
            c_interval,
            c_frequency,
            c_cos_lat,
            &format!("Grenzfall Schritt {schritt}"),
        );
    }
    // 70000 Lösungen: der Stempel ist über 65535 hinaus gelaufen.
    assert_eq!(home.stamp(), (70_000u32 % 65_536) as u16);
}
