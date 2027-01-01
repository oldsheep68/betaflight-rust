// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::GpsConfig;
use bf_io::gps::ubx::{Ubx, UbxEvent};
use bf_io::gps::{DateTime, GpsState, Satellite, SATS_MAX};
use bf_oracle::Rng;
use common::{boot_gps, gps_byte, gps_link, gps_state, ubx_message, PORT};

const CLASS_NAV: u8 = 0x01;
const CLASS_ACK: u8 = 0x05;
const CLASS_CFG: u8 = 0x06;
const CLASS_MON: u8 = 0x0A;
const MSG_NAV_PVT: u8 = 0x07;

/// C: `ubloxVersionMap` und `ubloxParseVersion` (src/main/io/gps.c:501, 1712):
/// die Hardware-Kennung wird auf den Index in der Tabelle abgebildet.
fn platform_version(hw: u32) -> u8 {
    match hw {
        0x0004_0005 => 1, // M5
        0x0004_0007 => 2, // M6
        0x0007_0000 => 3, // M7
        0x0008_0000 => 4, // M8
        0x0019_0000 => 5, // M9
        0x000A_0000 => 6, // M10
        _ => 0,           // UBX_VERSION_UNDEF
    }
}

fn random_lat(rng: &mut Rng) -> i32 {
    (i64::from(rng.next_u32() % 1_800_000_001) - 900_000_000) as i32
}

fn random_lon(rng: &mut Rng) -> i32 {
    (i64::from(rng.next_u32() % 3_600_000_001) - 1_800_000_000) as i32
}

/// Höhe in mm, ±10 km
fn random_alt_mm(rng: &mut Rng) -> i32 {
    (rng.next_u32() % 20_000_001) as i32 - 10_000_000
}

/// Geschwindigkeit in mm/s, bis 600 m/s in beide Richtungen
fn random_vel(rng: &mut Rng) -> i32 {
    (rng.next_u32() % 1_200_001) as i32 - 600_000
}

/// NAV-PVT (92 Bytes): Datum 1980 bis 2099 mit Monat 1..12, damit C in
/// `gpsDateTimeDaysInMonth` nichts ausserhalb liest (siehe gps_time.rs);
/// Geschwindigkeiten bis 600 m/s, Nanosekunden auch negativ oder über 1 s.
fn random_pvt(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 92];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    let year = 1980 + (rng.next_u32() % 120) as u16;
    p[4..6].copy_from_slice(&year.to_le_bytes());
    p[6] = 1 + (rng.next_u32() % 12) as u8;
    p[7] = 1 + (rng.next_u32() % 28) as u8;
    p[8] = (rng.next_u32() % 24) as u8;
    p[9] = (rng.next_u32() % 60) as u8;
    p[10] = (rng.next_u32() % 60) as u8;
    p[11] = (rng.next_u32() % 4) as u8; // valid: Datum und Zeit gültig oder nicht
    p[12..16].copy_from_slice(&rng.next_u32().to_le_bytes()); // tAcc
    p[16..20].copy_from_slice(&(rng.next_u32() as i32).to_le_bytes()); // nano
    p[20] = (rng.next_u32() % 6) as u8; // fixType
    p[21] = (rng.next_u32() % 2) as u8; // flags: Fix gültig
    p[22] = rng.next_u32() as u8;
    p[23] = (rng.next_u32() % 33) as u8; // numSV
    p[24..28].copy_from_slice(&random_lon(rng).to_le_bytes());
    p[28..32].copy_from_slice(&random_lat(rng).to_le_bytes());
    p[32..36].copy_from_slice(&random_alt_mm(rng).to_le_bytes()); // height
    p[36..40].copy_from_slice(&random_alt_mm(rng).to_le_bytes()); // hMSL
    p[40..44].copy_from_slice(&rng.next_u32().to_le_bytes()); // hAcc
    p[44..48].copy_from_slice(&rng.next_u32().to_le_bytes()); // vAcc
    p[48..52].copy_from_slice(&random_vel(rng).to_le_bytes()); // velN
    p[52..56].copy_from_slice(&random_vel(rng).to_le_bytes()); // velE
    p[56..60].copy_from_slice(&random_vel(rng).to_le_bytes()); // velD
    p[60..64].copy_from_slice(&(rng.next_u32() % 600_001).to_le_bytes()); // gSpeed
    p[64..68].copy_from_slice(&(rng.next_u32() % 36_000_001).to_le_bytes()); // headMot
    p[68..72].copy_from_slice(&rng.next_u32().to_le_bytes()); // sAcc
    p[72..76].copy_from_slice(&rng.next_u32().to_le_bytes()); // headAcc
    p[76..78].copy_from_slice(&(rng.next_u32() as u16).to_le_bytes()); // pDOP
    p[78] = rng.next_u32() as u8; // flags3
    ubx_message(CLASS_NAV, MSG_NAV_PVT, &p)
}

/// NAV-POSLLH (28 Bytes)
fn random_posllh(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 28];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4..8].copy_from_slice(&random_lon(rng).to_le_bytes());
    p[8..12].copy_from_slice(&random_lat(rng).to_le_bytes());
    p[12..16].copy_from_slice(&random_alt_mm(rng).to_le_bytes());
    p[16..20].copy_from_slice(&random_alt_mm(rng).to_le_bytes());
    p[20..24].copy_from_slice(&rng.next_u32().to_le_bytes());
    p[24..28].copy_from_slice(&rng.next_u32().to_le_bytes());
    ubx_message(CLASS_NAV, 0x02, &p)
}

/// NAV-STATUS (16 Bytes)
fn random_status(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 16];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4] = (rng.next_u32() % 6) as u8; // fixType
    p[5] = rng.next_u32() as u8; // fixStatus
    p[6] = rng.next_u32() as u8;
    p[7] = rng.next_u32() as u8;
    p[8..12].copy_from_slice(&rng.next_u32().to_le_bytes());
    p[12..16].copy_from_slice(&rng.next_u32().to_le_bytes());
    ubx_message(CLASS_NAV, 0x03, &p)
}

