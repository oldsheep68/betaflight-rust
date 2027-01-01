// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::TelemetryConfig;
use bf_io::data::{sensors, state_flag, FlightData};
use bf_io::telemetry::hott::{Direction, Hott};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

/// Anfragen, die in `matches_c` dazwischen in beide Eingänge kommen. Kein Byte
/// 0x7F: der Textmodus ist in C schon eingeschaltet und folgt in Rust erst
/// in einer späteren Aufgabe.
const REQUESTS: &[&[u8]] = &[
    &[0x80, 0x8A],       // GPS-Modul
    &[0x80, 0x8E],       // Elektro-Modul
    &[0x80, 0x89],       // Vario: darauf gibt es keine Antwort
    &[0x00, 0x8E],       // Lesefehler des hohen Bits, wie 0x80 gewertet
    &[0x80],             // einzelnes Byte
    &[0x8E],             // einzelnes Byte
    &[0x00],             // einzelnes Byte
    &[0x80, 0x8E, 0x00], // drei Bytes auf einmal: verworfen
    &[0x11, 0x22, 0x33], // drei Bytes auf einmal: verworfen
];

/// Ruft `handleHoTTTelemetry(us)` mit gestellter Uhr auf.
fn at(fc: &Fc, us: u32) {
    fc.set_time(u64::from(us));
    // SAFETY: Signatur aus telemetry/hott.h.
    unsafe { fc.func::<extern "C" fn(u32)>("handleHoTTTelemetry")(us) }
}

/// Breite und Länge ab 0: C rechnet negative Koordinaten falsch (F-045), der
/// Einzelvergleich steht in `f045_south_west_uses_magnitude`.
fn non_negative(d: &mut FlightData) {
    d.gps.lat = d.gps.lat.wrapping_abs();
    d.gps.lon = d.gps.lon.wrapping_abs();
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut n = 0usize;
    let (mut eam, mut gps) = (0usize, 0usize);
    // 200 Abläufe zu je 1000 Aufrufen, verteilt auf die Alarmabstände 0, 1 und 5 s
    for (alarm, runs) in [(0u8, 67usize), (1, 67), (5, 66)] {
        let (fc, cfg) = boot_telemetry(2, |c| {
            c.get_mut::<TelemetryConfig>().hottAlarmSoundInterval = alarm;
        });
        let cfg = *cfg.get::<TelemetryConfig>();
        let mut rust = Hott::new();
        let mut port = Pipe::default();
        // C startet in Empfang (MODE_RX = 1)
        assert_eq!(fc.uart_settings(PORT).map(|(_, mode, _)| mode), Some(1));
        assert_eq!(rust.direction(), Direction::Receive);
        let mut now_us = 1_000_000u32;
        let mut d = random_data(&mut rng);
        non_negative(&mut d);
        let mut stream = Vec::new();
        for _ in 0..runs {
            for call in 0..1000usize {
                // Abstand 200 bis 3000 µs
                now_us = now_us.wrapping_add(200 + rng.next_u32() % 2801);
                if call.is_multiple_of(50) {
                    d = random_data(&mut rng);
                    non_negative(&mut d);
                }
                if rng.next_u32().is_multiple_of(12) {
                    let request = REQUESTS[(rng.next_u32() % REQUESTS.len() as u32) as usize];
                    fc.serial_rx(PORT, request);
                    port.rx.extend(request.iter().copied());
                }
                apply(&fc, &d);
                at(&fc, now_us);
                rust.process(now_us, now_us / 1000, &d, &cfg, &mut port);
                let rust_bytes = std::mem::take(&mut port.tx);
                let c_bytes = fc.serial_tx(PORT);
                assert_bytes(&rust_bytes, &c_bytes, &format!("Aufruf {n}"));
                stream.extend_from_slice(&rust_bytes);
                // Betriebsart: 1 Empfang, 2 Senden
                let mode = fc.uart_settings(PORT).map(|(_, mode, _)| mode);
                let expected = match rust.direction() {
                    Direction::Receive => 1,
                    Direction::Send => 2,
                };
                assert_eq!(mode, Some(expected), "Aufruf {n}: Betriebsart");
                n += 1;
            }
        }
        for w in stream.windows(2) {
            match w {
                [0x7C, 0x8E] => eam += 1,
                [0x7C, 0x8A] => gps += 1,
                _ => {}
            }
        }
    }
    assert_eq!(n, 200_000);
    // Beide Antwortarten müssen vorgekommen sein, damit der Vergleich trug
    assert!(eam > 100, "EAM-Antworten: {eam}");
    assert!(gps > 100, "GPS-Antworten: {gps}");
}

