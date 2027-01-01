+++
id = "T-6050"
title = "App-Seite filter: Filter"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/filter.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_filter.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:554-580",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:2361-2367",
  "crates/bf-config/src/gen_pg.rs:2175-2183",
  "ref/betaflight/src/main/msp/msp.c:1994-2075",
  "ref/betaflight/src/main/msp/msp.c:3517-3644",
  "ref/betaflight/src/main/common/filter.h:28-45",
]

[[test]]
id = "T-6050-1"
level = "host"
command = 'cargo test -p bf-msp --test page_filter -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite filter: Filter

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/filter.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_FILTER_CONFIG 92
- `set`: MSP_SET_FILTER_CONFIG 93

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `validateAndFixGyroConfig()` ist `bf_config::validate_gyro::validate_gyro(cfg, live.gyro_rate_hz)`.
- `currentPidProfile` ist `pidProfiles[systemConfig.pidProfileIndex]`.
- Funktionen, die nur laufende Filter neu einrichten (`gyroInitFilters`, `pidInitFilters` …), entfallen.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
