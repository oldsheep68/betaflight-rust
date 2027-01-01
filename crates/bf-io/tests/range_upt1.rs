// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den UP-T1-Treiber mit dem C-Original (rangefinder_upt1.c):
//! Abstand, Flussmessung, Fehlerzähler und gesendete Bytes über deterministische
//! Matrizen und 400 zufällige Abläufe.
//!
//! In C wertet nur die Abstandsaufgabe die Bytes aus (`upt1OpticalflowUpdate` ist
//! leer); ein Schritt, der nur den Fluss abholt, lässt die Bytes darum auf beiden
//! Seiten liegen.

mod common;

use bf_io::range::upt1::Upt1;
use bf_io::range::{
    flow_hardware, hardware, DeviceInfo, FlowData, FlowInfo, NO_NEW_DATA, OUT_OF_RANGE,
};
use bf_oracle::Rng;
use common::range::CSensor;
use common::{assert_bytes, Pipe};

/// Nutzbytes eines Rahmens (C: rangefinder_upt1.c:49-60).
#[derive(Clone, Copy, Default)]
struct Data {
    flow_x: i16,
    flow_y: i16,
    window_us: u16,
    distance_mm: u16,
    /// Gültigkeitskennung, 0xF5 = verfügbar
    valid: u8,
    confidence: u8,
}

impl Data {
    fn bytes(&self) -> [u8; 10] {
        let mut d = [0u8; 10];
        d[0..2].copy_from_slice(&self.flow_x.to_le_bytes());
        d[2..4].copy_from_slice(&self.flow_y.to_le_bytes());
        d[4..6].copy_from_slice(&self.window_us.to_le_bytes());
        d[6..8].copy_from_slice(&self.distance_mm.to_le_bytes());
        d[8] = self.valid;
        d[9] = self.confidence;
        d
    }
}

/// Rahmen auf der Leitung: Kopf `0xFE`, Längenkennung `0x0A`, zehn Nutzbytes,
/// XOR-Prüfsumme über die Nutzbytes, Ende `0x55`.
fn frame(data: &Data) -> Vec<u8> {
    let d = data.bytes();
    let mut f = vec![0xFE, 0x0A];
    f.extend(d);
    f.push(d.iter().fold(0u8, |a, b| a ^ b));
    f.push(0x55);
    f
}

/// Was ein Schritt abholt: nur Abstand, nur Fluss oder beides.
#[derive(Clone, Copy)]
enum Fetch {
    Range,
    Flow,
    Both,
}

impl Fetch {
    fn range(self) -> bool {
        matches!(self, Fetch::Range | Fetch::Both)
    }

    fn flow(self) -> bool {
        matches!(self, Fetch::Flow | Fetch::Both)
    }
}

/// Ergebnis eines Schritts auf beiden Seiten.
struct StepResult {
    distance: Option<i32>,
    flow: Option<FlowData>,
    sent: Vec<u8>,
}

/// Flussmessung Feld für Feld vergleichen; die Raten als Bitmuster.
fn assert_flow_eq(rust: &FlowData, c: &FlowData, what: &str) {
    assert_eq!(rust.time_us, c.time_us, "{what}: Fluss-Zeit");
    assert_eq!(rust.quality, c.quality, "{what}: Güte");
    assert_eq!(
        rust.rate[0].to_bits(),
        c.rate[0].to_bits(),
        "{what}: Rate x"
    );
    assert_eq!(
        rust.rate[1].to_bits(),
        c.rate[1].to_bits(),
        "{what}: Rate y"
    );
    assert_eq!(rust.range_valid, c.range_valid, "{what}: range_valid");
    assert_eq!(rust.flow_valid, c.flow_valid, "{what}: flow_valid");
    assert_eq!(rust.dt_valid, c.dt_valid, "{what}: dt_valid");
}

/// Beide Seiten: C über [`CSensor`], Rust über [`Upt1`] an einer [`Pipe`].
struct Both {
    c: CSensor,
    m: Upt1,
    port: Pipe,
    /// Zeitstempel der letzten gelieferten Flussmessung.
    last_flow_us: u32,
}

