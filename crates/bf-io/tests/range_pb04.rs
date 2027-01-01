// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den PB04 in Rust mit dem C-Original (rangefinder_pb04.c):
//! Abstand, Flussmessung und gesendete Bytes über bestimmte Fälle und
//! 400 zufällige Abläufe.

mod common;

use bf_io::range::pb04::Pb04;
use bf_io::range::{
    flow_hardware, hardware, DeviceInfo, FlowData, FlowInfo, Now, NO_NEW_DATA, OUT_OF_RANGE,
};
use bf_oracle::Rng;
use common::range::CSensor;
use common::{assert_bytes, Pipe};
use std::ffi::c_void;

/// C: `PB04_PROTOCOL_COMMAND` (rangefinder_pb04.c:76)
const COMMAND: &[u8] = b"<Agreement:0>";
/// C: `PB04_COMMAND_DELAY_MS` (rangefinder_pb04.c:81)
const COMMAND_DELAY_MS: u32 = 3500;
/// C: `PB04_RANGE_MIN_MM`/`PB04_RANGE_MAX_MM` (rangefinder_pb04.c:85-86)
const RANGE_MM: [u16; 9] = [0, 19, 20, 79, 80, 6000, 6001, 8000, 65535];

/// Welche Aufgabe in einem Schritt läuft. C: `rangefinderUpdate` mit `read`
/// bzw. `opticalflowUpdate` mit `read`; beide lesen denselben Port.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    Range,
    Flow,
    Both,
}

/// Ergebnis eines Schritts: das Abgeholte und die gesendeten Bytes.
struct Step {
    distance: Option<i32>,
    flow: Option<FlowData>,
    sent: Vec<u8>,
}

/// Startet C mit dem PB04 als Abstands- und Flusssensor und Rust daneben.
///
/// `CSensor::new` hat den Fluss in C schon während des Boots gestartet; beide
/// Seiten starten ihn darum zur selben Zeit neu (C: `pb04OpticalflowInit`,
/// Rust: [`Pb04::start_flow`]). Den Zeitpunkt des Öffnens liest Rust aus C
/// (`pb04PortOpenedMs`). Liefert auch die Startzeit in Mikrosekunden.
fn boot_both() -> (CSensor, Pb04, Pipe, u64) {
    let c = CSensor::new(hardware::PB04, flow_hardware::PB04, |_| {});
    let now = c.now();
    // SAFETY: Signatur aus rangefinder_pb04.c:465; `dev` wird nicht benutzt
    // (UNUSED(dev)).
    unsafe {
        c.fc.func::<extern "C" fn(*mut c_void)>("rangefinder_pb04.c:pb04OpticalflowInit")(
            std::ptr::null_mut(),
        );
    }
    let opened_ms: u32 = c.fc.read("rangefinder_pb04.c:pb04PortOpenedMs");
    let mut sensor = Pb04::new(Now {
        ms: opened_ms,
        us: opened_ms.wrapping_mul(1000),
    });
    sensor.start_flow(now);
    assert!(c.sent().is_empty(), "C sendet vor dem ersten Schritt Bytes");
    let start_us = c.fc.time();
    (c, sensor, Pipe::default(), start_us)
}

/// Rahmen des PB04 auf der Leitung. C: Rahmenlayout in rangefinder_pb04.c:93-121,
/// Prüfsumme als XOR der Nutzbytes (:330-334).
fn frame(flow: [f32; 2], window_us: u16, mm: u16, valid: u8, quality: u8) -> Vec<u8> {
    let mut f = vec![0xFE, 0x0E];
    f.extend(flow[0].to_le_bytes());
    f.extend(flow[1].to_le_bytes());
    f.extend(window_us.to_le_bytes());
    f.extend(mm.to_le_bytes());
    f.extend([valid, quality]);
    let sum = f[2..].iter().fold(0u8, |a, b| a ^ b);
    f.push(sum);
    f.push(0x55);
    f
}

