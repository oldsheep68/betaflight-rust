+++
id = "T-1554"
title = "Autopilot: Position halten und bremsen"
status = "done"
layer = "core"
depends = ["T-1552"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/ap_position.rs", "crates/bf-nav/tests/ap_position.rs"]
context = [
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:125-151",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:194-202",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:217-225",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:248-273",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:303-343",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:363-377",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:496-501",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:508-512",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:554-558",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:570-590",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:592-601",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:608-614",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:626-651",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:685-698",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:705-719",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:963-967",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1106-1113",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1115-1124",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1126-1182",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1184-1223",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1225-1334",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1336-1339",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1360-1413",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1439-1472",
  "crates/bf-nav/src/ap_yaw.rs:1-400~",
]

[[test]]
id = "T-1554-1"
level = "host"
command = 'cargo test -p bf-nav --test ap_position'
measure = 'Winkel und Rückgabe gegen autopilot_multirotor.c über 200 zufällige Flüge zu 1000 Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# Autopilot: Position halten und bremsen

## Ziel
Der Regler, der aus Position und Geschwindigkeit die Neigung berechnet: halten, bremsen, mit dem Knüppel verschieben, GPS Rescue folgen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

Ohne Flugplan ist `ap.navActive` immer `false`. Es bleiben vier Arten: SETTLED_HOLD, BRAKING, STICK_VELOCITY, RESCUE_VELOCITY. Alles mit `nav`, `seedFeedforward`, `buildupClamped` und `forceLevelPark` entfällt, ebenso `apStatusFlags` (nur Anzeige).

## Schnittstelle
```rust
/// Eingaben eines Durchlaufs
#[derive(Clone, Copy)] pub struct PosInputs<'a> {
    pub est: &'a Estimate, pub sh: &'a Shared, pub cfg: &'a AutopilotConfig,
    /// `task_interval_us(…, 10_000)`
    pub interval_us: u32,
    /// für `YawControl::update`
    pub yaw_reversed: bool, pub heading_valid: bool,
}
#[derive(Clone, Debug)] pub struct PositionControl { … }
impl PositionControl {
    /// C: der Teil für die Ebene in autopilotInit
    pub fn new(cfg: &AutopilotConfig) -> Self;
    /// Beginn. Der Aufrufer ruft danach `Position::enable_xy` und `YawControl::disable`. C: resetPositionControl
    pub fn reset(&mut self, est: &Estimate, cfg: &AutopilotConfig);
    /// C: initPositionHold
    pub fn init_hold(&mut self, est: &Estimate, cfg: &AutopilotConfig);
    /// C: positionControlReanchor
    pub fn reanchor(&mut self, est: &Estimate, cfg: &AutopilotConfig);
    /// C: setSticksActiveStatus
    pub fn set_sticks_active(&mut self, on: bool);
    /// Ost, Nord in cm/s. `abort`: Regler meldet Fehler. C: setTargetVelocity
    pub fn set_target_velocity(&mut self, ef: [f32; 2], abort: bool);
    /// C: pitchForwardOverride, isHeadingRecoveryActive
    pub fn set_pitch_forward(&mut self, on: bool);
    pub fn pitch_forward(&self) -> bool;
    /// `false`: kann nicht halten. C: positionControl
    pub fn update(&mut self, inp: &PosInputs, yaw: &mut YawControl) -> bool;
    /// Roll, Nick in Grad. C: autopilotAngle
    pub fn angle(&self) -> [f32; 2];
    /// Bei ausgefallenen Sensoren waagrecht stellen. C: in updatePosHold
    pub fn level(&mut self);
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `resetPositionControl` ruft in C `positionEstimatorEnableXY(true)`, **bevor** es die Position liest. War die Schätzung aus, setzt das die Schätzung auf 0. Der Aufrufer erledigt das vor `reset`; hier nur die übergebene Schätzung benutzen.
- `init_hold` löscht das Integral nicht, `reset` schon. `init_hold` setzt `targetVelocity` und `previousTargetVelocity` auf 0.
- Bei `XY_HOLD_PREVIOUS` bleiben Winkel und Gierregler unverändert, `ap.wasSticksActive` auch.
- `previousVelocity` wird in C geschrieben und nie gelesen: weglassen.
- Ein Durchlauf mit `XY_FENCE_TRIPPED`: beim ersten Mal neu ankern und `true`, danach waagrecht und `false`.
- `MAX(a, b)` und `MIN` wie die Makros in C, keine `f32::max` mit NaN-Regeln.
- Filter: `Pt3Filter::new(k)`, `set_k(k)`, `apply(x)` aus `bf_common::filter`. Nachstellen nur bei über 5 % Abweichung.
- `atan`, `sin`, `cos` hier mit `libm::sinf`/`cosf`. Kreuzprodukt: `Vector2::cross`, Ost ist `x`, Nord ist `y`. Achsen der Winkel: `AI_ROLL` 0, `AI_PITCH` 1.
- `sqrtf(x*x + y*y)` für `vector2Norm`: `Vector2::norm`.

## Tests
`common::boot`, `set_c_estimate`, `shared_to_c`, `set_interval`; C `positionControl() -> bool`, `autopilotAngle: [f32; 2]`. Die Schätzung erzeugt der Test selbst: Position und Geschwindigkeit laufen weich, dazu Sprünge.
- 200 Flüge zu 1000 Schritten mit zufälliger `AutopilotConfig` (auch `stopThreshold` 0 und 100, `velocityDragCoeff` 0 und 255), Abstand 5 bis 40 ms, Knüppel aktiv und losgelassen, Betriebsarten POS_HOLD und GPS_RESCUE mit `setTargetVelocity`
- Bremsen: Ende durch Stillstand, durch Umkehr, durch 1,2 s
- Zaun: Ausreisser von 0,9 s (alter Winkel bleibt), 1,1 s (neu ankern), zweimal 1,1 s (Fehler), 10 s ruhig dazwischen (wieder frei)
- Abbruch, Schätzung ungültig, Nase nach vorn (35°)
- Sättigung am grössten Winkel, `maxAngle` 0

## Nicht im Umfang
- Wann der Regler läuft (T-1558)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
