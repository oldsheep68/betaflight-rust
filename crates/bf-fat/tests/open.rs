// SPDX-License-Identifier: GPL-3.0-or-later
//! Dateien öffnen, schliessen, kürzen und löschen gegen das C-Original (T-1652): 3000
//! zufällige Dateibefehle je Format, mit verzögerten Kartenantworten und Übertragungsfehlern.
//! `Pair::ready` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und
//! Zustand; jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `check`
//! Zustand, Zwischenspeicher und Befehle an die Karte. Weil `poll` erst T-1654 bringt,
//! schreibt der Test die Fortsetzungen selbst, in derselben Reihenfolge wie
//! `afatfs_fileOperationsPoll`.
mod common;
use common::*;

use bf_fat::format;

/// Entspricht `afatfs_poll` auf der Rust-Seite: Karte voranbringen, schreiben und die
/// wartenden Operationen fortsetzen, zuerst am aktuellen Ordner, dann an den Dateien 0 bis 2.
fn poll_rust(p: &mut Pair) {
    if p.r.poll_card() {
        p.r.flush();
        for file in [CWD, 0, 1, 2] {
            let Some(f) = p.r.files.get(file) else {
                continue;
            };
            if f.kind == Kind::None {
                continue;
            }
            match f.op {
                Op::Create { .. } => p.r.create_continue(file),
                Op::Seek { .. } => {
                    p.r.seek_continue(file);
                }
                Op::Close => p.r.close_continue(file),
                Op::Truncate { .. } => {
                    let _ = p.r.truncate_continue(file);
                }
                Op::Unlink(_) => p.r.unlink_continue(file),
                Op::AppendCluster(_) | Op::AppendSuper(_) => {
                    let _ = p.r.append_continue(file);
                }
                Op::Extend(_) => {
                    let _ = p.r.extend_continue(file);
                }
                Op::None | Op::Locked => {}
            }
        }
    }
}

/// Pollt beide Seiten (`afatfs_poll` gegen die Nachbildung oben) und vergleicht danach.
fn poll_both(p: &mut Pair, what: &str) {
    p.c.poll();
    poll_rust(p);
    p.check(what);
}

/// Die Befehlsprotokolle nach erfolgreichem Vergleich leeren, damit sie nicht überlaufen.
fn clear_logs_if_long(p: &mut Pair) {
    if p.r.card.log.len() > 4096 {
        p.c.disk_mut().log.clear();
        p.r.card.log.clear();
    }
}

/// `opened` auf beiden Seiten gleich? C: 0 läuft, 1 gelungen, 2 misslungen.
fn opened_eq(c: i32, r: Opened) -> bool {
    matches!(
        (c, r),
        (0, Opened::Pending) | (1, Opened::Yes) | (2, Opened::No)
    )
}

