+++
id = "T-1730"
title = "Hauptschleife: Gyro, Filter, Regler, Empfänger und Lage im Scheduler"
status = "done"
layer = "core"
depends = ["T-230", "T-970", "T-985"]
requirements = ["REQ-MOT-002"]
targets = []
paths = ["crates/bf-core/src/fc.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/tests/fc.rs"]
context = [
  "crates/bf-core/src/sched/run.rs:36-85",
  "crates/bf-core/src/sched/mod.rs:58-115",
  "crates/bf-core/src/flight.rs:pub",
  "crates/bf-sensors/src/gyro.rs:pub",
  "crates/bf-sensors/src/acceleration.rs:pub",
  "crates/bf-msp/src/flight.rs:34-70",
  "crates/bf-core/tests/flight.rs:44-140",
  "ref/betaflight/src/main/fc/core.c:1560-1593",
  "ref/betaflight/src/main/fc/tasks.c:206-277",
]

[[test]]
id = "T-1730-1"
level = "host"
command = 'cargo test -p bf-core --test fc'
measure = 'Aufrufreihenfolge, Raten, Motorwerte gegen einen direkt getriebenen Regler, Fehlerfälle'
expect = 'alle bestanden'
verifies = ["REQ-MOT-002"]

[[test]]
id = "T-1730-2"
level = "host"
command = 'cargo clippy -p bf-core --all-targets -- -D warnings && cargo clippy -p bf-core --all-targets --features pilot-diag -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Hauptschleife: Gyro, Filter, Regler, Empfänger und Lage im Scheduler

## Ziel
Alle Teile sind einzeln fertig: Scheduler, Gyrofilter, Beschleunigung, Flugregler. Diese Aufgabe verbindet sie zu einem Kontext, den der Scheduler ohne Hardware am PC antreibt. Die Firmware benutzt ihn später unverändert.

## Kontext
`Scheduler::step` treibt den Kontext über Funktionszeiger und `SchedHooks`; `crates/bf-core/tests/sched_trace.rs` zeigt den Aufbau mit einer simulierten Uhr. `Flight` hat für jeden Task einen Schritt; `tests/flight.rs` zeigt die richtige Reihenfolge ohne Scheduler. `crates/bf-fw-stm32/src/sensors.rs` zeigt, wie `Gyro` und `Acceleration` aus der Konfiguration entstehen und gefüttert werden (nur ansehen, `bf-core` darf davon nicht abhängen).

## Schnittstelle
In `lib.rs` nur `pub mod fc;` ergänzen.
```rust
/// Messwerte eines Gyrotakts. `acc`: nur gesetzt, wenn neu
#[derive(Clone, Copy)]
pub struct Sample { pub gyro: [i16; 3], pub acc: Option<[i16; 3]> }

/// Was die Hauptschleife von der Hardware braucht
pub trait FcHw {
    /// Neuester Messwert, `None`: seit dem letzten Aufruf keiner. C: gyroUpdate
    fn sample(&mut self) -> Option<Sample>;
    fn gyro_sync(&self) -> GyroSync;
    /// Nächstes Byte des Empfängers mit Ankunftszeit
    fn rx_byte(&mut self) -> Option<(u8, u32)>;
    /// Ein Reglertakt ist fertig. C: writeMotors
    fn motors(&mut self, values: &[f32; 8]);
    /// Auftrag, den `Fc` nicht selbst erledigt (Töne, DShot-Befehle)
    fn order(&mut self, order: &Order);
    /// USB, MSP und Befehlszeile. C: taskHandleSerial
    fn serial(&mut self, view: &FlightView);
    fn micros(&self) -> u32;
    fn millis(&self) -> u32;
    /// C: dshotStreamingCommandsAreEnabled
    fn dshot_ready(&mut self) -> bool;
}

pub struct Fc<H: FcHw> { pub flight: Flight, pub gyro: Gyro, pub acc: Acceleration, pub hw: H, /* … */ }
pub const TASKS: usize = 9;

impl<H: FcHw> Fc<H> {
    pub fn new(cfg: Config, gyro: Gyro, acc: Acceleration, acc_cfg: AccelerometerConfig,
               pid_denom: u8, pid_looptime_us: u32, hw: H) -> Self;
    /// Task-Liste mit den Zeiten und Prioritäten aus tasks.c, Gyrotakt `gyro_period_us`
    pub fn scheduler(gyro_period_us: i32) -> Scheduler<Self, TASKS>;
    /// Nach jedem `Scheduler::step`: gewünschte Änderungen am Scheduler ausführen
    pub fn apply(&mut self, sched: &mut Scheduler<Self, TASKS>, clk: &impl Clock);
    pub fn view(&self) -> FlightView;
    /// C: updateArmingStatus sieht Sperren von aussen, z. B. MSP und CLI
    pub fn emergency_stop(&mut self);
}
```