/// NAV-DOP (18 Bytes)
fn random_dop(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 18];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    for i in 0..7 {
        p[4 + 2 * i..6 + 2 * i].copy_from_slice(&(rng.next_u32() as u16).to_le_bytes());
    }
    ubx_message(CLASS_NAV, 0x04, &p)
}

/// NAV-SOL (52 Bytes): meist Woche und Tageszeit zu einem Datum 1980 bis 2099,
/// manchmal völlig zufällig (`from_week` muss auch das wie C beantworten).
fn random_sol(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 52];
    let (week, time_ms) = if rng.next_u32().is_multiple_of(4) {
        (rng.next_u32() as i16, rng.next_u32())
    } else {
        ((rng.next_u32() % 6300) as i16, tow)
    };
    p[0..4].copy_from_slice(&time_ms.to_le_bytes());
    p[4..8].copy_from_slice(&(rng.next_u32() as i32).to_le_bytes()); // time_nsec
    p[8..10].copy_from_slice(&week.to_le_bytes());
    p[10] = (rng.next_u32() % 6) as u8; // fixType
    p[11] = rng.next_u32() as u8; // fixStatus
    for i in 0..9 {
        p[12 + 4 * i..16 + 4 * i].copy_from_slice(&rng.next_u32().to_le_bytes());
    }
    p[44..46].copy_from_slice(&(rng.next_u32() as u16).to_le_bytes()); // position_DOP
    p[46] = rng.next_u32() as u8;
    p[47] = (rng.next_u32() % 33) as u8; // satellites
    p[48..52].copy_from_slice(&rng.next_u32().to_le_bytes());
    ubx_message(CLASS_NAV, 0x06, &p)
}

/// NAV-VELNED (36 Bytes): meist sinnvolle Werte bis 600 m/s, manchmal volle
/// 32 Bit, damit das Kürzen auf 16 Bit wie in C greift.
fn random_velned(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let mut p = [0u8; 36];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    let wide = rng.next_u32().is_multiple_of(4);
    let vel = |rng: &mut Rng| {
        if wide {
            rng.next_u32() as i32
        } else {
            (rng.next_u32() % 120_001) as i32 - 60_000 // cm/s, bis 600 m/s
        }
    };
    p[4..8].copy_from_slice(&vel(rng).to_le_bytes());
    p[8..12].copy_from_slice(&vel(rng).to_le_bytes());
    p[12..16].copy_from_slice(&vel(rng).to_le_bytes());
    let speed = |rng: &mut Rng| {
        if wide {
            rng.next_u32()
        } else {
            rng.next_u32() % 60_001 // cm/s
        }
    };
    p[16..20].copy_from_slice(&speed(rng).to_le_bytes());
    p[20..24].copy_from_slice(&speed(rng).to_le_bytes());
    let heading = if wide {
        rng.next_u32() as i32
    } else {
        (rng.next_u32() % 36_000_001) as i32
    };
    p[24..28].copy_from_slice(&heading.to_le_bytes());
    p[28..32].copy_from_slice(&rng.next_u32().to_le_bytes());
    p[32..36].copy_from_slice(&rng.next_u32().to_le_bytes());
    ubx_message(CLASS_NAV, 0x12, &p)
}

/// NAV-SVINFO: 0 bis 40 Kanäle; über 32 Kanäle passen nicht mehr in den
/// Empfangspuffer, der Rest wird nur noch geprüft (wie in C).
fn random_svinfo(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let num_ch = (rng.next_u32() % 41) as usize;
    let mut p = vec![0u8; 8 + 12 * num_ch];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4] = num_ch as u8;
    p[5] = rng.next_u32() as u8;
    p[6..8].copy_from_slice(&(rng.next_u32() as u16).to_le_bytes());
    for i in 0..num_ch {
        let base = 8 + 12 * i;
        p[base] = rng.next_u32() as u8;
        p[base + 1] = rng.next_u32() as u8;
        p[base + 2] = rng.next_u32() as u8;
        p[base + 3] = rng.next_u32() as u8;
        p[base + 4] = rng.next_u32() as u8;
        p[base + 5] = rng.next_u32() as u8;
        p[base + 6..base + 8].copy_from_slice(&(rng.next_u32() as i16).to_le_bytes());
        p[base + 8..base + 12].copy_from_slice(&(rng.next_u32() as i32).to_le_bytes());
    }
    ubx_message(CLASS_NAV, 0x30, &p)
}

/// NAV-SAT: 0 bis 64 Satelliten, bis zu 776 Bytes Nutzdaten (die Plausibilitätsgrenze)
fn random_sat(rng: &mut Rng, tow: u32) -> Vec<u8> {
    let num_svs = (rng.next_u32() % 65) as usize;
    let mut p = vec![0u8; 8 + 12 * num_svs];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4] = rng.next_u32() as u8;
    p[5] = num_svs as u8;
    p[6] = rng.next_u32() as u8;
    p[7] = rng.next_u32() as u8;
    for i in 0..num_svs {
        let base = 8 + 12 * i;
        p[base] = rng.next_u32() as u8;
        p[base + 1] = rng.next_u32() as u8;
        p[base + 2] = rng.next_u32() as u8;
        p[base + 3] = rng.next_u32() as u8;
        p[base + 4..base + 6].copy_from_slice(&(rng.next_u32() as i16).to_le_bytes());
        p[base + 6..base + 8].copy_from_slice(&(rng.next_u32() as i16).to_le_bytes());
        p[base + 8..base + 12].copy_from_slice(&rng.next_u32().to_le_bytes());
    }
    ubx_message(CLASS_NAV, 0x35, &p)
}

