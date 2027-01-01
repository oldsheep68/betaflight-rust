+++
id = "T-1524"
title = "Gyro: LSM6DSV16X, LSM6DSV32X, LSM6DSK320X"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-GYRO-010"]
targets = []
paths = ["crates/bf-drivers/src/lsm6dsv.rs", "crates/bf-drivers/tests/gyro_lsm6dsv.rs"]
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
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:44-48",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:54-55",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:172-178",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:192-388",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:715-720",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:869-878",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:882-887",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:889-914",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1052-1056",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1058-1087",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1088-1155",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c:1157-1175",
]

[[test]]
id = "T-1524-1"
level = "host"
command = 'cargo test -p bf-drivers --test gyro_lsm6dsv'
measure = 'Busvorgänge, Pausen und Ergebnis von Erkennung und Einrichtung gegen C'
expect = 'gleich'
verifies = ["REQ-GYRO-010"]
+++

# Gyro: LSM6DSV16X, LSM6DSV32X, LSM6DSK320X

## Ziel
Erkennung und Einrichtung von LSM6DSV16X, LSM6DSV32X, LSM6DSK320X. Das laufende Lesen gibt es schon (`ImuKind::layout`), ebenso die Kennwerte (`ImuKind::info`).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-drivers/src/imu.rs` und `crates/bf-drivers/tests/common/gyro.rs` sind fertig, nicht ändern. Vorbild für den Aufbau: `crates/bf-drivers/src/icm426xx.rs`.

## Schnittstelle
```rust
/// LSM6DSV16X oder LSM6DSV32X. C: lsm6dsv16xSpiDetect
pub fn detect_dsv(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// C: lsm6dsk320xSpiDetect
pub fn detect_dsk(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert, C bricht hier den Start ab. C: lsm6dsvGyroInit
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool;
```
Der Bus ist `bf_hal_api::bus::SensorBus`, die Arten stehen in `crate::imu::ImuKind`.

## Übertragung der C-Aufrufe
- `spiReadRegMsk` → `read_reg`, `spiWriteReg` und `busWriteRegister` → `write_reg`, `spiWriteRegBuf` → `write_regs`, `spiReadRegMskBufRB` und `busReadRegisterBuffer` → `read_regs`
- `spiSetClkDivisor(dev, spiCalculateDivider(hz))` → `set_max_clock(hz)`, `delay` → `delay_ms`, `delayMicroseconds` → `delay_us`
- Lesen misslingt hier nie, die Zweige dafür entfallen. `mpuGyroInit`, EXTI, DMA, `scale`, `temp…`, `…DataReg` entfallen: Das erledigt die Firmware.
- Reihenfolge, Anzahl und Pausen der Zugriffe genau wie in C, auch wiederholte oder scheinbar unnötige.

## Vorgaben
- Kennungen: 0x70 (16X und 32X), 0x75 (320X).
- Die Kennung wird nach jedem Neustart noch einmal gelesen.
- Alle Prüfungen mit `&&` und `||` brechen wie in C beim ersten Fehler ab.
- Für eine fremde Art gibt `init` ohne Zugriff `false` zurück. Der Filter ist in C ein Feldindex ohne Prüfung; Werte über 3 wie 0, nicht gegen C prüfen.
- `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der `default`-Zweig, ohne solchen wie 0.
- Kein `unwrap`, keine Indizierung ohne Prüfung.

## Tests
Testdatei beginnt mit `#[path = "common/gyro.rs"] mod gyro;`. `chip(kind)` liefert den simulierten Baustein, `compare_detect` und `compare_init` vergleichen jeden Zugriff mit C und geben das Ergebnis zurück. `on_write(reg, wert, reg, &[anderer])` lässt ein Register einen Wert nicht annehmen.
- Kennungen 0..=255 an Register 0x0F: `compare_detect` mit `"lsm6dsv16x"` und `"lsm6dsk320x"`, mit `chip` aller drei Arten als Grundlage
- Reste der alten Firmware: vor der Erkennung CTRL1 = 0x3C, CTRL2 = 0x4C, CTRL8 = 0xFF setzen
- Neustart hängt: `on_write(0x12, 0x01, 0x12, &[0x01])` bei der Erkennung und als `change` vor der Einrichtung; einmal wird CTRL3 nie 0x44, einmal ist nach dem Neustart die Kennung falsch
- `compare_init` für alle drei Arten mit Filter 0..=3
- Für jedes Register, das die Einrichtung schreibt, einmal: Es nimmt den Wert nicht an; Ergebnis `false` nach drei Versuchen

## Nicht im Umfang
- Auswahl des Treibers beim Start (`crates/bf-drivers/src/detect.rs`), laufendes Lesen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
