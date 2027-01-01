+++
id = "T-1332"
title = "OSD: Akku, Strom und Regler"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/power.rs", "crates/bf-io/tests/osd_power.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:899-916",
  "ref/betaflight/src/main/osd/osd_elements.c:1056-1064",
  "ref/betaflight/src/main/osd/osd_elements.c:1600-1610",
  "ref/betaflight/src/main/osd/osd_elements.c:1612-1630",
  "ref/betaflight/src/main/osd/osd_elements.c:1632-1720",
  "ref/betaflight/src/main/osd/osd_elements.c:1722-1745",
  "ref/betaflight/src/main/osd/osd_elements.c:1816-1819",
  "ref/betaflight/src/main/osd/osd_elements.c:1840-1857",
  "ref/betaflight/src/main/osd/osd_elements.c:1135-1159",
  "ref/betaflight/src/main/osd/osd_elements.c:1351-1366",
  "ref/betaflight/src/main/osd/osd_elements.c:1747-1765",
  "ref/betaflight/src/main/osd/osd_elements.c:329-342",
  "ref/betaflight/src/main/osd/osd_elements.c:309-322",
  "ref/betaflight/src/main/osd/osd_elements.c:324-327",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:470-489",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/src/data.rs:109-133",
  "crates/bf-io/src/data.rs:142-172",
  "crates/bf-io/src/data.rs:199-221",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1332-1"
level = "host"
command = 'cargo test -p bf-io --test osd_power'
measure = 'alle Elemente der Gruppe gegen C für 3000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Akku, Strom und Regler

## Ziel
Zeichnet Spannung, Strom, Verbrauch, Restzeit, Leistung und die Werte der Regler.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Merkt sich, was in C statische Variablen sind.
pub struct Power { … }
impl Power {
    /// `framerate_hz` aus den Einstellungen. C: pt1FilterInit in osdElementsInit
    pub fn new(framerate_hz: u16) -> Self;
    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    pub fn draw(&mut self, e: &mut Element, input: &Input);
}
```
Elemente: `AVG_CELL_VOLTAGE`, `CURRENT_DRAW`, `MAH_DRAWN`, `WATT_HOURS_DRAWN`, `MAIN_BATT_USAGE`, `MAIN_BATT_VOLTAGE`, `POWER`, `REMAINING_TIME_ESTIMATE`, `ESC_TMP`, `ESC_RPM`, `ESC_RPM_FREQ`, `EFFICIENCY`, `MOTOR_DIAG`.

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- Akku: `input.data.battery` mit `average_cell_voltage()` und `percentage_remaining()`; Zustand 0 gut, 1 Warnung, 2 kritisch, 3 nicht vorhanden. Alarm: `input.capacity_alarm()`.
- Regler: `FEATURE_ESC_SENSOR` ist `input.data.feature(1 << 27)`, Werte in `input.data.esc`, `erpmToRpm` ist `EscData::rpm`. DShot: `values.dshot`, `values.dshot_enabled`. Motorzahl: `input.data.motor_count`.
- `ESC_RPM` und `ESC_RPM_FREQ` zeigen je Aufruf einen Motor und teilen sich in C den Zähler `motor`.
- Reglertemperatur mit acht Motoren: Der Text endet nach 31 Zeichen (F-076), `Text` erledigt das.
- `OSD_BATTERY_PERCENT_WITH_SYMBOL` ist aus. `scaleRange` in `MOTOR_DIAG` bekommt die `float`-Werte als `int`.
- `EFFICIENCY`: `Pt1Filter` aus `bf_common::filter`, Grenzfrequenz `0.5`, Verstärkung wie `pt1FilterGain(0.5, 1.0 / framerate_hz)`. Der Filter läuft nur weiter, wenn gerechnet wird. `EFFICIENCY_MINIMUM_SPEED_CM_S` ist 100, `MOTOR_STOPPED_THRESHOLD_RPM` 1000.
- `(int)(float)` in der Restzeit sättigt in Rust; angezeigt werden in beiden Fällen 35:47. `0.1f * capacityAlarm` rechnet in `f32`, der Vergleich auch.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 3000 Zustände, jedes Element der Gruppe mit `kind` 0 bis 3, `ESC_RPM` und `ESC_RPM_FREQ` je viermal hintereinander
- In C den Filter mit `osdElementsInit(false)` auf die Bildrate der laufenden Einstellung setzen, wenn Rust `Power::new` aufruft; einmal je 100 Runden
- gezielt: Verbrauch 0, genau am Alarm, 10 Prozent davon, darüber; Kapazität 0; Strom -1, -999, -1000; Spannung 999 und 1000; alle Akkuzustände; `wh_drawn` knapp um 1
- acht Motoren mit Temperatur: Text hat 31 Zeichen, kein Vergleich mit C

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