impl Both {
    /// Startet beide Seiten. `Upt1::new` braucht keine Uhrzeit (C:
    /// `rangefinderUPT1Init` auch nicht); die Uhren stehen mit dem ersten
    /// [`Both::step`] gleich, der beiden Seiten dieselbe Zeit gibt.
    fn new() -> Self {
        let c = CSensor::new(hardware::UPT1, flow_hardware::UPT1, |_| {});
        Self {
            c,
            m: Upt1::new(),
            port: Pipe::default(),
            last_flow_us: 0,
        }
    }

    /// Ein Schritt auf beiden Seiten zur gleichen Zeit mit denselben Bytes:
    /// Abstand, Flussmessung, Fehlerzähler und gesendete Bytes müssen
    /// übereinstimmen. Bei `Fetch::Flow` wertet keine Seite die Bytes aus
    /// (C: `upt1OpticalflowUpdate` ist leer), sie bleiben auf beiden Seiten
    /// liegen.
    fn step(&mut self, us: u64, rx: &[u8], fetch: Fetch, what: &str) -> StepResult {
        let now = self.c.feed(us, rx);
        self.port.rx.extend(rx.iter().copied());
        let mut result = StepResult {
            distance: None,
            flow: None,
            sent: Vec::new(),
        };
        if fetch.range() {
            self.c.update_range();
            let c_distance = self.c.read_range();
            self.m.update(now, &mut self.port);
            let r_distance = self.m.take_distance();
            assert_eq!(r_distance, c_distance, "{what}: Abstand");
            result.distance = Some(r_distance);
        }
        if fetch.flow() {
            self.c.update_flow();
            let c_flow = self.c.read_flow();
            let r_flow = self.m.flow();
            assert_flow_eq(&r_flow, &c_flow, what);
            self.last_flow_us = r_flow.time_us;
            result.flow = Some(r_flow);
        }
        let c_sent = self.c.sent();
        let r_sent = std::mem::take(&mut self.port.tx);
        assert_bytes(&r_sent, &c_sent, what);
        result.sent = r_sent;
        let c_errors: u16 = self.c.fc.read("rangefinder_upt1.c:upt1Errors");
        assert_eq!(self.m.errors(), c_errors, "{what}: Fehlerzähler");
        result
    }
}

/// Bringt beide Seiten über die 22 Startbytes hinaus; der Umstellbefehl geht auf
/// beiden Seiten hinaus (verglichen in [`Both::step`]).
fn startup(b: &mut Both, us: &mut u64) {
    *us += 10_000;
    let r = b.step(*us, &[b'x'; 22], Fetch::Both, "Startbytes");
    assert_eq!(r.sent, b"<set protocol upixels>", "Umstellbefehl");
    assert_eq!(
        r.distance,
        Some(NO_NEW_DATA),
        "Startbytes gehören zu keinem Rahmen"
    );
}

/// Die Geräte-Angaben stimmen mit C und mit den Konstanten überein; davor ist
/// noch nichts gemessen.
#[test]
fn detect() {
    let c = CSensor::new(hardware::UPT1, flow_hardware::UPT1, |_| {});
    let mut m = Upt1::new();
    assert_eq!(m.info(), c.range_info(), "Angaben gegen C");
    assert_eq!(m.flow_info(), c.flow_info(), "Fluss-Angaben gegen C");
    assert_eq!(
        m.info(),
        DeviceInfo {
            delay_ms: 10,
            max_range_cm: 1200,
            cone: 900,
            cone_extended: 900,
        },
        "Angaben"
    );
    assert_eq!(
        m.flow_info(),
        FlowInfo {
            delay_ms: 20,
            min_range_cm: 8,
            min_quality: 30,
            gyro_delay_us: 60000,
        },
        "Fluss-Angaben"
    );
    assert_eq!(m.errors(), 0, "noch keine Fehler");
    assert_eq!(m.take_distance(), NO_NEW_DATA, "noch kein Messwert");
    assert_eq!(c.read_range(), NO_NEW_DATA, "C ebenso");
    assert_flow_eq(&m.flow(), &c.read_flow(), "noch keine Flussmessung");
    assert_eq!(m.flow(), FlowData::default(), "Flussmessung ist leer");
}

