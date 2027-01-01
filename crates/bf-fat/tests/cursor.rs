// SPDX-License-Identifier: GPL-3.0-or-later
//! Zeiger, Lesen und Schreiben gegen das C-Original (T-1648): 30000 zufällige Schreib-, Lese-,
//! Einzelbyte- und Sprungbefehle je Format und Modus, mit verzögerten Kartenantworten und
//! Übertragungsfehlern. `Pair::ready` startet C bis zum fertigen Dateisystem, die Datei legt der
//! Test mit C an, danach übernimmt Rust Karte und Zustand; jeder Schritt geht an beide Seiten,
//! dann vergleicht `check` Zustand, Zwischenspeicher und Befehle an die Karte. Der Test führt den
//! erwarteten Inhalt selbst mit und vergleicht ihn am Ende mit dem Gelesenen; bei «as», das nicht
//! lesen darf, mit dem Inhalt auf der Karte.
//!
//! F-125: `afatfs_fileLockCursorSectorForWrite` liest den
//! Sektor nicht vor, wenn der Schreibzugriff an einer Sektorgrenze beginnt und das Sektorende
//! nicht vor dem Dateiende liegt (Bedingung `cursorOffsetInSector > 0 || offsetOfEndOfSector <
//! logicalSize`). Überschreibt ein kurzer Schreibzugriff mitten in der Datei und ist der Sektor
//! nicht zwischengespeichert, überschreibt C die folgenden Dateibytes mit altem Pufferinhalt
//! (siehe `boundary_write_keeps_tail`). Rust und das Vergleichs-C sind behoben. Zusätzlich lädt der Test vor jedem
//! überschreibenden Schreibzugriff die betroffenen Sektoren auf beiden Seiten in den
//! Zwischenspeicher; dann findet der Schreibzugriff den Originalinhalt vor.
mod common;
use common::*;

use bf_fat::cursor::Whence;

/// Nach jedem Schritt auf beiden Seiten: Karte voranbringen und schreiben, dann vergleichen.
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

/// Legt eine Datei mit C an, wartet, bis sie geöffnet und nicht beschäftigt ist, und lässt Rust
/// den ganzen Zustand übernehmen. Liefert die Dateinummer.
fn open_c(p: &mut Pair, name: &str, mode: &str, what: &str) -> usize {
    let f = p.c.open(name, mode);
    assert!(f >= 0, "{what}: kein Griff frei");
    for _ in 0..1_000_000 {
        if p.c.opened(f) == 1 && p.c.get("file.op", f) == 0 {
            p.take_over();
            return f as usize;
        }
        p.c.poll();
    }
    panic!("{what}: Datei wird nicht geöffnet");
}

/// Setzt eine wartende Operation auf beiden Seiten fort, in C mit `proceed`, in Rust mit
/// `seek_continue` beziehungsweise `append_continue`, bis die Datei frei ist. Liefert die
/// Operation, die am Anfang wartete.
fn settle(p: &mut Pair, file: usize, what: &str) -> Op {
    let pending = p.r.files[file].op;
    if pending == Op::None {
        assert_eq!(
            p.c.get("file.op", file as i32),
            0,
            "{what}: C ist beschäftigt, Rust nicht"
        );
        return pending;
    }
    for runde in 0..10_000 {
        let what = format!("{what} Fortsetzung {runde}");
        drive(p, &what);
        p.c.proceed(file as i32);
        match p.r.files[file].op {
            Op::Seek { .. } => {
                p.r.seek_continue(file);
            }
            Op::AppendCluster(_) | Op::AppendSuper(_) => {
                let _ = p.r.append_continue(file);
            }
            // Rust ist schon fertig, C holt auf; der Vergleich darunter prüft das
            Op::None => {}
            other => panic!("{what}: unerwartete Operation {other:?}"),
        }
        p.check(&what);
        clear_logs_if_long(p);
        if p.r.files[file].op == Op::None && p.c.get("file.op", file as i32) == 0 {
            return pending;
        }
    }
    panic!("{what}: Operation wird nicht fertig");
}

