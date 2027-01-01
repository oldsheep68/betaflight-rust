+++
id = "T-1510"
title = "ESC-Durchleitung: BLHeli-Bootloader"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-4WAY-001"]
targets = []
paths = ["crates/bf-io/src/esc4way/blheli.rs", "crates/bf-io/tests/esc4way_blheli.rs"]
context = [
  "ref/betaflight/src/main/io/serial_4way_avrootloader.c:47-344",
  "ref/betaflight/src/main/io/serial_4way_avrootloader.h:29-33",
  "crates/bf-hal-api/src/esc.rs",
  "crates/bf-io/src/esc4way/mod.rs",
  "spec/c-findings.md:683-687",
  "crates/bf-oracle-fc/src/esc4way.rs:19-33",
  "crates/bf-oracle-fc/src/esc4way.rs:36-43",
  "crates/bf-oracle-fc/src/esc4way.rs:47-59",
  "crates/bf-oracle-fc/src/esc4way.rs:553-556",
  "crates/bf-oracle-fc/src/esc4way.rs:559-570",
  "crates/bf-oracle-fc/src/esc4way.rs:635-658",
  "crates/bf-oracle-fc/src/esc4way.rs:670-675",
  "crates/bf-oracle-fc/src/esc4way.rs:738-748",
]

[[test]]
id = "T-1510-1"
level = "host"
command = 'cargo test -p bf-io --test esc4way_blheli'
measure = 'Flanken mit Zeit, Ergebnis, Puffer und Speicher des Reglers gegen serial_4way_avrootloader.c'
expect = 'gleich'
verifies = ["REQ-4WAY-001"]
+++

# ESC-Durchleitung: BLHeli-Bootloader

## Ziel
Bootloader von BLHeli_S, BLHeli_32, AM32 und Atmel-Reglern über die Motorleitung ansprechen: Bits von 52 µs, verbinden, lesen, löschen, schreiben, vergleichen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Status des Bootloaders. C: brSUCCESS und folgende
pub mod status { pub const SUCCESS: u8 = 0x30; pub const ERROR_VERIFY: u8 = 0xC0; pub const ERROR_COMMAND: u8 = 0xC1; pub const ERROR_CRC: u8 = 0xC2; pub const NONE: u8 = 0xFF; }
/// C: BL_ConnectEx. `with_simonk`: Vorspann mit 12 statt 8 Nullbytes (21 statt 17 Bytes). Setzt `link.info[0..3]`.
pub fn connect(link: &mut Link, with_simonk: bool) -> bool;
pub fn keep_alive(link: &mut Link) -> bool;                                                  // BL_SendCMDKeepAlive
pub fn restart(link: &mut Link);                                                             // BL_SendCMDRunRestartBootloader
/// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
pub fn read_flash(link: &mut Link, mode: u8, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool;
pub fn read_eeprom(link: &mut Link, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool;
pub fn page_erase(link: &mut Link, addr: [u8; 2]) -> bool;
pub fn write_flash(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool;
pub fn write_eeprom(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool;
pub fn verify_flash(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> u8;         // Status, 0 wenn Adresse oder Puffer misslingt
```

## Vorgaben
- Die Uhr der Simulation läuft bei jeder Abfrage 1 µs weiter. Darum jede Abfrage von `micros()` und `millis()` genau an der Stelle und so oft wie in C, sonst verschieben sich die Flanken.
- `// C-FIX(F-093)`: `micros() < btime` wird zu `(btime.wrapping_sub(now) as i32) > 0`, `millis() >= wait_time` zu `(now.wrapping_sub(wait_time) as i32) >= 0`. Alle Additionen `wrapping_add`.
- Bis zur ersten Störung gelesene Bytes bleiben im Puffer, auch wenn das Ergebnis `false` ist.
- `restart` setzt `info[0]` auf 1, bevor es sendet; der Block trägt also immer eine Prüfsumme.
- `connect` prüft nur die Buchstaben `471`; das vierte Zeichen kommt nach `info[2]`.

## Tests
C-Seite: `CEsc::new(Bench::new(start, vec![SimEsc…], &[]), with_simonk)` und `call(EscCall::…)`. Rust-Seite: `Link { line: &mut bench.line, esc, info }`. Nach jedem Aufruf gleiches Ergebnis, `info` und Puffer, am Ende `bench.assert_same(&c.bench)`. Beispiele: `crates/bf-oracle-fc/tests/esc4way.rs`.
- Jeder Vorgang bei Kennung 0xE8B2 (Silabs), 0x930A (Atmel), 0x1F06 (ARM) und ohne Regler, `with_simonk` ja und nein
- Längen 1, 2, 128, 255, 0 (256 Bytes); Adressen 0, 0x1000, 0xFFFF (Adresse wird nicht gesendet, es geht hinter dem letzten Block weiter)
- Vergleichen mit gleichem und mit einem geänderten Byte
- Jede Störung (`Fault`) bei jeder Anfrage eines Vorgangs, `Late` mit 1900, 2100, 10 000 und 100 000 µs, `Cut` nach 0 bis 9 Bytes, `Status` 0xC0, 0xC1, 0xC2
- `connect` ein zweites Mal mit bereits gesetztem `info`
- 200 zufällige Abläufe aus je 10 Vorgängen mit zufälligen Störungen
- Nur Rust: Startzeiten kurz vor dem Überlauf von `micros` (2^32 µs) und `millis` (2^32 ms): Verbinden und Lesen gelingen, die Abstände der Flanken sind dieselben wie bei Startzeit 1 s

## Nicht im Umfang
- Protokoll zum Rechner (T-1514), SimonK (T-1512), Zuordnung der Motorpins

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
