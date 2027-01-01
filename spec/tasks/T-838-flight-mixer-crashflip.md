+++
id = "T-838"
title = "Mischer: Crashflip"
status = "done"
layer = "core"
depends = ["T-830"]
requirements = ["REQ-MIX-001"]
targets = []
paths = ["crates/bf-flight/src/mixer_crashflip.rs", "crates/bf-flight/tests/mixer_crashflip.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/mixer_init.rs:1-70~",
  "crates/bf-flight/src/mixer_throttle.rs:1-30~",
  "ref/betaflight/src/main/flight/mixer.c:74-76",
  "ref/betaflight/src/main/flight/mixer.c:290-413",
]

[[test]]
id = "T-838-1"
level = "host"
command = 'cargo test -p bf-flight --test mixer_crashflip'
measure = 'Motorwerte über das Knüppelraster und eine Drehung bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001"]
+++

# Mischer: Crashflip

## Ziel
Liegt der Kopter auf dem Rücken, treiben die Knüppel einzelne Motoren an, bis er umkippt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct CrashFlip { … }        // isTiltAngleAtStartSet, tiltAngleAtStart, crashflipSuccess
impl CrashFlip {
    pub fn new() -> Self;
    /// `false`: nicht aktiv, Motoren unverändert
    pub fn apply(&mut self, rt: &MixerRuntime, thr: &Throttle, sh: &Shared, cfg: &MixerConfig, cos_tilt: f32, motor: &mut [f32; 8]) -> bool;
}
```

## Vorgaben
- `MixerConfig`-Felder: `yaw_motors_reversed`, `crashflip_motor_percent`, `crashflip_rate`.
- Vorzeichen: Ausschlag 0 gibt −1. Bei überwiegendem Gier zählen Roll und Nick nicht und umgekehrt.
- `sqrtf` über `libm::sqrtf`; `sqrtf(3.0f) / 2.0f` als Ausdruck rechnen, nicht als gerundete Zahl eintragen.
- Unter 2 % Antrieb bekommt der Motor den Wert `disarm`.
- Ohne Beschleunigungssensor gibt es keine Dämpfung über die Lage; `crashflip_rate == 0` schaltet beide Dämpfungen ab.
- Tests gegen C: `applyCrashFlipModeToMotors() -> bool`, C-Variablen `crashFlipModeActive` (`bool`), `rcDeflection`, `rcDeflectionAbs`, `rMat.m[2][2]`, `gyro.gyroADCf[i]`, `motor` (`[f32; 8]`). Raster über Roll, Nick, Gier in Schritten von 0,05 und eine Folge mit Drehung von −1 bis +1 der Neigung, danach Ausschalten und erneut Einschalten.

## Nicht im Umfang
- Freigabe des Crashflip-Modus (T-930)

## Fertig wenn
- Alle Tests bestanden
