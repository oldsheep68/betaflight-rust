// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::TelemetryConfig;
use bf_io::data::{sensors, FlightData};
use bf_io::telemetry::ibus::Ibus;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

const DISCOVER: u8 = 0x80;
const TYPE: u8 = 0x90;
const MEASURE: u8 = 0xA0;

/// Geprüfte Anfrage von 4 Byte: Länge, Befehl mit Adresse, Prüfsumme little-endian.
fn request(command: u8, address: u8) -> [u8; 4] {
    let byte = command | (address & 0x0F);
    let sum = 0xFFFFu16.wrapping_sub(4).wrapping_sub(u16::from(byte));
    [4, byte, sum as u8, (sum >> 8) as u8]
}

/// C-Seite: `respondToIbusRequest` direkt aufrufen, wie der IBUS-Empfänger es tut.
fn c_respond(fc: &Fc, req: &[u8; 4]) -> (u8, Vec<u8>) {
    // SAFETY: Signatur aus telemetry/ibus_shared.h.
    let f = unsafe { fc.func::<unsafe extern "C" fn(*const u8) -> u8>("respondToIbusRequest") };
    // SAFETY: `req` lebt während des Aufrufs und ist 4 Byte lang, wie C erwartet.
    let ret = unsafe { f(req.as_ptr()) };
    (ret, fc.serial_tx(PORT))
}

/// Vergleicht eine Antwort auf `req` beider Seiten (Flugzustand `d`).
fn compare(
    fc: &Fc,
    rust: &mut Ibus,
    port: &mut Pipe,
    req: &[u8; 4],
    d: &FlightData,
    cfg: &TelemetryConfig,
    what: &str,
) -> Vec<u8> {
    apply(fc, d);
    let (c_ret, c_tx) = c_respond(fc, req);
    let rust_ret = rust.respond(req, d, cfg, port);
    let rust_tx = std::mem::take(&mut port.tx);
    assert_eq!(rust_ret, c_ret, "{what}: Zahl der gesendeten Bytes");
    assert_bytes(&rust_tx, &c_tx, what);
    rust_tx
}

/// Reicht `bytes` durch beide Empfangswege (`handleIbusTelemetry` und
/// [`Ibus::process`]) und vergleicht die Ausgaben; liefert die Rust-Ausgabe.
fn feed(
    fc: &Fc,
    rust: &mut Ibus,
    port: &mut Pipe,
    d: &FlightData,
    cfg: &TelemetryConfig,
    bytes: &[u8],
    what: &str,
) -> Vec<u8> {
    apply(fc, d);
    fc.serial_rx(PORT, bytes);
    port.rx.extend(bytes.iter().copied());
    fc.call("handleIbusTelemetry");
    rust.process(d, cfg, port);
    let rust_tx = std::mem::take(&mut port.tx);
    let c_tx = fc.serial_tx(PORT);
    assert_bytes(&rust_tx, &c_tx, what);
    rust_tx
}

/// Belegt die Sensorliste: `types` ab Platz 0, der Rest bleibt auf Nichts.
fn with_sensors(types: &[u8]) -> impl Fn(&mut bf_config::pg::Config) {
    let types = types.to_vec();
    move |c| {
        let t = c.get_mut::<TelemetryConfig>();
        t.flysky_sensors = [0; 15];
        for (i, ty) in types.iter().enumerate() {
            t.flysky_sensors[i] = *ty;
        }
    }
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut compared = 0usize;
    let mut long_frames = 0usize;
    let mut silent = 0usize;
    // Jede Sensorart 0 bis 255; die Liste hat 15 Plätze, also 15 Arten je Start.
    // Der Massenvergleich läuft über `respond` (wie der IBUS-Empfänger aufruft),
    // weil C beim byteweisen Empfang ausserhalb des Vier-Byte-Fensters liest
    // (C-Fund, siehe Modulkopf von ibus.rs) und das Ergebnis vom Speicherlayout
    // abhängt; `respond` selbst ist davon nicht betroffen.
    for first in (0..256usize).step_by(15) {
        let types: Vec<u8> = (first..(first + 15).min(256)).map(|t| t as u8).collect();
        let (fc, cfg) = boot_telemetry(6, with_sensors(&types));
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mut rust = Ibus::new();
        let mut port = Pipe::default();
        // Erste Adresse 1 wird zur Basisadresse; Adresse 1..=15 trifft Platz 0..14.
        let d = random_data(&mut rng);
        compare(
            &fc,
            &mut rust,
            &mut port,
            &request(DISCOVER, 1),
            &d,
            &tcfg,
            "Basisadresse",
        );
        for address in 1u8..=15 {
            for command in [DISCOVER, TYPE, MEASURE] {
                for _ in 0..50 {
                    let d = random_data(&mut rng);
                    let art = types.get((address - 1) as usize).copied().unwrap_or(0);
                    let what = format!("Art {art}, Befehl {command:02x}, Adresse {address}");
                    let out = compare(
                        &fc,
                        &mut rust,
                        &mut port,
                        &request(command, address),
                        &d,
                        &tcfg,
                        &what,
                    );
                    compared += 1;
                    if out.len() >= 14 {
                        long_frames += 1;
                    }
                    if out.is_empty() {
                        silent += 1;
                    }
                }
            }
        }
    }
    assert_eq!(compared, 18 * 15 * 3 * 50);
    // Zusammengesetzte Sensoren (0xEF, 0xF0, 0xFD) müssen vorgekommen sein,
    // und leere Antworten (Platz mit Art 0) auch.
    assert!(long_frames > 100, "lange Rahmen: {long_frames}");
    assert!(silent > 100, "stille Antworten: {silent}");
}

