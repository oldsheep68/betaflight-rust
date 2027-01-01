+++
id = "T-835"
title = "Mischer: Verteilung auf die Motoren, Drehzahlbegrenzung"
status = "done"
layer = "core"
depends = ["T-830"]
requirements = ["REQ-MIX-001"]
targets = []
paths = ["crates/bf-flight/src/mixer_adjust.rs", "crates/bf-flight/tests/mixer_adjust.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/mixer_init.rs:1-70~",
  "crates/bf-flight/src/mixer_throttle.rs:1-30~",
  "ref/betaflight/src/main/flight/mixer.c:417-455",
  "ref/betaflight/src/main/flight/mixer.c:467-533",
  "ref/betaflight/src/main/flight/mixer.c:571-691",
  "ref/betaflight/src/main/common/maths.h:60-90",
]

[[test]]
id = "T-835-1"
level = "host"
command = 'cargo test -p bf-flight --test mixer_adjust'
measure = 'alle vier Verteilungen und der Drehzahlbegrenzer bitgleich C, entschärft nie Gas'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001"]
+++

# Mischer: Verteilung auf die Motoren, Drehzahlbegrenzung

## Ziel
Die Regleranteile werden so mit dem Gas verrechnet, dass kein Motor über seine Grenzen läuft.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// mixerType_e: 0 LEGACY, 1 LINEAR, 2 DYNAMIC, 3 EZLANDING; andere wie 0
pub struct MixCtx<'a> { pub rt: &'a mut MixerRuntime, pub thr: &'a mut Throttle, pub sh: &'a mut Shared }
pub fn adjust(c: &mut MixCtx, mixer_type: u8, mix: &mut [f32; 8], mix_min: f32, mix_max: f32, airmode: bool);
/// `motor_out` = Ausgabewerte, `disarmed` = Werte im entschärften Zustand
pub fn apply_mix(c: &MixCtx, thrust_lin: &PidRuntime, dshot: bool, launch: bool, mix: &[f32; 8], disarmed: &[f32; 8], motor_out: &mut [f32; 8]);
pub fn throttle_limit(p: &ControlRateProfiles, rpm_limit_active: bool, throttle: f32) -> f32;
pub struct RpmLimiter { prev_error: f32 }
impl RpmLimiter { pub fn apply(&mut self, c: &mut MixCtx, maxcheck: u16, kv: u16, battery_voltage: u16, saturated: bool, pid_dt: f32); }
```

## Vorgaben
- `launch` wählt `rt.launch` statt `rt.current`.
- `FLT_MIN` ist die kleinste **positive** Zahl (`f32::MIN_POSITIVE`), nicht `f32::MIN`. Darum ist `maxMotor` nie negativ. So übernehmen, Kommentar `C-COMPAT(F-018)`.
- `sh.motor_mix_range` ist `motorMixRange`; `EZLANDING` verändert es, die anderen nicht.
- `ezLandFactor` kann 0 sein: `1.0 / 0.0` ist unendlich, wie C.
- GPS-Geschwindigkeit ist bis M3 immer 0. Dreiachser-Korrektur (`mixerTricopterMotorCorrection`) und `USE_WING` entfallen.
- Nicht scharf: Ausgabe ist immer `disarmed`, gleich was gerechnet wurde. Das ist die Sicherung gegen anlaufende Motoren; eigener Test mit 10000 Zufallsfällen.
- Failsafe aktiv: Werte unter `range_min` werden `disarm`.
- Tests gegen C: `applyMixerAdjustment…(*mut f32, …)`, `applyMixToMotors(*const f32, *const u8)` (zweiter Zeiger: selbst angelegtes Feld aus 8 `CustomMotorMixer`), `applyThrottleLimit(f32) -> f32`, `applyRpmLimiter(*mut u8)` mit `dshotRpmAverage` (`f32`). `throttle` und `motorMixRange` vorher setzen und nachher vergleichen. Je Art 20000 Zufallsfälle, Airmode ein und aus, 4 und 8 Motoren.

## Nicht im Umfang
- Zusammenbau (T-840), Servos

## Fertig wenn
- Alle Tests bestanden
