+++
id = "T-1558"
title = "Position halten: Einschalten, Sensoren, Knüppel"
status = "done"
layer = "core"
depends = ["T-1548", "T-1554"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/pos_hold.rs", "crates/bf-nav/tests/pos_hold.rs"]
context = [
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:48-55",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:59-62",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:64-72",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:74-90",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:91-101",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:103-160",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:162-165",
  "ref/betaflight/src/main/flight/pos_hold_multirotor.c:167-169",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:626-651",
  "crates/bf-config/src/gen_pg.rs:1733-1739",
  "crates/bf-nav/src/ap_position.rs:1-400~",
  "crates/bf-nav/src/estimator.rs:1-400~",
  "crates/bf-nav/tests/common/mod.rs:23-60",
  "crates/bf-nav/tests/common/mod.rs:64-71",
  "crates/bf-nav/tests/common/mod.rs:75-108",
  "crates/bf-nav/tests/common/mod.rs:237-243",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
]

[[test]]
id = "T-1558-1"
level = "host"
command = 'cargo test -p bf-nav --test pos_hold'
measure = 'Winkel, Gierrate und Zustand gegen pos_hold_multirotor.c über 100 simulierte Flüge zu 2000 Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# Position halten: Einschalten, Sensoren, Knüppel

## Ziel
Die Betriebsart POS HOLD und der Rahmen für GPS Rescue: ein- und ausschalten, Sensoren prüfen, nach Ausfall neu ankern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

## Schnittstelle
```rust
#[derive(Clone, Copy)] pub struct PosHoldInputs<'a> {
    pub nav: NavInputs<'a>, pub sh: &'a Shared, pub ap: &'a AutopilotConfig, pub cfg: &'a PosHoldConfig,
    /// `task_interval_us(…, 10_000)`
    pub interval_us: u32,
    pub yaw_reversed: bool, pub heading_valid: bool,
    /// C: sensors(SENSOR_OPTICALFLOW), ohne Rücksicht auf Ausfall
    pub flow_present: bool,
}
#[derive(Clone, Debug)] pub struct PosHold { … }
impl PosHold {
    /// C: posHoldInit
    pub fn new(cfg: &PosHoldConfig) -> Self;
    /// `updated`: `Position::take_update(Consumer::PosHold)`. C: posHoldUpdateCheck
    pub fn due(updated: bool, since_last_us: i32) -> bool;
    /// C: updatePosHold
    pub fn update(&mut self, inp: &PosHoldInputs, pos: &mut Position, ctl: &mut PositionControl, yaw: &mut YawControl);
    /// C: isAutopilotInControl, posHoldFailure
    pub fn in_control(&self) -> bool;
    pub fn failure(&self, sh: &Shared) -> bool;
    /// C: posHoldReady
    pub fn ready(&self, inp: &PosHoldInputs, pos: &Position) -> bool;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `resetPositionControl` in dieser Reihenfolge: `yaw.disable()`, `pos.enable_xy(gps)`, `ctl.reset(pos.estimate(), ap)`.
- `gpsRescueWasActive` ist eine Variable in der Funktion, sie beginnt mit `false`.
- `areSensorsOk` und `isControlOk` behalten beim Ausschalten ihren Wert. `areSensorsOk` beginnt mit `false`, darum ankert der erste Durchlauf zweimal (`reset`, dann `reanchor`), wie in C.
- Bei ausgefallenen Sensoren: `ctl.level()`, `yaw.disable()`, `ctl.update` nicht rufen.

## Tests
`common::Flight` mit C `positionUpdate`, dann `updatePosHold(u32)`; Rust ebenso. Achtung: `shared_to_c` nach `write_c` rufen. Gleich nach jedem Schritt: `autopilotAngle`, `autopilotGetYawRate`, `autopilotYawControlActive`, `isAutopilotInControl`, `posHoldFailure`, `posHoldReady`.
- 100 Flüge zu 2000 Schritten: POS_HOLD und GPS_RESCUE ein und aus (auch Wechsel ineinander), Knüppel um das Totband, Ausfall aller Sensoren für 3 s, Kurs ungültig, `positionSource` 0 bis 2, `failsafe_active`
- `due` für 19 999 und 20 000 µs

## Nicht im Umfang
- Ablauf von GPS Rescue

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
