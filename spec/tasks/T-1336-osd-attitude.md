+++
id = "T-1336"
title = "OSD: Horizont und Lage"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/attitude.rs", "crates/bf-io/tests/osd_attitude.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:818-822",
  "ref/betaflight/src/main/osd/osd_elements.c:834-868",
  "ref/betaflight/src/main/osd/osd_elements.c:870-896",
  "ref/betaflight/src/main/osd/osd_elements.c:1004-1045",
  "ref/betaflight/src/main/osd/osd_elements.c:1246-1249",
  "ref/betaflight/src/main/osd/osd_elements.c:1048-1054",
  "ref/betaflight/src/main/osd/osd_elements.c:825-830",
  "ref/betaflight/src/main/osd/osd_elements.c:201-219",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1336-1"
level = "host"
command = 'cargo test -p bf-io --test osd_attitude'
measure = 'alle Elemente der Gruppe gegen C für 3000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Horizont und Lage

## Ziel
Zeichnet künstlichen Horizont, Winkel, Zenit und Nadir, den Pfeil nach einem Überschlag, Beschleunigung und Fadenkreuz.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Merkt sich die Spalte des Horizonts. C: `static int x` in osdElementArtificialHorizon
pub struct Attitude { … }
impl Attitude {
    pub fn new() -> Self;
    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    pub fn draw(&mut self, e: &mut Element, input: &Input);
}
impl Default for Attitude { … }
```
Elemente: `PITCH_ANGLE`, `ROLL_ANGLE`, `ARTIFICIAL_HORIZON`, `UP_DOWN_REFERENCE`, `FLIP_ARROW`, `G_FORCE`, `CROSSHAIRS`, `ANTI_GRAVITY`.

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- Lage: `input.data.attitude` = Roll, Pitch, Yaw in Zehntelgrad.
- Horizont: neun Aufrufe für ein Bild, die Spalte läuft von -4 bis 4. Der Versatz ist negativ und wird `u8`: `x as u8`. Division in C rundet zur 0, wie in Rust.
- Zenit und Nadir: `scaleRangef` ist `bf_common::maths::scale_rangef`, `lrintf` ist `libm::rintf(x) as i32`, der Versatz läuft als `u8` über. `earthUpinBodyFrame` ist das Negative von `values.earth_up`. `M_PIf` ist `core::f32::consts::PI`.
- Pfeil: `isUpright` ist `values.upright`, `isCrashFlipModeActive` `values.crash_flip`, `small_angle` `values.small_angle`.
- Winkel mit `fabsf`; `"-%02u"` und `" %02u"` sind die Formate für den ganzzahligen Teil.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 3000 Zustände, jedes Element der Gruppe; den Horizont je neunmal hintereinander
- gezielt: Roll und Pitch in Schritten von 10 Grad im ganzen Bereich mit Pfeil und Horizont, `ahMaxPitch` 0, umgekehrter Horizont, Winkel -1, 0 und 1 Zehntelgrad, `earth_up` um 0,4226

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
