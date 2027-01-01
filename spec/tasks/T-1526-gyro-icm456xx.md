+++
id = "T-1526"
title = "Gyro: ICM-45605, ICM-45686"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-GYRO-010"]
targets = []
paths = ["crates/bf-drivers/src/icm456xx.rs", "crates/bf-drivers/tests/gyro_icm456xx.rs"]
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
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.h:50-51",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:75-229",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:230-266",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:270-281",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:288-308",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:313-323",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:328-349",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:353-369",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:371-391",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:414-421",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:423-457",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:459-517",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_spi_icm456xx.c:519-564",
]

[[test]]
id = "T-1526-1"
level = "host"
command = 'cargo test -p bf-drivers --test gyro_icm456xx'
measure = 'Busvorgänge, Pausen und Ergebnis von Erkennung und Einrichtung gegen C'
expect = 'gleich'
verifies = ["REQ-GYRO-010"]
+++

# Gyro: ICM-45605, ICM-45686

## Ziel
Erkennung und Einrichtung von ICM-45605, ICM-45686. Das laufende Lesen gibt es schon (`ImuKind::layout`), ebenso die Kennwerte (`ImuKind::info`).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-drivers/src/imu.rs` und `crates/bf-drivers/tests/common/gyro.rs` sind fertig, nicht ändern. Vorbild für den Aufbau: `crates/bf-drivers/src/icm426xx.rs`.

## Schnittstelle
```rust
/// C: icm456xxSpiDetect
pub fn detect(bus: &mut impl SensorBus) -> Option<ImuKind>;
/// Gyro und Beschleunigungssensor einrichten; `false`: gescheitert. C: icm456xxGyroInit, danach icm456xxAccInit
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> bool;
```
Der Bus ist `bf_hal_api::bus::SensorBus`, die Arten stehen in `crate::imu::ImuKind`.

## Übertragung der C-Aufrufe
- `spiReadRegMsk` → `read_reg`, `spiWriteReg` und `busWriteRegister` → `write_reg`, `spiWriteRegBuf` → `write_regs`, `spiReadRegMskBufRB` und `busReadRegisterBuffer` → `read_regs`
- `spiSetClkDivisor(dev, spiCalculateDivider(hz))` → `set_max_clock(hz)`, `delay` → `delay_ms`, `delayMicroseconds` → `delay_us`
- Lesen misslingt hier nie, die Zweige dafür entfallen. `mpuGyroInit`, EXTI, DMA, `scale`, `temp…`, `…DataReg` entfallen: Das erledigt die Firmware.
- Reihenfolge, Anzahl und Pausen der Zugriffe genau wie in C, auch wiederholte oder scheinbar unnötige.

## Vorgaben
- `init` richtet zuerst das Gyro ein (`icm456xxGyroInit`), danach den Beschleunigungssensor (`icm456xxAccInit`), und gibt für die beiden Arten immer `true` zurück, auch wenn ein Filter nicht gesetzt werden konnte. Fremde Art: `false` ohne Zugriff.
- Die Prüfung `ARMING_FLAG(ARMED)` entfällt.
- `do … while (… && attemptsRemaining--)` mit 20 sind 21 Leseversuche.
- `hardware_lpf`: 0 normal, 1 Option 1, 2 Option 2, 3 experimentell (`USE_GYRO_DLPF_EXPERIMENTAL` ist gesetzt); jeder andere Wert wie der `default`-Zweig, ohne solchen wie 0.
- Kein `unwrap`, keine Indizierung ohne Prüfung.

## Tests
Testdatei beginnt mit `#[path = "common/gyro.rs"] mod gyro;`. `chip(kind)` liefert den simulierten Baustein, `compare_detect` und `compare_init` vergleichen jeden Zugriff mit C und geben das Ergebnis zurück. `on_write(reg, wert, reg, &[anderer])` lässt ein Register einen Wert nicht annehmen.
- Kennungen 0..=255 an Register 0x72: `compare_detect("icm456xx", …)` mit `chip(ImuKind::Icm45686)` als Grundlage
- Neustart hängt: `chip` neu bauen und `on_write(0x7F, 0x02, 0x7F, &[0x02])` hinzufügen
- `compare_init` für beide Arten mit Filter 0..=4
- `change` leert `indirect_stuck` nicht: Je einmal jede der vier Adressen aus C in `indirect_stuck` legen, dann alle zusammen (Rückfall auf den Vorgabewert)
- `change` setzt Register 0x7F auf 0: Das Fenster wird nie bereit
- Werte hinter dem Fenster, die schon stimmen: Dann schreibt C nicht

## Nicht im Umfang
- Auswahl des Treibers beim Start (`crates/bf-drivers/src/detect.rs`), laufendes Lesen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
