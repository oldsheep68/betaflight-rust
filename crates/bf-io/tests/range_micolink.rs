// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den Micolink-Treiber mit dem C-Original (rangefinder_lidarmt.c):
//! Abstand, Flussmessung und gesendete Bytes über deterministische Matrizen und
//! 400 zufällige Abläufe.

mod common;

use bf_io::range::micolink::Micolink;
use bf_io::range::{
    flow_hardware, hardware, DeviceInfo, FlowData, FlowInfo, Now, FLOW_OUT_OF_RANGE, NO_NEW_DATA,
    OUT_OF_RANGE,
};
use bf_oracle::Rng;
use common::range::CSensor;
use common::{assert_bytes, Pipe};
use std::ffi::c_void;

/// Die vier Micolink-Module (C: rangefinder_lidarmt.c:154-159).
const MODULES: [u8; 4] = [
    hardware::MTF01,
    hardware::MTF02,
    hardware::MTF01P,
    hardware::MTF02P,
];

/// Höchstwert in cm je Modul (C: `rangefinderConfigs`, rangefinder_lidarmt.c:154).
fn max_range_cm(hw: u8) -> u16 {
    match hw {
        hardware::MTF01 => 800,
        hardware::MTF02 => 250,
        hardware::MTF01P => 1200,
        hardware::MTF02P => 600,
        _ => unreachable!("kein Micolink-Modul"),
    }
}

/// Rahmen auf der Leitung: Kopf, Geräte-Kennung, System-Kennung, Nachricht,
/// Laufnummer, Nutzlastlänge, Nutzlast, Prüfsumme (8-Bit-Summe aller bisherigen
/// Bytes). C: Rahmenformat in rangefinder_lidarmt.c:64-69.
fn frame(msg: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0xEF, 1, 0, msg, 0, payload.len() as u8];
    f.extend_from_slice(payload);
    let sum = f.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    f.push(sum);
    f
}

/// Nutzbytes einer Abstandsmessung (C: rangefinder_lidarmt.c:74-86).
#[derive(Clone, Copy, Default)]
struct Payload {
    time_ms: u32,
    distance_mm: u32,
    strength: u8,
    precision: u8,
    dis_status: u8,
    flow_x: i16,
    flow_y: i16,
    flow_quality: u8,
    flow_status: u8,
}

impl Payload {
    fn bytes(&self) -> [u8; 20] {
        let mut p = [0u8; 20];
        p[0..4].copy_from_slice(&self.time_ms.to_le_bytes());
        p[4..8].copy_from_slice(&self.distance_mm.to_le_bytes());
        p[8] = self.strength;
        p[9] = self.precision;
        p[10] = self.dis_status;
        // p[11] reserviert
        p[12..14].copy_from_slice(&self.flow_x.to_le_bytes());
        p[14..16].copy_from_slice(&self.flow_y.to_le_bytes());
        p[16] = self.flow_quality;
        p[17] = self.flow_status;
        // p[18..20] reserviert
        p
    }
}