/// Ein Aufruf auf beiden Seiten zur Zeit `now_us`; prüft die Betriebsart und
/// liefert die gesendeten Bytes beider Seiten.
fn step(
    fc: &Fc,
    rust: &mut Hott,
    port: &mut Pipe,
    d: &FlightData,
    cfg: &TelemetryConfig,
    now_us: u32,
) -> (Vec<u8>, Vec<u8>) {
    apply(fc, d);
    at(fc, now_us);
    rust.process(now_us, now_us / 1000, d, cfg, port);
    let rust_bytes = std::mem::take(&mut port.tx);
    let c_bytes = fc.serial_tx(PORT);
    let mode = fc.uart_settings(PORT).map(|(_, mode, _)| mode);
    let expected = match rust.direction() {
        Direction::Receive => 1,
        Direction::Send => 2,
    };
    assert_eq!(mode, Some(expected), "Betriebsart bei {now_us} µs");
    (rust_bytes, c_bytes)
}

/// Fragt `address` an und sammelt die Antworten beider Seiten über 60 Aufrufe
/// im Abstand von 3000 µs ab `start_us` (genug für Handschlag, 45 Bytes und
/// den Rückweg in den Empfang).
fn ask(
    fc: &Fc,
    rust: &mut Hott,
    port: &mut Pipe,
    d: &FlightData,
    cfg: &TelemetryConfig,
    address: u8,
    start_us: u32,
) -> (Vec<u8>, Vec<u8>) {
    fc.serial_rx(PORT, &[0x80, address]);
    port.rx.extend([0x80, address]);
    let (mut rust_sent, mut c_sent) = (Vec::new(), Vec::new());
    let mut now_us = start_us;
    for _ in 0..60 {
        now_us += 3000;
        apply(fc, d);
        at(fc, now_us);
        rust.process(now_us, now_us / 1000, d, cfg, port);
        rust_sent.extend(std::mem::take(&mut port.tx));
        c_sent.extend(fc.serial_tx(PORT));
    }
    (rust_sent, c_sent)
}

/// C-FIX(F-045): negative Koordinaten einzeln gegen gerechnete Werte.
/// 33,5° Süd ergibt 3330 (Grad*100+Minuten) und 0 Sekunden, Kennung 1;
/// C ohne Fix schickt 62206, weil der negative Wert im `uint16_t` landet.
#[test]
fn f045_south_west_uses_magnitude() {
    const DEG_33_5: i32 = 335_000_000; // 33,5° in 10^7 Grad
                                       // (Breite, Länge, Position der Kennung, Position der Grad-Minuten)
    for (lat, lon, dir_at, dm_at) in [
        (-DEG_33_5, 95_000_000, 9usize, 10usize), // 33,5° Süd, 9,5° Ost
        (480_000_000, -DEG_33_5, 14usize, 15usize), // 48° Nord, 33,5° West
    ] {
        let (fc, cfg) = boot_telemetry(2, |_| {});
        let cfg = *cfg.get::<TelemetryConfig>();
        let mut d = random_data(&mut Rng::new(7));
        d.sensors |= sensors::GPS;
        d.state_flags |= state_flag::GPS_FIX;
        d.gps.num_sat = 8;
        d.gps.lat = lat;
        d.gps.lon = lon;
        let mut rust = Hott::new();
        let mut port = Pipe::default();
        let (rust_sent, c_sent) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8A, 1_000_000);
        assert_eq!(rust_sent.len(), 45, "44 Byte und Prüfsumme");
        assert_eq!(c_sent.len(), 45, "44 Byte und Prüfsumme");
        assert_eq!(&rust_sent[..2], &[0x7C, 0x8A]);
        // Kennung Süd/West wie in C
        assert_eq!(rust_sent[dir_at], 1, "Kennung");
        assert_eq!(c_sent[dir_at], 1, "Kennung");
        // Rust mit Betrag: 33,5° ergibt 3330 und 0 Sekunden
        assert_eq!(&rust_sent[dm_at..dm_at + 2], &3330u16.to_le_bytes());
        assert_eq!(&rust_sent[dm_at + 2..dm_at + 4], &[0, 0]);
        // C ohne Fix: -3330 im uint16_t ist 62206
        assert_eq!(&c_sent[dm_at..dm_at + 2], &62206u16.to_le_bytes());
        assert_eq!(&c_sent[dm_at + 2..dm_at + 4], &[0, 0]);
        // Der Rest ist bytegleich, auch die Prüfsumme über die eigenen Bytes
        for i in 0..44 {
            if i == dm_at || i == dm_at + 1 {
                continue;
            }
            assert_eq!(rust_sent[i], c_sent[i], "Byte {i}");
        }
        for sent in [&rust_sent, &c_sent] {
            let sum = sent[..44].iter().fold(0u8, |a, b| a.wrapping_add(*b));
            assert_eq!(sent[44], sum, "Prüfsumme");
        }
    }
}

