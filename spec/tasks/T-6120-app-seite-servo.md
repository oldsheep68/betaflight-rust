+++
id = "T-6120"
title = "App-Seite servo: Servos und Motorreihenfolge"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/servo.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_servo.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:162-169",
  "crates/bf-config/src/gen_pg.rs:142-150",
  "crates/bf-config/src/gen_pg.rs:86-106",
  "ref/betaflight/src/main/msp/msp.c:1279-1288",
  "ref/betaflight/src/main/msp/msp.c:1290-1300",
  "ref/betaflight/src/main/msp/msp.c:1386-1394",
  "ref/betaflight/src/main/msp/msp.c:3377-3402",
  "ref/betaflight/src/main/msp/msp.c:3404-3433",
  "ref/betaflight/src/main/msp/msp.c:4077-4097",
  "ref/betaflight/src/main/flight/servos.h:28-130",
]

[[test]]
id = "T-6120-1"
level = "host"
command = 'cargo test -p bf-msp --test page_servo -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite servo: Servos und Motorreihenfolge

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/servo.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_SERVO_CONFIGURATIONS 120, MSP_SERVO_MIX_RULES 241, MSP2_MOTOR_OUTPUT_REORDERING 12289
- `set`: MSP_SET_SERVO_CONFIGURATION 212, MSP_SET_SERVO_MIX_RULE 242, MSP2_SET_MOTOR_OUTPUT_REORDERING 12290

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `loadCustomServoMixer` entfällt (nur laufende Werte).
- `dataSize` ist `r.remaining()` zu Beginn.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
