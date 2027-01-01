+++
id = "T-905"
title = "Knüppelstellungen und Gasstellung"
status = "done"
layer = "core"
depends = ["T-900"]
requirements = ["REQ-ARM-001"]
targets = []
paths = ["crates/bf-core/src/rc_controls.rs", "crates/bf-core/tests/rc_controls.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-flight/src/shared.rs:330-430",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
  "ref/betaflight/src/main/fc/rc_controls.h:30-90",
  "ref/betaflight/src/main/fc/rc_controls.c:121-139",
  "ref/betaflight/src/main/fc/rc_controls.c:149-437",
  "ref/betaflight/src/main/fc/core.c:839-866",
]

[[test]]
id = "T-905-1"
level = "host"
command = 'cargo test -p bf-core --test rc_controls'
measure = 'Gasstellung über 20000 Fälle gegen C, jede Knüppelkombination, Haltezeiten'
expect = 'bitgleich'
verifies = ["REQ-ARM-001"]
+++

# Knüppelstellungen und Gasstellung

## Ziel
Erkennt, ob das Gas unten ist, und wertet Knüppelkombinationen am Boden aus.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn throttle_low(sh: &Shared, rx: &RxConfig, f3d: &Flight3DConfig) -> bool;
pub fn throttle_percent(sh: &Shared, rx: &RxConfig, f3d: &Flight3DConfig) -> i8;          // negativ im 3D-Rückwärtsbetrieb
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StickCommand { CalibrateGyro, InflightAccCalibration, PidProfile(u8), RateProfile(u8), Save, CalibrateAcc, CalibrateMag,
    Trim { roll: i8, pitch: i8 }, SaveTrim, VtxBand(i8), VtxChannel(i8), CameraKey { key: u8, hold_ms: u16 }, DisarmRepeatBeep }
/// Was die Auswertung vom Rest der Firmware braucht (T-925 setzt es um)
pub trait StickHost {
    fn try_arm(&mut self, sh: &mut Shared);
    fn trying_to_arm(&self) -> bool;
    fn reset_trying_to_arm(&mut self);
    fn reset_arming_disabled(&mut self);
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason);
    fn failsafe_receiving(&self) -> bool;
    fn command(&mut self, sh: &mut Shared, c: StickCommand);
}
pub struct Sticks { pub using_sticks_to_arm: bool, pub disarm_requested: bool, … }
impl Sticks {
    pub fn new(using_sticks_to_arm: bool) -> Self;
    /// `delta_us` = Abstand zum letzten Aufruf der Empfängeraufgabe
    pub fn process(&mut self, host: &mut impl StickHost, sh: &mut Shared, rx: &RxConfig, delta_us: i32, gyro_cal_on_first_arm: bool, profile_switch: bool);
}
```

## Vorgaben
- Kodierung der Knüppel (`THR_LO`, `YAW_HI` …) aus `rc_controls.h` als Konstanten übernehmen.
- `rcDelayMs` ist `i16` und addiert ganze Millisekunden je Aufruf: Bei 250 Hz zählen 4 ms, bei 1100 µs Abstand 1 ms.
- Entschärfen per Schalter erst beim vierten gleichen Aufruf (`rcDisarmTicks > 3`), nur bei gültigem Empfang oder aktivem Failsafe-Schalter.
- `disarm_requested` ist `disarmUserRequested`.
- `rcDisarmTicks` ist `u8`: beim Zählen `wrapping_add`.
- Dashboard und `cdcDeviceIsMayBeActive` entfallen. VTX- und Kamerabefehle nur melden.
- `calculateThrottlePercent` wandelt `f32` nach `i8`: abschneiden zur Null.
- Tests: `calculateThrottleStatus() -> u8` (0 = unten) und `calculateThrottlePercent() -> i8` gegen C über 20000 Fälle mit und ohne 3D. Die Auswertung mit einem eigenen `StickHost`, der alles aufzeichnet: je Kombination aus C-Quelltext ein Fall, dazu Haltezeiten 499/500 ms (Scharfschalten), 50/51 ms (übrige), Wiederholung nach 250 ms, vier Aufrufe beim Entschärfen. Für Scharf und Entschärft per Knüppel zusätzlich `armingFlags` gegen C (`processRcStickPositions`, Konfiguration ohne ARM-Zeile, `enableStickArming = 1`).

## Nicht im Umfang
- Ausführung der Befehle

## Fertig wenn
- Alle Tests bestanden