/// Die Zeitgrenzen exakt: Handschlag ab 4000 µs, Sendepause bis 3000 µs.
#[test]
fn timing_boundaries() {
    let (fc, cfg) = boot_telemetry(2, |c| {
        c.get_mut::<TelemetryConfig>().hottAlarmSoundInterval = 0;
    });
    let cfg = *cfg.get::<TelemetryConfig>();
    let mut d = random_data(&mut Rng::new(5));
    non_negative(&mut d);
    d.sensors |= sensors::GPS;
    d.state_flags |= state_flag::GPS_FIX;
    let mut rust = Hott::new();
    let mut port = Pipe::default();
    fc.serial_rx(PORT, &[0x80, 0x8E]);
    port.rx.extend([0x80, 0x8E]);
    let mut now = 1_000_000u32;
    let (mut sent_r, mut sent_c) = (Vec::new(), Vec::new());
    macro_rules! run {
        ($delta:expr) => {{
            now += $delta;
            let (r, c) = step(&fc, &mut rust, &mut port, &d, &cfg, now);
            sent_r.extend_from_slice(&r);
            sent_c.extend_from_slice(&c);
            (r, c)
        }};
    }
    // Erster Blick auf die zwei Bytes setzt den Handschlag-Zeitpunkt
    let (r, c) = run!(3999);
    assert!(r.is_empty() && c.is_empty());
    // 3999 µs danach: noch unter dem Abtastabstand, die Bytes bleiben liegen
    let (r, c) = run!(3999);
    assert!(r.is_empty() && c.is_empty());
    // Genau 4000 µs nach dem Handschlag: Anfrage gelesen, Senden beginnt
    let (r, c) = run!(1);
    assert!(r.is_empty() && c.is_empty());
    // 2999 µs Sendepause: noch kein Byte
    let (r, c) = run!(2999);
    assert!(r.is_empty() && c.is_empty());
    // Genau 3000 µs: das erste Byte geht hinaus
    assert_eq!(run!(1), (vec![0x7C], vec![0x7C]));
    for _ in 0..45 {
        run!(3000);
    }
    assert_eq!(sent_r, sent_c);
    assert_eq!(sent_r.len(), 45, "44 Byte und Prüfsumme");
    assert_eq!(&sent_r[..2], &[0x7C, 0x8E]);
    let sum = sent_r[..44].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    assert_eq!(sent_r[44], sum, "Prüfsumme");
}

