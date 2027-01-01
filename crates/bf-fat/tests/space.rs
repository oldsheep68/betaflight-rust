// SPDX-License-Identifier: GPL-3.0-or-later
//! Dateien verlängern und Ordnereintrag speichern gegen das C-Original (T-1646): einzelne
//! Cluster anhängen, Supercluster an fortlaufende Dateien, das Ende des freien Bereichs und
//! das Speichern des Ordnereintrags. `Pair::ready` startet C bis zum fertigen Dateisystem,
//! danach übernimmt Rust Karte und Zustand; jeder Schritt geht an beide Seiten, dann vergleicht
//! `check` Zustand, Zwischenspeicher und Befehle an die Karte.
mod common;
use common::*;

use bf_fat::space::Save;

/// Sektor des Stammordners, in dem `occupy` die Einträge anlegt.
fn root_sector(format: Format) -> u32 {
    if format.fat32 {
        format.cluster_sector(2)
    } else {
        format.data_start() - 32
    }
}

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

/// Auf der C-Seite springen (T-1648 ist noch nicht portiert) und warten, bis der Sprung fertig
/// ist. Rust übernimmt den Zustand danach mit `take_over`. `whence`: 0 Anfang, 2 Ende.
fn seek_c(p: &mut Pair, file: i32, offset: i32, whence: i32, what: &str) {
    let status = p.c.seek(file, offset, whence);
    assert_ne!(status, 2, "{what}: Sprung misslungen");
    for _ in 0..1_000_000 {
        if p.c.get("file.op", file) == 0 {
            return;
        }
        p.c.poll();
    }
    panic!("{what}: Sprung wird nicht fertig");
}

/// Startet einen Anhang auf beiden Seiten und treibt ihn mit `proceed` beziehungsweise
/// `append_continue` bis zum Ende. Liefert den C-Status: 1 gelungen, 2 misslungen.
fn append_and_drive(p: &mut Pair, file: usize, what: &str) -> i32 {
    let c_status = p.c.append(file as i32);
    let r_step = p.r.append(file);
    assert_eq!(status(&r_step), c_status, "{what}: Status von append");
    drive(p, what);
    if c_status != 0 {
        return c_status;
    }
    for _ in 0..10_000 {
        p.c.proceed(file as i32);
        let step = p.r.append_continue(file);
        drive(p, what);
        match step {
            Err(Wait::Busy) => {}
            Ok(()) => return 1,
            Err(Wait::Failed) => return 2,
        }
    }
    panic!("{what}: Anhang wird nicht fertig");
}

/// Rückt den Zeiger in C um genau einen Cluster vor, wie es der Schreibzugriff beim
/// Überschreiten der Clustergrenze tut (T-1648, hier noch nicht portiert). Dabei laufen nur
/// C-eigene Schritte; Rust übernimmt den Zustand danach mit `take_over`.
fn advance_past_cluster_c(p: &mut Pair, file: i32, cluster_bytes: u32, what: &str) {
    for _ in 0..1000 {
        if p.c.seek_atomic(file, cluster_bytes as i32) {
            return;
        }
        p.c.poll_card();
        p.c.flush();
    }
    panic!("{what}: Zeiger rückt nicht vor");
}

/// Hängt einen Cluster an und rückt den Zeiger danach in C um ihn vor, damit der nächste
/// Anhang am richtigen Cluster ansetzt. Liefert den C-Status: 1 gelungen, 2 misslungen.
fn append_one(p: &mut Pair, file: usize, cluster_bytes: u32, what: &str) -> i32 {
    let done = append_and_drive(p, file, what);
    if done == 1 {
        advance_past_cluster_c(p, file as i32, cluster_bytes, what);
        p.take_over();
    }
    done
}