/// Rahmen mit Nachricht 81 (Abstand und Fluss).
fn range_frame(p: &Payload) -> Vec<u8> {
    frame(81, &p.bytes())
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

/// Lebenszeichen im Gesendeten zählen: 20 Bytes mit Kopf `EF 01 00 01` und
/// Nutzlastlänge 13 (C: `mtSendHeartbeat`, rangefinder_lidarmt.c:184).
fn count_heartbeats(sent: &[u8]) -> u32 {
    assert_eq!(sent.len() % 20, 0, "es werden nur Lebenszeichen gesendet");
    sent.chunks_exact(20)
        .filter(|h| h[0] == 0xEF && h[1] == 1 && h[2] == 0 && h[3] == 1 && h[5] == 13)
        .count() as u32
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

/// Beide Seiten: C über [`CSensor`], Rust über [`Micolink`] an einer [`Pipe`].
struct Both {
    c: CSensor,
    m: Micolink,
    port: Pipe,
    /// Lebenszeichen, die Rust bisher gesendet hat.
    heartbeats: u32,
    /// Zeitstempel der letzten gelieferten Flussmessung.
    last_flow_us: u32,
}

impl Both {
    /// Startet beide Seiten mit Modul `hw`. Der Fluss wird auf beiden Seiten zur
    /// selben Zeit neu gestartet, weil C ihn schon vor `c.now()` gestartet hat;
    /// danach synchronisiert ein gültiger Rahmen die Lebenszeichen, denn C hat
    /// den Port schon beim Boot geöffnet (Vorgabe der Aufgabe).
    fn new(hw: u8) -> Self {
        let c = CSensor::new(hw, flow_hardware::MT, |_| {});
        let now = c.now();
        // SAFETY: `mtOpticalflowInit` nimmt den Gerätezeiger nicht zur Hand
        // (UNUSED(dev), rangefinder_lidarmt.c:370).
        unsafe {
            c.fc.func::<extern "C" fn(*mut c_void)>("rangefinder_lidarmt.c:mtOpticalflowInit")(
                std::ptr::null_mut(),
            );
        }
        let mut m = Micolink::new(hw, now).expect("Micolink-Modul");
        m.start_flow(now);
        let mut both = Self {
            c,
            m,
            port: Pipe::default(),
            heartbeats: 0,
            last_flow_us: 0,
        };
        let sync = range_frame(&Payload {
            distance_mm: 1000,
            dis_status: 1,
            flow_x: 10,
            flow_y: -10,
            flow_quality: 200,
            flow_status: 1,
            ..Payload::default()
        });
        both.step(u64::from(now.us), &sync, Fetch::Both, "Synchronisation");
        // Die Laufnummer der Lebenszeichen muss auf beiden Seiten übereinstimmen.
        let c_seq: u8 = both.c.fc.read("rangefinder_lidarmt.c:mtHeartbeatSeq");
        assert_eq!(
            c_seq,
            (both.heartbeats % 256) as u8,
            "Laufnummer der Lebenszeichen nach der Synchronisation"
        );
        both
    }

    /// Ein Schritt auf beiden Seiten zur gleichen Zeit mit denselben Bytes:
    /// Abstand, Flussmessung und gesendete Bytes müssen übereinstimmen.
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
            let r_flow = self.m.flow(now, &mut self.port);
            assert_flow_eq(&r_flow, &c_flow, what);
            self.last_flow_us = r_flow.time_us;
            result.flow = Some(r_flow);
        }
        let c_sent = self.c.sent();
        let r_sent = std::mem::take(&mut self.port.tx);
        assert_bytes(&r_sent, &c_sent, what);
        self.heartbeats += count_heartbeats(&r_sent);
        result.sent = r_sent;
        result
    }
}

/// Nummern 0 bis 20: nur 4 bis 7 liefern `Some`; die Geräte-Angaben der vier
/// Module stimmen mit C und mit der Tabelle überein.
#[test]
fn detect() {
    let c = CSensor::new(hardware::MTF01, flow_hardware::MT, |_| {});
    let now = c.now();
    // SAFETY: `mtRangefinderDetect` bricht bei fremden Nummern ab, bevor es
    // `dev` oder den Port berührt (rangefinder_lidarmt.c:347-350); der Aufzählungs-
    // typ ist ein Byte (-fshort-enums).
    let c_detect = unsafe {
        c.fc.func::<extern "C" fn(*mut c_void, u8) -> bool>("mtRangefinderDetect")
    };
    for hw in 0..=20u8 {
        if MODULES.contains(&hw) {
            continue;
        }
        assert!(
            Micolink::new(hw, now).is_none(),
            "Rust hält {hw} für ein Micolink-Modul"
        );
        assert!(
            !c_detect(std::ptr::null_mut(), hw),
            "C hält {hw} für ein Micolink-Modul"
        );
    }
    for hw in MODULES {
        let c = CSensor::new(hw, flow_hardware::MT, |_| {});
        let now = c.now();
        let m = Micolink::new(hw, now).expect("Micolink-Modul");
        assert_eq!(m.info(), c.range_info(), "Angaben Sensor {hw} gegen C");
        assert_eq!(
            m.flow_info(),
            c.flow_info(),
            "Fluss-Angaben Sensor {hw} gegen C"
        );
        let delay_ms = if matches!(hw, hardware::MTF02 | hardware::MTF02P) {
            20
        } else {
            10
        };
        assert_eq!(
            m.info(),
            DeviceInfo {
                delay_ms,
                max_range_cm: max_range_cm(hw) as i16,
                cone: 900,
                cone_extended: 900,
            },
            "Angaben Sensor {hw}"
        );
        assert_eq!(
            m.flow_info(),
            FlowInfo {
                delay_ms,
                min_range_cm: 8,
                min_quality: 30,
                gyro_delay_us: 30000,
            },
            "Fluss-Angaben Sensor {hw}"
        );
    }
}

