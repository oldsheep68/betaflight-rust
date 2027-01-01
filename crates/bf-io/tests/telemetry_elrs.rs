// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs_telemetry.c

use bf_config::gen_pg::TelemetryConfig;
use bf_config::pg::Config;
use bf_config::validate_rx::{FEATURE_GPS, FEATURE_TELEMETRY};
use bf_io::data::{sensors, BatteryData, FlightData, GpsData};
use bf_io::telemetry::crsf;
use bf_io::telemetry::elrs::{Data, ElrsTelemetry, Sources};
use bf_io::telemetry::msp::MspTunnel;
use bf_io::telemetry::sensor;
use bf_oracle::Rng;
use bf_oracle_fc::elrs::{CElrs, Settings};
use bf_oracle_fc::flight::test_config;

/// C starten wie in den übrigen ELRS-Tests, mit Telemetrie.
fn boot() -> CElrs {
    let c = CElrs::new(false, false);
    assert!(c.start(
        Settings {
            uid: [0, 0, 1, 2, 3, 4],
            ..Default::default()
        },
        true
    ));
    c.set_frame(&[0xC8, 4, 0, 1, 2, 3]);
    c
}

/// `initTelemetry` mit den angegebenen Ausgangswerten, Ergebnis `tlmSensors`.
fn init(c: &CElrs, features: u32, sens: u32, disabled: u32, voltage: bool, current: bool) -> u8 {
    c.c.write("bf_features", features);
    c.c.write("bf_sensors", sens);
    c.c.write("bf_disabled_sensors", disabled);
    c.c.write("bf_voltage", voltage);
    c.c.write("bf_current", current);
    c.c.write("tlmSensors", 0u8);
    c.c.call("initTelemetry");
    c.c.read("tlmSensors")
}

/// Rahmen bitgleich, dazu Bytes hinter der Länge null.
fn check_frame(actual: ([u8; 64], u8), expected: bf_io::telemetry::Frame) {
    assert_eq!(actual.1 as usize, expected.as_slice().len());
    assert_eq!(&actual.0[..actual.1 as usize], expected.as_slice());
    assert!(
        actual.0[actual.1 as usize..].iter().all(|&b| b == 0),
        "Bytes hinter dem Rahmen müssen null sein"
    );
}

fn cfg_with_disabled(disabled: u32) -> (Config, TelemetryConfig) {
    let mut cfg = test_config();
    cfg.get_mut::<TelemetryConfig>().disabledSensors = disabled;
    let t = *cfg.get::<TelemetryConfig>();
    (cfg, t)
}

fn sources_all() -> Sources {
    let (_, cfg) = cfg_with_disabled(0);
    Sources::new(&cfg, FEATURE_TELEMETRY | FEATURE_GPS, true, true, true)
}

fn data_all<'a>(flight: &'a FlightData, config: &'a TelemetryConfig, board: &'a [u8]) -> Data<'a> {
    Data {
        flight,
        config,
        rescue_min_sats: None,
        board,
    }
}

#[test]
fn sources_match_c() {
    let c = boot();
    let mut rng = Rng::new(1);
    for n in 0..5000 {
        let features = (rng.next_u32() & 0x3FF)
            | if rng.next_u32() & 1 != 0 {
                FEATURE_TELEMETRY
            } else {
                0
            }
            | if rng.next_u32() & 1 != 0 {
                FEATURE_GPS
            } else {
                0
            };
        let sens = rng.next_u32() & 0xFF;
        let disabled = rng.next_u32();
        let voltage = rng.next_u32() & 1 != 0;
        let current = rng.next_u32() & 1 != 0;
        let (_, cfg) = cfg_with_disabled(disabled);
        let rust = Sources::new(&cfg, features, sens & sensors::ACC != 0, voltage, current);
        let want = (rust.gps as u8)
            | ((rust.battery as u8) << 1)
            | ((rust.attitude as u8) << 2)
            | ((rust.flight_mode as u8) << 3);
        assert_eq!(
            init(&c, features, sens, disabled, voltage, current),
            want,
            "Aufruf {n}"
        );
    }
}

#[test]
fn sequence_matches_c() {
    let c = boot();
    let (_, cfg) = cfg_with_disabled(0);
    assert_eq!(
        init(
            &c,
            FEATURE_TELEMETRY | FEATURE_GPS,
            sensors::ACC,
            0,
            true,
            true
        ),
        0xF
    );
    c.c.write("currentPayloadIndex", 0u8);
    c.c.write("deviceInfoReplyPending", 0u8);
    c.c.write("mspReplyPending", 0u8);

    // 40 Aufrufe, dazwischen ein Ping alle 7 Aufrufe.
    let mut expected: Vec<(bool, u8)> = Vec::new();
    for call in 0..40 {
        if call % 7 == 3 {
            c.c.write("deviceInfoReplyPending", 1u8);
        }
        let mut len = 0u8;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        // SAFETY: Signatur aus src/main/rx/expresslrs_telemetry.h.
        let ok = unsafe {
            c.c.func::<extern "C" fn(*mut u8, *mut *mut u8) -> bool>("getNextTelemetryPayload")(
                &mut len, &mut ptr,
            )
        };
        if ok {
            // SAFETY: C zeigt auf `tlmBuffer` oder `bf_msp_frame` mit `len` Bytes.
            let frame = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
            expected.push((call % 7 == 3, frame[2]));
        }
    }

    let flight = FlightData::default();
    let mut rust = ElrsTelemetry::new(sources_all());
    let mut tunnel = MspTunnel::new();
    let data = data_all(&flight, &cfg, b"TEST");
    for (ping, kind) in expected {
        if ping {
            rust.ping();
        }
        let (buf, _len) = rust.next(&data, &mut tunnel).expect("Rahmen erwartet");
        assert_eq!(buf[2], kind);
    }
}

