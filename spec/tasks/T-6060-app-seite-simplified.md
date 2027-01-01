+++
id = "T-6060"
title = "App-Seite simplified: Schieberegler für Regler und Filter"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/simplified.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_simplified.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:554-580",
  "ref/betaflight/src/main/msp/msp.c:2665-2671",
  "ref/betaflight/src/main/msp/msp.c:2673-2680",
  "ref/betaflight/src/main/msp/msp.c:2682-2689",
  "ref/betaflight/src/main/msp/msp.c:2691-2698",
  "ref/betaflight/src/main/msp/msp.c:2700-2744",
  "ref/betaflight/src/main/msp/msp.c:4134-4141",
  "ref/betaflight/src/main/config/simplified_tuning.c:30-133",
  "ref/betaflight/src/main/msp/msp.c:2383-2514",
  "ref/betaflight/src/main/flight/pid.h:36-100",
]

[[test]]
id = "T-6060-1"
level = "host"
command = 'cargo test -p bf-msp --test page_simplified -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite simplified: Schieberegler für Regler und Filter

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/simplified.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_SIMPLIFIED_TUNING 140, MSP_CALCULATE_SIMPLIFIED_PID 142, MSP_CALCULATE_SIMPLIFIED_DTERM 144, MSP_CALCULATE_SIMPLIFIED_GYRO 143, MSP_VALIDATE_SIMPLIFIED_TUNING 145
- `set`: MSP_SET_SIMPLIFIED_TUNING 141

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Alles steht in der einen Datei `simplified.rs`, auch die Berechnung aus `simplified_tuning.c`. Rechnung in `f32` in genau der Reihenfolge von C; `constrain(float, …)` schneidet zuerst zur ganzen Zahl ab.
- Die Lesebefehle 142 bis 144 rechnen mit einer Kopie des Profils (`PidProfiles` ist `Clone`) und ändern `cfg` nicht.
- `currentPidProfile` ist `pidProfiles[systemConfig.pidProfileIndex]`. `DYN_LPF_MAX_HZ` und `LPF_MAX_HZ` im C-Code nachschlagen.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