/// Der Umstellbefehl geht mit dem 22. empfangenen Byte hinaus; dieses und alle
/// davor gehören zu keinem Rahmen (C: rangefinder_upt1.c:159-167). Der Byte-
/// zähler läuft weiter, der Befehl geht nur einmal hinaus.
#[test]
fn startup_command() {
    let mut b = Both::new();
    let mut us = u64::from(b.c.now().us);

    // 21 Bytes: noch kein Befehl.
    us += 10_000;
    let r = b.step(us, &[0x11; 21], Fetch::Both, "21 Startbytes");
    assert!(r.sent.is_empty(), "vor dem 22. Byte noch still");
    assert_eq!(r.distance, Some(NO_NEW_DATA), "Startbytes ohne Rahmen");

    // Das 22. Byte löst den Befehl aus, gehört aber selbst zu keinem Rahmen.
    us += 10_000;
    let r = b.step(us, &[0x22], Fetch::Both, "22. Startbyte");
    assert_eq!(r.sent, b"<set protocol upixels>", "Umstellbefehl");
    assert_eq!(
        r.distance,
        Some(NO_NEW_DATA),
        "auch das 22. Byte ohne Rahmen"
    );

    // Weitere Bytes lösen keinen zweiten Befehl aus.
    us += 10_000;
    let r = b.step(us, &[0x33; 30], Fetch::Both, "danach");
    assert!(r.sent.is_empty(), "der Befehl geht nur einmal hinaus");

    // Ein vollständiger Rahmen innerhalb der ersten 22 Bytes wird nicht
    // ausgewertet; erst danach zählt ein Rahmen.
    let mut b = Both::new();
    let mut us = u64::from(b.c.now().us);
    let d = Data {
        flow_x: 5000,
        flow_y: -1000,
        window_us: 20_000,
        distance_mm: 1500,
        valid: 0xF5,
        confidence: 80,
    };
    let mut rx = frame(&d);
    rx.extend([0x44; 8]); // auf 22 Bytes auffüllen
    us += 10_000;
    let r = b.step(us, &rx, Fetch::Both, "Rahmen in den Startbytes");
    assert_eq!(r.sent, b"<set protocol upixels>", "Umstellbefehl");
    assert_eq!(
        r.distance,
        Some(NO_NEW_DATA),
        "Rahmen in den Startbytes zählt nicht"
    );
    us += 10_000;
    let r = b.step(us, &frame(&d), Fetch::Both, "Rahmen nach der Umstellung");
    assert_eq!(r.distance, Some(150), "1500 mm sind 150 cm");
}

/// Ein Rahmen mit bekannten Werten wie in tests/range_c_side.rs (`upt1_answers`):
/// Abstand 150 cm, Raten 25 und -5 rad/s, Güte 80; jeder Wert kommt nur einmal.
#[test]
fn values() {
    let mut b = Both::new();
    let mut us = u64::from(b.c.now().us);
    startup(&mut b, &mut us);

    let d = Data {
        flow_x: 5000,
        flow_y: -1000,
        window_us: 20_000,
        distance_mm: 1500,
        valid: 0xF5,
        confidence: 80,
    };
    us += 10_000;
    let r = b.step(us, &frame(&d), Fetch::Both, "ein Rahmen");
    assert_eq!(r.distance, Some(150), "1500 mm sind 150 cm");
    let f = r.flow.expect("Flussmessung");
    assert_eq!(f.rate, [25.0, -5.0], "Raten aus genau einem Rahmen");
    assert_eq!(f.quality, 80, "Güte aus genau einem Rahmen");
    assert_eq!(f.time_us, us as u32, "Fluss-Zeit ist die Aufrufzeit");
    assert!(f.range_valid && f.flow_valid && f.dt_valid);
    assert_eq!(
        b.m.take_distance(),
        NO_NEW_DATA,
        "jeder Wert kommt nur einmal"
    );
    assert_eq!(b.c.read_range(), NO_NEW_DATA, "C ebenso");

    // Mehrere Rahmen in einem Aufruf: nur der letzte Wert zählt, und nur einmal.
    us += 10_000;
    let mut rx = frame(&d);
    rx.extend(frame(&Data {
        distance_mm: 250,
        ..d
    }));
    let r = b.step(us, &rx, Fetch::Both, "zwei Rahmen");
    assert_eq!(r.distance, Some(25), "der letzte Rahmen zählt");
    assert_eq!(
        b.m.take_distance(),
        NO_NEW_DATA,
        "jeder Wert kommt nur einmal"
    );
    assert_eq!(b.c.read_range(), NO_NEW_DATA, "C ebenso");
}

