+++
id = "T-1532"
title = "Gyro: BMI423"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-GYRO-010"]
targets = []
paths = ["crates/bf-drivers/src/bmi423.rs", "crates/bf-drivers/tests/gyro_bmi423.rs"]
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
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:48-53",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:58-70",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:73-91",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:96-107",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:109-120",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:124-133",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:135-146",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:148-165",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:167-181",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:183-207",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_bmi423.c:378-383",
]

[[test]]
id = "T-1532-1"
level = "host"
command = 'cargo test -p bf-drivers --test gyro_bmi423'
measure = 'Busvorgänge, Pausen und Ergebnis von Erkennung und Einrichtung gegen C'
expect = 'gleich'
verifies = ["REQ-GYRO-010"]
+++

# Gyro: BMI423

## Ziel
Erkennung und Einrichtung von BMI423. Das laufende Lesen gibt es schon (`ImuKind::layout`), ebenso die Kennwerte (`ImuKind::info`).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-drivers/src/imu.rs` und `crates/bf-drivers/tests/common/gyro.rs` sind fertig, nicht ändern. Vorbild für den Aufbau: `crates/bf-drivers/src/icm426xx.rs`.

## Schnittstelle
```rust
/// C: bmi423Detect
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert. C: bmi423SpiGyroInit
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool;
```
Der Bus ist `bf_hal_api::bus::SensorBus`, die Arten stehen in `crate::imu::ImuKind`.

## Übertragung der C-Aufrufe
- `spiReadRegMsk` → `read_reg`, `spiWriteReg` und `busWriteRegister` → `write_reg`, `spiWriteRegBuf` → `write_regs`, `spiReadRegMskBufRB` und `busReadRegisterBuffer` → `read_regs`
- `spiSetClkDivisor(dev, spiCalculateDivider(hz))` → `set_max_clock(hz)`, `delay` → `delay_ms`, `delayMicroseconds` → `delay_us`
- Lesen misslingt hier nie, die Zweige dafür entfallen. `mpuGyroInit`, EXTI, DMA, `scale`, `temp…`, `…DataReg` entfallen: Das erledigt die Firmware.
- Reihenfolge, Anzahl und Pausen der Zugriffe genau wie in C, auch wiederholte oder scheinbar unnötige.

## Vorgaben
- `IOLo` und `IOHi` auf CS → `set_cs(false)` und `set_cs(true)`.
- Lesen liefert zwei Leerbytes vor den Daten; `read_regs` gibt sie mit zurück.
- `init` gibt für `Bmi423` immer `true` zurück, für jede andere Art `false` ohne Zugriff.
- `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der `default`-Zweig, ohne solchen wie 0.
- Kein `unwrap`, keine Indizierung ohne Prüfung.

## Tests
Testdatei beginnt mit `#[path = "common/gyro.rs"] mod gyro;`. `chip(kind)` liefert den simulierten Baustein, `compare_detect` und `compare_init` vergleichen jeden Zugriff mit C und geben das Ergebnis zurück. `on_write(reg, wert, reg, &[anderer])` lässt ein Register einen Wert nicht annehmen.
- Kennungen 0..=255 an Register 0x00, je einmal mit 0x00 und 0xFF im Byte danach: `compare_detect("bmi423", …)` mit `chip(ImuKind::Bmi423)` als Grundlage
- `compare_init` mit Filter 0..=4

## Nicht im Umfang
- Auswahl des Treibers beim Start (`crates/bf-drivers/src/detect.rs`), laufendes Lesen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
