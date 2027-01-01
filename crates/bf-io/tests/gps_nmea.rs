// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::gps::nmea::{coord_to_degrees, Nmea};
use bf_io::gps::{DateTime, GpsState, Satellite};
use bf_oracle::Rng;
use common::{boot_gps, gps_byte, gps_state, nmea_sentence};

/// Zufälliges Feld: leer, kurz oder 1 bis 15 Zeichen, mit oder ohne Dezimalpunkt
/// (höchstens an Stelle 12, F-066), negativ, `S`/`W`, Buchstaben statt Ziffern.
fn random_field(rng: &mut Rng) -> Vec<u8> {
    let len = match rng.next_u32() % 8 {
        0 => 0,
        1 => 1 + rng.next_u32() % 3,
        _ => 1 + rng.next_u32() % 15,
    } as usize;
    let mut field = Vec::with_capacity(len + 1);
    if len > 0 && rng.next_u32().is_multiple_of(8) {
        field.push(b'-');
    }
    while field.len() < len {
        let mut c = match rng.next_u32() % 16 {
            0..=9 => b'0' + (rng.next_u32() % 10) as u8,
            10 => b'.',
            11 => b'S',
            12 => b'W',
            13 => b'N',
            14 => b'E',
            _ => b'A' + (rng.next_u32() % 26) as u8,
        };
        if c == b'.' && field.len() > 12 {
            // F-066: Dezimalpunkt in C-Vergleichen höchstens an Stelle 12
            c = b'0' + (rng.next_u32() % 10) as u8;
        }
        field.push(c);
    }
    field
}

/// Zufälliger Satz: GGA, RMC, GSV (Meldung 1 bis 4), GSA oder unbekannter; Kennung GP, GN, GL.
/// Manchmal falsche oder kleingeschriebene Prüfsumme, abgebrochen, `$` mitten im Satz,
/// Zeilenende nur `\n`.
fn random_sentence(rng: &mut Rng) -> Vec<u8> {
    let talker: &[u8] = match rng.next_u32() % 3 {
        0 => b"GP",
        1 => b"GN",
        _ => b"GL",
    };
    let mut body = Vec::new();
    body.extend_from_slice(talker);
    match rng.next_u32() % 5 {
        0 => {
            body.extend_from_slice(b"GGA");
            for _ in 0..2 + rng.next_u32() % 11 {
                body.push(b',');
                body.extend_from_slice(&random_field(rng));
            }
        }
        1 => {
            body.extend_from_slice(b"RMC");
            for _ in 0..2 + rng.next_u32() % 13 {
                body.push(b',');
                body.extend_from_slice(&random_field(rng));
            }
        }
        2 => {
            // GSV: Meldungsnummer 1 bis 4, nie 0 (F-064)
            body.extend_from_slice(b"GSV");
            body.push(b',');
            body.extend_from_slice(&random_field(rng));
            body.push(b',');
            body.push(b'1' + (rng.next_u32() % 4) as u8);
            body.push(b',');
            body.extend_from_slice(&random_field(rng));
            for _ in 0..rng.next_u32() % 5 {
                for _ in 0..4 {
                    body.push(b',');
                    body.extend_from_slice(&random_field(rng));
                }
            }
        }
        3 => {
            body.extend_from_slice(b"GSA");
            for _ in 0..2 + rng.next_u32() % 17 {
                body.push(b',');
                body.extend_from_slice(&random_field(rng));
            }
        }
        _ => {
            // unbekannt: keine der vier erkannten Kennungen
            let id: &[u8] = match rng.next_u32() % 4 {
                0 => b"VTG",
                1 => b"GLL",
                2 => b"ZDA",
                _ => b"TXT",
            };
            body.extend_from_slice(id);
            for _ in 0..rng.next_u32() % 6 {
                body.push(b',');
                body.extend_from_slice(&random_field(rng));
            }
        }
    }
    let mut sentence = Vec::new();
    sentence.push(b'$');
    sentence.extend_from_slice(&body);
    let sum = body.iter().fold(0u8, |a, b| a ^ b);
    sentence.push(b'*');
    match rng.next_u32() % 8 {
        0 => sentence.extend_from_slice(format!("{:02X}", sum ^ 0xFF).as_bytes()),
        1 => sentence.extend_from_slice(format!("{:02x}", sum).as_bytes()),
        _ => sentence.extend_from_slice(format!("{:02X}", sum).as_bytes()),
    }
    if rng.next_u32().is_multiple_of(4) {
        sentence.push(b'\n');
    } else {
        sentence.extend_from_slice(b"\r\n");
    }
    if sentence.len() > 1 && rng.next_u32().is_multiple_of(16) {
        let pos = 1 + (rng.next_u32() % (sentence.len() as u32 - 1)) as usize;
        sentence.insert(pos, b'$');
    }
    if rng.next_u32().is_multiple_of(16) {
        let keep = (rng.next_u32() % sentence.len() as u32) as usize;
        sentence.truncate(keep);
    }
    sentence
}