/// Abstand 0, 24, 25, 79, 80, 12000, 12001, 65535 mm; Kennung 0, 0xF4, 0xF5;
/// Zeitfenster 0, 1, 20000, 65535 µs — alles gegen C.
#[test]
fn matrix() {
    let mut b = Both::new();
    let mut us = u64::from(b.c.now().us);
    startup(&mut b, &mut us);
    for &distance_mm in &[0u16, 24, 25, 79, 80, 12000, 12001, 65535] {
        for &valid in &[0u8, 0xF4, 0xF5] {
            for &window_us in &[0u16, 1, 20000, 65535] {
                us += 10_000;
                let d = Data {
                    flow_x: 5000,
                    flow_y: -1000,
                    window_us,
                    distance_mm,
                    valid,
                    confidence: 80,
                };
                let what = format!(
                    "Abstand {distance_mm} mm, Kennung {valid:#04x}, Fenster {window_us} µs"
                );
                b.step(us, &frame(&d), Fetch::Both, &what);
            }
        }
    }
}

/// 20 Rahmen mit je 65535 µs in einem Aufruf: die Summe liegt über 1 s, darum
/// gibt es keine neue Rate, keinen neuen Zeitstempel und keine neue Güte
/// (C: rangefinder_upt1.c:292-300); die Kennungen ändern sich mit jedem Rahmen.
#[test]
fn window_sum_over_one_second() {
    let mut b = Both::new();
    let mut us = u64::from(b.c.now().us);
    startup(&mut b, &mut us);

    let d = Data {
        flow_x: 5000,
        flow_y: -1000,
        window_us: 20_000,
        distance_mm: 1500,
        valid: 0xF5,
        confidence: 80,
    };
    us += 10_000;
    let r = b.step(us, &frame(&d), Fetch::Both, "Basisrate");
    let base = r.flow.expect("Flussmessung");
    assert_eq!(base.rate, [25.0, -5.0]);

    // 20 Rahmen mit je 65535 µs: Summe 1_310_700 µs > 1 s. Andere Bewegung und
    // Güte als in der Basisrate, damit eine Veröffentlichung auffiele.
    let mut rx = Vec::new();
    for _ in 0..20 {
        rx.extend(frame(&Data {
            flow_x: 1000,
            flow_y: 2000,
            window_us: 65_535,
            confidence: 30,
            ..d
        }));
    }
    us += 10_000;
    let r = b.step(us, &rx, Fetch::Both, "20 Rahmen über 1 s");
    let f = r.flow.expect("Flussmessung");
    assert_eq!(
        f.rate[0].to_bits(),
        base.rate[0].to_bits(),
        "keine neue Rate x"
    );
    assert_eq!(
        f.rate[1].to_bits(),
        base.rate[1].to_bits(),
        "keine neue Rate y"
    );
    assert_eq!(f.time_us, base.time_us, "kein neuer Zeitstempel");
    assert_eq!(f.quality, base.quality, "keine neue Güte");
    assert!(
        f.range_valid && f.flow_valid && f.dt_valid,
        "die Kennungen ändern sich mit jedem Rahmen"
    );
    assert_eq!(r.distance, Some(150), "der letzte Rahmen zählt");
}

