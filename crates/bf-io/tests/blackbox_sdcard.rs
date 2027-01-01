// SPDX-License-Identifier: GPL-3.0-or-later
#[path = "../../bf-fat/tests/common/mod.rs"]
mod common;
use common::*;

use bf_io::blackbox::encoding::Sink;
use bf_io::blackbox::sdcard::{SdLog, SdLogState};
use bf_io::blackbox::Device;

/// Pollt beide Seiten und vergleicht danach.
fn poll_both(p: &mut Pair, what: &str) {
    p.c.poll();
    p.r.poll();
    p.check(what);
}

/// Die Befehlsprotokolle nach erfolgreichem Vergleich leeren, damit sie nicht überlaufen.
fn clear_logs_if_long(p: &mut Pair) {
    if p.r.card.log.len() > 1024 {
        p.c.disk_mut().log.clear();
        p.r.card.log.clear();
    }
}

/// Pollt beide Seiten, bis beide bereit sind; `check` läuft nach jedem Aufruf.
fn start_both(p: &mut Pair, what: &str) {
    for runde in 0..1_000_000 {
        poll_both(p, &format!("{what} Start {runde}"));
        clear_logs_if_long(p);
        if p.r.state == State::Ready {
            assert_eq!(p.c.get("state", 0), 3, "{what}: C ist nicht bereit");
            return;
        }
    }
    panic!("{what}: wird nicht bereit");
}

/// Pollt C allein, bis `done` gilt.
fn run_c(c: &CFat, what: &str, mut done: impl FnMut(&CFat) -> bool) {
    for _ in 0..20_000 {
        if done(c) {
            return;
        }
        c.poll();
    }
    panic!(
        "{what}: kein Ende, Zustand {} Fehler {}",
        c.get("state", 0),
        c.get("error", 0)
    );
}

/// `blackboxDeviceOpen` auf beiden Seiten, Rückgabewerte gleich.
fn open_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_open();
    let r = SdLog::new(&mut p.r, state).open();
    assert_eq!(r, c, "{what}: open");
    c
}

/// `blackboxDeviceBeginLog` auf beiden Seiten, Rückgabewerte gleich.
fn begin_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_begin();
    let r = SdLog::new(&mut p.r, state).begin_log();
    assert_eq!(r, c, "{what}: begin_log");
    c
}

/// Ruft `begin_log` auf beiden Seiten, bis es `true` meldet.
fn begin_log(p: &mut Pair, state: &mut SdLogState, what: &str) {
    for runde in 0..100_000 {
        if begin_both(p, state, &format!("{what} begin {runde}")) {
            return;
        }
        poll_both(p, &format!("{what} begin {runde}"));
        clear_logs_if_long(p);
    }
    panic!("{what}: begin_log wird nicht fertig");
}

/// `blackboxDeviceEndLog` auf beiden Seiten, Rückgabewerte gleich.
fn end_both(p: &mut Pair, state: &mut SdLogState, retain: bool, what: &str) -> bool {
    let c = p.c.log_end(retain);
    let r = SdLog::new(&mut p.r, state).end_log(retain);
    assert_eq!(r, c, "{what}: end_log({retain})");
    c
}

/// Ruft `end_log` auf beiden Seiten, bis es `true` meldet.
fn end_log(p: &mut Pair, state: &mut SdLogState, retain: bool, what: &str) {
    for runde in 0..100_000 {
        if end_both(p, state, retain, &format!("{what} ende {runde}")) {
            return;
        }
        poll_both(p, &format!("{what} ende {runde}"));
        clear_logs_if_long(p);
    }
    panic!("{what}: end_log wird nicht fertig");
}

/// `blackboxDeviceFlushForce` auf beiden Seiten, Rückgabewerte gleich.
fn flush_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_flush();
    let r = SdLog::new(&mut p.r, state).flush_force();
    assert_eq!(r, c, "{what}: flush_force");
    c
}

/// `blackboxDeviceFlushForceComplete` auf beiden Seiten, Rückgabewerte gleich.
fn flush_complete_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_flush_complete();
    let r = SdLog::new(&mut p.r, state).flush_complete();
    assert_eq!(r, c, "{what}: flush_complete");
    c
}

/// `isBlackboxDeviceFull` auf beiden Seiten, Rückgabewerte gleich.
fn full_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_full();
    let r = SdLog::new(&mut p.r, state).is_full();
    assert_eq!(r, c, "{what}: is_full");
    c
}