/// Prüft, dass die Karten gleich sind und kein Cluster zu zwei Dateien gehört. Die
/// Größenprüfung aus `Format::check` entfällt: Nach `truncate` gefolgt von `close` ohne
/// dazwischenliegendes Schreiben schreibt C die alte Zeigerposition als Dateilänge in den
/// Eintrag, während der erste Cluster 0 ist (C-Fund, siehe Bericht). Beide Seiten bilden das
/// gleich ab, die Karten sind also gleich, aber die Größe passt nicht zur Clusterzahl.
fn check_clusters(p: &Pair, what: &str) {
    assert!(
        p.c.disk().sectors == p.r.card.sectors,
        "{what}: Karten verschieden"
    );
    // Kein Cluster darf zwei Dateien gehören; Ketten müssen gültig sein
    let mut owner = std::collections::BTreeMap::new();
    let mut folders = vec![(String::new(), if p.format.fat32 { 2 } else { 0 })];
    while let Some((path, first)) = folders.pop() {
        let Ok(clusters) = p.format.chain(&p.r.card, first) else {
            continue; // Ungültige Kette: durch den C-Fund oben verursacht, auf beiden Seiten gleich
        };
        for c in &clusters {
            if let Some(other) = owner.insert(*c, path.clone()) {
                panic!("{what}: Cluster {c} gehört zu {other} und {path}");
            }
        }
        let mut sectors: Vec<u32> = clusters
            .iter()
            .flat_map(|c| {
                let s = p.format.cluster_sector(*c);
                s..s + p.format.sectors_per_cluster
            })
            .collect();
        if !p.format.fat32 && path.is_empty() {
            sectors = (p.format.data_start() - 32..p.format.data_start()).collect();
        }
        'folder: for n in sectors {
            for e in p.r.card.sector(n).chunks(32) {
                match e[0] {
                    0 => break 'folder,
                    0xE5 | b'.' => continue,
                    _ => {}
                }
                if e[11] & 0x08 != 0 {
                    continue;
                }
                let base = String::from_utf8_lossy(&e[..8]).trim_end().to_string();
                let ext = String::from_utf8_lossy(&e[8..11]).trim_end().to_string();
                let mut name = format!("{path}{base}");
                if !ext.is_empty() {
                    name = format!("{name}.{ext}");
                }
                let first = u32::from(u16::from_le_bytes([e[20], e[21]])) << 16
                    | u32::from(u16::from_le_bytes([e[26], e[27]]));
                if e[11] & 0x10 != 0 {
                    if first != 0 {
                        folders.push((format!("{name}/"), first));
                    }
                    continue;
                }
                if let Ok(clusters) = p.format.chain(&p.r.card, first) {
                    for c in &clusters {
                        if let Some(other) = owner.insert(*c, name.clone()) {
                            panic!("{what}: Cluster {c} gehört zu {other} und {name}");
                        }
                    }
                }
            }
        }
    }
}

/// Vergleicht `opened` aller Griffe auf beiden Seiten. Der C-Shim setzt bei einem
/// Fehlschlag `opened[i] = 2` für alle unbenutzten Griffe, darum werden nur Griffe
/// verglichen, die der Test schon einmal vergeben hat.
fn check_opened(p: &Pair, used: &[bool; OPEN], what: &str) {
    for (n, &was_used) in used.iter().enumerate() {
        if !was_used {
            continue;
        }
        let c = p.c.opened(n as i32);
        let r = p.r.files[n].opened;
        assert!(opened_eq(c, r), "{what}: opened[{n}]: C {c}, Rust {r:?}");
    }
}

/// Schliesst alle offenen Griffe auf beiden Seiten und wartet, bis alles synchron ist.
/// Alle Closes werden zuerst angestossen, damit ein Griff, der auf den freien Bereich
/// wartet, nicht einen anderen blockiert, der ihn hält.
fn close_all_and_sync(p: &mut Pair, what: &str) {
    // Zuerst alle Closes anstossen; beschäftigt Griffe brauchen Geduld
    let mut closing = [false; OPEN];
    for runde in 0..10_000 {
        let mut all_started = true;
        for (file, started) in closing.iter_mut().enumerate() {
            if *started || p.r.files[file].kind == Kind::None {
                continue;
            }
            let c_ok = p.c.close(file as i32);
            let r_ok = p.r.close(file);
            assert_eq!(r_ok, c_ok, "{what}: close({file}) Annahme");
            if r_ok {
                *started = true;
            } else {
                all_started = false;
            }
        }
        p.check(&format!("{what} close Runde {runde}"));
        if all_started {
            break;
        }
        poll_both(p, &format!("{what} close Runde {runde}"));
    }
    // Warten, bis alle Griffe frei sind
    for runde in 0..10_000 {
        let all_free = (0..OPEN).all(|i| p.r.files[i].kind == Kind::None);
        if all_free {
            for i in 0..OPEN {
                assert_eq!(
                    p.c.get("file.kind", i as i32),
                    0,
                    "{what}: C hat Datei {i} noch offen"
                );
            }
            break;
        }
        poll_both(p, &format!("{what} warten {runde}"));
    }
    assert!(
        (0..OPEN).all(|i| p.r.files[i].kind == Kind::None),
        "{what}: Dateien werden nicht geschlossen"
    );
    // Pollen, bis beide Seiten synchron sind
    for runde in 0..100_000 {
        if p.r.synced() && p.c.synced() {
            return;
        }
        let what = format!("{what} Spülung {runde}");
        poll_both(p, &what);
        clear_logs_if_long(p);
    }
    panic!("{what}: wird nicht synchron");
}

