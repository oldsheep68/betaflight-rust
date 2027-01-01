// SPDX-License-Identifier: GPL-3.0-or-later
//! Start, freier Bereich und regelmässiger Aufruf gegen das C-Original (T-1654). Die
//! Start-Vergleiche beginnen vorn: `Pair::new`, dann geht jeder `poll` an beide Seiten
//! (`p.c`, `p.r`) und nach jedem Schritt vergleicht `check` Zustand, Zwischenspeicher und
//! Befehle an die Karte.
mod common;
use common::*;

use bf_fat::format;
use bf_oracle_fc::fat::PARTITION;

/// Pollt beide Seiten und vergleicht danach.
fn poll_both(p: &mut Pair, what: &str) {
    p.c.poll();
    p.r.poll();
    p.check(what);
}

/// Die Befehlsprotokolle nach erfolgreichem Vergleich leeren, damit sie nicht überlaufen.
fn clear_logs_if_long(p: &mut Pair) {
    if p.r.card.log.len() > 4096 {
        p.c.disk_mut().log.clear();
        p.r.card.log.clear();
    }
}

/// Pollt beide Seiten bis beide bereit sind. `check` läuft nach jedem Aufruf und vergleicht
/// den Zustand, darum müssen beide Seiten im Gleichschritt bereit werden.
fn start_both(p: &mut Pair, what: &str) {
    for runde in 0..1_000_000 {
        poll_both(p, &format!("{what} Runde {runde}"));
        clear_logs_if_long(p);
        if p.r.state == State::Ready {
            assert_eq!(p.c.get("state", 0), 3, "{what}: C ist nicht bereit");
            return;
        }
    }
    panic!("{what}: wird nicht bereit");
}

/// `opened` auf beiden Seiten gleich? C: 0 läuft, 1 gelungen, 2 misslungen.
fn opened_eq(c: i32, r: Opened) -> bool {
    matches!(
        (c, r),
        (0, Opened::Pending) | (1, Opened::Yes) | (2, Opened::No)
    )
}

/// Pollt beide Seiten, bis die Datei geöffnet ist, und vergleicht das Ergebnis.
fn wait_opened(p: &mut Pair, file: usize, what: &str) {
    for runde in 0..100_000 {
        if p.r.files[file].opened != Opened::Pending {
            break;
        }
        poll_both(p, &format!("{what} öffnen {runde}"));
        clear_logs_if_long(p);
    }
    let c = p.c.opened(file as i32);
    let r = p.r.files[file].opened;
    assert!(opened_eq(c, r), "{what}: opened: C {c}, Rust {r:?}");
    assert_eq!(r, Opened::Yes, "{what}: öffnen misslungen");
}

/// Start bis `State::Ready` und 50 Aufrufe weiter, mit allen Formaten und verzögerter Karte.
#[test]
fn start_until_ready() {
    for (format, seed) in [(F32, 401), (F16, 402), (F32_BIG, 403)] {
        for max_delay in [0, 3] {
            let mut disk = format.disk(seed);
            disk.max_delay = max_delay;
            let mut p = Pair::new(format, &disk);
            let what = format!("{format:?} Verzögerung {max_delay}");
            start_both(&mut p, &what);
            // 50 Aufrufe weiter
            for i in 0..50 {
                poll_both(&mut p, &format!("{what} weiter {i}"));
            }
            clear_logs_if_long(&mut p);
            // Der freie Bereich ist belegt und auf beiden Seiten gleich gross
            assert!(p.r.free_space() > 0, "{what}: kein freier Bereich");
            assert_eq!(
                p.r.free_space(),
                p.c.free_space(),
                "{what}: freier Platz verschieden"
            );
            p.check_disks(&what);
        }
    }
}

/// Startet beide Seiten auf einer Karte mit belegten Bereichen und prüft am Ende die Karten.
fn start_occupied(format: Format, seed: u32, ranges: &[(&[u8; 11], u32, u32)], what: &str) -> Pair {
    let mut disk = format.disk(seed);
    for (name, first, end) in ranges {
        format.occupy(&mut disk, name, *first, *end);
    }
    let mut p = Pair::new(format, &disk);
    start_both(&mut p, what);
    assert!(p.r.free_space() > 0, "{what}: kein freier Bereich");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz verschieden"
    );
    p.check_disks(what);
    p
}