/// Je Modul Abstand 0, 1, 79, 80, Höchstwert in mm und eins mehr, `u32::MAX`;
/// dazu Werte ab 0x10000 mit hohen Bytes ungleich null, damit ein falsch
/// gelesenes Abstandsfeld (C: `mtReadU32`, rangefinder_lidarmt.c:170) nicht
/// aus einem unbrauchbaren einen brauchbaren Wert machen kann; `dis_status`
/// und `flow_status` 0, 1, 2; Güte 0, 1, 254, 255 — alles gegen C.
#[test]
fn matrix() {
    for hw in MODULES {
        let mut b = Both::new(hw);
        let mut us = u64::from(b.c.now().us);
        let max_mm = u32::from(max_range_cm(hw)) * 10;
        for &distance_mm in &[
            0u32,
            1,
            79,
            80,
            max_mm,
            max_mm + 1,
            u32::MAX,
            0x0001_0000 + 1,
            0x0001_0000 + 79,
            0x0001_0000 + 80,
            0x0001_0000 + max_mm,
            0x0001_0000 + max_mm + 1,
            0x0100_0000 + 500,
        ] {
            for dis_status in 0..=2u8 {
                for flow_status in 0..=2u8 {
                    for flow_quality in [0u8, 1, 254, 255] {
                        us += 10_000;
                        let p = Payload {
                            distance_mm,
                            strength: 200,
                            precision: 1,
                            dis_status,
                            flow_x: 50,
                            flow_y: -100,
                            flow_quality,
                            flow_status,
                            ..Payload::default()
                        };
                        let what = format!(
                            "Sensor {hw}, Abstand {distance_mm} mm, dis_status {dis_status}, \
                             flow_status {flow_status}, Güte {flow_quality}"
                        );
                        b.step(us, &range_frame(&p), Fetch::Both, &what);
                    }
                }
            }
        }
    }
}

/// Nutzlast 0, 19, 20, 21, 64, 65 und 255 Bytes; bei mehr als 64 beginnt die
/// Suche neu, danach muss ein gewöhnlicher Rahmen wieder gefunden werden.
#[test]
fn payload_lengths() {
    for hw in MODULES {
        let mut b = Both::new(hw);
        let mut us = u64::from(b.c.now().us);
        for len in [0usize, 19, 20, 21, 64, 65, 255] {
            us += 10_000;
            // Ab 20 Bytes steht eine gültige Messung vornan, sonst Füllbytes.
            let mut payload = vec![0xAAu8; len];
            if len >= 20 {
                payload[..20].copy_from_slice(
                    &Payload {
                        distance_mm: 500,
                        dis_status: 1,
                        flow_x: 25,
                        flow_y: -25,
                        flow_quality: 100,
                        flow_status: 1,
                        ..Payload::default()
                    }
                    .bytes(),
                );
            }
            let what = format!("Sensor {hw}, Nutzlast {len} Bytes");
            b.step(us, &frame(81, &payload), Fetch::Both, &what);
            us += 10_000;
            let p = Payload {
                distance_mm: 600,
                dis_status: 1,
                flow_quality: 100,
                flow_status: 1,
                ..Payload::default()
            };
            b.step(
                us,
                &range_frame(&p),
                Fetch::Both,
                &format!("{what}: danach"),
            );
        }
    }
}

