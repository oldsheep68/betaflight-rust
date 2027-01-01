// SPDX-License-Identifier: GPL-3.0-or-later
//! Zwischenspeicher für Sektoren gegen das C-Original (T-1642): Zustand, Inhalt und Befehle an die
//! Karte über 30000 zufällige Schritte je Format, dazu Lese- und Schreibfehler und die Grenzen des
//! Bereichs. `Pair::ready` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und
//! Zustand; jeder Schritt geht an beide Seiten, dann vergleicht `check` alles.
mod common;
use common::*;

/// Nach jedem Schritt: Zustand, Zwischenspeicher und Befehle gleich, dazu `synced` und freier Puffer.
fn checked(p: &mut Pair, what: &str) {
    p.check(what);
    assert_eq!(p.r.synced(), p.c.synced(), "{what}: synced");
    assert_eq!(
        p.r.free_buffer_space(),
        p.c.free_buffer(),
        "{what}: freier Pufferplatz"
    );
}

/// Ein angefragter Sektor auf beiden Seiten: Status und Platz gleich. Sperren und Halten werden auf
/// beiden Seiten gleich wieder gelöst, geänderte Bytes nach `want::WRITE` auf beiden Seiten gleich
/// geschrieben.
fn ask(p: &mut Pair, rng: &mut Rng, sector: u32, flags: u8, erase: u32, what: &str) {
    let (c_status, c_index) = p.c.sector(sector, flags, erase);
    let step = p.r.sector(sector, flags, erase);
    assert_eq!(
        status(&step),
        c_status,
        "{what}: Status von sector({sector}, {flags:#04x}, {erase})"
    );
    match step {
        Ok(i) => {
            assert_eq!(c_index, i as i32, "{what}: Platz von sector({sector})");
            if flags & (want::LOCK | want::RETAIN) != 0 {
                p.c.release(i as i32);
                p.r.cache[i].locked = false;
                p.r.cache[i].retain = 0;
            }
            if flags & want::WRITE != 0 {
                let mut block = [0; BLOCK];
                rng.bytes(&mut block);
                *p.c.data(i) = block;
                p.r.data[i] = block;
            }
        }
        Err(_) => assert_eq!(c_index, -1, "{what}: Platz von sector({sector})"),
    }
}

/// 30000 zufällige Schritte auf beiden Seiten, danach die restlichen Änderungen schreiben, bis beide
/// Seiten synchron sind, und die Karten vergleichen.
fn random_steps(format: Format, seed: u32, failures: u32) {
    let mut disk = format.disk(seed);
    disk.max_delay = 3;
    disk.failures = failures;
    let mut p = Pair::ready(format, &disk);
    let mut rng = Rng::new(seed);
    for step in 0..30_000 {
        let what = format!("{format:?} Schritt {step}, Fehler {failures}");
        match rng.next_u32() % 3 {
            0 => {
                let sector = format.data_start() + 200 + rng.next_u32() % 40;
                let mut flags = (rng.next_u32() % 32) as u8;
                if !rng.next_u32().is_multiple_of(8) {
                    // Sperren und Halten nur selten, danach wird gleich wieder gelöst
                    flags &= !(want::LOCK | want::RETAIN);
                }
                let erase = [0, 3, 4, 200, 70_000][(rng.next_u32() % 5) as usize];
                ask(&mut p, &mut rng, sector, flags, erase, &what);
            }
            1 => {
                let c = p.c.poll_card();
                let r = p.r.poll_card();
                assert_eq!(r, c, "{what}: poll_card");
            }
            _ => {
                let c = p.c.flush();
                let r = p.r.flush();
                assert_eq!(r, c, "{what}: flush");
            }
        }
        checked(&mut p, &what);
    }
    // Rest schreiben, bis beide Seiten synchron sind
    for runde in 0..100_000 {
        if p.r.synced() && p.c.synced() {
            break;
        }
        let what = format!("{format:?} Endspülung {runde}");
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: flush");
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll_card");
        checked(&mut p, &what);
    }
    assert!(
        p.r.synced() && p.c.synced(),
        "{format:?}: wird nach dem Schreiben nicht synchron"
    );
    p.check_disks(&format!("{format:?} Ende, Fehler {failures}"));
}

#[test]
fn random_steps_match_c() {
    for (format, seed) in [(F32, 11), (F16, 12)] {
        random_steps(format, seed, 0);
    }
}

