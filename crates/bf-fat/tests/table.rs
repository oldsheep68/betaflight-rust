// SPDX-License-Identifier: GPL-3.0-or-later
//! Ketten in der FAT gegen das C-Original (T-1644): nächster Cluster, Setzen des Nachfolgers,
//! Suche nach freien und belegten Clustern und Füllen ganzer Ketten. `Pair::ready` startet C bis
//! zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand; jeder Schritt geht an beide
//! Seiten, dann vergleicht `check` Zustand, Zwischenspeicher und Befehle an die Karte.
mod common;
use common::*;

use bf_fat::table::{Fill, Search};

/// Status der Suche in C: 0 läuft, 1 gefunden, 2 unmöglich, 3 nichts gefunden
fn find_status(s: &Step<bool>) -> i32 {
    match s {
        Err(Wait::Busy) => 0,
        Ok(true) => 1,
        Err(Wait::Failed) => 2,
        Ok(false) => 3,
    }
}

/// Nach jedem Aufruf auf beiden Seiten: Karte voranbringen und schreiben, Rückgaben gleich,
/// dann Zustand, Zwischenspeicher und Befehle vergleichen.
fn drive(p: &mut Pair, what: &str) {
    let c = p.c.poll_card();
    let r = p.r.poll_card();
    assert_eq!(r, c, "{what}: poll_card");
    let c = p.c.flush();
    let r = p.r.flush();
    assert_eq!(r, c, "{what}: flush");
    p.check(what);
}

/// `next_cluster` auf beiden Seiten; ein Aufruf mit `Busy` wird mit gleichen Argumenten
/// wiederholt, bis er zu Ende ist. Liefert den nächsten Cluster.
fn next_cluster(p: &mut Pair, cluster: u32, what: &str) -> u32 {
    let mut c_next = 0;
    for _ in 0..1000 {
        let c_status = p.c.next_cluster(cluster, &mut c_next);
        let r_step = p.r.next_cluster(cluster);
        assert_eq!(
            status(&r_step),
            c_status,
            "{what}: Status von next_cluster({cluster})"
        );
        drive(p, what);
        match c_status {
            0 => {}
            1 => {
                assert_eq!(r_step, Ok(c_next), "{what}: next_cluster({cluster})");
                return c_next;
            }
            other => panic!("{what}: next_cluster({cluster}) misslungen ({other})"),
        }
    }
    panic!("{what}: next_cluster({cluster}) wird nicht fertig");
}

/// `set_next` auf beiden Seiten, bei `Busy` mit gleichen Argumenten wiederholt.
fn set_next(p: &mut Pair, cluster: u32, next: u32, what: &str) {
    for _ in 0..1000 {
        let c_status = p.c.set_next(cluster, next);
        let r_step = p.r.set_next(cluster, next);
        assert_eq!(
            status(&r_step),
            c_status,
            "{what}: Status von set_next({cluster}, {next:#x})"
        );
        drive(p, what);
        match c_status {
            0 => {}
            1 => return,
            other => panic!("{what}: set_next({cluster}, {next:#x}) misslungen ({other})"),
        }
    }
    panic!("{what}: set_next({cluster}, {next:#x}) wird nicht fertig");
}

/// `find_cluster` auf beiden Seiten, bei `Busy` mit gleichen Argumenten wiederholt; `cluster`
/// behält dabei auf beiden Seiten den erreichten Stand. Liefert C-Status und Clusterstand.
fn find_cluster(p: &mut Pair, search: Search, cluster: u32, limit: u32, what: &str) -> (i32, u32) {
    let mut c_cluster = cluster;
    let mut r_cluster = cluster;
    for _ in 0..1000 {
        let c_status = p.c.find_cluster(search as i32, &mut c_cluster, limit);
        let r_step = p.r.find_cluster(search, &mut r_cluster, limit);
        assert_eq!(
            find_status(&r_step),
            c_status,
            "{what}: Status der Suche {search:?} ab {cluster} vor {limit}"
        );
        assert_eq!(
            r_cluster, c_cluster,
            "{what}: Clusterstand der Suche {search:?} ab {cluster}"
        );
        drive(p, what);
        if c_status != 0 {
            return (c_status, c_cluster);
        }
    }
    panic!("{what}: Suche {search:?} ab {cluster} wird nicht fertig");
}

