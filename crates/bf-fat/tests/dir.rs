// SPDX-License-Identifier: GPL-3.0-or-later
//! Ordner durchsuchen und verlängern gegen das C-Original (T-1650): Einträge mit `find_next`
//! durchgehen, freie Plätze mit `allocate_entry` finden und Ordner mit `extend` um einen Cluster
//! verlängern. `Pair::ready` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte
//! und Zustand; jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `check`
//! Zustand, Zwischenspeicher und Befehle an die Karte.
mod common;
use common::*;

/// Nach jedem Schritt auf beiden Seiten: Karte voranbringen und schreiben, Rückgaben gleich,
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

/// Die Befehlsprotokolle nach erfolgreichem Vergleich leeren, damit sie nicht überlaufen.
fn clear_logs_if_long(p: &mut Pair) {
    if p.r.card.log.len() > 4096 {
        p.c.disk_mut().log.clear();
        p.r.card.log.clear();
    }
}

/// Schreibt alle Änderungen auf beiden Seiten auf die Karte, bis beide synchron sind.
fn flush_all(p: &mut Pair, what: &str) {
    for runde in 0..100_000 {
        if p.r.synced() && p.c.synced() {
            return;
        }
        let what = format!("{what} Spülung {runde}");
        let c = p.c.flush();
        let r = p.r.flush();
        assert_eq!(r, c, "{what}: flush");
        let c = p.c.poll_card();
        let r = p.r.poll_card();
        assert_eq!(r, c, "{what}: poll_card");
        p.check(&what);
        clear_logs_if_long(p);
    }
    panic!("{what}: wird nicht synchron");
}

/// Finder auf beiden Seiten gleich?
fn same_finder(c: &CFinder, r: &EntryPos) -> bool {
    c.sector == r.sector && c.index == r.index
}

/// Setzt eine laufende Verlängerung am aktuellen Ordner auf beiden Seiten fort (C: `proceed`,
/// Rust: `extend_continue`) und vergleicht danach.
fn proceed_extend(p: &mut Pair, what: &str) {
    let c_op = p.c.get("file.op", CWD as i32);
    assert!(
        c_op == 0 || c_op == 9,
        "{what}: unerwartete Operation {c_op}"
    );
    if c_op == 9 {
        p.c.proceed(CWD as i32);
        assert!(
            matches!(p.r.files[CWD].op, Op::Extend(_)),
            "{what}: Rust ohne laufende Verlängerung"
        );
        // C gibt bei proceed keinen Status zurück; der Vergleich folgt über den Zustand
        let _ = p.r.extend_continue(CWD);
        p.check(what);
    }
}

/// Ruft `allocate_entry` auf beiden Seiten, bis es fertig ist; treibt dazwischen die Karte und
/// eine laufende Verlängerung voran. Liefert den Platz oder `None` bei Fehlschlag. Bei Erfolg
/// wird nicht gespült: der Platz ist eben als geändert markiert, der Aufrufer schreibt den
/// Eintrag zuerst hinein.
fn allocate_and_drive(
    p: &mut Pair,
    cf: &mut CFinder,
    rf: &mut EntryPos,
    what: &str,
) -> Option<(usize, usize)> {
    for _ in 0..100_000 {
        let c_status = p.c.allocate_entry(CWD as i32, cf);
        let r_step = p.r.allocate_entry(CWD, rf);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        assert!(same_finder(cf, rf), "{what}: Finder");
        match c_status {
            1 => {
                p.check(what);
                let Ok(pos) = r_step else {
                    panic!("{what}: Rust meldet bei Status 1 nicht Ok");
                };
                return Some(pos);
            }
            2 => {
                p.check(what);
                assert!(
                    matches!(r_step, Err(Wait::Failed)),
                    "{what}: Rust meldet bei Status 2 nicht Failed"
                );
                return None;
            }
            0 => {
                drive(p, what);
                proceed_extend(p, what);
            }
            other => panic!("{what}: unbekannter Status {other}"),
        }
        clear_logs_if_long(p);
    }
    panic!("{what}: wird nicht fertig");
}

