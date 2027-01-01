+++
id = "T-1646"
title = "Dateisystem: Dateien verlängern, Ordnereintrag speichern"
status = "done"
layer = "core"
depends = ["T-1644"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/space.rs", "crates/bf-fat/tests/space.rs"]
context = [
  "crates/bf-fat/src/lib.rs:34-60",
  "crates/bf-fat/src/lib.rs:113-132",
  "crates/bf-fat/src/lib.rs:132-170",
  "crates/bf-fat/src/lib.rs:254-282",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1198-1201",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1203-1213",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:909-917",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:922-931",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1339-1362",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1479-1529",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1545-1627",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1629-1664",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1687-1760",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1775-1798",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1806-1821",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1827-1834",
  "crates/bf-fat/tests/common/mod.rs:28-133",
]

[[test]]
id = "T-1646-1"
level = "host"
command = 'cargo test -p bf-fat --test space'
measure = 'Zustand, Befehle und Karte gegen das C-Original beim Verlängern von Dateien'
expect = 'gleich'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Dateien verlängern, Ordnereintrag speichern

## Ziel
Einer Datei Platz geben: einen Cluster oder, fortlaufend, einen Supercluster aus dem freien Bereich, und ihren Eintrag im Ordner nachführen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Dateien sind Nummern in `self.files`.
```rust
/// C: afatfsSaveDirectoryEntryMode_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Save { Normal, ForClose, Deleted }
impl<C: Card> Fs<C> {
    /// C: afatfs_fileUpdateFilesize
    pub fn update_size(&mut self, file: usize);
    /// C: afatfs_fileUnlockCacheSector
    pub fn unlock(&mut self, file: usize);
    /// Nächster Cluster der Datei, 0 am Ende einer fortlaufenden. C: afatfs_fileGetNextCluster
    pub fn next_of(&mut self, file: usize, cluster: u32) -> Step<u32>;
    /// C: afatfs_fileGetCursorPhysicalSector
    pub fn cursor_sector(&self, file: usize) -> u32;
    /// Sektor im Cluster. C: `sector` aus afatfs_fileGetCursorClusterAndSector
    pub fn cursor_place(&self, file: usize) -> u32;
    /// C: afatfs_isEndOfAllocatedFile
    pub fn at_end(&self, file: usize) -> bool;
    /// C: afatfs_saveDirectoryEntry
    pub fn save_entry(&mut self, file: usize, save: Save) -> Step;
    /// C: afatfs_appendRegularFreeClusterInitOperationState
    pub fn new_append(&self, previous: u32) -> AppendCluster;
    /// Ein Durchgang, ändert `op` der Datei nicht. Auch für neue Ordner (T-1650).
    /// C: afatfs_appendRegularFreeClusterContinue
    pub fn append_step(&mut self, file: usize, state: &mut AppendCluster) -> Step;
    /// Setzt `Op::AppendCluster` oder `Op::AppendSuper` der Datei fort und räumt `op` am Ende auf
    pub fn append_continue(&mut self, file: usize) -> Step;
    /// C: afatfs_appendFreeCluster
    pub fn append(&mut self, file: usize) -> Step;
}
```

## Vorgaben
- `Op` ist `Copy`: Zustand herauskopieren, Schritt ausführen, bei `Err(Wait::Busy)` den neuen Zustand als `op` zurückschreiben, sonst `op = Op::None`. Der Schritt selbst darf andere Felder der Datei ändern (`first`, `cluster`, `allocated`), also nie die ganze Datei zurückkopieren.
- `goto doMore` wird eine Schleife über `phase`.
- `append_step`: Misslingt in C ein Eintrag in der FAT oder im Ordner, bleibt die Phase stehen und der Rückgabewert ist `Busy`. Nur die Phase `Failure` liefert `Failed` und setzt `full`.
- Beim Supercluster (`super_step`, privat) liefert jeder Fehlschlag `Failed`. Der freie Bereich ist `self.files[FREE]`; sein `op` bleibt `Locked`.
- `save_entry`: ohne Eintrag (`entry.sector == 0`) sofort `Ok(())`. Im Eintrag nur Länge, Cluster und beim Löschen das erste Byte des Namens ändern (`format::set_size`, `set_first_cluster`; Eintrag `index` beginnt bei `index * 32`).
- Grössen laufen über: `wrapping_add`, `wrapping_sub`. `retain` nicht unter 0 (`saturating_sub`).
- Ein `usize` ausserhalb von `files` darf nicht abbrechen (`get`, `get_mut`). no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. Datei einrichten: Ordnereintrag vorher mit `F32.occupy(&mut disk, b"A       BIN", 300, 310)` anlegen, dann `p.c.set_file(0, 1, mode, first, size, eintrag_sektor, index)` und `p.take_over()`. Der Sektor des Stammordners ist bei FAT32 `F32.cluster_sector(2)`, bei FAT16 `F16.data_start() - 32`. C: `append(0)`, `proceed(0)`, `save_entry(0, art)`, `at_end`, `cursor_sector`, `file_next`, `unlock`. Rust setzt mit `append_continue(0)` fort. Zwischen den Schritten beide Seiten `poll_card` und `flush`.
- Gewöhnliche Datei auf `F32` und `F16`: am Ende der Kette (`cluster` 0, `previous` letzter Cluster; dazu in C mit `seek` ans Ende gehen und danach `take_over`) 200 Cluster anhängen, nach jedem Schritt `check`; danach ist die Kette 200 Cluster länger
- Leere Datei (`first` 0): der erste Cluster steht im Ordnereintrag
- Fortlaufende Datei (`mode` APPEND | CONTIGUOUS): 5 Supercluster anhängen. `FREESPAC.E` beginnt danach `5 * entries()` Cluster später, ihr Eintrag auf der Karte stimmt
- Karte fast voll: gewöhnlich bis `Failed`, `full` ist danach `true` auf beiden Seiten, jeder weitere Aufruf `Failed`; fortlaufend ohne Platz ebenso
- `save_entry` mit allen drei Arten, `Datei` und `Ordner` (Länge 0), mit `max_delay` 3 und `failures` 50

## Nicht im Umfang
- Zeiger bewegen (T-1648), neue Ordnercluster leeren (T-1650)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