/// MON-VER: `swVersion` aus druckbaren Zeichen, `hwVersion` ab Byte 30 als
/// Hexzahl (bekannte Kennung oder zufällig, 0 bis 10 Stellen), danach ein
/// Nullbyte, damit `strtoul` in C nicht über den Puffer hinaus liest.
fn random_mon_ver(rng: &mut Rng) -> Vec<u8> {
    let len = 41 + (rng.next_u32() % 64) as usize;
    let mut p = vec![0u8; len];
    for b in &mut p[..30] {
        *b = 0x20 + (rng.next_u32() % 95) as u8;
    }
    let known: [&[u8]; 8] = [
        b"00040005",
        b"00040007",
        b"00070000",
        b"00080000",
        b"00190000",
        b"000A0000",
        b"DEADBEEF",
        b"12345678",
    ];
    let mut buf = [0u8; 10];
    let hw: &[u8] = if rng.next_u32().is_multiple_of(4) {
        let n = (rng.next_u32() % 11) as usize;
        for b in &mut buf[..n] {
            *b = match rng.next_u32() % 16 {
                v @ 0..=9 => b'0' + v as u8,
                v => b'a' + (v - 10) as u8,
            };
        }
        &buf[..n]
    } else {
        known[(rng.next_u32() % known.len() as u32) as usize]
    };
    p[30..30 + hw.len()].copy_from_slice(hw);
    p[40] = 0;
    for b in &mut p[41..] {
        *b = rng.next_u32() as u8;
    }
    ubx_message(CLASS_MON, 0x04, &p)
}

/// ACK-ACK oder ACK-NACK (2 Bytes Nutzdaten)
fn random_ack(rng: &mut Rng) -> (u8, u8, Vec<u8>) {
    let id = if rng.next_u32().is_multiple_of(2) {
        0x01
    } else {
        0x00
    };
    let p = [rng.next_u32() as u8, rng.next_u32() as u8];
    (CLASS_ACK, id, ubx_message(CLASS_ACK, id, &p))
}

/// Unbekannte Meldung: Klasse und Kennung passen zu keinem Fall in
/// `UBLOX_parse_gps`. CFG-GNSS bleibt den eigenen Tests vorbehalten (F-065).
fn random_unknown(rng: &mut Rng) -> (u8, u8, Vec<u8>) {
    let (class, id) = match rng.next_u32() % 6 {
        0 => (0x02, rng.next_u32() as u8),
        1 => (CLASS_NAV, 0x80 + (rng.next_u32() % 0x70) as u8),
        2 => (CLASS_MON, 0x80 + (rng.next_u32() % 0x70) as u8),
        3 => (CLASS_ACK, 0x80 + (rng.next_u32() % 0x70) as u8),
        4 => (CLASS_CFG, rng.next_u32() as u8 | 0x80),
        _ => (0xFF, rng.next_u32() as u8),
    };
    let len = (rng.next_u32() % 33) as usize;
    let mut p = vec![0u8; len];
    rng.bytes(&mut p);
    (class, id, ubx_message(class, id, &p))
}

/// Eine zufällige Meldung aus dem Spektrum des Empfängers
fn random_message(rng: &mut Rng, tow: u32) -> (u8, u8, Vec<u8>) {
    match rng.next_u32() % 11 {
        0 => (CLASS_NAV, MSG_NAV_PVT, random_pvt(rng, tow)),
        1 => (CLASS_NAV, 0x02, random_posllh(rng, tow)),
        2 => (CLASS_NAV, 0x03, random_status(rng, tow)),
        3 => (CLASS_NAV, 0x04, random_dop(rng, tow)),
        4 => (CLASS_NAV, 0x06, random_sol(rng, tow)),
        5 => (CLASS_NAV, 0x12, random_velned(rng, tow)),
        6 => (CLASS_NAV, 0x30, random_svinfo(rng, tow)),
        7 => (CLASS_NAV, 0x35, random_sat(rng, tow)),
        8 => (CLASS_MON, 0x04, random_mon_ver(rng)),
        9 => random_ack(rng),
        _ => random_unknown(rng),
    }
}

/// Beschädigt eine Meldung: gekürzt, falsche Prüfsumme A oder B, Länge 0,
/// Länge über der Plausibilitätsgrenze oder `0xB5` an einer zufälligen Stelle.
fn corrupt(rng: &mut Rng, pvt: bool, mut msg: Vec<u8>) -> Vec<u8> {
    match rng.next_u32() % 16 {
        0..=8 => {}
        9 => {
            // Gekürzt. NAV-PVT behält mindestens Vorspann und 20 Nutzdatenbytes,
            // damit Datum und Nanosekunden nicht aus Resten der Vormeldung
            // stehen: C liesse sonst in `gpsDateTimeDaysInMonth` ausserhalb
            // (siehe gps_time.rs), Rust antwortet dort mit 31 Tagen.
            let min_keep = if pvt { 26 } else { 1 };
            let keep = min_keep + rng.next_u32() as usize % (msg.len() - min_keep + 1);
            msg.truncate(keep.min(msg.len()));
        }
        10 => {
            let n = msg.len();
            msg[n - 2] ^= 0xA5; // falsche Prüfsumme A
        }
        11 => {
            let n = msg.len();
            msg[n - 1] ^= 0xA5; // falsche Prüfsumme B
        }
        12 => {
            if pvt {
                // Länge 0 liesse C die Meldung mit den Resten der Vormeldung
                // lesen, dann stünden die Kalenderfelder auf ungeprüften Bytes.
                let n = msg.len();
                msg[n - 2] ^= 0xA5;
            } else {
                msg[4] = 0;
                msg[5] = 0; // Länge 0
            }
        }
        13 => {
            msg[4] = 0x00;
            msg[5] = 0x04; // Länge 1024, über der Plausibilitätsgrenze
        }
        _ => {
            let pos = rng.next_u32() as usize % (msg.len() + 1);
            msg.insert(pos, 0xB5);
        }
    }
    msg
}