#[test]
fn base_address() {
    let mut rng = Rng::new(2);
    for first in [1u8, 3, 14] {
        // Alle 15 Plätze mit verschiedenen Arten belegt (keine Art 0).
        let types: Vec<u8> = (1..=15).collect();
        let (fc, cfg) = boot_telemetry(6, with_sensors(&types));
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mut rust = Ibus::new();
        let mut port = Pipe::default();
        // Die erste Adresse wird zur Basisadresse.
        let d = random_data(&mut rng);
        let out = compare(
            &fc,
            &mut rust,
            &mut port,
            &request(DISCOVER, first),
            &d,
            &tcfg,
            "erste Adresse",
        );
        assert!(!out.is_empty(), "Basis {first}: erste Adresse antwortet");
        // Adressen davor bleiben ohne Antwort, ab der Basis antwortet jeder Platz.
        for address in 0u8..=15 {
            let d = random_data(&mut rng);
            let out = compare(
                &fc,
                &mut rust,
                &mut port,
                &request(DISCOVER, address),
                &d,
                &tcfg,
                &format!("Basis {first}, Adresse {address}"),
            );
            let reachable = address >= first && address - first < 15;
            assert_eq!(
                !out.is_empty(),
                reachable,
                "Basis {first}, Adresse {address}: Antwort"
            );
        }
    }
    // Nur die ersten drei Plätze belegt: Adressen hinter der belegten Liste
    // (Platz mit Art 0) bleiben ohne Antwort. Ein Index ab 15 ist wegen der
    // Vier-Bit-Adresse und der automatischen Basisadresse nicht erreichbar.
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[1, 2, 3]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 1),
        &d,
        &tcfg,
        "Basisadresse",
    );
    for address in 1u8..=15 {
        let d = random_data(&mut rng);
        let out = compare(
            &fc,
            &mut rust,
            &mut port,
            &request(DISCOVER, address),
            &d,
            &tcfg,
            &format!("Adresse {address}"),
        );
        assert_eq!(!out.is_empty(), address <= 3, "Adresse {address}: Antwort");
    }
}