/// `fill` auf beiden Seiten, bei `Busy` mit gleichen Argumenten wiederholt; `start` behält
/// dabei auf beiden Seiten den erreichten Stand. Liefert den Endstand von `start`.
fn fill(p: &mut Pair, fill: Fill, start: u32, end: u32, what: &str) -> u32 {
    let mut c_start = start;
    let mut r_start = start;
    for _ in 0..1000 {
        let c_status = p.c.fill(fill as i32, &mut c_start, end);
        let r_step = p.r.fill(fill, &mut r_start, end);
        assert_eq!(
            status(&r_step),
            c_status,
            "{what}: Status von fill({fill:?}) ab {start} bis {end}"
        );
        assert_eq!(
            r_start, c_start,
            "{what}: Stand von start bei fill({fill:?}) ab {start}"
        );
        drive(p, what);
        match c_status {
            0 => {}
            1 => return c_start,
            other => panic!("{what}: fill({fill:?}) ab {start} misslungen ({other})"),
        }
    }
    panic!("{what}: fill({fill:?}) ab {start} wird nicht fertig");
}

/// Bereiche, die der Test vor dem Start mit Dateien belegt. Nur in ihnen schreiben `set_next`
/// und `fill`, damit die Karte gültig bleibt; einige beginnen und enden an den Sektorgrenzen
/// 128 und 256.
const AREAS: [(&[u8; 11], u32, u32); 3] = [
    (b"B       BIN", 128, 256),
    (b"A       BIN", 300, 900),
    (b"C       BIN", 1024, 1536),
];

/// Die Befehlsprotokolle wachsen über die Schritte stark (lange Suchen lesen viele Sektoren),
/// `check` vergleicht sie aber jeweils von vorn. Darum werden beide Protokolle nach erfolgreichem
/// Vergleich geleert: Jeder Befehl wird weiterhin verglichen, nur in Fenstern statt in der
/// ganzen Geschichte.
fn clear_logs_if_long(p: &mut Pair) {
    if p.r.card.log.len() > 4096 {
        p.c.disk_mut().log.clear();
        p.r.card.log.clear();
    }
}

/// 20000 zufällige Schritte auf beiden Seiten, danach die restlichen Änderungen schreiben und
/// die Karten vergleichen.
fn random_steps(format: Format, seed: u32, failures: u32) {
    let mut disk = format.disk(seed);
    disk.max_delay = 2;
    disk.failures = failures;
    for (name, first, end) in AREAS {
        format.occupy(&mut disk, name, first, end);
    }
    let mut p = Pair::ready(format, &disk);
    let mut rng = Rng::new(seed);
    let end = p.r.volume.end();
    let entries = p.r.volume.entries_per_sector();
    for step in 0..20_000 {
        let what = format!("{format:?} Schritt {step}, Fehler {failures}");
        match rng.next_u32() % 4 {
            0 => {
                let cluster = rng.next_u32() % end;
                next_cluster(&mut p, cluster, &what);
            }
            1 => {
                let (_, first, last) = AREAS[(rng.next_u32() % AREAS.len() as u32) as usize];
                let cluster = first + rng.next_u32() % (last - first);
                let next = rng.next_u32();
                set_next(&mut p, cluster, next, &what);
            }
            2 => {
                let search = [Search::FreeAtSectorStart, Search::Free, Search::Occupied]
                    [(rng.next_u32() % 3) as usize];
                let start = match search {
                    // Nur sektorbündige Anfänge, ein unbündiger bricht absichtlich ab
                    Search::FreeAtSectorStart => (rng.next_u32() % (end / entries)) * entries,
                    _ => rng.next_u32() % end,
                };
                let limit = start + 1 + rng.next_u32() % (end - start);
                find_cluster(&mut p, search, start, limit, &what);
            }
            _ => {
                let (_, first, last) = AREAS[(rng.next_u32() % AREAS.len() as u32) as usize];
                let start = first + rng.next_u32() % (last - first);
                let end = start + 1 + rng.next_u32() % (last - start);
                let pattern =
                    [Fill::Open, Fill::Terminated, Fill::Free][(rng.next_u32() % 3) as usize];
                fill(&mut p, pattern, start, end, &what);
            }
        }
        clear_logs_if_long(&mut p);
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
        p.check(&what);
        clear_logs_if_long(&mut p);
    }
    assert!(
        p.r.synced() && p.c.synced(),
        "{format:?}: wird nach dem Schreiben nicht synchron"
    );
    // Karte gegen das C-Original
    assert!(
        p.c.disk().sectors == p.r.card.sectors,
        "{format:?}: Karten verschieden"
    );
}