/// 300 Abläufe mit je 200 zufälligen Meldungen; nach jedem Byte der Rückgabewert,
/// nach jeder Meldung der ganze `GpsState` gegen C.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut stats = [0u32; 9];
    for run in 0..300 {
        let (fc, _) = boot_gps(1, |_| {});
        // Die C-Uhr gilt als bereits gestellt: Sonst würde die erste Meldung mit
        // gültigem Datum sie stellen, und bei Resten der Vormeldung in den
        // Kalenderfeldern liesse C dabei ausserhalb seines Kalenders (SIGSEGV,
        // siehe gps_nmea.rs). Rückgabewert und GpsState berührt der RTC-Zweig nicht.
        fc.write("time.c:started", 1i64);
        let mut rust = Ubx::new();
        let mut gps = GpsState::new();
        let mut tow = 0u32;
        for message in 0..200 {
            let what = format!("Meldung {message} (Lauf {run})");
            // Wochenzeit: meist kleine Schritte, damit beide Intervallgrenzen
            // erreicht werden, manchmal ein Sprung über die ganze Woche.
            tow = if rng.next_u32().is_multiple_of(8) {
                rng.next_u32() % 604_800_000
            } else {
                tow.wrapping_add(rng.next_u32() % 3001)
            };
            let (class, id, raw) = random_message(&mut rng, tow);
            let bytes = corrupt(&mut rng, (class, id) == (CLASS_NAV, MSG_NAV_PVT), raw);
            // Manchmal Störbytes davor
            let bytes = if rng.next_u32().is_multiple_of(4) {
                let n = 1 + (rng.next_u32() % 6) as usize;
                let mut noisy = vec![0u8; n];
                rng.bytes(&mut noisy);
                noisy.extend_from_slice(&bytes);
                noisy
            } else {
                bytes
            };
            let mut last_event = None;
            for &b in &bytes {
                let expected = gps_byte(&fc, b);
                let event = rust.push(b, &mut gps);
                if event.is_some() {
                    last_event = event;
                }
                assert_eq!(
                    matches!(event, Some(UbxEvent::Solution)),
                    expected,
                    "Rückgabewert bei Byte {b:#04x} in {what}"
                );
                assert_eq!(
                    rust.almost_done(),
                    fc.read::<bool>("gps.c:ubloxParsingAlmostDone"),
                    "almost_done bei Byte {b:#04x} in {what}"
                );
            }
            assert_eq!(gps, gps_state(&fc), "Zustand nach {what}");
            if let Some(UbxEvent::Version(hw)) = last_event {
                assert_eq!(
                    gps_link(&fc).3,
                    platform_version(hw),
                    "platformVersion nach {what}"
                );
                stats[5] += 1;
            }
            if matches!(last_event, Some(UbxEvent::Ack { .. })) {
                stats[6] += 1;
            }
            // Abdeckung: Die interessanten Pfade müssen wirklich vorkommen.
            stats[0] += u32::from(matches!(last_event, Some(UbxEvent::Solution)));
            stats[1] += u32::from(gps.fix);
            stats[2] += u32::from(gps.sats.iter().any(|s| *s != Satellite::default()));
            stats[3] += u32::from(gps.nav_interval_ms == 50);
            stats[4] += u32::from(gps.nav_interval_ms == 2500);
            stats[7] += u32::from(gps.data.date_valid != 0);
            stats[8] += u32::from(gps.sat_count as usize == SATS_MAX);
        }
    }
    assert!(stats[0] > 0, "nie eine neue Lösung");
    assert!(stats[1] > 0, "nie ein Fix");
    assert!(stats[2] > 0, "nie ein Satellit eingetragen");
    assert!(
        stats[3] > 0 && stats[4] > 0,
        "nicht beide Intervallgrenzen erreicht"
    );
    assert!(stats[5] > 0, "nie eine Version gelesen");
    assert!(stats[6] > 0, "nie eine ACK-Meldung");
    assert!(stats[7] > 0, "nie ein gültiges Datum");
    assert!(stats[8] > 0, "nie die volle Satellitenliste");
}

/// MON-VER: `hwVersion` als Hexzahl und die Kennung in C (`platformVersion`,
/// Byte 44 von `gpsData`) zu den bekannten Kennungen und zu unbekannten.
#[test]
fn mon_ver_kennungen() {
    let (fc, _) = boot_gps(1, |_| {});
    fc.write("time.c:started", 1i64);
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    for (text, hw, version) in [
        ("00040005", 0x0004_0005, 1),
        ("00040007", 0x0004_0007, 2),
        ("00070000", 0x0007_0000, 3),
        ("00080000", 0x0008_0000, 4),
        ("00190000", 0x0019_0000, 5),
        ("000A0000", 0x000A_0000, 6),
        ("000a0000", 0x000A_0000, 6), // kleine Hexziffern lesen sich gleich
        ("12345678", 0x1234_5678, 0),
        ("DEADBEEF", 0xDEAD_BEEF, 0),
    ] {
        let mut p = [0u8; 40];
        p[30..30 + text.len()].copy_from_slice(text.as_bytes());
        let message = ubx_message(CLASS_MON, 0x04, &p);
        let mut last_event = None;
        for &b in &message {
            gps_byte(&fc, b);
            let event = rust.push(b, &mut gps);
            if event.is_some() {
                last_event = event;
            }
        }
        assert_eq!(last_event, Some(UbxEvent::Version(hw)), "{text}");
        assert_eq!(gps_link(&fc).3, version, "{text}: platformVersion in C");
    }
}

/// Nutzdaten einer CFG-GNSS-Meldung mit `blocks` Blöcken; Block 0 ist SBAS,
/// Block 1 Galileo, die übrigen zufällig.
fn cfg_gnss_payload(rng: &mut Rng, blocks: usize) -> Vec<u8> {
    let mut p = vec![0u8; 4 + 8 * blocks];
    p[1] = 32; // numTrkChHw
    p[2] = 16; // numTrkChUse
    p[3] = blocks as u8;
    for i in 0..blocks {
        let base = 4 + 8 * i;
        p[base] = match i {
            0 => 0x01, // SBAS
            1 => 0x02, // Galileo
            _ => rng.next_u32() as u8,
        };
        p[base + 1] = rng.next_u32() as u8;
        p[base + 2] = rng.next_u32() as u8;
        p[base + 3] = rng.next_u32() as u8;
        p[base + 4..base + 8].copy_from_slice(&rng.next_u32().to_le_bytes());
    }
    p
}

