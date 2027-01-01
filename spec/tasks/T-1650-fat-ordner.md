+++
id = "T-1650"
title = "Dateisystem: Ordner durchsuchen und verlängern"
status = "done"
layer = "core"
depends = ["T-1648"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/dir.rs", "crates/bf-fat/tests/dir.rs"]
context = [
  "crates/bf-fat/src/lib.rs:34-60",
  "crates/bf-fat/src/lib.rs:113-132",
  "crates/bf-fat/src/lib.rs:170-187",
  "crates/bf-fat/src/lib.rs:254-282",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2180-2411",
  "crates/bf-fat/tests/common/mod.rs:28-133",
  "crates/bf-oracle-fc/src/fat.rs:608-646",
  "crates/bf-oracle-fc/src/fat.rs:388-440",
]

[[test]]
id = "T-1650-1"
level = "host"
command = 'cargo test -p bf-fat --test dir'
measure = 'Einträge, Zustand und Karte gegen das C-Original in Ordnern mit bis zu 600 Einträgen'
expect = 'gleich'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Ordner durchsuchen und verlängern

## Ziel
Einträge eines Ordners der Reihe nach liefern, einen freien Platz finden und den Ordner bei Bedarf um einen Cluster verlängern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<C: Card> Fs<C> {
    /// C: afatfs_findFirst
    pub fn find_first(&mut self, folder: usize, finder: &mut EntryPos);
    /// `Ok(Some((platz, anfang)))`: Der Eintrag steht in `data[platz][anfang..anfang + 32]`; `Ok(None)`: Ende des
    /// Ordners. C: afatfs_findNext
    pub fn find_next(&mut self, folder: usize, finder: &mut EntryPos) -> Step<Option<(usize, usize)>>;
    /// C: afatfs_findLast
    pub fn find_last(&mut self, folder: usize);
    /// `parent`: Cluster des übergeordneten Ordners, 0 für den Stammordner. C: afatfs_extendSubdirectory
    pub fn extend(&mut self, folder: usize, parent: u32) -> Step;
    /// Setzt `Op::Extend` fort. C: afatfs_extendSubdirectoryContinue
    pub fn extend_continue(&mut self, folder: usize) -> Step;
    /// Freier Platz, bereits als geändert markiert. C: afatfs_allocateDirectoryEntry
    pub fn allocate_entry(&mut self, folder: usize, finder: &mut EntryPos) -> Step<(usize, usize)>;
}
```

## Vorgaben
- Vorhanden: `retain_for_read`, `seek`, `seek_atomic`, `at_end`, `cursor_sector`, `cursor_place`, `new_append`, `append_step`, `mark_dirty`, `sector`; in `format`: `ENTRIES`, `is_terminator`, `is_deleted`, `set_first_cluster`, `attrib::DIRECTORY`.
- `finder.index` ist vor dem ersten Eintrag -1, der letzte im Sektor `ENTRIES - 1`.
- `op` wie in T-1646: herauskopieren, bei `Busy` zurückschreiben, sonst `Op::None`. In C liegt der Zustand von `appendFreeCluster` am Anfang von `extendSubdirectory`, in Rust im Feld `append`.
- Neue Cluster werden Sektor für Sektor mit Nullen gefüllt. Bleibt das in der Mitte stehen, macht der nächste Aufruf beim Zeiger weiter. Schlägt `sector` mit `Failed` fehl, liefert C `Failed`, ohne `op` zu ändern; ebenso Rust.
- `.` und `..` nur, wenn der Ordner einen eigenen Eintrag hat (`entry.sector != 0`) und der Zeiger auf 0 steht. Sie haben nur Name, Attribut und Cluster.
- C fragt den Erfolg von `afatfs_fseekAtomic` mit `afatfs_assert` ab: `let ok = self.seek_atomic(…); self.ensure(ok);`.
- Der Rückruf von `extendSubdirectory` ist in C immer `NULL` und entfällt. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. Der aktuelle Ordner ist Nummer 3 (`CWD`). `p.c.find_next(3, &mut f)` liefert Status und die 32 Bytes, `p.c.allocate_entry(3, &mut f)`, `p.c.extend(3, -1)`, weiter mit `p.c.proceed(3)`. `CFinder` hat die Felder `sector` und `index` (vergleichen).
- Stammordner mit 0, 15, 16, 17 und 600 Dateien (in `F32` viele Cluster, `F16` höchstens 512 Einträge): alle Einträge mit `find_next` durchgehen, mit `max_delay` 3
- 700-mal `allocate_entry`, danach auf beiden Seiten denselben Eintrag hineinschreiben (`format::new_entry`); in C über `p.c.data(platz)`. FAT32 wächst, FAT16 liefert am Ende `Failed`
- Dazwischen einzelne Einträge löschen (erstes Byte 0xE5); der nächste freie Platz ist dort
- Neuer Unterordner: mit C `mkdir("logs")` anlegen und fertig pollen, `chdir`, `take_over`, dann `extend`: erster Sektor enthält `.` und `..`, alle übrigen Sektoren des Clusters sind 0. Auch mit `F32_BIG` (64 Sektoren je Cluster)

## Nicht im Umfang
- Dateien anlegen (T-1652)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
