+++
id = "T-6080"
title = "App-Seite vtx: Videosender"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/pages/vtx.rs"]
context = [
  "crates/bf-msp/src/pages/mod.rs",
  "crates/bf-msp/src/pages/power.rs:1-60",
  "crates/bf-msp/src/pages/power.rs:150-213",
  "crates/bf-msp/tests/page_vtx.rs",
  "ref/betaflight/src/main/msp/msp.c:360-390",
  "crates/bf-config/src/gen_pg.rs:1671-1682",
  "crates/bf-config/src/gen_pg.rs:526-538",
  "ref/betaflight/src/main/msp/msp.c:2270-2305",
  "ref/betaflight/src/main/msp/msp.c:2619-2641",
  "ref/betaflight/src/main/msp/msp.c:2643-2660",
  "ref/betaflight/src/main/msp/msp.c:3890-3984",
  "ref/betaflight/src/main/msp/msp.c:3988-4044",
  "ref/betaflight/src/main/msp/msp.c:4046-4074",
  "ref/betaflight/src/main/drivers/vtx_common.c:150-260",
  "ref/betaflight/src/main/drivers/vtx_table.h:24-60",
  "ref/betaflight/src/main/drivers/vtx_table.c:30-200~",
]

[[test]]
id = "T-6080-1"
level = "host"
command = 'cargo test -p bf-msp --test page_vtx -- --include-ignored'
measure = '300 Runden mit je 60 zufälligen Befehlen gegen das C-Original: Ergebnis, Antwort und ganze Konfiguration'
expect = 'byteweise gleich'
verifies = ["REQ-MSP-011"]
+++

# App-Seite vtx: Videosender

## Ziel
Die Betaflight App kann diese Einstellungen lesen und speichern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`. Vorbild ist die fertige Seite `crates/bf-msp/src/pages/power.rs`.

## Schnittstelle
In `crates/bf-msp/src/pages/vtx.rs` stehen `reply` und `set` schon als leere Gerüste; Signaturen nicht ändern.

- `reply`: MSP_VTX_CONFIG 88, MSP_VTXTABLE_BAND 137, MSP_VTXTABLE_POWERLEVEL 138
- `set`: MSP_SET_VTX_CONFIG 89, MSP_SET_VTXTABLE_BAND 227, MSP_SET_VTXTABLE_POWERLEVEL 228

Je Befehl eine `pub const` mit C-Namen und Nummer. Unbekannte Nummern ergeben `None`.

## Vorgaben
- Felder, Reihenfolge und Breite genau wie im C-Code. Der Vergleichstest ist fertig und bleibt unverändert, auch seine Markierung `#[ignore]`; er zeigt bei einer Abweichung Befehl, Nutzlast, Gruppe und Byte.
- Auch beim Setzen gilt die Reihenfolge von C: Was vor einem `return MSP_RESULT_ERROR` schon geschrieben wurde, bleibt geschrieben; was C vorher prüft, darf nichts ändern.
- Grenzen mit `u8_in`, `u16_in`, `i8_in`, `i16_in`. Die Nummer für `lookup(r, n)` steht als `Mode::Lookup { table: n }` bei der passenden Einstellung in `crates/bf-config/src/gen_cli.rs` (dort nach dem Einstellungsnamen suchen, die Datei nicht ganz lesen).
- Konstanten mit `/// C: Datei:Zeile`. Kein `unwrap`, kein `panic!`, keine Indexzugriffe ausser `get`/`get_mut`, kein `Vec`.
- Den Zustand des Senders liefern `live.vtx_type`, `live.vtx_pit`, `live.vtx_ready`. Ein Auftrag an das Gerät (`vtxCommonSetPitMode`) entfällt hier.
- `vtxCommonLookupFrequency` liest die Tabelle `vtxTable…`, die C beim Start und bei `vtxTableInit()` aus der Konfiguration füllt; prüfe, welche der drei Setzbefehle sie neu füllen, und bilde das Ergebnis nach.
- `setMspVtxDeviceStatusReady` entfällt.

## Nicht im Umfang
- Andere Seiten, `pages/mod.rs`, `tests/`, die Firmware

## Fertig wenn
- Der Vergleichstest besteht, `cargo clippy -p bf-msp -- -D warnings` ist sauber