/// `gnss_reply` gegen die von C gesendete Meldung: 0 bis 7 Blöcke, SBAS in allen
/// Einstellungen, Galileo ein und aus. Verglichen werden die Nutzdaten ab Byte 6.
#[test]
fn gnss_reply_gegen_c() {
    let mut rng = Rng::new(2);
    for blocks in 0..=7usize {
        for sbas in 0..=5u8 {
            for galileo in 0..=1u8 {
                let what = format!("Blöcke {blocks}, SBAS {sbas}, Galileo {galileo}");
                let (fc, cfg) = boot_gps(1, |g| {
                    g.sbasMode = sbas;
                    g.gps_ublox_use_galileo = galileo;
                });
                fc.serial_tx(PORT); // Sendepuffer leeren
                let payload = cfg_gnss_payload(&mut rng, blocks);
                let message = ubx_message(CLASS_CFG, 0x3E, &payload);
                let mut rust = Ubx::new();
                let mut gps = GpsState::new();
                let mut last_event = None;
                for &b in &message {
                    gps_byte(&fc, b);
                    let event = rust.push(b, &mut gps);
                    if event.is_some() {
                        last_event = event;
                    }
                }
                assert_eq!(last_event, Some(UbxEvent::Gnss), "{what}");
                let mut out = [0u8; 132];
                let len = rust.gnss_reply(cfg.get::<GpsConfig>(), &mut out);
                assert_eq!(len, 4 + 8 * blocks, "{what}: Länge");
                let sent = fc.serial_tx(PORT);
                assert_eq!(sent.len(), 6 + len + 2, "{what}: Umfang der Antwort");
                assert_eq!(&sent[6..6 + len], &out[..len], "{what}: Nutzdaten");
                assert_eq!(sent, ubx_message(CLASS_CFG, 0x3E, &out[..len]), "{what}");
            }
        }
    }
}

/// F-065: 48 Blöcke dürfen nicht über den Puffer laufen; die Antwort bleibt bei
/// 16 Blöcken (132 Bytes) stehen. Nur Rust: C überschreibt hier den Stapel.
#[test]
fn f065_48_bloecke() {
    let (_fc, cfg) = boot_gps(1, |_| {});
    let mut rng = Rng::new(5);
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    let payload = cfg_gnss_payload(&mut rng, 48); // 388 Bytes Nutzdaten
    let message = ubx_message(CLASS_CFG, 0x3E, &payload);
    let mut last_event = None;
    for &b in &message {
        let event = rust.push(b, &mut gps);
        if event.is_some() {
            last_event = event;
        }
    }
    assert_eq!(last_event, Some(UbxEvent::Gnss));
    let mut out = [0u8; 132];
    let len = rust.gnss_reply(cfg.get::<GpsConfig>(), &mut out);
    assert_eq!(len, 132, "16 Blöcke statt 48");
    assert_eq!(&out[..4], &payload[..4], "Kopf bleibt erhalten");
}

