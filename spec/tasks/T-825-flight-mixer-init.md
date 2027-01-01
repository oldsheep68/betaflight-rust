+++
id = "T-825"
title = "Mischer: Aufbau und Profilwerte"
status = "done"
layer = "core"
depends = ["T-823"]
requirements = ["REQ-MIX-001"]
targets = []
paths = ["crates/bf-flight/src/mixer_init.rs", "crates/bf-flight/tests/mixer_init.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/flight/mixer_init.c:285-401",
  "ref/betaflight/src/main/flight/mixer_init.c:409-419",
  "ref/betaflight/src/main/flight/mixer_init.c:424-469",
  "ref/betaflight/src/main/flight/mixer_init.c:484-503",
  "ref/betaflight/src/main/flight/mixer_init.c:518-530",
  "crates/bf-flight/src/motor_range.rs:1-30~",
  "crates/bf-config/src/gen_pg.rs:2071-2084",
  "crates/bf-config/src/gen_pg.rs:1231-1236",
  "crates/bf-config/src/gen_tables.rs:1-12",
]

[[test]]
id = "T-825-1"
level = "host"
command = 'cargo test -p bf-flight --test mixer_init'
measure = '28 Mischerarten und Profilwerte gleich C'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001"]
+++

# Mischer: Aufbau und Profilwerte

## Ziel
Aus Mischerart und Profil entstehen Motoranzahl, Mischtabelle und Grenzwerte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct MixerSetup<'a> { pub mixer: &'a MixerConfig, pub motor: &'a MotorConfig, pub flight3d: &'a Flight3DConfig, pub profile: &'a PidProfiles,
    pub custom: &'a [CustomMotorMixer; 8], pub features: u32, pub pid_dt: f32, pub vbat_warning: u16, pub battery_voltage: u16 }
/// Felder wie `mixerRuntime_t`, in snake_case, alle `pub`.
pub struct MixerRuntime { pub motor_count: usize, pub current: [CustomMotorMixer; 8], pub launch: [CustomMotorMixer; 8], pub ends: MotorEndpoints, … }
impl MixerRuntime {
    pub fn new(s: &MixerSetup) -> Self;                 // mixerInit, danach mixerInitProfile
    pub fn set_profile(&mut self, s: &MixerSetup);      // Profilwechsel: initEscEndpoints + mixerInitProfile
    pub fn reset_rpm_limiter(&mut self, kv: u16, battery_voltage: u16);
}
/// CLI `mixer load`: füllt die eigene Tabelle
pub fn load_mix(mode_index: usize, custom: &mut [CustomMotorMixer; 8]);
```

## Vorgaben
- Tabellen in `bf_config::gen_tables::MIXERS`; Index ist `mixerMode` (3 = QUADX). Element: `Mixer { motor_count: u8, use_servo: bool, motors: &[MotorMix { throttle, roll, pitch, yaw }] }`. Index ausserhalb: 0 Motoren.
- Arten mit eigener Tabelle: CUSTOM 23, CUSTOM_AIRPLANE 24, CUSTOM_TRI 25. Eine Zeile mit `throttle == 0` beendet die Liste.
- `useDshotTelemetry` ist `dev_useDshotTelemetry != 0` und DShot-Protokoll. Nur dann wirkt `dyn_idle_min_rpm`, und `motorOutputLow` wird dann 48 (ausser bei 3D).
- Reihenfolge beim Start: `mixerInit` setzt die Grenzen, danach überschreibt `mixerInitProfile` das `motorOutputLow`.
- `CELL_VOLTAGE_FULL_CV` = 420. `RPM_LIMIT_ACTIVE` ist `mixerConfig()->rpm_limit != 0`. `motorEstimateMaxRpm` = `estimate_max_rpm`.
- `mixerTricopterInit` entfällt (Servos folgen später); Dreiachser-Tabellen trotzdem laden.
- Tests gegen C: für alle Mischerarten 0..27 und mehrere Profile `fc.boot` und danach alle `mixerRuntime.*` aus `fc.field_names()` vergleichen. Beim Start ändert `boot` einzelne Einstellungen; Gruppen danach mit `fc.pg(…)` zurücklesen. `mixerLoadMix(i32, *mut CustomMotorMixer)` für alle Arten.

## Nicht im Umfang
- Mischen, Servos

## Fertig wenn
- Alle Tests bestanden
