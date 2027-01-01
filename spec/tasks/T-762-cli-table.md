+++
id = "T-762"
title = "CLI: alle Befehle in der Firmware, batch und defaults"
status = "done"
layer = "app"
depends = ["T-760"]
requirements = ["REQ-CLI-010", "REQ-SET-001"]
targets = []
paths = ["crates/bf-core/src/commands.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/src/port.rs", "crates/bf-core/src/app.rs", "crates/bf-core/tests/commands.rs"]
context = [
  "crates/bf-cli/src/section.rs:20-60",
  "crates/bf-core/src/port.rs:395-631",
  "crates/bf-core/src/app.rs:120-184",
  "crates/bf-config/src/setup.rs:1-40~",
  "crates/bf-config/src/simplified.rs:1-20~",
  "crates/bf-cli/src/sections.rs:1-20~",
  "crates/bf-cli/src/resource.rs:1-20~",
  "crates/bf-cli/src/beeper.rs:1-20~",
  "ref/betaflight/src/main/cli/cli.c:5118-5165",
  "ref/betaflight/src/main/cli/cli.c:5180-5284",
]

[[test]]
id = "T-762-1"
level = "host"
command = 'cargo test -p bf-core --test commands'
measure = 'jeder Befehl erreichbar, batch mit und ohne Fehler, defaults mit und ohne nosave, save gesperrt nach Fehler'
expect = 'Texte wie im C-Quelltext'
verifies = ["REQ-CLI-010", "REQ-SET-001"]

[[test]]
id = "T-762-2"
level = "host"
command = 'cargo test -p bf-core'
measure = 'alle Tests von bf-core'
expect = 'bestanden'
verifies = ["REQ-CLI-010"]
+++

# CLI: alle Befehle in der Firmware, batch und defaults

## Ziel
Die App und das Terminal erreichen alle neuen Befehle. Einspielen einer Sicherung läuft wie beim Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// commands.rs: hierhin wandern `CliCtx`, die `run_…`-Funktionen und `command_table` aus port.rs
#[derive(Default)] pub struct Batch { pub active: bool, pub error: bool }
```

## Vorgaben
- Neue Befehle: adjrange, aux, batch, beacon, beeper, board_name, color, defaults, dma, feature, led, manufacturer_id, map, mcu_id, mixer, mmix, mode_color, resource, rxfail, rxrange, servo, signature, smix, timer, vtx, vtxtable. Tabelle alphabetisch; Beschreibungen und Argumenttexte aus `cmdTable` in C (über `fc.cli("help")` sichtbar).
- `batch`: Meldungen wie C. `error` wird gesetzt, sobald während eines aktiven `batch` eine Fehlermeldung (`###ERROR`) ausgegeben wurde: Die Ausgabe dazu über eine kleine Hülle um `Out` beobachten, die den Text `###ERROR` erkennt.
- `save` nach einem Fehler im aktiven `batch` speichert nicht und meldet wie `tryPrepareSave`; `batch end` setzt zurück.
- `defaults`: Argumente `nosave` und `group_id <n>`; ruft `setup::reset(Cli)`, danach `simplified::apply_all`. Ohne `nosave`: speichern (ungeändert, `prepare_save_unmodified`) und Neustart. Mit `group_id`: nur diese Gruppe; Grund bleibt stehen.
- `defaults` darf den laufenden `batch` nicht beenden, nur dessen Fehler löschen.
- Boarddaten für `Board` aus `app.board`.
- `app.board.board_name` und Hersteller kommen aus dem Boardpaket, nicht aus der Konfiguration.
- `port.rs` wird dadurch kürzer; am MSP-Teil nichts ändern.

## Nicht im Umfang
- Befehle für Hardware (motor, dshotprog, status, tasks, flash)

## Fertig wenn
- Alle Tests bestanden