/// Karten mit mehreren belegten Bereichen: der grösste freie Bereich liegt vorn, in der
/// Mitte oder hinten; der freie Bereich muss dort landen.
#[test]
fn start_with_occupied_areas() {
    // F32: 66000 Cluster, Ende 66002
    let p = start_occupied(
        F32,
        411,
        &[(b"A       BIN", 30000, 66002), (b"B       BIN", 100, 200)],
        "F32 vorn",
    );
    assert!(
        p.r.files[FREE].first >= 200 && p.r.files[FREE].first < 30000,
        "F32 vorn: freier Bereich bei {}",
        p.r.files[FREE].first
    );
    let p = start_occupied(
        F32,
        412,
        &[
            (b"A       BIN", 1000, 20000),
            (b"B       BIN", 40000, 66002),
        ],
        "F32 mitte",
    );
    assert!(
        p.r.files[FREE].first >= 20000 && p.r.files[FREE].first < 40000,
        "F32 mitte: freier Bereich bei {}",
        p.r.files[FREE].first
    );
    let p = start_occupied(
        F32,
        413,
        &[(b"A       BIN", 3, 60000), (b"B       BIN", 61000, 62000)],
        "F32 hinten",
    );
    assert!(
        p.r.files[FREE].first >= 62000,
        "F32 hinten: freier Bereich bei {}",
        p.r.files[FREE].first
    );
    // F16: 8000 Cluster, Ende 8002
    let p = start_occupied(
        F16,
        414,
        &[(b"A       BIN", 4000, 8002), (b"B       BIN", 100, 200)],
        "F16 vorn",
    );
    assert!(
        p.r.files[FREE].first < 4000,
        "F16 vorn: freier Bereich bei {}",
        p.r.files[FREE].first
    );
    let p = start_occupied(
        F16,
        415,
        &[(b"A       BIN", 1000, 3000), (b"B       BIN", 5000, 8002)],
        "F16 mitte",
    );
    assert!(
        p.r.files[FREE].first >= 3000 && p.r.files[FREE].first < 5000,
        "F16 mitte: freier Bereich bei {}",
        p.r.files[FREE].first
    );
    let p = start_occupied(
        F16,
        416,
        &[(b"A       BIN", 3, 7000), (b"B       BIN", 7100, 7200)],
        "F16 hinten",
    );
    assert!(
        p.r.files[FREE].first >= 7200,
        "F16 hinten: freier Bereich bei {}",
        p.r.files[FREE].first
    );
}

/// Fast volle Karte: das grösste Loch ist zu klein für `FREESPAC.E`, die Datei bleibt leer.
#[test]
fn start_on_almost_full_card() {
    // F32: nur ein Loch zu 101 Clustern bei 33000..33101, der Rest ist belegt
    let mut disk = F32.disk(421);
    F32.occupy(&mut disk, b"A       BIN", 3, 33000);
    F32.occupy(&mut disk, b"B       BIN", 33101, 66002);
    let mut p = Pair::new(F32, &disk);
    let what = "fast voll";
    start_both(&mut p, what);
    assert_eq!(p.r.free_space(), 0, "{what}: freier Bereich nicht leer");
    assert_eq!(p.c.free_space(), 0, "{what}: C freier Bereich nicht leer");
    assert_eq!(
        p.r.files[FREE].first, 0,
        "{what}: freier Bereich hat Cluster"
    );
    p.check_disks(what);
}

/// Karte aus einem ersten Lauf mit fertigem `FREESPAC.E` nochmals von vorn starten.
#[test]
fn start_on_used_card() {
    for (format, seed) in [(F32, 431), (F16, 432)] {
        let disk = format.disk(seed);
        // Erster Lauf: C startet bis zum fertigen Dateisystem, Rust übernimmt Karte und Zustand
        let p = Pair::ready(format, &disk);
        let free = p.r.free_space();
        assert!(free > 0, "{format:?}: erster Lauf ohne freien Bereich");
        // Karte des ersten Laufs nochmals benutzen, beide Seiten starten von vorn
        let mut wieder = Disk::new(p.r.card.total, seed + 1);
        wieder.sectors = p.r.card.sectors.clone();
        let mut q = Pair::new(format, &wieder);
        let what = format!("{format:?} zweiter Lauf");
        start_both(&mut q, &what);
        assert_eq!(q.r.free_space(), free, "{what}: freier Platz");
        assert_eq!(
            q.r.free_space(),
            q.c.free_space(),
            "{what}: freier Platz gegen C"
        );
        q.check_disks(&what);
    }
}

