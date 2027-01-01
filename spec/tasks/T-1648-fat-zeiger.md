+++
id = "T-1648"
title = "Dateisystem: Springen, Lesen, Schreiben"
status = "done"
layer = "core"
depends = ["T-1646"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/cursor.rs", "crates/bf-fat/tests/cursor.rs"]
context = [
  "crates/bf-fat/src/lib.rs:34-60",
  "crates/bf-fat/src/lib.rs:254-282",
  "crates/bf-fat/src/lib.rs:219-243",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1842-1953",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1967-2178",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3081-3097",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3111-3164",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3178-3233",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3239-3242",
  "crates/bf-fat/tests/common/mod.rs:28-133",
]

[[test]]
id = "T-1648-1"
level = "host"
command = 'cargo test -p bf-fat --test cursor'
measure = 'Daten, Zustand und Karte gegen das C-Original über 30000 Lese-, Schreib- und Sprungbefehle'
expect = 'gleich, F-114 behoben'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Springen, Lesen, Schreiben

## Ziel
Der Zeiger einer Datei: springen, lesen, schreiben, ohne je zu warten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: afatfsSeek_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whence { Set, Current, End }
impl<C: Card> Fs<C> {
    /// Platz im Zwischenspeicher. C: afatfs_fileRetainCursorSectorForRead
    pub fn retain_for_read(&mut self, file: usize) -> Option<usize>;
    /// C: afatfs_fileLockCursorSectorForWrite
    pub fn lock_for_write(&mut self, file: usize) -> Option<usize>;
    /// C: afatfs_fseekAtomic
    pub fn seek_atomic(&mut self, file: usize, offset: i32) -> bool;
    /// Setzt `Op::Seek` fort. C: afatfs_fseekInternalContinue
    pub fn seek_continue(&mut self, file: usize) -> bool;
    /// Vorwärts; `opening`: danach gilt die Datei als geöffnet. C: afatfs_fseekInternal
    pub fn seek_forward(&mut self, file: usize, offset: u32, opening: bool) -> Step;
    /// C: afatfs_fseek
    pub fn seek(&mut self, file: usize, offset: i32, whence: Whence) -> Step;
    /// `None`: beschäftigt. C: afatfs_ftell
    pub fn tell(&self, file: usize) -> Option<u32>;
    /// C: afatfs_feof
    pub fn eof(&self, file: usize) -> bool;
    /// Angenommene Bytes. C: afatfs_fwrite, afatfs_fread, afatfs_fputc
    pub fn write(&mut self, file: usize, data: &[u8]) -> usize;
    pub fn read(&mut self, file: usize, data: &mut [u8]) -> usize;
    pub fn put(&mut self, file: usize, byte: u8);
}
```

## Vorgaben
- Vorhanden (T-1642 bis T-1646): `sector`, `append`, `at_end`, `cursor_sector`, `next_of`, `unlock`, `update_size`.
- Statt des Rückrufs: War `opening` gesetzt, wird am Ende `opened = Opened::Yes`.
- `C-FIX(F-114)`: `Whence::Current` mit Abstand ab 0 springt um `min(cursor + offset, size) - cursor`.
- `seek_forward` ruft `seek_atomic` mit `offset as i32` auf; Abstände ab 2 GB werden so negativ und laufen über `Op::Seek`, wie in C.
- In `write` und `read` bricht nur `Err(Wait::Busy)` die Schleife ab, `Failed` nicht. Die Zahl der Bytes zählt vor dem Sprung.
- `seek_atomic` hebt Sperren auf, bevor es den Cluster wechselt, auch wenn es danach `false` liefert.
- `put` schreibt direkt in den gesperrten Platz, ausser beim letzten Byte des Sektors.
- `u32` und `i32` überlaufend rechnen (`wrapping_…`, `as`). no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. Dateien legt der Test mit C an: `let f = p.c.open("a.bin", "w+")`, `p.c.poll()` bis `p.c.opened(f) == 1` und die Datei nicht beschäftigt ist, dann `p.take_over()`. Danach auf beiden Seiten gleich weiter; in Rust setzt der Test `Op::Seek` mit `seek_continue` und die Anhängearten mit `append_continue` fort, in C mit `proceed(f)`. Vor jedem Schritt beide `poll_card` und `flush`.
- `F32`, `F16`, `F32_BIG` je mit Modus `w+` und `as`: 30000 zufällige Befehle: `write` 0 bis 1500 Bytes, `put`, bei `w+` auch `read` und `seek` mit allen drei Arten und Abständen von -3000 bis 3000 sowie an Anfang und Ende; Rückgabe, gelesene Bytes, `tell`, `eof` und `check` nach jedem Schritt
- `max_delay` 3 und in einem zweiten Lauf `failures` 30
- Der Test führt den erwarteten Inhalt selbst mit; am Ende lesen und vergleichen
- `write` auf eine Datei mit Modus `r` und `read` auf `as` liefern 0

## Nicht im Umfang
- Öffnen und Schliessen in Rust (T-1652)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