/// Unbrauchbare Rahmen für den Fluss: der Zähler ist ein `u8` und läuft über;
/// erst über 5 fällt die Rate auf 0 (C: rangefinder_upt1.c:290-308).
#[test]
fn invalid_frames() {
    /// Frische Seiten mit veröffentlichter Basisrate (25, -5 rad/s, Güte 80).
    fn with_base() -> (Both, u64, FlowData) {
        let mut b = Both::new();
        let mut us = u64::from(b.c.now().us);
        startup(&mut b, &mut us);
        us += 10_000;
        let d = Data {
            flow_x: 5000,
            flow_y: -1000,
            window_us: 20_000,
            distance_mm: 1500,
            valid: 0xF5,
            confidence: 80,
        };
        let r = b.step(us, &frame(&d), Fetch::Both, "Basisrate");
        let base = r.flow.expect("Flussmessung");
        assert_eq!(base.rate, [25.0, -5.0]);
        (b, us, base)
    }

    /// Ein für den Fluss unbrauchbarer Rahmen: Laserkennung 0x00 bei sonst
    /// gültigem Fenster.
    fn bad() -> Vec<u8> {
        frame(&Data {
            window_us: 20_000,
            distance_mm: 1500,
            valid: 0x00,
            confidence: 80,
            ..Data::default()
        })
    }

    // Auf einmal: 4, 5, 6 und 300 unbrauchbare Rahmen in einem Aufruf.
    for &n in &[4u32, 5, 6, 300] {
        let (mut b, mut us, base) = with_base();
        let mut rx = Vec::new();
        for _ in 0..n {
            rx.extend(bad());
        }
        us += 10_000;
        let what = format!("{n} unbrauchbare Rahmen auf einmal");
        let r = b.step(us, &rx, Fetch::Both, &what);
        let f = r.flow.expect("Flussmessung");
        assert_eq!(r.distance, Some(OUT_OF_RANGE), "{what}: Abstand");
        assert_eq!(f.time_us, base.time_us, "{what}: Zeitstempel bleibt");
        if n <= 5 {
            assert_eq!(f.rate, base.rate, "{what}: Rate bleibt");
            assert_eq!(f.quality, base.quality, "{what}: Güte bleibt");
        } else {
            assert_eq!(f.rate, [0.0, 0.0], "{what}: Rate fällt auf 0");
            assert_eq!(f.quality, 0, "{what}: Güte fällt auf 0");
        }
    }

    // Einzeln: je ein unbrauchbarer Rahmen pro Aufruf; ab dem 6. fällt die Rate.
    for &n in &[4u32, 5, 6, 300] {
        let (mut b, mut us, base) = with_base();
        for i in 1..=n {
            us += 10_000;
            let what = format!("{n} unbrauchbare Rahmen einzeln, Rahmen {i}");
            let r = b.step(us, &bad(), Fetch::Both, &what);
            let f = r.flow.expect("Flussmessung");
            assert_eq!(r.distance, Some(OUT_OF_RANGE), "{what}: Abstand");
            assert_eq!(f.time_us, base.time_us, "{what}: Zeitstempel bleibt");
            if i <= 5 {
                assert_eq!(f.rate, base.rate, "{what}: Rate bleibt");
                assert_eq!(f.quality, base.quality, "{what}: Güte bleibt");
            } else {
                assert_eq!(f.rate, [0.0, 0.0], "{what}: Rate fällt auf 0");
                assert_eq!(f.quality, 0, "{what}: Güte fällt auf 0");
            }
        }
    }

    // Ein brauchbarer Rahmen nach dem Abfallen veröffentlicht wieder eine Rate
    // und setzt den Zähler zurück.
    let (mut b, mut us, _) = with_base();
    us += 10_000;
    let mut rx = Vec::new();
    for _ in 0..6 {
        rx.extend(bad());
    }
    let r = b.step(us, &rx, Fetch::Both, "6 auf einmal");
    assert_eq!(r.flow.expect("Flussmessung").rate, [0.0, 0.0]);
    us += 10_000;
    let d = Data {
        flow_x: 2000,
        flow_y: 4000,
        window_us: 20_000,
        distance_mm: 1500,
        valid: 0xF5,
        confidence: 60,
    };
    let r = b.step(us, &frame(&d), Fetch::Both, "danach brauchbar");
    let f = r.flow.expect("Flussmessung");
    assert!(f.rate[0] > 0.0 && f.rate[1] > 0.0, "Rate wieder da");
    assert_eq!(f.quality, 60, "Güte wieder da");
    assert_eq!(f.time_us, us as u32, "neuer Zeitstempel");
}

/// Zufällige Nutzbytes; Abstand, Kennung, Fenster und Güte liegen abwechselnd an
/// den Grenzen und irgendwo daneben.
fn random_data(rng: &mut Rng) -> Data {
    let distance_mm = match rng.next_u32() % 12 {
        0 => 0,
        1 => 24,
        2 => 25,
        3 => 79,
        4 => 80,
        5 => 12000,
        6 => 12001,
        7 => 65535,
        8 => 25 + (rng.next_u32() % 55) as u16, // 25..=79: unter der Fluss-Grenze
        9 => 80 + (rng.next_u32() % 11921) as u16, // 80..=12000: voll brauchbar
        10 => 12001 + (rng.next_u32() % 1000) as u16, // knapp darüber
        _ => rng.next_u32() as u16,
    };
    let valid = match rng.next_u32() % 4 {
        0 => 0x00,
        1 => 0xF4,
        _ => 0xF5,
    };
    let window_us = match rng.next_u32() % 6 {
        0 => 0,
        1 => 1,
        2 => 65535,
        3 => 20000,
        _ => rng.next_u32() as u16,
    };
    let confidence = match rng.next_u32() % 4 {
        0 => 0,
        1 => 100,
        _ => rng.next_u32() as u8,
    };
    Data {
        flow_x: rng.next_u32() as i16,
        flow_y: rng.next_u32() as i16,
        window_us,
        distance_mm,
        valid,
        confidence,
    }
}

