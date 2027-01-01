// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_common::mavlink::Encoder;
use bf_config::gen_pg::{MixerConfig, TelemetryConfig};
use bf_io::data::{arming_flag, flight_mode, sensors, state_flag, FlightData};
use bf_io::telemetry::mavlink::messages::{send_output, OUTPUTS};
use bf_io::telemetry::mavlink::MavInput;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

/// C-Funktionen in der Reihenfolge von [`OUTPUTS`].
const C_NAMES: [&str; 10] = [
    "mavlink.c:mavlinkSendSystemStatus",
    "mavlink.c:mavlinkSendRCChannelsAndRSSI",
    "mavlink.c:mavlinkSendGpsRaw",
    "mavlink.c:mavlinkSendGpsGlobalPosition",
    "mavlink.c:mavlinkSendGpsGlobalOrigin",
    "mavlink.c:mavlinkSendHomePosition",
    "mavlink.c:mavlinkSendAttitude",
    "mavlink.c:mavlinkSendHeartbeat",
    "mavlink.c:mavlinkSendHUD",
    "mavlink.c:mavlinkSendBatteryStatus",
];

/// Eingang für Rust aus derselben Uhr wie C: `micros()` und `millis()` des Shims.
fn input<'a>(
    us: u64,
    d: &'a FlightData,
    cfg: &'a TelemetryConfig,
    mixer_mode: u8,
    clock_ms: i64,
) -> MavInput<'a> {
    MavInput {
        now_us: us as u32,
        now_ms: (us / 1000) as u32,
        data: d,
        cfg,
        mixer_mode,
        clock_ms,
        uid: [0; 3],
    }
}

/// Vergleicht GLOBAL_POSITION_INT: C schreibt `micros()` statt `millis()` in
/// `time_boot_ms` (F-108). Die vier Zeitbytes und die Prüfsumme sind vom Vergleich
/// ausgenommen; der Rest inklusive Kopf muss gleich sein.
fn compare_global_position(c: &[u8], r: &[u8], us: u32, what: &str) {
    if c.is_empty() && r.is_empty() {
        // Ohne GPS-Sensor senden beide nichts.
        return;
    }
    assert!(
        !c.is_empty() && !r.is_empty(),
        "{what}: nur eine Seite sendet"
    );
    // Rahmen: 10 Byte Kopf, Nutzdaten, 2 Byte Prüfsumme
    assert!(c.len() >= 12 && r.len() >= 12, "{what}: zu kurzer Rahmen");
    let (lc, lr) = (c.len() - 12, r.len() - 12);
    // Die Zeit in C prüfen: micros() = us (Zeiten unter 71 Minuten)
    let micros = us.to_le_bytes();
    for i in 0..lc.min(4) {
        assert_eq!(c[10 + i], micros[i], "{what}: C-Zeitbyte {i}");
    }
    assert_eq!(c[0], r[0], "{what}: Startbyte");
    assert_eq!(&c[2..10], &r[2..10], "{what}: Kopf");
    if lc == lr {
        assert_eq!(c[1], r[1], "{what}: Länge");
        for i in 4..lc {
            assert_eq!(c[10 + i], r[10 + i], "{what}: Nutzbyte {i}");
        }
    } else {
        // Nur möglich, wenn alle Nutzbytes ab Index 4 null sind und die
        // unterschiedliche Zeit verschieden weit getrimmt wird (F-108).
        assert!(lc.min(lr) <= 4, "{what}: Längen {lc} und {lr}");
        for i in 4..lc.max(lr) {
            let b = if i < lc { c[10 + i] } else { r[10 + i] };
            assert_eq!(b, 0, "{what}: Nutzbyte {i}");
        }
    }
}

