+++
id = "T-1560"
title = "GPS Rescue: Zustand, Messwerte, Zielwerte"
status = "done"
layer = "core"
depends = ["T-1550", "T-1552", "T-1554"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/rescue_state.rs", "crates/bf-nav/tests/rescue_state.rs"]
context = [
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:58-123",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:125-132",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:138-148",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:163-174",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:176-211",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:214-236",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:236-246",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:248-253",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:255-259",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:283-291",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:488-497",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:499-504",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:506-510",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:512-524",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:527-537",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:539-569",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:572-577",
  "crates/bf-config/src/gen_pg.rs:1879-1893",
  "crates/bf-nav/src/ap_altitude.rs:1-400~",
  "crates/bf-nav/src/ap_yaw.rs:1-400~",
  "crates/bf-nav/src/ap_position.rs:1-400~",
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
id = "T-1560-1"
level = "host"
command = 'cargo test -p bf-nav --test rescue_state'
measure = 'Zustand gegen gps_rescue_multirotor.c nach 100 000 zufälligen Aufrufen der einzelnen Funktionen'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# GPS Rescue: Zustand, Messwerte, Zielwerte

## Ziel
Der Zustand von GPS Rescue und die Bausteine, aus denen der Ablauf besteht: Entfernung und Kurs nach Hause, Rückkehrhöhe, Geschwindigkeit, Sinkrate.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

`ENABLE_RESCUE_PLAN` ist auf allen Boards 0: Es gilt der eigene Regler in `gps_rescue_multirotor.c`, nicht der Flugplan.

## Schnittstelle
Alle Felder sind öffentlich; T-1562 und T-1564 arbeiten darauf.
```rust
#[repr(u8)] #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase { #[default] Idle = 0, Initialize, AttainAlt, PitchForward, Rotate, FlyHome, Descent, Landing, EmergDescent, DoNothing }
#[repr(u8)] #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Failure { #[default] Healthy = 0, Flyaway, GpsLost, LowSats, CrashflipDetected, Stalled, TooClose, NoHomePoint, NoAltitude, NoHeading }

/// Eingaben eines Durchlaufs, 100 Hz
#[derive(Clone, Copy)] pub struct RescueInputs<'a> {
    pub alt: AltInputs<'a>, pub sh: &'a Shared, pub cfg: &'a GpsRescueConfig,
    /// `Position::altitude_cm()`. C: getAltitudeCm()
    pub filtered_altitude_cm: f32,
    /// C: gpsIsHealthy(), imuIsHeadingValid(), STATE(GPS_FIX), STATE(GPS_FIX_HOME), gpsSol.numSat
    pub gps_healthy: bool, pub heading_valid: bool, pub gps_fix: bool, pub gps_fix_home: bool, pub num_sat: u8,
    /// C: crashRecoveryModeActive()
    pub crash_recovery: bool,
    /// C: gpsConfig()->gps_set_home_point_once
    pub home_point_once: bool,
}
/// Die Regler, die GPS Rescue bedient
pub struct Controls<'a> { pub alt: &'a mut AltitudeControl, pub pos: &'a mut PositionControl, pub yaw: &'a mut YawControl }

/// C: rescueSensorData_s ohne newGpsData und currentSpeedCmS (nur Anzeige)
#[derive(Clone, Copy, Debug, Default)] pub struct Sensor {
    pub gps_healthy: bool, pub heading_ok: bool, pub xy_available: bool,
    pub heading_deg: f32, pub error_angle_deg: f32, pub distance_cm: f32,
    /// Ost, Nord
    pub position: [f32; 2], pub altitude_cm: f32,
}
/// C: rescueIntent_s
#[derive(Clone, Copy, Debug, Default)] pub struct Intent {
    pub max_altitude_cm: f32, pub return_altitude_cm: f32, pub target_altitude_cm: f32, pub target_altitude_vel: f32,
    pub descent_distance_cm: f32, pub seconds_failing: i8, pub landing_altitude_cm: f32, pub yaw_attenuator: f32,
    pub target_heading_deg: f32, pub xy_start_ramp_gain: f32, pub xy_start_ramp: f32, pub target_speed: f32, pub initial_climb_cm: f32,
}
#[derive(Clone, Copy, Debug)] pub struct Rescue {
    pub phase: Phase, pub failure: Failure, pub sensor: Sensor, pub intent: Intent,
    /// C: isAvailable, isOK
    pub available: bool, pub ok: bool,
    /// In diesem Durchlauf wurde entschärft; der Aufrufer führt es aus
    pub disarm: bool,
}
impl Rescue {
    /// C: gpsRescueInit
    pub fn new(cfg: &GpsRescueConfig, ap: &AutopilotConfig) -> Self;
    /// C: sensorUpdate
    pub fn update_sensors(&mut self, inp: &RescueInputs);
    /// C: checkGPSRescueIsAvailable
    pub fn update_available(&mut self, inp: &RescueInputs);
    /// C: updateMaxAltitude. Nach `disarm` gilt der Kopter als entschärft.
    pub fn update_max_altitude(&mut self, inp: &RescueInputs);
    /// C: rescueStop
    pub fn stop(&mut self, pos: &mut PositionControl);
    /// C: initRescueValues
    pub fn init_values(&mut self, inp: &RescueInputs, ctl: &mut Controls);
    /// C: descendIfNeeded
    pub fn descend_if_needed(&mut self) -> bool;
    /// C: updateYawStartupAttenuator, updateVelocityStartupAttenuator
    pub fn ramp_yaw(&mut self);
    pub fn ramp_speed(&mut self);
    /// C: controlYaw, controlVelocity, clearTargetVelocity, updateTargetSpeed
    pub fn control_yaw(&self, yaw: &mut YawControl);
    pub fn control_velocity(&self, pos: &mut PositionControl);
    pub fn clear_velocity(&mut self, pos: &mut PositionControl);
    pub fn update_speed(&mut self, cfg: &GpsRescueConfig);
    /// C: updateAltitudeControl mit controlAltitude
    pub fn control_altitude(&mut self, inp: &RescueInputs, alt: &mut AltitudeControl);
    /// C: descend, land
    pub fn descend(&mut self, cfg: &GpsRescueConfig);
    pub fn land(&mut self, inp: &RescueInputs, alt: &mut AltitudeControl);
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- Position und Höhe kommen aus `inp.alt.est`. Ist `valid_xy` falsch, bleibt die letzte Position stehen, Entfernung und Kurs werden trotzdem neu gerechnet.
- `DECIDEGREES_TO_DEGREES(yaw)` ist eine **Ganzzahldivision** durch 10, erst danach `f32` (`// C-COMPAT`).
- `RADIANS_TO_DEGREES(x)` ist `x * 57.2957795`. Der Zielkurs bleibt innerhalb von 30 cm unverändert.
- `gpsRescueTaskIntervalSeconds` als `1.0f32 / 100.0`, die Zeit in µs ist 10 000 (fest, nicht gemessen).
- `returnAltitudeM * 100.0f` und die übrigen `u16`: erst `f32::from`, dann rechnen. `fminf`, `fmaxf` mit `libm`.
- `altitudeMode` 0 = Höchstwert, 1 = fest, 2 = aktuelle Höhe; jeder andere Wert wie 0.
- `controlVelocity` rechnet mit `-scale` je Achse; unter 1 cm Entfernung 0.
- `Rescue` startet mit `available`, `ok` und `heading_ok` auf `true`, wie C.

## Tests
C-Funktionen einzeln über `fc.func::<extern "C" fn()>("gps_rescue_multirotor.c:…")`, Zustand mit `common::c_rescue` lesen und mit `fc.write("rescueState", …)` vorgeben.
- Je Funktion zufällige Zustände: Position ±200 000 cm und 0 bis 100 cm um den Startpunkt, Höhe −500 bis 20 000 cm, Gier 0 bis 3599
- `init_values` für `altitudeMode` 0 bis 3, `minStartDistM` knapp darunter und darüber, Landehöhe über der Rückkehrhöhe
- `new` mit `groundSpeedCmS` 0
- `valid_xy` fällt aus, `gps_set_home_point_once` an und aus, entschärft
- Geschwindigkeit an der Grenze von 150 cm; Sinkrate bei 1000 und 5000 cm
- Nach jedem Aufruf der ganze `rescueState` ausser den weggelassenen Feldern, dazu `apExternalYawTargetDeg`, `targetVelocity`, Gas

## Nicht im Umfang
- Wechsel der Phasen (T-1564), Abbrüche (T-1562)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