/// `0xB5` an jeder Stelle einer Meldung: Der Parser muss jeden Versatz
/// genauso behandeln wie C, auch wenn dabei Meldungen ineinander rutschen.
#[test]
fn b5_an_jeder_stelle() {
    let (fc, _) = boot_gps(1, |_| {});
    fc.write("time.c:started", 1i64);
    let mut rng = Rng::new(8);
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    let messages = [
        (CLASS_NAV, MSG_NAV_PVT, random_pvt(&mut rng, 100_000)),
        (CLASS_NAV, 0x35, random_sat(&mut rng, 100_000)),
        (CLASS_MON, 0x04, random_mon_ver(&mut rng)),
        (CLASS_ACK, 0x01, ubx_message(CLASS_ACK, 0x01, &[0x06, 0x3E])),
        (0x02, 0x99, ubx_message(0x02, 0x99, &[1, 2, 3])),
    ];
    for (class, id, raw) in messages {
        for pos in 0..=raw.len() {
            let what = format!("Klasse {class:#04x} Kennung {id:#04x}, Stelle {pos}");
            let mut message = raw.clone();
            message.insert(pos, 0xB5);
            for &b in &message {
                let expected = gps_byte(&fc, b);
                let event = rust.push(b, &mut gps);
                assert_eq!(
                    matches!(event, Some(UbxEvent::Solution)),
                    expected,
                    "Rückgabewert bei Byte {b:#04x} in {what}"
                );
                assert_eq!(
                    rust.almost_done(),
                    fc.read::<bool>("gps.c:ubloxParsingAlmostDone"),
                    "almost_done bei Byte {b:#04x} in {what}"
                );
            }
            assert_eq!(gps, gps_state(&fc), "Zustand nach {what}");
        }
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

/// Uhrzeit aus NAV-PVT gegen die C-Uhr (`rtcGetDateTime`); danach liefert
/// `take_time` None, und NAV-VELNED reicht die gespeicherte Zeit erneut reichen,
/// wie C `setRtcDateTimeFromGps` auch nach NAV-VELNED aufruft.
#[test]
fn uhrzeit_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    // SAFETY: Signatur aus common/time.h.
    let rtc_get = unsafe { fc.func::<extern "C" fn(*mut CDateTime) -> bool>("rtcGetDateTime") };
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    let mut rng = Rng::new(3);
    for run in 0..500 {
        // Vor jeder Meldung gilt die Uhr als ungestellt (das weiss der Aufrufer).
        fc.write("time.c:started", 0i64);
        // Jahre 2001 bis 2035: Die C-Uhr rechnet ab Bezugsjahr 2000 in 32 Bit,
        // und eine Sekunde Korrektur darf nicht davor oder dahinter fallen.
        // Monat 1..12, damit C in gpsDateTimeDaysInMonth nichts ausserhalb liest.
        let t = DateTime {
            year: 2001 + (rng.next_u32() % 35) as u16,
            month: 1 + (rng.next_u32() % 12) as u8,
            day: 1 + (rng.next_u32() % 28) as u8,
            hour: (rng.next_u32() % 24) as u8,
            min: (rng.next_u32() % 60) as u8,
            sec: (rng.next_u32() % 60) as u8,
            millis: 0,
        };
        // Nanosekunden in (-1 s, 2 s): beide Korrekturrichtungen, die Millisekunden
        // bleiben dabei unter 1000, damit die C-Uhr sie unverändert zurückgibt.
        let nano = (i64::from(rng.next_u32() % 3_000_000_000) - 1_000_000_000) as i32;
        let mut p = [0u8; 92];
        p[4..6].copy_from_slice(&t.year.to_le_bytes());
        p[6] = t.month;
        p[7] = t.day;
        p[8] = t.hour;
        p[9] = t.min;
        p[10] = t.sec;
        p[11] = 3; // NAV_VALID_DATE | NAV_VALID_TIME
        p[16..20].copy_from_slice(&nano.to_le_bytes());
        let message = ubx_message(CLASS_NAV, MSG_NAV_PVT, &p);
        for &b in &message {
            gps_byte(&fc, b);
            rust.push(b, &mut gps);
        }
        let mut dt = CDateTime::default();
        assert!(rtc_get(&mut dt), "Lauf {run}: C hat die Uhr nicht gestellt");
        let Some(got) = rust.take_time() else {
            panic!("Lauf {run}: Rust lieferte keine Zeit");
        };
        assert_eq!(
            (got.year, got.month, got.day, got.hour, got.min, got.sec),
            (dt.year, dt.month, dt.day, dt.hours, dt.minutes, dt.seconds),
            "Lauf {run}: Uhrzeit zu {t:?} nano {nano}"
        );
        assert_eq!(got.millis, dt.millis, "Lauf {run}: Millisekunden");
        assert_eq!(rust.take_time(), None, "Lauf {run}: danach None");

        // NAV-VELNED ohne neues Datum: C stellt die Uhr aus dem gespeicherten
        // Datum erneut, Rust reicht dieselbe Zeit wieder reichen.
        fc.write("time.c:started", 0i64);
        let velned = ubx_message(CLASS_NAV, 0x12, &[0u8; 36]);
        for &b in &velned {
            gps_byte(&fc, b);
            rust.push(b, &mut gps);
        }
        let mut dt2 = CDateTime::default();
        assert!(
            rtc_get(&mut dt2),
            "Lauf {run}: C hat die Uhr nach NAV-VELNED nicht gestellt"
        );
        assert_eq!(
            rust.take_time(),
            Some(got),
            "Lauf {run}: NAV-VELNED reicht die Zeit erneut"
        );
        assert_eq!(
            (
                dt2.year,
                dt2.month,
                dt2.day,
                dt2.hours,
                dt2.minutes,
                dt2.seconds
            ),
            (dt.year, dt.month, dt.day, dt.hours, dt.minutes, dt.seconds),
            "Lauf {run}: C-Uhr nach NAV-VELNED"
        );
    }
}

/// Beliebige Bytes: kein Panic, keine Zugriffe ausserhalb der Puffer.
#[test]
fn beliebige_bytes() {
    let (_fc, cfg) = boot_gps(1, |_| {});
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    let mut rng = Rng::new(4);
    for _ in 0..100_000 {
        let _ = rust.push(rng.next_u32() as u8, &mut gps);
        let _ = rust.almost_done();
        let _ = rust.take_time();
    }
    // gnss_reply mit zufälligem Pufferinhalt, auch über der Blockgrenze
    for _ in 0..1000 {
        let mut out = [0u8; 132];
        let _ = rust.gnss_reply(cfg.get::<GpsConfig>(), &mut out);
        for _ in 0..64 {
            let _ = rust.push(rng.next_u32() as u8, &mut gps);
        }
    }
}

/// NAV-PVT-Grundmeldung mit sinnvollen Werten (Datum 15.06.2020 12:30:30, Fix 3D);
/// `change` überschreibt Felder. Monat und Tag bleiben im gültigen Bereich, damit C
/// in `gpsDateTimeDaysInMonth` nichts ausserhalb liest (wie in `random_pvt`).
fn pvt_base(tow: u32, change: &dyn Fn(&mut [u8; 92])) -> Vec<u8> {
    let mut p = [0u8; 92];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4..6].copy_from_slice(&2020u16.to_le_bytes());
    p[6] = 6; // Monat
    p[7] = 15; // Tag
    p[8] = 12; // Stunde
    p[9] = 30; // Minute
    p[10] = 30; // Sekunde
    p[11] = 3; // valid: Datum und Zeit gültig
    p[20] = 3; // fixType: 3D
    p[21] = 1; // flags: Fix gültig
    p[23] = 10; // numSV
    p[36..40].copy_from_slice(&1000i32.to_le_bytes()); // hMSL: 1 m
    p[40..44].copy_from_slice(&100u32.to_le_bytes()); // hAcc
    p[44..48].copy_from_slice(&100u32.to_le_bytes()); // vAcc
    p[68..72].copy_from_slice(&100u32.to_le_bytes()); // sAcc
    p[72..76].copy_from_slice(&100u32.to_le_bytes()); // headAcc
    p[76..78].copy_from_slice(&100u16.to_le_bytes()); // pDOP
    change(&mut p);
    ubx_message(CLASS_NAV, MSG_NAV_PVT, &p)
}

