+++
id = "T-1338"
title = "OSD: Rahmen, Seitenleisten und Knüppel"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/overlay.rs", "crates/bf-io/tests/osd_overlay.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:943-983",
  "ref/betaflight/src/main/osd/osd_elements.c:1503-1533",
  "ref/betaflight/src/main/osd/osd_elements.c:1911-1945",
  "ref/betaflight/src/main/osd/osd_elements.c:1952-1973",
  "ref/betaflight/src/main/osd/osd_elements.c:1821-1838",
  "ref/betaflight/src/main/osd/osd_elements.c:1947-1950",
  "ref/betaflight/src/main/osd/osd_elements.c:201-209",
  "ref/betaflight/src/main/osd/osd_elements.c:222-235",
  "ref/betaflight/src/main/osd/osd.h:47-57",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1338-1"
level = "host"
command = 'cargo test -p bf-io --test osd_overlay'
measure = 'alle Elemente der Gruppe gegen C, mehrere Bilder nacheinander'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Rahmen, Seitenleisten und Knüppel

## Ziel
Zeichnet Elemente, die sich über mehrere Zeilen erstrecken und dafür mehrere Aufrufe brauchen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Merkt sich, wie weit jedes Element ist. C: statische Variablen der Zeichenfunktionen
pub struct Overlay { … }
impl Overlay {
    pub fn new() -> Self;
    /// Vordergrund: `STICK_OVERLAY_LEFT`, `STICK_OVERLAY_RIGHT`, `RC_CHANNELS`
    pub fn draw(&mut self, e: &mut Element, input: &Input);
    /// Hintergrund: `CAMERA_FRAME`, `HORIZON_SIDEBARS`, `STICK_OVERLAY_LEFT`, `STICK_OVERLAY_RIGHT`
    pub fn background(&mut self, e: &mut Element, input: &Input);
}
impl Default for Overlay { … }
```

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- `osdDisplayWriteChar` wird ein Eintrag in `e.cells`: der erste Aufruf in `cells[0]`, der zweite in `cells[1]`. Stellen in `u8` mit Überlauf wie in C (`wrapping_add`, `wrapping_sub`).
- Rahmen: höchstens 30 breit und 16 hoch, mindestens 2. `if (++i == height)` läuft bei Höhe 2 richtig aus; ändert sich die Höhe mitten im Bild auf einen kleineren Wert, zählt C bis 255 weiter. Rust beendet die Phase bei `>=`.
- Beide Knüppel teilen sich in C den Zustand des Hintergrunds.
- `ROLL, PITCH, YAW, THROTTLE` sind die Kanäle 0 bis 3; `rcGetChannel` ist `input.channel(…)`. `overlay_radio_mode` ausserhalb 1 bis 4 wie 2 behandeln.
- `rcGetChannel(…) * 1000` ist eine Kommazahl und wird danach `int`.
- `RC_CHANNELS` mit -1 schreibt keinen Text und lässt den Versatz auf 0.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 500 Einstellungen, je Element so viele Aufrufe, bis `rendered` zweimal gesetzt war (höchstens 40); die Einstellung wechselt nur zwischen vollständigen Bildern
- Lage `x` und `y` auch 0 und 60, damit Stellen überlaufen
- gezielt: alle vier Knüppelbelegungen; Knüppel genau in Mitte, an beiden Enden und darüber hinaus; Rahmen 0x0, 2x2, 30x16, 255x255
- Höhe mitten im Bild von 16 auf 5: Das Bild ist nach höchstens 40 Aufrufen fertig (ohne C)

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