#[test]
fn random_steps_match_c() {
    for (format, seed) in [(F32, 71), (F16, 72)] {
        random_steps(format, seed, 0);
    }
}

/// Dasselbe mit einer Karte, auf der 5 % der Vorgänge misslingen.
#[test]
fn random_steps_with_failures_match_c() {
    random_steps(F16, 73, 50);
}

/// Belegt die Karte so, dass vor dem freien Bereich alles belegt ist und dahinter wieder
/// freie Cluster liegen.
fn occupy_around_free(format: Format, disk: &mut Disk) {
    if format.fat32 {
        format.occupy(disk, b"FOTO    JPG", 3, 20_096);
        format.occupy(disk, b"FILM    MP4", 20_914, 60_000);
        format.occupy(disk, b"FILM2   MP4", 60_500, format.clusters + 2);
    } else {
        format.occupy(disk, b"FOTO    JPG", 3, 2_048);
        format.occupy(disk, b"FILM    MP4", 3_000, format.clusters + 2);
    }
}

/// Suche über den freien Bereich hinweg (F-112): kurz davor beginnen, mit dem Sektor am Anfang
/// des Bereichs schon im Zwischenspeicher (vorher `next_cluster(first)`) und ohne.
#[test]
fn search_across_the_free_area() {
    for (format, seed) in [(F32, 81), (F16, 82)] {
        for cached in [false, true] {
            let mut disk = format.disk(seed);
            disk.max_delay = 2;
            occupy_around_free(format, &mut disk);
            let mut p = Pair::ready(format, &disk);
            let what = format!("{format:?} Suche über den freien Bereich, cached {cached}");
            let first = p.r.files[FREE].first;
            let size = p.r.files[FREE].size;
            assert!(size > 0, "{what}: kein freier Bereich");
            let entries = p.r.volume.entries_per_sector();
            assert!(
                first.is_multiple_of(entries),
                "{what}: Anfang {first} nicht sektorbündig"
            );
            // Die C-Seite sieht denselben Bereich
            assert_eq!(
                p.c.get("file.first", FREE as i32),
                first,
                "{what}: C-Anfang"
            );
            assert_eq!(p.c.get("file.size", FREE as i32), size, "{what}: C-Grösse");
            if cached {
                // Den Sektor am Anfang des Bereichs vorher in den Zwischenspeicher legen
                next_cluster(&mut p, first, &what);
                let physical = p.r.volume.fat_sector(p.r.volume.fat_position(first).0);
                assert!(
                    p.r.cached(physical)
                        .is_some_and(|i| p.r.cache[i].state == Block::InSync),
                    "{what}: Sektor {physical} nicht zwischengespeichert"
                );
            }
            // Kurz vor dem Bereich beginnen, vor dem Limit das ganze Volume suchen
            let start = first - 8;
            let limit = p.r.volume.end();
            let (found_status, found) = find_cluster(&mut p, Search::Free, start, limit, &what);
            assert_eq!(found_status, 1, "{what}: nichts gefunden");
            // Hinter dem übersprungenen Bereich liegt wieder freier Platz
            let bytes = p.r.volume.cluster_bytes();
            let after = first + size.wrapping_add(bytes).wrapping_sub(1) / bytes;
            assert_eq!(found, after, "{what}: gefundener Cluster");
        }
    }
}

