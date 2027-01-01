// SPDX-License-Identifier: GPL-3.0-or-later
//! Treiber für Speicherkarten am SPI gegen das C-Original (drivers/sdcard_spi.c): Nach jedem
//! Schritt werden alle Bytes, Takte und Wartezeiten auf der Leitung, die Rückgaben, der
//! Abschluss, der Puffer, der Zustand und die Kartenangaben verglichen. Grundlage ist die
//! simulierte Karte in `bf_oracle_fc::sd`, C und Rust arbeiten je an einer gleichen Karte.

use bf_drivers::sdcard::{CardState, SpiCard};
use bf_hal_api::sdcard::{Card, CardStatus, BLOCK};
use bf_oracle::Rng;
use bf_oracle_fc::sd::{CSd, SdCard};

/// C-Treiber und Rust-Treiber an je einer gleichen Karte.
struct Pair {
    c: CSd,
    r: SpiCard<SdCard>,
}

fn pair(card: &SdCard) -> Pair {
    Pair {
        c: CSd::new(card.clone()),
        r: SpiCard::new(card.clone()),
    }
}

/// Zeit auf beiden Seiten gleich vergehen lassen.
fn advance(p: &mut Pair, us: u64) {
    p.c.card_mut().now_us += us;
    p.r.bus.now_us += us;
}

/// Vergleicht Leitung, Abschluss, Puffer, Zustand und Angaben nach einem Schritt und leert
/// die Leitungsprotokolle.
fn same(p: &mut Pair, what: &str) {
    assert_eq!(p.c.card().log, p.r.bus.log, "{what}: Leitung");
    p.c.card_mut().log.clear();
    p.r.bus.log.clear();
    assert_eq!(p.c.completion(), p.r.completion(), "{what}: Abschluss");
    assert_eq!(p.c.block(), *p.r.block(), "{what}: Puffer");
    let s = p.c.state();
    assert_eq!(s.state, p.r.state as u32, "{what}: Zustand");
    assert_eq!(s.failures, u32::from(p.r.failures), "{what}: Fehlschläge");
    assert_eq!(s.version, u32::from(p.r.version), "{what}: Version");
    assert_eq!(s.high_capacity, p.r.high_capacity, "{what}: hohe Kapazität");
    assert_eq!(s.blocks, p.r.blocks(), "{what}: Blöcke");
    assert_eq!(s.multi_remain, p.r.multi_remain, "{what}: Restblöcke");
    assert_eq!(s.working, p.r.is_working(), "{what}: arbeitet");
    let i = p.c.info();
    let r = &p.r.info;
    assert_eq!(i.manufacturer, r.manufacturer, "{what}: Hersteller");
    assert_eq!(i.oem, r.oem, "{what}: OEM");
    assert_eq!(i.product, r.product, "{what}: Produkt");
    assert_eq!(
        (i.revision_major, i.revision_minor),
        r.revision,
        "{what}: Revision"
    );
    assert_eq!(i.serial, r.serial, "{what}: Seriennummer");
    assert_eq!(i.year, r.year, "{what}: Jahr");
    assert_eq!(i.month, r.month, "{what}: Monat");
    assert_eq!(i.blocks, p.r.blocks(), "{what}: Blöcke in den Angaben");
}

/// Ein poll auf beiden Seiten.
fn step_poll(p: &mut Pair, what: &str) -> bool {
    let c = p.c.poll();
    let r = p.r.poll();
    assert_eq!(c, r, "{what}: poll-Rückgabe");
    same(p, what);
    r
}

/// Das Senden eines Blocks endet erst mit `complete()` auf beiden Seiten.
fn step_complete(p: &mut Pair, what: &str) {
    p.c.complete();
    p.r.bus.complete();
    same(p, what);
}

/// Schreiben auf beiden Seiten. Ein angenommenes Senden endet noch im selben Schritt mit
/// `complete()`: Der C-Aufbau liest den Schreibpuffer erst beim Abschluss, ein späteres
/// Schreiben würde deshalb nur auf der C-Seite die gesendeten Daten ändern.
fn step_write(p: &mut Pair, sector: u32, data: &[u8; BLOCK], what: &str) -> CardStatus {
    let c = p.c.write(sector, data);
    let r = p.r.write(sector, data);
    assert_eq!(c, r, "{what}: write-Rückgabe");
    same(p, what);
    if r == CardStatus::InProgress {
        step_complete(p, what);
    }
    r
}