/// Auf einer kaputten Karte vergleichen sich nur `state` und `error`: C setzt beim Parsen
/// schon Felder des Datenträgers, die Rust erst bei Erfolg übernimmt.
fn bad_card(format: Format, disk: &Disk, what: &str, error: Error) {
    let mut p = Pair::new(format, disk);
    for runde in 0..100 {
        p.c.poll();
        p.r.poll();
        assert_eq!(
            p.r.state as u32,
            p.c.get("state", 0),
            "{what}: state Runde {runde}"
        );
        assert_eq!(
            p.r.error as u32,
            p.c.get("error", 0),
            "{what}: error Runde {runde}"
        );
    }
    assert_eq!(p.r.state, State::Fatal, "{what}: nicht fatal");
    assert_eq!(p.r.error, error, "{what}: falscher Fehler");
}

/// Falsche Signatur, keine Partition, falsche Sektorgrösse und eine zu kleine Karte (FAT12).
#[test]
fn start_on_bad_cards() {
    // Falsche Signatur im MBR
    let mut disk = F32.disk(801);
    disk.sectors.insert(0, [0; BLOCK]);
    bad_card(F32, &disk, "falsche Signatur", Error::BadMbr);

    // Keine Partition in der MBR
    let mut disk = F32.disk(802);
    let mut mbr = F32.mbr();
    mbr[446 + 4] = 0; // Partitionstyp ungültig
    disk.sectors.insert(0, mbr);
    bad_card(F32, &disk, "keine Partition", Error::BadMbr);

    // Falsche Sektorgrösse im Volume-Header
    let mut disk = F32.disk(803);
    let mut volume = F32.volume();
    volume[11..13].copy_from_slice(&1024u16.to_le_bytes());
    disk.sectors.insert(PARTITION, volume);
    bad_card(
        F32,
        &disk,
        "falsche Sektorgrösse",
        Error::BadFilesystemHeader,
    );

    // Zu kleine Karte: FAT12 wird nicht unterstützt
    let small = Format {
        fat32: false,
        sectors_per_cluster: 1,
        clusters: 4000,
    };
    let disk = small.disk(804);
    bad_card(small, &disk, "FAT12", Error::BadFilesystemHeader);
}

/// Schreibt `data` vollständig auf beide Seiten, in Stücken zu 1 bis 200 Bytes, mit
/// Vergleich nach jedem Stück.
fn write_all(p: &mut Pair, file: usize, data: &[u8], rng: &mut Rng, what: &str) {
    let mut done = 0;
    for runde in 0..1_000_000 {
        if done >= data.len() {
            return;
        }
        let n = ((rng.next_u32() % 200) + 1) as usize;
        let n = n.min(data.len() - done);
        let chunk = &data[done..done + n];
        let c_n = p.c.write(file as i32, chunk) as usize;
        let r_n = p.r.write(file, chunk);
        assert_eq!(r_n, c_n, "{what}: Schreibzahl Runde {runde}");
        p.check(&format!("{what} schreiben Runde {runde}"));
        done += r_n;
        if r_n < n {
            // Die Karte ist beschäftigt, weiter pollen
            poll_both(p, &format!("{what} schreiben Runde {runde}"));
        }
        clear_logs_if_long(p);
    }
    panic!("{what}: Schreiben kommt nicht voran");
}

/// Schliesst die Datei auf beiden Seiten und pollt, bis der Griff frei ist.
fn close_and_wait(p: &mut Pair, file: usize, what: &str) {
    for runde in 0..100_000 {
        if p.r.files[file].kind == Kind::None {
            break;
        }
        if !p.r.files[file].is_busy() {
            let c_ok = p.c.close(file as i32);
            let r_ok = p.r.close(file);
            assert_eq!(r_ok, c_ok, "{what}: close");
            p.check(&format!("{what} close"));
        }
        poll_both(p, &format!("{what} close Runde {runde}"));
        clear_logs_if_long(p);
    }
    assert_eq!(
        p.r.files[file].kind,
        Kind::None,
        "{what}: wird nicht geschlossen"
    );
    assert_eq!(
        p.c.get("file.kind", file as i32),
        0,
        "{what}: C hat die Datei noch offen"
    );
}