/// Ein zufälliger Rahmen: richtig, mit falscher Prüfsumme, abgeschnitten oder
/// mit Müll davor.
fn random_frame(rng: &mut Rng) -> Vec<u8> {
    let mut f = frame(&random_data(rng));
    match rng.next_u32() % 6 {
        0..=2 => f,
        3 => {
            // Falsche Prüfsumme: garantiert verkehrt.
            let sum = f.len() - 2;
            f[sum] = f[sum].wrapping_add(1 + (rng.next_u32() % 255) as u8);
            f
        }
        4 => {
            // Abgeschnitten: der Rest kommt nie an.
            let keep = 1 + (rng.next_u32() as usize % (f.len() - 1));
            f.truncate(keep);
            f
        }
        _ => {
            // Müll davor.
            let mut g = Vec::new();
            for _ in 0..(1 + rng.next_u32() % 4) {
                g.push(rng.next_u32() as u8);
            }
            g.extend(f);
            g
        }
    }
}

/// Zähler für die Abdeckung des Zufallstests.
#[derive(Default)]
struct Counts {
    valid_distance: u32,
    out_of_range: u32,
    usable_flow: u32,
    quality_zero: u32,
}

/// 400 zufällige Abläufe zu 200 Schritten: Schrittweite 1 bis 40 ms, selten
/// 0,9 bis 3 s; je Schritt 0 bis 4 Rahmen, richtig, mit falscher Prüfsumme,
/// abgeschnitten oder mit Müll davor, in Stücken an beliebiger Stelle geteilt;
/// je Schritt zufällig nur Abstand, nur Fluss oder beides abholen.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1);
    let mut counts = Counts::default();
    for run in 0..400 {
        let mut b = Both::new();
        let mut us = u64::from(b.c.now().us);
        // Noch nicht übertragene Bytes: der Strom wird an beliebiger Stelle geteilt.
        let mut pending: Vec<u8> = Vec::new();
        for step in 0..200 {
            us += if rng.next_u32().is_multiple_of(50) {
                900_000 + u64::from(rng.next_u32() % 2_100_001)
            } else {
                1_000 + u64::from(rng.next_u32() % 40) * 1_000
            };
            for _ in 0..(rng.next_u32() % 5) {
                pending.extend(random_frame(&mut rng));
            }
            let take = if pending.is_empty() {
                0
            } else {
                rng.next_u32() as usize % (pending.len() + 1)
            };
            let rx: Vec<u8> = pending.drain(..take).collect();
            let fetch = match rng.next_u32() % 3 {
                0 => Fetch::Range,
                1 => Fetch::Flow,
                _ => Fetch::Both,
            };
            let what = format!("Ablauf {run}, Schritt {step}");
            let prev_flow_us = b.last_flow_us;
            let r = b.step(us, &rx, fetch, &what);
            if let Some(d) = r.distance {
                if d >= 0 {
                    counts.valid_distance += 1;
                } else if d == OUT_OF_RANGE {
                    counts.out_of_range += 1;
                }
            }
            if let Some(f) = r.flow {
                // Nur eine neue Messung zählt, keine stehen gebliebene.
                if f.time_us != prev_flow_us {
                    if f.flow_valid {
                        counts.usable_flow += 1;
                    }
                    if f.quality == 0 {
                        counts.quality_zero += 1;
                    }
                }
            }
        }
    }
    assert!(
        counts.valid_distance >= 100,
        "gültige Abstände nur {} mal",
        counts.valid_distance
    );
    assert!(
        counts.out_of_range >= 100,
        "OUT_OF_RANGE nur {} mal",
        counts.out_of_range
    );
    assert!(
        counts.usable_flow >= 100,
        "brauchbarer Fluss nur {} mal",
        counts.usable_flow
    );
    assert!(
        counts.quality_zero >= 100,
        "Fluss mit Güte 0 nur {} mal",
        counts.quality_zero
    );
}