/// Treibt beide Seiten mit poll, complete und Zeit, bis `done` gilt.
fn until(p: &mut Pair, what: &str, mut done: impl FnMut(&Pair) -> bool) {
    for _ in 0..200_000 {
        if done(p) {
            return;
        }
        step_poll(p, what);
        step_complete(p, what);
        advance(p, 1000);
    }
    panic!(
        "{what}: kein Ende, C {:?} Rust {:?}",
        p.c.state(),
        p.r.state
    );
}

/// Setzt ein Bitfeld im CSD; Bit 0 ist das höchste Bit des ersten Bytes (wie `readBitfield`).
fn set_csd_bits(csd: &mut [u8; 16], bit: usize, len: usize, value: u32) {
    for i in 0..len {
        let at = bit + i;
        let mask = 0x80u8 >> (at % 8);
        let byte = &mut csd[at / 8];
        if (value >> (len - 1 - i)) & 1 != 0 {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }
}

#[test]
fn init_versions() {
    for (version, high) in [(1u8, false), (2, false), (2, true)] {
        for gap in [0usize, 1, 7] {
            for init_ms in [50u32, 1500] {
                let what = format!("Version {version} hoch {high} Lücke {gap} init {init_ms}ms");
                let mut card = SdCard::new(16);
                card.version = version;
                card.high_capacity = high;
                card.gap = gap;
                card.init_ms = init_ms;
                let mut p = pair(&card);
                same(&mut p, &what);
                if init_ms == 50 {
                    until(&mut p, &what, |p| p.r.state == CardState::Ready);
                    let s = p.c.state();
                    assert_eq!(s.state, CardState::Ready as u32, "{what}");
                    assert_eq!(s.version, u32::from(version), "{what}");
                    assert_eq!(s.high_capacity, high, "{what}");
                    assert_eq!(s.blocks, 16 * 1024, "{what}");
                    assert!(s.working, "{what}");
                    let i = p.c.info();
                    assert_eq!((i.manufacturer, i.oem, &i.product), (3, 0x5344, b"SU08G"));
                    assert_eq!((i.revision_major, i.revision_minor), (8, 0));
                    assert_eq!((i.serial, i.year, i.month), (0x1234_5678, 2016, 10));
                } else {
                    // Zeitüberschreitung: nach 8 Fehlschlägen gilt die Karte als nicht vorhanden
                    until(&mut p, &what, |p| p.r.state == CardState::NotPresent);
                    let s = p.c.state();
                    assert_eq!(s.state, CardState::NotPresent as u32, "{what}");
                    assert_eq!(s.failures, 8, "{what}");
                    assert!(!s.working, "{what}");
                }
            }
        }
    }
}

#[test]
fn csd_version_1() {
    let mut card = SdCard::new(16);
    card.version = 1;
    card.high_capacity = false;
    // 2 GB von Hand: Blocklänge 1024, CSIZE 4095, Faktor 7
    let mut csd = [0u8; 16];
    set_csd_bits(&mut csd, 44, 4, 10); // Blocklänge: 1 << 10 = 1024
    set_csd_bits(&mut csd, 54, 12, 4095); // CSIZE
    set_csd_bits(&mut csd, 78, 3, 7); // Faktor
    set_csd_bits(&mut csd, 127, 1, 1); // letztes Bit
    card.csd = csd;
    let mut p = pair(&card);
    until(&mut p, "CSD Version 1", |p| p.r.state == CardState::Ready);
    // (4095 + 1) * (1 << (7 + 2)) * 1024 / 512 = 4194304 Blöcke
    assert_eq!(p.r.blocks(), 4_194_304);
    assert_eq!(p.c.state().blocks, 4_194_304);
    // Ohne hohe Kapazität adressiert der Treiber in Bytes (überlaufend * 512)
    let data = [0xC3; BLOCK];
    assert_eq!(
        step_write(&mut p, 3, &data, "CSD Version 1"),
        CardStatus::InProgress
    );
    until(&mut p, "CSD Version 1 schreiben", |p| {
        p.r.state == CardState::Ready
    });
    assert_eq!(p.c.card().block(3), data);
    assert_eq!(p.r.bus.block(3), data);
}

#[test]
fn read_write() {
    for (version, high) in [(1u8, false), (2, false), (2, true)] {
        let what = format!("Version {version} hoch {high}");
        let mut card = SdCard::new(16);
        card.version = version;
        card.high_capacity = high;
        let mut p = pair(&card);
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        // Einzelblock schreiben und zurücklesen
        let data: [u8; BLOCK] = std::array::from_fn(|i| (i as u8) ^ 0x5A);
        assert_eq!(
            step_write(&mut p, 7, &data, &what),
            CardStatus::InProgress,
            "{what}"
        );
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        assert_eq!(p.c.card().block(7), data, "{what}");
        assert_eq!(p.r.bus.block(7), data, "{what}");
        let c = p.c.read(7);
        let r = p.r.read(7);
        assert_eq!(c, r, "{what}: read-Rückgabe");
        assert!(r, "{what}");
        same(&mut p, &what);
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        assert_eq!(p.c.block(), data, "{what}");
        assert_eq!(*p.r.block(), data, "{what}");
        // Mehrere Blöcke fortlaufend
        let c = p.c.begin_write(20, 5);
        let r = p.r.begin_write(20, 5);
        assert_eq!(c, r, "{what}: begin_write-Rückgabe");
        assert_eq!(r, CardStatus::Done, "{what}");
        same(&mut p, &what);
        for n in 20..25u32 {
            let d = [n as u8; BLOCK];
            assert_eq!(
                step_write(&mut p, n, &d, &what),
                CardStatus::InProgress,
                "{what}"
            );
            until(&mut p, &what, |p| {
                matches!(p.r.state, CardState::WritingMultiple | CardState::Ready)
            });
        }
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        for n in 20..25u32 {
            assert_eq!(p.c.card().block(n), [n as u8; BLOCK], "{what}");
            assert_eq!(p.r.bus.block(n), [n as u8; BLOCK], "{what}");
        }
        // Abgelehntes Schreiben: Karte wird zurückgesetzt und neu eingerichtet
        p.c.card_mut().reject_writes = 1;
        p.r.bus.reject_writes = 1;
        assert_eq!(
            step_write(&mut p, 1, &data, &what),
            CardStatus::InProgress,
            "{what}"
        );
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        // Lesefehler: ebenso
        p.c.card_mut().fail_reads = 1;
        p.r.bus.fail_reads = 1;
        let c = p.c.read(7);
        let r = p.r.read(7);
        assert_eq!(c, r, "{what}: read-Rückgabe");
        assert!(r, "{what}");
        same(&mut p, &what);
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
    }
}

#[test]
fn card_failures() {
    // Karte antwortet auf nichts (mute) oder bleibt beschäftigt (stuck):
    // nach 8 Fehlschlägen in Folge gilt sie als nicht vorhanden
    for stuck in [false, true] {
        let what = if stuck { "besetzt" } else { "stumm" };
        let mut card = SdCard::new(16);
        if stuck {
            card.stuck = true;
        } else {
            card.mute = true;
        }
        let mut p = pair(&card);
        until(&mut p, what, |p| p.r.state == CardState::NotPresent);
        let s = p.c.state();
        assert_eq!(s.state, CardState::NotPresent as u32, "{what}");
        assert_eq!(s.failures, 8, "{what}");
        assert!(!s.working, "{what}");
    }
    // Karte steckt von Anfang an nicht: der erste Fehlschlag setzt sie sofort ab
    let mut card = SdCard::new(16);
    card.mute = true;
    card.inserted = false;
    let mut p = pair(&card);
    until(&mut p, "nicht gesteckt", |p| {
        p.r.state == CardState::NotPresent
    });
    assert_eq!(p.c.state().failures, 0, "nicht gesteckt");
    // Während des Betriebs entfernt
    let card = SdCard::new(16);
    let mut p = pair(&card);
    until(&mut p, "Entfernen", |p| p.r.state == CardState::Ready);
    p.c.card_mut().inserted = false;
    p.r.bus.inserted = false;
    p.c.card_mut().fail_reads = 1;
    p.r.bus.fail_reads = 1;
    let c = p.c.read(3);
    let r = p.r.read(3);
    assert_eq!(c, r, "Entfernen: read-Rückgabe");
    assert!(r, "Entfernen");
    same(&mut p, "Entfernen");
    until(&mut p, "Entfernen", |p| p.r.state == CardState::NotPresent);
    assert_eq!(p.c.state().failures, 0, "Entfernen");
}

#[test]
fn random_runs() {
    let mut rng = Rng::new(1);
    for run in 0..200 {
        let mut card = SdCard::new(16);
        card.version = if rng.next_u32().is_multiple_of(2) {
            1
        } else {
            2
        };
        card.high_capacity = card.version == 2 && rng.next_u32().is_multiple_of(2);
        card.gap = (rng.next_u32() % 8) as usize;
        let mut p = pair(&card);
        // Erst einrichten, dann 300 zufällige Schritte
        until(&mut p, &format!("Lauf {run} einrichten"), |p| {
            matches!(p.r.state, CardState::Ready | CardState::NotPresent)
        });
        for step in 0..300 {
            let what = format!("Lauf {run} Schritt {step}");
            match rng.next_u32() % 64 {
                0..=27 => {
                    step_poll(&mut p, &what);
                }
                28..=35 => {
                    let sector = rng.next_u32() % 64;
                    let c = p.c.read(sector);
                    let r = p.r.read(sector);
                    assert_eq!(c, r, "{what}: read-Rückgabe");
                    same(&mut p, &what);
                }
                36..=47 => {
                    // Passender oder fremder Folgeblock einer Mehrfachkette
                    let sector = if p.r.state == CardState::WritingMultiple
                        && rng.next_u32().is_multiple_of(2)
                    {
                        p.r.multi_next
                    } else {
                        rng.next_u32() % 64
                    };
                    let mut data = [0u8; BLOCK];
                    rng.bytes(&mut data);
                    step_write(&mut p, sector, &data, &what);
                }
                48..=53 => {
                    let sector = rng.next_u32() % 64;
                    let count = rng.next_u32() % 10 + 1;
                    let c = p.c.begin_write(sector, count);
                    let r = p.r.begin_write(sector, count);
                    assert_eq!(c, r, "{what}: begin_write-Rückgabe");
                    same(&mut p, &what);
                }
                54..=57 => {
                    advance(&mut p, u64::from(rng.next_u32() % 2001));
                }
                58..=59 => {
                    step_complete(&mut p, &what);
                }
                60 => {
                    p.c.card_mut().reject_writes = 1;
                    p.r.bus.reject_writes = 1;
                }
                61 => {
                    p.c.card_mut().fail_reads = 1;
                    p.r.bus.fail_reads = 1;
                }
                _ => {
                    let us = [0u64, 800, 300_000][(rng.next_u32() % 3) as usize];
                    p.c.card_mut().write_us = us;
                    p.r.bus.write_us = us;
                }
            }
        }
        assert_eq!(p.c.card().blocks, p.r.bus.blocks, "Lauf {run}: Blöcke");
    }
}

/// Lücke vor jeder Antwort um die Grenze herum: Nach dem Warten auf Bereitschaft liest
/// `sdcard_callbackNotIdle` höchstens 9 Bytes. Bei Lücke 8 kommt die Antwort auf das
/// neunte Lesen, ab Lücke 9 bricht das Warten ab und die Einrichtung scheitert.
#[test]
fn response_wait_boundaries() {
    for gap in 0..=12usize {
        let what = format!("Antwortlücke {gap}");
        let mut card = SdCard::new(16);
        card.gap = gap;
        let mut p = pair(&card);
        same(&mut p, &what);
        until(&mut p, &what, |p| {
            matches!(p.r.state, CardState::Ready | CardState::NotPresent)
        });
        // Die Grenze liegt zwischen 8 und 9
        if gap <= 8 {
            assert_eq!(p.r.state, CardState::Ready, "{what}");
        } else {
            assert_eq!(p.r.state, CardState::NotPresent, "{what}");
            assert_eq!(p.c.state().state, CardState::NotPresent as u32, "{what}");
            continue;
        }
        // Lesen und Schreiben mit derselben Lücke
        let data = [0x5Au8; BLOCK];
        assert_eq!(
            step_write(&mut p, 3, &data, &what),
            CardStatus::InProgress,
            "{what}"
        );
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        assert_eq!(p.c.card().block(3), data, "{what}");
        assert_eq!(p.r.bus.block(3), data, "{what}");
        let c = p.c.read(3);
        let r = p.r.read(3);
        assert_eq!(c, r, "{what}: read-Rückgabe");
        assert!(r, "{what}");
        same(&mut p, &what);
        until(&mut p, &what, |p| p.r.state != CardState::Reading);
        assert_eq!(p.r.state, CardState::Ready, "{what}");
        assert_eq!(p.c.block(), data, "{what}");
        assert_eq!(*p.r.block(), data, "{what}");
    }
}

/// Lesezeit um die Grenze herum: Das Startzeichen des Datenblocks muss innerhalb von
/// 9 Leerbytes kommen (`sdcard_callbackNotIdleDataBlock`), sonst gilt der Versuch als
/// laufend und ein späterer poll holt die Daten nach.
#[test]
fn token_wait_boundaries() {
    let mut saw_in_progress = false;
    for read_us in 0..=20u64 {
        for gap in [0usize, 1, 8] {
            let what = format!("Lesezeit {read_us} Lücke {gap}");
            let mut card = SdCard::new(16);
            card.read_us = read_us;
            card.gap = gap;
            let mut p = pair(&card);
            until(&mut p, &what, |p| p.r.state == CardState::Ready);
            let data = [0xC3u8; BLOCK];
            assert_eq!(
                step_write(&mut p, 5, &data, &what),
                CardStatus::InProgress,
                "{what}"
            );
            until(&mut p, &what, |p| p.r.state == CardState::Ready);
            let c = p.c.read(5);
            let r = p.r.read(5);
            assert_eq!(c, r, "{what}: read-Rückgabe");
            assert!(r, "{what}");
            same(&mut p, &what);
            // Ein poll kann je nach Lesezeit noch nicht genügen
            step_poll(&mut p, &what);
            if p.r.state == CardState::Reading {
                saw_in_progress = true;
            }
            until(&mut p, &what, |p| p.r.state != CardState::Reading);
            assert_eq!(p.r.state, CardState::Ready, "{what}");
            assert_eq!(p.c.block(), data, "{what}");
            assert_eq!(*p.r.block(), data, "{what}");
        }
    }
    // Sonst wäre der Zweig «Daten noch nicht da» nie betreten worden
    assert!(saw_in_progress, "kein Leseversuch war noch am Laufen");
}

/// Schreibzeit um die Grenzen herum: `sdcard_waitForIdle` liest höchstens 8 Bytes und
/// `sdcard_waitForNonIdleByte(1)` höchstens 2; wird die Karte mittendrin fertig, kippt
/// das Ergebnis. Einzeln und als Mehrfachkette mit Stopp-Token.
#[test]
fn write_busy_boundaries() {
    let mut saw_stopping = false;
    let mut saw_immediate = false;
    for write_us in 0..=20u64 {
        let what = format!("Schreibzeit {write_us}");
        let mut card = SdCard::new(16);
        card.write_us = write_us;
        let mut p = pair(&card);
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        // Einzelblock
        let data = [0xA5u8; BLOCK];
        assert_eq!(
            step_write(&mut p, 2, &data, &what),
            CardStatus::InProgress,
            "{what}"
        );
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        assert_eq!(p.c.card().block(2), data, "{what}");
        assert_eq!(p.r.bus.block(2), data, "{what}");
        // Mehrfachkette mit Stopp-Token
        let c = p.c.begin_write(10, 3);
        let r = p.r.begin_write(10, 3);
        assert_eq!(c, r, "{what}: begin_write-Rückgabe");
        assert_eq!(r, CardStatus::Done, "{what}");
        same(&mut p, &what);
        for n in 10..13u32 {
            let d = [n as u8; BLOCK];
            assert_eq!(
                step_write(&mut p, n, &d, &what),
                CardStatus::InProgress,
                "{what}"
            );
            until(&mut p, &what, |p| {
                !matches!(
                    p.r.state,
                    CardState::SendingWrite | CardState::WaitingForWrite
                )
            });
        }
        // Das Stopp-Token ist je nach Schreibzeit sofort wirkt oder nachläuft
        match p.r.state {
            CardState::Ready => saw_immediate = true,
            CardState::StoppingMultiple => saw_stopping = true,
            _ => panic!("{what}: unerwarteter Zustand {:?}", p.r.state),
        }
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        for n in 10..13u32 {
            assert_eq!(p.c.card().block(n), [n as u8; BLOCK], "{what}");
            assert_eq!(p.r.bus.block(n), [n as u8; BLOCK], "{what}");
        }
    }
    // Sonst wäre einer der beiden Zweige von `sdcard_endWriteBlocks` nie betreten worden
    assert!(saw_immediate, "kein Stopp-Token wirkte sofort");
    assert!(saw_stopping, "kein Stopp-Token lief nach");
}

/// Zufällige CSD- und CID-Inhalte: `readBitfield` gegen `csd_field` an zufälligen
/// Bitmustern, beide Strukturversionen, ungültige Struktur und fehlender Trailer,
/// dazu alle CID-Felder.
#[test]
fn csd_and_cid_fields() {
    let mut rng = Rng::new(7);
    let mut saw_v1 = false;
    let mut saw_v2 = false;
    let mut saw_invalid = false;
    for run in 0..24u32 {
        let what = format!("CSD-Lauf {run}");
        let mut card = SdCard::new(16);
        card.version = 2;
        card.high_capacity = true;
        let mut csd = [0u8; 16];
        rng.bytes(&mut csd);
        // Strukturversion 0 bis 3, Trailer abwechselnd 0 und 1
        set_csd_bits(&mut csd, 0, 2, run % 4);
        set_csd_bits(&mut csd, 127, 1, (run / 4) % 2);
        card.csd = csd;
        let mut cid = [0u8; 16];
        rng.bytes(&mut cid);
        card.cid = cid;
        let mut p = pair(&card);
        until(&mut p, &what, |p| {
            matches!(p.r.state, CardState::Ready | CardState::NotPresent)
        });
        same(&mut p, &what);
        // Struktur 0 und 1 mit Trailer müssen gelingen, alles andere muss scheitern
        match (run % 4, (run / 4) % 2, p.r.state) {
            (0, 1, CardState::Ready) => saw_v1 = true,
            (1, 1, CardState::Ready) => saw_v2 = true,
            (_, _, CardState::NotPresent) => saw_invalid = true,
            _ => panic!("{what}: unerwarteter Zustand {:?}", p.r.state),
        }
    }
    // Sonst wären die Zweige nie betreten worden und der Vergleich liefe leer
    assert!(saw_v1, "kein CSD der Version 1 wurde eingerichtet");
    assert!(saw_v2, "kein CSD der Version 2 wurde eingerichtet");
    assert!(saw_invalid, "kein ungültiger CSD wurde abgelehnt");
    // Überlauf der Blockzahl bei Version 2: (CSIZE + 1) * 1024 über 32 Bit
    for csize in [0x3FFFFEu32, 0x3FFFFF] {
        let what = format!("CSD-Überlauf {csize:#x}");
        let mut card = SdCard::new(16);
        card.version = 2;
        card.high_capacity = true;
        let mut csd = [0u8; 16];
        set_csd_bits(&mut csd, 0, 2, 1);
        set_csd_bits(&mut csd, 58, 22, csize);
        set_csd_bits(&mut csd, 127, 1, 1);
        card.csd = csd;
        let mut p = pair(&card);
        until(&mut p, &what, |p| p.r.state == CardState::Ready);
        let expected = csize.wrapping_add(1).wrapping_mul(1024);
        assert_eq!(p.r.blocks(), expected, "{what}");
        assert_eq!(p.c.state().blocks, expected, "{what}");
        same(&mut p, &what);
    }
}