/// Schreibt denselben Eintrag auf beiden Seiten in den eben vergebenen Platz. Der Platz ist
/// noch als geändert markiert, darum wird er mit dem nächsten Spülen auf die Karte kommen.
fn write_entry(p: &mut Pair, platz: usize, anfang: usize, entry: &[u8; 32], what: &str) {
    p.r.data[platz][anfang..anfang + 32].copy_from_slice(entry);
    p.c.data(platz)[anfang..anfang + 32].copy_from_slice(entry);
    p.check(what);
}

/// Startet `extend` auf beiden Seiten und treibt es mit `proceed` beziehungsweise
/// `extend_continue` bis zum Ende. Liefert den Rust-Schritt.
fn extend_and_drive(p: &mut Pair, parent: u32, what: &str) -> Step {
    // C erhält -1 (NULL) als übergeordneten Ordner, Rust den Cluster 0
    let c_status = p.c.extend(CWD as i32, -1);
    let r_step = p.r.extend(CWD, parent);
    assert_eq!(status(&r_step), c_status, "{what}: Status von extend");
    drive(p, what);
    let mut step = r_step;
    for _ in 0..100_000 {
        match step {
            Err(Wait::Busy) => {}
            Ok(()) | Err(Wait::Failed) => {
                // Rust ist fertig; C muss es in demselben Schritt auch gewesen sein
                assert_eq!(p.c.get("file.op", CWD as i32), 0, "{what}: C läuft noch");
                assert!(
                    !matches!(p.r.files[CWD].op, Op::Extend(_)),
                    "{what}: Rust op nicht aufgeräumt"
                );
                return step;
            }
        }
        assert_eq!(
            p.c.get("file.op", CWD as i32),
            9,
            "{what}: C ohne laufende Verlängerung"
        );
        p.c.proceed(CWD as i32);
        step = p.r.extend_continue(CWD);
        drive(p, what);
        clear_logs_if_long(p);
    }
    panic!("{what}: Verlängerung wird nicht fertig");
}

/// Legt `n` Dateien im Stammordner direkt auf der Karte an (ohne C): F32 bekommt eine
/// Clusterkette ab Cluster 2, F16 füllt die 32 Sektoren hinter den FATs. Genug Platz bleibt für
/// FREESPAC.E, das C beim Start anlegt. Liefert die Zahl der Ordnerplätze.
fn fill_root(format: Format, disk: &mut Disk, n: usize) -> usize {
    let per_cluster = (format.sectors_per_cluster * format::ENTRIES as u32) as usize;
    let sectors: Vec<u32> = if format.fat32 {
        // So viele Cluster, dass n Dateien und FREESPAC.E Platz haben
        let clusters = (n + 1).div_ceil(per_cluster).max(1) as u32;
        for c in 2..2 + clusters {
            let next = if c + 1 == 2 + clusters {
                0x0FFF_FFFF
            } else {
                c + 1
            };
            format.set(disk, c, next);
        }
        (0..clusters)
            .flat_map(|c| {
                let start = format.cluster_sector(2 + c);
                start..start + format.sectors_per_cluster
            })
            .collect()
    } else {
        // Der Stammordner bei FAT16 liegt fest hinter den FATs
        assert!(n < 512, "F16-Stammordner fasst 512 Einträge");
        (format.data_start() - 32..format.data_start()).collect()
    };
    for (i, sector) in sectors.iter().enumerate() {
        let mut s = disk.sector(*sector);
        for slot in 0..format::ENTRIES as usize {
            let at = i * format::ENTRIES as usize + slot;
            if at >= n {
                break;
            }
            let e = &mut s[slot * 32..slot * 32 + 32];
            e[..8].copy_from_slice(format!("F{at:07}").as_bytes());
            e[8..11].copy_from_slice(b"BIN");
            e[11] = format::attrib::ARCHIVE;
        }
        disk.sectors.insert(*sector, s);
    }
    sectors.len() * format::ENTRIES as usize
}