/// 300 Abläufe mit je 200 zufälligen Sätzen; nach jedem Byte der Rückgabewert,
/// nach jedem Satz der ganze `GpsState` gegen C.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut now_ms = 0u32;
    let mut stats = [0u32; 7];
    for run in 0..300 {
        let (fc, _) = boot_gps(0, |_| {});
        // Die C-Uhr gilt als bereits gestellt: Sonst würde der erste gültige RMC-Satz mit
        // Zufallsdaten sie stellen, und C liest dabei mit entartetem Datum ausserhalb seines
        // Kalenders (SIGSEGV, neuer C-Fund, siehe Bericht). Ob die Uhr steht, entscheidet laut Schnittstelle
        // der Aufrufer; Rückgabewert und GpsState berührt der RTC-Zweig nicht.
        fc.write("time.c:started", 1i64);
        let mut rust = Nmea::new();
        let mut gps = GpsState::new();
        for sentence in 0..200 {
            // Sprünge von 0 bis 3000 ms, damit NMEA_FIX_MODE_TIMEOUT_MS greift
            now_ms = now_ms.wrapping_add(rng.next_u32() % 3001);
            fc.set_time(u64::from(now_ms) * 1000);
            let bytes = random_sentence(&mut rng);
            for &b in &bytes {
                let expected = gps_byte(&fc, b);
                let got = rust.push(b, now_ms, &mut gps);
                stats[6] += u32::from(got);
                assert_eq!(
                    got,
                    expected,
                    "Rückgabewert bei Byte {b:#04x} in Satz {sentence} (Lauf {run}): {:?}",
                    String::from_utf8_lossy(&bytes)
                );
            }
            assert_eq!(
                gps,
                gps_state(&fc),
                "Zustand nach Satz {sentence} (Lauf {run}): {:?}",
                String::from_utf8_lossy(&bytes)
            );
            // Abdeckung: Die interessanten Pfade müssen wirklich vorkommen.
            stats[0] += u32::from(gps.fix);
            stats[1] += u32::from(gps.sats.iter().any(|s| *s != Satellite::default()));
            stats[2] += u32::from(gps.data.pdop != 0 || gps.data.hdop != 0 || gps.data.vdop != 0);
            stats[3] += u32::from(gps.nav_interval_ms == 50);
            stats[4] += u32::from(gps.nav_interval_ms == 2500);
            stats[5] += u32::from(rust.take_time().is_some());
        }
    }
    assert!(stats[6] > 0, "nie eine neue Lösung");
    assert!(stats[0] > 0, "nie ein Fix");
    assert!(stats[1] > 0, "nie ein Satellit eingetragen");
    assert!(stats[2] > 0, "nie eine DOP aktualisiert");
    assert!(
        stats[3] > 0 && stats[4] > 0,
        "nicht beide Intervallgrenzen erreicht"
    );
    assert!(stats[5] > 0, "nie eine Uhrzeit geliefert");
}

/// `coord_to_degrees` direkt gegen C: 100000 zufällige Texte, Dezimalpunkt höchstens
/// an Stelle 12 (F-066), manchmal ein Nullbyte mitten drin mit Resten dahinter.
#[test]
fn coord_gegen_c() {
    let (fc, _) = boot_gps(0, |_| {});
    // SAFETY: Signatur aus common/gps_conversion.c.
    let c_coord = unsafe { fc.func::<extern "C" fn(*const u8) -> u32>("GPS_coord_to_degrees") };
    let mut rng = Rng::new(2);
    for _ in 0..100_000 {
        let len = (rng.next_u32() % 21) as usize;
        let mut buf = vec![0u8; len + 1];
        for (i, slot) in buf[..len].iter_mut().enumerate() {
            let mut c = match rng.next_u32() % 8 {
                0..=5 => b'0' + (rng.next_u32() % 10) as u8,
                6 => b'.',
                _ => b'A' + (rng.next_u32() % 26) as u8,
            };
            if c == b'.' && i > 12 {
                c = b'0' + (rng.next_u32() % 10) as u8;
            }
            *slot = c;
        }
        if len > 2 && rng.next_u32().is_multiple_of(4) {
            let at = 1 + (rng.next_u32() % (len as u32 - 1)) as usize;
            buf[at] = 0;
        }
        let expected = c_coord(buf.as_ptr());
        assert_eq!(
            coord_to_degrees(&buf),
            expected,
            "Text {:?}",
            String::from_utf8_lossy(&buf)
        );
    }
}

