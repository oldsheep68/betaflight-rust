+++
id = "T-1512"
title = "ESC-Durchleitung: SimonK-Bootloader"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-4WAY-001"]
targets = []
paths = ["crates/bf-io/src/esc4way/simonk.rs", "crates/bf-io/tests/esc4way_simonk.rs"]
context = [
  "ref/betaflight/src/main/io/serial_4way_stk500v2.c:37-423",
  "crates/bf-hal-api/src/esc.rs",
  "crates/bf-io/src/esc4way/mod.rs",
  "spec/c-findings.md:676-687",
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
id = "T-1512-1"
level = "host"
command = 'cargo test -p bf-io --test esc4way_simonk'
measure = 'Flanken mit Zeit, Ergebnis, Puffer und Speicher des Reglers gegen serial_4way_stk500v2.c'
expect = 'gleich'
verifies = ["REQ-4WAY-001"]
+++

# ESC-Durchleitung: SimonK-Bootloader

## Ziel
Bootloader von SimonK-Reglern (STK500v2 über eine Leitung) ansprechen: anmelden, Kennung lesen, Speicher löschen, lesen und schreiben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Zustand über mehrere Pakete. C: SeqNumber, StkCmd, LastBitTime, HiLoTsh, ckSumIn, ckSumOut
#[derive(Default)] pub struct Simonk { … }
impl Simonk {
    pub fn sign_on(&mut self, link: &mut Link) -> bool;                                      // Stk_SignOn
    pub fn connect(&mut self, link: &mut Link) -> bool;                                      // Stk_ConnectEx, setzt link.info[0..2]
    pub fn chip_erase(&mut self, link: &mut Link) -> bool;
    /// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
    pub fn read_flash(&mut self, link: &mut Link, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool;
    pub fn read_eeprom(&mut self, link: &mut Link, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool;
    pub fn write_flash(&mut self, link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool;
    pub fn write_eeprom(&mut self, link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool;
}
```

## Vorgaben
- Die Uhr der Simulation läuft bei jeder Abfrage 1 µs weiter. Darum jede Abfrage von `micros()` und `millis()` genau an der Stelle und so oft wie in C, sonst verschieben sich die Flanken.
- `// C-FIX(F-093)`: `micros() > timeout_timer` wird zu `(now.wrapping_sub(timeout_timer) as i32) > 0`. Alle Additionen `wrapping_add`.
- `// C-FIX(F-092)`: Der Empfang bekommt den Zielpuffer als `&mut [u8]`. Bytes hinter dessen Ende werden gelesen und zählen für die Prüfsumme, sonst fallen sie weg. Das Ergebnis bleibt `true`, wenn die Prüfsumme stimmt.
- `StkInBuf` (16 Bytes) ist ein Feld und behält alte Werte (`// C-COMPAT`): Eine kurze Antwort auf die Kennungsabfrage wertet Reste der vorigen aus.
- Die Längenbytes und die Prüfsumme liest C ohne Prüfung auf Zeitüberschreitung; das Byte enthält dann die bis dahin gelesenen Bits. So übernehmen. Bei Länge 1 kommen keine Daten.
- `ReadBit` liefert drei Werte: `Option<bool>` verwenden.

## Tests
C-Seite: `CEsc::new(Bench::new(start, vec![SimEsc…], &[]), true)` und `call(EscCall::Stk…)`. Rust-Seite: `Link { line: &mut bench.line, esc, info }` mit einem `Simonk` für den ganzen Ablauf. Nach jedem Aufruf gleiches Ergebnis, `info` und Puffer, am Ende `bench.assert_same(&c.bench)`. Beispiele: `crates/bf-oracle-fc/tests/esc4way.rs`.
- Jeder Vorgang mit Kennung 0x930A und 0x940B, ohne Regler und an einem BLHeli-Regler (antwortet nicht)
- Längen 1, 2, 128, 255, 0 (256 Bytes); Adressen 0, 0x1000, 0xFFFF (Adresse wird nicht gesendet, es geht hinter dem letzten Block weiter)
- Jede Störung (`Fault`) bei jeder Anfrage eines Vorgangs: `Late` mit 100, 400, 600, 30 000 und 40 000 µs, `Cut` nach 0 bis 12 Bytes, `Status` 1 und 0xC0, `BadChecksum`
- `Extra(1)` beim Lesen von bis zu 255 Bytes gegen C. Nur Rust: `Extra(1)` und `Extra(200)` beim Lesen von 256 Bytes und `Extra(20)` bei der Anmeldung: Ergebnis `true`, die ersten 256 Bytes richtig
- 100 zufällige Abläufe aus je 6 Vorgängen mit zufälligen Störungen ausser `Extra`
- Mehr als 256 Pakete hintereinander (die Paketnummer läuft über)
- Nur Rust: Startzeiten kurz vor dem Überlauf von `micros` (2^32 µs): Verbinden und Lesen gelingen, die Abstände der Flanken sind dieselben wie bei Startzeit 1 s

## Nicht im Umfang
- Protokoll zum Rechner (T-1514), BLHeli (T-1510)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
