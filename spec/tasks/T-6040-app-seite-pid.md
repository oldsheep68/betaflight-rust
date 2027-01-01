+++
id = "T-6040"
title = "App-Seite pid: Regler, Knüppelkurven, Profile wählen und kopieren"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/pid.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_pid.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:470-484",
  "crates/bf-config/src/gen_pg.rs:1413-1430",
  "ref/betaflight/src/main/msp/msp.c:1511-1517",
  "ref/betaflight/src/main/msp/msp.c:1519-1523",
  "ref/betaflight/src/main/msp/msp.c:2077-2179",
  "ref/betaflight/src/main/msp/msp.c:1479-1509",
  "ref/betaflight/src/main/msp/msp.c:3137-3153",
  "ref/betaflight/src/main/msp/msp.c:3645-3779",
  "ref/betaflight/src/main/msp/msp.c:3215-3281",
  "ref/betaflight/src/main/msp/msp.c:3452-3454",
  "ref/betaflight/src/main/msp/msp.c:3063-3086",
  "ref/betaflight/src/main/msp/msp.c:3088-3098",
  "ref/betaflight/src/main/config/config.c:893-912",
  "ref/betaflight/src/main/fc/controlrate_profile.c:60-100",
]

[[test]]
id = "T-6040-1"
level = "host"
command = 'cargo test -p bf-msp --test page_pid -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite pid: Regler, Knüppelkurven, Profile wählen und kopieren

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/pid.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_PID 112, MSP_PIDNAMES 117, MSP_PID_ADVANCED 94, MSP_RC_TUNING 111
- `set`: MSP_SET_PID 202, MSP_SET_PID_ADVANCED 95, MSP_SET_RC_TUNING 204, MSP_SET_RESET_CURR_PID 219, MSP_SELECT_SETTING 210, MSP_COPY_PROFILE 183

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `currentPidProfile` ist `pidProfiles[systemConfig.pidProfileIndex]`, `currentControlRateProfile` ist `controlRateProfiles[systemConfig.activeRateProfile]`.
- `resetPidProfile`: Werte aus `Config::default_bytes` der Gruppe 14 für das gewählte Profil kopieren; weicht C ab, gilt C.
- Funktionen, die nur laufende Werte neu berechnen (`pidInitConfig`, `initRcProcessing`, `beeperConfirmationBeeps` …), entfallen.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