#[test]
fn frame_contents() {
    let (_, cfg) = cfg_with_disabled(0);
    let mut d = FlightData::default();
    d.gps.lat = 12345678;
    d.gps.lon = -87654321;
    d.gps.ground_speed = 420;
    d.gps.ground_course = 1234;
    d.gps.alt_cm = 2500;
    d.gps.num_sat = 12;
    d.battery.voltage = 1200;
    d.battery.amperage = 5000;
    d.battery.mah_drawn = 1234;
    d.attitude = [100, -200, 300];
    d.flight_mode_flags = 0;

    let board: &[u8] = b"TEST";
    let data = data_all(&d, &cfg, board);
    let mut rust = ElrsTelemetry::new(sources_all());
    let mut tunnel = MspTunnel::new();
    let frames: Vec<([u8; 64], u8)> = (0..4)
        .map(|_| rust.next(&data, &mut tunnel).expect("Rahmen erwartet"))
        .collect();
    assert_eq!(
        &frames[0].0[..frames[0].1 as usize],
        crsf::gps(&d).as_slice()
    );
    assert_eq!(
        &frames[1].0[..frames[1].1 as usize],
        crsf::battery(&d, &cfg).as_slice()
    );
    assert_eq!(
        &frames[2].0[..frames[2].1 as usize],
        crsf::attitude(&d).as_slice()
    );
    assert_eq!(
        &frames[3].0[..frames[3].1 as usize],
        crsf::flight_mode(&d, None).as_slice()
    );

    rust.ping();
    let (buf, len) = rust.next(&data, &mut tunnel).expect("Geräteinfo erwartet");
    assert_eq!(&buf[..len as usize], crsf::device_info(board).as_slice());
}

fn packet(kind: u8, chunk: &[u8]) -> [u8; 13] {
    let mut p = [0xEA, 11, kind, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let n = chunk.len().min(8);
    p[5..5 + n].copy_from_slice(&chunk[..n]);
    p
}

/// Nutzdaten eines MSP-Antwortrahmen ohne Kopf: erster Rahmen 6, danach 1 Byte.
fn reply_payload(frame: &([u8; 64], u8), first: bool) -> &[u8] {
    assert_eq!(frame.0[2], 0x7B);
    let header = if first { 6 } else { 1 };
    &frame.0[5 + header..frame.1 as usize - 1]
}

#[test]
fn reply_is_chunked_and_ping_does_not_destroy_it() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let payload: Vec<u8> = (0..200).map(|i| (i % 251) as u8).collect();
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources {
        gps: false,
        battery: false,
        attitude: false,
        flight_mode: false,
    });
    tunnel.set_reply(1, false, &payload);
    rust.reply_ready();
    assert!(rust.urgent());

    let mut assembled: Vec<u8> = Vec::new();
    let mut chunks = 0;
    loop {
        let frame = rust.next(&data, &mut tunnel).expect("Teilrahmen erwartet");
        if frame.0[2] == 0x29 {
            // Ping zwischen den Teilrahmen: kommt zuerst, Antwort bleibt offen.
            assert_eq!(
                &frame.0[..frame.1 as usize],
                crsf::device_info(b"TEST").as_slice()
            );
            continue;
        }
        assembled.extend_from_slice(reply_payload(&frame, chunks == 0));
        chunks += 1;
        if chunks == 1 {
            rust.ping();
        }
        if !rust.urgent() {
            break;
        }
    }
    assert_eq!(chunks, 4);
    assert_eq!(assembled, payload);
    assert!(rust.next(&data, &mut tunnel).is_none());
}

#[test]
fn request_split_in_three_chunks() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    // MSPv1: Status 0x30 (Start, Version 1), Grösse 14, Befehl 1, Nutzdaten 1..14.
    let mut payload: Vec<u8> = (1..=14).collect();
    let first = [
        0x30, 14, 1, payload[0], payload[1], payload[2], payload[3], payload[4],
    ];
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &first)));
    let second = [
        0x01,
        payload[5],
        payload[6],
        payload[7],
        payload[8],
        payload[9],
        payload[10],
        payload[11],
    ];
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &second)));
    let third = [0x02, payload[12], payload[13], 0, 0, 0, 0, 0];
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &third)));
    let req = tunnel.request();
    assert_eq!(req.command, 1);
    assert_eq!(req.payload, &payload[..]);
    payload.clear();
    tunnel.set_reply(1, false, &[42, 43]);
    rust.reply_ready();
    let (buf, len) = rust.next(&data, &mut tunnel).expect("Antwort erwartet");
    assert_eq!(buf[2], 0x7B);
    assert_eq!(&buf[5 + 6..len as usize - 1], &[42, 43]);
}