/// `isBlackboxDeviceWorking` auf beiden Seiten, Rückgabewerte gleich.
fn working_both(p: &mut Pair, state: &mut SdLogState, what: &str) -> bool {
    let c = p.c.log_working();
    let r = SdLog::new(&mut p.r, state).is_working();
    assert_eq!(r, c, "{what}: is_working");
    c
}

/// `blackboxGetLogNumber` auf beiden Seiten, Rückgabewerte gleich.
fn number_both(p: &Pair, state: &SdLogState, what: &str) -> i32 {
    let c = p.c.log_number();
    let r = state.log_number();
    assert_eq!(r, c, "{what}: log_number");
    c
}

/// Pollt beide Seiten, bis alle Griffe frei und der Zwischenspeicher synchron ist.
fn drain(p: &mut Pair, what: &str) {
    for runde in 0..100_000 {
        let open = p.r.files[..OPEN].iter().any(|f| f.kind != Kind::None);
        let busy = p.r.files.iter().any(|f| f.is_busy());
        if !open && !busy && p.r.synced() {
            return;
        }
        poll_both(p, &format!("{what} Ruhe {runde}"));
        clear_logs_if_long(p);
    }
    panic!("{what}: wird nicht ruhig");
}

/// Drei Aufzeichnungen zu 200 kB auf F32 und F16, mit und ohne Verzögerung der
/// Karte: Rückgabewerte jedes Aufrufs, Befehle an die Karte und Dateien sind
/// gleich wie im C-Original.
#[test]
fn three_recordings() {
    for (format, seed) in [(F32, 501), (F16, 502)] {
        for max_delay in [0, 3] {
            let mut disk = format.disk(seed);
            disk.max_delay = max_delay;
            let mut p = Pair::new(format, &disk);
            let mut state = SdLogState::default();
            let what = format!("{format:?} Verzögerung {max_delay}");
            start_both(&mut p, &what);
            assert!(open_both(&mut p, &mut state, &what), "{what}: open");
            assert!(
                working_both(&mut p, &mut state, &what),
                "{what}: is_working"
            );
            let rng = &mut Rng::new(seed ^ 0x5bd1_e995);
            for aufzeichnung in 1..=3i32 {
                let what = format!("{what} Aufzeichnung {aufzeichnung}");
                begin_log(&mut p, &mut state, &what);
                assert_eq!(
                    number_both(&p, &state, &what),
                    aufzeichnung,
                    "{what}: Nummer"
                );
                assert_eq!(
                    state.current_log(),
                    Some(aufzeichnung),
                    "{what}: current_log"
                );
                // 200 kB anbieten, je Takt 0 bis 60 Bytes, dann poll
                let mut offered = 0usize;
                for takt in 0..1_000_000usize {
                    if offered >= 200_000 {
                        break;
                    }
                    let n = (rng.next_u32() % 61) as usize;
                    {
                        let mut log = SdLog::new(&mut p.r, &mut state);
                        for _ in 0..n {
                            let byte = rng.next_u32() as u8;
                            p.c.log_put(byte);
                            log.write(byte);
                        }
                    }
                    offered += n;
                    let takt_what = format!("{what} Takt {takt}");
                    flush_both(&mut p, &mut state, &takt_what);
                    flush_complete_both(&mut p, &mut state, &takt_what);
                    full_both(&mut p, &mut state, &takt_what);
                    working_both(&mut p, &mut state, &takt_what);
                    number_both(&p, &state, &takt_what);
                    poll_both(&mut p, &takt_what);
                    clear_logs_if_long(&mut p);
                }
                assert!(offered >= 200_000, "{what}: Schreiben kommt nicht voran");
                end_log(&mut p, &mut state, true, &what);
                drain(&mut p, &what);
            }
            assert_eq!(number_both(&p, &state, &what), 3, "{what}: Nummer am Ende");
            assert_eq!(state.current_log(), None, "{what}: current_log am Ende");
            let found = p.check_disks(&what);
            for n in 1..=3 {
                let name = format!("LOGS/LOG{n:05}.BFL");
                let file = found
                    .iter()
                    .find(|f| f.name == name)
                    .unwrap_or_else(|| panic!("{what}: {name} fehlt: {found:?}"));
                assert!(
                    file.size > 150_000,
                    "{what}: {name} hat nur {} Bytes",
                    file.size
                );
            }
        }
    }
}

