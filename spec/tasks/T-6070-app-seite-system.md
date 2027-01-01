+++
id = "T-6070"
title = "App-Seite system: Name, Anschlüsse, Aufzeichnung, Akkuprofile, Texte"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/system.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_system.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:2195-2199",
  "crates/bf-config/src/gen_pg.rs:22-31",
  "crates/bf-config/src/gen_pg.rs:502-512",
  "crates/bf-config/src/gen_pg.rs:1413-1430",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:470-484",
  "ref/betaflight/src/main/msp/msp.c:1810-1823",
  "ref/betaflight/src/main/msp/msp.c:1825-1842",
  "ref/betaflight/src/main/msp/msp.c:2825-2839",
  "ref/betaflight/src/main/msp/msp.c:4479-4485",
  "ref/betaflight/src/main/msp/msp.c:3857-3886",
  "ref/betaflight/src/main/msp/msp.c:4570-4630",
  "ref/betaflight/src/main/msp/msp.c:4640-4674",
  "ref/betaflight/src/main/msp/msp_protocol_v2_betaflight.h:44-55",
]

[[test]]
id = "T-6070-1"
level = "host"
command = 'cargo test -p bf-msp --test page_system -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite system: Name, Anschlüsse, Aufzeichnung, Akkuprofile, Texte

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/system.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_CF_SERIAL_CONFIG 54, MSP2_COMMON_SERIAL_CONFIG 4105, MSP2_BATTERY_PROFILE 12302
- `set`: MSP_SET_NAME 11, MSP_SET_BLACKBOX_CONFIG 81, MSP2_SET_TEXT 12295, MSP2_SET_BATTERY_PROFILE 12303

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Anschlüsse: `live.ports` enthält die verfügbaren Nummern in der Reihenfolge von C. `mspWritePortBaudRates` steht in `msp.c`.
- `MSP_NAME`, `MSP_BLACKBOX_CONFIG` und `MSP2_GET_TEXT` zum Lesen gibt es schon in `status.rs`, nicht anfassen.
- Wird `blackboxCalculate…` oder ähnliches nur für laufende Werte aufgerufen, entfällt es.
- `dataSize` ist `r.remaining()` zu Beginn.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