/// `FlowData` vergleichen; die Raten als Bitmuster, bei NaN genügt NaN auf
/// beiden Seiten (Vorgabe der Aufgabe).
fn assert_flow_eq(rust: &FlowData, c: &FlowData, what: &str) {
    assert_eq!(rust.time_us, c.time_us, "{what}: time_us");
    assert_eq!(rust.quality, c.quality, "{what}: quality");
    assert_eq!(rust.range_valid, c.range_valid, "{what}: range_valid");
    assert_eq!(rust.flow_valid, c.flow_valid, "{what}: flow_valid");
    assert_eq!(rust.dt_valid, c.dt_valid, "{what}: dt_valid");
    for (i, (r, cc)) in rust.rate.iter().zip(c.rate.iter()).enumerate() {
        if r.is_nan() && cc.is_nan() {
            continue;
        }
        assert_eq!(
            r.to_bits(),
            cc.to_bits(),
            "{what}: rate[{i}] (Rust {r:e}, C {cc:e})"
        );
    }
}

/// Ein Schritt auf beiden Seiten zur gleichen Zeit mit denselben Bytes.
///
/// Die Bytes kommen in `pieces` an; nach jedem Stück läuft die gewählte Aufgabe
/// auf beiden Seiten (C: `update_range`/`update_flow`, Rust: `update`/`flow`),
/// so dass auch ein über Stücke geteilter Rahmen den Parserzustand über
/// Aufrufe hinweg behält. Am Ende wird je nach Aufgabe abgeholt und Abstand,
/// `FlowData` und gesendete Bytes verglichen.
fn step(
    c: &CSensor,
    sensor: &mut Pb04,
    port: &mut Pipe,
    us: u64,
    pieces: &[&[u8]],
    task: Task,
    what: &str,
) -> Step {
    let default_piece: [&[u8]; 1] = [&[]];
    let pieces = if pieces.is_empty() {
        &default_piece[..]
    } else {
        pieces
    };
    let mut flow_data = None;
    for piece in pieces {
        let now = c.feed(us, piece);
        port.rx.extend(piece.iter().copied());
        match task {
            Task::Range => {
                c.update_range();
                sensor.update(now, port);
            }
            Task::Flow => {
                c.update_flow();
                flow_data = Some(sensor.flow(now, port));
            }
            Task::Both => {
                c.update_range();
                c.update_flow();
                sensor.update(now, port);
                flow_data = Some(sensor.flow(now, port));
            }
        }
    }
    let mut distance = None;
    let mut flow = None;
    if task != Task::Flow {
        let c_d = c.read_range();
        let r_d = sensor.take_distance();
        assert_eq!(r_d, c_d, "{what}: Abstand");
        distance = Some(r_d);
    }
    if task != Task::Range {
        let c_f = c.read_flow();
        let r_f = flow_data.expect("Flussaufgabe ist gelaufen");
        assert_flow_eq(&r_f, &c_f, what);
        flow = Some(r_f);
    }
    let c_sent = c.sent();
    let r_sent = std::mem::take(&mut port.tx);
    assert_bytes(&r_sent, &c_sent, what);
    Step {
        distance,
        flow,
        sent: r_sent,
    }
}

/// Die Angaben beider Hälften gegen C und gegen die Werte, die die Detect-
/// Funktionen in C setzen (rangefinder_pb04.c:422-433 und :496-512).
#[test]
fn info_matches_c() {
    let (c, sensor, _port, _us) = boot_both();
    let expected = DeviceInfo {
        delay_ms: 10,
        max_range_cm: 600,
        cone: 900,
        cone_extended: 900,
    };
    assert_eq!(sensor.info(), expected, "Angaben Abstandssensor");
    assert_eq!(
        sensor.info(),
        c.range_info(),
        "Angaben Abstandssensor gegen C"
    );
    let expected_flow = FlowInfo {
        delay_ms: 10,
        min_range_cm: 8,
        min_quality: 30,
        gyro_delay_us: 30_000,
    };
    assert_eq!(sensor.flow_info(), expected_flow, "Angaben Flusssensor");
    assert_eq!(
        sensor.flow_info(),
        c.flow_info(),
        "Angaben Flusssensor gegen C"
    );
}

