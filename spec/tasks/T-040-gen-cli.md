+++
id = "T-040"
title = "CLI-Parametertabelle aus Verträgen erzeugen"
status = "done"
layer = "infra"
depends = ["T-030"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["xtask/src/gen_cli.rs", "crates/bf-config/src/gen_cli.rs", "crates/bf-config/tests/cli_table.rs"]
context = [
  "spec/contracts/cli/0001-failsafeConfig.toml",
  "spec/contracts/cli/0010-gyroConfig.toml",
  "spec/contracts/cli/lookup.toml:1-12",
]

[[test]]
id = "T-040-T1"
level = "host"
command = 'cargo xtask gen-cli --check && cargo test -p bf-config --test cli_table'
measure = 'Einträge gegen contracts/cli'
expect = '699 Werte in Reihenfolge des Felds index, 70 Tabellen, jeder Eintrag liegt vollständig innerhalb seiner Gruppe'
verifies = ["REQ-CLI-001"]
+++

# CLI-Parametertabelle aus Verträgen erzeugen

## Ziel
Alle Parameter der CLI stehen mit Name, Typ, Grenzen und Speicherort in einer Tabelle.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub enum VarType { U8, I8, U16, I16, U32, I32 }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Section { Master, Profile, RateProfile, BatteryProfile, Hardware }
pub enum Mode {
    Direct { min: i64, max: i64 },
    Lookup { table: u8 },
    Array { len: u8 },
    Bitset { bit: u8 },
    String { min: u8, max: u8, flags: u8 },
    Identifier { kind: u8 },
}
pub struct CliValue { pub name: &'static str, pub ty: VarType, pub section: Section, pub mode: Mode,
                      pub pg: u8 /* Index in PG_META */, pub offset: u16 }
pub static CLI_VALUES: [CliValue; 699] = [/* … */];
pub static LOOKUP: [&[&str]; 70] = [/* leerer Text = in C NULL, also ungültig */];
```

## Vorgaben
- Sortierung nach `index`, das ist die Ausgabereihenfolge von `get` und `dump`.
- Unbekannte Schlüssel oder Typen im Vertrag: Abbruch mit Dateiname und Parametername. Schlüssel je `mode`: direct `min`, `max`; lookup `table`; array `length`; bitset `bit`; string `min_len`, `max_len`, `flags`; identifier `identifier_kind` (Text, in Reihenfolge des ersten Auftretens nummerieren).
- Der Test liest die TOML-Dateien selbst.
- Bei Profil-Parametern gilt `offset` innerhalb eines Elements der Gruppe.

## Nicht im Umfang
- Ausgabe und Setzen von Werten

## Fertig wenn
- Test bestanden