/// `next_of` auf beiden Seiten, bei `Busy` mit gleichen Argumenten wiederholt.
fn next_of(p: &mut Pair, file: usize, cluster: u32, what: &str) -> u32 {
    let mut c_next = 0;
    for _ in 0..1000 {
        let c_status = p.c.file_next(file as i32, cluster, &mut c_next);
        let r_step = p.r.next_of(file, cluster);
        assert_eq!(
            status(&r_step),
            c_status,
            "{what}: Status von next_of({cluster})"
        );
        drive(p, what);
        match c_status {
            1 => {
                assert_eq!(r_step, Ok(c_next), "{what}: next_of({cluster})");
                return c_next;
            }
            0 => {}
            other => panic!("{what}: next_of({cluster}) misslungen ({other})"),
        }
    }
    panic!("{what}: next_of({cluster}) wird nicht fertig");
}

/// Erstes Cluster aus einem Ordnereintrag.
fn entry_first(entry: &[u8; 32]) -> u32 {
    u32::from(u16::from_le_bytes([entry[20], entry[21]])) << 16
        | u32::from(u16::from_le_bytes([entry[26], entry[27]]))
}

/// Länge aus einem Ordnereintrag.
fn entry_size(entry: &[u8; 32]) -> u32 {
    u32::from_le_bytes([entry[28], entry[29], entry[30], entry[31]])
}

/// Ordnereintrag `index` im Sektor `root` von der Karte.
fn entry_on_card(p: &Pair, root: u32, index: usize) -> [u8; 32] {
    let sector = p.r.card.sector(root);
    sector[index * 32..index * 32 + 32]
        .try_into()
        .expect("Eintrag")
}

/// Gewöhnliche Datei auf F32 und F16: am Ende der Kette 200 Cluster anhängen, nach jedem
/// Schritt Vergleich mit C; danach ist die Kette 200 Cluster länger.
#[test]
fn regular_two_hundred_appends() {
    for (format, seed) in [(F32, 31), (F16, 32)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        format.occupy(&mut disk, b"A       BIN", 300, 310);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let cb = format.cluster_bytes();
        let what = format!("{format:?} gewöhnlich");
        p.c.set_file(0, 1, mode::APPEND, 300, 10 * cb, root, 0);
        // In C an das Ende der Kette springen, Rust übernimmt den Zustand
        seek_c(&mut p, 0, 0, 2, "Sprung ans Ende");
        p.take_over();
        assert!(p.r.at_end(0), "{what}: nicht am Ende");
        assert_eq!(p.r.at_end(0), p.c.at_end(0), "{what}: at_end gleich");
        assert_eq!(p.r.files[0].previous, 309, "{what}: vorheriger Cluster");
        for i in 0..200 {
            let what = format!("{what} Anhang {i}");
            assert_eq!(append_one(&mut p, 0, cb, &what), 1, "{what}: misslungen");
            clear_logs_if_long(&mut p);
        }
        flush_all(&mut p, &what);
        let found = p.check_disks(&what);
        let a = found.iter().find(|f| f.name == "A.BIN").expect("A.BIN");
        assert_eq!(a.clusters.len(), 210, "{what}: Kette um 200 Cluster länger");
        assert_eq!(
            &a.clusters[..10],
            &(300u32..310).collect::<Vec<_>>(),
            "{what}: alter Anfang der Kette"
        );
    }
}

