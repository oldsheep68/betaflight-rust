+++
id = "T-030"
title = "Parametergruppen aus Verträgen erzeugen"
status = "done"
layer = "infra"
depends = ["T-010"]
requirements = ["REQ-CFG-001"]
targets = []
paths = ["xtask/src/gen_pg.rs", "crates/bf-config/src/gen_pg.rs", "crates/bf-config/tests/pg_layout.rs"]
context = [
  "spec/contracts/pg/0002-boardAlignment.toml",
  "spec/contracts/pg/0001-failsafeConfig.toml",
  "spec/contracts/pg/0010-gyroConfig.toml",
  "spec/contracts/pg/index.toml:1-12",
]

[[test]]
id = "T-030-T1"
level = "host"
command = 'cargo xtask gen-pg --check && cargo test -p bf-config --test pg_layout'
measure = 'Grösse und Feldoffsets jeder Gruppe gegen contracts/pg'
expect = '98 Gruppen geprüft, 0 Abweichungen, Summe der Nutzdaten 4166 Byte'
verifies = ["REQ-CFG-001"]
+++

# Parametergruppen aus Verträgen erzeugen

## Ziel
Die 98 Strukturen der gespeicherten Konfiguration entstehen automatisch und haben garantiert dasselbe Speicherbild wie auf dem F405 in C.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// erzeugt: crates/bf-config/src/gen_pg.rs
#[repr(C)] #[derive(Clone, Copy)]
pub struct BoardAlignment { pub rollDegrees: i32, pub pitchDegrees: i32, pub yawDegrees: i32 }
const _: () = assert!(core::mem::size_of::<BoardAlignment>() == 12);
const _: () = assert!(core::mem::offset_of!(BoardAlignment, pitchDegrees) == 4);

pub enum ResetKind { Template(&'static [u8]), Zero, Function }
pub struct PgMeta { pub pgn: u16, pub version: u8, pub name: &'static str, pub count: u8,
                    pub elem_size: u16, pub offset: u16, pub reset: ResetKind }
/// Reihenfolge wie im EEPROM-Abbild (index.toml). offset = Position in PgRam.
pub static PG_META: [PgMeta; 98] = [/* … */];
pub const PG_RAM_SIZE: usize; // Summe aller Gruppen, jede auf 4 Byte ausgerichtet
```

## Vorgaben
- Aufruf `cargo xtask gen-pg` schreibt die Datei, `--check` vergleicht nur und endet mit 1 bei Abweichung.
- Feldnamen genau wie im Vertrag; Datei beginnt mit `#![allow(non_snake_case)]`-Attribut am Modul.
- Lücken zwischen Feldern werden zu `pub _padN: [u8; k]`, auch am Ende.
- Verschachtelte Felder (`a.b`, `a[3].b`) werden zu flachen Feldnamen, Punkte und Klammern zu `_`.
- Enum- und bool-Felder als Ganzzahl der angegebenen Breite speichern, nie als `enum` oder `bool`.
- Typnamen: Vertragsname in CamelCase.
- Unbekannter Typ im Vertrag: Generator bricht mit Dateiname und Feld ab.
- `pg_layout.rs` liest die TOML-Dateien selbst und unabhängig vom Generator (dev-dependency `toml` ist seit T-010 vorhanden).

## Nicht im Umfang
- Zugriff und Laden (T-140)
- Reset-Funktionen

## Fertig wenn
- Test bestanden
- Erzeugte Datei ist eingecheckt und von `rustfmt` formatiert