/// `FreeAtSectorStart` mit einem Cluster mitten im Sektor: `Failed`, danach `State::Fatal`
/// auf beiden Seiten.
#[test]
fn free_at_sector_start_needs_alignment() {
    for (format, seed) in [(F32, 91), (F16, 92)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Ausrichtung");
        let entries = p.r.volume.entries_per_sector();
        let limit = p.r.volume.end();
        // Mitten im Sektor: die Suche muss mit `Failed` abbrechen
        let cluster = entries + 1;
        let mut c_cluster = cluster;
        let mut r_cluster = cluster;
        let c_status =
            p.c.find_cluster(Search::FreeAtSectorStart as i32, &mut c_cluster, limit);
        let r_step =
            p.r.find_cluster(Search::FreeAtSectorStart, &mut r_cluster, limit);
        assert_eq!(c_status, 2, "{what}: C-Status");
        assert_eq!(find_status(&r_step), 2, "{what}: Rust-Status");
        assert_eq!(c_cluster, cluster, "{what}: C-Cluster verändert");
        assert_eq!(r_cluster, cluster, "{what}: Cluster verändert");
        drive(&mut p, &what);
        assert_eq!(p.r.state, State::Fatal, "{what}: Rust-Zustand");
        assert_eq!(p.r.error, Error::Generic, "{what}: Rust-Fehler");
        assert_eq!(
            p.c.get("state", 0),
            State::Fatal as u32,
            "{what}: C-Zustand"
        );
        assert_eq!(
            p.c.get("error", 0),
            Error::Generic as u32,
            "{what}: C-Fehler"
        );
    }
}

/// Ohne C: nach `fill(Terminated)` über drei Sektoren und Schreiben auf die Karte liefert
/// `chain` genau die Folge.
#[test]
fn fill_terminated_chain() {
    let format = F32;
    let disk = format.disk(101);
    let mut p = Pair::ready(format, &disk);
    let entries = p.r.volume.entries_per_sector();
    assert!(p.r.files[FREE].size > 0, "kein freier Bereich");
    // Drei ganze Sektoren im freien Bereich
    let start = p.r.files[FREE].first + entries;
    let end = start + 3 * entries;
    let mut at = start;
    for _ in 0..1000 {
        match p.r.fill(Fill::Terminated, &mut at, end) {
            Ok(()) => break,
            Err(Wait::Busy) => {
                p.r.poll_card();
                p.r.flush();
            }
            Err(Wait::Failed) => panic!("fill misslungen"),
        }
    }
    assert_eq!(at, end, "fill nicht zu Ende");
    // Auf die Karte schreiben
    for _ in 0..1000 {
        if p.r.synced() {
            break;
        }
        p.r.flush();
        p.r.poll_card();
    }
    assert!(p.r.synced(), "wird nicht synchron");
    // Die Kette ist genau die Folge
    let chain = format.chain(&p.r.card, start).expect("Kette gültig");
    let want: Vec<u32> = (start..end).collect();
    assert_eq!(chain, want, "Kette ab {start}");
}

/// Limit vor dem Start: Die Suchschleife läuft nicht, `cluster` wird auf das Limit gesetzt.
/// Die Zufallstests erreichen das nicht, dort ist das Limit immer hinter dem Start.
#[test]
fn limit_before_start_matches_c() {
    for (format, seed) in [(F32, 111), (F16, 112)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Limit vor Start");
        let entries = p.r.volume.entries_per_sector();
        for search in [Search::Free, Search::Occupied] {
            let (status, at) = find_cluster(&mut p, search, 100, 50, &what);
            assert_eq!((status, at), (3, 50), "{what}: {search:?}");
        }
        // Sektorbündiger Anfang mit Limit vor dem Start: ebenfalls nichts gefunden
        let (status, at) = find_cluster(&mut p, Search::FreeAtSectorStart, entries, 50, &what);
        assert_eq!((status, at), (3, 50), "{what}: FreeAtSectorStart");
    }
}