/// Aufzeichnung ohne Daten mit `retain == false`: die Datei ist weg, die übrigen
/// Dateien sind unversehrt (F-111), und die nächste Nummer ist trotzdem um eins
/// höher.
#[test]
fn discarded_empty_recording() {
    let format = F32;
    let disk = format.disk(511);
    let mut p = Pair::new(format, &disk);
    let mut state = SdLogState::default();
    let what = "verworfen";
    start_both(&mut p, what);
    assert!(open_both(&mut p, &mut state, what), "{what}: open");

    // Erste Aufzeichnung mit Daten, behalten
    begin_log(&mut p, &mut state, what);
    assert_eq!(number_both(&p, &state, what), 1, "{what}: Nummer");
    for takt in 0..200 {
        {
            let mut log = SdLog::new(&mut p.r, &mut state);
            for _ in 0..30 {
                p.c.log_put(0xAB);
                log.write(0xAB);
            }
        }
        poll_both(&mut p, &format!("{what} Daten {takt}"));
        clear_logs_if_long(&mut p);
    }
    end_log(&mut p, &mut state, true, what);
    drain(&mut p, what);

    // Zweite Aufzeichnung ohne Daten, verwerfen
    begin_log(&mut p, &mut state, what);
    assert_eq!(number_both(&p, &state, what), 2, "{what}: Nummer");
    assert_eq!(state.current_log(), Some(2), "{what}: current_log");
    end_log(&mut p, &mut state, false, what);
    drain(&mut p, what);

    // Die nächste Nummer ist trotzdem um eins höher
    begin_log(&mut p, &mut state, what);
    assert_eq!(number_both(&p, &state, what), 3, "{what}: Nummer");
    assert_eq!(state.current_log(), Some(3), "{what}: current_log");
    end_log(&mut p, &mut state, true, what);
    drain(&mut p, what);

    // LOG00002.BFL ist weg, LOG00001.BFL unversehrt, LOG00003.BFL ist neu
    let found = p.check_disks(what);
    let mut names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["FREESPAC.E", "LOGS/LOG00001.BFL", "LOGS/LOG00003.BFL"],
        "{what}: {found:?}"
    );
    let erste = found
        .iter()
        .find(|f| f.name == "LOGS/LOG00001.BFL")
        .expect("erste Datei");
    let inhalt = format.content(&p.r.card, erste);
    assert!(!inhalt.is_empty(), "{what}: erste Datei ist leer");
    assert!(
        inhalt.iter().all(|&b| b == 0xAB),
        "{what}: erste Datei ist verändert"
    );
}

/// Karte mit vorhandenen `LOG00007.BFL`, `LOG00300.BFL`, `LOGABCDE.BFL`,
/// `LOG 12  .BFL` und `ANDERE.TXT` im Ordner (mit C angelegt): die erste neue
/// Nummer ist 301.
#[test]
fn existing_files() {
    let format = F32;
    let disk = format.disk(521);
    // Mit C allein den Ordner und die Dateien anlegen
    let c = CFat::new(disk);
    run_c(&c, "Start", |c| {
        c.get("state", 0) == 3 && c.get("dirty", 0) == 0 && c.synced()
    });
    let dir = c.mkdir("logs");
    assert!(dir >= 0, "kein Griff für den Ordner");
    run_c(&c, "Ordner", |c| c.opened(dir) != 0);
    assert_eq!(c.opened(dir), 1, "Ordner nicht angelegt");
    assert!(c.chdir(dir), "Wechsel in den Ordner");
    assert!(c.close(dir), "Ordner schliessen");
    for name in [
        "LOG00007.BFL",
        "LOG00300.BFL",
        "LOGABCDE.BFL",
        "LOG 12  .BFL",
        "ANDERE.TXT",
    ] {
        let f = c.open(name, "w");
        assert!(f >= 0, "{name}: kein Griff");
        run_c(&c, name, |c| c.opened(f) != 0);
        assert_eq!(c.opened(f), 1, "{name}: nicht angelegt");
        assert!(c.close(f), "{name}: schliessen");
        run_c(&c, name, |c| c.get("file.kind", f) == 0);
    }
    assert!(c.chdir(-1), "zurück in den Stammordner");
    run_c(&c, "Ende", |c| c.destroy(false));
    format.check(c.disk()).expect("Karte in Ordnung");

    // Die Karte mit den Dateien für beide Seiten von vorn starten
    let mut wieder = Disk::new(c.disk().total, 522);
    wieder.sectors = c.disk().sectors.clone();
    wieder.max_delay = 2;
    let mut q = Pair::new(format, &wieder);
    let mut state = SdLogState::default();
    let what = "vorhanden";
    start_both(&mut q, what);
    assert!(open_both(&mut q, &mut state, what), "{what}: open");
    begin_log(&mut q, &mut state, what);
    assert_eq!(
        number_both(&q, &state, what),
        301,
        "{what}: erste neue Nummer"
    );
    assert_eq!(state.current_log(), Some(301), "{what}: current_log");
    // Kurz schreiben und behalten
    for takt in 0..50 {
        {
            let mut log = SdLog::new(&mut q.r, &mut state);
            for _ in 0..20 {
                q.c.log_put(0xCD);
                log.write(0xCD);
            }
        }
        poll_both(&mut q, &format!("{what} Daten {takt}"));
        clear_logs_if_long(&mut q);
    }
    end_log(&mut q, &mut state, true, what);
    drain(&mut q, what);
    let found = q.check_disks(what);
    assert!(
        found.iter().any(|f| f.name == "LOGS/LOG00301.BFL"),
        "{what}: {found:?}"
    );
}