## Vorgaben
- Tasks in dieser Reihenfolge: SYSTEM (10 Hz, MEDIUM_HIGH, `taskSystemLoad` über `take_system_load_request`), SERIAL (100 Hz, LOW), BATTERY_ALERTS (5 Hz, MEDIUM, noch leer), GYRO, FILTER, PID (REALTIME, `gyro_period_us`), ACC (Rate des Beschleunigungssensors höchstens 1000 Hz, MEDIUM), ATTITUDE (100 Hz, MEDIUM), RX (33 Hz, HIGH, mit Prüffunktion). Perioden wie `TASK_PERIOD_HZ`.
- `pid_update_counter` genau wie `taskGyroSample`, `gyroFilterReady`, `pidLoopReady`, auch für Teiler 1, 2, 3, 4 und 8.
- GYRO: `hw.sample()`; gibt es keinen neuen Wert, rechnet der Takt mit dem letzten weiter wie C (`gyroUpdate` ohne neue Daten), der Zähler läuft trotzdem. FILTER: `Gyro::filter` mit dem Gaswert in Prozent; der Takt liest die Werte mit einer `MotorRpm` ohne Telemetrie. PID: `Flight::pid_step`, danach `hw.motors`.
- **Ausfall des Gyros:** Kommen 100 ms lang keine neuen Messwerte, `emergency_stop`: entschärfen, Ruhewerte ausgeben, Scharfschalten gesperrt lassen, bis wieder Werte kommen. In C gibt es das nicht; im Code als `// Zusatz` mit einem Satz begründen. Die Sperre im `Shared` über ein bestehendes Bit setzen (`disable::…`, das zum Gyro passt), kein neues erfinden.
- RX: zuerst alle Bytes aus `hw.rx_byte()` an `Flight::rx_byte`, das geschieht in `rx_frame_check` und in der Prüffunktion, höchstens 256 je Aufruf. Die Zustände und die Schätzung der Laufzeit je Zustand wie `taskUpdateRxMain`; was dafür am Scheduler gesetzt werden muss (`ignore_task_exec_rate`, `set_next_state_time`), kann der Kontext nicht selbst tun: Wunsch merken und in `apply` ausführen. Prüfe in `sched/run.rs`, ob das zeitlich gleich wirkt wie in C; wenn nicht, die Abweichung im Kommentar von `apply` nennen, `sched` nicht ändern.
- `failsafe_tick`: `Flight::failsafe_step`.
- Aufträge: `AttitudeRate` ändert die Rate des Lage-Tasks über `apply` (100 Hz und die schnelle Rate aus `processRxModes`), `GyroDynLpf` geht an `Gyro::update_dyn_lpf`, Gyrokalibrierung an `Gyro::start_calibration`, alles übrige an `hw.order`.
- `Env`: `now_ms` immer aus `hw.millis()`, nie aus `now_us`. Kalibrierzustand aus `Gyro::is_calibrated` und `Acceleration::is_calibrated_now`.
- `view` füllt jedes Feld von `FlightView`, das es gibt; Umrechnungen wie die C-Kommentare dort (`rcNormToUs`, `motorConvertToExternal`). Was noch fehlt (Akku, Strom), bleibt 0.
- no_std, kein Heap, kein `unwrap`, kein `unsafe`.

## Tests
Simulierte Uhr wie in `sched_trace.rs`, simulierte Hardware mit wählbarer Gyrorate (3200 und 8000 Hz) und Ausführungszeiten, CRSF-Bytes aus `bf_oracle_fc::flight::crsf_rc_frame`, Konfiguration `test_config`.
- `rates`: 2 s Lauf je Gyrorate und Teiler 1, 2, 4: Zahl der Gyro-, Filter- und Reglertakte, der Lage-, Empfänger- und USB-Schritte innerhalb von 2 % des Sollwerts
- `order_within_cycle`: Teiler 1: Gyro, Filter, Regler im selben Takt; Teiler 2 und 4: Filter und Regler an den Stellen wie in C
- `arm_fly_disarm`: scharf über AUX1, 2 s Gas mit Drehraten, entschärfen: Motoren nur scharf über dem Ruhewert; derselbe Ablauf, mit denselben Zeiten direkt über `Flight` getrieben, ergibt bitgleiche Motorwerte
- `gyro_loss_stops_motors`: 99 ms ohne Werte noch scharf, nach 101 ms Ruhewert und gesperrt; auch, wenn der Ausfall über den Überlauf der Uhr geht; danach kein Scharfschalten, bis wieder Werte kommen und der Schalter neu betätigt wird
- `rx_loss_disarms`: keine Bytes mehr, Ablauf bis zum Entschärfen wie in `tests/motor_off.rs`
- `attitude_rate_changes`: Auftrag ändert die gemessene Rate
- `long_serial_task`: ein USB-Schritt dauert 3 ms: danach läuft der Gyrotakt weiter, kein Takt wird nachgeholt
- `view_matches_flight`: Kanäle, Motoren, Lage, Flags

## Nicht im Umfang
- Hardware, Einbau in `run.rs`, Akku, Barometer, OSD, Aufzeichnung

## Fertig wenn
- Alle Tests bestanden, `cargo fmt` gelaufen, clippy ohne Meldung