/// Ganzer Ablauf mit `poll` auf beiden Seiten: `mkdir`, `chdir`, zwei Logdateien im Modus
/// `as` mit je 300 kB, `close`, am Ende `destroy(false)` bis `true`.
#[test]
fn workflow_with_poll() {
    let format = F32;
    let mut disk = format.disk(501);
    disk.max_delay = 3;
    let mut p = Pair::ready(format, &disk);
    // Datum und Uhrzeit auf beiden Seiten gleich stellen
    p.c.clock(2026, 12, 30, 23, 59, 58);
    p.r.stamp = (format::date(2026, 12, 30), format::time(23, 59, 58));
    let what = "Ablauf";
    let mut rng = Rng::new(5011);

    // Ordner anlegen und wechseln
    let c_folder = p.c.mkdir("LOGS");
    let r_folder = p.r.mkdir("LOGS");
    assert_eq!(
        r_folder.map(|h| h as i32),
        (c_folder >= 0).then_some(c_folder),
        "{what}: mkdir-Griff"
    );
    let folder = r_folder.expect("kein Griff frei");
    wait_opened(&mut p, folder, what);
    let c_ok = p.c.chdir(c_folder);
    let r_ok = p.r.chdir(Some(folder));
    assert_eq!(r_ok, c_ok, "{what}: chdir");
    p.check(&format!("{what} chdir"));

    // Zwei Logdateien im Modus as mit je 300 kB in Stücken zu 1 bis 200 Bytes. Der freie
    // Bereich ist exklusiv vergeben, darum wird jede Datei geschlossen, bevor die nächste
    // geöffnet wird.
    let mut contents = Vec::new();
    for name in ["LOG00001.BFL", "LOG00002.BFL"] {
        let c_h = p.c.open(name, "as");
        let r_h = p.r.open(name, "as");
        assert_eq!(
            r_h.map(|h| h as i32),
            (c_h >= 0).then_some(c_h),
            "{what}: open-Griff"
        );
        let h = r_h.expect("kein Griff frei");
        wait_opened(&mut p, h, what);
        let mut data = vec![0u8; 300 * 1024];
        rng.bytes(&mut data);
        write_all(&mut p, h, &data, &mut rng, what);
        close_and_wait(&mut p, h, what);
        contents.push(data);
    }

    // Am Ende destroy(false), bis es true liefert
    let mut destroyed = false;
    for runde in 0..100_000 {
        let c_ok = p.c.destroy(false);
        let r_ok = p.r.destroy(false);
        assert_eq!(r_ok, c_ok, "{what}: destroy Runde {runde}");
        p.check(&format!("{what} destroy Runde {runde}"));
        if r_ok {
            destroyed = true;
            break;
        }
        clear_logs_if_long(&mut p);
    }
    assert!(destroyed, "{what}: destroy wird nicht fertig");

    // Karten gleich, Dateien in Ordnung, Inhalt gleich dem geschriebenen
    let found = p.check_disks(what);
    for (name, data) in ["LOGS/LOG00001.BFL", "LOGS/LOG00002.BFL"]
        .iter()
        .zip(&contents)
    {
        let f = found
            .iter()
            .find(|f| f.name == *name)
            .unwrap_or_else(|| panic!("{what}: {name} fehlt"));
        assert_eq!(
            format.content(&p.r.card, f),
            *data,
            "{what}: Inhalt von {name}"
        );
    }
}

/// Nach `destroy(true)` und `restart` beginnt Rust neu und wird wieder bereit. C hat keinen
/// Neustart, darum läuft dieser Schritt nur auf der Rust-Seite; der freie Platz muss mit dem
/// der C-Seite übereinstimmen, die den ersten Lauf gemacht hat.
#[test]
fn destroy_dirty_and_restart() {
    let format = F32;
    let disk = format.disk(601);
    let mut p = Pair::ready(format, &disk);
    let free = p.r.free_space();
    assert!(free > 0, "kein freier Bereich");
    assert_eq!(free, p.c.free_space(), "freier Platz gegen C");

    // Zerstören ohne zu speichern und neu beginnen
    assert!(p.r.destroy(true), "destroy(true)");
    assert_eq!(p.r.state, State::Unknown, "Zustand nach destroy");
    assert_eq!(p.r.last_allocated, 0, "last_allocated nach destroy");
    p.r.restart();
    assert_eq!(p.r.state, State::Initialization, "Zustand nach restart");
    for runde in 0..1_000_000 {
        if p.r.state == State::Ready {
            break;
        }
        p.r.poll();
        if runde == 999_999 {
            panic!("wird nach restart nicht bereit");
        }
    }
    assert_eq!(p.r.state, State::Ready, "nach restart nicht bereit");
    // FREESPAC.E liegt schon auf der Karte, der freie Platz bleibt gleich
    assert_eq!(p.r.free_space(), free, "freier Platz nach restart");
    assert_eq!(p.r.free_space(), p.c.free_space(), "freier Platz gegen C");
    p.check_disks("restart");
}