/// Leere Datei (first 0): der erste angehängte Cluster steht im Ordnereintrag.
#[test]
fn empty_file_gets_first_cluster_in_entry() {
    for (format, seed) in [(F32, 41), (F16, 42)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        // Leerer Ordnereintrag ohne Cluster
        format.occupy(&mut disk, b"A       BIN", 0, 0);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let what = format!("{format:?} leere Datei");
        p.c.set_file(0, 1, mode::APPEND, 0, 0, root, 0);
        p.take_over();
        assert!(p.r.at_end(0), "{what}: nicht am Ende");
        assert_eq!(p.r.at_end(0), p.c.at_end(0), "{what}: at_end gleich");
        assert_eq!(
            p.r.cursor_sector(0),
            p.c.cursor_sector(0),
            "{what}: cursor_sector gleich"
        );
        assert_eq!(append_and_drive(&mut p, 0, &what), 1, "{what}: misslungen");
        flush_all(&mut p, &what);
        let found = p.check_disks(&what);
        let a = found.iter().find(|f| f.name == "A.BIN").expect("A.BIN");
        assert_eq!(a.clusters.len(), 1, "{what}: genau ein Cluster");
        let entry = entry_on_card(&p, root, 0);
        assert_eq!(
            entry_first(&entry),
            a.clusters[0],
            "{what}: erster Cluster im Eintrag"
        );
        assert_eq!(p.r.files[0].first, a.clusters[0], "{what}: first am Griff");
        assert_eq!(
            entry_size(&entry),
            format.cluster_bytes(),
            "{what}: Länge im Eintrag"
        );
    }
}

/// Belegt die Karte so, dass eine fortlaufende Datei aus genau einem Supercluster direkt vor
/// dem freien Bereich liegt, der bei Cluster 1024 beginnt. Liefert ihren ersten Cluster.
fn contiguous_shape(format: Format, disk: &mut Disk) -> u32 {
    let entries = format.entries();
    let first = 1024 - entries;
    format.occupy(disk, b"A       BIN", 3, first);
    format.occupy(disk, b"D       BIN", first, 1024);
    let behind = if format.fat32 { 2000 } else { 4096 };
    format.occupy(disk, b"B       BIN", behind, format.clusters + 2);
    first
}

/// Fortlaufende Datei (Modus APPEND | CONTIGUOUS): 5 Supercluster anhängen, danach beginnt
/// FREESPAC.E 5 * entries() Cluster später und ihr Eintrag auf der Karte stimmt.
#[test]
fn contiguous_five_superclusters() {
    for (format, seed) in [(F32, 51), (F16, 52)] {
        let entries = format.entries();
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let first = contiguous_shape(format, &mut disk);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let what = format!("{format:?} fortlaufend");
        assert_eq!(
            p.r.files[FREE].first, 1024,
            "{what}: freier Bereich bei 1024"
        );
        p.c.set_file(
            0,
            1,
            mode::APPEND | mode::CONTIGUOUS,
            first,
            entries * format.cluster_bytes(),
            root,
            1,
        );
        seek_c(&mut p, 0, 0, 2, "Sprung ans Ende");
        p.take_over();
        assert!(p.r.at_end(0), "{what}: nicht am Ende");
        assert_eq!(p.r.files[0].previous, 1023, "{what}: vorheriger Cluster");
        // next_of der fortlaufenden Datei gegen C: +1, am freien Bereich 0
        assert_eq!(
            next_of(&mut p, 0, first, &what),
            first + 1,
            "{what}: next_of"
        );
        assert_eq!(
            next_of(&mut p, 0, 1023, &what),
            0,
            "{what}: next_of am Ende"
        );
        let free_first = p.r.files[FREE].first;
        for i in 0..5 {
            let what = format!("{what} Supercluster {i}");
            assert_eq!(append_and_drive(&mut p, 0, &what), 1, "{what}: misslungen");
            clear_logs_if_long(&mut p);
        }
        assert_eq!(
            p.r.files[FREE].first,
            free_first + 5 * entries,
            "{what}: FREESPAC.E rückte nicht vor"
        );
        flush_all(&mut p, &what);
        let found = p.check_disks(&what);
        let free = found
            .iter()
            .find(|f| f.name == "FREESPAC.E")
            .expect("FREESPAC.E");
        assert_eq!(
            free.clusters[0],
            free_first + 5 * entries,
            "{what}: FREESPAC.E auf der Karte"
        );
        assert_eq!(
            free.size, p.r.files[FREE].size,
            "{what}: Länge von FREESPAC.E"
        );
        let d = found.iter().find(|f| f.name == "D.BIN").expect("D.BIN");
        assert_eq!(
            d.clusters.len(),
            (6 * entries) as usize,
            "{what}: D wuchs um 5 Supercluster"
        );
        assert!(
            d.clusters.windows(2).all(|w| w[1] == w[0] + 1),
            "{what}: D bleibt fortlaufend"
        );
    }
}