/// Abstände an den Grenzen mit Kennung `valid` 0, 0xF4 und 0xF5: ein Rahmen je
/// Kombination, beide Aufgaben laufen. Der Messwert muss der Erwartung
/// entsprechen und darf nur einmal kommen.
#[test]
fn distance_matrix() {
    let (c, mut sensor, mut port, start_us) = boot_both();
    let mut us = start_us;
    for &mm in &RANGE_MM {
        for &valid in &[0u8, 0xF4, 0xF5] {
            us += 20_000;
            let f = frame([0.5, -0.25], 20_000, mm, valid, 100);
            let what = format!("Abstand {mm} mm, Kennung {valid:#04x}");
            let r = step(&c, &mut sensor, &mut port, us, &[&f], Task::Both, &what);
            let expected = if (20..=6000).contains(&mm) {
                i32::from(mm) / 10
            } else {
                OUT_OF_RANGE
            };
            assert_eq!(r.distance, Some(expected), "{what}: erwarteter Abstand");
            assert_eq!(
                sensor.take_distance(),
                NO_NEW_DATA,
                "{what}: doppelter Messwert in Rust"
            );
            assert_eq!(
                c.read_range(),
                NO_NEW_DATA,
                "{what}: doppelter Messwert in C"
            );
        }
    }
}

/// Ohne Rahmen bis 5 s: der Befehl geht auf beiden Seiten zum selben Schritt
/// hinaus, genau einmal, und zwar zum ersten Schritt ab `Öffnen + 3,5 s`.
#[test]
fn command_without_frame() {
    let (c, mut sensor, mut port, start_us) = boot_both();
    let opened_ms: u32 = c.fc.read("rangefinder_pb04.c:pb04PortOpenedMs");
    let due_ms = opened_ms.wrapping_add(COMMAND_DELAY_MS);
    let mut us = start_us;
    let mut sends = Vec::new();
    for i in 0..50 {
        us += 100_000;
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            us,
            &[],
            Task::Both,
            &format!("Schritt {i}"),
        );
        if !r.sent.is_empty() {
            sends.push((us, r.sent));
        }
    }
    assert_eq!(sends.len(), 1, "Befehl genau einmal, nicht {sends:?}-mal");
    let (at_us, bytes) = &sends[0];
    assert_eq!(bytes.as_slice(), COMMAND, "Befehlsinhalt");
    let at_ms = (*at_us / 1000) as u32;
    assert!(at_ms >= due_ms, "Befehl zu früh: {at_ms} < {due_ms}");
    let before_ms = ((*at_us - 100_000) / 1000) as u32;
    assert!(
        before_ms < due_ms,
        "Befehl einen Schritt zu spät: {before_ms} >= {due_ms}"
    );
}

/// Mit Bereitschaftszeile nach 1 s: der Befehl geht auf den Rücken der Zeile
/// hinaus, im selben Schritt, in dem sie vollständig gesehen wurde — auch wenn
/// sie verstümmelt ankommt und die Suche neu ansetzen muss.
#[test]
fn command_after_banner() {
    for banner in [
        &b"<Ready Agreement:BAMU>"[..],
        &b"<<Ready"[..],
        &b"<Rea<Ready"[..],
    ] {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let mut us = start_us;
        for i in 0..10 {
            us += 100_000;
            let r = step(
                &c,
                &mut sensor,
                &mut port,
                us,
                &[],
                Task::Both,
                &format!("vor der Zeile, Schritt {i}"),
            );
            assert!(r.sent.is_empty(), "vor der Zeile gesendet: {:?}", r.sent);
        }
        us += 100_000;
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            us,
            &[banner],
            Task::Both,
            "Schritt mit Bereitschaftszeile",
        );
        assert_eq!(r.sent.as_slice(), COMMAND, "Befehl auf die Zeile hin");
        for i in 0..5 {
            us += 100_000;
            let r = step(
                &c,
                &mut sensor,
                &mut port,
                us,
                &[],
                Task::Both,
                &format!("nach der Zeile, Schritt {i}"),
            );
            assert!(r.sent.is_empty(), "Befehl mehrfach: {:?}", r.sent);
        }
    }
}

/// Mit gültigem Rahmen vor Ablauf der 3,5 s: das Modul antwortet schon in
/// diesem Protokoll, der Befehl geht nie hinaus.
#[test]
fn command_suppressed_by_frame() {
    let (c, mut sensor, mut port, start_us) = boot_both();
    let mut us = start_us + 100_000;
    let f = frame([0.5, -0.25], 20_000, 1500, 0xF5, 100);
    let r = step(
        &c,
        &mut sensor,
        &mut port,
        us,
        &[&f],
        Task::Both,
        "erster Rahmen",
    );
    assert_eq!(r.distance, Some(150), "Messwert des ersten Rahmens");
    assert!(r.sent.is_empty(), "trotz Rahmen gesendet: {:?}", r.sent);
    for i in 0..50 {
        us += 100_000;
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            us,
            &[],
            Task::Both,
            &format!("Schritt {i}"),
        );
        assert!(r.sent.is_empty(), "trotz Rahmen gesendet: {:?}", r.sent);
    }
}