/// 2000 zufällige Flugzustände je Nachricht gegen das C-Original, Zeiten unter 71 Minuten.
#[test]
fn matches_c() {
    let mut rng = Rng::new(7);
    for (id, c_name) in OUTPUTS.iter().copied().zip(C_NAMES) {
        let (fc, cfg) = boot_telemetry(5, |_| {});
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
        let mut encoder = Encoder::default();
        let mut pipe = Pipe::default();
        let mut us = 1_000_000u64;
        let mut sent = 0;
        for n in 0..2000 {
            us += 1_000 + u64::from(rng.next_u32() % 40_000);
            let mut d = random_data(&mut rng);
            // Kanalzahl über den Rahmen hinaus variieren, damit auch die
            // Kanäle ab channel_count als 0 gesendet werden
            d.channel_count = (rng.next_u32() % 19) as u8;
            apply(&fc, &d);
            fc.set_time(us);
            fc.call(c_name);
            let c = fc.serial_tx(PORT);
            let inp = input(us, &d, &tcfg, mixer_mode, 0);
            send_output(id, &inp, &mut encoder, &mut pipe);
            let what = format!("Nachricht {id}, Aufruf {n}");
            if id == 33 {
                compare_global_position(&c, &pipe.tx, us as u32, &what);
            } else {
                assert_bytes(&pipe.tx, &c, &what);
            }
            if !pipe.tx.is_empty() {
                sent += 1;
            }
            pipe.tx.clear();
        }
        assert!(sent >= 100, "Nachricht {id} nur {sent} mal gesendet");
    }
}

/// report_cell_voltage 0 und 1 mit 0, 1, 4, 10, 12, 14 und 15 Zellen.
#[test]
fn battery_cells() {
    let mut rng = Rng::new(11);
    for report in [0u8, 1] {
        let (fc, cfg) = boot_telemetry(5, |cfg| {
            cfg.get_mut::<TelemetryConfig>().report_cell_voltage = report;
        });
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
        let mut encoder = Encoder::default();
        let mut pipe = Pipe::default();
        let mut us = 1_000_000u64;
        for cells in [0u8, 1, 4, 10, 12, 14, 15] {
            for n in 0..50 {
                us += 10_000;
                let mut d = random_data(&mut rng);
                d.battery.cell_count = cells;
                d.battery.voltage_configured = 1;
                apply(&fc, &d);
                fc.set_time(us);
                fc.call("mavlink.c:mavlinkSendBatteryStatus");
                let c = fc.serial_tx(PORT);
                let inp = input(us, &d, &tcfg, mixer_mode, 0);
                send_output(147, &inp, &mut encoder, &mut pipe);
                assert_bytes(
                    &pipe.tx,
                    &c,
                    &format!("Zellen {cells}, report {report}, Aufruf {n}"),
                );
                pipe.tx.clear();
            }
        }
    }
}

/// mavlink_mah_as_heading_divisor 0, 1 und 100, mit und ohne Strommessung.
#[test]
fn hud_heading() {
    let mut rng = Rng::new(13);
    for divisor in [0u16, 1, 100] {
        let (fc, cfg) = boot_telemetry(5, |cfg| {
            cfg.get_mut::<TelemetryConfig>()
                .mavlink_mah_as_heading_divisor = divisor;
        });
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
        let mut encoder = Encoder::default();
        let mut pipe = Pipe::default();
        let mut us = 1_000_000u64;
        for amperage_configured in [0u8, 1] {
            for n in 0..100 {
                us += 10_000;
                let mut d = random_data(&mut rng);
                d.battery.amperage_configured = amperage_configured;
                apply(&fc, &d);
                fc.set_time(us);
                fc.call("mavlink.c:mavlinkSendHUD");
                let c = fc.serial_tx(PORT);
                let inp = input(us, &d, &tcfg, mixer_mode, 0);
                send_output(74, &inp, &mut encoder, &mut pipe);
                assert_bytes(
                    &pipe.tx,
                    &c,
                    &format!("Divisor {divisor}, Strom {amperage_configured}, Aufruf {n}"),
                );
                pipe.tx.clear();
            }
        }
    }
}