/// Alle Zeitgeber über den Überlauf der 32-Bit-Mikrosekunden hinweg: Vorbereitung,
/// Handschlag, Sendepause und Alarmabstand.
#[test]
fn clock_wrap() {
    let (fc, cfg) = boot_telemetry(2, |c| {
        c.get_mut::<TelemetryConfig>().hottAlarmSoundInterval = 1;
    });
    let cfg = *cfg.get::<TelemetryConfig>();
    let mut d = random_data(&mut Rng::new(6));
    non_negative(&mut d);
    d.sensors |= sensors::GPS;
    d.state_flags |= state_flag::GPS_FIX;
    let mut rust = Hott::new();
    let mut port = Pipe::default();
    // Anfrage kurz vor dem Überlauf; gelesen wird sie erst dahinter
    fc.serial_rx(PORT, &[0x80, 0x8A]);
    port.rx.extend([0x80, 0x8A]);
    let mut now = u32::MAX - 2000;
    let (mut sent_r, mut sent_c) = (Vec::new(), Vec::new());
    macro_rules! run {
        ($delta:expr) => {{
            now = now.wrapping_add($delta);
            let (r, c) = step(&fc, &mut rust, &mut port, &d, &cfg, now);
            sent_r.extend_from_slice(&r);
            sent_c.extend_from_slice(&c);
            (r, c)
        }};
    }
    // Vor dem Überlauf: Vorbereitung läuft, Handschlag beginnt
    let (r, c) = run!(0);
    assert!(r.is_empty() && c.is_empty());
    // Überlauf bei +3000 µs: 3000 µs vergangen, noch unter dem Abtastabstand
    let (r, c) = run!(3000);
    assert!(r.is_empty() && c.is_empty());
    // 6000 µs seit dem Handschlag: Anfrage gelesen, GPS-Antwort beginnt
    let (r, c) = run!(3000);
    assert!(r.is_empty() && c.is_empty());
    // 45 Bytes, Rückweg in den Empfang und eine weitere Vorbereitung nach dem Überlauf
    for _ in 0..70 {
        run!(3000);
    }
    assert_eq!(sent_r, sent_c);
    assert_eq!(sent_r.len(), 45, "44 Byte und Prüfsumme");
    assert_eq!(&sent_r[..2], &[0x7C, 0x8A]);
    let sum = sent_r[..44].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    assert_eq!(sent_r[44], sum, "Prüfsumme");
}