/// Volle Karte: `is_full` wird auf beiden Seiten gleichzeitig wahr, danach
/// meldet `open` `false`.
#[test]
fn full_card() {
    let format = F32;
    // Bis auf ein Fenster um Cluster 33000 ist alles belegt
    let mut disk = format.disk(541);
    format.occupy(&mut disk, b"A       BIN", 3, 33000);
    format.occupy(&mut disk, b"B       BIN", 33278, format.clusters + 2);
    let mut p = Pair::new(format, &disk);
    let mut state = SdLogState::default();
    let what = "voll";
    start_both(&mut p, what);
    assert!(open_both(&mut p, &mut state, what), "{what}: open");
    begin_log(&mut p, &mut state, what);
    // Schreiben, bis die Karte voll ist; beide Seiten werden gleichzeitig voll
    let mut voll = false;
    for takt in 0..20_000 {
        {
            let mut log = SdLog::new(&mut p.r, &mut state);
            for _ in 0..60 {
                p.c.log_put(takt as u8);
                log.write(takt as u8);
            }
        }
        let takt_what = format!("{what} Takt {takt}");
        voll = full_both(&mut p, &mut state, &takt_what);
        poll_both(&mut p, &takt_what);
        clear_logs_if_long(&mut p);
        if voll {
            break;
        }
    }
    assert!(voll, "{what}: wird nicht voll");
    assert!(full_both(&mut p, &mut state, what), "{what}: is_full");
    // Danach meldet open false
    assert!(
        !open_both(&mut p, &mut state, what),
        "{what}: open bei voller Karte"
    );
}

/// Kaputte Karte (Zustand Fatal): `open` und `is_working` melden `false` auf
/// beiden Seiten.
#[test]
fn fatal_card() {
    let format = F32;
    // Falsche Signatur im MBR
    let mut disk = format.disk(551);
    disk.sectors.insert(0, [0; BLOCK]);
    let mut p = Pair::new(format, &disk);
    let mut state = SdLogState::default();
    let what = "kaputt";
    // Wie in bf-fat/tests/init.rs vergleichen sich auf einer kaputten Karte nur
    // state und error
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
    assert!(!open_both(&mut p, &mut state, what), "{what}: open");
    assert!(
        !working_both(&mut p, &mut state, what),
        "{what}: is_working"
    );
}

/// Pollt beide Seiten, bis an keinem Griff eine Operation mehr läuft und der
/// Zwischenspeicher synchron ist. Anders als `drain` dürfen Griffe dabei noch
/// offen sein (etwa ein Ordner, den C nach einem abgebrochenen Start liegen
/// lässt).
fn quiet_both(p: &mut Pair, what: &str) {
    for runde in 0..100_000 {
        if !p.r.files.iter().any(|f| f.is_busy()) && p.r.synced() {
            return;
        }
        poll_both(p, &format!("{what} Ruhe {runde}"));
        clear_logs_if_long(p);
    }
    panic!("{what}: wird nicht ruhig");
}