/// Auch ein Rahmen mit anderer Nachrichtennummer und gültiger Prüfsumme gilt als
/// Lebenszeichen des Moduls; je Aufruf geht höchstens eines hinaus.
#[test]
fn other_message_counts_as_lifetime() {
    let mut b = Both::new(hardware::MTF01);
    let mut us = u64::from(b.c.now().us);
    us += 10_000;
    let r = b.step(us, &frame(42, &[1, 2, 3]), Fetch::Both, "fremde Nachricht");
    assert!(r.sent.is_empty(), "gerade eben kam ein Rahmen an");
    us += 500_000;
    let r = b.step(us, &[], Fetch::Range, "500 ms Stille");
    assert!(r.sent.is_empty(), "nach 500 ms noch kein Lebenszeichen");
    us += 500_000;
    let r = b.step(us, &[], Fetch::Range, "1000 ms Stille");
    assert_eq!(r.sent.len(), 20, "nach 1000 ms ein Lebenszeichen");
    us += 10_000;
    let r = b.step(us, &[], Fetch::Both, "beide Aufgaben");
    assert_eq!(r.sent.len(), 40, "je Aufgabe ein Lebenszeichen");
}

/// 5 s ohne Bytes in Schritten von 10 ms: ab 1000 ms Stille geht je Aufgabe ein
/// Lebenszeichen hinaus, die Laufnummer läuft über 255 hinaus.
#[test]
fn silence() {
    let mut b = Both::new(hardware::MTF02);
    let mut us = u64::from(b.c.now().us);
    for k in 1..=500u64 {
        us += 10_000;
        let r = b.step(us, &[], Fetch::Both, &format!("Stille, Schritt {k}"));
        if k < 100 {
            assert!(r.sent.is_empty(), "Schritt {k}: vor 1000 ms Stille still");
        } else {
            assert_eq!(
                r.sent.len(),
                40,
                "Schritt {k}: je Aufgabe ein Lebenszeichen"
            );
            for h in r.sent.chunks_exact(20) {
                // Form des Lebenszeichens (C: mtSendHeartbeat, :184-217).
                assert_eq!(&h[0..4], &[0xEF, 1, 0, 1], "Schritt {k}: Kopf");
                assert_eq!(h[5], 13, "Schritt {k}: Nutzlastlänge");
                assert_eq!(
                    &h[6..10],
                    &((us / 1000) as u32).to_le_bytes(),
                    "Schritt {k}: Zeit"
                );
                assert_eq!(
                    &h[10..19],
                    &[30, 0, 1, 0, 1, 0, 0, 0, 0],
                    "Schritt {k}: Nutzlast"
                );
                let sum = h[..19].iter().fold(0u8, |a, b| a.wrapping_add(*b));
                assert_eq!(h[19], sum, "Schritt {k}: Prüfsumme");
            }
        }
    }
    assert!(
        b.heartbeats > 256,
        "die Laufnummer läuft über 255 hinaus ({} Lebenszeichen)",
        b.heartbeats
    );
    let c_seq: u8 = b.c.fc.read("rangefinder_lidarmt.c:mtHeartbeatSeq");
    assert_eq!(
        c_seq,
        (b.heartbeats % 256) as u8,
        "Laufnummer der Lebenszeichen gegen C"
    );
}

/// Ein Messwert kommt nur einmal; die Werte selbst entsprechen dem Rahmen in
/// `micolink_answers` (tests/range_c_side.rs).
#[test]
fn distance_comes_once() {
    let mut b = Both::new(hardware::MTF01);
    let mut us = u64::from(b.c.now().us);
    us += 10_000;
    let p = Payload {
        distance_mm: 1234,
        dis_status: 1,
        flow_x: 50,
        flow_y: -100,
        flow_quality: 255,
        flow_status: 1,
        ..Payload::default()
    };
    let r = b.step(us, &range_frame(&p), Fetch::Both, "ein Rahmen");
    assert_eq!(r.distance, Some(123), "1234 mm sind 123 cm");
    assert_eq!(
        b.m.take_distance(),
        NO_NEW_DATA,
        "jeder Wert kommt nur einmal"
    );
    assert_eq!(b.c.read_range(), NO_NEW_DATA, "C ebenso");
    let f = r.flow.expect("Flussmessung");
    assert_eq!(f.rate, [0.5, -1.0]);
    assert_eq!(f.quality, 100);
    assert!(f.range_valid && f.flow_valid && f.dt_valid);
    // Unter 80 mm ist der Abstand für den Fluss ausserhalb des Bereichs.
    us += 10_000;
    let p = Payload {
        distance_mm: 40,
        dis_status: 1,
        flow_quality: 255,
        flow_status: 1,
        ..Payload::default()
    };
    let r = b.step(us, &range_frame(&p), Fetch::Both, "zu nah");
    assert_eq!(r.distance, Some(4), "40 mm sind 4 cm");
    let f = r.flow.expect("Flussmessung");
    assert_eq!(f.quality, FLOW_OUT_OF_RANGE, "Abstand unter 80 mm");
    assert!(!f.range_valid);
}