#[test]
fn report_cell_voltage() {
    let mut responses = [Vec::new(), Vec::new()];
    for (i, rcv) in [0u8, 1].into_iter().enumerate() {
        // Gleiche Flugzustände für beide Einstellungen.
        let mut rng = Rng::new(3);
        let (fc, cfg) = boot_telemetry(6, |c| {
            let t = c.get_mut::<TelemetryConfig>();
            t.report_cell_voltage = rcv;
            t.flysky_sensors = [0x03, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        });
        let tcfg = *cfg.get::<TelemetryConfig>();
        let mut rust = Ibus::new();
        let mut port = Pipe::default();
        let d = random_data(&mut rng);
        compare(
            &fc,
            &mut rust,
            &mut port,
            &request(DISCOVER, 1),
            &d,
            &tcfg,
            "Basisadresse",
        );
        for _ in 0..50 {
            let d = random_data(&mut rng);
            // Platz 0: Gesamtspannung oder Zellspannung, Platz 1: Zellspannung
            responses[i].push(compare(
                &fc,
                &mut rust,
                &mut port,
                &request(MEASURE, 1),
                &d,
                &tcfg,
                &format!("report_cell_voltage {rcv}, Spannung"),
            ));
            compare(
                &fc,
                &mut rust,
                &mut port,
                &request(MEASURE, 2),
                &d,
                &tcfg,
                &format!("report_cell_voltage {rcv}, Zelle"),
            );
        }
    }
    // Die Einstellung muss einen sichtbaren Unterschied machen.
    assert!(
        responses[0].iter().zip(&responses[1]).any(|(a, b)| a != b),
        "report_cell_voltage ändert nichts"
    );
}

/// Randwerte, die `random_data` nicht erzeugt: negativer Gierwinkel,
/// gebrochene und negative Höhe, negativer Luftdruck, Temperaturüberlauf.
/// Vergleich auf Antwortebene (`respond`), wie der IBUS-Empfänger aufruft.
#[test]
fn edge_values() {
    let mut rng = Rng::new(5);
    // Platz 0..5: Heading, Yaw, Höhe, Druck, Temperatur, Spannung.
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[0x08, 0x11, 0x83, 0x41, 0x01, 0x03]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 1),
        &d,
        &tcfg,
        "Basisadresse",
    );
    // Negativer Gierwinkel: `random_data` erzeugt nur 0..3599.
    for yaw in [-1800i16, -1805, -1, 0, 1, 3599] {
        let mut d = random_data(&mut rng);
        d.attitude[2] = yaw;
        for address in 1u8..=2 {
            compare(
                &fc,
                &mut rust,
                &mut port,
                &request(MEASURE, address),
                &d,
                &tcfg,
                &format!("Gierwinkel {yaw}, Adresse {address}"),
            );
        }
    }
    // Gebrochene und negative Höhe: C schneidet die Float-Zahl ab.
    for altitude in [-0.5f32, -12499.875, 125000.0] {
        let mut d = random_data(&mut rng);
        d.baro_altitude = altitude;
        compare(
            &fc,
            &mut rust,
            &mut port,
            &request(MEASURE, 3),
            &d,
            &tcfg,
            &format!("Höhe {altitude}"),
        );
    }
    // Negativer Luftdruck: C verknüpft int32 mit uint32.
    let mut d = random_data(&mut rng);
    d.baro_pressure = -1;
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(MEASURE, 4),
        &d,
        &tcfg,
        "Druck -1",
    );
    // Temperatur über den uint16-Überlauf: -40 °C * 10 + 400 = 0 (mod 2^16).
    for (baro, gyro, baro_t) in [(false, -40i16, 0i32), (true, -40, -4000), (true, 85, 8500)] {
        let mut d = random_data(&mut rng);
        d.sensors &= !sensors::BARO;
        if baro {
            d.sensors |= sensors::BARO;
        }
        d.gyro_temperature = gyro;
        d.baro_temperature = baro_t;
        compare(
            &fc,
            &mut rust,
            &mut port,
            &request(MEASURE, 5),
            &d,
            &tcfg,
            &format!("Temperatur baro={baro} gyro={gyro} baro_t={baro_t}"),
        );
    }
    // report_cell_voltage über 1: C wertet jedes ungleich 0 als wahr.
    let (fc, cfg) = boot_telemetry(6, |c| {
        let t = c.get_mut::<TelemetryConfig>();
        t.report_cell_voltage = 2;
        t.flysky_sensors = [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    });
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 1),
        &d,
        &tcfg,
        "Basisadresse",
    );
    for _ in 0..20 {
        let d = random_data(&mut rng);
        compare(
            &fc,
            &mut rust,
            &mut port,
            &request(MEASURE, 1),
            &d,
            &tcfg,
            "report_cell_voltage 2",
        );
    }
}