/// `end_log`, während `begin_log` den Ordner gerade angelegt hat. In der
/// Firmware entschärft der Pilot aus `BLACKBOX_STATE_PREPARE_LOG_FILE` heraus
/// (blackbox.c:1162 `blackboxFinish`, dort der `default`-Zweig), und
/// `blackboxDeviceEndLog` läuft mit `logFile == NULL`. C hat den Rückruf von
/// `afatfs_mkdir` dann schon bekommen (blackbox_io.c:477), und `end_log`
/// stellt den Zustand trotzdem auf ReadyToCreate; Rust muss dasselbe tun.
/// Der Test fordert nur Gleichheit mit C, keinen bestimmten Ablageort.
#[test]
fn end_log_while_mkdir_pending() {
    for max_delay in [0, 3] {
        let format = F32;
        let mut disk = format.disk(561);
        disk.max_delay = max_delay;
        let mut p = Pair::new(format, &disk);
        let mut state = SdLogState::default();
        let what = format!("Ordner {max_delay}");
        start_both(&mut p, &what);
        assert!(open_both(&mut p, &mut state, &what), "{what}: open");
        // Ein Aufruf genügt: der Ordner wird angelegt
        assert!(!begin_both(&mut p, &mut state, &what), "{what}: begin_log");
        // Ein Takt dazwischen, wie in der Firmware (afatfs_poll je Schleife)
        poll_both(&mut p, &what);
        // Abbruch wie blackboxFinish aus PREPARE_LOG_FILE
        assert!(end_both(&mut p, &mut state, true, &what), "{what}: end_log");
        quiet_both(&mut p, &what);
        // Nächster Start wie erneutes Scharfschalten
        begin_log(&mut p, &mut state, &what);
        assert_eq!(number_both(&p, &state, &what), 1, "{what}: Nummer");
        assert_eq!(state.current_log(), Some(1), "{what}: current_log");
        for takt in 0..50 {
            {
                let mut log = SdLog::new(&mut p.r, &mut state);
                for _ in 0..20 {
                    p.c.log_put(0xAB);
                    log.write(0xAB);
                }
            }
            poll_both(&mut p, &format!("{what} Daten {takt}"));
            clear_logs_if_long(&mut p);
        }
        end_log(&mut p, &mut state, true, &what);
        quiet_both(&mut p, &what);
        // Beide Karten müssen gleich sein, egal wo C die Datei ablegt
        p.check_disks(&what);
    }
}

/// `end_log`, während `begin_log` noch die Logdatei anlegt und dazwischen
/// nicht gepollt wurde: Der Rückruf von `afatfs_fopen` steht in C noch aus
/// (blackbox_io.c:491) und feuert während des Nachlaufs; er macht die Datei
/// zur laufenden Aufzeichnung und zählt die Nummer hoch. Rust muss denselben
/// Endzustand erreichen: `begin_log` meldet sofort bereit, die Nummer ist 1,
/// und es gibt keine zweite Datei.
#[test]
fn end_log_while_file_creation_pending() {
    for max_delay in [1, 3] {
        let format = F32;
        let mut disk = format.disk(571);
        disk.max_delay = max_delay;
        let mut p = Pair::new(format, &disk);
        let mut state = SdLogState::default();
        let what = format!("Datei {max_delay}");
        start_both(&mut p, &what);
        assert!(open_both(&mut p, &mut state, &what), "{what}: open");
        // Voranrufen, bis die Dateierstellung läuft (Griff mit Art Normal);
        // seit dem einreihen den Aufruf wurde nicht gepollt
        for runde in 0..1_000 {
            assert!(
                !begin_both(&mut p, &mut state, &format!("{what} Anfang {runde}")),
                "{what}: begin_log zu früh fertig"
            );
            if p.r.files[..OPEN].iter().any(|f| f.kind == Kind::Normal) {
                break;
            }
            poll_both(&mut p, &format!("{what} Anfang {runde}"));
            clear_logs_if_long(&mut p);
        }
        // Die Dateierstellung muss noch laufen, sonst ist der Fall ein anderer
        assert!(
            p.r.files[..OPEN]
                .iter()
                .any(|f| f.kind == Kind::Normal && f.is_busy()),
            "{what}: Datei schon fertig"
        );
        // Abbruch, solange die Dateierstellung noch läuft
        assert!(end_both(&mut p, &mut state, true, &what), "{what}: end_log");
        // Nachlauf, bis die Dateierstellung fertig ist; der Rückruf feuert in
        // C währenddessen (blackbox_io.c:491)
        for runde in 0..1_000 {
            poll_both(&mut p, &format!("{what} Nachlauf {runde}"));
            clear_logs_if_long(&mut p);
            if p.r.files[..OPEN]
                .iter()
                .any(|f| f.kind == Kind::Normal && f.opened == Opened::Yes)
            {
                break;
            }
        }
        // Nächster Start: der nachgeholte Rückruf macht begin_log sofort fertig
        begin_log(&mut p, &mut state, &what);
        assert_eq!(number_both(&p, &state, &what), 1, "{what}: Nummer");
        assert_eq!(state.current_log(), Some(1), "{what}: current_log");
        for takt in 0..50 {
            {
                let mut log = SdLog::new(&mut p.r, &mut state);
                for _ in 0..20 {
                    p.c.log_put(0xCD);
                    log.write(0xCD);
                }
            }
            poll_both(&mut p, &format!("{what} Daten {takt}"));
            clear_logs_if_long(&mut p);
        }
        end_log(&mut p, &mut state, true, &what);
        drain(&mut p, &what);
        let found = p.check_disks(&what);
        assert!(
            found
                .iter()
                .any(|f| f.name == "LOGS/LOG00001.BFL" && f.size > 0),
            "{what}: {found:?}"
        );
        assert!(
            !found.iter().any(|f| f.name == "LOGS/LOG00002.BFL"),
            "{what}: zweite Datei: {found:?}"
        );
    }
}

