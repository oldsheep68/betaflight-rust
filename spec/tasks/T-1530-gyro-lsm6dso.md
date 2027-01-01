+++
id = "T-1530"
title = "Gyro: LSM6DSO"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-GYRO-010"]
targets = []
paths = ["crates/bf-drivers/src/lsm6dso.rs", "crates/bf-drivers/tests/gyro_lsm6dso.rs"]
context = [
  "crates/bf-hal-api/src/bus.rs:6-46",
  "crates/bf-drivers/src/imu.rs:12-36",
  "crates/bf-drivers/tests/common/gyro.rs:32-80",
  "crates/bf-drivers/tests/common/gyro.rs:98-111",
  "crates/bf-drivers/tests/common/gyro.rs:113-136",
  "crates/bf-oracle-fc/src/device.rs:13-27",
  "crates/bf-oracle-fc/src/device.rs:87-90",
  "crates/bf-oracle-fc/src/device.rs:103-105",
  "crates/bf-oracle-fc/src/device.rs:108-110",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:39-88",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso.h:27-58",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:90-101",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:103-109",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:111-119",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:121-160",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:176-184",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c:186-197",
]

[[test]]
id = "T-1530-1"
level = "host"
command = 'cargo test -p bf-drivers --test gyro_lsm6dso'
measure = 'Busvorgänge, Pausen und Ergebnis von Erkennung und Einrichtung gegen C'
expect = 'gleich'
verifies = ["REQ-GYRO-010"]
+++

# Gyro: LSM6DSO

## Ziel
Erkennung und Einrichtung von LSM6DSO. Das laufende Lesen gibt es schon (`ImuKind::layout`), ebenso die Kennwerte (`ImuKind::info`).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-drivers/src/imu.rs` und `crates/bf-drivers/tests/common/gyro.rs` sind fertig, nicht ändern. Vorbild für den Aufbau: `crates/bf-drivers/src/icm426xx.rs`.

## Schnittstelle
```rust
/// C: lsm6dsoDetect
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// Gyro und Beschleunigungssensor einrichten; Rückgabe ist die wirkliche Abtastrate in Hz. C: lsm6dsoSpiGyroInit
pub fn init(bus: &mut impl SensorBus) -> u16;
```
Der Bus ist `bf_hal_api::bus::SensorBus`, die Arten stehen in `crate::imu::ImuKind`.

## Übertragung der C-Aufrufe
- `spiReadRegMsk` → `read_reg`, `spiWriteReg` und `busWriteRegister` → `write_reg`, `spiWriteRegBuf` → `write_regs`, `spiReadRegMskBufRB` und `busReadRegisterBuffer` → `read_regs`
- `spiSetClkDivisor(dev, spiCalculateDivider(hz))` → `set_max_clock(hz)`, `delay` → `delay_ms`, `delayMicroseconds` → `delay_us`
- Lesen misslingt hier nie, die Zweige dafür entfallen. `mpuGyroInit`, EXTI, DMA, `scale`, `temp…`, `…DataReg` entfallen: Das erledigt die Firmware.
- Reihenfolge, Anzahl und Pausen der Zugriffe genau wie in C, auch wiederholte oder scheinbar unnötige.

## Vorgaben
- Die Abtastrate folgt aus dem Feld `INTERNAL_FREQ_FINE` mit Vorzeichen, in `f32` gerechnet und mit `libm::rintf` gerundet.
- Der Filter ist fest eingestellt, darum kein Parameter.
- `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der `default`-Zweig, ohne solchen wie 0.
- Kein `unwrap`, keine Indizierung ohne Prüfung.

## Tests
Testdatei beginnt mit `#[path = "common/gyro.rs"] mod gyro;`. `chip(kind)` liefert den simulierten Baustein, `compare_detect` und `compare_init` vergleichen jeden Zugriff mit C und geben das Ergebnis zurück. `on_write(reg, wert, reg, &[anderer])` lässt ein Register einen Wert nicht annehmen.
- Kennungen 0..=255 an Register 0x0F: `compare_detect("lsm6dso", …)`
- `compare_init` mit `change`: alle Werte 0..=255 im Register `INTERNAL_FREQ_FINE`; die Rückgabe von `init` gleich `gyro_rate_hz` aus `CGyroInfo` (der Abschluss für `compare_init` legt die Rate in einer `Cell` ab und gibt `true` zurück)
- `change`: alle Register, die C liest und ändert, vorher auf 0x00 und auf 0xFF

## Nicht im Umfang
- Auswahl des Treibers beim Start (`crates/bf-drivers/src/detect.rs`), laufendes Lesen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
