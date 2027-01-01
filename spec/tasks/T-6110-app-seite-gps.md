+++
id = "T-6110"
title = "App-Seite gps: GPS und Rettungsmodus"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/gps.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_gps.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:1181-1198",
  "crates/bf-config/src/gen_pg.rs:1879-1893",
  "crates/bf-config/src/gen_pg.rs:1749-1812",
  "ref/betaflight/src/main/msp/msp.c:1626-1634",
  "ref/betaflight/src/main/msp/msp.c:1670-1690",
  "ref/betaflight/src/main/msp/msp.c:1692-1701",
  "ref/betaflight/src/main/msp/msp.c:3305-3315",
  "ref/betaflight/src/main/msp/msp.c:3327-3352",
  "ref/betaflight/src/main/msp/msp.c:3354-3363",
  "ref/betaflight/src/main/pg/gps_rescue.h:25-44",
]

[[test]]
id = "T-6110-1"
level = "host"
command = 'cargo test -p bf-msp --test page_gps -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite gps: GPS und Rettungsmodus

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/gps.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_GPS_CONFIG 132, MSP_GPS_RESCUE 135, MSP_GPS_RESCUE_PIDS 136
- `set`: MSP_SET_GPS_CONFIG 223, MSP_SET_GPS_RESCUE 225, MSP_SET_GPS_RESCUE_PIDS 226

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Felder, die nicht in der GPS-Gruppe liegen, im C-Code bis zu ihrer Gruppe verfolgen.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
