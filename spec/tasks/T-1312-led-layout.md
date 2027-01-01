+++
id = "T-1312"
title = "LED-Kette: Lage und Zählung"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/layout.rs", "crates/bf-io/tests/led_layout.rs"]
context = [
  "ref/betaflight/src/main/io/ledstrip.c:282-392",
  "ref/betaflight/src/main/io/ledstrip.c:392-399",
  "ref/betaflight/src/main/io/ledstrip.c:556-560",
  "ref/betaflight/src/main/io/ledstrip.c:562-580",
  "ref/betaflight/src/main/io/ledstrip.c:1227-1236",
  "ref/betaflight/src/main/io/ledstrip.c:1238-1249",
  "ref/betaflight/src/main/io/ledstrip.c:1179-1196",
  "crates/bf-io/src/led/mod.rs:18-25",
  "crates/bf-io/src/led/mod.rs:82-107",
  "crates/bf-io/src/led/mod.rs:120-148",
  "crates/bf-io/tests/common/led.rs:18-76",
  "crates/bf-io/tests/c_side.rs:295-345",
]

[[test]]
id = "T-1312-1"
level = "host"
command = 'cargo test -p bf-io --test led_layout'
measure = 'Zählung, Grenzen, benutzte Zusätze gegen C für 2000 Ketten'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: Lage und Zählung

## Ziel
Wertet die Kette einmal aus, wenn sich die Einstellungen ändern: Wie viele LED gibt es, welche liegen vorn, hinten, links und rechts?

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Modul `crates/bf-io/src/led/mod.rs` ist fertig: Typen, Zugriff auf die Einstellungen, Eingaben. Nicht ändern.

## Schnittstelle
```rust
/// Himmelsrichtungen als Bits. C: quadrant_e
pub mod quadrant { pub const NORTH: u8 = 1; pub const SOUTH: u8 = 2; pub const EAST: u8 = 4; pub const WEST: u8 = 8; }

/// C: ledCounts, ledBarStates, highestYValueForNorth …, disabledTimerMask
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Zahl der LED bis zum ersten leeren Eintrag
    pub count: usize,
    pub ring: u8,
    pub larson: u8,
    pub ring_seq_len: u8,
    pub gps_bar: u8,
    pub battery_bar: u8,
    pub highest_y_north: i8,
    pub lowest_y_south: i8,
    pub highest_x_west: i8,
    pub lowest_x_east: i8,
    /// Ein Bit je Zusatz aus `overlay`, den mindestens eine LED hat
    pub overlays: u8,
}
impl Layout {
    /// C: reevaluateLedConfig
    pub fn new(cfg: &LedStripStatusModeConfig) -> Self;
    /// C: getLedQuadrant
    pub fn quadrant(&self, led: Led) -> u8;
    pub fn uses(&self, overlay: u8) -> bool;
}
```

## Vorgaben
- Ein leerer Eintrag (0) beendet die Kette. Eine leere Kette ergibt in C `minX` 15 und `maxX` 0; die Grenzen folgen derselben Rechnung.
- `ringSeqLen` mit null Ringen ist 6.
- `ledGridRows` und `setUsedLedCount` entfallen.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`. Start mit `boot_led`, die Kette setzt `set_leds`, Eingaben kommen aus `random_inputs` und gehen mit `apply_led` nach C. `led_strip` in `c_side.rs` zeigt das Zusammenspiel.
- 2000 Ketten aus `random_leds` mit 0 bis 32 LED, alle Grundfunktionen und Zusätze; dazu Ketten mit genau 1 bis 32 Ring-LED, alle LED auf einem Punkt, in einer Zeile, in einer Spalte
- C-Werte: `ledCounts` als `[u8; 4]` (count, ring, larson, ringSeqLen), `ledstrip.c:ledBarStates` als `[u8; 2]` (GPS, Akku), `highestYValueForNorth`, `lowestYValueForSouth`, `highestXValueForWest`, `lowestXValueForEast` als `i8`, `ledstrip.c:disabledTimerMask` als `u16`
- `quadrant` für jede LED gegen `ledstrip.c:getLedQuadrant` (`extern "C" fn(i32) -> i32`)
- `uses` gegen `ledstrip.c:isOverlayTypeUsed` (`extern "C" fn(i32) -> bool`)

## Nicht im Umfang
- Lesen und Schreiben der Kette in der CLI (`bf-cli/src/led.rs`)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