#[test]
fn random_steps_with_failures_match_c() {
    for (format, seed) in [(F32, 21), (F16, 22)] {
        random_steps(format, seed, 100);
    }
}

/// Wie `ask`, aber ohne Sperren und Halten sofort wieder zu lösen. Schreib Daten mit festem Muster
/// (Sektor und `tag`), damit beide Seiten dasselbe schreiben. Gibt den Schritt von Rust zurück.
fn ask_step(p: &mut Pair, sector: u32, flags: u8, erase: u32, tag: u8, what: &str) -> Step<usize> {
    let (c_status, c_index) = p.c.sector(sector, flags, erase);
    let step = p.r.sector(sector, flags, erase);
    assert_eq!(
        status(&step),
        c_status,
        "{what}: Status von sector({sector}, {flags:#04x}, {erase})"
    );
    match step {
        Ok(i) => {
            assert_eq!(c_index, i as i32, "{what}: Platz von sector({sector})");
            if flags & want::WRITE != 0 {
                let mut block = [0; BLOCK];
                for (n, b) in block.iter_mut().enumerate() {
                    *b = (n as u8)
                        .wrapping_mul(37)
                        .wrapping_add(sector as u8)
                        .wrapping_add(tag);
                }
                *p.c.data(i) = block;
                p.r.data[i] = block;
            }
        }
        Err(_) => assert_eq!(c_index, -1, "{what}: Platz von sector({sector})"),
    }
    step
}

/// Pollt beide Seiten, bis die Karte frei ist und kein Platz mehr liest oder schreibt.
fn poll_idle(p: &mut Pair, what: &str) {
    for runde in 0..100 {
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what} {runde}: poll_card");
        checked(p, &format!("{what} {runde}"));
        let reading = p.r.cache.iter().any(|d| d.state == Block::Reading);
        if r && c && !reading && !p.r.flushing {
            return;
        }
    }
    panic!("{what}: Karte wird nicht frei");
}

/// Löst alle Sperren und Halten, die die Initialisierung hinterlassen hat.
fn release_all(p: &mut Pair) {
    poll_idle(p, "bereit");
    for i in 0..CACHE {
        p.c.release(i as i32);
        p.r.cache[i].locked = false;
        p.r.cache[i].retain = 0;
    }
    checked(p, "alle lösen");
}

/// Schreibt restliche Änderungen, bis beide Seiten synchron sind.
fn flush_to_synced(p: &mut Pair, what: &str) {
    for runde in 0..1000 {
        if p.r.synced() && p.c.synced() {
            return;
        }
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what} {runde}: flush");
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what} {runde}: poll_card");
        checked(p, &format!("{what} {runde}"));
    }
    panic!("{what}: wird nicht synchron");
}

/// Die Löschankündigung: unter 4 Blöcken keine, darüber mit Anzahl, ab 65536 auf 16 Bit gekürzt.
#[test]
fn erase_hint_match_c() {
    for (format, seed) in [(F32, 51), (F16, 52)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 0;
        let mut p = Pair::ready(format, &disk);
        release_all(&mut p);
        let base = format.data_start() + 300;
        for (n, (erase, expect)) in [(3u32, 0u32), (4, 4), (200, 200), (70_000, 65_535)]
            .into_iter()
            .enumerate()
        {
            let what = format!("{format:?} Löschung {erase}");
            let sector = base + 10 * n as u32;
            let step = ask_step(&mut p, sector, want::WRITE, erase, 1, &what);
            let Ok(i) = step else {
                panic!("{what}: unerwartet {step:?}");
            };
            assert_eq!(
                u32::from(p.r.cache[i].erase),
                expect,
                "{what}: gemerkte Anzahl"
            );
            checked(&mut p, &what);
            let before = p.r.card.log.len();
            let c = p.c.flush();
            let r = p.r.flush();
            assert_eq!(r, c, "{what}: flush");
            assert!(!r, "{what}: flush meldet fertig");
            checked(&mut p, &what);
            let logged = &p.r.card.log[before..];
            if expect == 0 {
                assert_eq!(logged, &[Cmd::Write(sector)][..], "{what}: Befehle");
            } else {
                assert_eq!(
                    logged,
                    &[Cmd::Begin(sector, expect), Cmd::Write(sector)][..],
                    "{what}: Befehle"
                );
            }
            poll_idle(&mut p, &what);
            assert_eq!(p.r.cache[i].state, Block::InSync, "{what}: Zustand");
        }
        flush_to_synced(&mut p, &format!("{format:?} Ende"));
        p.check_disks(&format!("{format:?} Ende"));
    }
}