/// Karte, auf der bis auf ein Fenster um Cluster 1024 alles belegt ist: A [3, 896), D
/// [896, 1024) (fortlaufend, ein Supercluster), C [1793, 1803) (gewöhnlich), B [2000, Ende).
/// Einträge: A 0, D 1, C 2, B 3, FREESPAC.E 4.
fn nearly_full_disk(seed: u32) -> Disk {
    let format = F32;
    let mut disk = format.disk(seed);
    disk.max_delay = 2;
    format.occupy(&mut disk, b"A       BIN", 3, 896);
    format.occupy(&mut disk, b"D       BIN", 896, 1024);
    format.occupy(&mut disk, b"C       BIN", 1793, 1803);
    format.occupy(&mut disk, b"B       BIN", 2000, format.clusters + 2);
    disk
}

/// Karte fast voll, gewöhnliche Datei: anhängen bis `Failed`, danach ist `full` auf beiden
/// Seiten gesetzt und jeder weitere Aufruf misslingt.
#[test]
fn full_card_regular_append_fails() {
    let format = F32;
    let disk = nearly_full_disk(61);
    let mut p = Pair::ready(format, &disk);
    let root = root_sector(format);
    assert_eq!(p.r.files[FREE].first, 1024, "freier Bereich bei 1024");
    p.c.set_file(
        0,
        1,
        mode::APPEND,
        1793,
        10 * format.cluster_bytes(),
        root,
        2,
    );
    seek_c(&mut p, 0, 0, 2, "Sprung ans Ende");
    p.take_over();
    assert!(p.r.at_end(0), "nicht am Ende");
    let mut appends = 0;
    loop {
        let what = format!("Anhang {appends}");
        let done = append_one(&mut p, 0, format.cluster_bytes(), &what);
        if done == 2 {
            break;
        }
        assert_eq!(done, 1, "{what}: unerwarteter Fehlschlag");
        appends += 1;
        assert!(appends < 2000, "Karte wird nicht voll");
        clear_logs_if_long(&mut p);
    }
    assert!(appends > 0, "mindestens ein Anhang gelang");
    assert!(p.r.full, "full nicht gesetzt");
    assert_eq!(p.c.get("full", 0), 1, "full auf der C-Seite");
    // Jeder weitere Aufruf misslingt
    let what = "nach voll";
    let c_status = p.c.append(0);
    let r_step = p.r.append(0);
    assert_eq!(c_status, 2, "{what}: C-Status");
    assert_eq!(status(&r_step), 2, "{what}: Rust-Status");
    drive(&mut p, what);
    flush_all(&mut p, what);
    p.check_disks(what);
}

