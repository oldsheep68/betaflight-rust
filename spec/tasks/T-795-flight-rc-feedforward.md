+++
id = "T-795"
title = "Vorsteuerung und Sollraten je Paket"
status = "done"
layer = "core"
depends = ["T-780", "T-785", "T-790", "T-800"]
requirements = ["REQ-RC-001"]
targets = []
paths = ["crates/bf-flight/src/rc_feedforward.rs", "crates/bf-flight/tests/rc_feedforward.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/fc/rc.c:262-278",
  "ref/betaflight/src/main/fc/rc.c:380-389",
  "ref/betaflight/src/main/fc/rc.c:426-556",
  "ref/betaflight/src/main/fc/rc.c:635-704",
  "crates/bf-flight/src/rc_smoothing.rs:1-60~",
  "crates/bf-flight/src/rates.rs:1-30~",
]

[[test]]
id = "T-795-1"
level = "host"
command = 'cargo test -p bf-flight --test rc_feedforward'
measure = 'Sollraten und Vorsteuerung über 3000 Pakete gleich C'
expect = 'alle bestanden'
verifies = ["REQ-RC-001"]
+++

# Vorsteuerung und Sollraten je Paket

## Ziel
Bei jedem Empfängerpaket entstehen Sollraten und Vorsteuerung; im Reglertakt werden sie geglättet.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct RcProcessor { pub rate: RxRate, pub smoothing: RcSmoothing, pub curve: ThrottleCurve, … }
impl RcProcessor {
    /// `initRcProcessing`; schreibt sh.max_rc_rate
    pub fn new(rates: &ControlRateProfiles, rx: &RxConfig, ff: &FfParams, sh: &mut Shared) -> Self;
    /// nach Wechsel des Ratenprofils; Paketrate und Glättungszustand bleiben wie in C
    pub fn reinit(&mut self, rates: &ControlRateProfiles, rx: &RxConfig, ff: &FfParams, sh: &mut Shared);
    /// `processRcCommand`: jeder Reglertakt; `new_data` nur nach `update_rc_commands`
    pub fn process(&mut self, sh: &mut Shared, new_data: bool, rates: &ControlRateProfiles, rx: &RxConfig, ff: &FfParams, pid_dt: f32);
}
```

## Vorgaben
- `yawFromAutopilot` ist immer `false`, bis der Autopilot portiert ist. `USE_ADVANCED_TPA`, `USE_WING`: nicht vorhanden.
- `sh.rc_deflection_abs`, `sh.max_rc_deflection_abs` und `sh.max_rc_rate` schreibt dieses Modul; `sh.setpoint`, `sh.feedforward`, `sh.rc_deflection` schreibt `RcSmoothing::apply`.
- Der gleitende Mittelwert hat höchstens 4 Werte. `LaggedMovingAverage` aus `bf-common` leiht einen fremden Puffer; hier stattdessen eine eigene kleine Struktur mit `[f32; 4]` und demselben Verhalten: Solange der Puffer nicht voll ist, durch die Anzahl der Werte teilen.
- `feedforwardData` (Vorwerte je Achse) behält seinen Inhalt über `reinit`. `feedforwardYawHoldLpf` beginnt mit `k = 0`.
- Kamerawinkel: `lastFpvCamAngleDegrees` startet bei −1. Nur mit `fpvCamAngleDegrees != 0`, `BoxId::FpvAngleMix` und ohne Headfree.
- `rate_limit` ist `u16` je Achse.
- `initYawSpinRecovery` gehört zum Gyro; `sh.max_rc_rate[YAW]` steht dafür bereit.
- Tests gegen C: 3000 Pakete mit je 32 Reglertakten in zufälliger Bewegung mit Dopplern, für die Kombinationen Averaging 0..3, Transition 0/50, `interpolate` ein/aus (Empfänger CRSF oder SBUS), Kamerawinkel 0/30. In C je Paket `rcCommand` setzen, `isRxDataNew = 1`, `currentRxIntervalUs`, `currentRxRateHz` gleich wie in Rust, dann `processRcCommand`. Verglichen werden `rawSetpoint`, `feedforwardRaw`, `getSetpointRate(i32) -> f32`, `getFeedforward(i32) -> f32`, `getRcDeflection(i32) -> f32`, `maxRcDeflectionAbs`.

## Nicht im Umfang
- Autopilot, GPS Rescue

## Fertig wenn
- Alle Tests bestanden