/// Stammordner mit 0, 15, 16, 17 und 600 Dateien (F16 höchstens 512 Einträge): alle Einträge
/// mit `find_next` durchgehen, mit verzögerter Karte; Einträge, Finder und Zustand gleich C.
#[test]
fn walk_root_with_many_files() {
    for (format, seed, counts) in [
        (F32, 201, &[0, 15, 16, 17, 600][..]),
        (F16, 202, &[0, 15, 16, 17, 511][..]),
    ] {
        for &n in counts {
            let mut disk = format.disk(seed + n as u32);
            disk.max_delay = 3;
            let slots = fill_root(format, &mut disk, n);
            let mut p = Pair::ready(format, &disk);
            let what = format!("{format:?} {n} Dateien");
            let mut cf = p.c.find_first(CWD as i32);
            let mut rf = EntryPos::default();
            p.r.find_first(CWD, &mut rf);
            assert!(same_finder(&cf, &rf), "{what}: Finder nach find_first");
            drive(&mut p, &what);
            let mut count = 0usize;
            loop {
                let (c_status, c_entry) = p.c.find_next(CWD as i32, &mut cf);
                let r_step = p.r.find_next(CWD, &mut rf);
                assert_eq!(
                    status(&r_step),
                    c_status,
                    "{what}: Status bei Eintrag {count}"
                );
                assert!(same_finder(&cf, &rf), "{what}: Finder bei Eintrag {count}");
                let done = match (&r_step, c_entry.as_ref()) {
                    (Ok(Some((platz, anfang))), Some(c_bytes)) => {
                        assert_eq!(
                            &p.r.data[*platz][*anfang..*anfang + 32],
                            &c_bytes[..],
                            "{what}: Eintrag {count}"
                        );
                        count += 1;
                        false
                    }
                    (Ok(None), None) => true,
                    (Err(Wait::Busy), None) => false,
                    (Ok(Some(_)), None) => panic!("{what}: C am Ende, Rust nicht"),
                    (Ok(None), Some(_)) => panic!("{what}: Rust am Ende, C nicht"),
                    (Err(Wait::Failed), _) => panic!("{what}: find_next misslungen"),
                    (Err(Wait::Busy), Some(_)) => {
                        panic!("{what}: C liefert bei Busy einen Eintrag")
                    }
                };
                if done {
                    break;
                }
                drive(&mut p, &what);
                clear_logs_if_long(&mut p);
                assert!(count <= slots, "{what}: mehr Einträge als Plätze");
            }
            assert_eq!(count, slots, "{what}: Zahl der Einträge");
            p.c.find_last(CWD as i32);
            p.r.find_last(CWD);
            drive(&mut p, &what);
            flush_all(&mut p, &what);
            p.check_disks(&what);
        }
    }
}

/// 700-mal `allocate_entry` mit anschließendem Schreiben desselben Eintrags auf beiden Seiten:
/// FAT32 wächst über `extend`, FAT16 misslingt am Ende (512 Plätze abzüglich FREESPAC.E).
#[test]
fn allocate_entries_until_full() {
    for (format, seed) in [(F32, 211), (F16, 212)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} vergeben");
        let mut cf = p.c.find_first(CWD as i32);
        let mut rf = EntryPos::default();
        p.r.find_first(CWD, &mut rf);
        assert!(same_finder(&cf, &rf), "{what}: Finder nach find_first");
        drive(&mut p, &what);
        let mut allocated = 0usize;
        let mut failed = false;
        for i in 0..700 {
            let what = format!("{what} Eintrag {i}");
            let Some((platz, anfang)) = allocate_and_drive(&mut p, &mut cf, &mut rf, &what) else {
                failed = true;
                break;
            };
            assert_eq!(anfang, rf.index as usize * 32, "{what}: Anfang im Sektor");
            assert_eq!(
                p.r.cache[platz].sector, rf.sector,
                "{what}: Sektor im Platz"
            );
            let name = format::short_name(&format!("L{i:07}.BFL"));
            let entry = format::new_entry(&name, format::attrib::ARCHIVE, format::DEFAULT_STAMP);
            write_entry(&mut p, platz, anfang, &entry, &what);
            drive(&mut p, &what);
            allocated += 1;
            clear_logs_if_long(&mut p);
        }
        if format.fat32 {
            assert!(!failed, "{what}: FAT32 muss wachsen");
            assert_eq!(allocated, 700, "{what}: Zahl der Einträge");
        } else {
            assert!(failed, "{what}: FAT16 muss am Ende misslingen");
            assert_eq!(allocated, 511, "{what}: 512 Plätze abzüglich FREESPAC.E");
        }
        flush_all(&mut p, &what);
        let found = p.check_disks(&what);
        assert_eq!(found.len(), allocated + 1, "{what}: Dateien auf der Karte");
    }
}