/// Rahmenfehler: Kopfbyte mehrfach hintereinander, falsche Länge, falsches
/// Endbyte, falsche Prüfsumme. Was C verwirft, verwirft Rust genauso.
#[test]
fn frame_errors() {
    // Kopfbyte 0xFE mehrfach hintereinander: jeder Treffer auf Position 1
    // startet die Suche neu, der Rahmen ab dem Längenbyte kommt trotzdem an.
    {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let good = frame([0.25, 0.5], 20_000, 1500, 0xF5, 100);
        let mut stream = vec![0xFE, 0xFE, 0xFE];
        stream.extend(&good[1..]);
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 20_000,
            &[&stream],
            Task::Both,
            "0xFE mehrfach",
        );
        assert_eq!(r.distance, Some(150), "Rahmen nach der 0xFE-Salve");
    }
    // Falsches Längenbyte: kein Rahmen, auch die Folgebytes finden keinen.
    {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let mut stream = vec![0xFE, 0x0D];
        stream.extend([0x11; 16]);
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 20_000,
            &[&stream],
            Task::Both,
            "falsche Länge",
        );
        assert_eq!(r.distance, Some(NO_NEW_DATA), "falsche Länge verworfen");
    }
    // Falsches Endbyte: der Rahmen wird verworfen, der nächste kommt an.
    {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let mut bad = frame([0.25, 0.5], 20_000, 1500, 0xF5, 100);
        let n = bad.len();
        bad[n - 1] = 0x54;
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 20_000,
            &[&bad],
            Task::Both,
            "falsches Endbyte",
        );
        assert_eq!(r.distance, Some(NO_NEW_DATA), "falsches Endbyte verworfen");
        let good = frame([0.25, 0.5], 20_000, 1500, 0xF5, 100);
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 40_000,
            &[&good],
            Task::Both,
            "Rahmen nach falschem Endbyte",
        );
        assert_eq!(r.distance, Some(150), "Erholung nach falschem Endbyte");
    }
    // Falsche Prüfsumme: verworfen, der letzte Messwert bleibt stehen.
    {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let good = frame([0.25, 0.5], 20_000, 1500, 0xF5, 100);
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 20_000,
            &[&good],
            Task::Both,
            "gültiger Rahmen",
        );
        assert_eq!(r.distance, Some(150), "gültiger Rahmen");
        let mut bad = good.clone();
        let n = bad.len();
        bad[n - 2] ^= 0xFF;
        let r = step(
            &c,
            &mut sensor,
            &mut port,
            start_us + 40_000,
            &[&bad],
            Task::Both,
            "falsche Prüfsumme",
        );
        assert_eq!(r.distance, Some(NO_NEW_DATA), "falsche Prüfsumme verworfen");
    }
}

/// Zufälliger Rahmeninhalt: Fluss auch als rohe Bits (NaN und Unendlich
/// eingeschlossen), Fenster auch 0, Abstand oft an den Grenzen, Kennung
/// meist 0, 0xF4 oder 0xF5.
fn random_content(rng: &mut Rng) -> Vec<u8> {
    let flow = [random_f32(rng), random_f32(rng)];
    let window_us = match rng.next_u32() % 4 {
        0 => 0,
        1 => 20_000,
        _ => rng.next_u32() as u16,
    };
    let mm = if rng.next_u32().is_multiple_of(2) {
        RANGE_MM
            .get((rng.next_u32() % RANGE_MM.len() as u32) as usize)
            .copied()
            .unwrap_or(0)
    } else {
        rng.next_u32() as u16
    };
    let valid = match rng.next_u32() % 4 {
        0 => 0,
        1 => 0xF4,
        _ => 0xF5,
    };
    frame(flow, window_us, mm, valid, rng.next_u32() as u8)
}

/// Zufällige `f32`: meist kleine Werte, manchmal rohe Bits (NaN, Unendlich),
/// manchmal 0.
fn random_f32(rng: &mut Rng) -> f32 {
    match rng.next_u32() % 4 {
        0 => rng.f32_range(-2.0, 2.0),
        1 => f32::from_bits(rng.next_u32()),
        2 => 0.0,
        _ => rng.f32_range(-0.01, 0.01),
    }
}

