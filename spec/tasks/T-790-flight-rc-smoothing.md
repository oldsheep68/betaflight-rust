+++
id = "T-790"
title = "Paketrate und Glättung der Knüppelwerte"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RC-001"]
targets = []
paths = ["crates/bf-flight/src/rc_smoothing.rs", "crates/bf-flight/tests/rc_smoothing.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/fc/rc.c:63-66",
  "ref/betaflight/src/main/fc/rc.c:280-323",
  "ref/betaflight/src/main/fc/rc.c:340-377",
  "ref/betaflight/src/main/fc/rc.c:392-422",
  "ref/betaflight/src/main/fc/rc.c:561-633",
  "ref/betaflight/src/main/fc/rc.c:884-898",
  "crates/bf-common/src/filter.rs:120-172",
  "ref/betaflight/src/main/common/maths.c:250-330",
]

[[test]]
id = "T-790-1"
level = "host"
command = 'cargo test -p bf-flight --test rc_smoothing'
measure = 'Paketrate, Grenzfrequenzen und geglättete Werte bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-RC-001"]
+++

# Paketrate und Glättung der Knüppelwerte

## Ziel
Die Stufen zwischen zwei Empfängerpaketen werden geglättet. Die Grenzfrequenz folgt der gemessenen Paketrate.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct RxRate { pub interval_us: u16, pub rate_hz: f32, pub valid: bool, pub smoothed_hz: f32, … }   // smoothed_hz startet bei 100
impl RxRate {
    pub fn new() -> Self;
    /// `frame_us` = Zeit des letzten Pakets vom Treiber, 0 = unbekannt
    pub fn update(&mut self, now_us: u32, receiving: bool, frame_us: u32);
    pub fn should_update_smoothing(&mut self, receiving: bool) -> bool;
}
pub struct RcSmoothing { pub setpoint_cutoff_hz: f32, pub throttle_cutoff_hz: f32, … }
impl RcSmoothing {
    pub fn new(rx: &RxConfig) -> Self;
    pub fn set_cutoffs(&mut self, smoothed_rx_hz: f32, pid_dt: f32);
    /// Bei jedem Reglertakt. `raw` ist nur bei neuen Daten gesetzt: Roll, Nick, Gier in °/s und Gas.
    pub fn apply(&mut self, sh: &mut Shared, raw: Option<[f32; 4]>, ff_raw: [f32; 3], deflection_raw: [f32; 3]);
}
```

## Vorgaben
- `RxConfig`-Felder: `rc_smoothing`, `rc_smoothing_setpoint_cutoff`, `rc_smoothing_throttle_cutoff`, `rc_smoothing_auto_factor_rpy`, `rc_smoothing_auto_factor_throttle` (alle `u8`).
- `apply` schreibt bei `rc_smoothing != 0` geglättete Werte nach `sh.setpoint`, `sh.rc_command[THROTTLE]`, `sh.feedforward`, `sh.rc_deflection`. Bei `rc_smoothing == 0` gibt `getSetpointRate` in C den Rohwert zurück: dann `raw`, `ff_raw` und `deflection_raw` direkt nach `sh` übernehmen, das Gas bleibt.
- `rxDataToSmooth` bleibt zwischen zwei Paketen stehen; das Filter läuft trotzdem jeden Takt weiter.
- `delta` ist vorzeichenbehaftet, `constrain` liefert 800..65500. `valid` nur, wenn nicht begrenzt wurde.
- Nach dem Verlust des Signals zählt `delta` ab dem letzten Paket bis jetzt weiter und `lastRxTimeUs` bleibt.
- `quickMedianFilter7` sortiert teilweise; das Ergebnis ist der Median der 7 Werte, die Reihenfolge der Quelle ist egal, weil auf einer Kopie gearbeitet wird. Das Original bleibt unverändert.
- Tests gegen C: `updateRcRefreshRate(u32, bool)` mit `rxRuntimeState.lastRcFrameTimeUs`; diese Zeit ist über CRSF-Rahmen oder durch Wert 0 einstellbar, siehe `CReceiver`. Paketraten 50, 150, 250, 500, 1000 Hz, ELRS-Muster 6,7/6,7/13,3 ms, Ratenwechsel, Aussetzer. Verglichen werden `currentRxIntervalUs` (`u16`), `isRxRateValid`, `smoothedRxRateHz`, Rückgabe von `shouldUpdateSmoothing`.
- Glättung: `processRcSmoothingFilter` mit `isRxDataNew`, `rawSetpoint`, `feedforwardRaw`, `rcDeflection` gesetzt; Vergleich mit `setpointRate`, `feedforwardSmoothed`, `rcDeflectionSmoothed`, `rcCommand[3]`; HORIZON ein und aus.

## Nicht im Umfang
- Vorsteuerung (T-795)

## Fertig wenn
- Alle Tests bestanden