/// Die Namen der Dateien und Ordner für die zufälligen Befehle.
const NAMES: [&str; 12] = [
    "ALPHA.BIN",
    "BRAVO.BIN",
    "CHARLY.BIN",
    "DELTA.BIN",
    "ECHO.BIN",
    "FOXTROT.BIN",
    "GOLF.BIN",
    "HOTEL.BIN",
    "INDIA.BIN",
    "JULIET.BIN",
    "KILO.BIN",
    "LIMA.BIN",
];
/// Die Ordner für `mkdir` und `chdir`.
const FOLDERS: [&str; 3] = ["ORDNER1", "ORDNER2", "ORDNER3"];
/// Die Modi für `open`.
const MODES: [&str; 7] = ["r", "r+", "w", "w+", "a", "a+", "as"];

/// Ein zufälliger Befehl.
enum Cmd {
    Open { name: usize, mode: usize },
    Mkdir { name: usize },
    Chdir { folder: Option<usize> },
    Write { file: usize, len: usize },
    Close { file: usize },
    Unlink { file: usize },
    Truncate { file: usize },
}

/// 3000 zufällige Dateibefehle auf beiden Seiten mit Vergleich nach jedem Schritt.
fn random_commands(format: Format, seed: u32, failures: u32, with_disks: bool) {
    let mut disk = format.disk(seed);
    disk.max_delay = 3;
    disk.failures = failures;
    let mut p = Pair::ready(format, &disk);
    // Datum und Uhrzeit auf beiden Seiten gleich stellen
    p.c.clock(2026, 12, 30, 23, 59, 58);
    p.r.stamp = (format::date(2026, 12, 30), format::time(23, 59, 58));
    let what = format!("{format:?} Fehler {failures}");
    let mut rng = Rng::new(seed.wrapping_add(0x0BE4));
    // Welcher Griff welchen Namen offen hat; None: Griff ist frei
    let mut open_names: [Option<usize>; OPEN] = [None; OPEN];
    // Welche Griffe der Test schon einmal vergeben hat (für den opened-Vergleich)
    let mut used = [false; OPEN];
    // Welche Ordner-Namen schon angelegt wurden (für chdir)
    let mut folders_made = [false; 3];
    for step in 0..3000 {
        let what = format!("{what} Schritt {step}");
        // Zwischen den Befehlen 0 bis 5 Mal pollen
        let polls = rng.next_u32() % 6;
        for i in 0..polls {
            poll_both(&mut p, &format!("{what} Poll {i}"));
            clear_logs_if_long(&mut p);
        }
        // Griffe, die zwischenzeitlich geschlossen wurden, aus der Verfolgung entfernen
        for (i, name) in open_names.iter_mut().enumerate() {
            if p.r.files[i].kind == Kind::None {
                *name = None;
            }
        }
        check_opened(&p, &used, &what);
        // Befehl wählen
        let cmd = {
            let pick = rng.next_u32() % 100;
            match pick {
                0..=29 => {
                    // open mit einem der 12 Namen und 7 Modi
                    let name = (rng.next_u32() % 12) as usize;
                    let mode = (rng.next_u32() % 7) as usize;
                    Cmd::Open { name, mode }
                }
                30..=39 => {
                    let name = (rng.next_u32() % 3) as usize;
                    Cmd::Mkdir { name }
                }
                40..=49 => {
                    // chdir: in einen der 3 Ordner oder zurück zum Stammordner
                    match rng.next_u32() % 4 {
                        0 => Cmd::Chdir { folder: None },
                        n => {
                            let folder = (n - 1) as usize;
                            // Nur in Ordner wechseln, die auch angelegt wurden
                            if folders_made[folder] {
                                // Den Griff suchen, der den Ordner offen hat
                                let handle =
                                    open_names.iter().position(|&n| n == Some(100 + folder));
                                match handle {
                                    Some(h) => Cmd::Chdir { folder: Some(h) },
                                    None => Cmd::Chdir { folder: None },
                                }
                            } else {
                                Cmd::Chdir { folder: None }
                            }
                        }
                    }
                }
                50..=69 => {
                    // write auf einen offenen Datei-Griff (keine Ordner)
                    let open: Vec<usize> = (0..OPEN)
                        .filter(|&i| open_names[i].is_some_and(|n| n < 100))
                        .collect();
                    if open.is_empty() {
                        Cmd::Close { file: 0 } // Platzhalter, wird unten übersprungen
                    } else {
                        let file = open[(rng.next_u32() as usize) % open.len()];
                        let len = (rng.next_u32() % 5001) as usize;
                        Cmd::Write { file, len }
                    }
                }
                70..=79 => {
                    let open: Vec<usize> = (0..OPEN).filter(|&i| open_names[i].is_some()).collect();
                    if open.is_empty() {
                        Cmd::Close { file: 0 }
                    } else {
                        let file = open[(rng.next_u32() as usize) % open.len()];
                        Cmd::Close { file }
                    }
                }
                80..=89 => {
                    let open: Vec<usize> = (0..OPEN).filter(|&i| open_names[i].is_some()).collect();
                    if open.is_empty() {
                        Cmd::Close { file: 0 }
                    } else {
                        let file = open[(rng.next_u32() as usize) % open.len()];
                        Cmd::Unlink { file }
                    }
                }
                _ => {
                    // truncate nur auf Datei-Griffe (keine Ordner)
                    let open: Vec<usize> = (0..OPEN)
                        .filter(|&i| open_names[i].is_some_and(|n| n < 100))
                        .collect();
                    if open.is_empty() {
                        Cmd::Close { file: 0 }
                    } else {
                        let file = open[(rng.next_u32() as usize) % open.len()];
                        Cmd::Truncate { file }
                    }
                }
            }
        };
        match cmd {
            Cmd::Open { name, mode } => {
                // Kein Befehl auf eine Datei, die ein anderer Griff offen hat
                if open_names.contains(&Some(name)) {
                    continue;
                }
                let c_handle = p.c.open(NAMES[name], MODES[mode]);
                let r_handle = p.r.open(NAMES[name], MODES[mode]);
                assert_eq!(
                    r_handle.map(|h| h as i32),
                    if c_handle >= 0 { Some(c_handle) } else { None },
                    "{what}: open-Griff"
                );
                p.check(&what);
                if let Some(h) = r_handle {
                    open_names[h] = Some(name);
                    used[h] = true;
                }
            }
            Cmd::Mkdir { name } => {
                // Ordner-Namen kommen aus einem eigenen Bereich (100 + name)
                let marker = 100 + name;
                if open_names.contains(&Some(marker)) {
                    continue;
                }
                let c_handle = p.c.mkdir(FOLDERS[name]);
                let r_handle = p.r.mkdir(FOLDERS[name]);
                assert_eq!(
                    r_handle.map(|h| h as i32),
                    if c_handle >= 0 { Some(c_handle) } else { None },
                    "{what}: mkdir-Griff"
                );
                p.check(&what);
                if let Some(h) = r_handle {
                    open_names[h] = Some(marker);
                    used[h] = true;
                    folders_made[name] = true;
                }
            }
            Cmd::Chdir { folder } => {
                let c_folder = folder.map(|h| h as i32).unwrap_or(-1);
                let c_ok = p.c.chdir(c_folder);
                let r_ok = p.r.chdir(folder);
                assert_eq!(r_ok, c_ok, "{what}: chdir");
                p.check(&what);
            }
            Cmd::Write { file, len } => {
                if open_names[file].is_none() {
                    continue;
                }
                // Nicht auf einen Griff schreiben, der gerade beschäftigt ist
                if p.r.files[file].is_busy() {
                    continue;
                }
                let mut data = vec![0u8; len];
                rng.bytes(&mut data);
                let c_n = p.c.write(file as i32, &data);
                let r_n = p.r.write(file, &data) as u32;
                assert_eq!(r_n, c_n, "{what}: write-Zahl");
                p.check(&what);
            }
            Cmd::Close { file } => {
                if open_names[file].is_none() {
                    continue;
                }
                let c_ok = p.c.close(file as i32);
                let r_ok = p.r.close(file);
                assert_eq!(r_ok, c_ok, "{what}: close");
                p.check(&what);
                if r_ok && p.r.files[file].kind == Kind::None {
                    open_names[file] = None;
                }
            }
            Cmd::Unlink { file } => {
                if open_names[file].is_none() {
                    continue;
                }
                let c_ok = p.c.unlink(file as i32);
                let r_ok = p.r.unlink(file);
                assert_eq!(r_ok, c_ok, "{what}: unlink");
                p.check(&what);
                if r_ok {
                    // unlink schliesst die Datei am Ende selbst
                }
            }
            Cmd::Truncate { file } => {
                if open_names[file].is_none() {
                    continue;
                }
                if p.r.files[file].is_busy() {
                    continue;
                }
                let c_ok = p.c.truncate(file as i32);
                let r_ok = p.r.truncate(file, false);
                assert_eq!(r_ok, c_ok, "{what}: truncate");
                p.check(&what);
            }
        }
        check_opened(&p, &used, &what);
        clear_logs_if_long(&mut p);
        // Alle 300 Befehle: alles schliessen und die Karten prüfen
        if step % 300 == 299 && with_disks {
            let what = format!("{what} Abschluss");
            close_all_and_sync(&mut p, &what);
            open_names = [None; OPEN];
            check_clusters(&p, &what);
        }
    }
    // Am Ende alles schliessen und prüfen
    let what = format!("{what} Ende");
    close_all_and_sync(&mut p, &what);
    if with_disks {
        check_clusters(&p, &what);
    }
}

