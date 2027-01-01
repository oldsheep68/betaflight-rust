+++
id = "T-515"
title = "CLI: Standardwerte aus der Konfiguration"
status = "done"
layer = "app"
depends = ["T-505"]
requirements = ["REQ-CLI-001", "REQ-CFG-005"]
targets = []
paths = ["crates/bf-cli/src/value.rs", "crates/bf-cli/src/dump.rs", "crates/bf-cli/tests/board_defaults.rs"]
context = [
  "crates/bf-cli/src/value.rs:215-290",
  "crates/bf-cli/src/value.rs:366-385",
  "crates/bf-cli/src/dump.rs:255-320",
  "crates/bf-cli/tests/dump.rs:1-60",
]

[[test]]
id = "T-515-T1"
level = "host"
command = 'cargo test -p bf-cli'
measure = 'Fälle unter Vorgaben, vorhandene Tests unverändert'
expect = 'alle bestanden'
verifies = ["REQ-CFG-005"]

[[test]]
id = "T-515-T2"
level = "host"
command = 'sh hil/sitl_compare.sh cli'
measure = 'Rust-SITL gegen Aufzeichnung des C-SITL'
expect = 'abweichend 0'
verifies = ["REQ-CLI-001"]
+++

# CLI: Standardwerte aus der Konfiguration

## Ziel
`get`, `diff` und `dump` kennen die Standardwerte aller Gruppen, sobald die Konfiguration ein Board hat.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
`default_group_buffer(idx)` wird zu `default_group_buffer(cfg: &Config, idx: usize) -> Option<[u8; 1024]>` und ruft `Config::default_bytes` auf.

## Vorgaben
- Beide Aufrufstellen (`cmd_get` in `value.rs`, Schleife in `dump.rs`) anpassen; sonst nichts ändern. Die Auswertung von `ResetKind` in `value.rs` entfällt.
- Mit `Config::new()` bleibt jede Ausgabe wie bisher.
- Neue Tests mit einem kleinen eigenen `static BoardDefaults` in der Testdatei:
  1. Wert einer Function-Gruppe unverändert: `get gyro_lpf1_static_hz` ohne Zeile `Default value:`
  2. nach `set gyro_lpf1_static_hz = 100`: `get` zeigt `Default value: 250`
  3. `diff` zeigt danach genau diese eine `set`-Zeile
  4. nach `set` auf 250 ist `diff` ohne `set`-Zeile
  5. ein durch das Board geänderter Wert gilt als Standard und fehlt in `diff`
  6. `dump` zeigt mit Board mehr `set`-Zeilen als mit `Config::new()`

## Nicht im Umfang
- Ausgabe von Gruppen ohne `set`-Zeilen (resource, timer, dma)

## Fertig wenn
- Alle Tests bestanden
