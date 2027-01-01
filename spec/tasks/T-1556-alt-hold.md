+++
id = "T-1556"
title = "Höhe halten"
status = "done"
layer = "core"
depends = ["T-1550"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/alt_hold.rs", "crates/bf-nav/tests/alt_hold.rs"]
context = [
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:51-61",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:78-83",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:85-92",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:94-109",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:111-149",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:153-165",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:167-204",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:206-216",
  "ref/betaflight/src/main/flight/alt_hold_multirotor.c:218-228",
  "crates/bf-config/src/gen_pg.rs:1723-1726",
  "crates/bf-nav/src/ap_altitude.rs:1-400~",
  "crates/bf-nav/src/input.rs:84-93",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
  "crates/bf-nav/tests/common/mod.rs:434-441",
  "crates/bf-nav/tests/common/mod.rs:391-394",
]

[[test]]
id = "T-1556-1"
level = "host"
command = 'cargo test -p bf-nav --test alt_hold'
measure = 'Zielhöhe und Gas gegen alt_hold_multirotor.c über 200 zufällige Flüge zu 1000 Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# Höhe halten

## Ziel
Die Betriebsart ALT HOLD: beim Einschalten die Höhe merken, mit dem Gasknüppel verschieben, im Failsafe landen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

Ohne Flugplan: `flightPlanNavIsLanding()` und `positionNavHasActiveTarget()` sind `false`, `emergencyDescentRateCmS` bleibt 0.

## Schnittstelle
```rust
#[derive(Clone, Copy)] pub struct AltHoldInputs<'a> {
    pub alt: AltInputs<'a>, pub sh: &'a Shared, pub cfg: &'a AltHoldConfig,
    /// C: calculateThrottleStatus() == THROTTLE_LOW
    pub throttle_low: bool,
    /// C: failsafePhase() == FAILSAFE_LANDING
    pub failsafe_landing: bool,
    /// `task_interval_us(…, 10_000)`
    pub interval_us: u32,
}
#[derive(Clone, Debug)] pub struct AltHold { … }
impl AltHold {
    /// C: altHoldInit
    pub fn new(cfg: &AltHoldConfig, est: &Estimate) -> Self;
    /// `updated`: `Position::take_update(Consumer::AltHold)`. C: altHoldUpdateCheck
    pub fn due(updated: bool, since_last_us: i32) -> bool;
    /// C: updateAltHold
    pub fn update(&mut self, inp: &AltHoldInputs, ctl: &mut AltitudeControl);
    /// C: isAltHoldActive
    pub fn active(&self) -> bool;
    pub fn target_cm(&self) -> f32;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `failsafeIsActive()` ist `sh.failsafe_active`, `rcCommand[THROTTLE]` ist `sh.rc_command[3]`.
- `deadband`, `allowStickAdjustment` und `maxClimbRate` merkt sich `new`; `climbRate` ungleich 0 prüft C dagegen bei jedem Durchlauf.
- Reihenfolge beim Einschalten: Regler zurücksetzen, Zielhöhe, dann Schwebegas merken. Beim Ausschalten: Regler zurücksetzen, Schwebegas löschen.
- `rcUsToThrottle` ist `bf_flight::shared::rc_us_to_throttle`.

## Tests
C: `updateAltHold(u32)`, `altHold.targetAltitudeCm` über `fc.read("altHold")` als `#[repr(C)] struct { bool, f32, f32, f32, f32, bool, f32 }`, Gas über `getAutopilotThrottle`. `calculateThrottleStatus` liest `rcData[3]` gegen `mincheck`.
- 200 Flüge zu 1000 Schritten: Ein und Aus, Gas 0 bis 1 mit allen Grenzen des Totbands, `deadband` 0, 20, 90, `climbRate` 0, 50, 200, `hoverThrottle` 0 und 1300, Failsafe aktiv, Failsafe-Landung
- Zielhöhe läuft dem Kopter höchstens eine Sekunde Steigrate davon
- `due` für 19 999 und 20 000 µs

## Nicht im Umfang
- Betriebsart einschalten

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