/// `end_log`, nachdem die Dateierstellung während des Polls fertig wurde:
/// Der Rückruf von `afatfs_fopen` ist in C schon gelaufen (Datei gilt als
/// offen, Nummer hochgezählt), darum schliesst `blackboxDeviceEndLog` die
/// Datei wirklich (blackbox_io.c:630). Rust muss sie ebenfalls schliessen;
/// kein Griff bleibt hängen, und die nächste Aufzeichnung bekommt Nummer 2.
#[test]
fn end_log_after_file_created() {
    for max_delay in [0, 3] {
        let format = F32;
        let mut disk = format.disk(581);
        disk.max_delay = max_delay;
        let mut p = Pair::new(format, &disk);
        let mut state = SdLogState::default();
        let what = format!("Fertig {max_delay}");
        start_both(&mut p, &what);
        assert!(open_both(&mut p, &mut state, &what), "{what}: open");
        // Voranrufen, bis die Dateierstellung läuft
        for runde in 0..1_000 {
            assert!(
                !begin_both(&mut p, &mut state, &format!("{what} Anfang {runde}")),
                "{what}: begin_log zu früh fertig"
            );
            if p.r.files[..OPEN].iter().any(|f| f.kind == Kind::Normal) {
                break;
            }
            poll_both(&mut p, &format!("{what} Anfang {runde}"));
            clear_logs_if_long(&mut p);
        }
        // Pollen, bis die Dateierstellung fertig ist; der Rückruf ist in C
        // damit gelaufen, aber noch kein begin_log hat ihn gesehen
        for runde in 0..1_000 {
            poll_both(&mut p, &format!("{what} Warten {runde}"));
            clear_logs_if_long(&mut p);
            if p.r.files[..OPEN]
                .iter()
                .any(|f| f.kind == Kind::Normal && f.opened == Opened::Yes)
            {
                break;
            }
        }
        // Abbruch: C schliesst die eben entstandene Datei
        assert!(end_both(&mut p, &mut state, true, &what), "{what}: end_log");
        quiet_both(&mut p, &what);
        // Nächster Start: neue Datei mit der nächsten Nummer
        begin_log(&mut p, &mut state, &what);
        assert_eq!(number_both(&p, &state, &what), 2, "{what}: Nummer");
        assert_eq!(state.current_log(), Some(2), "{what}: current_log");
        for takt in 0..50 {
            {
                let mut log = SdLog::new(&mut p.r, &mut state);
                for _ in 0..20 {
                    p.c.log_put(0xEF);
                    log.write(0xEF);
                }
            }
            poll_both(&mut p, &format!("{what} Daten {takt}"));
            clear_logs_if_long(&mut p);
        }
        end_log(&mut p, &mut state, true, &what);
        drain(&mut p, &what);
        let found = p.check_disks(&what);
        assert!(
            found.iter().any(|f| f.name == "LOGS/LOG00001.BFL"),
            "{what}: erste Datei fehlt: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|f| f.name == "LOGS/LOG00002.BFL" && f.size > 0),
            "{what}: zweite Datei fehlt: {found:?}"
        );
    }
}
