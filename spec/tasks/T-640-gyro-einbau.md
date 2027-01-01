+++
id = "T-640"
title = "F405: Gyro in die Hauptschleife einbauen"
status = "done"
layer = "system"
depends = ["T-575", "T-578", "T-630", "T-635"]
requirements = ["REQ-MEM-002", "REQ-SAFE-001", "REQ-GYRO-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/run.rs", "crates/bf-fw-stm32/src/sensors.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/Cargo.toml", "crates/bf-fw-stm32/tests/sensors.rs", "crates/bf-fw-stm32/src/gyro_hw.rs"]
context = [
  "crates/bf-fw-stm32/src/run.rs",
  "crates/bf-fw-stm32/src/lib.rs",
  "crates/bf-fw-stm32/src/gyro_hw.rs:375-393",
  "crates/bf-fw-stm32/src/gyro_hw.rs:484-548",
  "crates/bf-fw-stm32/Cargo.toml",
  "crates/bf-sensors/src/gyro.rs:1-80~",
  "crates/bf-sensors/src/acceleration.rs:1-60~",
  "crates/bf-drivers/src/imu.rs:1-60~",
  "crates/bf-core/src/app.rs:95-150",
]

[[test]]
id = "T-640-T1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --features stm32f405'
measure = 'Aufbau aus der Konfiguration, Kalibrierung, Teilung der Raten, Diagnosewerte'
expect = 'alle bestanden'

[[test]]
id = "T-640-T2"
level = "host"
command = 'cargo xtask build --board STM32F405 --features pilot-diag --out dist/f405_diag.hex --report-size && cargo xtask check-layout --board STM32F405 --hex dist/f405_diag.hex && cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405 && cargo xtask build --board STM32F411 --report-size && cargo xtask check-gpio'
measure = 'alle Firmwares, höchstens 204800 Byte Flash und 65536 Byte RAM'
expect = 'Exitcode 0'
verifies = ["REQ-MEM-002", "REQ-SAFE-001"]
+++

# F405: Gyro in die Hauptschleife einbauen

## Ziel
Die Firmware liest den Sensor im Betrieb, kalibriert ihn und filtert die Werte. Sichtbar wird das über `gyro_stats`.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// sensors.rs, ohne Hardware, am PC prüfbar
pub struct Sensors { pub gyro: Gyro, pub acc: Acceleration, … }
impl Sensors {
    pub fn new(cfg: &Config, kind: ImuKind) -> Option<Self>;            // liest die Gruppen 2, 10, 35, 540, 544, 554 und den PID-Teiler
    pub fn on_frame(&mut self, frame: &Frame, now_us: u32, cycles_per_us: u32);
    pub fn frames(&self) -> u32;
}
```

## Vorgaben
- `Sensors::new`: `ImuKind::info` liefert Raten und Skalierung, `looptimes(rate, pid_process_denom)` die Zykluszeiten. `pid_process_denom` ist das `u8` an Offset 0 der Gruppe 504 (`spec/contracts/pg/0504-pidConfig.toml`). `max_yaw_rate` = 1998.
- `on_frame`: `Gyro::update`; jede `pid_denom`-te Messung `Gyro::filter` (ohne Drehzahlen, Gas 0); Beschleunigung mit `acc_rate_hz`, also jede achte bzw. vierte Messung. Kalibrierung des Gyros startet in `new`.
- `run.rs`: `GyroHw::init` nach dem Laden der Konfiguration und **nach** `usb::init`, damit ein fehlender Sensor die Verbindung zum PC nicht verhindert. Bei Fehler weiterlaufen; Diagnosename `NONE`. In der Hauptschleife `poll` vor `run_once`.
- `GyroHw` aus T-630 ist geprüft: Ablauf in `init`, `poll` und den Interrupts nicht ändern. Fehlende Zugriffe auf `READER` (`mode`, `reset_period_stats`) als kurze Methoden von `GyroHw` ergänzen. `poll` liefert erst 500 ms nach dem Ende von `init` Werte.
- `Gpio` für `&'static` in einen `static` legen oder `BoardDef` benutzen, ohne `static mut`.
- `App::gyro_diag` nur mit `pilot-diag` füllen (Feature an `bf-core` weitergereicht); `gyro_diag_reset` ruft `reset_period_stats` auf. Zyklen in µs umrechnen, aufrunden bei `max_us`, abrunden bei `min_us`. `mode`: `INIT`, `INT_DMA`, `INT`, `NO_INT`.
- `Sensors` belegt mehrere KiB (SDFT). Nicht auf dem Stapel zusammenbauen, der dafür zu klein ist: grösste Struktur mit `size_of` im Test ausgeben und unter 8 KiB halten.
- F411 (Black Pill) hat keinen Sensor: `gyro_wiring` liefert `NoGyro`, sonst keine Änderung.
- Tests: Konfiguration des JHEF405PRO und `Icm42688p`; 10000 ruhige Messungen → kalibriert; danach feste Drehung um eine Sensorachse erscheint nach der Ausrichtung `Cw90` auf der richtigen Achse mit richtigem Vorzeichen und 1 % Genauigkeit; Anzahl Filterungen und Beschleunigungswerte; ungültige Gruppenlänge → `None`.

## Nicht im Umfang
- Scheduler und Regelung, Motoren

## Fertig wenn
- Alle Tests bestanden