#[test]
fn wrong_version_yields_error_reply() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources {
        gps: false,
        battery: false,
        attitude: false,
        flight_mode: false,
    });
    // Status 0x70: Start, Version 3.
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x70, 0, 1, 0, 0, 0, 0, 0])));
    assert!(rust.urgent());
    let (buf, len) = rust
        .next(&data, &mut tunnel)
        .expect("Fehlerantwort erwartet");
    assert_eq!(buf[2], 0x7B);
    assert_eq!(&buf[5 + 6..len as usize - 1], &[0u8]);
    assert!(!rust.urgent());
    assert!(rust.next(&data, &mut tunnel).is_none());
}

#[test]
fn receive_ping_uses_exact_type_and_short_frames_do_nothing() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.urgent());
    // Kurzere Rahmen und 0x29 (DEVICE_INFO, nicht PING) setzen keinen Ping.
    for frame in [
        &[][..],
        &[0xEA][..],
        &[0xEA, 11][..],
        &[0xEA, 11, 0x29][..],
        &[0xEA, 11, 0x29, 0, 0][..],
    ] {
        assert!(!rust.receive(&mut tunnel, frame));
        assert!(!rust.urgent());
    }
    // Genau drei Bytes genügen; die übrigen Bytes sind egal.
    assert!(!rust.receive(&mut tunnel, &[0xFF, 0xFF, 0x28]));
    assert!(rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("DeviceInfo"),
        crsf::device_info(b"TEST"),
    );
    assert!(!rust.urgent());
    // Ping ist verbraucht: der nächste Rahmen ist GPS.
    check_frame(
        rust.next(&data, &mut tunnel).expect("GPS"),
        crsf::gps(&flight),
    );
}

#[test]
fn receive_unknown_kinds_are_ignored() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let chunk = [0x30, 4, 1, 10, 11, 12, 13, 0];
    for kind in [0x00, 0x02, 0x08, 0x29, 0x7B, 0x7D, 0xFF] {
        let mut tunnel = MspTunnel::new();
        let mut rust = ElrsTelemetry::new(sources_all());
        assert!(!rust.receive(&mut tunnel, &packet(kind, &chunk)));
        assert!(!rust.urgent());
        // Regelmäßiger Rahmen, keine MSP-Antwort.
        check_frame(
            rust.next(&data, &mut tunnel).expect("GPS"),
            crsf::gps(&flight),
        );
        // Der unbekannte Rahmen hat den Tunnel nicht gestartet.
        assert!(rust.receive(&mut tunnel, &packet(0x7A, &chunk)));
        assert_eq!(tunnel.request().command, 1);
        assert_eq!(tunnel.request().payload, &[10, 11, 12, 13]);
    }
}

#[test]
fn msp_write_accepted_like_msp_req_and_truncated_chunk_rejected() {
    let chunk = [0x30, 4, 7, 10, 11, 12, 13, 99];
    // MSP_WRITE (0x7C) wie MSP_REQ (0x7A).
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(rust.receive(&mut tunnel, &packet(0x7C, &chunk)));
    assert_eq!(tunnel.request().command, 7);
    assert_eq!(tunnel.request().payload, &[10, 11, 12, 13]);
    // 12 statt 13 Bytes: der 8-Byte-Block fehlt, nichts wird akzeptiert.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    let truncated = [0xEA, 10, 0x7A, 0, 0, 0x30, 4, 7, 10, 11, 12, 13];
    assert!(!rust.receive(&mut tunnel, &truncated));
    assert!(!rust.urgent());
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &chunk)));
    // Fünf Bytes sind zu kurz.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.receive(&mut tunnel, &[0xEA, 11, 0x7A, 0, 0]));
    assert!(!rust.urgent());
    // Bytes nach dem 8-Byte-Block sind egal.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    let mut long = [0u8; 14];
    long[..13].copy_from_slice(&packet(0x7A, &chunk));
    long[13] = 0xFF;
    assert!(rust.receive(&mut tunnel, &long));
    assert_eq!(tunnel.request().payload, &[10, 11, 12, 13]);
    // Gemischte Arten in einer Anfrage.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x30, 14, 1, 1, 2, 3, 4, 5])));
    assert!(!rust.receive(&mut tunnel, &packet(0x7C, &[0x01, 6, 7, 8, 9, 10, 11, 12])));
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &[0x02, 13, 14, 0, 0, 0, 0, 0])));
    assert_eq!(tunnel.request().payload, (1..=14).collect::<Vec<_>>());
}