/// 3000 zufällige Befehle je auf F32 und F16, mit verzögerter Karte; ein zweiter Lauf mit
/// Übertragungsfehlern, dort ohne Kartenprüfung.
#[test]
fn random_file_commands() {
    random_commands(F32, 301, 0, true);
    random_commands(F16, 302, 0, true);
    random_commands(F32, 303, 20, false);
    random_commands(F16, 304, 20, false);
}

/// F-111: Eine leere Datei im Modus `as` und `w` öffnen und löschen; danach ist die Karte
/// ausser dem Ordner unverändert. C würde hier die FAT ab Eintrag 0 überschreiben.
#[test]
fn unlink_empty_file_keeps_fat() {
    for (format, seed) in [(F32, 311), (F16, 312)] {
        for mode in ["as", "w"] {
            let disk = format.disk(seed);
            let mut p = Pair::ready(format, &disk);
            let what = format!("{format:?} {mode} leer löschen");
            // Karte vor dem Öffnen sichern
            let before = p.r.card.sectors.clone();
            let c_handle = p.c.open("LEER.BIN", mode);
            let r_handle = p.r.open("LEER.BIN", mode);
            assert_eq!(
                r_handle.map(|h| h as i32),
                if c_handle >= 0 { Some(c_handle) } else { None },
                "{what}: Griff"
            );
            let handle = r_handle.expect("{what}: kein Griff frei");
            let mut used = [false; OPEN];
            used[handle] = true;
            // Pollen, bis die Datei geöffnet ist
            for _ in 0..100_000 {
                if p.r.files[handle].opened == Opened::Yes {
                    break;
                }
                poll_both(&mut p, &what);
            }
            assert_eq!(
                p.r.files[handle].opened,
                Opened::Yes,
                "{what}: öffnen misslungen"
            );
            assert_eq!(
                p.r.files[handle].first, 0,
                "{what}: leere Datei hat Cluster"
            );
            check_opened(&p, &used, &what);
            // Löschen
            let c_ok = p.c.unlink(handle as i32);
            let r_ok = p.r.unlink(handle);
            assert_eq!(r_ok, c_ok, "{what}: unlink");
            // Pollen, bis das Löschen fertig ist
            for _ in 0..100_000 {
                if p.r.files[handle].kind == Kind::None {
                    break;
                }
                poll_both(&mut p, &what);
            }
            assert_eq!(
                p.r.files[handle].kind,
                Kind::None,
                "{what}: Datei wird nicht gelöscht"
            );
            close_all_and_sync(&mut p, &what);
            // Die Karte muss ausser dem Ordner unverändert sein: kein Cluster wurde
            // belegt oder freigegeben, die FAT ist unangetastet
            let after = &p.r.card.sectors;
            let fat_start = format.fat_start();
            let fat_end = fat_start + 2 * format.fat_sectors();
            for (&sector, old) in &before {
                if sector >= fat_start && sector < fat_end {
                    assert_eq!(
                        after.get(&sector),
                        Some(old),
                        "{what}: FAT-Sektor {sector} verändert"
                    );
                }
            }
            // Und die Karten beider Seiten sind gleich
            p.check_disks(&what);
        }
    }
}

