+++
id = "T-1720"
title = "G473: Testprogramm für Gyro und Datenspeicher"
status = "done"
layer = "board"
depends = ["T-690", "T-694"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["firmware/g474/examples/sensor_test.rs"]
context = [
  "firmware/g474/examples/osd_test.rs",
  "firmware/g474/src/board.rs",
  "crates/bf-hal-g4/src/spi_dma.rs:pub",
  "crates/bf-hal-g4/src/exti.rs:pub",
  "crates/bf-hal-g4/src/spi.rs:pub",
  "crates/bf-drivers/src/imu.rs:36-80",
  "crates/bf-drivers/src/detect.rs:pub",
]

[[test]]
id = "T-1720-1"
level = "host"
command = 'CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-g474 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask build --board STM32G474 --example sensor_test --out dist/g473_sensor_test.hex && cargo xtask check-layout --board STM32G474 --hex dist/g473_sensor_test.hex && cargo xtask check-gpio'
measure = 'Übersetzen, Speicherbereiche, erlaubte Pins'
expect = 'ohne Meldung'
verifies = ["REQ-SAFE-001"]
+++

# G473: Testprogramm für Gyro und Datenspeicher

## Ziel
Ein Testprogramm für das Board BETAFPVG473 zeigt, dass Takt, SPI, DMA und Gyro-Interrupt der Rust-Schicht auf dem echten Chip laufen. Es nutzt nur fertige Bausteine und wird später von Hand geflasht.

## Kontext
Aufbau, Start, USB-Ausgabe, SPI2-Zugriff und der Rückweg mit `R` in den Bootloader stehen fertig in `examples/osd_test.rs`; so weit wie möglich gleich machen. Wie Gyro, DMA und EXTI zusammenarbeiten, zeigt `crates/bf-fw-stm32/src/gyro_hw.rs` für den F405 (nur lesen, für diesen Chip nicht verwendbar).

Pins dieses Boards, aus der laufenden Originalfirmware ausgelesen:

| Teil | Pins |
|---|---|
| Gyro ICM42688P an SPI1 | SCK PA5, SDI PA6, SDO PA7, CS PA4, Interrupt PC4 |
| Datenspeicher an SPI3 (AF6) | SCK PB3, SDI PB4, SDO PB5, CS PB9, Kennung 0x852018 |
| LED | PC15 |


## Schnittstelle
Über USB einmal je Sekunde eine Zeile, Felder mit Leerzeichen getrennt:
```
gyro=<Name oder none> rate=<Hz> irq=<Interrupts der letzten Sekunde> dma=<fertige Übertragungen> err=<abgebrochen> gx=<roh> gy=<roh> gz=<roh> ax=<roh> ay=<roh> az=<roh> temp=<0,01 °C oder -> flash=<Kennung sechsstellig hex> clk=<sysclk in Hz> up=<ms>
```
Empfang `R`: Bootloader wie im OSD-Test. Sonstige Zeichen bewirken nichts.

## Vorgaben
- Gyro mit `detect` suchen und mit `init` einrichten, `hardware_lpf` 0. Registerzugriffe beim Suchen und Einrichten höchstens 1 MHz, danach höchstens 24 MHz.
- Jeder Gyro-Interrupt startet eine Übertragung mit `SpiDma`, deren Ende wertet der Handler des Empfangskanals aus; Messwerte mit `decode`. Puffer liegen im SRAM, nicht im CCM (`dma_capable` prüfen).
- Welche Handler nötig sind (EXTI4, Kanal des DMA) in `spi_dma.rs` und `exti.rs` nachsehen, Namen aus `stm32_metapac::Interrupt`.
- Den Datenspeicher nur mit 0x9F lesen. Kein Löschen, kein Schreiben, keine anderen Befehle.
- Motorpins PB0, PB1, PB6, PC13, der Summer PA8 und alle seriellen Schnittstellen bleiben unberührt; `ALLOWED_PINS` dieses Programms enthält nur die Pins aus der Tabelle und USB.
- Fehlt der Gyro oder der Speicher, läuft das Programm weiter und meldet es in der Zeile. Panik und HardFault führen in den Bootloader wie im OSD-Test.
- Nur für die erste Ausführung; mit `--features v3` muss es übersetzen, darf aber dort nur USB und LED bedienen.
- Geteilter Zustand in `Mutex<RefCell<…>>` oder Atomics, kein `static mut`, jeder `unsafe`-Block mit `// SAFETY:`.

## Nicht im Umfang
- OSD, Barometer, Funk, Akkuspannung (folgt, sobald es einen ADC-Treiber für diesen Chip gibt), Hauptfirmware

## Fertig wenn
- Der Testbefehl endet ohne Meldung, `cargo fmt` gelaufen
