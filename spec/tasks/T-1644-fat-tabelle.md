+++
id = "T-1644"
title = "Dateisystem: Ketten in der FAT lesen, suchen, füllen"
status = "done"
layer = "core"
depends = ["T-1642"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/table.rs", "crates/bf-fat/tests/table.rs"]
context = [
  "crates/bf-fat/src/format.rs:1-200~",
  "crates/bf-fat/src/lib.rs:34-60",
  "crates/bf-fat/src/lib.rs:339-364",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1140-1158",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1168-1193",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1214-1330",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1378-1462",
  "crates/bf-fat/tests/common/mod.rs:28-133",
  "crates/bf-oracle-fc/src/fat.rs:685-696",
  "crates/bf-oracle-fc/src/fat.rs:707-730",
]

[[test]]
id = "T-1644-1"
level = "host"
command = 'cargo test -p bf-fat --test table'
measure = 'Ergebnis, Zustand und Karte gegen das C-Original für 20000 Schritte'
expect = 'gleich, F-112 behoben'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Ketten in der FAT lesen, suchen, füllen

## Ziel
Der nächste Cluster einer Kette, die Suche nach freien und belegten Clustern und das Schreiben ganzer Ketten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: afatfsClusterSearchCondition_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search { FreeAtSectorStart, Free, Occupied }
/// C: afatfsFATPattern_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill { Open, Terminated, Free }
impl<C: Card> Fs<C> {
    /// C: afatfs_FATGetNextCluster(0, …)
    pub fn next_cluster(&mut self, cluster: u32) -> Step<u32>;
    /// C: afatfs_FATSetNextCluster
    pub fn set_next(&mut self, cluster: u32, next: u32) -> Step;
    /// `Ok(true)`: `cluster` passt, `Ok(false)`: nichts vor `limit`, `cluster` ist dann `limit`.
    /// C: afatfs_findClusterWithCondition, FATAL ist `Err(Wait::Failed)`
    pub fn find_cluster(&mut self, search: Search, cluster: &mut u32, limit: u32) -> Step<bool>;
    /// C: afatfs_FATFillWithPattern
    pub fn fill(&mut self, fill: Fill, start: &mut u32, end: u32) -> Step;
}
```

## Vorgaben
- `self.sector(sektor, want, erase)` (T-1642) liefert den Platz, der Inhalt steht in `self.data[platz]`. `Volume` hat `fat_position`, `fat_sector`, `entry`, `set_entry`, `entries_per_sector`, `cluster_bytes`; Rechnungen aus C nicht noch einmal schreiben.
- `cluster` und `start` behalten bei `Err(Wait::Busy)` den erreichten Stand, der nächste Aufruf macht dort weiter.
- Der freie Bereich ist `self.files[FREE]` mit `first` und `size`.
- `C-FIX(F-112)`: Nach dem Überspringen des freien Bereichs FAT-Sektor und Eintrag neu aus `cluster` berechnen (`fat_position`).
- `is_multiple_of` statt `% x == 0`; Schleifen über den Sektor mit `u32` und `wrapping_add` für Cluster. Kein Eintrag ausserhalb des Sektors: `entry` und `set_entry` prüfen selbst.
- Bei `kind` weder FAT16 noch FAT32 meldet die Suche `Failed`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. `p.c.next_cluster(c, &mut n)`, `p.c.set_next(c, n)`, `p.c.find_cluster(art, &mut c, limit)` (Ergebnis 0 läuft, 1 gefunden, 2 unmöglich, 3 nichts), `p.c.fill(art, &mut start, end)`; Nummern in der Reihenfolge der Aufzählungen. Nach jedem Schritt auf beiden Seiten `poll_card` und `flush`, Rückgabe von `flush` gleich.
- Je 20000 Schritte auf `F32` und `F16` mit `max_delay` 2: Karte vorher mit `F32.occupy(&mut disk, b"A       BIN", 300, 900)` und weiteren Bereichen belegen (auch an Sektorgrenzen 128 und 256 beginnend und endend), dann zufällig alle vier Aufrufe; ein Aufruf mit `Busy` wird mit gleichen Argumenten bis zum Ende wiederholt
- `set_next` und `fill` nur in einem Bereich, den der Test belegt, damit die Karte gültig bleibt
- Suche über den freien Bereich hinweg: kurz davor beginnen, mit dem Sektor am Anfang des Bereichs schon im Zwischenspeicher (vorher `next_cluster(first)`) und ohne (F-112)
- `FreeAtSectorStart` mit einem Cluster mitten im Sektor: `Failed`, danach `State::Fatal` auf beiden Seiten
- Ohne C: nach `fill(Terminated)` über drei Sektoren und Schreiben auf die Karte liefert `F32.chain(&p.r.card, start)` genau die Folge

## Nicht im Umfang
- Dateien verlängern (T-1646)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