/// Eine Sperre bleibt über Schritte hinweg bestehen: `flush` überspringt den Platz, `synced` und
/// der freie Pufferplatz berücksichtigen sie. Das Halten zählt hoch und läuft bei 64 über.
#[test]
fn persistent_lock_and_retain_match_c() {
    for (format, seed) in [(F32, 53), (F16, 54)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 0;
        let mut p = Pair::ready(format, &disk);
        release_all(&mut p);
        let sector = format.data_start() + 300;

        // Platz ändern und sperren, ohne sofort zu lösen
        let what = format!("{format:?} sperren");
        let Ok(i) = ask_step(&mut p, sector, want::WRITE, 0, 1, &what) else {
            panic!("{what}: unerwartet besetzt");
        };
        assert_eq!(p.r.cache[i].state, Block::Dirty, "{what}: Zustand");
        let step = ask_step(&mut p, sector, want::LOCK, 0, 1, &what);
        assert_eq!(step, Ok(i), "{what}: Platz");
        assert!(p.r.cache[i].locked, "{what}: gesperrt");
        checked(&mut p, &what);

        // flush muss den gesperrten Platz überspringen und fertig melden
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: flush gesperrt");
        assert!(r, "{what}: gesperrter Platz wird geschrieben");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[i].state, Block::Dirty, "{what}: bleibt geändert");
        assert!(p.r.synced() && p.c.synced(), "{what}: synced");
        assert_eq!(
            p.r.free_buffer_space(),
            p.c.free_buffer(),
            "{what}: freier Puffer"
        );

        // Lösen, dann schreibt flush den Platz
        p.c.release(i as i32);
        p.r.cache[i].locked = false;
        p.r.cache[i].retain = 0;
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: flush nach Lösen");
        assert!(!r, "{what}: flush nach Lösen meldet fertig");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[i].state, Block::Writing, "{what}: schreibt");
        poll_idle(&mut p, &what);
        assert_eq!(p.r.cache[i].state, Block::InSync, "{what}: geschrieben");

        // Halten zählt bei jedem Zugriff hoch und läuft nach 63 auf 0 über (6 Bit wie in C)
        for n in 1..=70u32 {
            let what = format!("{format:?} halten {n}");
            let step = ask_step(&mut p, sector, want::RETAIN, 0, 1, &what);
            assert_eq!(step, Ok(i), "{what}: Platz");
            assert_eq!(p.r.cache[i].retain, (n % 64) as u8, "{what}: Zähler");
            checked(&mut p, &what);
        }
        p.c.release(i as i32);
        p.r.cache[i].locked = false;
        p.r.cache[i].retain = 0;
        checked(&mut p, &format!("{format:?} halten lösen"));
        flush_to_synced(&mut p, &format!("{format:?} Ende"));
        p.check_disks(&format!("{format:?} Ende"));
    }
}

/// Wer während des Schreibens weiter ändert, bleibt geändert: Der Abschluss der alten Schreibung
/// findet keinen schreibenden Platz mehr, das erneute flush trägt die neuen Daten ein.
#[test]
fn redirty_during_write_match_c() {
    for (format, seed) in [(F32, 55), (F16, 56)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 0;
        let mut p = Pair::ready(format, &disk);
        release_all(&mut p);
        let sector = format.data_start() + 300;
        let what = format!("{format:?} erneut ändern");

        let Ok(k) = ask_step(&mut p, sector, want::WRITE, 0, 1, &what) else {
            panic!("{what}: unerwartet besetzt");
        };
        checked(&mut p, &what);
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: anstossen");
        assert!(!r, "{what}: anstossen meldet fertig");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[k].state, Block::Writing, "{what}: schreibt");
        assert!(p.r.flushing, "{what}: Schreibvorgang läuft");

        // Vor dem Abschluss desselbe Sektor noch einmal ändern
        let step = ask_step(&mut p, sector, want::WRITE, 0, 2, &what);
        assert_eq!(step, Ok(k), "{what}: Platz");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[k].state, Block::Dirty, "{what}: wieder geändert");
        assert_eq!(p.r.dirty, 1, "{what}: Zahl geänderter Plätze");

        // Der Abschluss der alten Schreibung findet keinen schreibenden Platz mehr
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: Abschluss alt");
        checked(&mut p, &what);
        assert!(!p.r.flushing, "{what}: kein Schreibvorgang mehr");
        assert_eq!(p.r.cache[k].state, Block::Dirty, "{what}: bleibt geändert");

        // Das erneute flush schreibt die neuen Daten
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: erneut anstossen");
        assert!(!r, "{what}: erneut anstossen meldet fertig");
        checked(&mut p, &what);
        poll_idle(&mut p, &what);
        assert_eq!(p.r.cache[k].state, Block::InSync, "{what}: geschrieben");

        // Auf beiden Karten stehen die neuen Daten, nicht die alten
        let mut expected = [0; BLOCK];
        for (n, b) in expected.iter_mut().enumerate() {
            *b = (n as u8)
                .wrapping_mul(37)
                .wrapping_add(sector as u8)
                .wrapping_add(2);
        }
        assert_eq!(p.r.card.sector(sector), expected, "{what}: Rust-Karte");
        assert_eq!(p.c.disk().sector(sector), expected, "{what}: C-Karte");
        flush_to_synced(&mut p, &format!("{format:?} Ende"));
        p.check_disks(&format!("{format:?} Ende"));
    }
}

