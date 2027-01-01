+++
id = "T-6090"
title = "App-Seite osd: Bildschirmanzeige"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/osd.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_osd.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:1927-1976",
  "crates/bf-config/src/gen_pg.rs:1697-1699",
  "crates/bf-config/src/gen_pg.rs:2043-2047",
  "ref/betaflight/src/main/msp/msp.c:1029-1168",
  "ref/betaflight/src/main/msp/msp.c:1172-1177",
  "ref/betaflight/src/main/msp/msp.c:4871-4993",
  "ref/betaflight/src/main/msp/msp.c:5036-5053",
  "ref/betaflight/src/main/osd/osd.h:30-75",
]

[[test]]
id = "T-6090-1"
level = "host"
command = 'cargo test -p bf-msp --test page_osd -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite osd: Bildschirmanzeige

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/osd.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_OSD_CONFIG 84, MSP_OSD_CANVAS 189
- `set`: MSP_SET_OSD_CONFIG 85, MSP_SET_OSD_CANVAS 188

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Das erste Byte von `MSP_OSD_CONFIG` ist `live.osd_flags`; `legacyLayout` ist hier immer falsch.
- Die Stellung von `osdStatGetState`/`osdStatSetState` steht in `osd.c` (Bits in `enabled_stats`).
- Funktionen, die nur die laufende Anzeige neu einrichten (`osdAnalyzeActiveElements` …), entfallen. `changeOsdProfileIndex` ändert die Konfiguration, siehe `osd.c`.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