/// Übertragungsfehler beim Start: beide Seiten werden gleichzeitig bereit.
#[test]
fn start_with_failures() {
    for (format, seed) in [(F32, 701), (F16, 702)] {
        let mut disk = format.disk(seed);
        disk.failures = 20;
        let mut p = Pair::new(format, &disk);
        let what = format!("{format:?} Fehler 20");
        let mut c_at = None;
        let mut r_at = None;
        for runde in 0..1_000_000 {
            p.c.poll();
            p.r.poll();
            p.check(&format!("{what} Runde {runde}"));
            if c_at.is_none() && p.c.get("state", 0) == 3 {
                c_at = Some(runde);
            }
            if r_at.is_none() && p.r.state == State::Ready {
                r_at = Some(runde);
            }
            if c_at.is_some() && r_at.is_some() {
                break;
            }
            clear_logs_if_long(&mut p);
        }
        assert_eq!(c_at, r_at, "{what}: bereit zu verschiedenen Zeiten");
        assert!(c_at.is_some(), "{what}: wird nicht bereit");
        p.check_disks(&what);
    }
}

/// Nach erfolgreichem `destroy` ist alles ausser Karte und Zeitstempel auf Anfang
/// zurückgesetzt (in C das `memset` über das ganze `afatfs`).
fn assert_reset(r: &Fs<Disk>, what: &str) {
    let frisch = Fs::new(r.card.clone());
    assert_eq!(r.state, State::Unknown, "{what}: state");
    assert_eq!(r.init, Init::ReadMbr, "{what}: init");
    assert_eq!(r.error, Error::None, "{what}: error");
    assert!(!r.full, "{what}: full");
    assert_eq!(r.partition, 0, "{what}: partition");
    assert_eq!(r.volume, format::Volume::NONE, "{what}: volume");
    assert_eq!(r.last_allocated, 0, "{what}: last_allocated");
    assert_eq!(r.data, frisch.data, "{what}: Sektoren im Zwischenspeicher");
    assert_eq!(r.cache, frisch.cache, "{what}: Zwischenspeicher");
    assert_eq!(r.timer, 0, "{what}: timer");
    assert_eq!(r.dirty, 0, "{what}: dirty");
    assert!(!r.flushing, "{what}: flushing");
    assert_eq!(r.files, frisch.files, "{what}: Dateigriffe");
}

/// Grenzfall der Suche: das grösste Loch ist genau so gross, dass sich mit
/// `AFATFS_FREEFILE_LEAVE_CLUSTERS` = 100 ein freier Bereich ergibt, mit 101 jedoch
/// keiner. F32 hat 128 Einträge je FAT-Sektor, F16 hat 256.
#[test]
fn start_with_hole_at_leave_boundary() {
    // F32: Loch von genau 229 Clustern ab 12800 (Vielfaches von 128).
    let p = start_occupied(
        F32,
        441,
        &[(b"A       BIN", 3, 12800), (b"B       BIN", 13029, 66002)],
        "F32 Loch 229",
    );
    assert_eq!(p.r.files[FREE].first, 12800, "F32 Loch 229: Anfang");
    assert_eq!(p.r.free_space(), 129 * 512, "F32 Loch 229: freier Platz");
    // F16: Loch von genau 357 Clustern ab 2560 (Vielfaches von 256).
    let p = start_occupied(
        F16,
        442,
        &[(b"A       BIN", 3, 2560), (b"B       BIN", 2917, 8002)],
        "F16 Loch 357",
    );
    assert_eq!(p.r.files[FREE].first, 2560, "F16 Loch 357: Anfang");
    assert_eq!(p.r.free_space(), 257 * 2048, "F16 Loch 357: freier Platz");
}

/// Ein Loch aus genau einem Cluster an einer FAT-Sektorgrenze: C setzt das Suchende auf
/// Anfang + 1, missst darum die Länge 1 und sucht ab der nächsten Sektorgrenze weiter.
/// Ein Anfang + 2 verschöbe die Längenmessung und damit den gefundenen Bereich.
#[test]
fn start_with_single_cluster_hole() {
    let mut disk = F32.disk(443);
    F32.occupy(&mut disk, b"A       BIN", 3, 12800);
    F32.occupy(&mut disk, b"B       BIN", 12801, 12802);
    F32.occupy(&mut disk, b"C       BIN", 13101, 66002);
    let mut p = Pair::new(F32, &disk);
    let what = "Einzelcluster-Loch";
    start_both(&mut p, what);
    // C missst das erste Loch mit Länge 1; das Loch ab 12928 ist 173 Cluster gross und
    // bleibt nach dem Abrunden zu klein für den freien Bereich.
    assert_eq!(p.r.free_space(), 0, "{what}: freier Platz");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz gegen C"
    );
    assert_eq!(
        p.r.files[FREE].first,
        p.c.get("file.first", FREE as i32),
        "{what}: Anfang gegen C"
    );
    p.check_disks(what);
}