/// Öffnet einen Griff auf beiden Seiten und pollen, bis das Öffnen abgeschlossen ist.
fn open_and_wait(
    p: &mut Pair,
    name: &str,
    mode: &str,
    used: &mut [bool; OPEN],
    what: &str,
) -> usize {
    let c_handle = p.c.open(name, mode);
    let r_handle = p.r.open(name, mode);
    assert_eq!(
        r_handle.map(|h| h as i32),
        if c_handle >= 0 { Some(c_handle) } else { None },
        "{what}: open-Griff"
    );
    let handle = r_handle.expect("{what}: kein Griff frei");
    used[handle] = true;
    p.check(what);
    for _ in 0..100_000 {
        if p.r.files[handle].opened != Opened::Pending {
            break;
        }
        poll_both(p, what);
    }
    assert_ne!(
        p.r.files[handle].opened,
        Opened::Pending,
        "{what}: Öffnen hängt"
    );
    check_opened(p, used, what);
    handle
}

/// Schliesst einen Griff auf beiden Seiten und pollen, bis er frei ist.
fn close_and_wait(p: &mut Pair, handle: usize, what: &str) {
    let c_ok = p.c.close(handle as i32);
    let r_ok = p.r.close(handle);
    assert_eq!(r_ok, c_ok, "{what}: close");
    p.check(what);
    for _ in 0..100_000 {
        if p.r.files[handle].kind == Kind::None {
            break;
        }
        poll_both(p, what);
    }
    assert_eq!(
        p.r.files[handle].kind,
        Kind::None,
        "{what}: Schliessen hängt"
    );
}