#[test]
fn msp_v2_request_in_one_chunk() {
    for kind in [0x7A, 0x7C] {
        let mut tunnel = MspTunnel::new();
        let mut rust = ElrsTelemetry::new(sources_all());
        // Version 2: Status, Flags, Befehl und Größe als LE, dann Nutzdaten.
        assert!(rust.receive(&mut tunnel, &packet(kind, &[0x50, 0, 1, 0, 1, 0, 42, 0])));
        assert_eq!(tunnel.request().command, 1);
        assert_eq!(tunnel.request().flags, 0);
        assert_eq!(tunnel.request().payload, &[42]);
    }
}

#[test]
fn sources_sensor_and_feature_boundaries() {
    let (_, cfg) = cfg_with_disabled(0);
    // Ohne TELEMETRY ist alles aus.
    let s = Sources::new(&cfg, FEATURE_GPS, true, true, true);
    assert!(!s.gps && !s.battery && !s.attitude && !s.flight_mode);
    // Nur TELEMETRY, ohne GPS-Funktion und ohne Sensoren.
    let s = Sources::new(&cfg, FEATURE_TELEMETRY, false, false, false);
    assert!(!s.gps && !s.battery && !s.attitude && s.flight_mode);
    // GPS-Funktion allein steuert GPS.
    let s = Sources::new(&cfg, FEATURE_TELEMETRY | FEATURE_GPS, false, false, false);
    assert!(s.gps && !s.battery && !s.attitude && s.flight_mode);
    // GPS braucht genau einen der vier Sensoren.
    let gps_mask = sensor::ALTITUDE | sensor::LAT_LONG | sensor::GROUND_SPEED | sensor::HEADING;
    let (_, cfg_all) = cfg_with_disabled(gps_mask);
    assert!(
        !Sources::new(
            &cfg_all,
            FEATURE_TELEMETRY | FEATURE_GPS,
            false,
            false,
            false
        )
        .gps
    );
    for bit in [
        sensor::ALTITUDE,
        sensor::LAT_LONG,
        sensor::GROUND_SPEED,
        sensor::HEADING,
    ] {
        let (_, cfg_one) = cfg_with_disabled(gps_mask ^ bit);
        assert!(
            Sources::new(
                &cfg_one,
                FEATURE_TELEMETRY | FEATURE_GPS,
                false,
                false,
                false
            )
            .gps
        );
    }
    // Akku: Spannung braucht VOLTAGE, Strom braucht CURRENT oder FUEL.
    let (_, cfg_v) = cfg_with_disabled(sensor::VOLTAGE);
    assert!(!Sources::new(&cfg_v, FEATURE_TELEMETRY, false, true, false).battery);
    assert!(Sources::new(&cfg, FEATURE_TELEMETRY, false, true, false).battery);
    let (_, cfg_both) = cfg_with_disabled(sensor::CURRENT | sensor::FUEL);
    assert!(!Sources::new(&cfg_both, FEATURE_TELEMETRY, false, false, true).battery);
    for bit in [sensor::CURRENT, sensor::FUEL] {
        let (_, cfg_one) = cfg_with_disabled((sensor::CURRENT | sensor::FUEL) ^ bit);
        assert!(Sources::new(&cfg_one, FEATURE_TELEMETRY, false, false, true).battery);
    }
    // Oder-Verknüpfung: eine ausgeschaltete Spannung kann durch Strom ersetzt werden.
    let (_, cfg_or) = cfg_with_disabled(sensor::VOLTAGE);
    assert!(Sources::new(&cfg_or, FEATURE_TELEMETRY, false, true, true).battery);
    let (_, cfg_all_batt) = cfg_with_disabled(sensor::VOLTAGE | sensor::CURRENT | sensor::FUEL);
    assert!(!Sources::new(&cfg_all_batt, FEATURE_TELEMETRY, false, true, true).battery);
    // Lage braucht Beschleunigung und genau einen der drei Sensoren.
    let attitude_mask = sensor::PITCH | sensor::ROLL | sensor::HEADING;
    let (_, cfg_att_all) = cfg_with_disabled(attitude_mask);
    assert!(!Sources::new(&cfg_att_all, FEATURE_TELEMETRY, true, false, false).attitude);
    for bit in [sensor::PITCH, sensor::ROLL, sensor::HEADING] {
        let (_, cfg_att_one) = cfg_with_disabled(attitude_mask ^ bit);
        assert!(Sources::new(&cfg_att_one, FEATURE_TELEMETRY, true, false, false).attitude);
    }
    assert!(!Sources::new(&cfg, FEATURE_TELEMETRY, false, false, false).attitude);
    // Flugmodus braucht MODE.
    let (_, cfg_mode) = cfg_with_disabled(sensor::MODE);
    assert!(!Sources::new(&cfg_mode, FEATURE_TELEMETRY, false, false, false).flight_mode);
    let (_, cfg_other) = cfg_with_disabled(!sensor::MODE);
    assert!(Sources::new(&cfg_other, FEATURE_TELEMETRY, false, false, false).flight_mode);
}