/// Zwei gleich grosse Löcher: C behält das erste, weil ein neues Loch strikt grösser
/// sein muss; ein `>=` nahm das zweite und legte den freien Bereich woanders hin.
#[test]
fn start_with_equal_holes() {
    let p = start_occupied(
        F32,
        444,
        &[
            (b"A       BIN", 3, 12800),
            (b"B       BIN", 13029, 25600),
            (b"C       BIN", 25829, 66002),
        ],
        "zwei gleiche Löcher",
    );
    // Beide Löcher sind 229 Cluster gross; C nimmt das erste ab 12800.
    assert_eq!(p.r.files[FREE].first, 12800, "zwei gleiche Löcher: Anfang");
    assert_eq!(
        p.r.free_space(),
        129 * 512,
        "zwei gleiche Löcher: freier Platz"
    );
}

/// Auf der Karte liegt `FREESPAC.E` mit genau 1 Byte: C sieht `logicalSize > 0` und ist
/// nach dem Öffnen sofort fertig; ein Vergleich `> 1` suchte stattdessen einen neuen
/// Bereich und verliefe sich im Ablauf.
#[test]
fn start_with_tiny_existing_freefile() {
    let disk = F32.disk(451);
    let p = Pair::ready(F32, &disk);
    let name = format::short_name("FREESPAC.E");
    let mut wieder = Disk::new(p.r.card.total, 452);
    wieder.sectors = p.r.card.sectors.clone();
    let mut gefunden = 0;
    for sector in wieder.sectors.values_mut() {
        for eintrag in sector.chunks_mut(32) {
            if eintrag[..11] == name[..] && eintrag[11] & format::attrib::VOLUME_ID == 0 {
                eintrag[28..32].copy_from_slice(&1u32.to_le_bytes());
                gefunden += 1;
            }
        }
    }
    assert_eq!(gefunden, 1, "FREESPAC.E-Eintrag auf der Karte");
    let mut q = Pair::new(F32, &wieder);
    let what = "FREESPAC.E mit 1 Byte";
    start_both(&mut q, what);
    assert_eq!(q.r.free_space(), 1, "{what}: freier Platz");
    assert_eq!(q.c.free_space(), 1, "{what}: C freier Platz");
    for i in 0..50 {
        poll_both(&mut q, &format!("{what} weiter {i}"));
    }
    q.check_disks(what);
}

/// `destroy(false)` direkt nach dem Start: offen sind nur der freie Bereich und der
/// aktuelle Ordner. Beide Seiten müssen Runde für Runde gleich antworten, und am Ende
/// ist alles auf Anfang zurückgesetzt.
#[test]
fn destroy_right_after_start() {
    let disk = F32.disk(461);
    let mut p = Pair::ready(F32, &disk);
    let what = "destroy nach Start";
    let mut runde = 0;
    loop {
        let c_ok = p.c.destroy(false);
        let r_ok = p.r.destroy(false);
        assert_eq!(r_ok, c_ok, "{what}: Runde {runde}");
        p.check(&format!("{what} Runde {runde}"));
        runde += 1;
        if r_ok {
            break;
        }
        assert!(runde < 100, "{what}: wird nicht fertig");
    }
    assert_reset(&p.r, what);
}

/// `destroy(false)` mit zwei lesend geöffneten Dateien: Der Zwischenspeicher ist sauber,
/// darum kommt bereits der erste Aufruf zur Zählung der offenen Griffe. Die Zählung muss
/// stimmen, sonst räumt eine Seite vorzeitig ab, während C noch wartet.
#[test]
fn destroy_with_open_read_files() {
    let mut disk = F32.disk(465);
    F32.occupy(&mut disk, b"A       BIN", 3, 100);
    F32.occupy(&mut disk, b"B       BIN", 200, 300);
    let mut p = Pair::ready(F32, &disk);
    let what = "destroy mit lesend offenen Dateien";
    for name in ["A.BIN", "B.BIN"] {
        let c_h = p.c.open(name, "r");
        let r_h = p.r.open(name, "r");
        assert_eq!(
            r_h.map(|h| h as i32),
            (c_h >= 0).then_some(c_h),
            "{what}: open {name}"
        );
        let h = r_h.expect("kein Griff frei");
        wait_opened(&mut p, h, what);
    }
    let mut runde = 0;
    loop {
        let c_ok = p.c.destroy(false);
        let r_ok = p.r.destroy(false);
        assert_eq!(r_ok, c_ok, "{what}: Runde {runde}");
        p.check(&format!("{what} Runde {runde}"));
        runde += 1;
        if r_ok {
            break;
        }
        assert!(runde < 100, "{what}: wird nicht fertig");
    }
    assert_reset(&p.r, what);
}