/// Pollt, bis an dem Griff keine Operation mehr läuft.
fn wait_idle(p: &mut Pair, handle: usize, what: &str) {
    for _ in 0..100_000 {
        if !p.r.files[handle].is_busy() {
            return;
        }
        poll_both(p, what);
    }
    panic!("{what}: Griff {handle} wird nicht frei");
}

/// Den aktuellen Ordner mit "." öffnen (von `random_file_commands` nicht abgedeckt) und den
/// Attribut-Konflikt zwischen Datei und Ordner in beide Richtungen.
#[test]
fn open_dot_and_attrib_mismatch() {
    for (format, seed) in [(F32, 321), (F16, 322)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        p.c.clock(2026, 12, 30, 23, 59, 58);
        p.r.stamp = (format::date(2026, 12, 30), format::time(23, 59, 58));
        let what = format!("{format:?} Punkt/Konflikt");
        let mut used = [false; OPEN];

        // Den aktuellen Ordner öffnen, mit seinem Griff wechseln und schliessen
        for mode in ["r", "r+"] {
            let handle = open_and_wait(&mut p, ".", mode, &mut used, &what);
            assert_eq!(
                p.r.files[handle].opened,
                Opened::Yes,
                "{what}: '.' nicht geöffnet"
            );
            let c_ok = p.c.chdir(handle as i32);
            let r_ok = p.r.chdir(Some(handle));
            assert_eq!(r_ok, c_ok, "{what}: chdir in '.'");
            p.check(&what);
            let c_ok = p.c.chdir(-1);
            let r_ok = p.r.chdir(None);
            assert_eq!(r_ok, c_ok, "{what}: chdir zurück");
            p.check(&what);
            close_and_wait(&mut p, handle, &what);
        }

        // Ordner anlegen und schliessen, dann denselben Namen als Datei öffnen
        let c_handle = p.c.mkdir("ORDNER1");
        let r_handle = p.r.mkdir("ORDNER1");
        assert_eq!(
            r_handle.map(|h| h as i32),
            if c_handle >= 0 { Some(c_handle) } else { None },
            "{what}: mkdir-Griff"
        );
        let folder = r_handle.expect("{what}: kein Griff frei");
        used[folder] = true;
        p.check(&what);
        for _ in 0..100_000 {
            if p.r.files[folder].opened != Opened::Pending {
                break;
            }
            poll_both(&mut p, &what);
        }
        assert_eq!(
            p.r.files[folder].opened,
            Opened::Yes,
            "{what}: Ordner nicht angelegt"
        );
        check_opened(&p, &used, &what);
        close_and_wait(&mut p, folder, &what);

        let handle = open_and_wait(&mut p, "ORDNER1", "r", &mut used, &what);
        assert_eq!(
            p.r.files[handle].opened,
            Opened::No,
            "{what}: Ordner als Datei geöffnet"
        );
        assert_eq!(
            p.r.files[handle].kind,
            Kind::None,
            "{what}: Griff nach Fehlschlag nicht frei"
        );
        check_opened(&p, &used, &what);

        // Datei anlegen und schliessen, dann mkdir mit demselben Namen
        let file = open_and_wait(&mut p, "ALPHA.BIN", "w", &mut used, &what);
        assert_eq!(
            p.r.files[file].opened,
            Opened::Yes,
            "{what}: Datei nicht angelegt"
        );
        close_and_wait(&mut p, file, &what);

        let c_handle = p.c.mkdir("ALPHA.BIN");
        let r_handle = p.r.mkdir("ALPHA.BIN");
        assert_eq!(
            r_handle.map(|h| h as i32),
            if c_handle >= 0 { Some(c_handle) } else { None },
            "{what}: mkdir-Griff"
        );
        let handle = r_handle.expect("{what}: kein Griff frei");
        used[handle] = true;
        p.check(&what);
        for _ in 0..100_000 {
            if p.r.files[handle].opened != Opened::Pending {
                break;
            }
            poll_both(&mut p, &what);
        }
        assert_eq!(
            p.r.files[handle].opened,
            Opened::No,
            "{what}: Datei als Ordner angelegt"
        );
        check_opened(&p, &used, &what);

        close_all_and_sync(&mut p, &what);
        check_clusters(&p, &what);
    }
}