#[test]
fn round_robin_skips_disabled_kinds_and_wraps() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let only = |gps, battery, attitude, flight_mode| Sources {
        gps,
        battery,
        attitude,
        flight_mode,
    };
    // Nur Flugmodus: der erste Aufruf überspringt die übrigen Arten.
    let mut rust = ElrsTelemetry::new(only(false, false, false, true));
    for _ in 0..3 {
        check_frame(
            rust.next(&data, &mut MspTunnel::new())
                .expect("flight_mode"),
            crsf::flight_mode(&flight, None),
        );
    }
    // Nur Akku.
    let mut rust = ElrsTelemetry::new(only(false, true, false, false));
    for _ in 0..3 {
        check_frame(
            rust.next(&data, &mut MspTunnel::new()).expect("battery"),
            crsf::battery(&flight, &cfg),
        );
    }
    // GPS und Lage wechseln sich, Akku und Flugmodus werden übersprungen.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(only(true, false, true, false));
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("attitude"),
        crsf::attitude(&flight),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("attitude"),
        crsf::attitude(&flight),
    );
    // Akku und Flugmodus beginnen bei Akku, nicht bei GPS.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(only(false, true, false, true));
    check_frame(
        rust.next(&data, &mut tunnel).expect("battery"),
        crsf::battery(&flight, &cfg),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("flight_mode"),
        crsf::flight_mode(&flight, None),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("battery"),
        crsf::battery(&flight, &cfg),
    );
    check_frame(
        rust.next(&data, &mut tunnel).expect("flight_mode"),
        crsf::flight_mode(&flight, None),
    );
    // Alle Arten: zwei vollständige Umläufe.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    for _ in 0..2 {
        check_frame(
            rust.next(&data, &mut tunnel).expect("gps"),
            crsf::gps(&flight),
        );
        check_frame(
            rust.next(&data, &mut tunnel).expect("battery"),
            crsf::battery(&flight, &cfg),
        );
        check_frame(
            rust.next(&data, &mut tunnel).expect("attitude"),
            crsf::attitude(&flight),
        );
        check_frame(
            rust.next(&data, &mut tunnel).expect("flight_mode"),
            crsf::flight_mode(&flight, None),
        );
    }
    // Keine Arten: immer None.
    let mut rust = ElrsTelemetry::new(only(false, false, false, false));
    for _ in 0..3 {
        assert!(rust.next(&data, &mut MspTunnel::new()).is_none());
        assert!(!rust.urgent());
    }
}

#[test]
fn ping_is_consumed_once_and_does_not_advance_round_robin() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
    rust.ping();
    rust.ping();
    assert!(rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("device_info"),
        crsf::device_info(b"TEST"),
    );
    assert!(!rust.urgent());
    // Doppelter Ping ergab genau eine Gerätebeschreibung, und der Ping hat
    // die Reihenfolge nicht vorverlegt.
    check_frame(
        rust.next(&data, &mut tunnel).expect("battery"),
        crsf::battery(&flight, &cfg),
    );
    // Ping hat Vorrang vor einer offenen MSP-Antwort und zerstört sie nicht.
    tunnel.set_reply(1, false, &[9, 10]);
    rust.reply_ready();
    rust.ping();
    assert!(rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("device_info"),
        crsf::device_info(b"TEST"),
    );
    assert!(rust.urgent());
    let (buf, len) = rust.next(&data, &mut tunnel).expect("msp");
    assert_eq!(buf[2], 0x7B);
    assert_eq!(buf[3], 0xEA);
    assert_eq!(&buf[5 + 6..len as usize - 1], &[9, 10]);
    assert!(!rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("attitude"),
        crsf::attitude(&flight),
    );
}

#[test]
fn msp_reply_exact_chunk_boundaries_and_addresses() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    // Erster Block 52, folgende 57 Bytes; bei genauer Passung folgt ein
    // leerer Restblock mit nur der Sequenz.
    let cases: &[(usize, &[usize])] = &[
        (0, &[0]),
        (1, &[1]),
        (52, &[52, 0]),
        (53, &[52, 1]),
        (109, &[52, 57, 0]),
        (110, &[52, 57, 1]),
        (166, &[52, 57, 57, 0]),
        (167, &[52, 57, 57, 1]),
        (200, &[52, 57, 57, 34]),
    ];
    for (size, expected_chunks) in cases {
        let payload: Vec<u8> = (0..*size).map(|i| (i % 251) as u8).collect();
        let mut tunnel = MspTunnel::new();
        let mut rust = ElrsTelemetry::new(Sources {
            gps: false,
            battery: false,
            attitude: false,
            flight_mode: false,
        });
        tunnel.set_reply(1, false, &payload);
        rust.reply_ready();
        assert!(rust.urgent());
        let mut offset = 0;
        for (idx, chunk_len) in expected_chunks.iter().enumerate() {
            assert!(rust.urgent(), "vor Stück {idx} von {size} Bytes");
            let (buf, len) = rust.next(&data, &mut tunnel).expect("Stück");
            assert_eq!(buf[0], 0xC8);
            assert_eq!(buf[1], len - 2);
            assert_eq!(buf[2], 0x7B);
            assert_eq!(buf[3], 0xEA);
            assert_eq!(buf[4], 0xC8);
            let header = if idx == 0 { 6 } else { 1 };
            assert_eq!(len as usize, 5 + header + chunk_len + 1);
            assert!(buf[len as usize..].iter().all(|&b| b == 0));
            assert_eq!(
                &buf[5 + header..len as usize - 1],
                &payload[offset..offset + chunk_len]
            );
            if idx == 0 {
                assert_eq!(buf[5], 0x10);
                assert_eq!(buf[6], 0);
                assert_eq!(&buf[7..9], &[1, 0]);
                assert_eq!(&buf[9..11], &(*size as u16).to_le_bytes());
            } else {
                assert_eq!(buf[5], idx as u8);
            }
            offset += chunk_len;
            assert_eq!(rust.urgent(), idx + 1 < expected_chunks.len());
        }
        assert_eq!(offset, *size);
        assert!(rust.next(&data, &mut tunnel).is_none());
        assert!(!rust.urgent());
    }
}