/// Ein misslungener Lesezugriff leert den Platz, lässt aber die Sektornummer stehen. Die nächste
/// Anfrage für denselben Sektor richtet genau diesen Platz neu ein (sofortiger Abbruch der Suche).
#[test]
fn read_failure_retry_match_c() {
    for (format, seed) in [(F32, 57), (F16, 58)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 0;
        let mut p = Pair::ready(format, &disk);
        release_all(&mut p);
        let base = format.data_start() + 300;

        // Anfrage ohne jedes Kennbit reserviert den Platz, lässt ihn aber leer
        let what = format!("{format:?} ohne Kennbits");
        let sector = base;
        let Ok(i) = ask_step(&mut p, sector, 0, 0, 1, &what) else {
            panic!("{what}: unerwartet besetzt");
        };
        assert_eq!(p.r.cache[i].state, Block::Empty, "{what}: bleibt leer");
        assert_eq!(p.r.cache[i].sector, sector, "{what}: Nummer steht");
        checked(&mut p, &what);
        let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
        assert_eq!(step, Err(Wait::Busy), "{what}: lesen läuft");
        checked(&mut p, &what);
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[i].state, Block::InSync, "{what}: gelesen");

        // Ab jetzt misslingt jeder Vorgang
        p.c.disk_mut().failures = 1000;
        p.r.card.failures = 1000;
        let sector = base + 1;
        let what = format!("{format:?} Lesefehler");
        let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
        assert_eq!(step, Err(Wait::Busy), "{what}: lesen läuft");
        checked(&mut p, &what);
        let j = p.r.cached(sector).expect("{what}: Platz");
        assert_eq!(p.r.cache[j].state, Block::Reading, "{what}: liest");
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[j].state, Block::Empty, "{what}: geleert");
        assert_eq!(p.r.cache[j].sector, sector, "{what}: Nummer bleibt");

        // Dieselbe Anfrage trifft den leeren Platz mit seiner Nummer und richtet ihn neu ein
        let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
        assert_eq!(step, Err(Wait::Busy), "{what}: erneut lesen");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[j].state, Block::Reading, "{what}: liest erneut");
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll erneut");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[j].state, Block::Empty, "{what}: wieder geleert");

        // Ohne Fehler gelingt derselbe Zugriff
        p.c.disk_mut().failures = 0;
        p.r.card.failures = 0;
        let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
        assert_eq!(step, Err(Wait::Busy), "{what}: lesen ohne Fehler");
        checked(&mut p, &what);
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll ohne Fehler");
        checked(&mut p, &what);
        assert_eq!(p.r.cache[j].state, Block::InSync, "{what}: gelesen");
        flush_to_synced(&mut p, &format!("{format:?} Ende"));
        p.check_disks(&format!("{format:?} Ende"));
    }
}

