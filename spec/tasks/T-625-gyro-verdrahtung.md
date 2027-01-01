+++
id = "T-625"
title = "Gyro-Anschluss aus der Konfiguration bestimmen"
status = "done"
layer = "board"
depends = ["T-520", "T-560"]
requirements = ["REQ-SAFE-001", "REQ-GYRO-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/gyro_wiring.rs", "crates/bf-fw-stm32/tests/gyro_wiring.rs", "crates/bf-fw-stm32/Cargo.toml", "firmware/f405/src/board.rs"]
context = [
  "spec/contracts/pg/0540-gyroDeviceConfig.toml",
  "spec/contracts/pg/0520-spiPinConfig.toml",
  "crates/bf-fw-stm32/Cargo.toml",
  "crates/bf-hal-stm32/src/gpio.rs:14-110",
  "firmware/f405/src/board.rs",
  "crates/bf-fw-stm32/src/lib.rs",
]

[[test]]
id = "T-625-T1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test gyro_wiring'
measure = 'JHEF405PRO und fehlerhafte Einstellungen'
expect = 'alle bestanden'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-625-T2"
level = "host"
command = 'cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405 && cargo xtask check-gpio'
measure = 'Firmware baut, Layout und GPIO-Regel'
expect = 'Exitcode 0'
verifies = ["REQ-SAFE-001"]
+++

# Gyro-Anschluss aus der Konfiguration bestimmen

## Ziel
Welche Pins zum Gyro gehören, steht in der Konfiguration des Boards, nicht im Programm. Falsche Einstellungen dürfen nie einen fremden Pin ansteuern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GyroWiring { pub spi: u8, pub sck: Pin, pub sdi: Pin, pub sdo: Pin, pub cs: Pin, pub exti: Option<Pin>, pub af: u8 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum WiringError { NoGyro, UnsupportedBus, MissingPin, PinNotAllowed }
pub fn tag_to_pin(tag: u8) -> Option<Pin>;                       // 0 = keiner; ((Port + 1) << 4) | Nummer
pub fn gyro_wiring(cfg: &Config, gpio: &Gpio) -> Result<GyroWiring, WiringError>;
```

## Vorgaben
- Gruppe 540: Bustyp an Offset 1 (2 = SPI), SPI-Nummer an 2, CS an 3, EXTI an 6; mit `GyroDeviceConfig::from_bytes` aus `bf-sensors` lesen (Abhängigkeit in `Cargo.toml` ergänzen). Gruppe 520: 5 Byte je SPI: SCK, SDI, SDO, zwei DMA-Angaben.
- Nur SPI1 mit AF 5 wird unterstützt, sonst `UnsupportedBus`. Bustyp 0 oder fehlender CS: `NoGyro`.
- Jeder Pin muss `Gpio::check` bestehen. Sonst `PinNotAllowed`, auch wenn nur einer nicht passt. EXTI ohne Pin ist erlaubt (`None`).
- `check` und Kopfkommentar in `gpio.rs` nicht ändern. Die Erlaubnis entsteht durch `ALLOWED_PINS` in `firmware/f405/src/board.rs`: zusätzlich PA5 (SCK), PA6 (SDI), PA7 (SDO), PB12 (CS), PB13 (EXTI). Quelle: `configs/JHEF/JHEF405PRO/config.h`. Die Kommentare dort anpassen; Motorpins PB0, PB1, PA2, PA3 bleiben ausgeschlossen.
- Tests: Konfiguration `Config::with_board(&JHEF405PRO)` ergibt SPI1, PA5, PA6, PA7, PB12, PB13, AF 5; Tag 0, 0x10 (PA0), 0x2D (PB13), 0xFF; CS auf einen Motorpin gestellt → `PinNotAllowed`; CS auf PA13 (SWD) → `PinNotAllowed`; SPI 3; Bustyp 1; ohne EXTI.

## Nicht im Umfang
- Registerzugriffe

## Fertig wenn
- Alle Tests bestanden
