+++
id = "T-6010"
title = "App-Seite setup: Ausrichtung, Mischer, Sensoren, Takt"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/setup.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_setup.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:2455-2459",
  "crates/bf-config/src/gen_pg.rs:2071-2084",
  "crates/bf-config/src/gen_pg.rs:2443-2447",
  "crates/bf-config/src/gen_pg.rs:2427-2433",
  "crates/bf-config/src/gen_pg.rs:2055-2061",
  "crates/bf-config/src/gen_pg.rs:86-106",
  "crates/bf-config/src/gen_pg.rs:554-580",
  "crates/bf-config/src/gen_pg.rs:1413-1430",
  "crates/bf-config/src/gen_pg.rs:712-722",
  "crates/bf-config/src/gen_pg.rs:2207-2217",
  "crates/bf-config/src/gen_pg.rs:771-787",
  "crates/bf-config/src/gen_pg.rs:332-335",
  "crates/bf-config/src/gen_pg.rs:2269-2275",
  "crates/bf-config/src/gen_pg.rs:739-753",
  "ref/betaflight/src/main/msp/msp.c:1466-1470",
  "ref/betaflight/src/main/msp/msp.c:1713-1716",
  "ref/betaflight/src/main/msp/msp.c:1525-1527",
  "ref/betaflight/src/main/msp/msp.c:1472-1477",
  "ref/betaflight/src/main/msp/msp.c:1974-1992",
  "ref/betaflight/src/main/msp/msp.c:2181-2216",
  "ref/betaflight/src/main/msp/msp.c:1948-1971",
  "ref/betaflight/src/main/msp/msp.c:1592-1594",
  "ref/betaflight/src/main/msp/msp.c:1707-1711",
  "ref/betaflight/src/main/msp/msp.c:4257-4261",
  "ref/betaflight/src/main/msp/msp.c:4263-4278",
  "ref/betaflight/src/main/msp/msp.c:3134-3135",
  "ref/betaflight/src/main/msp/msp.c:3123-3132",
  "ref/betaflight/src/main/msp/msp.c:3482-3516",
  "ref/betaflight/src/main/msp/msp.c:3780-3819",
  "ref/betaflight/src/main/msp/msp.c:3456-3479",
  "ref/betaflight/src/main/msp/msp.c:3319-3321",
  "ref/betaflight/src/main/msp/msp.c:3117-3121",
]

[[test]]
id = "T-6010-1"
level = "host"
command = 'cargo test -p bf-msp --test page_setup -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite setup: Ausrichtung, Mischer, Sensoren, Takt

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/setup.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_BOARD_ALIGNMENT_CONFIG 38, MSP_MIXER_CONFIG 42, MSP_PID_CONTROLLER 59, MSP_ARMING_CONFIG 61, MSP_ADVANCED_CONFIG 90, MSP_SENSOR_CONFIG 96, MSP_SENSOR_ALIGNMENT 126, MSP_COMPASS_CONFIG 133, MSP_ACC_TRIM 240
- `set`: MSP_SET_BOARD_ALIGNMENT_CONFIG 39, MSP_SET_MIXER_CONFIG 43, MSP_SET_PID_CONTROLLER 60, MSP_SET_ARMING_CONFIG 62, MSP_SET_ADVANCED_CONFIG 91, MSP_SET_SENSOR_CONFIG 97, MSP_SET_SENSOR_ALIGNMENT 220, MSP_SET_COMPASS_CONFIG 224, MSP_SET_ACC_TRIM 239

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `validateAndFixGyroConfig()` am Ende von `MSP_SET_ADVANCED_CONFIG` ist `bf_config::validate_gyro::validate_gyro(cfg, live.gyro_rate_hz)`; die übrigen Teile von C's Berichtigung ruft dieser Befehl nicht auf.
- Der Kompass und der Entfernungsmesser sind im Original eingebaut (`USE_MAG`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`). Meldet der Vergleich dort eine andere Zahl, entscheidet der C-Code des Orakels.
- `DEBUG_COUNT` ist 115.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