/// Grenzwerte der Eingangsdaten: Überläufe, Begrenzung der Höhe und Alarmzustände.
/// Die Startzeiten liegen 1 s auseinander, damit vor jeder Anfrage neu vorbereitet wird.
#[test]
fn extreme_values() {
    let (fc, cfg) = boot_telemetry(2, |c| {
        c.get_mut::<TelemetryConfig>().hottAlarmSoundInterval = 0;
    });
    let cfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Hott::new();
    let mut port = Pipe::default();
    let mut rng = Rng::new(11);
    let mut start = 1_000_000u32;
    let cases: &[fn(&mut FlightData)] = &[
        // Untere Grenzen: Überläufe in Steigrate, Höhe, Strom und Richtung
        |d| {
            d.vario = i16::MIN;
            d.altitude_cm = -50_100;
            d.battery.amperage = i32::MIN;
            d.battery.mah_drawn = i32::MIN;
            d.battery.voltage = 0;
            d.gps.ground_speed = 0;
            d.gps.distance_to_home = 0;
            d.gps.direction_to_home = i16::MIN;
            d.gps.num_sat = 3;
            d.gps.lat = 123_456_789;
            d.gps.lon = 987_654_321;
            d.battery.voltage_state = 0;
            d.battery.consumption_state = 2;
        },
        // Obere Grenzen: Begrenzung der GPS-Höhe, Überlauf der EAM-Höhe
        |d| {
            d.vario = i16::MAX;
            d.altitude_cm = 6_503_600;
            d.battery.amperage = i32::MAX;
            d.battery.mah_drawn = i32::MAX;
            d.battery.voltage = u16::MAX;
            d.gps.ground_speed = u16::MAX;
            d.gps.distance_to_home = u16::MAX;
            d.gps.direction_to_home = i16::MAX;
            d.gps.num_sat = 4;
            d.gps.lat = i32::MAX;
            d.gps.lon = 1_800_000_000;
            d.battery.voltage_state = 2;
            d.battery.consumption_state = 1;
        },
        // Höhe genau an der Begrenzungsgrenze, keine Satelliten trotz Fix
        |d| {
            d.altitude_cm = 6_503_500;
            d.vario = 0;
            d.gps.num_sat = 0;
            d.gps.lat = 0;
            d.gps.lon = 0;
            d.battery.voltage_state = 1;
            d.battery.consumption_state = 0;
        },
        // Kein Fix: nur Satellitenzahl und Kennzeichen ändern sich, der Rest bleibt
        |d| {
            d.state_flags &= !state_flag::GPS_FIX;
            d.gps.num_sat = 8;
            d.battery.voltage_state = 3;
            d.battery.consumption_state = 3;
        },
        // Alles null
        |d| {
            d.vario = 0;
            d.altitude_cm = 0;
            d.battery.amperage = 0;
            d.battery.mah_drawn = 0;
            d.battery.voltage = 0;
            d.gps.ground_speed = 0;
            d.gps.distance_to_home = 0;
            d.gps.direction_to_home = 0;
            d.gps.num_sat = 0;
            d.gps.lat = 0;
            d.gps.lon = 0;
            d.battery.voltage_state = 0;
            d.battery.consumption_state = 0;
        },
        // Kein GPS-Sensor: auf 0x8A gibt es keine Antwort
        |d| {
            d.sensors &= !sensors::GPS;
        },
        // Minuten und Sekunden ungleich null
        |d| {
            d.gps.lat = 473_934_567;
            d.gps.lon = 1_234_567_890;
            d.vario = 12_345;
            d.altitude_cm = 12_345_678;
            d.battery.amperage = 12_345;
            d.battery.mah_drawn = 54_321;
            d.battery.voltage = 1234;
            d.gps.ground_speed = 12_345;
            d.gps.distance_to_home = 54_321;
            d.gps.direction_to_home = 1799;
            d.gps.num_sat = 7;
            d.battery.voltage_state = 0;
            d.battery.consumption_state = 1;
        },
    ];
    for (i, case) in cases.iter().enumerate() {
        let mut d = random_data(&mut rng);
        non_negative(&mut d);
        d.sensors |= sensors::GPS;
        d.state_flags |= state_flag::GPS_FIX;
        case(&mut d);
        let (r, c) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8E, start);
        assert_eq!(r.len(), 45, "EAM Fall {i}");
        assert_eq!(r, c, "EAM Fall {i}");
        start += 1_000_000;
        let (r, c) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8A, start);
        let expected = if d.sensors & sensors::GPS != 0 { 45 } else { 0 };
        assert_eq!(r.len(), expected, "GPS Fall {i}");
        assert_eq!(r, c, "GPS Fall {i}");
        start += 1_000_000;
    }
    // Alarmkombinationen: Spannungszustand hat Vorrang vor dem Verbrauch
    for (i, (vs, cs)) in [
        (0u8, 0u8),
        (1, 0),
        (2, 0),
        (0, 1),
        (0, 2),
        (3, 0),
        (0, 3),
        (4, 4),
        (1, 2),
        (2, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let mut d = random_data(&mut rng);
        non_negative(&mut d);
        d.battery.voltage_state = vs;
        d.battery.consumption_state = cs;
        let (r, c) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8E, start);
        assert_eq!(r.len(), 45, "Alarm Fall {i}");
        assert_eq!(r, c, "Alarm Fall {i}");
        start += 1_000_000;
    }
}