/// Alle mixer_mode 0 bis 27 und jeder Flugmodus einzeln, dazu Failsafe und
/// Kombinationen für die Reihenfolge in mavlinkComputeCustomMode.
#[test]
fn heartbeat_modes() {
    let mut rng = Rng::new(17);
    let (fc, mut cfg) = boot_telemetry(5, |_| {});
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    let mut us = 1_000_000u64;
    let mut d = random_data(&mut rng);
    // (Flugmodi, failsafeIsActive, bewaffnet)
    let cases: [(u16, u8, bool); 21] = [
        (0, 0, false),
        (flight_mode::ANGLE, 0, false),
        (flight_mode::HORIZON, 0, false),
        (flight_mode::MAG, 0, false),
        (flight_mode::ALT_HOLD, 0, false),
        (flight_mode::POS_HOLD, 0, false),
        (flight_mode::HEADFREE, 0, false),
        (flight_mode::CHIRP, 0, false),
        (flight_mode::PASSTHRU, 0, false),
        (flight_mode::FAILSAFE, 0, false),
        (flight_mode::GPS_RESCUE, 0, false),
        (flight_mode::AUTOPILOT, 0, false),
        (flight_mode::LAUNCH, 0, false),
        (0, 1, false), // failsafeIsActive allein
        (flight_mode::ANGLE | flight_mode::HORIZON, 0, false), // HORIZON vor ANGLE
        (flight_mode::ANGLE | flight_mode::ALT_HOLD, 0, false), // ALT_HOLD vor ANGLE
        (flight_mode::GPS_RESCUE | flight_mode::AUTOPILOT, 0, false), // RTL vor AUTOPILOT
        (flight_mode::FAILSAFE | flight_mode::GPS_RESCUE, 0, false), // FAILSAFE zuerst
        (flight_mode::ANGLE, 0, true),
        (flight_mode::ANGLE, 1, true), // bewaffnet mit Failsafe
        (0, 0, true),
    ];
    for mixer in 0..28u8 {
        cfg.get_mut::<MixerConfig>().mixerMode = mixer;
        fc.set_config(&cfg);
        for (flags, failsafe, armed) in cases {
            us += 10_000;
            d.flight_mode_flags = flags;
            d.failsafe_active = failsafe;
            d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            apply(&fc, &d);
            fc.set_time(us);
            fc.call("mavlink.c:mavlinkSendHeartbeat");
            let c = fc.serial_tx(PORT);
            let inp = input(us, &d, &tcfg, mixer, 0);
            send_output(0, &inp, &mut encoder, &mut pipe);
            assert_bytes(
                &pipe.tx,
                &c,
                &format!("Mixer {mixer}, Modi {flags:#06x}, Failsafe {failsafe}, scharf {armed}"),
            );
            pipe.tx.clear();
        }
    }
}

