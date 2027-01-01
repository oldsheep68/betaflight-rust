+++
id = "T-325"
title = "F405: Pilotfirmware für JHEF405PRO zusammenbauen"
status = "done"
layer = "system"
depends = ["T-005", "T-320", "T-340", "T-460"]
requirements = ["REQ-MEM-002", "REQ-MEM-003", "REQ-SAFE-001"]
targets = []
paths = ["firmware/f405/Cargo.toml", "firmware/f405/src", "firmware/f405/examples"]
context = [
  "firmware/f405/Cargo.toml",
  "firmware/f411/Cargo.toml",
  "firmware/f411/src/main.rs",
  "firmware/f411/src/board.rs",
  "firmware/f411/examples/usb_echo.rs",
]

[[test]]
id = "T-325-T1"
level = "host"
command = 'cargo xtask build --board STM32F405 --features pilot-diag --out dist/f405_diag.hex --report-size && cargo xtask check-layout --board STM32F405 --hex dist/f405_diag.hex && cargo xtask build --board STM32F405 --example usb_echo --out dist/f405_usb_echo.hex && cargo xtask check-layout --board STM32F405 --hex dist/f405_usb_echo.hex && cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405'
measure = 'Hex mit und ohne Diagnose und Echo-Programm, Layout, Flash höchstens 204800 Byte, RAM höchstens 65536 Byte'
expect = 'Exitcode 0'
verifies = ["REQ-MEM-002", "REQ-MEM-003"]

[[test]]
id = "T-325-T2"
level = "host"
command = 'cargo clippy -p fw-f405 --bins --examples --release --target thumbv7em-none-eabihf --features pilot-diag -- -D warnings && cargo xtask check-gpio'
measure = 'keine Warnung, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-325-T3"
level = "host"
command = 'E=${CARGO_TARGET_DIR:-target}/thumbv7em-none-eabihf/release/fw-f405; arm-none-eabi-nm -S $E | grep -E "^[0-9a-f]+ 00000008 b .*CRASH" && strings -n 4 $E > dist/f405_strings.txt && for s in JHEF405PRO JHEF STM32F405xx "Betaflight (JHEF405PRO)"; do grep -qF "$s" dist/f405_strings.txt || { echo "fehlt: $s"; exit 1; }; done; ! grep -qE "BLACKPILL|STM32F411" dist/f405_strings.txt'
measure = 'Absturzzähler vorhanden, Kennungen des richtigen Boards, keine Reste vom F411'
expect = 'Exitcode 0'
+++

# F405: Pilotfirmware für JHEF405PRO zusammenbauen

## Ziel
Dieselbe Firmware wie auf der Black Pill, jetzt für den Flugcontroller JHEF405PRO. Nur die Boarddaten ändern sich.

## Kontext
`firmware/f405` enthält bisher nur ein Gerüst. Der ganze Ablauf steckt in `bf-fw-stm32` und lief auf der Black Pill (T-460). `memory.x` und `build.rs` des F405 sind richtig, nicht ändern.

## Schnittstelle
```rust
// firmware/f405/src/board.rs
pub const HSE_MHZ: u32 = 8;
pub const LED: Pin = Pin { port: 2, num: 14 };   // PC14
pub static ALLOWED_PINS: &[Pin];                  // PA11, PA12, PC14, sonst nichts
pub static BOARD: BoardDef;
```

## Vorgaben
- `BOARD`: `hse_mhz` 8, `target_name` `STM32F405`, `board_identifier` `*b"F405"`, `mcu_type_name` `STM32F405xx`, `board_name` `JHEF405PRO`, `manufacturer_id` `JHEF`, `usb_product` `Betaflight (JHEF405PRO)`, `led` `Some(LED)`.
- **Keine weiteren Pins.** An PB0, PB1, PA2 und PA3 hängen die Motoren. Sie bleiben Eingänge.
- `main.rs` und `examples/usb_echo.rs` vom F411 übernehmen und nur Chip- und Boardnamen anpassen. Kein Feature `hse8`: Der Quarz hat 8 MHz.
- `Cargo.toml`: `bf-fw-stm32` mit Feature `stm32f405` ergänzen, `pilot-diag = ["bf-fw-stm32/pilot-diag"]`. Was das Echo-Beispiel zusätzlich braucht, steht in der `Cargo.toml` des F411.
- Fehlt etwas in `bf-fw-stm32` oder `bf-hal-stm32`: nicht hier umgehen, als Befund melden.

## Nicht im Umfang
- Flashen (T-330, T-360)
- Sensoren, Motoren, UARTs

## Fertig wenn
- Alle Tests bestanden
