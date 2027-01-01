// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Prüfstand selbst: Das C-Dateisystem schreibt auf eine simulierte Karte, und [`Format::check`] liest
//! sie unabhängig davon.
use bf_oracle_fc::fat::{CFat, Disk, Format};

const F32: Format = Format {
    fat32: true,
    sectors_per_cluster: 1,
    clusters: 66_000,
};
const F16: Format = Format {
    fat32: false,
    sectors_per_cluster: 4,
    clusters: 8_000,
};

fn run(c: &CFat, what: &str, mut done: impl FnMut(&CFat) -> bool) {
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
fn ready(c: &CFat) {
    run(c, "Start", |c| c.get("state", 0) == 3);
}
fn finish(c: &CFat) {
    run(c, "Ende", |c| c.destroy(false));
}

#[test]
fn log_files() {
    for (n, f) in [F32, F16].into_iter().enumerate() {
        let mut disk = f.disk(1 + n as u32);
        disk.max_delay = 3;
        let c = CFat::new(disk);
        ready(&c);
        let dir = c.mkdir("logs");
        run(&c, "Ordner", |c| c.opened(dir) == 1);
        run(&c, "Wechsel", |c| c.chdir(dir));
        run(&c, "Ordner zu", |c| c.close(dir));
        let log = c.open("LOG00001.BFL", "as");
        run(&c, "Datei", |c| c.opened(log) == 1);
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut at = 0;
        run(&c, "Schreiben", |c| {
            at += c.write(log, &data[at..data.len().min(at + 200)]) as usize;
            at == data.len()
        });
        run(&c, "Datei zu", |c| c.close(log));
        finish(&c);
        let found = f.check(c.disk()).expect("Karte in Ordnung");
        let log = found
            .iter()
            .find(|f| f.name == "LOGS/LOG00001.BFL")
            .expect("Datei");
        assert_eq!(f.content(c.disk(), log), data);
        assert!(found
            .iter()
            .any(|f| f.name == "FREESPAC.E" && f.size > 1_000_000));
    }
}

/// F-111: Wird eine leere fortlaufende Datei gelöscht, überschreibt das unveränderte C die FAT ab Eintrag 0.
#[test]
fn unlink_of_an_empty_file() {
    let run_with = |c: CFat| {
        ready(&c);
        let log = c.open("LOG00001.BFL", "as");
        run(&c, "Datei", |c| c.opened(log) == 1);
        assert!(c.unlink(log));
        finish(&c);
        F32.check(c.disk()).map(|_| ())
    };
    let used = || {
        let mut d = F32.disk(3);
        F32.occupy(&mut d, b"FOTO    JPG", 3, 1000);
        d
    };
    assert_eq!(run_with(CFat::new(used())), Ok(()));
    let broken = run_with(CFat::original(used()));
    assert!(broken.is_err());
}

/// F-112: Liegt der FAT-Sektor am Anfang des freien Bereichs im Zwischenspeicher, zählt das unveränderte C nach dem
/// Überspringen des Bereichs mit falscher Stelle weiter und meldet einen belegten Cluster als frei.
#[test]
fn search_behind_the_free_file() {
    let run_with = |make: fn(Disk) -> CFat| {
        let mut d = F32.disk(4);
        F32.occupy(&mut d, b"FOTO    JPG", 3, 20_096);
        F32.occupy(&mut d, b"FILM    MP4", 20_914, 60_000);
        F32.occupy(&mut d, b"FILM2   MP4", 60_500, 66_002);
        let c = make(d);
        ready(&c);
        assert_eq!(
            (c.get("file.first", 4), c.get("file.size", 4) / 512),
            (20_096, 641)
        );
        run(&c, "Sektor", |c| {
            c.sector(F32.fat_start() + 157, 1, 0).0 == 1
        });
        let mut cluster = 20_096;
        run(&c, "Suche", |c| {
            c.find_cluster(1, &mut cluster, 66_002) == 1
        });
        (cluster, F32.get(c.disk(), cluster))
    };
    assert_eq!(run_with(CFat::new), (20_737, 0));
    let (cluster, entry) = run_with(CFat::original);
    assert_ne!(entry, 0, "Cluster {cluster} ist belegt");
}

/// Der Flugschreiber von C legt Dateien fortlaufend an und zählt nach vorhandenen weiter.
#[test]
fn blackbox() {
    let mut last = 0;
    let mut disk = F32.disk(9);
    for run in 0..3 {
        let c = CFat::new(disk.clone());
        assert!(c.log_open());
        for n in 1..=2 {
            let mut left = 100_000;
            while !c.log_begin() {
                c.poll();
                left -= 1;
                assert!(left > 0, "Datei wird nicht angelegt");
            }
            assert_eq!(c.log_number(), last + 1);
            for i in 0..3000 {
                c.log_put(i as u8);
                c.poll();
            }
            let keep = (run, n) != (1, 2);
            while !c.log_end(keep) {
                c.poll();
            }
            last += 1;
            if !keep {
                last -= 1;
            }
            for _ in 0..200 {
                c.poll();
            }
            if !keep {
                break;
            }
        }
        disk = c.disk().clone();
        let files = F32.check(&disk).expect("Karte");
        let logs = files
            .iter()
            .filter(|f| f.name.starts_with("LOGS/LOG"))
            .count();
        assert_eq!(logs as i32, last, "{files:?}");
    }
}
