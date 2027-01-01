+++
id = "T-1552"
title = "Autopilot: Kurs halten"
status = "done"
layer = "core"
depends = ["T-1550"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/ap_yaw.rs", "crates/bf-nav/tests/ap_yaw.rs"]
context = [
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:153-157",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:204-212",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:735-738",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:740-761",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:808-915",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:942-951",
  "crates/bf-config/src/gen_pg.rs:1749-1812",
  "crates/bf-flight/src/shared.rs:58-71",
  "crates/bf-nav/src/input.rs:84-93",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
  "crates/bf-nav/tests/common/mod.rs:391-394",
]

[[test]]
id = "T-1552-1"
level = "host"
command = 'cargo test -p bf-nav --test ap_yaw'
measure = 'Gierrate gegen autopilot_multirotor.c über 300 zufällige Folgen zu 300 Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# Autopilot: Kurs halten

## Ziel
Der Kopter hält oder dreht auf einen Kurs, für Position halten, MAG und GPS Rescue.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

Ohne Flugplan ist `ap.navActive` immer `false`, `apYawRateLimitDps` immer 0 und `apNavHeadingOverrideValid` immer `false`: Diese Zweige und `courseHeadingDeg`, `bearingToTargetDeg` entfallen.

## Schnittstelle
```rust
#[derive(Clone, Debug)] pub struct YawControl { … }
impl YawControl {
    /// C: yawKp aus autopilotInit
    pub fn new(cfg: &AutopilotConfig) -> Self;
    /// Zielkurs von GPS Rescue. C: autopilotSetYawTarget
    pub fn set_target(&mut self, heading_deg: f32);
    /// C: disableYawControl, autopilotDisableYawControl
    pub fn disable(&mut self);
    /// `reversed`: RcControlsConfig::yaw_control_reversed, `heading_valid`: imuIsHeadingValid(). C: updateYawControl
    pub fn update(&mut self, dt: f32, sh: &Shared, cfg: &AutopilotConfig, reversed: bool, heading_valid: bool);
    /// TASK_MAGHOLD, `interval_us` von `task_interval_us(…, 10_000)`. C: updateHeadingHold
    pub fn heading_hold(&mut self, interval_us: u32, sh: &Shared, cfg: &AutopilotConfig, reversed: bool, heading_valid: bool);
    /// Grad/s. C: autopilotGetYawRate
    pub fn rate(&self) -> f32;
    /// C: autopilotYawControlActive
    pub fn active(&self, sh: &Shared) -> bool;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `disable` löscht Rate, Anlauf und gemerkten Kurs, nicht das Ziel von GPS Rescue.
- `attitude.values.yaw * 0.1f`: `f32::from(sh.attitude[2]) * 0.1`.
- `AUTOPILOT` bleibt in den Abfragen stehen, auch wenn die Betriebsart ohne Flugplan nie vorkommt.
- `GET_DIRECTION(reversed)`: −1 oder 1, als `f32` multipliziert.
- `rcUsSpanToNorm` ist `bf_flight::shared::rc_us_span_to_norm`.

## Tests
C: `fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")`, der Zeiger ist `fc.addr("position_estimator.c:estimate")`; `updateHeadingHold(u32)` mit `set_interval`. Werte: `apYawRateDps`, `apYawActive`, `apYawHoldHeadingValid`, `apYawHoldHeadingDeg`, `autopilotYawControlActive`.
- 300 Folgen zu 300 Schritten: Kurs wandert über 0/360°, Betriebsarten wechseln (MAG, POS_HOLD, GPS_RESCUE, keine), Gierknüppel um `stickDeadband`, scharf und entschärft, Kurs gültig und ungültig, Drehrichtung umgekehrt, `maxYawRate` 0 bis 255
- Kurswinkel genau 180° daneben
- `active` nach Wechsel der Betriebsart ohne neuen Durchlauf

## Nicht im Umfang
- Einsetzen der Rate in den Sollwert (`rc.c`)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
