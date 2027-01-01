+++
id = "T-600"
title = "Sensor erkennen und einrichten"
status = "done"
layer = "driver"
depends = ["T-585", "T-590", "T-595"]
requirements = ["REQ-GYRO-003"]
targets = []
paths = ["crates/bf-drivers/src/detect.rs", "crates/bf-drivers/tests/detect.rs"]
context = [
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.c:363-400",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.c:424-466",
  "crates/bf-drivers/src/icm426xx.rs",
  "crates/bf-oracle/src/mock_bus.rs:1-75",
]

[[test]]
id = "T-600-T1"
level = "host"
command = 'cargo test -p bf-drivers --test detect'
measure = 'jeder Sensor, kein Sensor, Reihenfolge der Versuche, Takt'
expect = 'alle bestanden'
verifies = ["REQ-GYRO-003"]
+++

# Sensor erkennen und einrichten

## Ziel
Die Firmware findet selbst heraus, welcher Sensor bestückt ist, und richtet ihn ein.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Sucht in der Reihenfolge des C-Originals. Vorher 1 MHz.
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// Richtet den Sensor ein; false bei Fehler.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool;
```

## Vorgaben
- Reihenfolge: MPU6000, BMI270, ICM-426xx. Sie ist Teil des Verhaltens, denn jeder Versuch schreibt Register.
- CS ist vor dem ersten Versuch high. Findet sich nichts, am Ende CS high.
- Die Wartezeit von 100 ms nach dem Einschalten wartet der Aufrufer ab.
- Tests mit `MockBus`: je Sensor eine passend vorbelegte Attrappe (WHO_AM_I an 0x75, beim BMI270 0x24 an 0x00 mit `dummy = 1`); leere Attrappe (alles 0) und Attrappe mit lauter 0xFF → `None`; erste Buszeile ist immer `Clock 1000000`; nach `init` steht der höchste Takt aus `ImuKind::info` als letzter Takt im Protokoll.

## Nicht im Umfang
- weitere Sensoren (LSM6DSV16X, ICM45686, ICM20689, MPU6500): später nach demselben Muster

## Fertig wenn
- Alle Tests bestanden
