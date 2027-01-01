+++
id = "T-512"
title = "Boardtabelle für die Firmware erzeugen"
status = "done"
layer = "infra"
depends = ["T-505", "T-510"]
requirements = ["REQ-CFG-005"]
targets = []
paths = ["xtask/src/gen_board.rs", "xtask/src/main.rs", "crates/bf-config/src/boards", "crates/bf-config/src/lib.rs", "crates/bf-config/tests/board_golden.rs"]
context = [
  "xtask/src/main.rs",
  "crates/bf-config/src/lib.rs",
  "crates/bf-config/src/gen_pg.rs:1-20",
]

[[test]]
id = "T-512-T1"
level = "host"
command = 'cargo xtask gen-board JHEF405PRO --check && cargo test -p bf-config --test board_golden'
measure = 'Standardwerte gegen das vom C-Original geschriebene Abbild, alle Gruppen und Bytes'
expect = '0 Abweichungen ausser den sieben genannten Laufzeitwerten'
verifies = ["REQ-CFG-005"]

[[test]]
id = "T-512-T2"
level = "host"
command = 'cargo test -p xtask gen_board'
measure = 'Unterschiede finden, Text erzeugen, Fehlerfälle'
expect = 'alle bestanden'
+++

# Boardtabelle für die Firmware erzeugen

## Ziel
Für ein Board liegt eine kleine Rust-Tabelle mit den Abweichungen von der Grundtabelle vor. Beim JHEF405PRO stimmt das Ergebnis mit dem überein, was das C-Original nach vollständigem Löschen selbst schreibt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
`cargo xtask gen-board <BOARD> [--check]` schreibt `crates/bf-config/src/boards/<board in Kleinbuchstaben>.rs` und trägt es in `boards/mod.rs` ein.
```rust
// boards/jhef405pro.rs, erzeugt
pub static JHEF405PRO: BoardDefaults = BoardDefaults { name: "JHEF405PRO", patches: &[ Patch { pgn: 5, offset: 5, bytes: &[…] }, … ] };
```

## Vorgaben
- Rechnung: `board_groups` und `base_groups` aus T-510 vergleichen. Je zusammenhängendem Bereich abweichender Bytes ein `Patch`, nach PGN und Offset sortiert.
- `config.h` suchen: `ref/betaflight/src/config/configs/*/<BOARD>/config.h`, genau ein Treffer, sonst Fehler. `FC_TARGET_MCU` muss `STM32F405` sein, sonst Fehler „nur STM32F405 unterstützt“.
- `boards/mod.rs` neu erzeugen: für jede vorhandene Board-Datei `pub mod <name>;`, alphabetisch. `pub mod boards;` in `lib.rs`. Text durch `rustfmt` leiten wie `gen-defaults`.
- Den Befehl für JHEF405PRO ausführen und das Ergebnis mit abgeben. `#[allow(dead_code)]` aus T-508/T-510 entfernen.
- `tests/board_golden.rs` liest `spec/contracts/golden/jhef405pro-config.bin` mit `include_bytes!`. Aufbau: 2 Byte Kopf, dann Datensätze `u16` Gesamtlänge des Datensatzes (einschliesslich 6 Byte Kopf), `u16` PGN, `u8` Version, `u8` Merker, Daten; Länge 0 beendet. Es sind 91 Datensätze. Für jede enthaltene Gruppe `Config::with_board(&JHEF405PRO)` vergleichen.
- Erlaubte Abweichungen, **genau diese sieben Bytes**, weil das C-Original sie erst zur Laufzeit ändert (PGN[Offset] Standard → Abbild): 10[31] 0→1; 18[14] 0→1; 18[17] 0→3; 18[18] 0→177; 19[1] 0→4; 19[2] 64→69; 510[3] 1→0. Der Test prüft auch, dass diese sieben wirklich so abweichen.
- Laufzeitwerte nicht in die Tabelle übernehmen.

## Nicht im Umfang
- Boarddaten der Firmware wie USB-Name und erlaubte Pins

## Fertig wenn
- Alle Tests bestanden