/// NAV-PVT mit Vorzeichen und Extremwerten, die der Zufallstest nicht erreicht:
/// negative `gSpeed`/`headMot` (Kürzen auf 16 Bit wie `(uint16_t)` in C), i32-Grenzen
/// in Geschwindigkeit, Höhe und Nanosekunden (Sekundenkorrektur, auch über die
/// Jahresgrenze mit Überlauf der uint16-Jahreszahl). Nach jedem Byte der Rückgabewert,
/// nach jeder Meldung der ganze Zustand gegen C.
#[test]
fn pvt_extremwerte_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    // Die C-Uhr gilt als gestellt; der RTC-Zweig ist hier nicht Gegenstand.
    fc.write("time.c:started", 1i64);
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    let mut tow = 100_000u32;
    let mut case = 0;
    let mut run = |change: &dyn Fn(&mut [u8; 92])| {
        case += 1;
        tow = tow.wrapping_add(1000);
        let message = pvt_base(tow, change);
        for &b in &message {
            let expected = gps_byte(&fc, b);
            let event = rust.push(b, &mut gps);
            assert_eq!(
                matches!(event, Some(UbxEvent::Solution)),
                expected,
                "Fall {case}: Rückgabewert bei Byte {b:#04x}"
            );
        }
        assert_eq!(gps, gps_state(&fc), "Fall {case}: Zustand");
    };
    run(&|_| {}); // Grundmeldung
    for v in [-1, -12_345, i32::MIN, i32::MAX] {
        run(&|p| p[60..64].copy_from_slice(&v.to_le_bytes())); // gSpeed
    }
    for v in [-1, -12_345_678, i32::MIN, i32::MAX] {
        run(&|p| p[64..68].copy_from_slice(&v.to_le_bytes())); // headMot
    }
    run(&|p| {
        // velN/velE/velD an den i32-Grenzen
        p[48..52].copy_from_slice(&i32::MIN.to_le_bytes());
        p[52..56].copy_from_slice(&i32::MAX.to_le_bytes());
        p[56..60].copy_from_slice(&i32::MIN.to_le_bytes());
    });
    for v in [i32::MIN, i32::MAX] {
        run(&|p| p[36..40].copy_from_slice(&v.to_le_bytes())); // hMSL
    }
    run(&|p| {
        p[24..28].copy_from_slice(&i32::MIN.to_le_bytes()); // lon
        p[28..32].copy_from_slice(&i32::MAX.to_le_bytes()); // lat
    });
    for v in [
        i32::MIN,
        i32::MAX,
        -1_000_000_000,
        1_000_000_000,
        2_147_000_000,
        -2_147_000_000,
    ] {
        run(&|p| p[16..20].copy_from_slice(&v.to_le_bytes())); // nano
    }
    for (gs, vd) in [
        (i32::MIN, i32::MIN),
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MAX),
        (600_000, 600_000), // speed_3d über 65535: Kürzen wie (uint16_t)
    ] {
        run(&|p| {
            p[60..64].copy_from_slice(&gs.to_le_bytes());
            p[56..60].copy_from_slice(&vd.to_le_bytes());
        });
    }
    // Sekundenkorrektur über die Jahresgrenze: Jahr 0 läuft beim Zurückstellen über.
    run(&|p| {
        p[4..6].copy_from_slice(&0u16.to_le_bytes());
        p[6] = 1;
        p[7] = 1;
        p[8] = 0;
        p[9] = 0;
        p[10] = 0;
        p[16..20].copy_from_slice(&(-1_000_000_000i32).to_le_bytes());
    });
    run(&|p| p[23] = 255); // numSV
    run(&|p| {
        for at in [40usize, 44, 68, 72] {
            p[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        }
    });
    run(&|p| p[76..78].copy_from_slice(&u16::MAX.to_le_bytes())); // pDOP
    run(&|p| p[11] = 0); // valid = 0: alte Datumswerte bleiben stehen
    run(&|p| p[20] = 2); // fixType 2D: kein Fix
    run(&|p| p[21] = 0); // flags ohne Fix gültig
}

/// `strtoul(hwVersion, NULL, 16)` gegen die C-Bibliothek: schwierige Eingaben
/// (Leerzeichen, Vorzeichen, 0x-Präfix, Überlauf, negative Überläufe). Der rohe
/// Wert kommt aus dem `Version`-Ereignis, C liefert `strtoul` direkt aufgerufen
/// auf demselben Text; gekürzt auf 32 Bit wie der Parameter von `ubloxParseVersion`.
/// Zusätzlich läuft jede Meldung durch C (`platformVersion`, Byte 44 von `gpsData`).
#[test]
fn strtoul_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    // SAFETY: Signatur aus stdlib.h (LP64: unsigned long = 64 Bit).
    let strtoul =
        unsafe { fc.func::<extern "C" fn(*const u8, *mut *mut u8, i32) -> u64>("strtoul") };
    let texts: &[&[u8]] = &[
        b"00040005",
        b" 00040005",
        b" \t\n\x0b\x0c\r00040005",
        b"+00040005",
        b"-00040005",
        b"0x00040005",
        b"0X00040005",
        b"0x",
        b"0xz",
        b"0x0",
        b"0x+1",
        b"",
        b"+",
        b"-",
        b"  -",
        b"  +0x000A0000",
        b"000a0000",
        b"000A0000z",
        b"0X0004_0005",
        b"0000040005",
        b"FFFFFFFFFFFFFFFF",
        b"FFFFFFFFFFFFFFFFF",
        b"10000000000000000",
        b"00000000000000000005",
        b"-FFFFFFFFFFFFFFFF",
        b"-FFFFFFFFFFFFFFFFF",
        b"-10000000000000000",
        b"-FFFFFFFFFFFBFFFB",
        b"DEADBEEF",
        b"deadbeef",
    ];
    for text in texts {
        let what = String::from_utf8_lossy(text);
        // Rust: MON-VER-Meldung mit dem Text ab Byte 30, danach Nullbyte.
        let mut p = [0u8; 64];
        p[..30].fill(b' ');
        p[30..30 + text.len()].copy_from_slice(text);
        let message = ubx_message(CLASS_MON, 0x04, &p);
        let mut rust = Ubx::new();
        let mut gps = GpsState::new();
        let mut last_event = None;
        for &b in &message {
            let event = rust.push(b, &mut gps);
            if event.is_some() {
                last_event = event;
            }
        }
        let Some(UbxEvent::Version(raw_rust)) = last_event else {
            panic!("{what}: kein Version-Ereignis");
        };
        // C: strtoul direkt auf demselben Text (nullterminiert).
        let mut buf = vec![0u8; text.len() + 1];
        buf[..text.len()].copy_from_slice(text);
        let raw_c = strtoul(buf.as_ptr(), std::ptr::null_mut(), 16) as u32;
        assert_eq!(raw_rust, raw_c, "{what}: roher strtoul-Wert");
        // C: dieselbe Meldung durch gpsNewFrame, platformVersion gegen die Kennung.
        let (fc2, _) = boot_gps(1, |_| {});
        for &b in &message {
            gps_byte(&fc2, b);
        }
        assert_eq!(
            gps_link(&fc2).3,
            platform_version(raw_rust),
            "{what}: platformVersion in C"
        );
    }
}