/// Vergleicht `tell` und `eof` auf beiden Seiten; in C heisst beschäftigt -1.
fn compare_tell_eof(p: &Pair, file: usize, what: &str) {
    let c_tell = p.c.tell(file as i32);
    let expected = if c_tell < 0 {
        None
    } else {
        Some(c_tell as u32)
    };
    assert_eq!(p.r.tell(file), expected, "{what}: tell");
    assert_eq!(p.r.eof(file), p.c.eof(file as i32), "{what}: eof");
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

/// FAT-Eintrag eines Clusters, aus dem Zwischenspeicher gelesen, wenn der Sektor dort liegt
/// (frisch geschriebene Einträge stehen noch nicht auf der Karte).
fn fat_entry(p: &Pair, format: Format, cluster: u32) -> u32 {
    let sector = format.fat_start() + cluster / format.entries();
    for i in 0..CACHE {
        if p.r.cache[i].sector == sector
            && !matches!(p.r.cache[i].state, Block::Empty | Block::Reading)
        {
            return p.r.volume.entry(&p.r.data[i], cluster % format.entries());
        }
    }
    format.get(&p.r.card, cluster)
}

/// Physische Sektoren, die den Dateibereich [`from`, `from + len`) belegen. Die Kette wird von
/// vorn durchlaufen; reicht sie nicht bis `from + len`, endet die Liste am Kettenende.
fn physical_sectors(p: &Pair, format: Format, file: usize, from: u32, len: u32) -> Vec<u32> {
    if len == 0 {
        return Vec::new();
    }
    let f = &p.r.files[file];
    let cb = format.cluster_bytes();
    let end = from + len - 1;
    let mut sectors = Vec::new();
    let mut cluster = f.first;
    let mut offset = 0u32;
    while offset <= end && cluster != 0 && !format.is_end(cluster) {
        if offset + cb > from {
            let first = from.saturating_sub(offset) / BLOCK as u32;
            let last = (end.min(offset + cb - 1) - offset) / BLOCK as u32;
            for s in first..=last {
                sectors.push(format.cluster_sector(cluster) + s);
            }
        }
        offset += cb;
        cluster = fat_entry(p, format, cluster);
    }
    sectors.sort_unstable();
    sectors.dedup();
    sectors
}

/// Liest `len` Bytes des Dateiinhalts direkt von der Karte, der Clusterkette ab dem ersten
/// Cluster der Datei in Dateireihenfolge folgend. Frisch geschriebene FAT-Einträge stehen
/// notfalls noch im Zwischenspeicher (`fat_entry`). Zuvor muss alles mit `flush_all` auf der
/// Karte liegen. Für Dateien ohne Leserecht («as»), die die Dateischnittstelle nicht lesen kann.
fn card_content(p: &Pair, format: Format, file: usize, len: usize) -> Vec<u8> {
    let mut all = Vec::new();
    let mut cluster = p.r.files[file].first;
    // Höchstens so viele Cluster wie die Karte hat; ein Zyklus in der Kette bricht so ab
    for _ in 0..format.clusters {
        if all.len() >= len || cluster == 0 || format.is_end(cluster) {
            break;
        }
        let first = format.cluster_sector(cluster);
        for n in first..first + format.sectors_per_cluster {
            if all.len() >= len {
                break;
            }
            all.extend_from_slice(&p.r.card.sector(n));
        }
        cluster = fat_entry(p, format, cluster);
    }
    all.truncate(len);
    all
}

/// Lädt einen Sektor auf beiden Seiten lesend in den Zwischenspeicher, bis beide fertig sind.
/// Status und Platz werden je Runde verglichen.
fn load_sector(p: &mut Pair, sector: u32, what: &str) {
    for runde in 0..1000 {
        let what = format!("{what} Laden {sector} Runde {runde}");
        drive(p, &what);
        let (c_status, c_index) = p.c.sector(sector, want::READ, 0);
        let r_step = p.r.sector(sector, want::READ, 0);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        match r_step {
            Ok(i) => {
                assert_eq!(c_index, i as i32, "{what}: Platz");
                p.check(&what);
                return;
            }
            Err(_) => assert_eq!(c_index, -1, "{what}: Platz"),
        }
        p.check(&what);
    }
    panic!("{what}: Sektor {sector} wird nicht geladen");
}

/// Lädt die Sektoren des Dateibereichs [`from`, `from + len`) auf beiden Seiten vor, damit ein
/// folgender Schreibzugriff den Originalinhalt vorfindet (C-Fund, siehe Dateikopf).
fn warm(p: &mut Pair, format: Format, file: usize, from: u32, len: u32, what: &str) {
    for sector in physical_sectors(p, format, file, from, len) {
        load_sector(p, sector, what);
    }
}

/// Der vom Test selbst mitgeführte Zustand der Datei: Inhalt, Zeiger und Länge. Die Länge hebt
/// sich wie in C nur an den Stellen, an denen `afatfs_fileUpdateFilesize` läuft: beim Eingang
/// von `seek` und am Ende eines fortgesetzten Sprungs.
struct Model {
    content: Vec<u8>,
    cursor: u32,
    size: u32,
}

impl Model {
    /// Schreibt Bytes ab dem Zeiger; der Zeiger rückt um genau diese Bytes vor.
    fn write(&mut self, data: &[u8], what: &str) {
        let at = self.cursor as usize;
        assert!(
            at <= self.content.len(),
            "{what}: Modell-Zeiger hinter dem Inhalt"
        );
        if at + data.len() > self.content.len() {
            self.content.resize(at + data.len(), 0);
        }
        self.content[at..at + data.len()].copy_from_slice(data);
        self.cursor += data.len() as u32;
    }

    /// Ein einzelnes Byte ab dem Zeiger.
    fn put(&mut self, byte: u8, what: &str) {
        let at = self.cursor as usize;
        assert!(
            at <= self.content.len(),
            "{what}: Modell-Zeiger hinter dem Inhalt"
        );
        if at == self.content.len() {
            self.content.push(byte);
        } else {
            self.content[at] = byte;
        }
        self.cursor += 1;
    }
}

/// Hebt die Modell-Länge an, wenn ein Sprung zu Ende fortgesetzt wurde, und prüft den Zeiger.
fn finish_model(model: &mut Model, pending: Op, observed: u32, what: &str) {
    if matches!(pending, Op::Seek { .. }) {
        model.size = model.size.max(observed);
    }
    assert_eq!(
        model.cursor, observed,
        "{what}: Modell-Zeiger nach dem Schritt"
    );
}

/// Ein zufälliger Befehl.
enum Cmd {
    Write,
    Put,
    Read,
    Seek {
        offset: i32,
        whence: Whence,
        c_whence: i32,
    },
}

/// 30000 zufällige Befehle auf beiden Seiten mit Vergleich nach jedem Schritt; am Ende wird der
/// ganze Inhalt gelesen und mit dem mitgeführten Modell verglichen.
fn random_commands(format: Format, seed: u32, mode: &str, failures: u32) {
    let mut disk = format.disk(seed);
    disk.max_delay = 3;
    disk.failures = failures;
    let mut p = Pair::ready(format, &disk);
    let what = format!("{format:?} {mode} Fehler {failures}");
    let f = open_c(&mut p, "a.bin", mode, &what);
    let readable = mode == "w+";
    // Neue, leere Datei
    let mut model = Model {
        content: Vec::new(),
        cursor: p.r.files[f].cursor,
        size: p.r.files[f].size,
    };
    assert_eq!(model.size, 0, "{what}: neue Datei ist nicht leer");
    assert_eq!(model.cursor, 0, "{what}: Zeiger der neuen Datei");
    let mut rng = Rng::new(seed.wrapping_add(0x5EED));
    for step in 0..30_000 {
        let what = format!("{what} Schritt {step}");
        drive(&mut p, &what);
        assert_eq!(p.r.files[f].op, Op::None, "{what}: Datei ist beschäftigt");
        assert_eq!(model.cursor, p.r.files[f].cursor, "{what}: Modell-Zeiger");
        assert_eq!(model.size, p.r.files[f].size, "{what}: Modell-Länge");
        // Befehl wählen
        let cmd = if readable {
            match rng.next_u32() % 8 {
                0..=2 => Cmd::Write,
                3 => Cmd::Put,
                4..=5 => Cmd::Read,
                _ => {
                    let distance = (rng.next_u32() % 6001) as i32 - 3000;
                    match rng.next_u32() % 6 {
                        // an Anfang und ans Ende
                        0 => Cmd::Seek {
                            offset: 0,
                            whence: Whence::Set,
                            c_whence: 0,
                        },
                        1 => Cmd::Seek {
                            offset: 0,
                            whence: Whence::End,
                            c_whence: 2,
                        },
                        2 => Cmd::Seek {
                            offset: distance,
                            whence: Whence::Set,
                            c_whence: 0,
                        },
                        3 => Cmd::Seek {
                            offset: distance,
                            whence: Whence::Current,
                            c_whence: 1,
                        },
                        4 => Cmd::Seek {
                            offset: distance,
                            whence: Whence::End,
                            c_whence: 2,
                        },
                        _ => Cmd::Seek {
                            offset: distance,
                            whence: Whence::Current,
                            c_whence: 1,
                        },
                    }
                }
            }
        } else if rng.next_u32() % 4 == 3 {
            Cmd::Put
        } else {
            Cmd::Write
        };
        match cmd {
            Cmd::Write => {
                let len = (rng.next_u32() % 1501) as usize;
                let mut data = vec![0; len];
                rng.bytes(&mut data);
                // Vor überschreibenden Zugriffen Sektoren vorladen (C-Fund, siehe Dateikopf)
                if model.cursor < model.size {
                    warm(&mut p, format, f, model.cursor, len as u32, &what);
                }
                let c_n = p.c.write(f as i32, &data) as usize;
                let r_n = p.r.write(f, &data);
                assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
                model.write(&data[..r_n], &what);
                compare_tell_eof(&p, f, &what);
                p.check(&what);
                let pending = settle(&mut p, f, &what);
                finish_model(&mut model, pending, p.r.files[f].cursor, &what);
            }
            Cmd::Put => {
                let byte = rng.next_u32() as u8;
                if model.cursor < model.size {
                    warm(&mut p, format, f, model.cursor, 1, &what);
                }
                p.c.put(f as i32, byte);
                p.r.put(f, byte);
                compare_tell_eof(&p, f, &what);
                p.check(&what);
                let pending = settle(&mut p, f, &what);
                let observed = p.r.files[f].cursor;
                // Ein Einzelbyte rückt den Zeiger um höchstens eins vor
                let delta = observed.wrapping_sub(model.cursor);
                assert!(delta <= 1, "{what}: put rückte um {delta} vor");
                if delta == 1 {
                    model.put(byte, &what);
                }
                finish_model(&mut model, pending, observed, &what);
            }
            Cmd::Read => {
                let len = (rng.next_u32() % 1501) as usize;
                let c_data = p.c.read(f as i32, len);
                let mut buf = vec![0; len];
                let r_n = p.r.read(f, &mut buf);
                assert_eq!(r_n, c_data.len(), "{what}: gelesene Bytes");
                assert_eq!(&buf[..r_n], &c_data[..], "{what}: gelesene Daten");
                // Die gelesenen Bytes müssen dem mitgeführten Inhalt entsprechen
                let at = model.cursor as usize;
                assert!(
                    at + r_n <= model.content.len(),
                    "{what}: Lesen hinter dem Modell-Inhalt"
                );
                assert_eq!(
                    &c_data[..],
                    &model.content[at..at + r_n],
                    "{what}: gelesener Inhalt"
                );
                model.cursor += r_n as u32;
                compare_tell_eof(&p, f, &what);
                p.check(&what);
                let pending = settle(&mut p, f, &what);
                finish_model(&mut model, pending, p.r.files[f].cursor, &what);
            }
            Cmd::Seek {
                offset,
                whence,
                c_whence,
            } => {
                // `afatfs_fseek` hebt die Länge am Eingang auf den Stand des Zeigers
                model.size = model.size.max(model.cursor);
                let c_status = p.c.seek(f as i32, offset, c_whence);
                let r_step = p.r.seek(f, offset, whence);
                assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
                compare_tell_eof(&p, f, &what);
                p.check(&what);
                let pending = settle(&mut p, f, &what);
                let observed = p.r.files[f].cursor;
                if matches!(pending, Op::Seek { .. }) {
                    model.size = model.size.max(observed);
                }
                model.cursor = observed;
            }
        }
        clear_logs_if_long(&mut p);
    }
    // Ans Ende und an den Anfang springen; das hebt die Länge auf den Stand des Zeigers
    for (whence, c_whence) in [(Whence::End, 2), (Whence::Set, 0)] {
        let what = format!("{what} Ende {whence:?}");
        model.size = model.size.max(model.cursor);
        let c_status = p.c.seek(f as i32, 0, c_whence);
        let r_step = p.r.seek(f, 0, whence);
        assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
        drive(&mut p, &what);
        let pending = settle(&mut p, f, &what);
        let observed = p.r.files[f].cursor;
        if matches!(pending, Op::Seek { .. }) {
            model.size = model.size.max(observed);
        }
        model.cursor = observed;
        assert_eq!(model.size, p.r.files[f].size, "{what}: Modell-Länge");
        p.check(&what);
    }
    if readable {
        // Den ganzen Inhalt über die Dateischnittstelle lesen und mit dem Modell vergleichen
        let mut back = Vec::new();
        for runde in 0..100_000 {
            let what = format!("{what} Rücklesen {runde}");
            drive(&mut p, &what);
            let mut buf = [0; BLOCK];
            let c_data = p.c.read(f as i32, BLOCK);
            let r_n = p.r.read(f, &mut buf);
            assert_eq!(r_n, c_data.len(), "{what}: gelesene Bytes");
            assert_eq!(&buf[..r_n], &c_data[..], "{what}: gelesene Daten");
            p.check(&what);
            back.extend_from_slice(&buf[..r_n]);
            model.cursor += r_n as u32;
            let pending = settle(&mut p, f, &what);
            finish_model(&mut model, pending, p.r.files[f].cursor, &what);
            if r_n == 0 && p.r.eof(f) {
                break;
            }
        }
        assert!(p.r.eof(f), "{what}: Lesen kommt nicht ans Ende");
        assert_eq!(back, model.content, "{what}: Inhalt der Datei");
        flush_all(&mut p, &what);
    } else {
        // «as» hat kein Leserecht, `read` liefert hier auf beiden Seiten 0; die Schleife oben
        // käme nie ans Ende. Der mitgeführte Inhalt wird deshalb nach dem Spülen direkt von
        // der Karte gelesen und verglichen.
        let what = format!("{what} Lesen auf «as»");
        drive(&mut p, &what);
        let mut buf = [0; BLOCK];
        let c_data = p.c.read(f as i32, BLOCK);
        let r_n = p.r.read(f, &mut buf);
        assert_eq!((r_n, c_data.len()), (0, 0), "{what}: Lesen auf «as»");
        p.check(&what);
        flush_all(&mut p, &what);
        let back = card_content(&p, format, f, model.content.len());
        assert_eq!(back, model.content, "{what}: Inhalt der Datei");
    }
    // Karte in Ordnung, Dateien und FAT stimmen
    p.check_disks(&what);
}

#[test]
fn random_commands_w_plus() {
    for (format, seed) in [(F32, 201), (F16, 202), (F32_BIG, 203)] {
        for failures in [0, 30] {
            random_commands(format, seed + failures, "w+", failures);
        }
    }
}

#[test]
fn random_commands_as() {
    for (format, seed) in [(F32, 211), (F16, 212), (F32_BIG, 213)] {
        for failures in [0, 30] {
            random_commands(format, seed + failures, "as", failures);
        }
    }
}

/// `write` auf eine Datei mit Modus `r` und `read` auf eine mit Modus `as` liefern 0.
#[test]
fn mode_gates_return_zero() {
    for (format, seed) in [(F32, 221), (F16, 222)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        // Datei mit Inhalt, damit «r» sie öffnen kann
        format.occupy(&mut disk, b"A       BIN", 300, 310);
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Modi");
        let f = open_c(&mut p, "a.bin", "r", &what);
        let data = [1u8, 2, 3, 4];
        let c_n = p.c.write(f as i32, &data);
        let r_n = p.r.write(f, &data);
        assert_eq!((c_n, r_n), (0, 0), "{what}: Schreiben auf «r»");
        p.c.put(f as i32, 9);
        p.r.put(f, 9);
        let c_tell = p.c.tell(f as i32);
        assert_eq!(
            p.r.tell(f),
            (c_tell >= 0).then_some(c_tell as u32),
            "{what}: tell"
        );
        // Lesen geht auf «r»; bei kaltem Zwischenspeicher liefert der erste Versuch 0
        let mut buf = [0; 16];
        let mut gelesen = 0;
        for versuch in 0..100 {
            let what = format!("{what} Lesen {versuch}");
            drive(&mut p, &what);
            let c_data = p.c.read(f as i32, 16);
            gelesen = p.r.read(f, &mut buf);
            assert_eq!(gelesen, c_data.len(), "{what}: gelesene Bytes auf «r»");
            assert_eq!(
                &buf[..gelesen],
                &c_data[..],
                "{what}: gelesene Daten auf «r»"
            );
            p.check(&what);
            if gelesen > 0 {
                break;
            }
            settle(&mut p, f, &what);
        }
        assert!(gelesen > 0, "{what}: «r» liest");
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        // «as»: schreiben ja, lesen nein
        let g = open_c(&mut p, "b.bin", "as", &what);
        let c_data = p.c.read(g as i32, 16);
        let r_n = p.r.read(g, &mut buf);
        assert_eq!((c_data.len(), r_n), (0, 0), "{what}: Lesen auf «as»");
        // Schreiben geht auf «as»; der erste Versuch läuft über das Anhängen eines Superclusters
        let mut geschrieben = 0;
        for versuch in 0..100 {
            let what = format!("{what} Schreiben {versuch}");
            drive(&mut p, &what);
            let c_n = p.c.write(g as i32, &data);
            geschrieben = p.r.write(g, &data);
            assert_eq!(
                geschrieben, c_n as usize,
                "{what}: geschriebene Bytes auf «as»"
            );
            p.check(&what);
            if geschrieben > 0 {
                break;
            }
            settle(&mut p, g, &what);
        }
        assert!(geschrieben > 0, "{what}: «as» schreibt");
        drive(&mut p, &what);
        settle(&mut p, g, &what);
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// C-Fund (im Bericht zu T-1648 gemeldet): Schreibt die Datei an einer Sektorgrenze weniger
/// Bytes, als nach dem Schreibpunkt noch Dateidaten im Sektor liegen, und ist der Sektor nicht
/// zwischengespeichert, liest C den Originalinhalt nicht vor und überschreibt den Rest des
/// Sektors mit altem Pufferinhalt. Der Test stellt das Szenario auf beiden Seiten gleich nach:
/// 600 Bytes Muster, Sprung an den Anfang (löst die Schreibsperre), Spülen, Verdrängen des
/// Daten-Sektors durch fremde Sektoren, Sprung auf die Grenze 512, kurzes Schreiben von
/// 10 Bytes. Beide Seiten müssen gleich lesen, und der Schwanz ab Byte 522
/// bleibt erhalten (F-125).
#[test]
fn boundary_write_keeps_tail() {
    for (format, seed) in [(F32, 241), (F16, 242)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Grenzschreiben");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        // 600 Bytes Muster A schreiben
        let mut data = vec![0u8; 600];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        assert_eq!(at, 600, "{what}: geschrieben");
        // Sprung an den Anfang löst die Schreibsperre, damit der Sektor verdrängt werden kann
        {
            let what = format!("{what} Sprung an den Anfang");
            let c_status = p.c.seek(f as i32, 0, 0);
            let r_step = p.r.seek(f, 0, Whence::Set);
            assert_eq!(status(&r_step), c_status, "{what}: Status");
            drive(&mut p, &what);
            settle(&mut p, f, &what);
        }
        flush_all(&mut p, &what);
        // Fremde Sektoren laden, bis der Daten-Sektor ab 512 verdrängt ist
        for s in 0..40 {
            load_sector(&mut p, 3000 + s * 7, &what);
        }
        flush_all(&mut p, &what);
        // An die Sektorgrenze 512 springen und kurz schreiben (Muster B)
        let c_status = p.c.seek(f as i32, 512, 0);
        let r_step = p.r.seek(f, 512, Whence::Set);
        assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        assert_eq!(p.r.tell(f), Some(512), "{what}: Zeiger nach dem Sprung");
        let short = [0xAAu8; 10];
        let mut geschrieben = 0usize;
        while geschrieben < short.len() {
            let what = format!("{what} Kurz {geschrieben}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &short[geschrieben..]) as usize;
            let r_n = p.r.write(f, &short[geschrieben..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            geschrieben += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        flush_all(&mut p, &what);
        // Alles lesen: beide Seiten gleich, Schwanz ab 522 unverändert (F-125)
        let c_status = p.c.seek(f as i32, 0, 0);
        let r_step = p.r.seek(f, 0, Whence::Set);
        assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        let mut back = Vec::new();
        for runde in 0..1000 {
            let what = format!("{what} Lesen {runde}");
            drive(&mut p, &what);
            let mut buf = [0; 128];
            let c_data = p.c.read(f as i32, 128);
            let r_n = p.r.read(f, &mut buf);
            assert_eq!(r_n, c_data.len(), "{what}: gelesene Bytes");
            assert_eq!(&buf[..r_n], &c_data[..], "{what}: gelesene Daten");
            p.check(&what);
            back.extend_from_slice(&buf[..r_n]);
            settle(&mut p, f, &what);
            if r_n == 0 && p.r.eof(f) {
                break;
            }
        }
        assert_eq!(back.len(), 600, "{what}: zurückgelesen");
        assert_eq!(&back[..512], &data[..512], "{what}: Anfang unverändert");
        assert_eq!(&back[512..522], &[0xAA; 10], "{what}: kurzes Muster");
        assert_eq!(&back[522..], &data[522..], "{what}: Schwanz");
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): `seek_atomic` direkt gegen C, mit negativen und extremen Abständen.
/// Die zufälligen Befehle erreichen negative Abstände nie, weil `seek` sie in SEEK_SET umrechnet
/// und `write`/`read` nur vorwärts springen. Der Sweep prüft die Sektorschnellbahn (auch mit
/// überlaufendem Offset), die Grenzprüfung gegen die Clustergrösse, den Clusterwechsel und das
/// Aufheben der Sperren, aus dem Zustand «Zeiger hinter der Länge» und an festen Stellen.
#[test]
fn seek_atomic_sweep_matches_c() {
    for (format, seed) in [(F32, 251), (F16, 252), (F32_BIG, 253)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} atomar");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        let cb = format.cluster_bytes();
        // 2 Cluster + 500 Bytes schreiben; die Länge hinkt wie in C hinterher (erst seek hebt sie an)
        let data = vec![0x5Au8; (2 * cb + 500) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        assert_eq!(at, data.len(), "{what}: geschrieben");
        flush_all(&mut p, &what);
        let cbi = cb as i32;
        let offsets = [
            i32::MIN,
            -3 * cbi - 1,
            -2 * cbi,
            -cbi - 1,
            -cbi,
            -1025,
            -1024,
            -513,
            -512,
            -511,
            -2,
            -1,
            0,
            1,
            2,
            511,
            512,
            513,
            1024,
            cbi - 1,
            cbi,
            cbi + 1,
            2 * cbi,
            3 * cbi + 499,
            i32::MAX,
        ];
        // Erst aus dem Zustand «Zeiger hinter der Länge», dann an festen Stellen
        let mut positions: Vec<Option<u32>> = vec![None];
        for pos in [
            0,
            1,
            511,
            512,
            513,
            cb - 1,
            cb,
            cb + 1,
            2 * cb,
            2 * cb + 499,
            2 * cb + 500,
        ] {
            positions.push(Some(pos));
        }
        for pos in positions {
            for off in offsets {
                let what = format!("{what} pos {pos:?} off {off}");
                if let Some(pos) = pos {
                    // Vor jedem Versuch den Zeiger stellen; seek hebt die Länge auf den Stand des Zeigers
                    let c_status = p.c.seek(f as i32, pos as i32, 0);
                    let r_step = p.r.seek(f, pos as i32, Whence::Set);
                    assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
                    drive(&mut p, &what);
                    settle(&mut p, f, &what);
                    compare_tell_eof(&p, f, &what);
                    p.check(&what);
                }
                let c = p.c.seek_atomic(f as i32, off);
                let r = p.r.seek_atomic(f, off);
                assert_eq!(r, c, "{what}: Rückgabe von seek_atomic");
                drive(&mut p, &what);
                p.check(&what);
            }
        }
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): Befehle, während eine Sprungoperation wartet. Die zufälligen Befehle
/// verlangen eine freie Datei; C prüft `afatfs_fseek` und `afatfs_fseekAtomic` aber nicht auf
/// beschäftigt, `afatfs_fwrite`, `afatfs_fread` und `afatfs_ftell` schon. Der Test reiht einen
/// Sprung ein und ruft dann tell, eof, write, read, put und seek mit allen drei Arten auf
/// beiden Seiten; die wartende Operation läuft danach vom jeweiligen Zeiger aus weiter.
#[test]
fn commands_while_seek_pending_match_c() {
    for (format, seed) in [(F32, 261), (F16, 262), (F32_BIG, 263)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} beschäftigt");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        let cb = format.cluster_bytes();
        let data = vec![0xA5u8; (2 * cb + 500) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        flush_all(&mut p, &what);
        // Ein Sprung über die Clustergrösse hinaus reiht eine Operation ein
        let far = (cb + 100) as i32;
        let what = format!("{what} Einreihen");
        let c_status = p.c.seek(f as i32, far, 0);
        let r_step = p.r.seek(f, far, Whence::Set);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        assert_eq!(
            c_status, 0,
            "{what}: der Sprung muss eine Operation einreihen"
        );
        assert!(
            matches!(p.r.files[f].op, Op::Seek { .. }),
            "{what}: Operation"
        );
        drive(&mut p, &what);
        p.check(&what);
        // Während die Operation wartet: Abfragen und Befehle auf beiden Seiten
        compare_tell_eof(&p, f, &what);
        let c_n = p.c.write(f as i32, &[1, 2, 3]);
        let r_n = p.r.write(f, &[1, 2, 3]);
        assert_eq!((c_n, r_n), (0, 0), "{what}: Schreiben während Warten");
        let c_data = p.c.read(f as i32, 16);
        let mut buf = [0u8; 16];
        let r_n = p.r.read(f, &mut buf);
        assert_eq!((c_data.len(), r_n), (0, 0), "{what}: Lesen während Warten");
        p.c.put(f as i32, 7);
        p.r.put(f, 7);
        compare_tell_eof(&p, f, &what);
        p.check(&what);
        // seek während des Wartens: C prüft nicht auf beschäftigt, der atomare Sprung gelingt
        for (off, whence, c_whence) in [
            (100, Whence::Set, 0),
            (-30, Whence::Current, 1),
            (50, Whence::Current, 1),
            (0, Whence::End, 2),
            (100, Whence::End, 2),
        ] {
            let what = format!("{what} seek {off} {whence:?}");
            let c_status = p.c.seek(f as i32, off, c_whence);
            let r_step = p.r.seek(f, off, whence);
            assert_eq!(status(&r_step), c_status, "{what}: Status");
            compare_tell_eof(&p, f, &what);
            drive(&mut p, &what);
            p.check(&what);
        }
        // Die wartende Operation zu Ende führen; sie läuft vom jeweiligen Zeiger aus weiter
        let pending = settle(&mut p, f, &what);
        assert!(
            matches!(pending, Op::Seek { .. }),
            "{what}: es wartete ein Sprung"
        );
        compare_tell_eof(&p, f, &what);
        p.check(&what);
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): der Stammordner bei FAT16. Nach `Pair::ready` ist Griff `CWD` der
/// Stammordner, bei FAT16 mit C-Typ 2 (`AFATFS_FILE_TYPE_FAT16_ROOT_DIRECTORY`). Die zufälligen
/// Befehle öffnen nur gewöhnliche Dateien; die Wurzelzweige in `seek_atomic`, `cursor_sector`
/// und `at_end` erreicht kein anderer Test. Der Test springt mit allen drei Arten und ruft
/// `seek_atomic` direkt, auch mit negativen und extremen Abständen, und vergleicht zusätzlich
/// `tell`, `eof`, `at_end` und `cursor_sector`.
#[test]
fn fat16_root_directory_cursor_matches_c() {
    let mut disk = F16.disk(271);
    disk.max_delay = 3;
    let mut p = Pair::ready(F16, &disk);
    let what = "F16 Stammordner".to_string();
    let f = CWD;
    assert_eq!(p.r.files[f].kind, Kind::Fat16Root, "{what}: Art");
    assert_eq!(p.c.get("file.kind", f as i32), 2, "{what}: C-Art");
    // seek_atomic direkt: der Wurzelzweig kennt keine Clustergrenze und keine Längenprüfung
    for off in [
        0,
        1,
        511,
        512,
        513,
        4096,
        -1,
        -512,
        -513,
        -100_000,
        100_000,
        i32::MIN,
        i32::MAX,
    ] {
        let what = format!("{what} atomar {off}");
        let c = p.c.seek_atomic(f as i32, off);
        let r = p.r.seek_atomic(f, off);
        assert_eq!(r, c, "{what}: Rückgabe von seek_atomic");
        assert_eq!(
            p.r.tell(f),
            (p.c.tell(f as i32) >= 0).then_some(p.c.tell(f as i32) as u32),
            "{what}: tell"
        );
        assert_eq!(p.r.eof(f), p.c.eof(f as i32), "{what}: eof");
        assert_eq!(p.r.at_end(f), p.c.at_end(f as i32), "{what}: at_end");
        assert_eq!(
            p.r.cursor_sector(f),
            p.c.cursor_sector(f as i32),
            "{what}: cursor_sector"
        );
        drive(&mut p, &what);
        p.check(&what);
    }
    // Sprünge mit allen drei Arten; seek hebt die Länge auf den Stand des Zeigers und begrenzt
    for (off, whence, c_whence) in [
        (0, Whence::Set, 0),
        (100, Whence::Set, 0),
        (513, Whence::Set, 0),
        (4096, Whence::Set, 0),
        (-100, Whence::Current, 1),
        (700, Whence::Current, 1),
        (0, Whence::End, 2),
        (-512, Whence::End, 2),
        (1000, Whence::End, 2),
    ] {
        let what = format!("{what} seek {off} {whence:?}");
        let c_status = p.c.seek(f as i32, off, c_whence);
        let r_step = p.r.seek(f, off, whence);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        compare_tell_eof(&p, f, &what);
        assert_eq!(p.r.at_end(f), p.c.at_end(f as i32), "{what}: at_end");
        assert_eq!(
            p.r.cursor_sector(f),
            p.c.cursor_sector(f as i32),
            "{what}: cursor_sector"
        );
        p.check(&what);
    }
    p.check_disks(&what);
}

/// Dateinummern ausserhalb von `files` dürfen nicht abbrechen und keine Befehle auslösen.
#[test]
fn out_of_range_file_numbers_are_graceful() {
    let disk = F32.disk(231);
    let mut fs = Fs::new(disk);
    assert_eq!(fs.retain_for_read(99), None);
    assert_eq!(fs.lock_for_write(99), None);
    assert!(!fs.seek_atomic(99, 100));
    assert!(!fs.seek_continue(99));
    assert_eq!(fs.seek_forward(99, 100, false), Err(Wait::Failed));
    assert_eq!(fs.seek(99, 100, Whence::Set), Err(Wait::Failed));
    assert_eq!(fs.seek(99, -100, Whence::Current), Err(Wait::Failed));
    assert_eq!(fs.tell(99), None);
    assert!(fs.eof(99));
    assert_eq!(fs.write(99, &[1, 2]), 0);
    assert_eq!(fs.read(99, &mut [0; 4]), 0);
    fs.put(99, 7);
    assert!(
        fs.card.log.is_empty(),
        "keine Befehle für ungültige Dateinummern"
    );
}

/// Stellt den Zeiger mit `seek` ab Dateianfang auf `pos` und vergleicht mit C.
fn seek_setze(p: &mut Pair, f: usize, pos: u32, what: &str) {
    let c_status = p.c.seek(f as i32, pos as i32, 0);
    let r_step = p.r.seek(f, pos as i32, Whence::Set);
    assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
    drive(p, what);
    settle(p, f, what);
    assert_eq!(p.r.tell(f), Some(pos), "{what}: Zeiger nach dem Sprung");
    compare_tell_eof(p, f, what);
    p.check(what);
}

/// Springt um 0 ab dem Zeiger (`Whence::Current`) und vergleicht mit C; `erwartet` ist der
/// Zeiger, der danach stehen muss.
fn seek_current0(p: &mut Pair, f: usize, erwartet: u32, what: &str) {
    let c_status = p.c.seek(f as i32, 0, 1);
    let r_step = p.r.seek(f, 0, Whence::Current);
    assert_eq!(
        status(&r_step),
        c_status,
        "{what}: Status von seek Current 0"
    );
    drive(p, what);
    settle(p, f, what);
    compare_tell_eof(p, f, what);
    assert_eq!(p.r.tell(f), Some(erwartet), "{what}: Zeiger unverändert");
    p.check(what);
}

/// Sondierung (T-5648): `seek` mit Abstand 0 ab dem Zeiger (`Whence::Current`). Die zufälligen
/// Befehle treffen den Abstand 0 praktisch nie. Dabei darf nichts passieren: C (mit dem
/// F-114-Patch) springt um `min(Zeiger, Länge) - Zeiger = 0`, also weder entsperren noch Cluster
/// wechseln noch eine Operation einreihen. Der Test stellt den Zeiger an feste Stellen — ohne
/// Sperren, mit gesperrtem Schreibplatz, mit gehaltenem Leseplatz und hinter dem ersten
/// Cluster — und vergleicht Status, Zeiger und Zustand nach jedem Sprung mit C.
#[test]
fn seek_current_zero_matches_c() {
    for (format, seed) in [(F32, 281), (F16, 282), (F32_BIG, 283)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} Current0");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        let cb = format.cluster_bytes();
        // 2 Cluster + 300 Bytes Inhalt
        let data = vec![0x5Au8; (2 * cb + 300) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        assert_eq!(at, data.len(), "{what}: geschrieben");
        flush_all(&mut p, &what);
        // Ohne Sperren: Anfang, Sektorgrenzen, Clustergrenze, hinter dem ersten Cluster, Ende
        for pos in [
            0u32,
            100,
            511,
            512,
            cb - 1,
            cb,
            cb + 100,
            2 * cb,
            2 * cb + 300,
        ] {
            let what = format!("{what} frei {pos}");
            seek_setze(&mut p, f, pos, &what);
            seek_current0(&mut p, f, pos, &what);
        }
        // Mit gesperrtem Schreibplatz und mit gehaltenem Leseplatz
        for pos in [100u32, 600, cb + 100] {
            let what = format!("{what} gesperrt {pos}");
            seek_setze(&mut p, f, pos, &what);
            // Ein Byte schreiben, das mitten im Sektor liegen bleibt; der Platz bleibt gesperrt
            let byte = [0x77u8];
            let mut geschrieben = 0usize;
            for versuch in 0..100 {
                let what = format!("{what} Schreiben {versuch}");
                drive(&mut p, &what);
                let c_n = p.c.write(f as i32, &byte) as usize;
                let r_n = p.r.write(f, &byte);
                assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
                geschrieben += r_n;
                p.check(&what);
                if geschrieben == 1 {
                    break;
                }
                settle(&mut p, f, &what);
            }
            assert_eq!(geschrieben, 1, "{what}: Schreiben geht");
            assert!(
                p.r.files[f].locked.is_some(),
                "{what}: Schreibplatz gesperrt"
            );
            seek_current0(&mut p, f, pos + 1, &what);
            // Ein Byte lesen; der Platz bleibt gehalten
            let what = format!("{what} gehalten {pos}");
            seek_setze(&mut p, f, pos, &what);
            let mut gelesen = 0usize;
            for versuch in 0..100 {
                let what = format!("{what} Lesen {versuch}");
                drive(&mut p, &what);
                let c_data = p.c.read(f as i32, 1);
                let mut buf = [0u8; 1];
                let r_n = p.r.read(f, &mut buf);
                assert_eq!(r_n, c_data.len(), "{what}: gelesene Bytes");
                assert_eq!(&buf[..r_n], &c_data[..], "{what}: gelesene Daten");
                gelesen = r_n;
                p.check(&what);
                if gelesen == 1 {
                    break;
                }
                settle(&mut p, f, &what);
            }
            assert_eq!(gelesen, 1, "{what}: Lesen geht");
            assert!(
                p.r.files[f].retained.is_some(),
                "{what}: Leseplatz gehalten"
            );
            seek_current0(&mut p, f, pos + 1, &what);
        }
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): `opened` darf durch Zeiger-Operationen nie verändert werden. In C setzt
/// nur der Rückruf von `afatfs_fopen` die Datei auf geöffnet; `afatfs_fwrite`, `afatfs_fread`,
/// `afatfs_fputc` und `afatfs_fseek` übergeben keinen Rückruf. Der Test lässt C die Datei anlegen
/// (Rust übernimmt den Zustand ohne Öffnen, `opened` bleibt `Pending`) und prüft nach jedem
/// Schreiben, Lesen, Einzelbyte und Sprung sowie nach jeder Fortsetzung, dass `opened`
/// unverändert bleibt. Das Feld ist nicht Teil des C-Abgleichs, deshalb prüft der Test es
/// direkt am Rust-Zustand.
#[test]
fn cursor_operations_leave_opened_untouched() {
    for (format, seed) in [(F32, 291), (F16, 292), (F32_BIG, 293)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} opened");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        // Rust hat die Datei nie geöffnet; nur C hat sie angelegt
        assert_eq!(
            p.r.files[f].opened,
            Opened::Pending,
            "{what}: Ausgangszustand"
        );
        let cb = format.cluster_bytes();
        let data = vec![0xA5u8; (2 * cb + 100) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            assert_eq!(
                p.r.files[f].opened,
                Opened::Pending,
                "{what}: write veränderte opened"
            );
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
            assert_eq!(
                p.r.files[f].opened,
                Opened::Pending,
                "{what}: Fortsetzung veränderte opened"
            );
        }
        flush_all(&mut p, &what);
        // Einzelbyte in den gesperrten Platz mitten in der Datei
        seek_setze(&mut p, f, 100, &what);
        let byte = [0x77u8];
        let mut geschrieben = 0usize;
        for versuch in 0..100 {
            let what = format!("{what} Byte {versuch}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &byte) as usize;
            let r_n = p.r.write(f, &byte);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            geschrieben += r_n;
            p.check(&what);
            if geschrieben == 1 {
                break;
            }
            settle(&mut p, f, &what);
        }
        assert_eq!(geschrieben, 1, "{what}: Schreiben geht");
        assert!(
            p.r.files[f].locked.is_some(),
            "{what}: Schreibplatz gesperrt"
        );
        p.c.put(f as i32, 0x88);
        p.r.put(f, 0x88);
        assert_eq!(
            p.r.files[f].opened,
            Opened::Pending,
            "{what}: put veränderte opened"
        );
        compare_tell_eof(&p, f, &what);
        p.check(&what);
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        assert_eq!(
            p.r.files[f].opened,
            Opened::Pending,
            "{what}: put-Fortsetzung veränderte opened"
        );
        // Lesen über Sektor- und Clustergrenzen hinweg
        seek_setze(&mut p, f, 0, &what);
        assert_eq!(
            p.r.files[f].opened,
            Opened::Pending,
            "{what}: seek veränderte opened"
        );
        let mut gelesen = 0usize;
        for runde in 0..100_000 {
            let what = format!("{what} Lesen {runde}");
            drive(&mut p, &what);
            let mut buf = vec![0u8; 1000];
            let c_data = p.c.read(f as i32, 1000);
            let r_n = p.r.read(f, &mut buf);
            assert_eq!(r_n, c_data.len(), "{what}: gelesene Bytes");
            assert_eq!(&buf[..r_n], &c_data[..], "{what}: gelesene Daten");
            assert_eq!(
                p.r.files[f].opened,
                Opened::Pending,
                "{what}: read veränderte opened"
            );
            gelesen += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
            assert_eq!(
                p.r.files[f].opened,
                Opened::Pending,
                "{what}: Fortsetzung veränderte opened"
            );
            if r_n == 0 && p.r.eof(f) {
                break;
            }
        }
        assert_eq!(gelesen, data.len(), "{what}: alles gelesen");
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): der Rückgabewert von `seek_continue`. C: `afatfs_fseekInternalContinue`
/// «Returns true if the seek was completed, or false if it is still in progress». Der Test
/// reiht einen Sprung über die Clustergrenze ein und setzt ihn von Hand fort; die Rückgabe muss
/// genau dann `true` sein, wenn die Operation danach fertig ist (`op == None`), und der Zustand
/// muss bei jedem Schritt mit C übereinstimmen.
#[test]
fn seek_continue_reports_completion() {
    for (format, seed) in [(F32, 311), (F16, 312), (F32_BIG, 313)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} continue");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        let cb = format.cluster_bytes();
        // 2 Cluster + 300 Bytes Inhalt
        let data = vec![0x5Au8; (2 * cb + 300) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        flush_all(&mut p, &what);
        // Sprung über die Clustergrenze hinaus reiht eine Operation ein
        let ziel = (cb + 100) as i32;
        let what = format!("{what} Einreihen");
        let c_status = p.c.seek(f as i32, ziel, 0);
        let r_step = p.r.seek(f, ziel, Whence::Set);
        assert_eq!(status(&r_step), c_status, "{what}: Status");
        assert_eq!(
            c_status, 0,
            "{what}: der Sprung muss eine Operation einreihen"
        );
        assert!(
            matches!(p.r.files[f].op, Op::Seek { .. }),
            "{what}: Operation"
        );
        // Von Hand fortsetzen; die Rückgabe muss den Abschluss melden
        for runde in 0..10_000 {
            let what = format!("{what} Runde {runde}");
            drive(&mut p, &what);
            p.c.proceed(f as i32);
            let rop = p.r.files[f].op;
            if rop != Op::None {
                assert!(
                    matches!(rop, Op::Seek { .. }),
                    "{what}: unerwartete Operation {rop:?}"
                );
                let fertig = p.r.seek_continue(f);
                assert_eq!(
                    fertig,
                    p.r.files[f].op == Op::None,
                    "{what}: Rückgabe von seek_continue"
                );
            }
            p.check(&what);
            clear_logs_if_long(&mut p);
            if p.r.files[f].op == Op::None && p.c.get("file.op", f as i32) == 0 {
                break;
            }
        }
        assert_eq!(p.r.files[f].op, Op::None, "{what}: wird nicht fertig");
        assert_eq!(
            p.c.get("file.op", f as i32),
            0,
            "{what}: C wird nicht fertig"
        );
        assert_eq!(
            p.r.tell(f),
            Some(ziel as u32),
            "{what}: Zeiger nach dem Sprung"
        );
        compare_tell_eof(&p, f, &what);
        p.check(&what);
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}

/// Sondierung (T-5648): `seek_continue` ohne wartenden Sprung. C ruft
/// `afatfs_fseekInternalContinue` nur bei einer Seek-Operation auf (Dispatch in
/// `afatfs_fileOperationContinue`); für jeden anderen Operationszustand liefert Rust `true`
/// («der Sprung ist fertig»), damit ein polldender Aufrufer nicht endlos «später erneut»
/// bekommt. Der Test ruft die Funktion direkt bei freier Datei und nach einem abgeschlossenen
/// Sprung und prüft, dass sich der Zustand dabei nicht ändert.
#[test]
fn seek_continue_without_pending_seek_reports_done() {
    for (format, seed) in [(F32, 301), (F16, 302)] {
        let mut disk = format.disk(seed);
        disk.max_delay = 3;
        let mut p = Pair::ready(format, &disk);
        let what = format!("{format:?} continue leer");
        let f = open_c(&mut p, "a.bin", "w+", &what);
        assert_eq!(p.r.files[f].op, Op::None, "{what}: keine Operation");
        // Freie Datei: fertig melden, nicht «später erneut»
        assert!(p.r.seek_continue(f), "{what}: ohne Sprung fertig");
        assert_eq!(p.r.files[f].op, Op::None, "{what}: Zustand unverändert");
        p.check(&what);
        // Inhalt anlegen und einen Sprung über die Clustergrenze einreihen
        let cb = format.cluster_bytes();
        let data = vec![0x5Au8; (cb + 200) as usize];
        let mut at = 0usize;
        while at < data.len() {
            let what = format!("{what} Schreiben {at}");
            drive(&mut p, &what);
            let c_n = p.c.write(f as i32, &data[at..]) as usize;
            let r_n = p.r.write(f, &data[at..]);
            assert_eq!(r_n, c_n, "{what}: geschriebene Bytes");
            at += r_n;
            p.check(&what);
            settle(&mut p, f, &what);
        }
        flush_all(&mut p, &what);
        let ziel = (cb + 100) as i32;
        let c_status = p.c.seek(f as i32, ziel, 0);
        let r_step = p.r.seek(f, ziel, Whence::Set);
        assert_eq!(status(&r_step), c_status, "{what}: Status von seek");
        drive(&mut p, &what);
        settle(&mut p, f, &what);
        assert_eq!(p.r.files[f].op, Op::None, "{what}: Sprung abgeschlossen");
        assert_eq!(
            p.r.tell(f),
            Some(ziel as u32),
            "{what}: Zeiger nach dem Sprung"
        );
        // Nach dem Abschluss genauso: fertig, Zustand unverändert
        assert!(p.r.seek_continue(f), "{what}: nach Abschluss fertig");
        assert_eq!(p.r.files[f].op, Op::None, "{what}: Zustand unverändert");
        compare_tell_eof(&p, f, &what);
        p.check(&what);
        flush_all(&mut p, &what);
        p.check_disks(&what);
    }
}