/// Erste Anfrage an Adresse 0: 0 ist die ungültige Adresse, die Basis bleibt
/// darum ungesetzt; die Bereichsprüfung lässt Adresse 0 mit belegtem Platz 0
/// trotzdem zu. Beides muss auf beiden Seiten gleich aussehen.
#[test]
fn address_zero_first() {
    let mut rng = Rng::new(6);
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[0x03, 0x04]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    for command in [DISCOVER, TYPE, MEASURE] {
        let d = random_data(&mut rng);
        let out = compare(
            &fc,
            &mut rust,
            &mut port,
            &request(command, 0),
            &d,
            &tcfg,
            &format!("Adresse 0, Befehl {command:02x}"),
        );
        assert!(!out.is_empty(), "Adresse 0 mit belegtem Platz 0 antwortet");
    }
    // Die erste Anfrage mit einer Adresse ungleich 0 setzt die Basis auf 1:
    // Adresse 1 trifft Platz 0, Adresse 2 Platz 1, ab Adresse 3 ist die Liste leer.
    for address in 1u8..=3 {
        let d = random_data(&mut rng);
        let out = compare(
            &fc,
            &mut rust,
            &mut port,
            &request(DISCOVER, address),
            &d,
            &tcfg,
            &format!("Adresse {address}"),
        );
        assert_eq!(!out.is_empty(), address <= 2, "Adresse {address}: Antwort");
    }
    // Mit gesetzter Basis 1 liegt Adresse 0 davor und bleibt ohne Antwort.
    let d = random_data(&mut rng);
    let out = compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 0),
        &d,
        &tcfg,
        "Adresse 0 nach Basis 1",
    );
    assert!(
        out.is_empty(),
        "Adresse 0 unter der Basis bleibt ohne Antwort"
    );
}

/// Echo-Varianten für [`process_matches_c`].
#[derive(Clone, Copy)]
enum Echo {
    Clean,
    Corrupted,
    Split,
    Short,
}

