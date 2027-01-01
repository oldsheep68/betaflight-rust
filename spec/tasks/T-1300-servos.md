+++
id = "T-1300"
title = "Servos"
status = "done"
layer = "core"
depends = ["T-520"]
requirements = ["REQ-SRV-001"]
targets = []
paths = ["crates/bf-flight/src/servos.rs", "crates/bf-flight/tests/servos.rs"]
context = [
  "ref/betaflight/src/main/flight/servos.h:29-87",
  "ref/betaflight/src/main/flight/servos.c:121-575",
  "ref/betaflight/src/main/flight/servos.c:582-608",
  "crates/bf-config/src/gen_pg.rs:142-150",
  "crates/bf-config/src/gen_pg.rs:162-169",
  "crates/bf-config/src/gen_pg.rs:2483-2490",
  "crates/bf-flight/src/shared.rs:205-212",
  "crates/bf-flight/src/shared.rs:216-293",
  "crates/bf-flight/tests/servos.rs:1-66",
  "crates/bf-oracle-fc/tests/modules.rs:114-130",
]

[[test]]
id = "T-1300-1"
level = "host"
command = 'cargo test -p bf-flight --test servos'
measure = 'Servowerte und Ausgänge gegen C'
expect = 'gleich'
verifies = ["REQ-SRV-001"]
+++

# Servos

## Ziel
Berechnet die Stellung aller acht Servos und verteilt sie auf die Ausgänge.

## Kontext
**`crates/bf-flight/src/servos.rs` ist schon geschrieben und gegen das Original gelesen. Es fehlen die Tests.** `tests/servos.rs` ist nur eine Sonde ohne Prüfung: ersetzen, ihre Zugriffe auf C weiterverwenden. Vorgehen:
1. Sofort einen kleinen Vergleich schreiben und laufen lassen: Bauart 14, ein Durchgang, `servo` und `bf_servo_values()` gleich.
2. Danach Schritt für Schritt erweitern, nach jedem Schritt laufen lassen. Nicht alles am Stück planen.
3. `servos.rs` nur ändern, wenn ein Vergleich mit C abweicht.
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const MAX_SERVOS: usize = 8;
/// Werte von ausserhalb von `Shared`
#[derive(Clone, Copy, Debug)]
pub struct ServoInputs {
    pub motor0_us: f32,        // C: motorDeviceCount() ? motorConvertToExternal(motor[0]) : motor[0]
    pub channel_count: u8,     // C: rxRuntimeState.channelCount
}
pub struct Servos { … }        // servo[], Regeln, currentOutput[16], Filter, servoWritten
impl Servos {
    /// C: servosInit und servosFilterInit
    pub fn new(cfg: &Config, features: u32, looptime_us: u32) -> Self;
    pub fn in_use(&self) -> bool;                    // C: isMixerUsingServos
    pub fn load_custom(&mut self, cfg: &Config);     // C: loadCustomServoMixer
    /// Ein Durchgang; `out(ausgang, µs)` steht für servoWrite. C: writeServos
    pub fn write(&mut self, sh: &Shared, cfg: &Config, inp: &ServoInputs, out: &mut impl FnMut(u8, f32));
    pub fn values(&self) -> &[i16; 8];               // C: servo
}
/// Regeln einer Bauart in die eigenen Regeln übernehmen (CLI `smix load`). `false`: Bauart unbekannt. C: servoMixerLoadMix
pub fn load_mix(index: usize, custom: &mut [CustomServoMixers; 16]) -> bool;
```

## Vorgaben
- `USE_UNCOMMON_MIXERS` ist ein. Die Bauart steht in `MixerConfig.mixerMode`; `mixers[…].useServo` ist `MIXERS[mode].use_servo` aus `bf_config::gen_tables`. Unbekannte Bauart: keine Regeln, keine Panic.
- Ganzzahlen genau wie in C: `servo` ist `i16` und läuft über (`as i16`), `servo_width` ist `u16`, Zwischenwerte `i32`, Division schneidet zur 0 ab.
- Zuweisung von `float` an `int16_t` schneidet ab (`as i32 as i16`), `lrintf` rundet zur geraden Zahl.
- `constrain(x, lo, hi)` mit `lo > hi` darf nicht abbrechen: erst `x < lo` prüfen, dann `x > hi`. Nicht `clamp` benutzen.
- `C-COMPAT`: `load_mix` lässt `speed`, `min` und `max` alter Regeln stehen.
- `C-COMPAT`: `servoWritten` wird nie zurückgesetzt; Bauart und Funktionen ändern sich erst nach einem Neustart.
- Ausgänge ab Nummer 8 verwirft C in `servoWrite`; `out` trotzdem aufrufen, der Aufrufer prüft.
- `SERVO_TILT` ist Bit 5, `CHANNEL_FORWARDING` Bit 20, `3D` Bit 12 in `features`. Funktionen: BOXCAMSTAB 14, BOXSERVO1 20. `PID_SERVO_MIXER_SCALING` ist 0,7, `PWM_RANGE_MIDDLE` 1500, `AUX1` Kanal 4.
- `forwardFromChannel` ist in C vorzeichenbehaftet, der Vergleich läuft über `u8`: -1 ist „aus".

## Tests
`crates/bf-oracle-fc/tests/modules.rs` zeigt, wie der C-Code läuft (`Fc::full()`).
- Vor dem Lauf prüfen, dass `boot` die Konfiguration unverändert liess (`fc.pg(…)` für 42, 21, 52); sonst mit den Werten aus C rechnen
- alle Bauarten 1 bis 26, dazu die Funktionen SERVO_TILT, CHANNEL_FORWARDING und 3D einzeln und zusammen; Weiterleitung einzelner Servos
- je Aufbau 200 Durchgänge mit zufälligen `rcData` (-1..1, manchmal ausserhalb), `rcCommand`, `pidData`, `attitude`, `rcModeActivationMask`, `flightModeFlags` (PASSTHRU), `armingFlags`
- eigene Regeln mit `rate` -100 bis 100, `speed` 0 bis 255, `min` < `max`, `box` 0 bis 3; Servogrenzen 750 bis 2250
- Tiefpass 0, 5, 50 und 400 Hz
- nach jedem Durchgang `servo` und die acht Werte von `bf_servo_values()` gleich
- `motor0_us` in C: `motorDeviceCount()` und `motorConvertToExternal(motor[0])` aufrufen und übernehmen
- `load_mix` gegen `servoMixerLoadMix` für 0 bis 24, eigene Regeln danach aus PG 21

## Nicht im Umfang
- PWM am Pin, Zuordnung der Zeitgeber, CLI-Befehle `servo` und `smix`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-flight --all-targets -- -D warnings` ohne Meldung