/// Schreibt alle Daten; was nicht sofort geht (der Append läuft als Operation), kommt nach
/// dem Pollen in einem neuen Aufruf.
fn write_all(p: &mut Pair, handle: usize, data: &[u8], what: &str) {
    let mut written = 0;
    for _ in 0..100_000 {
        if written >= data.len() {
            return;
        }
        let c_n = p.c.write(handle as i32, &data[written..]) as usize;
        let r_n = p.r.write(handle, &data[written..]);
        assert_eq!(r_n, c_n, "{what}: write-Zahl");
        written += r_n;
        p.check(what);
        poll_both(p, what);
    }
    panic!("{what}: Schreiben geht nicht voran");
}

/// Zwei fortlaufende Dateien gleichzeitig: die zweite wartet im Erfolgsschritt auf den
/// freien Bereich. Danach eine fortlaufende Datei mit Inhalt kürzen und eine löschen.
#[test]
fn contiguous_wait_truncate_unlink() {
    for (format, seed) in [(F32, 331), (F16, 332)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        p.c.clock(2026, 12, 30, 23, 59, 58);
        p.r.stamp = (format::date(2026, 12, 30), format::time(23, 59, 58));
        let what = format!("{format:?} fortlaufend");
        let mut used = [false; OPEN];
        let data = vec![0xAB; 5000];

        // Erste fortlaufende Datei mit Inhalt; sie hält den freien Bereich
        let a = open_and_wait(&mut p, "CONTIG1.BIN", "as", &mut used, &what);
        assert_eq!(p.r.files[a].opened, Opened::Yes, "{what}: A nicht geöffnet");
        write_all(&mut p, a, &data, &what);
        assert!(p.r.files[a].first != 0, "{what}: A hat keinen Inhalt");

        // Zweite fortlaufende Datei: der freie Bereich ist besetzt, sie wartet
        let c_handle = p.c.open("CONTIG2.BIN", "as");
        let r_handle = p.r.open("CONTIG2.BIN", "as");
        assert_eq!(
            r_handle.map(|h| h as i32),
            if c_handle >= 0 { Some(c_handle) } else { None },
            "{what}: open-Griff B"
        );
        let b = r_handle.expect("{what}: kein Griff frei");
        used[b] = true;
        p.check(&what);
        for _ in 0..100_000 {
            if matches!(
                p.r.files[b].op,
                Op::Create {
                    phase: CreatePhase::Success,
                    ..
                }
            ) {
                break;
            }
            poll_both(&mut p, &what);
        }
        assert!(
            matches!(
                p.r.files[b].op,
                Op::Create {
                    phase: CreatePhase::Success,
                    ..
                }
            ),
            "{what}: B erreicht den Erfolgsschritt nicht"
        );
        // Einige Runden warten: B bleibt warten, A hält den freien Bereich
        for _ in 0..5 {
            poll_both(&mut p, &what);
            assert_eq!(
                p.r.files[b].opened,
                Opened::Pending,
                "{what}: B wartet nicht"
            );
        }
        check_opened(&p, &used, &what);

        // A kürzen (fortlaufend, mit Inhalt), dabei wartet B weiter
        assert!(
            p.r.files[a].mode & mode::CONTIGUOUS != 0,
            "{what}: A nicht fortlaufend"
        );
        let c_ok = p.c.truncate(a as i32);
        let r_ok = p.r.truncate(a, false);
        assert_eq!(r_ok, c_ok, "{what}: truncate A");
        p.check(&what);
        wait_idle(&mut p, a, &what);
        assert_eq!(
            p.r.files[b].opened,
            Opened::Pending,
            "{what}: B wartet nicht während A kürzt"
        );
        check_opened(&p, &used, &what);

        // A schliessen: der freie Bereich wird frei, B läuft weiter
        close_and_wait(&mut p, a, &what);
        for _ in 0..100_000 {
            if p.r.files[b].opened == Opened::Yes {
                break;
            }
            poll_both(&mut p, &what);
        }
        assert_eq!(p.r.files[b].opened, Opened::Yes, "{what}: B nicht geöffnet");
        check_opened(&p, &used, &what);

        // B mit Inhalt füllen und löschen (fortlaufendes Löschen mit Inhalt)
        write_all(&mut p, b, &data, &what);
        assert!(p.r.files[b].first != 0, "{what}: B hat keinen Inhalt");
        assert!(
            p.r.files[b].mode & mode::CONTIGUOUS != 0,
            "{what}: B nicht fortlaufend"
        );
        let c_ok = p.c.unlink(b as i32);
        let r_ok = p.r.unlink(b);
        assert_eq!(r_ok, c_ok, "{what}: unlink B");
        p.check(&what);
        for _ in 0..100_000 {
            if p.r.files[b].kind == Kind::None {
                break;
            }
            poll_both(&mut p, &what);
        }
        assert_eq!(p.r.files[b].kind, Kind::None, "{what}: B nicht gelöscht");

        close_all_and_sync(&mut p, &what);
        check_clusters(&p, &what);
    }
}
