+++
id = "T-1314"
title = "LED-Kette: Grundfarben"
status = "done"
layer = "core"
depends = ["T-1312"]
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/fixed.rs", "crates/bf-io/tests/led_fixed.rs"]
context = [
  "ref/betaflight/src/main/io/ledstrip.c:582-594",
  "ref/betaflight/src/main/io/ledstrip.c:598-608",
  "ref/betaflight/src/main/io/ledstrip.c:611-730",
  "crates/bf-io/src/led/mod.rs:25-29",
  "crates/bf-io/src/led/mod.rs:82-148",
  "crates/bf-io/src/led/mod.rs:171-191",
  "crates/bf-io/src/led/mod.rs:202-240",
  "crates/bf-io/src/led/layout.rs",
  "crates/bf-io/src/data.rs:149-162",
  "crates/bf-io/tests/common/led.rs:18-153",
  "crates/bf-io/tests/c_side.rs:295-345",
]

[[test]]
id = "T-1314-1"
level = "host"
command = 'cargo test -p bf-io --test led_fixed'
measure = 'alle Farben der Kette nach jedem Durchgang gegen C'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: Grundfarben

## Ziel
Gibt jeder LED ihre Grundfarbe: feste Farbe, Betriebsart, scharf oder nicht, Akku, Empfang, Satelliten, Höhe.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Modul `crates/bf-io/src/led/mod.rs` ist fertig: Typen, Zugriff auf die Einstellungen, Eingaben. Nicht ändern.

## Schnittstelle
```rust
/// C: applyLedFixedLayers
pub fn apply(strip: &mut Strip, layout: &Layout, input: &LedInput);
```

## Vorgaben
- Alle `#ifdef`-Zweige (GPS, MAG, BARO) sind eingeschaltet.
- Akkustand: `input.data.battery.percentage_remaining()`; GPS vorhanden: `input.data.has(sensors::GPS)`; Höhe: `input.data.altitude_cm`; Betriebsart: `input.data.mode(…)` mit `flight_mode` aus `data.rs`.
- `getDirectionalModeColor` ohne gesetzte Richtung lässt die Hintergrundfarbe stehen. Die erste gesetzte Richtung zählt.
- `color.h` ist `u16`: Zuweisungen aus `float` schneiden ab, `(color.h + hOffset) % 360` rechnet in `int`. `hOffset` beginnt bei 360, deshalb wird nichts negativ.
- `scaleRange` ist `bf_common::maths::scale_range` und `scaleRangef` `scale_rangef`. Bei `minSats` 0 gilt der grüne Zweig.
- Zähler der Balken (`ledBarCounters`) beginnen bei jedem Durchgang bei 0. Die erste LED eines Balkens leuchtet immer.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`. Start mit `boot_led`, die Kette setzt `set_leds`, Eingaben kommen aus `random_inputs` und gehen mit `apply_led` nach C. `led_strip` in `c_side.rs` zeigt das Zusammenspiel.
- 3000 Durchgänge: alle 10 neue Ketten mit allen Grundfunktionen 0 bis 9 und dem Zusatz THROTTLE, zufällige Farben und Farbnummern in `modeColors_…` und `specialColors_color` (0 bis 15), Hilfskanal 0 bis 17; bei jedem Durchgang neue Eingaben
- vor jedem Durchgang beide Ketten mit `random_strip` füllen, danach alle 32 Farben vergleichen; so fällt auch auf, wenn eine LED ausgelassen wird
- C-Funktion: `ledstrip.c:applyLedFixedLayers`
- gezielt: Satelliten 0, knapp unter und gleich dem Mindestwert; Akku 0, 1, 99, 100 Prozent mit Balken aus 1 bis 10 LED; Höhe negativ und über 5 m; Hilfskanal -1, 0, 1; jede Betriebsart einzeln und mehrere zugleich

## Nicht im Umfang
- Blinken, Lauflicht und Warnungen (T-1316, T-1318)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