/// Zufällige Nutzbytes; der Abstand liegt abwechselnd an den Grenzen des
/// Messbereichs und irgendwo darin.
fn random_payload(rng: &mut Rng, hw: u8) -> Payload {
    let max_mm = u32::from(max_range_cm(hw)) * 10;
    let distance_mm = match rng.next_u32() % 8 {
        0 => 0,
        1 => 1,
        2 => 79,
        3 => 80,
        4 => max_mm,
        5 => max_mm + 1,
        6 => u32::MAX,
        _ => rng.next_u32() % (max_mm + 1),
    };
    let flow_quality = match rng.next_u32() % 5 {
        0 => 0,
        1 => 1,
        2 => 254,
        3 => 255,
        _ => rng.next_u32() as u8,
    };
    Payload {
        time_ms: rng.next_u32(),
        distance_mm,
        strength: rng.next_u32() as u8,
        precision: rng.next_u32() as u8,
        dis_status: (rng.next_u32() % 3) as u8,
        flow_x: rng.next_u32() as i16,
        flow_y: rng.next_u32() as i16,
        flow_quality,
        flow_status: (rng.next_u32() % 3) as u8,
    }
}

/// Ein zufälliger Rahmen: richtig, mit falscher Prüfsumme, abgeschnitten oder
/// mit Müll davor.
fn random_frame(rng: &mut Rng, hw: u8) -> Vec<u8> {
    let mut f = range_frame(&random_payload(rng, hw));
    match rng.next_u32() % 6 {
        0..=2 => f,
        3 => {
            // Falsche Prüfsumme: garantiert verkehrt.
            let last = f.len() - 1;
            f[last] = f[last].wrapping_add(1 + (rng.next_u32() % 255) as u8);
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
    for hw in MODULES {
        for run in 0..100 {
            let mut b = Both::new(hw);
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
                    pending.extend(random_frame(&mut rng, hw));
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
                let what = format!("Sensor {hw}, Ablauf {run}, Schritt {step}");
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

/// `start_flow` stellt die Flusssummen und -zähler auf null (C:
/// `mtOpticalflowInit`, rangefinder_lidarmt.c:370). Ein Rahmen direkt nach dem
/// Neustart macht jeden verfälschten Anfangswert in Rate, Güte oder
/// `flow_valid` sichtbar; beide Seiten werden zur selben Zeit neu gestartet.
#[test]
fn flow_restart_resets_sums() {
    let mut b = Both::new(hardware::MTF01);
    let mut us = u64::from(b.c.now().us);

    // Erster Neustart, dann ein Rahmen mit Bewegung und voller Güte.
    us += 10_000;
    let now = b.c.feed(us, &[]);
    // SAFETY: `mtOpticalflowInit` nimmt den Gerätezeiger nicht zur Hand
    // (UNUSED(dev), rangefinder_lidarmt.c:370).
    unsafe {
        b.c.fc
            .func::<extern "C" fn(*mut c_void)>("rangefinder_lidarmt.c:mtOpticalflowInit")(
            std::ptr::null_mut(),
        );
    }
    b.m.start_flow(now);
    us += 10_000;
    let p = Payload {
        distance_mm: 1000,
        dis_status: 1,
        flow_x: 100,
        flow_y: -100,
        flow_quality: 255,
        flow_status: 1,
        ..Payload::default()
    };
    let r = b.step(
        us,
        &range_frame(&p),
        Fetch::Both,
        "Neustart, Rahmen mit Fluss",
    );
    assert_eq!(r.distance, Some(100), "1000 mm sind 100 cm");
    let f = r.flow.expect("Flussmessung");
    assert_eq!(f.rate, [1.0, -1.0], "Raten aus genau einem Rahmen");
    assert_eq!(f.quality, 100, "Güte aus genau einem Rahmen");
    assert!(f.dt_valid && f.flow_valid && f.range_valid);

    // Zweiter Neustart, dann ein Rahmen ohne brauchbaren Fluss: `flow_valid`
    // muss falsch und Rate und Güte 0 bleiben.
    us += 10_000;
    let now = b.c.feed(us, &[]);
    // SAFETY: wie oben.
    unsafe {
        b.c.fc
            .func::<extern "C" fn(*mut c_void)>("rangefinder_lidarmt.c:mtOpticalflowInit")(
            std::ptr::null_mut(),
        );
    }
    b.m.start_flow(now);
    us += 10_000;
    let p = Payload {
        flow_status: 0,
        ..p
    };
    let r = b.step(
        us,
        &range_frame(&p),
        Fetch::Both,
        "Neustart, Rahmen ohne Fluss",
    );
    let f = r.flow.expect("Flussmessung");
    assert_eq!(f.rate, [0.0, 0.0], "keine Raten ohne brauchbaren Fluss");
    assert_eq!(f.quality, 0, "Güte 0 ohne brauchbaren Fluss");
    assert!(f.dt_valid && f.range_valid);
    assert!(!f.flow_valid, "flow_valid ohne brauchbaren Fluss");
}

/// Ohne `start_flow` entsprechen die Anfangswerte aus `new` den C-Statics
/// (rangefinder_lidarmt.c:129-151), die alle null sind: Der erste
/// Flussmesswert darf nicht verfälscht sein. C wird dazu auf Uhrzeit 0
/// initialisiert, damit der Zeitnullpunkt des Flusses auf beiden Seiten gleich
/// ist; `new` setzt ihn in Rust ebenfalls auf 0.
#[test]
fn flow_sums_start_at_zero() {
    let c = CSensor::new(hardware::MTF01, flow_hardware::MT, |_| {});
    c.fc.set_time(0);
    // SAFETY: `mtOpticalflowInit` nimmt den Gerätezeiger nicht zur Hand
    // (UNUSED(dev), rangefinder_lidarmt.c:370).
    unsafe {
        c.fc.func::<extern "C" fn(*mut c_void)>("rangefinder_lidarmt.c:mtOpticalflowInit")(
            std::ptr::null_mut(),
        );
    }
    let _ = c.sent(); // verwirft etwaige Lebenszeichen aus dem Boot
    let mut m = Micolink::new(hardware::MTF01, Now { ms: 0, us: 0 }).expect("Micolink-Modul");
    let mut port = Pipe::default();

    // Erster Rahmen mit Flussstatus, aber ohne Bewegung und mit Güte 0: Ein
    // verfälschter Anfangswert in den Summen stünde direkt in der Rate.
    let p = Payload {
        distance_mm: 1000,
        dis_status: 1,
        flow_status: 1,
        ..Payload::default()
    };
    let rx = range_frame(&p);
    let now = c.feed(10_000, &rx);
    port.rx.extend(rx.iter().copied());
    c.update_flow();
    let c_flow = c.read_flow();
    let r_flow = m.flow(now, &mut port);
    assert_flow_eq(&r_flow, &c_flow, "erster Fluss ohne start_flow");
    assert_eq!(r_flow.time_us, 10_000, "Fluss-Zeit");
    assert_eq!(r_flow.rate, [0.0, 0.0], "Raten ohne Bewegung");
    assert_eq!(r_flow.quality, 0, "Güte");
    assert!(r_flow.dt_valid && r_flow.flow_valid && r_flow.range_valid);
    assert_bytes(&std::mem::take(&mut port.tx), &c.sent(), "gesendete Bytes");
}
