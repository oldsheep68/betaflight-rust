+++
id = "T-500"
title = "Generator für die neutralen Standardwerte"
status = "done"
layer = "infra"
depends = ["T-140"]
requirements = ["REQ-CFG-005"]
targets = []
paths = ["xtask/src/gen_defaults.rs", "xtask/src/main.rs", "crates/bf-config/src/gen_defaults.rs", "crates/bf-config/src/lib.rs", "crates/bf-config/tests/defaults_table.rs"]
context = [
  "xtask/src/main.rs",
  "xtask/src/gen_pg.rs:1-40",
  "xtask/src/gen_pg.rs:134-160",
  "xtask/src/gen_pg.rs:498-527",
  "spec/contracts/defaults/base.toml:1-25",
  "spec/contracts/pg/index.toml:1-12",
  "spec/contracts/pg/0010-gyroConfig.toml:1-12",
  "crates/bf-config/src/lib.rs",
  "crates/bf-config/src/gen_pg.rs:1-20",
]

[[test]]
id = "T-500-T1"
level = "host"
command = 'cargo xtask gen-defaults --check && cargo test -p bf-config --test defaults_table'
measure = '49 Einträge, Reihenfolge, Länge, Inhalt einzelner Gruppen'
expect = 'alle bestanden'
verifies = ["REQ-CFG-005"]

[[test]]
id = "T-500-T2"
level = "host"
command = 'cargo test -p xtask gen_defaults'
measure = 'Fehlerfälle: unbekannte PGN, doppelte PGN, falsche Länge, ungültiges Hex, Gruppe ohne Reset-Funktion, fehlende Gruppe'
expect = 'je ein Test, alle bestanden'
+++

# Generator für die neutralen Standardwerte

## Ziel
49 der 98 Parametergruppen bekommen ihre Standardwerte im C-Original durch Code statt durch eine Vorlage. Ihre neutralen Werte (ohne Boardbezug) stehen in `spec/contracts/defaults/base.toml` und sollen als Rust-Tabelle vorliegen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// crates/bf-config/src/gen_defaults.rs, erzeugt von `cargo xtask gen-defaults`, nie von Hand ändern
/// (PGN, Inhalt), aufsteigend nach PGN
pub static BASE_DEFAULTS: &[(u16, &[u8])] = &[ … ];
```
`cargo xtask gen-defaults` schreibt die Datei, `--check` vergleicht nur und endet bei Abweichung mit Exitcode 1.

## Vorgaben
- Ablauf, Argumentprüfung, Fehlerausgabe und `--check` wie in `gen_pg.rs`. Hilfsfunktionen aus `gen_pg.rs` dürfen als `pub(crate)` sichtbar gemacht werden; dann gehört nur diese Sichtbarkeit zur Änderung. `gen_pg.rs` steht nicht in `paths`: lieber `find_root` und `parse_toml` kurz nachbilden.
- Eine reine Funktion `fn render(base: &toml::Value, index: &toml::Value) -> Result<String, String>` erzeugt den Text; `run` liest und schreibt nur. Die Fehlertests rufen `render` auf.
- Prüfungen in `render`: jede PGN steht in `index.toml` mit `reset = "function"`; Länge = `length * element_size`; keine PGN doppelt; alle Gruppen mit `reset = "function"` sind vorhanden (49).
- Das Ergebnis muss durch `cargo fmt` unverändert bleiben. Darum den erzeugten Text vor dem Schreiben und Vergleichen durch `rustfmt --edition 2021` leiten (Standardeingabe), wie `format_with_rustfmt` in `gen_pg.rs`.
- `pub mod gen_defaults;` in `lib.rs` eintragen.
- `tests/defaults_table.rs`: 49 Einträge; aufsteigend und eindeutig; jede PGN über `pg::find` vorhanden, `ResetKind::Function`, Länge `count * elem_size`; Gruppe 10 (gyroConfig) an Offset 4 `fa 00`, an Offset 22 `9e 07`; Gruppe 13 = `64 00 52 00`; Gesamtzahl der Bytes gleich der Summe aus `PG_META` für alle Function-Gruppen.

## Nicht im Umfang
- Boardwerte (T-508 bis T-512)
- Verwendung in `Config` (T-505)

## Fertig wenn
- Alle Tests bestanden