/// Bei unbündigem `FreeAtSectorStart` greift die Ausrichtung vor der Schleife, also auch dann,
/// wenn das Limit vor dem Start liegt: `Failed` statt «nichts gefunden».
#[test]
fn misaligned_start_with_limit_before_start_matches_c() {
    for (format, seed) in [(F32, 113), (F16, 114)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} unbündig mit Limit vor Start");
        let entries = p.r.volume.entries_per_sector();
        let start = entries + 1;
        let (status, at) = find_cluster(&mut p, Search::FreeAtSectorStart, start, 50, &what);
        assert_eq!((status, at), (2, start), "{what}");
        assert_eq!(p.r.state, State::Fatal, "{what}: Rust-Zustand");
        assert_eq!(p.r.error, Error::Generic, "{what}: Rust-Fehler");
        assert_eq!(
            p.c.get("state", 0),
            State::Fatal as u32,
            "{what}: C-Zustand"
        );
    }
}

/// Füllen ohne Bereich: ein leerer oder umgekehrter Bereich ist sofort fertig, ohne dass ein
/// Befehl an die Karte geht. Die Zufallstests füllen immer einen echten Bereich.
#[test]
fn fill_without_range_matches_c() {
    for (format, seed) in [(F32, 115), (F16, 116)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Füllen ohne Bereich");
        for pattern in [Fill::Open, Fill::Terminated, Fill::Free] {
            let at = fill(&mut p, pattern, 400, 400, &what);
            assert_eq!(at, 400, "{what}: {pattern:?} mit leerem Bereich");
        }
        let at = fill(&mut p, Fill::Open, 400, 300, &what);
        assert_eq!(at, 400, "{what}: Ende vor Start");
    }
}

/// Suche genau am Anfang des freien Bereichs mit den übrigen Sucharten: `Occupied` (der Sprung
/// über den Bereich gilt für jede Suchart) und `FreeAtSectorStart` (Sprung mit Ausrichtung auf
/// den Sektoranfang). Die Zufallstests starten nie genau am Anfang des Bereichs.
#[test]
fn search_at_free_area_start_matches_c() {
    for (format, seed) in [(F32, 117), (F16, 118)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        occupy_around_free(format, &mut disk);
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Suche am Anfang des freien Bereichs");
        let first = p.r.files[FREE].first;
        let size = p.r.files[FREE].size;
        let entries = p.r.volume.entries_per_sector();
        let limit = p.r.volume.end();
        let bytes = p.r.volume.cluster_bytes();
        let after = first + size.wrapping_add(bytes).wrapping_sub(1) / bytes;
        assert!(
            first.is_multiple_of(entries),
            "{what}: Anfang {first} unbündig"
        );
        // Belegt ab dem Anfang des Bereichs: überspringen, dann ab dahinter weitersuchen
        let (status, found) = find_cluster(&mut p, Search::Occupied, first, limit, &what);
        assert_eq!(status, 1, "{what}: Occupied findet nichts");
        assert!(found >= after, "{what}: Occupied fand {found} vor {after}");
        // Frei am Sektoranfang ab dem Anfang des Bereichs: Sprung mit Sektorausrichtung
        let (status, found) = find_cluster(&mut p, Search::FreeAtSectorStart, first, limit, &what);
        assert_ne!(status, 2, "{what}: FreeAtSectorStart misslungen");
        if status == 1 {
            assert!(
                found >= after,
                "{what}: FreeAtSectorStart fand {found} vor {after}"
            );
            assert!(
                found.is_multiple_of(entries),
                "{what}: FreeAtSectorStart fand {found} unbündig"
            );
        }
    }
}