/// Ist jeder Platz gesperrt oder gehalten, findet `allocate` keinen Platz: die Anfrage meldet
/// beschäftigt, ohne der Karte einen Befehl zu senden. Nach dem Lösen geht es weiter.
#[test]
fn full_cache_locked_retained_match_c() {
    for (format, seed) in [(F32, 59), (F16, 60)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 0;
        let mut p = Pair::ready(format, &disk);
        release_all(&mut p);
        let base = format.data_start() + 300;

        // Alle Plätze mit gelesenen Sektoren belegen
        for n in 0..40u32 {
            if !p.r.cache.iter().any(|d| d.state == Block::Empty) {
                break;
            }
            let what = format!("{format:?} belegen {n}");
            let sector = base + 100 + n;
            let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
            assert_eq!(step, Err(Wait::Busy), "{what}: lesen läuft");
            checked(&mut p, &what);
            let c = p.c.poll_card();
            let r = p.r.poll_card();
            assert_eq!(r, c, "{what}: poll");
            checked(&mut p, &what);
            let Some(i) = p.r.cached(sector) else {
                panic!("{what}: kein Platz");
            };
            assert_eq!(p.r.cache[i].state, Block::InSync, "{what}: gelesen");
        }
        assert!(
            !p.r.cache.iter().any(|d| d.state == Block::Empty),
            "{format:?}: Plätze bleiben leer"
        );

        // Die Hälfte sperren, die andere halten — beides verhindert das Verdrängen
        for i in 0..CACHE {
            let what = format!("{format:?} festhalten {i}");
            let sector = p.r.cache[i].sector;
            let flags = if i % 2 == 0 { want::LOCK } else { want::RETAIN };
            let step = ask_step(&mut p, sector, flags, 0, 1, &what);
            assert_eq!(step, Ok(i), "{what}: Platz");
            checked(&mut p, &what);
        }

        // Kein Platz mehr frei: beschäftigt, ohne Befehl an die Karte
        let what = format!("{format:?} voll");
        let sector = base + 200;
        let before = p.r.card.log.len();
        let step = ask_step(&mut p, sector, want::READ, 0, 1, &what);
        assert_eq!(step, Err(Wait::Busy), "{what}: beschäftigt");
        assert_eq!(p.r.card.log.len(), before, "{what}: kein Kartenbefehl");
        checked(&mut p, &what);
        assert_eq!(p.r.synced(), p.c.synced(), "{what}: synced");
        assert_eq!(
            p.r.free_buffer_space(),
            p.c.free_buffer(),
            "{what}: freier Puffer"
        );

        // Nach dem Lösen geht es weiter
        release_all(&mut p);
        let step = ask_step(&mut p, sector, want::WRITE, 0, 1, &what);
        assert!(step.is_ok(), "{what}: wieder Platz");
        checked(&mut p, &what);
        flush_to_synced(&mut p, &format!("{format:?} Ende"));
        p.check_disks(&format!("{format:?} Ende"));
    }
}

#[test]
fn limits_match_c() {
    for format in [F32, F16] {
        let mut p = Pair::ready(format, &format.disk(31));

        // `cached` gegen die C-Sicht: erster Platz mit der Sektornummer, auch ein leerer
        let c_sectors: Vec<u32> = (0..CACHE)
            .map(|i| p.c.get("cache.sector", i as i32))
            .collect();
        for sector in [
            0,
            1,
            format.data_start(),
            format.data_start() + 200,
            format.total() - 1,
            format.total(),
        ] {
            assert_eq!(
                p.r.cached(sector),
                c_sectors.iter().position(|&s| s == sector),
                "{format:?}: cached({sector})"
            );
        }

        // Sektor hinter dem Ende der Karte: Grenze in `allocate` verletzt
        let behind = format.total();
        let (c_status, c_index) = p.c.sector(behind, want::READ, 0);
        let step = p.r.sector(behind, want::READ, 0);
        assert_eq!(step, Err(Wait::Busy), "{format:?}: hinter dem Ende");
        assert_eq!(
            status(&step),
            c_status,
            "{format:?}: Status hinter dem Ende"
        );
        assert_eq!(c_index, -1, "{format:?}: Platz hinter dem Ende");
        assert_eq!(p.r.state, State::Fatal, "{format:?}: Zustand");
        assert_eq!(p.r.error, Error::Generic, "{format:?}: Fehler");
        assert_eq!(
            p.c.get("state", 0),
            State::Fatal as u32,
            "{format:?}: C-Zustand"
        );
        assert_eq!(
            p.c.get("error", 0),
            Error::Generic as u32,
            "{format:?}: C-Fehler"
        );
        checked(&mut p, "hinter dem Ende");

        // In den MBR wird nie geschrieben
        let (c_status, c_index) = p.c.sector(0, want::WRITE, 0);
        let step = p.r.sector(0, want::WRITE, 0);
        assert_eq!(step, Err(Wait::Failed), "{format:?}: MBR schreiben");
        assert_eq!(status(&step), c_status, "{format:?}: Status MBR");
        assert_eq!(c_index, -1, "{format:?}: Platz MBR");
        checked(&mut p, "MBR schreiben");
    }
}