#[test]
fn msp_reply_after_v1_request_uses_short_first_header() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    // Ein einzelner MSPv1-Anfang lässt die Version 1 bestehen; Fortsetzungen
    // setzen die Version jeweils neu und würden den langen Kopf erzwingen.
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x30, 14, 1, 1, 2, 3, 4, 5])));
    let payload: Vec<u8> = (0..200).map(|i| (i % 251) as u8).collect();
    tunnel.set_reply(1, false, &payload);
    rust.reply_ready();
    assert!(rust.urgent());
    // Version 1: erster Kopf 3 Bytes (Kapazität 55), folgende 57 Bytes.
    let expected_chunks = [55, 57, 57, 31];
    let mut offset = 0;
    for (idx, chunk_len) in expected_chunks.iter().enumerate() {
        let (buf, len) = rust.next(&data, &mut tunnel).expect("Stück");
        assert_eq!(buf[2], 0x7B);
        assert_eq!(buf[3], 0xEA);
        let header = if idx == 0 { 3 } else { 1 };
        assert_eq!(len as usize, 5 + header + chunk_len + 1);
        assert!(buf[len as usize..].iter().all(|&b| b == 0));
        assert_eq!(
            &buf[5 + header..len as usize - 1],
            &payload[offset..offset + chunk_len]
        );
        if idx == 0 {
            assert_eq!(buf[5], 0x30);
            assert_eq!(buf[6], 200);
            assert_eq!(buf[7], 1);
        } else {
            assert_eq!(buf[5], 0x20 | idx as u8);
        }
        offset += chunk_len;
        assert_eq!(rust.urgent(), idx + 1 < expected_chunks.len());
    }
    assert_eq!(offset, 200);
    assert!(!rust.urgent());
    // Die Antwort hat die Reihenfolge nicht vorverlegt.
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
}

#[test]
fn error_replies_for_write_version_and_too_big() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    // Falsche Version auch über MSP_WRITE.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources {
        gps: false,
        battery: false,
        attitude: false,
        flight_mode: false,
    });
    assert!(!rust.receive(&mut tunnel, &packet(0x7C, &[0x70, 0, 1, 0, 0, 0, 0, 0])));
    assert!(rust.urgent());
    let (buf, len) = rust.next(&data, &mut tunnel).expect("Fehlerantwort");
    assert_eq!(buf[2], 0x7B);
    assert_eq!(buf[3], 0xEA);
    // Fehlerantwort: Start | Version 3 | Fehler-Flag, langer Kopf.
    assert_eq!(buf[5], 0xF0);
    assert_eq!(&buf[5 + 6..len as usize - 1], &[0]);
    assert!(!rust.urgent());
    assert!(rust.next(&data, &mut tunnel).is_none());
    // Zu große Anfrage (193) über beide Arten.
    for kind in [0x7A, 0x7C] {
        let mut tunnel = MspTunnel::new();
        let mut rust = ElrsTelemetry::new(Sources {
            gps: false,
            battery: false,
            attitude: false,
            flight_mode: false,
        });
        assert!(!rust.receive(&mut tunnel, &packet(kind, &[0x30, 193, 1, 1, 2, 3, 4, 5])));
        assert!(rust.urgent());
        let (buf, len) = rust.next(&data, &mut tunnel).expect("Fehlerantwort");
        assert_eq!(buf[2], 0x7B);
        assert_eq!(buf[3], 0xEA);
        // Fehlerantwort: Start | Version 1 | Fehler-Flag, kurzer Kopf.
        assert_eq!(buf[5], 0xB0);
        assert_eq!(buf[6], 1);
        assert_eq!(buf[7], 1);
        assert_eq!(&buf[5 + 3..len as usize - 1], &[3]);
        assert!(!rust.urgent());
    }
    // 192 ist nicht zu groß: nur ein unvollständiger Anfang.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x30, 192, 1, 1, 2, 3, 4, 5])));
    assert!(!rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
}