/// C: `dateTime_t` (src/main/common/time.h:68)
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CDateTime {
    year: u16,
    month: u8,
    day: u8,
    hours: u8,
    minutes: u8,
    seconds: u8,
    millis: u16,
}

/// Wohlgeformte Zeit `hhmmss.cc` und Datum `ddmmyy` (Jahre 2000 bis 2037, damit C's
/// 32-Bit-Unixzeit nicht überläuft) mit dem Zahlenwert, den `grab_fields` aus der Zeit macht.
fn random_datetime(rng: &mut Rng) -> (String, String, u32) {
    let yy = rng.next_u32() % 38;
    let month = 1 + rng.next_u32() % 12;
    let days = [
        31,
        if yy.is_multiple_of(4) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let day = 1 + rng.next_u32() % days[(month - 1) as usize];
    let hh = rng.next_u32() % 24;
    let mi = rng.next_u32() % 60;
    let ss = rng.next_u32() % 60;
    let mut cc = rng.next_u32() % 100;
    let mut time = (hh * 10_000 + mi * 100 + ss) * 100 + cc;
    // C-F-067: `time & 100` == 100 ergäbe 1000 ms und rollte in C über die Sekunden;
    // dieser Fall bleibt dem eigenen F-067-Test vorbehalten.
    while time & 100 == 100 {
        cc = (cc + 1) % 100;
        time = (hh * 10_000 + mi * 100 + ss) * 100 + cc;
    }
    (
        format!("{hh:02}{mi:02}{ss:02}.{cc:02}"),
        format!("{day:02}{month:02}{yy:02}"),
        time,
    )
}

/// Uhrzeit aus gültigen RMC-Sätzen gegen die C-Uhr (`rtcGetDateTime`); die Hundertstel
/// unterscheiden sich genau um den Fix F-067.
#[test]
fn time_gegen_c() {
    let (fc, _) = boot_gps(0, |_| {});
    // SAFETY: Signatur aus common/time.h.
    let rtc_get = unsafe { fc.func::<extern "C" fn(*mut CDateTime) -> bool>("rtcGetDateTime") };
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    let mut rng = Rng::new(3);
    let mut now_ms = 0u32;
    for _ in 0..2000 {
        now_ms = now_ms.wrapping_add(rng.next_u32() % 3001);
        fc.set_time(u64::from(now_ms) * 1000);
        // Vor jedem Satz gilt die Uhr als ungestellt (das weiss der Aufrufer).
        fc.write("time.c:started", 0i64);
        let (time_text, date_text, time) = random_datetime(&mut rng);
        let body =
            format!("GPRMC,{time_text},A,4703.12345,N,00718.54321,E,19.4,84.4,{date_text},,,A");
        for &b in nmea_sentence(&body).as_bytes() {
            let expected = gps_byte(&fc, b);
            let got = rust.push(b, now_ms, &mut gps);
            assert_eq!(got, expected, "Rückgabewert zum Satz {body}");
        }
        let mut dt = CDateTime::default();
        assert!(rtc_get(&mut dt), "C hat die Uhr nicht gestellt: {body}");
        let Some(t) = rust.take_time() else {
            panic!("Rust lieferte keine Zeit zum Satz {body}");
        };
        assert_eq!(
            (t.year, t.month, t.day, t.hour, t.min, t.sec),
            (dt.year, dt.month, dt.day, dt.hours, dt.minutes, dt.seconds),
            "Uhrzeit zum Satz {body}"
        );
        // F-067: Rust rechnet `time % 100`, C `time & 100`.
        assert_eq!(t.millis, ((time % 100) * 10) as u16, "Rust zu {body}");
        assert_eq!(dt.millis, ((time & 100) * 10) as u16, "C zu {body}");
        assert_eq!(rust.take_time(), None, "danach None zu {body}");
        assert_eq!(gps, gps_state(&fc), "Zustand zum Satz {body}");
    }
}

/// F-064: GSV mit Meldungsnummer 0 ergibt Satellitennummer 0; C schreibt dort vor
/// `GPS_svinfo`, Rust übergeht die Nummer 0.
#[test]
fn f064_meldung_null() {
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    let body = "GPGSV,1,0,04,01,40,083,41,02,35,201,42,03,25,119,43,04,20,230,44";
    for &b in nmea_sentence(body).as_bytes() {
        rust.push(b, 0, &mut gps);
    }
    assert_eq!(gps.sat_count, 4, "die Gesamtzahl wird gelesen");
    assert!(
        gps.sats.iter().all(|s| *s == Satellite::default()),
        "Nummer 0 muss übergangen werden: {:?}",
        &gps.sats[..4]
    );
}

/// F-066: Dezimalpunkt an Stelle 13 mit `mult` 2 (GSA-DOP) und an Stelle 14 mit `mult` 1
/// (GGA-Höhe): C schreibt `src[i + mult] = 0` hinter den 16-Byte-Puffer, Rust nur innerhalb.
#[test]
fn f066_punkt_hinter_dem_puffer() {
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    // pDOP-Feld "1234567890123.4": Punkt an Stelle 13, Schreiben wäre auf Index 16
    let body = "GPGSA,A,3,01,02,03,04,05,06,07,08,09,10,11,12,1234567890123.4,0.80,1.20";
    for &b in nmea_sentence(body).as_bytes() {
        rust.push(b, 0, &mut gps);
    }
    assert_eq!(
        (gps.data.pdop, gps.data.hdop, gps.data.vdop),
        (12_274, 80, 120),
        "pDOP mit Punkt an Stelle 13"
    );
    // Höhenfeld "12345678901234.": Punkt an Stelle 14, Schreiben wäre auf Index 16,
    // danach gilt die Puffergrenze als Textende und `grab_fields` bricht mit 0 ab
    let body = "GPGGA,120001.20,4703.12345,N,00718.54321,E,1,12,0.8,12345678901234.,M,46.9,M,,";
    for &b in nmea_sentence(body).as_bytes() {
        rust.push(b, 1000, &mut gps);
    }
    assert_eq!(gps.data.alt_cm, 0, "Höhe mit Punkt an Stelle 14");
    assert!(
        gps.fix,
        "die Lösung wird trotz des abrupten Feldes geschrieben"
    );
}

/// F-067: Hundertstel der Uhrzeit sind `time % 100`, in C steht `time & 100`.
#[test]
fn f067_hundertstel() {
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    let body = "GPRMC,120001.20,A,4703.12345,N,00718.54321,E,19.4,84.4,301226,,,A";
    for &b in nmea_sentence(body).as_bytes() {
        rust.push(b, 0, &mut gps);
    }
    // time = 12000120: Rust (12000120 % 100) * 10 = 200, C wäre (12000120 & 100) * 10 = 960
    assert_eq!(
        rust.take_time(),
        Some(DateTime {
            year: 2026,
            month: 12,
            day: 30,
            hour: 12,
            min: 0,
            sec: 1,
            millis: 200,
        })
    );
    assert_eq!(rust.take_time(), None, "danach None");
}

/// Beliebige Bytes: kein Panic, keine Zugriffe ausserhalb der Puffer.
#[test]
fn beliebige_bytes() {
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    let mut rng = Rng::new(4);
    for i in 0..100_000 {
        let _ = rust.push(rng.next_u32() as u8, i, &mut gps);
        let _ = rust.take_time();
    }
    for _ in 0..10_000 {
        let mut buf = [0u8; 16];
        rng.bytes(&mut buf);
        let _ = coord_to_degrees(&buf);
    }
}

/// Geschwindigkeit aus RMC gegen C: `* 5144L / 1000L` (gps.c:1911) rechnet im
/// PC-Oracle in 64 Bit (`long` ist dort 64 Bit, wie in `scale_range`), auf dem
/// ARM in 32 Bit. Feld "900000.0" ergibt in 64 Bit 27584, in 32 Bit 3991;
/// "83494.7" ergibt 35127 bzw. 0. Der Vergleich legt fest, welche Seite das
/// Oracle hat; `matches_c` trifft grosse Felder nur zufällig.
#[test]
fn speed_gegen_c() {
    let (fc, _) = boot_gps(0, |_| {});
    fc.write("time.c:started", 1i64);
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    for (speed, knots) in [("900000.0", 9_000_000i64), ("83494.7", 834_947i64)] {
        let body = format!("GPRMC,120001.20,A,4703.12345,N,00718.54321,E,{speed},84.4,301226,,,A");
        for &b in nmea_sentence(&body).as_bytes() {
            let expected = gps_byte(&fc, b);
            let got = rust.push(b, 0, &mut gps);
            assert_eq!(got, expected, "Rückgabewert zum Satz {body}");
        }
        assert_eq!(gps, gps_state(&fc), "Zustand zum Satz {body}");
        // Rust rechnet in 64 Bit; der Vergleich mit C oben prüft, dass C es auch tut.
        assert_eq!(
            gps.data.ground_speed,
            (knots.wrapping_mul(5144) / 1000) as u16,
            "64-Bit-Rechnung zu {body}"
        );
    }
}

/// Prüfsummenbytes ab 0x80 gegen C: Das Oracle übersetzt mit `-funsigned-char`
/// (wie der ARM), darum gilt `string[0] >= 'A'` (gps.c:2103) auch für hohe
/// Bytes. Die zwei Bytes nach dem '*' sind so gewählt, dass die Prüfsumme zur
/// Parity passt; bei abweichender Vorzeichenbehandlung würde C den Satz
/// verwerfen und der Rückgabewert am Zeilenende abweichen.
#[test]
fn checksum_high_bytes_gegen_c() {
    let (fc, _) = boot_gps(0, |_| {});
    fc.write("time.c:started", 1i64);
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    let body = b"GPGGA,120001.20,4703.12345,N,00718.54321,E,1,12,0.8,46.9,M,,";
    let parity = body.iter().fold(0u8, |a, b| a ^ b);
    // Nibble wie in C (gps.c:2103), `char` ohne Vorzeichen
    let nibble = |c: u8| -> i32 {
        if c >= b'A' {
            i32::from(c) - i32::from(b'A') + 10
        } else {
            i32::from(c) - i32::from(b'0')
        }
    };
    let mut pair = None;
    's: for s0 in 0x80u8..=0xFF {
        for s1 in 0x80u8..=0xFF {
            if (16 * nibble(s0) + nibble(s1)) as u8 == parity {
                pair = Some((s0, s1));
                break 's;
            }
        }
    }
    let Some((s0, s1)) = pair else {
        panic!("kein Prüfsummenpaar zu Parity {parity:#04x} gefunden");
    };
    let mut sentence = vec![b'$'];
    sentence.extend_from_slice(body);
    sentence.push(b'*');
    sentence.push(s0);
    sentence.push(s1);
    sentence.extend_from_slice(b"\r\n");
    for &b in &sentence {
        let expected = gps_byte(&fc, b);
        let got = rust.push(b, 0, &mut gps);
        assert_eq!(got, expected, "Rückgabewert bei Byte {b:#04x}");
    }
    assert_eq!(gps, gps_state(&fc), "Zustand nach dem Satz");
    assert!(
        gps.fix,
        "die Prüfsumme muss gegriffen haben (GGA mit Güte 1)"
    );
}

