+++
id = "T-970"
title = "Regelkreis: alles zusammen am PC"
status = "done"
layer = "core"
depends = ["T-775", "T-795", "T-840", "T-930", "T-965"]
requirements = ["REQ-PID-001", "REQ-MOT-002"]
targets = []
paths = ["crates/bf-core/src/flight.rs", "crates/bf-core/tests/flight.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/pid.rs:pub",
  "crates/bf-flight/src/mixer.rs:pub",
  "crates/bf-flight/src/rc_feedforward.rs:pub",
  "crates/bf-flight/src/imu_update.rs:pub",
  "crates/bf-core/src/rx_process.rs:pub",
  "crates/bf-core/src/modes.rs:pub",
  "crates/bf-core/src/arm.rs:pub",
  "crates/bf-core/src/arming.rs:pub",
  "crates/bf-sensors/src/battery.rs:pub",
  "ref/betaflight/src/main/fc/core.c:1532-1625",
  "ref/betaflight/src/main/fc/tasks.c:213-262",
]

[[test]]
id = "T-970-1"
level = "host"
command = 'cargo test -p bf-core --test flight'
measure = 'Start, Scharfschalten, 2 s Gas, Entschärfen; Aufrufreihenfolge; Motorwerte plausibel'
expect = 'Motoren laufen nur scharf, Reihenfolge wie C'
verifies = ["REQ-PID-001", "REQ-MOT-002"]
+++

# Regelkreis: alles zusammen am PC

## Ziel
Eine Struktur hält alle Teile des Flugreglers und bietet die Schritte an, die der Taktgeber aufruft.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Flight { pub sh: Shared, pub attitude: Attitude, pub rc: RcProcessor, pub pid: Pid, pub mixer: Mixer, pub modes: Modes, pub sticks: Sticks, pub failsafe: Failsafe,
    pub arming: ArmingStatus, pub arm: ArmControl, pub signal: Signal, pub channels: Channels, pub link: Link, pub receiver: Receiver, pub battery: Battery, … }
/// Zustand der Umgebung je Aufruf
#[derive(Clone, Copy, Default)] pub struct Env { pub now_us: u32, pub now_ms: u32, pub rssi_adc: Option<u16>, pub gyro_calibrating: bool, pub acc_calibrating: bool, pub dshot_ready: bool, pub configurator: bool }
/// Aufträge an die Hardware
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Order { Arm(ArmEvent), Stick(StickCommand), AttitudeRate { fast: bool }, GyroDynLpf(f32), GyroCalibration { first_arm: bool } }
impl Flight {
    pub fn new(cfg: &Config, now_us: u32, looptime_us: u32, sensors: u32) -> Self;
    pub fn rx_byte(&mut self, now_us: u32, b: u8);
    /// `rxUpdateCheck`: ein Schritt nötig?
    pub fn rx_pending(&mut self, cfg: &Config, env: &Env) -> bool;
    /// ein Schritt der Empfängeraufgabe: Paket, Betriebsarten, Steuerwerte
    pub fn rx_step(&mut self, cfg: &Config, env: &Env, orders: &mut dyn FnMut(Order));
    pub fn attitude_step(&mut self, env: &Env, gyro_avg: [f32; 3], acc: &AccInput);
    pub fn failsafe_step(&mut self, cfg: &Config, env: &Env);                    // alle 10 ms
    /// `taskMainPidLoop`: liefert die Motorwerte
    pub fn pid_step(&mut self, cfg: &Config, env: &Env, gyro: [f32; 3], orders: &mut dyn FnMut(Order)) -> &[f32; 8];
    /// Panic, Fehler, Neustart: sofort Ruhewert
    pub fn emergency_stop(&mut self) -> &[f32; 8];
}
```

## Vorgaben
- Reihenfolge in `pid_step`: Gier bei Knüppel-Scharfschalten zurücksetzen (`subTaskRcCommand`), `rc.process`, `pid.run`, `arm.runaway_check`, `mixer.run`. Danach `arm.after_disarm`.
- `rx_step` hat drei Zustände wie `taskUpdateRxMain`: CHECK, MODES, UPDATE; je Aufruf genau einer. In UPDATE: `update_rc_commands` (merkt „neue Daten" für `rc.process`), dann `arming.update`.
- `StickHost` hier umsetzen: eine kleine Struktur mit geliehenen Feldern. `try_arm` ruft zuerst `arming.update`, dann `arm.try_arm`, wie C.
- `Shared` aus der Konfiguration füllen: Features (nur eingebaute), Sensoren, Akkuwerte.
- `new` für den Vergleich mit C wie `fc.boot`: Boot-Sperre gesetzt, Failsafe noch nicht überwacht.
- `isUsingSticksToArm`: keine ARM-Zeile **und** `enableStickArming`.
- `emergency_stop` darf nichts rechnen: nur entschärfen und Ruhewerte liefern.
- Struktur klein halten: Dieses Modul verbindet nur. Rechnungen gehören in die vorhandenen Module.
- `now_ms` ist `millis()` und kommt vom Aufrufer. Nie aus `now_us / 1000` berechnen: `micros()` läuft nach 71 Minuten über, das ergäbe einen Failsafe im Flug.
- Kein `Config` in `Flight` speichern; sie wird bei jedem Aufruf übergeben.

## Nicht im Umfang
- Vergleich mit C über ganze Flüge (T-980), Hardware

## Fertig wenn
- Alle Tests bestanden