/// Anfragevarianten ohne eigene Antwort und die 0x00-Umgehung des Lesefehlers.
#[test]
fn request_variants() {
    let (fc, cfg) = boot_telemetry(2, |_| {});
    let cfg = *cfg.get::<TelemetryConfig>();
    let mut d = random_data(&mut Rng::new(8));
    non_negative(&mut d);
    d.sensors |= sensors::GPS;
    d.state_flags |= state_flag::GPS_FIX;
    let mut rust = Hott::new();
    let mut port = Pipe::default();
    let mut start = 1_000_000u32;
    // Diese Anfragen werden gelesen, beantworten tut sie niemand
    for request in [
        &[0x80, 0x80][..], // No-Sensor-Adresse: Binärmodus ohne passenden Fall
        &[0x11, 0x80][..], // fremde Kennung, aber No-Sensor-Adresse
        &[0x11, 0x8E][..], // fremde Kennung: weder Binär- noch Textmodus
        &[0x80, 0x89][..], // Vario: kein Fall in der Auswahl
    ] {
        fc.serial_rx(PORT, request);
        port.rx.extend(request.iter().copied());
        let mut now = start;
        for _ in 0..20 {
            now += 3000;
            let (r, c) = step(&fc, &mut rust, &mut port, &d, &cfg, now);
            assert!(r.is_empty() && c.is_empty(), "Anfrage {request:02x?}");
        }
        // Beweis, dass die Anfrage gelesen wurde: die nächste Frage antwortet
        start = now + 1_000_000;
        let (r, c) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8E, start);
        assert_eq!(r.len(), 45, "EAM-Antwort nach {request:02x?}");
        assert_eq!(r, c, "EAM-Antwort nach {request:02x?}");
        start += 1_000_000;
    }
    // Lesefehler des hohen Bits: 0x00 wird wie 0x80 gewertet
    fc.serial_rx(PORT, &[0x00, 0x8A]);
    port.rx.extend([0x00, 0x8A]);
    let mut now = start;
    let (mut r, mut c) = (Vec::new(), Vec::new());
    for _ in 0..60 {
        now += 3000;
        let (rb, cb) = step(&fc, &mut rust, &mut port, &d, &cfg, now);
        r.extend_from_slice(&rb);
        c.extend_from_slice(&cb);
    }
    assert_eq!(r.len(), 45, "GPS-Antwort auf 0x00");
    assert_eq!(&r[..2], &[0x7C, 0x8A]);
    assert_eq!(r, c);
}

/// F-045: Auch die Sekunden kommen aus dem Betrag; C rechnet mit Vorzeichen weiter.
/// 12,3456789° Süd ergibt im Betrag 1220 (Grad*100+Minuten) und 7407 Sekunden.
#[test]
fn f045_seconds_use_magnitude() {
    let (fc, cfg) = boot_telemetry(2, |_| {});
    let cfg = *cfg.get::<TelemetryConfig>();
    let mut d = random_data(&mut Rng::new(7));
    d.sensors |= sensors::GPS;
    d.state_flags |= state_flag::GPS_FIX;
    d.gps.num_sat = 8;
    d.gps.lat = -123_456_789;
    d.gps.lon = 95_000_000; // 9,5° Ost, auf beiden Seiten gleich
    let mut rust = Hott::new();
    let mut port = Pipe::default();
    let (rust_sent, c_sent) = ask(&fc, &mut rust, &mut port, &d, &cfg, 0x8A, 1_000_000);
    assert_eq!(rust_sent.len(), 45, "44 Byte und Prüfsumme");
    assert_eq!(c_sent.len(), 45, "44 Byte und Prüfsumme");
    // Kennung Süd wie in C (Position 9)
    assert_eq!(rust_sent[9], 1, "Kennung");
    assert_eq!(c_sent[9], 1, "Kennung");
    // Rust mit Betrag: 1220 und 7407 (Positionen 10 bis 13)
    assert_eq!(&rust_sent[10..12], &1220u16.to_le_bytes());
    assert_eq!(&rust_sent[12..14], &7407u16.to_le_bytes());
    // C mit Vorzeichen: -1220 und -7407 landen im uint16_t
    assert_eq!(&c_sent[10..12], &64316u16.to_le_bytes());
    assert_eq!(&c_sent[12..14], &58129u16.to_le_bytes());
    // Der Rest ist bytegleich, jede Seite mit ihrer eigenen Prüfsumme
    for i in 0..44 {
        if (10..14).contains(&i) {
            continue;
        }
        assert_eq!(rust_sent[i], c_sent[i], "Byte {i}");
    }
    for sent in [&rust_sent, &c_sent] {
        let sum = sent[..44].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        assert_eq!(sent[44], sum, "Prüfsumme");
    }
}