/// Uhrzeit wie in tests/telemetry_srxl.rs über rtcSet (*const i64, ms);
/// unbekannte Uhrzeit ohne rtcSet.
#[test]
fn clock() {
    let mut rng = Rng::new(19);
    let (fc, cfg) = boot_telemetry(5, |_| {});
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    let d = random_data(&mut rng);
    let mut us = 1_000_000u64;

    let rtc_set = |fc: &Fc, t: i64| {
        // SAFETY: Signatur aus common/time.h.
        unsafe { fc.func::<extern "C" fn(*const i64) -> bool>("rtcSet")(&t) };
    };

    // Unbekannte Uhrzeit: rtcSet nie aufgerufen, rtcHasTime() ist falsch
    for n in 0..20 {
        us += 10_000;
        apply(&fc, &d);
        fc.set_time(us);
        fc.call("mavlink.c:mavlinkSendSystemStatus");
        let c = fc.serial_tx(PORT);
        let inp = input(us, &d, &tcfg, mixer_mode, 0);
        send_output(1, &inp, &mut encoder, &mut pipe);
        assert_bytes(&pipe.tx, &c, &format!("ohne Uhr, Aufruf {n}"));
        pipe.tx.clear();
    }

    // Gestellte Uhr, Aufruf zur gleichen Zeit: rtcGet liefert den gesetzten Wert.
    // rtcSet(t) setzt started = t - millis(); rtcHasTime() ist started != 0.
    for (n, t) in [
        1_700_000_000_000i64,
        1_700_000_000_001,
        86_400_000,
        0,
        -5_000,
        4_294_967_000,
    ]
    .into_iter()
    .enumerate()
    {
        us += 10_000;
        apply(&fc, &d);
        fc.set_time(us);
        rtc_set(&fc, t);
        let ms = (us / 1000) as i64;
        // Was C in mavlinkSendSystemTime sieht: rtcHasTime() && rtcGet() > 0
        let clock_ms = if t - ms != 0 { t } else { 0 };
        fc.call("mavlink.c:mavlinkSendSystemStatus");
        let c = fc.serial_tx(PORT);
        let inp = input(us, &d, &tcfg, mixer_mode, clock_ms);
        send_output(1, &inp, &mut encoder, &mut pipe);
        assert_bytes(&pipe.tx, &c, &format!("Uhr {t}, Aufruf {n}"));
        pipe.tx.clear();
    }

    // Die Uhr läuft weiter: rtcGet() = started + millis()
    let t0 = 1_700_000_000_000i64;
    apply(&fc, &d);
    fc.set_time(us);
    rtc_set(&fc, t0);
    let ms0 = (us / 1000) as i64;
    for n in 0..20 {
        us += 60_000; // je eine Minute weiter
        apply(&fc, &d);
        fc.set_time(us);
        let clock_ms = t0 + ((us / 1000) as i64 - ms0);
        fc.call("mavlink.c:mavlinkSendSystemStatus");
        let c = fc.serial_tx(PORT);
        let inp = input(us, &d, &tcfg, mixer_mode, clock_ms);
        send_output(1, &inp, &mut encoder, &mut pipe);
        assert_bytes(&pipe.tx, &c, &format!("laufende Uhr, Aufruf {n}"));
        pipe.tx.clear();
    }
}

/// Unbekannte Nummer sendet nichts; SYSTEM_TIME (2) ist keine regelmässige
/// Nachricht und folgt nur auf SYS_STATUS.
#[test]
fn unknown_output() {
    let (fc, cfg) = boot_telemetry(5, |_| {});
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
    let mut rng = Rng::new(23);
    let d = random_data(&mut rng);
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    let us = 1_000_000u64;
    let inp = input(us, &d, &tcfg, mixer_mode, 0);
    for id in [2u32, 4, 5, 999, u32::MAX] {
        send_output(id, &inp, &mut encoder, &mut pipe);
        assert!(pipe.tx.is_empty(), "Nummer {id} hat gesendet");
    }
    // Der Encoder blieb unangetastet: die nächste echte Nachricht hat Laufnummer 0
    apply(&fc, &d);
    fc.set_time(us);
    fc.call("mavlink.c:mavlinkSendAttitude");
    let c = fc.serial_tx(PORT);
    send_output(30, &inp, &mut encoder, &mut pipe);
    assert_bytes(&pipe.tx, &c, "Laufnummer nach unbekannten Nummern");
}