/// Mitten in der Vergaberunde einen Eintrag löschen (erstes Byte 0xE5): bei der nächsten Suche
/// ab dem Anfang ist der gelöschte Platz der erste freie.
#[test]
fn deleted_entry_is_reused() {
    for (format, seed) in [(F32, 221), (F16, 222)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} löschen");
        let mut cf = p.c.find_first(CWD as i32);
        let mut rf = EntryPos::default();
        p.r.find_first(CWD, &mut rf);
        drive(&mut p, &what);
        let mut deleted = None;
        for i in 0..3 {
            let what = format!("{what} Eintrag {i}");
            let (platz, anfang) =
                allocate_and_drive(&mut p, &mut cf, &mut rf, &what).expect("freier Platz");
            let name = format::short_name(&format!("L{i:07}.BFL"));
            let entry = format::new_entry(&name, format::attrib::ARCHIVE, format::DEFAULT_STAMP);
            write_entry(&mut p, platz, anfang, &entry, &what);
            if i == 1 {
                // Löschen, bevor der Sektor gespült wird: erstes Byte 0xE5 auf beiden Seiten
                p.r.data[platz][anfang] = 0xE5;
                p.c.data(platz)[anfang] = 0xE5;
                p.check(&what);
                deleted = Some((rf.sector, rf.index));
            }
            drive(&mut p, &what);
        }
        // Neue Suche ab dem Anfang: der gelöschte Platz muss zuerst gefunden werden
        let mut cf = p.c.find_first(CWD as i32);
        let mut rf = EntryPos::default();
        p.r.find_first(CWD, &mut rf);
        drive(&mut p, &what);
        let what = format!("{what} neusuchen");
        let (platz, anfang) =
            allocate_and_drive(&mut p, &mut cf, &mut rf, &what).expect("gelöschter Platz");
        let (sector, index) = deleted.expect("Eintrag gelöscht");
        assert_eq!(
            (rf.sector, rf.index),
            (sector, index),
            "{what}: der gelöschte Platz wird zuerst gefunden"
        );
        assert_eq!(anfang, index as usize * 32, "{what}: Anfang im Sektor");
        assert_eq!(p.r.cache[platz].sector, sector, "{what}: Sektor im Platz");
        let name = format::short_name("L0000001.BFL");
        let entry = format::new_entry(&name, format::attrib::ARCHIVE, format::DEFAULT_STAMP);
        write_entry(&mut p, platz, anfang, &entry, &what);
        drive(&mut p, &what);
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Neuer Unterordner: C legt `logs` an und wechselt hinein, Rust übernimmt den Zustand; dann
/// verlängert `extend` den noch clusterlosen Ordner. Der erste Sektor des neuen Clusters enthält
/// `.` und `..`, alle übrigen Sektoren sind null. Auch mit 64 Sektoren je Cluster.
#[test]
fn extend_new_subdirectory_writes_dot_entries() {
    for (format, seed) in [(F32, 231), (F32_BIG, 232)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Unterordner");
        // C legt den Ordner an und polls, bis es fertig ist
        let handle = p.c.mkdir("logs");
        assert!(handle >= 0, "{what}: kein Griff frei");
        for _ in 0..1_000_000 {
            if p.c.opened(handle) != 0 {
                break;
            }
            p.c.poll();
        }
        assert_eq!(p.c.opened(handle), 1, "{what}: mkdir misslungen");
        for _ in 0..1_000_000 {
            if p.c.get("file.op", CWD as i32) == 0 && p.c.synced() {
                break;
            }
            p.c.poll();
        }
        assert!(p.c.chdir(handle), "{what}: chdir misslungen");
        p.take_over();
        // Der aktuelle Ordner ist der neue, noch ohne eigenen Cluster
        assert_eq!(
            p.r.files[CWD].kind,
            Kind::Directory,
            "{what}: Art des Ordners"
        );
        assert_eq!(p.r.files[CWD].first, 0, "{what}: noch kein Cluster");
        assert_eq!(p.r.files[CWD].cursor, 0, "{what}: Zeiger am Anfang");
        assert!(p.r.files[CWD].entry.sector != 0, "{what}: eigener Eintrag");
        assert!(p.r.at_end(CWD), "{what}: Zeiger am Ende");
        // Verlängern auf beiden Seiten; C bekommt NULL als Elternordner, Rust den Cluster 0
        let step = extend_and_drive(&mut p, 0, &what);
        assert_eq!(step, Ok(()), "{what}: Verlängerung misslungen");
        flush_all(&mut p, &what);
        p.check_disks(&what);
        // Der neue Cluster: erster Sektor mit "." und "..", Rest null
        let first = p.r.files[CWD].first;
        assert!(
            first >= format::FIRST_CLUSTER,
            "{what}: kein Cluster vergeben"
        );
        let start = format.cluster_sector(first);
        let sector0 = p.r.card.sector(start);
        assert_eq!(&sector0[0..11], b".          ", "{what}: Name von '.'");
        assert_eq!(
            sector0[11],
            format::attrib::DIRECTORY,
            "{what}: Attribut von '.'"
        );
        assert_eq!(
            u32::from(u16::from_le_bytes([sector0[20], sector0[21]])) << 16
                | u32::from(u16::from_le_bytes([sector0[26], sector0[27]])),
            first,
            "{what}: '.' zeigt auf den eigenen Cluster"
        );
        assert_eq!(&sector0[32..43], b"..         ", "{what}: Name von '..'");
        assert_eq!(
            sector0[43],
            format::attrib::DIRECTORY,
            "{what}: Attribut von '..'"
        );
        assert_eq!(
            u32::from(u16::from_le_bytes([sector0[52], sector0[53]])) << 16
                | u32::from(u16::from_le_bytes([sector0[58], sector0[59]])),
            0,
            "{what}: '..' zeigt auf den Eltern-Cluster 0 wie in C bei NULL"
        );
        assert!(
            sector0[64..].iter().all(|&b| b == 0),
            "{what}: Rest des ersten Sektors nicht null"
        );
        for s in 1..format.sectors_per_cluster {
            assert!(
                p.r.card.sector(start + s).iter().all(|&b| b == 0),
                "{what}: Sektor {s} des Clusters nicht null"
            );
        }
    }
}

/// Ordner-Nummern ausserhalb von `files` dürfen nicht abbrechen und keine Befehle auslösen.
#[test]
fn out_of_range_folder_numbers_are_graceful() {
    let format = F32;
    let disk = format.disk(241);
    let mut p = Pair::ready(format, &disk);
    let mut f = EntryPos::default();
    p.r.find_first(99, &mut f);
    assert_eq!(f.index, -1, "find_first stellt den Finder");
    assert_eq!(
        p.r.find_next(99, &mut f),
        Ok(None),
        "find_next am leeren Ordner"
    );
    p.r.find_last(99);
    assert_eq!(p.r.extend(99, 0), Err(Wait::Failed), "extend");
    assert_eq!(
        p.r.extend_continue(99),
        Err(Wait::Failed),
        "extend_continue"
    );
    assert_eq!(
        p.r.allocate_entry(99, &mut f),
        Err(Wait::Failed),
        "allocate_entry"
    );
    assert!(
        p.r.card.log.is_empty(),
        "keine Befehle für ungültige Ordner-Nummern"
    );
}

/// Verlängerung mit echtem Elternordner statt NULL: C bekommt den Stammordner als Elterndatei,
/// Rust dessen Cluster (bei FAT32 ungleich 0). Der Eintrag ".." muss auf den Eltern-Cluster
/// zeigen; die anderen Tests prüfen nur den Eltern-Cluster 0 wie bei NULL.
#[test]
fn extend_with_real_parent_writes_dotdot_to_parent_cluster() {
    for (format, seed) in [(F32, 251), (F32_BIG, 252)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Elterncluster");
        // C legt den Ordner an, ohne hineinzuwechseln; Rust übernimmt danach den Zustand
        let handle = p.c.mkdir("logs");
        assert!(handle >= 0, "{what}: kein Griff frei");
        for _ in 0..1_000_000 {
            if p.c.opened(handle) != 0 {
                break;
            }
            p.c.poll();
        }
        assert_eq!(p.c.opened(handle), 1, "{what}: mkdir misslungen");
        for _ in 0..1_000_000 {
            if p.c.get("file.op", handle) == 0 && p.c.synced() {
                break;
            }
            p.c.poll();
        }
        p.take_over();
        let slot = handle as usize;
        // Der neue Ordner ist ein offener Griff, noch ohne eigenen Cluster, mit Eintrag im Stamm
        assert_eq!(
            p.r.files[slot].kind,
            Kind::Directory,
            "{what}: Art des Ordners"
        );
        assert_eq!(p.r.files[slot].first, 0, "{what}: noch kein Cluster");
        assert_eq!(p.r.files[slot].cursor, 0, "{what}: Zeiger am Anfang");
        assert!(p.r.files[slot].entry.sector != 0, "{what}: eigener Eintrag");
        assert!(p.r.at_end(slot), "{what}: Zeiger am Ende");
        // Der Stammordner bleibt der aktuelle Ordner und dient als Elternordner
        let parent = p.r.files[CWD].first;
        assert!(parent != 0, "{what}: Stammordner ohne Cluster");
        // Verlängern auf beiden Seiten; C bekommt den Stammordner (Griff 3) als Elterndatei
        let c_status = p.c.extend(handle, CWD as i32);
        let mut step = p.r.extend(slot, parent);
        assert_eq!(status(&step), c_status, "{what}: Status von extend");
        drive(&mut p, &what);
        for _ in 0..100_000 {
            match step {
                Err(Wait::Busy) => {}
                Ok(()) | Err(Wait::Failed) => {
                    // Rust ist fertig; C muss es in demselben Schritt auch gewesen sein
                    assert_eq!(p.c.get("file.op", handle), 0, "{what}: C läuft noch");
                    assert!(
                        !matches!(p.r.files[slot].op, Op::Extend(_)),
                        "{what}: Rust op nicht aufgeräumt"
                    );
                    break;
                }
            }
            assert_eq!(
                p.c.get("file.op", handle),
                9,
                "{what}: C ohne laufende Verlängerung"
            );
            p.c.proceed(handle);
            step = p.r.extend_continue(slot);
            drive(&mut p, &what);
            clear_logs_if_long(&mut p);
        }
        assert_eq!(step, Ok(()), "{what}: Verlängerung misslungen");
        flush_all(&mut p, &what);
        p.check_disks(&what);
        // Der neue Cluster: "." zeigt auf sich selbst, ".." auf den Eltern-Cluster
        let first = p.r.files[slot].first;
        assert!(
            first >= format::FIRST_CLUSTER,
            "{what}: kein Cluster vergeben"
        );
        let start = format.cluster_sector(first);
        let sector0 = p.r.card.sector(start);
        assert_eq!(&sector0[0..11], b".          ", "{what}: Name von '.'");
        assert_eq!(
            sector0[11],
            format::attrib::DIRECTORY,
            "{what}: Attribut von '.'"
        );
        assert_eq!(
            u32::from(u16::from_le_bytes([sector0[20], sector0[21]])) << 16
                | u32::from(u16::from_le_bytes([sector0[26], sector0[27]])),
            first,
            "{what}: '.' zeigt auf den eigenen Cluster"
        );
        assert_eq!(&sector0[32..43], b"..         ", "{what}: Name von '..'");
        assert_eq!(
            sector0[43],
            format::attrib::DIRECTORY,
            "{what}: Attribut von '..'"
        );
        assert_eq!(
            u32::from(u16::from_le_bytes([sector0[52], sector0[53]])) << 16
                | u32::from(u16::from_le_bytes([sector0[58], sector0[59]])),
            parent,
            "{what}: '..' zeigt auf den Eltern-Cluster"
        );
        assert!(
            sector0[64..].iter().all(|&b| b == 0),
            "{what}: Rest des ersten Sektors nicht null"
        );
        for s in 1..format.sectors_per_cluster {
            assert!(
                p.r.card.sector(start + s).iter().all(|&b| b == 0),
                "{what}: Sektor {s} des Clusters nicht null"
            );
        }
    }
}
