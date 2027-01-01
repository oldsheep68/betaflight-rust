+++
id = "T-915"
title = "Bedingungen für das Scharfschalten"
status = "done"
layer = "core"
depends = ["T-900", "T-905"]
requirements = ["REQ-ARM-001"]
targets = []
paths = ["crates/bf-core/src/arming.rs", "crates/bf-core/tests/arming.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-flight/src/shared.rs:330-430",
  "crates/bf-config/src/gen_pg.rs:2443-2447",
  "ref/betaflight/src/main/fc/core.c:257-270",
  "ref/betaflight/src/main/fc/core.c:302-381",
  "crates/bf-core/src/rc_modes.rs:1-30~",
  "crates/bf-core/src/rc_controls.rs:1-20~",
]

[[test]]
id = "T-915-1"
level = "host"
command = 'cargo test -p bf-core --test arming'
measure = '2000 Folgen gegen C, jede Bedingung einzeln'
expect = 'gleiche Sperren'
verifies = ["REQ-ARM-001"]
+++

# Bedingungen für das Scharfschalten

## Ziel
Prüft fortlaufend, ob scharf geschaltet werden darf, und nennt jeden Hinderungsgrund.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct ArmingInputs<'a> {
    pub conditions: &'a Conditions, pub arming: &'a ArmingConfig, pub rx: &'a RxConfig, pub flight3d: &'a Flight3DConfig,
    pub now_ms: u32, pub grace_s: u8,                    // systemConfig()->powerOnArmingGraceTime
    pub dshot: bool, pub dshot_ready: bool,              // isMotorProtocolDshot, dshotStreamingCommandsAreEnabled
    pub dshot_telemetry_missing: bool, pub bitbang_error: bool, pub motor_protocol_ok: bool,
    pub upright: bool, pub gyro_calibrating: bool, pub acc_calibrating: bool, pub acc_calibrated: bool,
    pub launch_angle_limit: u8, pub osd_needs_acc: bool, pub failsafe_gps_rescue: bool,
    pub using_sticks: bool, pub user_disarm_requested: bool,
}
#[derive(Default)] pub struct ArmingStatus { … }          // hadRx
/// Was der Aufrufer tun muss
#[derive(Default, Debug, PartialEq)] pub struct ArmingActions { pub crash_flip_reverted: CrashFlipRevert, pub clear_user_disarm: bool, pub warn_led: bool }
#[derive(Default, Debug, PartialEq)] pub enum CrashFlipRevert { #[default] No, Disarmed, SpinNormal }
impl ArmingStatus { pub fn update(&mut self, sh: &mut Shared, inp: &ArmingInputs, crashflip_auto_rearm: bool) -> ArmingActions; }
```

## Vorgaben
- Reihenfolge der Prüfungen wie C; die Sperren stehen in `shared::disable`. `ignoreGyro` und `ignoreThrottle` lesen die bis dahin gesammelten Sperren.
- `ARM_SWITCH` bleibt, bis der Schalter aus ist, auch wenn der Grund wegfällt.
- `RUNAWAY_TAKEOFF` und `CRASH_DETECTED` löscht nur der ausgeschaltete ARM-Schalter.
- `MOTOR_PROTOCOL` und `PARALYZE` werden gesetzt und nie gelöscht.
- GPS Rescue ist auf dem F405 eingebaut, aber hier noch nicht portiert: `gpsRescueIsConfigured()` gilt als falsch, die Sperren GPS und RESC bleiben unberührt.
- `LOAD` (Zeitüberschreitung des Taktgebers) kommt mit dem Hardwareteil; Kommentar an der Stelle.
- Kalibrierung von Barometer und Magnetsensor gilt als erledigt.
- Scharf und Crashflip-Schalter aus: ohne `crashflip_auto_rearm` Sperre `CRASHFLIP` und `sh.disarm(CrashFlip)`, sonst `sh.crash_flip = false` und Drehrichtung normal.
- Tests gegen C: `updateArmingStatus()` nach Setzen von `rcModeActivationMask`, `rcData`, `rxSignalReceived` (`bool`), `enabledSensors`, `attitude`, `armingFlags`, `crashFlipModeActive`; Folgen mit je 30 Schritten aus 2000 zufälligen Startlagen. Vergleich `armingDisableFlags`, `armingFlags`. Eingaben, die das Orakel nicht verändern kann (Kalibrierung, Telemetrie), mit eigenen Tabellentests: jede Bedingung einmal wahr und einmal falsch.

## Nicht im Umfang
- Scharfschalten selbst (T-920)

## Fertig wenn
- Alle Tests bestanden