#[test]
fn process_matches_c() {
    let mut rng = Rng::new(4);
    // Phase 1: Antworten und Echo. Basis vorab auf 3 gesetzt (Anfrage an
    // Adresse 3 auf Antwortebene); Anfragen an Adresse 3 treffen Platz 0.
    // Beim byteweisen Empfang entstehen Zwischenfenster; an Position 1 stehen
    // darin nur 0, 4 oder die Prüfsummenbytes der Anfragen (0x78/0x68/0x58 und
    // 0xFF) – keines ist Befehl mit Adresse 3, und Platz 1..14 ist leer.
    // So bleibt das ausserhalb des Fensters lesende C (C-Fund, siehe
    // Modulkopf von ibus.rs) ohne sichtbare Wirkung und der Vergleich ist
    //deterministisch.
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[0x03]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 3),
        &d,
        &tcfg,
        "Basisadresse",
    );
    let variants = [Echo::Clean, Echo::Corrupted, Echo::Split, Echo::Short];
    for round in 0..10usize {
        for (i, command) in [DISCOVER, TYPE, MEASURE].into_iter().enumerate() {
            let d = random_data(&mut rng);
            let out = feed(
                &fc,
                &mut rust,
                &mut port,
                &d,
                &tcfg,
                &request(command, 3),
                &format!("Runde {round}, Befehl {command:02x}"),
            );
            assert!(
                !out.is_empty(),
                "Runde {round}: Anfrage bleibt unbeantwortet"
            );
            let d = random_data(&mut rng);
            let variant = variants
                .get((round + i) % variants.len())
                .copied()
                .unwrap_or(Echo::Clean);
            match variant {
                Echo::Clean => {
                    let back = feed(&fc, &mut rust, &mut port, &d, &tcfg, &out, "Echo");
                    assert!(back.is_empty(), "Echo wird beantwortet");
                }
                Echo::Corrupted => {
                    let corrupted: Vec<u8> = out.iter().map(|b| b ^ 0xFF).collect();
                    let back = feed(
                        &fc,
                        &mut rust,
                        &mut port,
                        &d,
                        &tcfg,
                        &corrupted,
                        "Echo gestört",
                    );
                    assert!(back.is_empty(), "gestörtes Echo wird beantwortet");
                }
                Echo::Split => {
                    let half = out.len() / 2;
                    let back = feed(
                        &fc,
                        &mut rust,
                        &mut port,
                        &d,
                        &tcfg,
                        &out[..half],
                        "Echo teil 1",
                    );
                    assert!(back.is_empty());
                    let back = feed(
                        &fc,
                        &mut rust,
                        &mut port,
                        &d,
                        &tcfg,
                        &out[half..],
                        "Echo teil 2",
                    );
                    assert!(back.is_empty(), "Echo in Teilen wird beantwortet");
                }
                Echo::Short => {
                    let short = out.len() - 2;
                    let back = feed(
                        &fc,
                        &mut rust,
                        &mut port,
                        &d,
                        &tcfg,
                        &out[..short],
                        "Echo kurz",
                    );
                    assert!(back.is_empty());
                    // Restliche Echo-Bytes kommen als Füllbytes nach.
                    let back = feed(&fc, &mut rust, &mut port, &d, &tcfg, &[0, 0], "Echo rest");
                    assert!(back.is_empty(), "unvollständiges Echo wird beantwortet");
                }
            }
            // Falsche Prüfsumme und halber Rahmen dazwischen.
            let d = random_data(&mut rng);
            let bad = [4, command | 3, 0x00, 0x00];
            let out = feed(
                &fc,
                &mut rust,
                &mut port,
                &d,
                &tcfg,
                &bad,
                "falsche Prüfsumme",
            );
            assert!(out.is_empty(), "falsche Prüfsumme wird beantwortet");
            let d = random_data(&mut rng);
            let out = feed(
                &fc,
                &mut rust,
                &mut port,
                &d,
                &tcfg,
                &[4, command | 3],
                "halber Rahmen",
            );
            assert!(out.is_empty(), "halber Rahmen wird beantwortet");
        }
    }

    // Langer Rahmen: zusammengesetzter Sensor 0xFD (14 Byte Nutzdaten).
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[0xFD]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 3),
        &d,
        &tcfg,
        "Basisadresse",
    );
    let d = random_data(&mut rng);
    let out = feed(
        &fc,
        &mut rust,
        &mut port,
        &d,
        &tcfg,
        &request(MEASURE, 3),
        "zusammengesetzter Sensor",
    );
    assert_eq!(out.len(), 18, "18 Byte Antwort");
    let d = random_data(&mut rng);
    let back = feed(&fc, &mut rust, &mut port, &d, &tcfg, &out, "langes Echo");
    assert!(back.is_empty(), "langes Echo wird beantwortet");

    // Phase 2: Rauschen ohne belegte Plätze. Kein Adresse liegt im Bereich,
    // die Basis ist gesetzt – dann hat auch ein zufälliger Prüfsummentreffer
    // in C (C-Fund) keine sichtbare Wirkung.
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let mut rust = Ibus::new();
    let mut port = Pipe::default();
    let d = random_data(&mut rng);
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 1),
        &d,
        &tcfg,
        "Basisadresse",
    );
    for round in 0..40 {
        let d = random_data(&mut rng);
        let len = 1 + (rng.next_u32() % 5) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| (rng.next_u32() & 0xFF) as u8).collect();
        let out = feed(
            &fc,
            &mut rust,
            &mut port,
            &d,
            &tcfg,
            &bytes,
            &format!("Rauschen {round}"),
        );
        assert!(
            out.is_empty(),
            "Rauschen {round} wird beantwortet: {out:02x?}"
        );
        if round % 7 == 3 {
            // Halbe Rahmen und falsche Prüfsummen dazwischen.
            for bytes in [
                &[4u8][..],
                &[4, 0x81][..],
                &[4, 0x91, 0x00][..],
                &[4, 0xA1, 0x12, 0x34][..],
                &request(DISCOVER, 1)[..],
                &[0xAA, 0x55, 0x00, 0xFF, 0x7E][..],
            ] {
                let d = random_data(&mut rng);
                let out = feed(&fc, &mut rust, &mut port, &d, &tcfg, bytes, "Rahmenreste");
                assert!(out.is_empty(), "Rahmenrest wird beantwortet: {out:02x?}");
            }
        }
    }
}

/// C-FIX(F-137): Ohne Echo beantwortet der Port jede Anfrage; C überliest die nächste.
#[test]
fn without_echo_answers_every_request() {
    let (fc, cfg) = boot_telemetry(6, with_sensors(&[0x03]));
    let tcfg = *cfg.get::<TelemetryConfig>();
    let d = random_data(&mut Rng::new(2));
    let mut rust = Ibus::without_echo();
    let mut port = Pipe::default();
    compare(
        &fc,
        &mut rust,
        &mut port,
        &request(DISCOVER, 3),
        &d,
        &tcfg,
        "Basisadresse",
    );
    let mut answers = [0; 2];
    for _ in 0..6 {
        let req = request(DISCOVER, 3);
        fc.serial_rx(PORT, &req);
        fc.call("handleIbusTelemetry");
        answers[0] += usize::from(!fc.serial_tx(PORT).is_empty());
        port.rx.extend(req);
        rust.process(&d, &tcfg, &mut port);
        answers[1] += usize::from(!std::mem::take(&mut port.tx).is_empty());
    }
    assert_eq!(answers, [3, 6]);
}