#[test]
fn partial_request_does_not_block_regular_frames_and_sequence_error_resets() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x30, 14, 1, 1, 2, 3, 4, 5])));
    assert!(!rust.urgent());
    check_frame(
        rust.next(&data, &mut tunnel).expect("gps"),
        crsf::gps(&flight),
    );
    // Falsche Sequenz bricht die Anfrage ab.
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x02, 6, 7, 8, 9, 10, 11, 12])));
    assert!(!rust.urgent());
    let single = [0x30, 4, 1, 10, 11, 12, 13, 0];
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &single)));
    assert_eq!(tunnel.request().payload, &[10, 11, 12, 13]);
    // Fortsetzung ohne Anfang ist nichts.
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(sources_all());
    assert!(!rust.receive(&mut tunnel, &packet(0x7A, &[0x01, 1, 2, 3, 4, 5, 6, 7])));
    assert!(!rust.urgent());
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &single)));
}

#[test]
fn frame_contents_use_rescue_min_sats_board_and_config() {
    let flight = FlightData {
        features: FEATURE_GPS,
        gps: GpsData {
            num_sat: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let (_, cfg) = cfg_with_disabled(0);
    // rescue_min_sats wird weitergegeben: 3 < 4 ergibt '?' statt '*'.
    let data = Data {
        flight: &flight,
        config: &cfg,
        rescue_min_sats: Some(4),
        board: b"OTHER",
    };
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources {
        gps: false,
        battery: false,
        attitude: false,
        flight_mode: true,
    });
    check_frame(
        rust.next(&data, &mut tunnel).expect("flight_mode"),
        crsf::flight_mode(&flight, Some(4)),
    );
    assert_ne!(
        crsf::flight_mode(&flight, Some(4)).as_slice(),
        crsf::flight_mode(&flight, None).as_slice()
    );
    // board wird weitergegeben.
    rust.ping();
    check_frame(
        rust.next(&data, &mut tunnel).expect("device_info"),
        crsf::device_info(b"OTHER"),
    );
    let data_empty = Data {
        flight: &flight,
        config: &cfg,
        rescue_min_sats: None,
        board: b"",
    };
    rust.ping();
    check_frame(
        rust.next(&data_empty, &mut tunnel).expect("device_info"),
        crsf::device_info(b""),
    );
    // report_cell_voltage steuert den Akkuraumen.
    let flight_b = FlightData {
        battery: BatteryData {
            voltage: 1200,
            cell_count: 3,
            amperage: 5000,
            mah_drawn: 1234,
            ..Default::default()
        },
        ..Default::default()
    };
    let (_, cfg_cell0) = cfg_with_disabled(0);
    let mut cfg_cell = cfg_cell0;
    cfg_cell.report_cell_voltage = 1;
    let data_cell = Data {
        flight: &flight_b,
        config: &cfg_cell,
        rescue_min_sats: None,
        board: b"",
    };
    let mut rust_b = ElrsTelemetry::new(Sources {
        gps: false,
        battery: true,
        attitude: false,
        flight_mode: false,
    });
    check_frame(
        rust_b
            .next(&data_cell, &mut MspTunnel::new())
            .expect("battery"),
        crsf::battery(&flight_b, &cfg_cell),
    );
    let data_legacy = Data {
        flight: &flight_b,
        config: &cfg_cell0,
        rescue_min_sats: None,
        board: b"",
    };
    let mut rust_l = ElrsTelemetry::new(Sources {
        gps: false,
        battery: true,
        attitude: false,
        flight_mode: false,
    });
    check_frame(
        rust_l
            .next(&data_legacy, &mut MspTunnel::new())
            .expect("battery"),
        crsf::battery(&flight_b, &cfg_cell0),
    );
    assert_ne!(
        crsf::battery(&flight_b, &cfg_cell).as_slice(),
        crsf::battery(&flight_b, &cfg_cell0).as_slice()
    );
}

#[test]
fn sources_default_is_all_off() {
    let sources = Sources::default();
    assert_eq!(
        sources,
        Sources {
            gps: false,
            battery: false,
            attitude: false,
            flight_mode: false,
        }
    );
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut rust = ElrsTelemetry::new(sources);
    assert!(!rust.urgent());
    assert!(rust.next(&data, &mut MspTunnel::new()).is_none());
}

#[test]
fn sequence_matches_c_with_disabled_mask() {
    let c = boot();
    let (_, cfg) = cfg_with_disabled(0);
    assert_eq!(
        init(
            &c,
            FEATURE_TELEMETRY | FEATURE_GPS,
            sensors::ACC,
            0,
            true,
            true
        ),
        0xF
    );
    // Nur Akku (Bit 1) und Flugmodus (Bit 3) freigegeben.
    c.c.write("tlmSensors", 0xA);
    c.c.write("currentPayloadIndex", 0u8);
    c.c.write("deviceInfoReplyPending", 0u8);
    c.c.write("mspReplyPending", 0u8);
    let mut expected: Vec<(bool, u8)> = Vec::new();
    for call in 0..24 {
        if call % 5 == 2 {
            c.c.write("deviceInfoReplyPending", 1u8);
        }
        let mut len = 0u8;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        // SAFETY: Signatur aus src/main/rx/expresslrs_telemetry.h.
        let ok = unsafe {
            c.c.func::<extern "C" fn(*mut u8, *mut *mut u8) -> bool>("getNextTelemetryPayload")(
                &mut len, &mut ptr,
            )
        };
        if ok {
            // SAFETY: C zeigt auf `tlmBuffer` mit `len` Bytes.
            let frame = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
            expected.push((call % 5 == 2, frame[2]));
        }
    }
    let flight = FlightData::default();
    let mut rust = ElrsTelemetry::new(Sources {
        gps: false,
        battery: true,
        attitude: false,
        flight_mode: true,
    });
    let mut tunnel = MspTunnel::new();
    let data = data_all(&flight, &cfg, b"TEST");
    for (ping, kind) in expected {
        if ping {
            rust.ping();
        }
        let (buf, _len) = rust.next(&data, &mut tunnel).expect("Rahmen erwartet");
        assert_eq!(buf[2], kind);
    }
    // Nichts freigegeben: C meldet immer false, Rust liefert None.
    c.c.write("tlmSensors", 0u8);
    c.c.write("currentPayloadIndex", 0u8);
    c.c.write("deviceInfoReplyPending", 0u8);
    c.c.write("mspReplyPending", 0u8);
    for _ in 0..8 {
        let mut len = 0u8;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        // SAFETY: Signatur aus src/main/rx/expresslrs_telemetry.h.
        let ok = unsafe {
            c.c.func::<extern "C" fn(*mut u8, *mut *mut u8) -> bool>("getNextTelemetryPayload")(
                &mut len, &mut ptr,
            )
        };
        assert!(!ok);
    }
    let mut rust_none = ElrsTelemetry::new(Sources::default());
    assert!(rust_none.next(&data, &mut tunnel).is_none());
    assert!(rust_none.next(&data, &mut tunnel).is_none());
}

#[test]
fn msp_reply_v1_jumbo_first_header() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources::default());
    // MSPv1, Grösse 1, Befehl 1, Nutzdaten [42].
    assert!(rust.receive(&mut tunnel, &packet(0x7A, &[0x30, 1, 1, 42, 0, 0, 0, 0])));
    assert_eq!(tunnel.request().payload, &[42]);
    let payload: Vec<u8> = (0..300).map(|i| (i % 251) as u8).collect();
    tunnel.set_reply(1, false, &payload);
    rust.reply_ready();
    let mut assembled: Vec<u8> = Vec::new();
    let mut chunk_lens: Vec<usize> = Vec::new();
    let mut first = true;
    while rust.urgent() {
        let (buf, len) = rust.next(&data, &mut tunnel).expect("Teilrahmen erwartet");
        assert_eq!(buf[2], 0x7B);
        assert_eq!(buf[3], 0xEA);
        if first {
            // Jumbo-Kopf: Start, Version 1, 0xff, Befehl, Grösse 300 als LE.
            assert_eq!(buf[5], 0x30);
            assert_eq!(buf[6], 0xff);
            assert_eq!(buf[7], 1);
            assert_eq!(&buf[8..10], &[44, 1]);
            first = false;
        }
        let header = if chunk_lens.is_empty() { 5 } else { 1 };
        let chunk = &buf[5 + header..len as usize - 1];
        chunk_lens.push(chunk.len());
        assembled.extend_from_slice(chunk);
    }
    assert_eq!(chunk_lens, vec![53, 57, 57, 57, 57, 19]);
    assert_eq!(assembled, payload);
}

