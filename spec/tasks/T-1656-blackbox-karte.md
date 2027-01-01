+++
id = "T-1656"
title = "Flugschreiber auf Speicherkarte"
status = "done"
layer = "core"
depends = ["T-1654"]
requirements = ["REQ-SD-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/sdcard.rs", "crates/bf-io/tests/blackbox_sdcard.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox_io.c:77-94",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:250-296",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:378-392",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:475-591",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:628-642",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:676-700",
  "crates/bf-io/src/blackbox/mod.rs:124-153",
  "crates/bf-io/src/blackbox/encoding.rs:9-11",
  "crates/bf-fat/src/lib.rs:254-282",
  "crates/bf-oracle-fc/src/fat.rs:466-477",
]

[[test]]
id = "T-1656-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_sdcard'
measure = 'Rückgabewerte, Befehle an die Karte und Dateien gegen das C-Original über drei Aufzeichnungen'
expect = 'gleich'
verifies = ["REQ-SD-002"]
+++

# Flugschreiber auf Speicherkarte

## Ziel
Aufzeichnungen als `LOGS/LOG00001.BFL` und so weiter auf die Speicherkarte schreiben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Datei `crates/bf-io/src/blackbox/sdcard.rs`, in `blackbox/mod.rs` steht `pub mod sdcard;` schon.
```rust
/// Was zwischen den Aufrufen bleibt. C: blackboxSDCard
#[derive(Clone, Copy, Debug, Default)]
pub struct SdLogState { … }
impl SdLogState {
    /// Nummer der letzten Logdatei. C: blackboxGetLogNumber
    pub fn log_number(&self) -> i32;
    /// Nummer der laufenden Aufzeichnung. C: blackboxGetLogFileNo, dort nur 8 Bits
    pub fn current_log(&self) -> Option<i32>;
}
/// Zweig BLACKBOX_DEVICE_SDCARD in blackbox_io.c
pub struct SdLog<'a, C: Card> { fs: &'a mut Fs<C>, state: &'a mut SdLogState }
impl<'a, C: Card> SdLog<'a, C> {
    pub fn new(fs: &'a mut Fs<C>, state: &'a mut SdLogState) -> Self;
    /// C: isBlackboxDeviceWorking
    pub fn is_working(&self) -> bool;
}
impl<C: Card> Sink for SdLog<'_, C> { … }
impl<C: Card> Device for SdLog<'_, C> { … }
```

## Vorgaben
- `use bf_fat::{Fs, Card, State, Opened, EntryPos, format, …}`. `Fs` kann: `mkdir(name) -> Option<usize>`, `open(name, mode) -> Option<usize>`, `files[n].opened`, `find_first(n, &mut pos)`, `find_next(n, &mut pos) -> Step<Option<(usize, usize)>>` (Eintrag in `fs.data[platz][anfang..anfang + 32]`), `find_last(n)`, `chdir(Some(n)) -> bool`, `close(n) -> bool`, `unlink(n) -> bool`, `put(n, byte)`, `write(n, &[u8])`, `flush() -> bool`, `synced() -> bool`, `free_buffer_space() -> u32`, `state`, `full`, `card.is_working()`.
- Statt der Rückrufe: Im Zustand Waiting `files[n].opened` prüfen (bei `Yes` und bei `No` das tun, was der Rückruf tut) und sofort mit dem neuen Zustand weitermachen. C bekommt den Rückruf während `afatfs_poll` und macht im nächsten `blackboxDeviceBeginLog` weiter, das ist derselbe Zeitpunkt. Ausnahme: C beginnt mit `findFirst` schon im Rückruf; das ändert keine Befehle an die Karte.
- Kein freier Griff (`None`): wie ein Rückruf ohne Datei, also neuer Versuch beim nächsten Aufruf.
- `atoi` auf fünf Zeichen: führende Leerzeichen überspringen, ein Vorzeichen, dann Ziffern bis zum ersten anderen Zeichen; ohne Ziffer 0.
- Dateiname mit fünf Ziffern in einem Feld auf dem Stack bauen (`core::str::from_utf8`), Nummer = letzte + 1.
- `end_log`: ohne offene Datei `true`, wie C mit `NULL`; Zustand danach wieder ReadyToCreate.
- `C-FIX(F-115)`: `current_log` als `i32`.
- `flush` tut nichts, `flush_force` ruft `fs.flush()`, `flush_complete` wie `blackboxDeviceFlushForceComplete`, `close` tut nichts, `header_bytes_per_iteration` ist `Budget::PER_ITERATION as u8`, `free_space` = `free_buffer_space()`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben in die Testdatei:
```rust
#[path = "../../bf-fat/tests/common/mod.rs"]
mod common;
use common::*;
```
`Pair::new(F32, &disk)`; C mit `p.c.log_open()`, `log_begin()`, `log_put(byte)`, `log_end(retain)`, `log_flush()`, `log_flush_complete()`, `log_full()`, `log_working()`, `log_number()` und `p.c.poll()`, Rust mit `SdLog::new(&mut p.r, &mut state)` und `p.r.poll()`.
- Auf `F32` und `F16`, `max_delay` 0 und 3: drei Aufzeichnungen zu 200 kB (je Takt 0 bis 60 Bytes, dann `poll`), Ende mit `retain == true`; Rückgabewerte jedes Aufrufs gleich, `p.check` nach jedem Takt, am Ende `check_disks`
- Aufzeichnung ohne Daten, Ende mit `retain == false`: Datei weg, übrige Dateien unversehrt (F-111), nächste Nummer ist trotzdem um eins höher
- Karte mit vorhandenen `LOG00007.BFL`, `LOG00300.BFL`, `LOGABCDE.BFL`, `LOG 12  .BFL`, `ANDERE.TXT` im Ordner (mit C anlegen, Karte weiterbenutzen): erste neue Nummer 301, `current_log() == Some(301)`
- Volle Karte: `is_full` auf beiden Seiten gleichzeitig, danach `open` `false`
- Fehlerhafte Karte (`state` Fatal): `open` `false`, `is_working` `false`

## Nicht im Umfang
- Auswahl des Geräts und Aufruf von `poll` in der Firmware

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