/// Karte fast voll, fortlaufende Datei: fünf Supercluster passen noch, der sechste misslingt
/// wegen Platzmangels, danach ist `full` gesetzt und jeder weitere Aufruf misslingt.
#[test]
fn full_card_contiguous_append_fails() {
    let format = F32;
    let disk = nearly_full_disk(62);
    let mut p = Pair::ready(format, &disk);
    let root = root_sector(format);
    let entries = format.entries();
    assert_eq!(p.r.files[FREE].first, 1024, "freier Bereich bei 1024");
    p.c.set_file(
        0,
        1,
        mode::APPEND | mode::CONTIGUOUS,
        896,
        entries * format.cluster_bytes(),
        root,
        1,
    );
    seek_c(&mut p, 0, 0, 2, "Sprung ans Ende");
    p.take_over();
    assert!(p.r.at_end(0), "nicht am Ende");
    assert_eq!(p.r.files[0].previous, 1023, "vorheriger Cluster");
    for i in 0..5 {
        let what = format!("Supercluster {i}");
        assert_eq!(append_and_drive(&mut p, 0, &what), 1, "{what}: misslungen");
        clear_logs_if_long(&mut p);
    }
    assert_eq!(
        p.r.files[FREE].first,
        1024 + 5 * entries,
        "freier Bereich rückte nicht vor"
    );
    // Der sechste Supercluster passt nicht mehr in den freien Bereich
    let what = "sechster Supercluster";
    assert_eq!(
        append_and_drive(&mut p, 0, what),
        2,
        "{what}: muss misslingen"
    );
    assert!(p.r.full, "{what}: full nicht gesetzt");
    assert_eq!(p.c.get("full", 0), 1, "{what}: full auf der C-Seite");
    // Jeder weitere Aufruf misslingt
    let c_status = p.c.append(0);
    let r_step = p.r.append(0);
    assert_eq!(c_status, 2, "danach: C-Status");
    assert_eq!(status(&r_step), 2, "danach: Rust-Status");
    drive(&mut p, "danach");
    flush_all(&mut p, "danach");
    let found = p.check_disks("danach");
    let free = found
        .iter()
        .find(|f| f.name == "FREESPAC.E")
        .expect("FREESPAC.E");
    assert_eq!(
        free.clusters[0],
        1024 + 5 * entries,
        "FREESPAC.E auf der Karte"
    );
}

