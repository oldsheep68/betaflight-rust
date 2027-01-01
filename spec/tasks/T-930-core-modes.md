+++
id = "T-930"
title = "Verarbeitung eines Empfängerpakets, Teil 2: Betriebsarten"
status = "done"
layer = "core"
depends = ["T-925"]
requirements = ["REQ-ARM-001"]
targets = []
paths = ["crates/bf-core/src/modes.rs", "crates/bf-core/tests/modes.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-core/src/rc_modes.rs:pub",
  "crates/bf-core/src/rc_controls.rs:pub",
  "crates/bf-core/src/arm.rs:pub",
  "ref/betaflight/src/main/fc/core.c:1025-1135",
  "ref/betaflight/src/main/fc/core.c:1328-1412",
]

[[test]]
id = "T-930-1"
level = "host"
command = 'cargo test -p bf-core --test modes'
measure = '5000 Schritte gegen C, automatisches Entschärfen'
expect = 'bitgleich'
verifies = ["REQ-ARM-001"]
+++

# Verarbeitung eines Empfängerpakets, Teil 2: Betriebsarten

## Ziel
Der zweite Schritt: automatisches Entschärfen, Knüppelbefehle, ANGLE, HORIZON, Headfree und Zusatzfunktionen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct ModeProcess { … }                       // armedBeeperOn
/// Einflüsse der Betriebsarten auf den Rest
#[derive(Debug, Default, PartialEq)] pub struct ModeResult { pub attitude_fast: bool, pub headfree_offset: bool, pub silence_beeper: bool, pub anti_gravity: bool }
impl ModeProcess {
    pub fn new() -> Self;
    /// `sticks` läuft zwischen dem automatischen Entschärfen und `modes.update`, wie in C
    pub fn run<H: StickHost>(&mut self, sh: &mut Shared, cfg: &Config, now_us: u32, delta_us: i32, sticks: &mut Sticks, modes: &mut Modes, host: &mut H, disarm_at_us: &mut u32) -> ModeResult;
}
```

## Vorgaben
- Automatisches Entschärfen nur mit `MOTOR_STOP`, ohne 3D und ohne Airmode; bei Knüppel-Scharfschalten nach `auto_disarm_delay` Sekunden Gas unten.
- `autoDisarmDelayUs` ist `u32` aus `u8 * 1e6f`.
- ANGLE bei Box ANGLE oder aktivem Failsafe, nur mit Beschleunigungssensor. HORIZON nur ohne ANGLE.
- GPS Rescue, Höhen- und Positionshaltung, Autopilot, Start für Flächen: Betriebsart bleibt aus, Kommentar `// M3`.
- `PASSTHRU`, `HEADFREE` (nicht für FLYING_WING 8 und AIRPLANE 14; Nummern mit `mixer.h` prüfen), HEADADJ setzt die Bezugsrichtung.
- `attitude_fast`: Die Lageberechnung läuft dann mit der vollen Rate.
- `WAS_ARMED_WITH_PREARM` löschen, wenn PREARM aus ist.
- Verstellung im Flug (`processRcAdjustments`), Telemetrie-Umschaltung, VTX: entfallen hier, je ein Kommentar.
- Tests gegen C: `processRxModes(u32)` nach Setzen von `rcData`, Flags und `failsafeState.active`; 5000 Schritte über alle Schalterkombinationen aus `test_config()`; Vergleich `flightModeFlags`, `rcModeActivationMask`, `armingFlags`. Automatisches Entschärfen mit 0, 5 und 60 s.

## Nicht im Umfang
- Ausführung der Zusatzfunktionen

## Fertig wenn
- Alle Tests bestanden