/// Randwerte ausserhalb der Zufallsbereiche von [`random_data`]: negative Winkel
/// und mAh, RSSI über 1023, Überlauf bei `* 10` in `uint16_t`, Strom ausserhalb
/// `int16_t`, Kanalzahl 255. Deckt die Umwandlungen ab, bei denen Rust und C
/// verschieden reagieren könnten (Überlauf gegen Sättigung, Rundungsrichtung).
#[test]
fn edge_values() {
    let (fc, cfg) = boot_telemetry(5, |cfg| {
        let t = cfg.get_mut::<TelemetryConfig>();
        t.report_cell_voltage = 1;
        t.mavlink_mah_as_heading_divisor = 100;
    });
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    let mut us = 1_000_000u64;
    let mut rng = Rng::new(29);
    let base = random_data(&mut rng);

    let mut case = |d: &FlightData, id: u32, c_name: &str, what: &str| {
        us += 10_000;
        apply(&fc, d);
        fc.set_time(us);
        fc.call(c_name);
        let c = fc.serial_tx(PORT);
        let inp = input(us, d, &tcfg, mixer_mode, 0);
        send_output(id, &inp, &mut encoder, &mut pipe);
        assert!(!pipe.tx.is_empty(), "{what}: Rust hat nichts gesendet");
        if id == 33 {
            compare_global_position(&c, &pipe.tx, us as u32, what);
        } else {
            assert_bytes(&pipe.tx, &c, what);
        }
        pipe.tx.clear();
    };

    let mut d = base;
    d.sensors |= sensors::GPS;
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    d.gps.num_sat = 10;

    // Negative Winkel bis an die int16-Grenze; -pitch und yaw * 10 laufen über.
    d.attitude = [-32768, -32768, -32768];
    case(
        &d,
        30,
        "mavlink.c:mavlinkSendAttitude",
        "Winkel int16-Minimum",
    );
    case(
        &d,
        33,
        "mavlink.c:mavlinkSendGpsGlobalPosition",
        "Kurs int16-Minimum",
    );

    // Ganzzahldivision rundet gegen null, nicht abwärts.
    d.attitude = [0, 0, -25];
    d.battery.amperage_configured = 0;
    case(&d, 74, "mavlink.c:mavlinkSendHUD", "Gieren -25");
    d.attitude = [0, 0, -32768];
    case(&d, 74, "mavlink.c:mavlinkSendHUD", "Gieren int16-Minimum");
    d.battery.amperage_configured = 1;
    d.battery.mah_drawn = -1;
    case(&d, 74, "mavlink.c:mavlinkSendHUD", "mAh -1 durch 100");
    d.battery.mah_drawn = -70_000;
    case(&d, 74, "mavlink.c:mavlinkSendHUD", "mAh -70000 durch 100");

    // RSSI über 1023; Kanalzahl über die acht gesendeten Kanäle hinaus.
    d.rssi = 1024;
    d.channel_count = 255;
    case(
        &d,
        35,
        "mavlink.c:mavlinkSendRCChannelsAndRSSI",
        "RSSI 1024, Kanäle 255",
    );
    d.rssi = 65_535;
    case(
        &d,
        35,
        "mavlink.c:mavlinkSendRCChannelsAndRSSI",
        "RSSI 65535",
    );

    // Überlauf bei * 10 in uint16_t; Strom ausserhalb int16_t.
    d.battery.voltage = 65_535;
    d.battery.voltage_configured = 1;
    d.battery.state = 0;
    d.battery.cell_count = 3;
    d.battery.capacity = 0;
    d.battery.amperage = 40_000;
    d.battery.amperage_configured = 1;
    d.battery.mah_drawn = 70_000;
    case(
        &d,
        1,
        "mavlink.c:mavlinkSendSystemStatus",
        "Spannung 65535, Strom 40000",
    );
    case(
        &d,
        147,
        "mavlink.c:mavlinkSendBatteryStatus",
        "Zellspannung und Strom überlaufen",
    );
    d.battery.amperage = -40_000;
    case(
        &d,
        147,
        "mavlink.c:mavlinkSendBatteryStatus",
        "Strom -40000",
    );

    // groundCourse * 10 überläuft uint16_t; altCm * 10 bleibt im int32-Bereich.
    d.gps.ground_course = 65_535;
    d.gps.alt_cm = 200_000_000;
    case(
        &d,
        24,
        "mavlink.c:mavlinkSendGpsRaw",
        "Kurs 65535, Höhe 200000000",
    );
}