/// `gnss_reply` an der Puffergrenze: 8 bis 16 Blöcke. 16 Blöcke sind 132 Bytes,
/// genau die Grösse von `ubxMessage_t.payload` in C; darüber greifen C-FIX(F-065)
/// und der Test `f065_48_bloecke`. Wie `gnss_reply_gegen_c`, nur für den Bereich,
/// den der Bestandstest nicht abdeckt.
#[test]
fn gnss_reply_grenze_gegen_c() {
    let mut rng = Rng::new(6);
    for blocks in 8..=16usize {
        for sbas in 0..=5u8 {
            for galileo in 0..=1u8 {
                let what = format!("Blöcke {blocks}, SBAS {sbas}, Galileo {galileo}");
                let (fc, cfg) = boot_gps(1, |g| {
                    g.sbasMode = sbas;
                    g.gps_ublox_use_galileo = galileo;
                });
                fc.serial_tx(PORT); // Sendepuffer leeren
                let payload = cfg_gnss_payload(&mut rng, blocks);
                let message = ubx_message(CLASS_CFG, 0x3E, &payload);
                let mut rust = Ubx::new();
                let mut gps = GpsState::new();
                let mut last_event = None;
                for &b in &message {
                    gps_byte(&fc, b);
                    let event = rust.push(b, &mut gps);
                    if event.is_some() {
                        last_event = event;
                    }
                }
                assert_eq!(last_event, Some(UbxEvent::Gnss), "{what}");
                let mut out = [0u8; 132];
                let len = rust.gnss_reply(cfg.get::<GpsConfig>(), &mut out);
                assert_eq!(len, 4 + 8 * blocks, "{what}: Länge");
                let sent = fc.serial_tx(PORT);
                assert_eq!(sent.len(), 6 + len + 2, "{what}: Umfang der Antwort");
                assert_eq!(&sent[6..6 + len], &out[..len], "{what}: Nutzdaten");
                assert_eq!(sent, ubx_message(CLASS_CFG, 0x3E, &out[..len]), "{what}");
            }
        }
    }
}

/// Eckfall Uhrzeit: zwei gültige NAV-PVT-Meldungen mit verschiedener Zeit in
/// einem Aufruf des Aufrufers (link.rs liest alle Bytes und ruft danach einmal
/// `take_time`). C stellt die Uhr synchron bei der ersten Meldung
/// (`setRtcDateTimeFromGps`, gps.c:2567); die zweite sieht `rtcHasTime()` und
/// ändert nichts mehr. Rust merkt sich nach Vertrag «jede solche Gelegenheit»
/// (ubx.rs, `arm_time`) und liefert mit einem späten `take_time` die zuletzt
/// gemerkte Zeit. Der Unterschied ist im Bericht als unsicher vermerkt; dieser
/// Test hält beide beobachteten Verhaltensweisen fest.
#[test]
fn uhrzeit_batch_eckfall() {
    let (fc, _) = boot_gps(1, |_| {});
    // SAFETY: Signatur aus common/time.h.
    let rtc_get = unsafe { fc.func::<extern "C" fn(*mut CDateTime) -> bool>("rtcGetDateTime") };
    let t1 = DateTime {
        year: 2020,
        month: 6,
        day: 15,
        hour: 12,
        min: 0,
        sec: 0,
        millis: 0,
    };
    let t2 = DateTime {
        year: 2021,
        month: 7,
        day: 16,
        hour: 13,
        min: 0,
        sec: 0,
        millis: 0,
    };
    let pvt = |t: DateTime| {
        pvt_base(100_000, &|p| {
            p[4..6].copy_from_slice(&t.year.to_le_bytes());
            p[6] = t.month;
            p[7] = t.day;
            p[8] = t.hour;
            p[9] = t.min;
            p[10] = t.sec;
        })
    };
    let bytes: Vec<u8> = pvt(t1).into_iter().chain(pvt(t2)).collect();

    // C: Uhr ungestellt, beide Meldungen hintereinander.
    fc.write("time.c:started", 0i64);
    for &b in &bytes {
        gps_byte(&fc, b);
    }
    let mut dt = CDateTime::default();
    assert!(rtc_get(&mut dt), "C hat die Uhr nicht gestellt");
    assert_eq!(
        (dt.year, dt.month, dt.day, dt.hours, dt.minutes, dt.seconds),
        (t1.year, t1.month, t1.day, t1.hour, t1.min, t1.sec),
        "C-Uhr nach zwei Meldungen: die erste gilt"
    );

    // Rust: gleiche Bytes, ein take_time danach (wie link.rs update).
    let mut rust = Ubx::new();
    let mut gps = GpsState::new();
    for &b in &bytes {
        rust.push(b, &mut gps);
    }
    assert_eq!(
        rust.take_time(),
        Some(t2),
        "Rust liefert die zuletzt gemerkte Zeit (siehe Bericht, Unsicher)"
    );
}
