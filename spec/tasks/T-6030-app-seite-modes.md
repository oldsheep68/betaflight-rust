+++
id = "T-6030"
title = "App-Seite modes: Schalter und Anpassungen"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/modes.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_modes.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:654-661",
  "crates/bf-config/src/gen_pg.rs:310-319",
  "ref/betaflight/src/main/msp/msp.c:1529-1538",
  "ref/betaflight/src/main/msp/msp.c:1540-1551",
  "ref/betaflight/src/main/msp/msp.c:1553-1565",
  "ref/betaflight/src/main/msp/msp.c:3155-3184",
  "ref/betaflight/src/main/msp/msp.c:3186-3213",
  "ref/betaflight/src/main/fc/rc_modes.h:95-140",
  "ref/betaflight/src/main/fc/rc_adjustments.h:28-70",
]

[[test]]
id = "T-6030-1"
level = "host"
command = 'cargo test -p bf-msp --test page_modes -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite modes: Schalter und Anpassungen

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/modes.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_MODE_RANGES 34, MSP_MODE_RANGES_EXTRA 238, MSP_ADJUSTMENT_RANGES 52
- `set`: MSP_SET_MODE_RANGE 35, MSP_SET_ADJUSTMENT_RANGE 53

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Die Schalterliste ist `bf_config::gen_tables::BOXES` mit `id` (C `boxId`) und `permanent_id`; `findBoxByBoxId` und `findBoxByPermanentId` als kleine Funktionen in dieser Datei.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
