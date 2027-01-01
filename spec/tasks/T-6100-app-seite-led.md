+++
id = "T-6100"
title = "App-Seite led: LED-Streifen"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/led.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_led.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:2377-2391",
  "crates/bf-config/src/gen_pg.rs:180-238",
  "ref/betaflight/src/main/msp/msp.c:1846-1853",
  "ref/betaflight/src/main/msp/msp.c:1857-1876",
  "ref/betaflight/src/main/msp/msp.c:1880-1898",
  "ref/betaflight/src/main/msp/msp.c:2818-2822",
  "ref/betaflight/src/main/msp/msp.c:4433-4440",
  "ref/betaflight/src/main/msp/msp.c:4444-4462",
  "ref/betaflight/src/main/msp/msp.c:4466-4476",
  "ref/betaflight/src/main/msp/msp.c:4633-4637",
  "ref/betaflight/src/main/io/ledstrip.h:30-130",
]

[[test]]
id = "T-6100-1"
level = "host"
command = 'cargo test -p bf-msp --test page_led -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite led: LED-Streifen

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/led.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_LED_COLORS 46, MSP_LED_STRIP_CONFIG 48, MSP_LED_STRIP_MODECOLOR 127, MSP2_GET_LED_STRIP_CONFIG_VALUES 12296
- `set`: MSP_SET_LED_COLORS 47, MSP_SET_LED_STRIP_CONFIG 49, MSP_SET_LED_STRIP_MODECOLOR 221, MSP2_SET_LED_STRIP_CONFIG_VALUES 12297

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `setModeColor` steht in `io/ledstrip.c`.
- Funktionen, die nur laufende Werte neu berechnen (`reevaluateLedConfig`), entfallen.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
