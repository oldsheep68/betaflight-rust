+++
id = "T-712"
title = "Vereinfachte Einstellung (Schieberegler)"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SET-001"]
targets = []
paths = ["crates/bf-config/src/simplified.rs", "crates/bf-config/tests/simplified.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:554-580",
  "ref/betaflight/src/main/config/simplified_tuning.c:30-133",
  "ref/betaflight/src/main/flight/pid.h:86-95",
]

[[test]]
id = "T-712-1"
level = "host"
command = 'cargo test -p bf-config --test simplified'
measure = '2000 Einstellungen der Schieberegler gegen C'
expect = 'gleich'
verifies = ["REQ-SET-001"]
+++

# Vereinfachte Einstellung (Schieberegler)

## Ziel
Die Schieberegler der App rechnen aus wenigen Werten die PID- und Filterwerte aus.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn apply(profile: &mut PidProfiles, gyro: &mut GyroConfig);        // applySimplifiedTuning
pub fn apply_pids(p: &mut PidProfiles);  pub fn apply_dterm(p: &mut PidProfiles);  pub fn apply_gyro(g: &mut GyroConfig);
pub fn disable(profile: &mut PidProfiles, gyro: &mut GyroConfig);
pub fn apply_all(cfg: &mut Config);                                    // applySimplifiedTuningAllProfiles
```

## Vorgaben
- `constrain` nimmt `int`: das Ergebnis der `f32`-Rechnung wird vorher zur Null hin abgeschnitten. Reihenfolge der Multiplikationen wie C.
- `simplified_pids_mode` ist die letzte Achse (1 = Roll und Nick, 2 = mit Gier); mehr als 2 kommt nur bei beschädigten Daten vor und wird wie 2 behandelt. 0 = aus.
- Der Vergleich mit `PID_ROLL_DEFAULT` usw. steht in `pid.h`. Gyro: `GYRO_LPF1_DYN_MIN_HZ_DEFAULT` 250, `…_MAX…` 500, `GYRO_LPF2_HZ_DEFAULT` 500, `DYN_LPF_MAX_HZ` 1000, `LPF_MAX_HZ` 1000.
- `apply_all`: für jedes Profil `apply` mit derselben Gyrogruppe.
- C-Seite: `applySimplifiedTuning(*mut PidProfiles, *mut GyroConfig)`; die Rust-Strukturen haben denselben Aufbau und können direkt übergeben werden.

## Nicht im Umfang
- MSP-Nachrichten und CLI-Befehl dazu

## Fertig wenn
- Alle Tests bestanden