/// Der Bytestrom eines Schritts: 0 bis 4 Rahmen, richtig, mit falscher
/// Prüfsumme, abgeschnitten oder mit Müll davor.
fn random_stream(rng: &mut Rng) -> Vec<u8> {
    let mut stream = Vec::new();
    for _ in 0..(rng.next_u32() % 5) {
        let mut f = random_content(rng);
        match rng.next_u32() % 4 {
            0 => {}
            1 => {
                let n = f.len();
                f[n - 2] ^= 1 + (rng.next_u32() % 255) as u8;
            }
            2 => {
                let keep = 1 + (rng.next_u32() % 17) as usize;
                f.truncate(keep);
            }
            _ => {
                let mut garbage: Vec<u8> = (0..(1 + rng.next_u32() % 8))
                    .map(|_| rng.next_u32() as u8)
                    .collect();
                garbage.extend(f);
                f = garbage;
            }
        }
        stream.extend(f);
    }
    stream
}

/// Den Bytestrom an beliebigen Stellen in Stücke teilen.
fn split<'a>(rng: &mut Rng, stream: &'a [u8]) -> Vec<&'a [u8]> {
    let mut pieces = Vec::new();
    let mut start = 0;
    for i in 0..stream.len() {
        if i > start && rng.next_u32().is_multiple_of(3) {
            pieces.push(&stream[start..i]);
            start = i;
        }
    }
    pieces.push(&stream[start..]);
    pieces
}

/// Worauf der Zufallstest mindestens treffen muss.
#[derive(Default)]
struct Counts {
    valid_distances: u32,
    out_of_range: u32,
    usable_flow: u32,
    zero_quality_flow: u32,
}

impl Counts {
    fn count(&mut self, step: &Step) {
        if let Some(d) = step.distance {
            if d > 0 {
                self.valid_distances += 1;
            }
            if d == OUT_OF_RANGE {
                self.out_of_range += 1;
            }
        }
        if let Some(f) = step.flow {
            if f.quality == 100 {
                self.usable_flow += 1;
            }
            if f.quality == 0 {
                self.zero_quality_flow += 1;
            }
        }
    }
}

/// 400 zufällige Abläufe zu 200 Schritten: Schrittweite 1 bis 40 ms, selten
/// 0,9 bis 3 s; je Schritt 0 bis 4 Rahmen in Stücken an beliebiger Stelle
/// geteilt; je Schritt zufällig nur Abstand, nur Fluss oder beides abholen.
/// Nach jedem Schritt vergleichen: Abstand, `FlowData`, gesendete Bytes.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1612);
    let mut counts = Counts::default();
    for run in 0..400 {
        let (c, mut sensor, mut port, start_us) = boot_both();
        let mut us = start_us;
        for i in 0..200 {
            let delta_ms = if rng.next_u32().is_multiple_of(16) {
                900 + rng.next_u32() % 2101
            } else {
                1 + rng.next_u32() % 40
            };
            us += u64::from(delta_ms) * 1000;
            let task = match rng.next_u32() % 3 {
                0 => Task::Range,
                1 => Task::Flow,
                _ => Task::Both,
            };
            let stream = random_stream(&mut rng);
            let pieces = split(&mut rng, &stream);
            let what = format!("Ablauf {run}, Schritt {i}");
            let r = step(&c, &mut sensor, &mut port, us, &pieces, task, &what);
            counts.count(&r);
        }
    }
    println!(
        "gültige Abstände {}, OUT_OF_RANGE {}, brauchbarer Fluss {}, Güte 0 {}",
        counts.valid_distances, counts.out_of_range, counts.usable_flow, counts.zero_quality_flow
    );
    assert!(
        counts.valid_distances >= 100,
        "gültige Abstände: {}",
        counts.valid_distances
    );
    assert!(
        counts.out_of_range >= 100,
        "OUT_OF_RANGE: {}",
        counts.out_of_range
    );
    assert!(
        counts.usable_flow >= 100,
        "brauchbarer Fluss: {}",
        counts.usable_flow
    );
    assert!(
        counts.zero_quality_flow >= 100,
        "Fluss mit Güte 0: {}",
        counts.zero_quality_flow
    );
}