#[test]
fn multiple_replies_sent_in_order() {
    let (_, cfg) = cfg_with_disabled(0);
    let flight = FlightData::default();
    let data = data_all(&flight, &cfg, b"TEST");
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources::default());
    for (command, payload) in [
        (1u16, vec![10, 11, 12]),
        (2u16, vec![20, 21, 22, 23, 24, 25, 26, 27, 28, 29]),
    ] {
        tunnel.set_reply(command, false, &payload);
        rust.reply_ready();
        let mut assembled: Vec<u8> = Vec::new();
        let mut first = true;
        while rust.urgent() {
            let frame = rust.next(&data, &mut tunnel).expect("Teilrahmen erwartet");
            assembled.extend_from_slice(reply_payload(&frame, first));
            first = false;
        }
        assert_eq!(assembled, payload);
        assert!(rust.next(&data, &mut tunnel).is_none());
    }
}

#[test]
fn receive_frame_longer_than_13_uses_first_chunk() {
    let mut tunnel = MspTunnel::new();
    let mut rust = ElrsTelemetry::new(Sources::default());
    // 16 Bytes: Art an Byte 2, Nutzdaten an Bytes 5..13, danach wird ignoriert.
    let frame = [
        0xC8, 15, 0x7A, 0, 0, 0x30, 4, 1, 10, 11, 12, 13, 0, 0xEE, 0xEE, 0xEE,
    ];
    assert!(rust.receive(&mut tunnel, &frame));
    assert_eq!(tunnel.request().command, 1);
    assert_eq!(tunnel.request().payload, &[10, 11, 12, 13]);
}