/// `destroy(false)` mit zwei offenen Dateien, deren Schliessen noch speichern muss:
/// beide Seiten müssen Runde für Runde gleich antworten, bis alles geschlossen und
/// geschrieben ist.
#[test]
fn destroy_with_open_files() {
    let disk = F32.disk(462);
    let mut p = Pair::ready(F32, &disk);
    let what = "destroy mit offenen Dateien";
    for name in ["ERSTE.BIN", "ZWEITE.BIN"] {
        let c_h = p.c.open(name, "a");
        let r_h = p.r.open(name, "a");
        assert_eq!(
            r_h.map(|h| h as i32),
            (c_h >= 0).then_some(c_h),
            "{what}: open {name}"
        );
        let h = r_h.expect("kein Griff frei");
        wait_opened(&mut p, h, what);
    }
    let mut runde = 0;
    loop {
        let c_ok = p.c.destroy(false);
        let r_ok = p.r.destroy(false);
        assert_eq!(r_ok, c_ok, "{what}: Runde {runde}");
        p.check(&format!("{what} Runde {runde}"));
        runde += 1;
        if r_ok {
            break;
        }
        assert!(runde < 1000, "{what}: wird nicht fertig");
        clear_logs_if_long(&mut p);
    }
    assert_reset(&p.r, what);
}

/// `destroy(false)`, wenn nach dem Schliessen des aktuellen Ordners nur noch der freie
/// Bereich offen ist: genau ein Griff zählt, der Vergleich muss genau treffen.
#[test]
fn destroy_with_one_open_handle() {
    let disk = F32.disk(463);
    let mut p = Pair::ready(F32, &disk);
    let what = "destroy mit einem Griff";
    let c_ok = p.c.close(CWD as i32);
    let r_ok = p.r.close(CWD);
    assert_eq!(r_ok, c_ok, "{what}: close");
    assert!(r_ok, "{what}: close angenommen");
    for runde in 0..1000 {
        if p.r.files[CWD].kind == Kind::None {
            break;
        }
        poll_both(&mut p, &format!("{what} schliessen {runde}"));
    }
    assert_eq!(p.r.files[CWD].kind, Kind::None, "{what}: Ordner noch offen");
    assert_eq!(
        p.c.get("file.kind", CWD as i32),
        0,
        "{what}: C Ordner noch offen"
    );
    p.check(&format!("{what} geschlossen"));
    let mut runde = 0;
    loop {
        let c_ok = p.c.destroy(false);
        let r_ok = p.r.destroy(false);
        assert_eq!(r_ok, c_ok, "{what}: Runde {runde}");
        p.check(&format!("{what} Runde {runde}"));
        runde += 1;
        if r_ok {
            break;
        }
        assert!(runde < 100, "{what}: wird nicht fertig");
    }
    assert_reset(&p.r, what);
}

/// `destroy(true)` bricht ohne zu speichern ab und setzt trotzdem alles ausser Karte
/// und Zeitstempel auf Anfang; C memsets das ganze `afatfs`.
#[test]
fn destroy_dirty_resets() {
    let disk = F32.disk(464);
    let mut p = Pair::ready(F32, &disk);
    let what = "destroy dirty";
    let c_ok = p.c.destroy(true);
    let r_ok = p.r.destroy(true);
    assert_eq!(r_ok, c_ok, "{what}: destroy(true)");
    assert!(r_ok, "{what}: destroy(true) angenommen");
    p.check(what);
    assert_reset(&p.r, what);
}

/// Grenzfall der Schwelle in C (`bestGapLength > AFATFS_FREEFILE_LEAVE_CLUSTERS + 1`,
/// asyncfatfs.c:3483): Ein gemessenes Loch von genau 100 Clustern darf den Zweig nicht
/// betreten. Mit der Schwelle 99 (`+ 1` zu `- 1` verändert) bliebe nach dem Abzug 0 Cluster
/// übrig und `length - 1` liefe über; der Lauf diverge von C. Das Loch beginnt sektorbündig,
/// damit die Suche es in voller Länge misst. F32 hat 128, F16 256 Einträge je FAT-Sektor.
#[test]
fn start_with_hole_below_leave_threshold() {
    // F32: Loch von genau 100 Clustern ab 12800 (Vielfaches von 128)
    let mut disk = F32.disk(471);
    F32.occupy(&mut disk, b"A       BIN", 3, 12800);
    F32.occupy(&mut disk, b"B       BIN", 12900, 66002);
    let mut p = Pair::new(F32, &disk);
    let what = "F32 Loch 100";
    start_both(&mut p, what);
    assert_eq!(p.r.free_space(), 0, "{what}: freier Platz");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz gegen C"
    );
    assert_eq!(
        p.r.files[FREE].first, 0,
        "{what}: Anfang des freien Bereichs"
    );
    p.check_disks(what);

    // F16: Loch von genau 100 Clustern ab 2560 (Vielfaches von 256)
    let mut disk = F16.disk(472);
    F16.occupy(&mut disk, b"A       BIN", 3, 2560);
    F16.occupy(&mut disk, b"B       BIN", 2660, 8002);
    let mut p = Pair::new(F16, &disk);
    let what = "F16 Loch 100";
    start_both(&mut p, what);
    assert_eq!(p.r.free_space(), 0, "{what}: freier Platz");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz gegen C"
    );
    assert_eq!(
        p.r.files[FREE].first, 0,
        "{what}: Anfang des freien Bereichs"
    );
    p.check_disks(what);
}

