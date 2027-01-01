+++
id = "T-1642"
title = "Dateisystem: Zwischenspeicher für Sektoren"
status = "done"
layer = "core"
depends = ["T-1640"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/cache.rs", "crates/bf-fat/tests/cache.rs"]
context = [
  "crates/bf-fat/src/lib.rs:34-60",
  "crates/bf-fat/src/lib.rs:84-111",
  "crates/bf-fat/src/lib.rs:339-364",
  "crates/bf-fat/src/lib.rs:389-396",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:633-746",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:749-758",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:764-773",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:786-855",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:860-885",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:947-1015",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3729-3738",
  "crates/bf-hal-api/src/sdcard.rs:7-55",
  "crates/bf-fat/tests/common/mod.rs:28-133",
  "crates/bf-oracle-fc/src/fat.rs:656-685",
]

[[test]]
id = "T-1642-1"
level = "host"
command = 'cargo test -p bf-fat --test cache'
measure = 'Zustand, Inhalt und Befehle an die Karte gegen das C-Original über 30000 Schritte'
expect = 'gleich'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Zwischenspeicher für Sektoren

## Ziel
Sektoren im Arbeitsspeicher halten, lesen lassen und geänderte in der richtigen Reihenfolge schreiben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<C: Card> Fs<C> {
    /// Bringt die Karte voran und verarbeitet, was fertig wurde. `true`: Die Karte nimmt Befehle an.
    /// C: sdcard_poll mit afatfs_sdcardReadComplete und afatfs_sdcardWriteComplete
    pub fn poll_card(&mut self) -> bool;
    /// C: afatfs_cacheSectorMarkDirty
    pub fn mark_dirty(&mut self, slot: usize);
    /// C: afatfs_findCacheSector
    pub fn cached(&self, sector: u32) -> Option<usize>;
    /// Platz des Sektors in `self.data`; `want`: Bits aus `want::…`. C: afatfs_cacheSector
    pub fn sector(&mut self, sector: u32, want: u8, erase: u32) -> Step<usize>;
    /// C: afatfs_flush
    pub fn flush(&mut self) -> bool;
    /// C: afatfs_sectorCacheInSync
    pub fn synced(&self) -> bool;
    /// C: afatfs_getFreeBufferSpace
    pub fn free_buffer_space(&self) -> u32;
}
```

## Vorgaben
- `poll_card`: `self.card.poll()`, dann `self.card.completion()`. Nach einem gelungenen Lesen die 512 Bytes aus `self.card.block()` in den Platz kopieren, der den Sektor hat und nicht `Empty` ist; vorher `self.ensure(state == Block::Reading)`. Der Vergleich der Pufferadresse aus C entfällt.
- Reihenfolge der Suche und jeder Zeitstempel zählen: `timer` steigt genau dort, wo `cacheTimer` in C steigt. Ein leerer Platz mit gleicher Sektornummer beendet die Suche sofort.
- Zeitstempel und `retain` (6 Bits) laufen über: `wrapping_add`, `& 0x3F`. `dirty` mit `wrapping_sub` und `wrapping_add`.
- Grenze in `allocate`: `data_start + clusters * sectors_per_cluster` (überlaufend), nur wenn `clusters != 0`; Verstoss über `ensure`. `sector` liefert dann `Err(Wait::Busy)` wie C.
- `AFATFS_MIN_MULTIPLE_BLOCK_WRITE_COUNT` ist 4. Das Ergebnis von `begin_write` wird wie in C nicht beachtet.
- `flush` stösst höchstens einen Sektor an und meldet dann `false`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge.
- 30000 zufällige Schritte je auf `F32` und `F16`, `max_delay` 3: `sector` mit einem von 40 Sektoren (`F32.data_start() + 200 + n`) und zufälligen `want` 0 bis 31 (Bit `LOCK` und `RETAIN` selten, danach beide Seiten mit `p.c.release(i)` und in Rust `locked = false; retain = 0` lösen), `erase` 0, 3, 4, 200, 70000; `poll_card`; `flush`; Bytes im gelieferten Platz ändern (`p.c.data(i)` und `p.r.data[i]`), aber nur nach `want::WRITE`. Nach jedem Schritt `check` und gleicher Rückgabewert, auch `synced` und `free_buffer_space`
- Dasselbe mit `failures` 100: Lese- und Schreibfehler
- Am Ende schreiben, bis beide `synced` sind, dann `check_disks`
- Sektor hinter dem Ende der Karte: `Err(Wait::Busy)`, `state == State::Fatal`, `error == Error::Generic` auf beiden Seiten; Sektor 0 mit `want::WRITE`: `Err(Wait::Failed)`

## Nicht im Umfang
- FAT lesen und schreiben (T-1644)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
