+++
id = "T-1344"
title = "OSD: Warnungen"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/warnings.rs", "crates/bf-io/tests/osd_warnings.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_warnings.c:83-174",
  "ref/betaflight/src/main/osd/osd_warnings.c:174-397",
  "ref/betaflight/src/main/osd/osd_warnings.c:502-591",
  "ref/betaflight/src/main/osd/osd_elements.c:2048-2088",
  "ref/betaflight/src/main/fc/runtime_config.c:38-69",
  "ref/betaflight/src/main/fc/runtime_config.c:96-103",
  "crates/bf-io/src/osd/mod.rs:20-23",
  "crates/bf-io/src/osd/mod.rs:310-363",
  "crates/bf-io/src/osd/mod.rs:470-489",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1344-1"
level = "host"
command = 'cargo test -p bf-io --test osd_warnings'
measure = 'alle Warnungen gegen C für 20000 Zustände in zeitlicher Folge'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Warnungen

## Ziel
Wählt die wichtigste Warnung aus: Startsperre, Failsafe, Regler, Empfang, Akku, Rettung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// C: statische Variablen von renderOsdWarning
pub struct Warnings { … }
impl Warnings {
    pub fn new() -> Self;
    /// Text, Stufe und Blinken (`e.blink` ist immer `Some`). C: renderOsdWarning und SET_BLINK in osdElementWarnings.
    /// `true`: Der Aufrufer schaltet den sichtbaren Pieper aus. C: osdSetVisualBeeperState(false)
    pub fn draw(&mut self, e: &mut Element, input: &Input) -> bool;
}
impl Default for Warnings { … }
/// Mit `osd_craftname_msgs`: Inhalt für den Modellnamen. Ersetzt den Text in `e`, solange `blink_on` gilt oder keine
/// Warnung ansteht. C: zweiter Teil von osdElementWarnings
pub fn craft_name(e: &mut Element, input: &Input, blink_on: bool) -> Option<[u8; 15]>;
```

## Vorgaben
- Die Reihenfolge der Abfragen ist die Rangfolge. Wegpunkte (`ENABLE_FLIGHT_PLAN`) und Flächenmodelle (`USE_WING`) entfallen, `flightPlanNavIsRescueDescentActive()` ist falsch.
- `osdWarnGetState(OSD_WARNING_X)` ist `input.warns(warning::X)`.
- `cmpTimeUs(a, b)` ist `a.wrapping_sub(b) as i32`. Auch `cmpTimeUs(stats->armed_time, 5000000)` so rechnen.
- Startsperre: `input.data.arming_disable_flags`, Schalter `BOXARM` ist Nummer 0, `ARMING_DISABLED_ARM_SWITCH` ist Bit 29, `ARMING_DISABLED_LOAD` Bit 11; die Namen stehen in der Reihenfolge der Bits. `flag - 1` läuft bei 0 über: `wrapping_sub`.
- `DSHOT_BEACON_GUARD_DELAY_US` ist 1200000. `isMotorActive`: `values.motor[i] > values.motor_disarmed`.
- Regler: `checkEscAlarmConditions` und `buildEscWarningMessage` für beide Quellen. Über Draht: `input.data.esc.motors`, sonst `values.dshot` mit `active`. `data->rpm` ist `i16`, der Vergleich mit dem Alarm läuft in `float` über `EscData::rpm`. Es zählt `OSD_WARNINGS_MAX_SIZE` 31, `OSD_WARNINGS_PREFFERED_SIZE` 12.
- Der Startwinkel: `attitude` ist `i16`, die Differenz `i32`.
- Kerntemperatur und Chirp hat der C-Vergleichsbau nicht; trotzdem portieren.
- `craft_name`: `strncpy` mit 15 Zeichen, der Rest ist 0. `USE_RX_RSSI_DBM` ist an.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel; `c_element(&fc, item::WARNINGS, …)` ruft `osdElementWarnings` auf, `c_blinks` liefert das Blinken. `osd_craftname_msgs` ist dabei 0, für `craft_name` 1; den Namen liefert `fc.pg(47)` (erste 17 Bytes).
- 20000 Zustände. In den meisten nur ein bis drei Warnungen einschalten und die Ursachen selten setzen, sonst verdeckt die erste alle anderen; am Ende prüft der Test, dass jeder Text ausser Kerntemperatur und Chirp mindestens zehnmal vorkam
- Zeit läuft in Schritten von 1 bis 700 ms weiter (`fc.set_time` nach `random_scene`, danach `values(&fc)` neu lesen), damit die Startsperren wechseln; dazu ein Lauf über den Überlauf der Zeit
- `random_data` setzt `arming_disable_flags` nur bis Bit 26; die Bits 27 bis 29 und `BOXARM` (`boxes` Bit 0) setzt der Test selbst, vor `apply`
- Regler: alle Alarmarten einzeln und zusammen, vier Motoren mit allen drei Alarmen ergeben die mittige, lange und mit `+` gekürzte Form; acht Motoren ohne C
- ohne C, feste Texte: `CORE z:  45` mit Einheit (`z` ist `SYM_TEMPERATURE`), `CHIRP EXC FINISHED`, `CHIRP P 1/3 DONE`, `CHIRP 3/3 FINISHED`

## Nicht im Umfang
- Zeichnen und Blinken selbst (T-1346), Meldungen des Autopiloten

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
