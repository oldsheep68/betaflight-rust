+++
id = "T-1564"
title = "GPS Rescue: Ablauf"
status = "done"
layer = "core"
depends = ["T-1548", "T-1558", "T-1562"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/rescue.rs", "crates/bf-nav/tests/rescue.rs"]
context = [
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:151-163",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:580-714",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:728-748",
  "crates/bf-config/src/gen_pg.rs:1879-1893",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:592-601",
  "crates/bf-nav/src/rescue_state.rs:1-400~",
  "crates/bf-nav/src/rescue_checks.rs:1-80~",
  "crates/bf-nav/tests/common/mod.rs:237-243",
  "crates/bf-nav/tests/common/mod.rs:257-271",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
  "crates/bf-nav/tests/common/mod.rs:452-459",
  "crates/bf-nav/tests/common/mod.rs:463-475",
  "crates/bf-nav/tests/common/mod.rs:479-494",
  "crates/bf-nav/tests/common/mod.rs:501-506",
]

[[test]]
id = "T-1564-1"
level = "host"
command = 'cargo test -p bf-nav --test rescue'
measure = 'Phase, Ziele, Gas, Winkel und Gierrate gegen C über 60 simulierte Rettungen von Start bis Landung'
expect = 'bitgleich nach jedem Durchlauf'
verifies = ["REQ-NAV-002"]
+++

# GPS Rescue: Ablauf

## Ziel
Der ganze Ablauf: steigen, drehen, heimfliegen, absteigen, landen, entschärfen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

`ENABLE_RESCUE_PLAN` ist auf allen Boards 0: Es gilt der eigene Regler in `gps_rescue_multirotor.c`, nicht der Flugplan.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug)] pub struct GpsRescue { pub state: Rescue, … }
impl GpsRescue {
    /// C: gpsRescueInit
    pub fn new(cfg: &GpsRescueConfig, ap: &AutopilotConfig) -> Self;
    /// TASK_GPS_RESCUE, 100 Hz. `true`: jetzt entschärfen (Grund Failsafe) und ARMING_DISABLED_ARM_SWITCH setzen.
    /// C: gpsRescueUpdate
    pub fn update(&mut self, inp: &RescueInputs, ctl: &mut Controls) -> bool;
    /// C: gpsRescueIsAvailable, gpsRescueIsHeadingOK, gpsRescueIsOK, gpsRescueGetMaxAltitudeCm
    pub fn available(&self) -> bool;
    pub fn heading_ok(&self) -> bool;
    pub fn ok(&self) -> bool;
    pub fn max_altitude_cm(&self) -> f32;
}
/// `box_present`: BOXGPSRESCUE hat eine Bedingung. C: gpsRescueIsConfigured
pub fn configured(failsafe_procedure: u8, box_present: bool) -> bool;
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `r.disarm` zu Beginn jedes Durchlaufs löschen.
- `returnAltitudeLow` ist eine Variable in der Funktion, beginnt mit `true` und behält ihren Wert.
- In `Initialize` ruft C `updateAltitudeControl` auch im Zweig `DoNothing`, mit den alten Zielwerten.
- In `Initialize` ohne Startpunkt wird das Gas **nicht** neu gerechnet (`// C-COMPAT`).
- Der Wechsel der Phase wirkt erst im nächsten Durchlauf; `land()` beim Übergang vom Abstieg zur Landung läuft aber sofort.
- `EmergDescent` setzt nur die Zielgeschwindigkeit 0 mit Abbruch; `target_speed` bleibt stehen.
- `initPositionHold` ist `ctl.pos.init_hold(inp.alt.est, inp.alt.cfg)`.

## Tests
Gemeinsamer Ablauf je 10 ms auf beiden Seiten: `Flight::step`, Eingaben setzen, `positionUpdate`, `gpsRescueUpdate`, `updatePosHold`; Rust `Position::update`, `GpsRescue::update`, `PosHold::update`. Damit der Kopter wirklich heimfliegt, setzt der Test `Flight::target_velocity` aus der Zielgeschwindigkeit von C (`targetVelocity`) und aus `intent.target_altitude_vel`, die Gier folgt der Gierrate. Verglichen: Phase, Fehler, `intent`, Gas, `autopilotAngle`, Gierrate, `available`, `ok`, Entschärfen.
- 60 Rettungen: Start 0 bis 300 m entfernt, 0 bis 80 m hoch, `altitudeMode` 0 bis 2, zufällige `GpsRescueConfig`; mindestens 20 davon landen und entschärfen (im Test zählen und behaupten)
- Alle Phasen ausser `DoNothing` kommen vor (zählen und behaupten); `DoNothing` ist im Original unerreichbar (F-122)
- Kurs ungültig beim Start: Nase vorn, dann gültig; bleibt ungültig
- GPS-Ausfall für 2 s und für immer, Höhe ungültig, Empfang weg und da
- Betriebsart wird mitten im Flug ausgeschaltet und wieder eingeschaltet
- `configured` für alle Werte

## Nicht im Umfang
- Einbau in den Scheduler und in `bf-core`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
