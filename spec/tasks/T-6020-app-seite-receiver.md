+++
id = "T-6020"
title = "App-Seite receiver: Empfänger und Ausfallschutz"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/receiver.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_receiver.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-config/src/gen_pg.rs:2301-2305",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
  "crates/bf-config/src/gen_pg.rs:688-698",
  "crates/bf-config/src/gen_pg.rs:362-365",
  "ref/betaflight/src/main/msp/msp.c:1718-1785",
  "ref/betaflight/src/main/msp/msp.c:1802-1804",
  "ref/betaflight/src/main/msp/msp.c:1806-1808",
  "ref/betaflight/src/main/msp/msp.c:1786-1793",
  "ref/betaflight/src/main/msp/msp.c:1795-1800",
  "ref/betaflight/src/main/msp/msp.c:1937-1946",
  "ref/betaflight/src/main/msp/msp.c:4280-4395",
  "ref/betaflight/src/main/msp/msp.c:4416-4418",
  "ref/betaflight/src/main/msp/msp.c:4420-4429",
  "ref/betaflight/src/main/msp/msp.c:4397-4404",
  "ref/betaflight/src/main/msp/msp.c:4406-4414",
  "ref/betaflight/src/main/msp/msp.c:3441-3450",
  "ref/betaflight/src/main/rx/rx.h:30-75",
]

[[test]]
id = "T-6020-1"
level = "host"
command = 'cargo test -p bf-msp --test page_receiver -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite receiver: Empfänger und Ausfallschutz

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/receiver.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_RX_CONFIG 44, MSP_RSSI_CONFIG 50, MSP_RX_MAP 64, MSP_FAILSAFE_CONFIG 75, MSP_RXFAIL_CONFIG 77, MSP_RC_DEADBAND 125
- `set`: MSP_SET_RX_CONFIG 45, MSP_SET_RSSI_CONFIG 51, MSP_SET_RX_MAP 65, MSP_SET_FAILSAFE_CONFIG 76, MSP_SET_RXFAIL_CONFIG 78, MSP_SET_RC_DEADBAND 218

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- `rxRuntimeState.channelCount` ist `live.channels`.
- `configRebootUpdateCheckU8(&x, v)` ist hier eine einfache Zuweisung.
- Gruppen, die es in `gen_pg.rs` nicht gibt (z. B. für SPI-Empfänger), liefern die Werte, die der Vergleich verlangt.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