/// `save_entry` mit allen drei Arten, an einer Datei und an einem Ordner (Länge 0), auf einer
/// Karte mit verzögerten Antworten und 5 % Fehlschlägen.
#[test]
fn save_entry_all_modes_with_delays_and_failures() {
    for (format, seed) in [(F32, 71), (F16, 72)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        disk.failures = 50;
        let root = root_sector(format);
        let cb = format.cluster_bytes();
        // Datei A über 20 Cluster, ihr Griff meldet 10 Cluster und 123 Bytes
        format.occupy(&mut disk, b"A       BIN", 300, 320);
        // Ordnereintrag für ein Verzeichnis von Hand: Attribut 0x10, Länge ungleich 0
        let mut sector = disk.sector(root);
        let e = &mut sector[32..64];
        e[..11].copy_from_slice(b"D          ");
        e[11] = 0x10;
        e[28..32].copy_from_slice(&12345u32.to_le_bytes());
        disk.sectors.insert(root, sector);
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Eintrag");
        // Griff 0: Datei A, Griff 1: Ordner D
        p.c.set_file(0, 1, mode::APPEND, 300, 10 * cb + 123, root, 0);
        p.c.set_file(1, 3, 0, 0, 777, root, 1);
        p.take_over();
        // Der Stammordner hat keinen eigenen Eintrag: sofort erfolgreich, ohne Kartenbefehl
        let c_status = p.c.save_entry(3, 0);
        let r_step = p.r.save_entry(3, Save::Normal);
        assert_eq!(status(&r_step), c_status, "{what}: Stammordner");
        assert_eq!(c_status, 1, "{what}: Stammordner sofort fertig");
        drive(&mut p, &what);
        for (file, index, art_name) in [(0usize, 0usize, "Datei"), (1, 1, "Ordner")] {
            for save in [Save::Normal, Save::ForClose, Save::Deleted] {
                let what = format!("{what} {art_name} {save:?}");
                let art = match save {
                    Save::Normal => 0,
                    Save::ForClose => 1,
                    Save::Deleted => 2,
                };
                let mut done = false;
                for _ in 0..1000 {
                    let c_status = p.c.save_entry(file as i32, art);
                    let r_step = p.r.save_entry(file, save);
                    assert_eq!(status(&r_step), c_status, "{what}: Status");
                    drive(&mut p, &what);
                    match c_status {
                        1 => {
                            done = true;
                            break;
                        }
                        0 => {}
                        other => panic!("{what}: save_entry misslungen ({other})"),
                    }
                }
                assert!(done, "{what}: wird nicht fertig");
                flush_all(&mut p, &what);
                p.check_disks(&what);
                let entry = entry_on_card(&p, root, index);
                match (file, save) {
                    (0, Save::Normal) => {
                        // Belegter Platz statt der tatsächlichen Länge
                        assert_eq!(entry_size(&entry), 11 * cb, "{what}: Länge");
                        assert_eq!(entry_first(&entry), 300, "{what}: erster Cluster");
                        assert_eq!(entry[0], b'A', "{what}: Name");
                    }
                    (0, Save::ForClose) => {
                        // Die tatsächliche Länge
                        assert_eq!(entry_size(&entry), 10 * cb + 123, "{what}: Länge");
                        assert_eq!(entry_first(&entry), 300, "{what}: erster Cluster");
                        assert_eq!(entry[0], b'A', "{what}: Name");
                    }
                    (0, Save::Deleted) => {
                        assert_eq!(entry[0], 0xE5, "{what}: gelöscht");
                        assert_eq!(entry_size(&entry), 10 * cb + 123, "{what}: Länge");
                        assert_eq!(entry_first(&entry), 300, "{what}: erster Cluster");
                    }
                    (1, Save::Deleted) => {
                        assert_eq!(entry[0], 0xE5, "{what}: gelöscht");
                        assert_eq!(entry_size(&entry), 0, "{what}: Ordnerlänge");
                    }
                    (1, _) => {
                        // Ordner speichern nie eine Länge
                        assert_eq!(entry_size(&entry), 0, "{what}: Ordnerlänge");
                        assert_eq!(entry_first(&entry), 0, "{what}: erster Cluster");
                        assert_eq!(entry[0], b'D', "{what}: Name");
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}

/// Zeiger-Hilfsfunktionen gegen C: Sektor und Ende des belegten Platzes am Anfang, mitten in
/// der Kette und am Ende, dazu `next_of` entlang der Kette.
#[test]
fn cursor_helpers_match_c() {
    for (format, seed) in [(F32, 81), (F16, 82)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        format.occupy(&mut disk, b"A       BIN", 300, 310);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let cb = format.cluster_bytes();
        p.c.set_file(0, 1, mode::APPEND, 300, 10 * cb, root, 0);
        p.take_over();
        let what = format!("{format:?} Zeiger am Anfang");
        assert_eq!(
            p.r.cursor_sector(0),
            p.c.cursor_sector(0),
            "{what}: cursor_sector gleich"
        );
        assert_eq!(
            p.r.cursor_sector(0),
            format.cluster_sector(300),
            "{what}: Sektor des ersten Clusters"
        );
        assert_eq!(p.r.cursor_place(0), 0, "{what}: cursor_place");
        assert_eq!(p.r.at_end(0), p.c.at_end(0), "{what}: at_end gleich");
        assert!(!p.r.at_end(0), "{what}: am Anfang nicht am Ende");
        // next_of entlang der Kette gegen C
        assert_eq!(next_of(&mut p, 0, 300, &what), 301, "{what}: Kette");
        let marker = if format.fat32 { 0x0FFF_FFFF } else { 0xFFFF };
        assert_eq!(next_of(&mut p, 0, 309, &what), marker, "{what}: Kettenende");
        // unlock ohne gesperrten Platz ist auf beiden Seiten ein No-op
        p.c.unlock(0);
        p.r.unlock(0);
        drive(&mut p, &what);
        // Mitten in die Kette springen (in C, T-1648 ist noch nicht portiert)
        seek_c(
            &mut p,
            0,
            3 * cb as i32 + cb as i32 / 2,
            0,
            "Sprung in die Mitte",
        );
        p.take_over();
        let what = format!("{format:?} Zeiger in der Mitte");
        let place = (cb / 2) / 512;
        assert_eq!(p.r.files[0].previous, 302, "{what}: vorheriger Cluster");
        assert_eq!(
            p.r.cursor_sector(0),
            p.c.cursor_sector(0),
            "{what}: cursor_sector gleich"
        );
        assert_eq!(
            p.r.cursor_sector(0),
            format.cluster_sector(303) + place,
            "{what}: Sektor"
        );
        assert_eq!(p.r.cursor_place(0), place, "{what}: cursor_place");
        assert_eq!(p.r.at_end(0), p.c.at_end(0), "{what}: at_end gleich");
        assert!(!p.r.at_end(0), "{what}: in der Mitte nicht am Ende");
        // An das Ende springen
        seek_c(&mut p, 0, 0, 2, "Sprung ans Ende");
        p.take_over();
        let what = format!("{format:?} Zeiger am Ende");
        assert!(p.r.at_end(0), "{what}: nicht am Ende");
        assert_eq!(p.r.at_end(0), p.c.at_end(0), "{what}: at_end gleich");
        assert_eq!(
            p.r.cursor_sector(0),
            p.c.cursor_sector(0),
            "{what}: cursor_sector gleich"
        );
        assert_eq!(p.r.files[0].previous, 309, "{what}: vorheriger Cluster");
    }
}

/// Dateinummern ausserhalb von `files` dürfen nicht abbrechen und keine Befehle auslösen.
#[test]
fn out_of_range_file_numbers_are_graceful() {
    let format = F32;
    let disk = format.disk(91);
    let mut p = Pair::ready(format, &disk);
    // Anfangszustand des Anhängens: Suche ab dem zuletzt vergebenen Cluster
    let state = p.r.new_append(77);
    assert_eq!(state.previous, 77, "previous");
    assert_eq!(state.search, p.r.last_allocated, "search");
    assert_eq!(state.phase, AppendPhase::FindFreeSpace, "phase");
    let mut state = p.r.new_append(0);
    p.r.update_size(99);
    p.r.unlock(99);
    assert_eq!(p.r.next_of(99, 2), Err(Wait::Failed));
    assert_eq!(p.r.cursor_sector(99), 0);
    assert_eq!(p.r.cursor_place(99), 0);
    assert!(p.r.at_end(99));
    assert_eq!(p.r.save_entry(99, Save::Normal), Err(Wait::Failed));
    assert_eq!(p.r.append_step(99, &mut state), Err(Wait::Failed));
    assert_eq!(p.r.append_continue(99), Err(Wait::Failed));
    assert_eq!(p.r.append(99), Err(Wait::Failed));
    assert!(
        p.r.card.log.is_empty(),
        "keine Befehle für ungültige Dateinummern"
    );
}

/// `update_size` und `unlock` mit gesperrten Plätzen: auf der C-Seite über die Shim-Funktionen
/// nicht erreichbar (`update_size` gar nicht, gesperrte Plätze setzt nur der Schreibzugriff aus
/// T-1648), darum bleibt dieser Test auf der Rust-Seite.
#[test]
fn update_size_and_unlock_rust_only() {
    let disk = F32.disk(95);
    let mut fs = Fs::new(disk);
    fs.files[0].size = 100;
    fs.files[0].cursor = 250;
    fs.update_size(0);
    assert_eq!(fs.files[0].size, 250, "update_size hebt die Länge an");
    fs.files[0].cursor = 50;
    fs.update_size(0);
    assert_eq!(fs.files[0].size, 250, "update_size senkt die Länge nicht");
    fs.files[0].locked = Some(2);
    fs.files[0].retained = Some(3);
    fs.cache[2].locked = true;
    fs.cache[3].retain = 2;
    fs.unlock(0);
    assert_eq!(fs.files[0].locked, None, "Sperre am Griff gelöst");
    assert_eq!(fs.files[0].retained, None, "Halten am Griff gelöst");
    assert!(!fs.cache[2].locked, "Sperre im Zwischenspeicher gelöst");
    assert_eq!(fs.cache[3].retain, 1, "retain um eins verringert");
    fs.files[0].retained = Some(3);
    fs.cache[3].retain = 0;
    fs.unlock(0);
    assert_eq!(fs.cache[3].retain, 0, "retain läuft nicht unter 0");
}

/// `save_entry` mit negativem Eintrag-Index: die Zusicherung in C greift erst, nachdem der
/// Sektor zwischengespeichert wurde (Befehle an die Karte und Dirty-Vermerk happen vorher auf
/// beiden Seiten), danach ist das Dateisystem auf beiden Seiten fatal und der Aufruf misslingt.
#[test]
fn save_entry_negative_index_goes_fatal_on_both_sides() {
    for (format, seed) in [(F32, 101), (F16, 102)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 2;
        format.occupy(&mut disk, b"A       BIN", 300, 310);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let what = format!("{format:?} negativer Eintrag");
        p.c.set_file(
            0,
            1,
            mode::APPEND,
            300,
            10 * format.cluster_bytes(),
            root,
            -1,
        );
        p.take_over();
        assert_eq!(p.r.files[0].entry.index, -1, "{what}: Index übernommen");
        let mut failed = false;
        for _ in 0..1000 {
            let c_status = p.c.save_entry(0, 0);
            let r_step = p.r.save_entry(0, Save::Normal);
            assert_eq!(status(&r_step), c_status, "{what}: Status");
            if c_status == 2 {
                failed = true;
                break;
            }
            assert_eq!(c_status, 0, "{what}: unerwarteter Status");
            let c = p.c.poll_card();
            let r = p.r.poll_card();
            assert_eq!(r, c, "{what}: poll_card");
            p.check(&what);
        }
        assert!(failed, "{what}: muss mit Failed enden");
        // Letzter Vergleich im fatalen Zustand, ohne die Karte weiter zu bewegen
        p.check(&what);
        assert_eq!(p.r.state, State::Fatal, "{what}: Rust fatal");
        assert_eq!(p.r.error, Error::Generic, "{what}: Rust Fehler");
        assert_eq!(p.c.get("state", 0), 1, "{what}: C fatal");
        assert_eq!(p.c.get("error", 0), 1, "{what}: C Fehler");
    }
}

/// `next_of` bei einer fortlaufenden Datei hinter dem Anfang des freien Bereichs: die
/// Zusicherung in C verletzt, ihr Rückgabewert wird ignoriert, zurück kommt trotzdem
/// `cluster + 1` mit Erfolgsstatus; das Dateisystem ist auf beiden Seiten fatal.
#[test]
fn next_of_past_free_area_goes_fatal_on_both_sides() {
    for (format, seed) in [(F32, 111), (F16, 112)] {
        let disk = format.disk(seed);
        let mut p = Pair::ready(format, &disk);
        let root = root_sector(format);
        let what = format!("{format:?} next_of hinter dem freien Bereich");
        p.c.set_file(
            0,
            1,
            mode::APPEND | mode::CONTIGUOUS,
            3,
            format.cluster_bytes(),
            root,
            0,
        );
        p.take_over();
        let free_first = p.r.files[FREE].first;
        let mut c_next = 0;
        let c_status = p.c.file_next(0, free_first, &mut c_next);
        let r_step = p.r.next_of(0, free_first);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        assert_eq!(c_status, 1, "{what}: C meldet Erfolg trotz Zusicherung");
        assert_eq!(
            r_step,
            Ok(free_first + 1),
            "{what}: Rust liefert cluster + 1"
        );
        assert_eq!(c_next, free_first + 1, "{what}: C liefert cluster + 1");
        p.check(&what);
        assert_eq!(p.r.state, State::Fatal, "{what}: Rust fatal");
        assert_eq!(p.r.error, Error::Generic, "{what}: Rust Fehler");
        assert_eq!(p.c.get("state", 0), 1, "{what}: C fatal");
        assert_eq!(p.c.get("error", 0), 1, "{what}: C Fehler");
    }
}