/// Grenzfall der Rundung in C (asyncfatfs.c:3487): Die Länge des freien Bereichs wird zu
/// `((Länge - 1) & ~(Einträge - 1)) + 1` abgerundet und bleibt so kongruent 1 modulo der
/// Einträge je FAT-Sektor. Ist die Restlänge nach dem Abzug der 100 Cluster genau ein
/// Vielfaches davon, bleibt nach dem Abrunden 1 Cluster übrig und der freie Bereich bleibt
/// leer. Ein `+` statt `-` in der Rundung rundete stattdessen auf und belegte Cluster, die C
/// frei liesse. Die Lochgrössen 228 (F32) und 356 (F16) liegen genau unter der Grenze,
/// 229 und 357 genau darüber (siehe `start_with_hole_at_leave_boundary`).
#[test]
fn start_with_hole_at_rounding_boundary() {
    // F32: Loch von 228 Clustern ab 12800; 228 - 100 = 128 = genau ein Supercluster
    let mut disk = F32.disk(473);
    F32.occupy(&mut disk, b"A       BIN", 3, 12800);
    F32.occupy(&mut disk, b"B       BIN", 13028, 66002);
    let mut p = Pair::new(F32, &disk);
    let what = "F32 Loch 228";
    start_both(&mut p, what);
    assert_eq!(p.r.free_space(), 0, "{what}: freier Platz");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz gegen C"
    );
    assert_eq!(
        p.r.files[FREE].first, 0,
        "{what}: Anfang des freien Bereichs"
    );
    p.check_disks(what);

    // F16: Loch von 356 Clustern ab 2560; 356 - 100 = 256 = genau ein Supercluster
    let mut disk = F16.disk(474);
    F16.occupy(&mut disk, b"A       BIN", 3, 2560);
    F16.occupy(&mut disk, b"B       BIN", 2916, 8002);
    let mut p = Pair::new(F16, &disk);
    let what = "F16 Loch 356";
    start_both(&mut p, what);
    assert_eq!(p.r.free_space(), 0, "{what}: freier Platz");
    assert_eq!(
        p.r.free_space(),
        p.c.free_space(),
        "{what}: freier Platz gegen C"
    );
    assert_eq!(
        p.r.files[FREE].first, 0,
        "{what}: Anfang des freien Bereichs"
    );
    p.check_disks(what);
}

/// Ein Loch endet auf einem Cluster, dessen Nachfolger sektorbündig ist, und das nächste Loch
/// beginnt genau auf dieser Grenze: C setzt die Suche nach dem Lochende auf
/// `roundUpTo(Ende + 1, Einträge)` (asyncfatfs.c:3399), also auf den ersten Cluster des
/// nächsten Lochs, und misst es in voller Länge. Ein `+ 2` rückte den Suchbeginn um einen
/// ganzen FAT-Sektor hinter die Grenze und misste das nächste Loch entsprechend kürzer; der
/// freie Bereich bliebe dann leer, statt belegt zu werden.
#[test]
fn start_with_hole_at_sector_edge() {
    // F32: erstes Loch 127 Cluster ab 12672, es endet bei 12799 (12800 ist sektorbündig),
    // zweites Loch 300 Cluster ab 12800. C missst 300 und belegt 129 Cluster ab 12800.
    let p = start_occupied(
        F32,
        475,
        &[
            (b"A       BIN", 3, 12672),
            (b"B       BIN", 12799, 12800),
            (b"C       BIN", 13100, 66002),
        ],
        "F32 Loch an Sektorgrenze",
    );
    assert_eq!(
        p.r.files[FREE].first, 12800,
        "F32 Loch an Sektorgrenze: Anfang"
    );
    assert_eq!(
        p.r.free_space(),
        129 * 512,
        "F32 Loch an Sektorgrenze: freier Platz"
    );
}
