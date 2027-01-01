+++
id = "T-1310"
title = "LED-Kette: Farben umrechnen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/color.rs", "crates/bf-io/tests/led_color.rs"]
context = [
  "ref/betaflight/src/main/common/colorconversion.c:32-88",
  "ref/betaflight/src/main/io/ledstrip.c:136-138",
  "ref/betaflight/src/main/io/ledstrip.c:141-174",
  "ref/betaflight/src/main/drivers/light_ws2811strip.c:131-165",
  "crates/bf-io/src/led/mod.rs:25-82",
  "crates/bf-io/tests/common/led.rs:54-66",
  "crates/bf-io/tests/c_side.rs:350-371",
]

[[test]]
id = "T-1310-1"
level = "host"
command = 'cargo test -p bf-io --test led_color'
measure = 'alle Farbtöne, alle Frequenzen, alle Helligkeiten gegen C'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: Farben umrechnen

## Ziel
Rechnet die Farben der LED in das um, was über die Leitung geht.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Modul `crates/bf-io/src/led/mod.rs` ist fertig: Typen, Zugriff auf die Einstellungen, Eingaben. Nicht ändern.

## Schnittstelle
```rust
/// Rot, grün, blau. C: hsvToRgb24
pub fn to_rgb(c: Hsv) -> [u8; 3];
/// Farbe einer Videosenderfrequenz in MHz. C: getHsvFromVtxFrequency
pub fn from_vtx_frequency(freq: u16) -> Hsv;
/// Werte für LED `index`: `brightness` in Prozent; ab `used` schwarz. C: Schleife in ws2811UpdateStrip
pub fn transmit(strip: &Strip, used: usize, brightness: u8, index: usize) -> [u8; 3];
```

## Vorgaben
- Rechnung mit denselben Ganzzahlbreiten wie in C. `scaleRange` ist `bf_common::maths::scale_range`.
- Farbtöne ab 360 kommen nicht vor; `to_rgb` liefert dann schwarz statt des vorigen Werts (F-074).
- `VTX_SETTINGS_MIN_FREQUENCY_MHZ` ist 5000.
- `scaledLed.v * brightness / 100` rechnet in `int`; `brightness` bis 255 prüfen.
- `transmit` mit `index` ausserhalb der Kette liefert schwarz, kein Panic.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`.
- `to_rgb`: alle Farbtöne 0..359 mal alle `s` in Schritten von 5 mal alle `v` in Schritten von 5, dazu je 0, 1, 254, 255
- `from_vtx_frequency`: alle 65536 Werte
- `transmit`: 200 zufällige Ketten; in C `ws2811LedStripEnable` aufrufen, dann `usedLedCount` und Farben setzen (`fc.write("usedLedCount", n as u32)`, `set_c_strip`), `ws2811UpdateStrip(brightness)` aufrufen und mit `fc.leds()` vergleichen. `fc.leds()` liefert rot, grün, blau für 64 LED, es zählen die ersten 32.

## Nicht im Umfang
- Reihenfolge der Bytes auf der Leitung, Timer und DMA

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
