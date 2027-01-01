+++
id = "T-1342"
title = "OSD: Funkverbindung und Videosender"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/link.rs", "crates/bf-io/tests/osd_link.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:1536-1565",
  "ref/betaflight/src/main/osd/osd_elements.c:1569-1577",
  "ref/betaflight/src/main/osd/osd_elements.c:1859-1874",
  "ref/betaflight/src/main/osd/osd_elements.c:1884-1900",
  "ref/betaflight/src/main/osd/osd_elements.c:1904-1907",
  "ref/betaflight/src/main/osd/osd_elements.c:1996-2040",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1342-1"
level = "host"
command = 'cargo test -p bf-io --test osd_link'
measure = 'alle Elemente der Gruppe gegen C für 3000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Funkverbindung und Videosender

## Ziel
Zeichnet Empfangsstärke, Verbindungsgüte, Sendeleistung und den Kanal des Videosenders.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Merkt sich, dass der Empfänger schon einmal die zweite Antenne gemeldet hat. C: `static bool diversity`
#[derive(Default)]
pub struct Link { … }
impl Link {
    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    pub fn draw(&mut self, e: &mut Element, input: &Input);
}
```
Elemente: `LINK_QUALITY`, `TX_UPLINK_POWER`, `RSSI_VALUE`, `RSSI_DBM_VALUE`, `RSNR_VALUE`, `VTX_CHANNEL`.

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- Prozent der Empfangsstärke: `input.rssi_percent()`. `OSD_RSSI_WITH_SYMBOL` ist aus. `LINK_QUALITY_MAX_VALUE` ist 1023.
- Videosender: `input.vtx` enthält Band, Kanal und Leistung schon als Text, `locked` und `pit_mode`. Der Schalter `BOXVTXCONTROLDISABLE` ist `input.data.active(mode_box::VTX_CONTROL_DISABLE)`. Die Suche in der Tabelle gehört nicht hierher.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 3000 Zustände, jedes Element der Gruppe ausser `VTX_CHANNEL` mit `kind` 0 bis 3
- Antenne: erst 0, dann 1, dann wieder 0; die Nummer bleibt danach sichtbar
- gezielt: jede Quelle mit Güte 0, 9, 10, 99, 100, 300, ohne Quelle 0, 102, 103, 1023; Leistung 999, 1000, 1550
- `VTX_CHANNEL` gegen C: Der Test liest Band, Kanal und Leistung mit `vtxCommonLookupBandLetter`, `vtxCommonLookupChannelName` und `vtxCommonLookupPowerName` (Zeiger auf Text, `vtx_device(&fc)` als erstes Argument) und den Zustand mit `vtxCommonGetStatus` (Bit 0 Pit, Bit 1 gesperrt, vorher in `drivers/vtx_common.h` nachsehen), danach Vergleich mit und ohne Schalter; `locked` und `pit_mode` zusätzlich mit festen Texten `-:-:-:L` und `R:8:200:P`

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
