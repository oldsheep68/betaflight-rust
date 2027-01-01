+++
id = "T-1346"
title = "OSD: Elemente ausgeben, Blinken, Alarme"
status = "done"
layer = "core"
depends = ["T-1332", "T-1334", "T-1336", "T-1338", "T-1340", "T-1342", "T-1344"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/render.rs", "crates/bf-io/tests/osd_render.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:2116-2226",
  "ref/betaflight/src/main/osd/osd_elements.c:2422-2487",
  "ref/betaflight/src/main/osd/osd_elements.c:2489-2533",
  "ref/betaflight/src/main/osd/osd_elements.c:2535-2569",
  "ref/betaflight/src/main/osd/osd_elements.c:2589-2622",
  "ref/betaflight/src/main/osd/osd_elements.c:2625-2659",
  "ref/betaflight/src/main/osd/osd_elements.c:2777-2782",
  "ref/betaflight/src/main/osd/osd_elements.c:2789-2910",
  "ref/betaflight/src/main/osd/osd.c:1699-1702",
  "ref/betaflight/src/main/osd/osd.h:83-94",
  "crates/bf-io/src/osd/mod.rs:135-226",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:674-716",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:337-340",
]

[[test]]
id = "T-1346-1"
level = "host"
command = 'cargo test -p bf-io --test osd_render'
measure = 'Bildschirm nach jedem Schritt gleich dem aus C über 300 Bilder'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Elemente ausgeben, Blinken, Alarme

## Ziel
Führt alle Elemente zusammen: welche sichtbar sind, in welcher Reihenfolge sie gezeichnet werden, wann sie blinken.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.
Fertig sind auch `power::Power`, `navigation`, `attitude::Attitude`, `overlay::Overlay`, `labels`, `link::Link` und `warnings::Warnings` mit `draw`; `overlay` und `labels` haben zusätzlich `background`.

## Schnittstelle
```rust
pub struct Renderer { … }
impl Renderer {
    /// C: osdElementsInit
    pub fn new(framerate_hz: u16) -> Self;
    /// Liste der sichtbaren Elemente neu aufbauen. `positions` ist `OsdElementConfig::item_pos`. C: osdAddActiveElements
    pub fn set_active(&mut self, positions: &[u16; item::COUNT], input: &Input);
    pub fn active(&self) -> &[u8];
    /// Zeichnet das nächste Element in den Zwischenspeicher. `false`: Das Bild ist fertig. C: osdDrawNextActiveElement
    pub fn draw_next(&mut self, screen: &mut dyn Screen, positions: &[u16; item::COUNT], input: &Input) -> bool;
    /// Ein Text wartet auf die Ausgabe. C: osdIsRenderPending
    pub fn pending(&self) -> bool;
    /// Gibt den Text aus. C: osdDisplayActiveElement
    pub fn display(&mut self, screen: &mut dyn Screen) -> bool;
    /// C: osdSyncBlink
    pub fn sync_blink(&mut self, now_us: u32);
    /// C: osdResetAlarms
    pub fn reset_alarms(&mut self);
    /// C: osdUpdateAlarms
    pub fn update_alarms(&mut self, input: &Input);
    pub fn blinks(&self, item: u8) -> bool;
    /// `true` seit der letzten Abfrage: sichtbaren Pieper ausschalten
    pub fn take_beeper_shown(&mut self) -> bool;
}
```

## Vorgaben
- Sichtbar ist ein Element, wenn in seiner Lage das Bit des gewählten OSD-Profils (`values.osd_profile`, ab 1) gesetzt ist. Lage, Darstellung und erweitertes x-Bit stehen in den Makros `OSD_X`, `OSD_Y`, `OSD_TYPE`.
- Der Hintergrund wird immer mitgezeichnet; eine eigene Hintergrundebene gibt es hier nicht.
- `e.cells` geht sofort an den Bildschirm, wie `osdDisplayWriteChar`, mit Stufe 0 und dem Blinkbit des Elements. `e.text` wartet bis `display`.
- `e.blink` nach dem Zeichnen übernehmen.
- Ein blinkendes Element trägt beim Schreiben immer 0x80. Ohne `device_blink` wird es ausserdem nicht gezeichnet, solange `blinkState` wahr ist, also in der ersten Hälfte jeder halben Sekunde.
- `displayExtended` ist immer falsch. Wegpunkte, Karte, Staurohr, Laser und Seriell-Text entfallen; Nummern ohne Zeichenfunktion werden übersprungen wie in C. `CORE_TEMPERATURE` und Rundenzeiten in die Liste aufnehmen, sie fehlen nur im Vergleichsbau.
- Hat ein Element nur einen Hintergrund, zählt `draw_next` es wie C in zwei Schritten.
- Höchstens 100 Einträge: Horizont, Beschleunigung und Zenit können doppelt vorkommen. `UP_DOWN_REFERENCE` und `TOTAL_FLIGHTS` stehen in C zweimal in der Liste; ist die Liste voll, verfällt der Rest.
- Zeitalarm in `update_alarms` wie F-077 in `u64`.
- Kein `unwrap`, keine Indizierung ohne Prüfung.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. `TestScreen` aus `common::osd` ist der Bildschirm für Rust mit 53 x 20 Zellen, `c_cells(&fc)` liefert die Zellen aus C zum Vergleich; in C zeichnen dieselben Funktionen auf den angemeldeten Bildschirm (`bf_screen_port()` liefert den Zeiger für `osdDrawNextActiveElement`), `fc.screen_cell(x, y)` liefert Zeichen und Attribut.
- 300 Bilder: vor jedem neue Einstellungen, neue zufällige Lage aller Elemente ausser 85 und 86 (x 0..52, y 0..19, Darstellung 0..3, Profilbits), `osdAddActiveElements` in C, `osdSyncBlink`, `osdUpdateAlarms`, dann Schritt für Schritt `osdDrawNextActiveElement` und `osdDisplayActiveElement`, bis C fertig ist; nach jedem Schritt Rückgabewerte gleich, am Ende alle Zellen gleich
- `active` gegen `osd_elements.c:activeOsdElementArray` und `activeOsdElementCount`
- `blinks` für alle Elemente gegen `c_blinks` nach jedem Bild
- einmal mit `useDeviceBlink` (Feld im C-Bildschirm nicht erreichbar: dann nur Rust, mit festen Erwartungen)
- Darstellung 3 der Koordinaten und den Videosenderkanal auslassen oder den Text wie in T-1342 aus C lesen

## Nicht im Umfang
- Ablauf über mehrere Aufgaben, Statistik nach dem Flug, Startbild (folgen), Bildschirmtreiber

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