/// GSV-Meldungsnummern ausserhalb 1 bis 4 gegen C: Die Satellitennummer
/// (gps.c:1940) rechnet auf beiden Seiten modulo 256. Nummer 64, 128 und 192
/// mit Paketplatz 4 ergäbe Satellitennummer 0, worüber C vor `GPS_svinfo`
/// schreibt (F-064); diese Kombinationen bleiben darum aus. `matches_c`
/// verwendet nur Meldungsnummern 1 bis 4.
#[test]
fn gsv_meldungsnummer_gegen_c() {
    let (fc, _) = boot_gps(0, |_| {});
    fc.write("time.c:started", 1i64);
    let mut rust = Nmea::new();
    let mut gps = GpsState::new();
    for msg in ["5", "63", "65", "255"] {
        let body = format!("GPGSV,1,{msg},04,01,40,083,41,02,35,201,42,03,25,119,43,04,20,230,44");
        for &b in nmea_sentence(&body).as_bytes() {
            let expected = gps_byte(&fc, b);
            let got = rust.push(b, 0, &mut gps);
            assert_eq!(got, expected, "Rückgabewert zum Satz {body}");
        }
        assert_eq!(gps, gps_state(&fc), "Zustand zum Satz {body}");
    }
    // Meldungsnummer 65 ergibt modulo 256 die Satelliten 1 bis 4 und muss sie eintragen.
    assert_eq!(gps.sat_count, 4);
    assert_eq!(gps.sats[0].chn, 1);
    assert_eq!(gps.sats[0].svid, 1);
    assert_eq!(gps.sats[0].cno, 41);
    assert_eq!(gps.sats[3].chn, 4);
    assert_eq!(gps.sats[3].cno, 44);
}
