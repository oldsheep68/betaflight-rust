+++
id = "T-694"
title = "STM32G474: Firmwarepaket, Blinktest und USB-Echo"
status = "done"
layer = "board"
depends = ["T-405", "T-420", "T-680", "T-682", "T-684", "T-692"]
requirements = ["REQ-MEM-005"]
targets = []
paths = ["Cargo.toml", "firmware/g474", "xtask/src/build.rs"]
context = [
  "Cargo.toml:1-52",
  "firmware/at32f435/Cargo.toml",
  "firmware/at32f435/src/main.rs",
  "firmware/at32f435/examples/usb_echo.rs",
  "crates/bf-hal-g4/src/clock.rs",
  "xtask/src/build.rs:196-270",
]

[[test]]
id = "T-694-T1"
level = "host"
command = 'cargo test -p xtask'
measure = 'Zuordnung, Region und Stapelzeiger in build.rs'
expect = 'alle bestanden'

[[test]]
id = "T-694-T2"
level = "host"
command = 'cargo xtask build --board STM32G474 --report-size && cargo xtask check-layout --board STM32G474 && cargo xtask build --board STM32G474 --example usb_echo --out dist/g473_usb_echo.hex && cargo xtask check-layout --board STM32G474 --hex dist/g473_usb_echo.hex && cargo xtask build --board STM32G474 --features v3 --example usb_echo --out dist/g473_v3_usb_echo.hex && cargo xtask check-layout --board STM32G474 --hex dist/g473_v3_usb_echo.hex'
measure = 'belegte Bereiche, Stapelzeiger, Grösse, beide Varianten'
expect = 'nur 0x08000000-0x080027FF und 0x08006000-0x0807FFFF, Stapelzeiger 0x20020000'
verifies = ["REQ-MEM-005"]

[[test]]
id = "T-694-T3"
level = "host"
command = 'cargo clippy -p fw-g474 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo clippy -p fw-g474 --features v3 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio && cargo xtask build --board STM32F405 --out dist/g4_f405.hex && cargo xtask check-layout --board STM32F405 --hex dist/g4_f405.hex'
measure = 'F405 weiterhin richtig, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
+++

# STM32G474: Firmwarepaket, Blinktest und USB-Echo

## Ziel
Für BETAFPVG473 und BETAFPVG473_V3 entsteht je ein Hex mit richtigem Speicherlayout: LED blinkt, dazu als Beispiel ein USB-Echo. Geflasht wird erst später, nach Freigabe durch den Nutzer.

## Kontext
Paket `firmware/g474`, Name `fw-g474`, aufgebaut wie `firmware/at32f435` (auch `build.rs`), aber mit `bf-hal-g4` und `stm32-metapac` (Features `stm32g473ce`, `rt`). In der Wurzel-`Cargo.toml` nur unter `members`. Feature `v3` wählt das Board, ohne Feature gilt die erste Ausführung.

Geprüfte Grundlage für `memory.x`:
```ld
MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
}
_stext = 0x08006000;
```
Die obersten 32 KiB RAM sind CCM. Dort liegt der Stapel, und dort kann DMA nicht hin; das prüft `spi_dma::dma_capable`.

## Schnittstelle
```rust
// board.rs, mit #[cfg(feature = "v3")] und #[cfg(not(feature = "v3"))]
pub const HSE_MHZ: u32;          // V1: 0 (kein Quarz), V3: 8
pub const LED: Pin;              // V1: PC15, V3: PC6
pub const PRODUCT: &str;         // "Betaflight (BETAFPVG473)", "Betaflight (BETAFPVG473_V3)"
pub static ALLOWED_PINS: &[Pin]; // PA11, PA12, LED
```

## Vorgaben
- `main.rs`: `persistent::init(&HwMmio)`, `boot::check_bootloader_request()`, `clock::init(&HwMmio, HSE_MHZ, 0)`, `time::init_time(clocks.sysclk_hz)`, `Gpio::new(HwMmio, ALLOWED_PINS)`, Endlosschleife mit Blinken: 500 ms an, 500 ms aus, wenn `sysclk_hz` 168 MHz ist und die Quelle zum Board passt (V1 `Hsi`, V3 `Hse`), sonst 100/100 ms. `SysTick` ruft `time::on_systick()`, Panic setzt zurück.
- Der Bootloader-Wunsch muss **vor** dem Takt geprüft werden, wie in C.
- `examples/usb_echo.rs` wie beim AT32: Interrupt `USB_LP` (`use stm32_metapac::interrupt;`), `usb::init(&gpio, clocks.usb_ok, PRODUCT)`, ein einzelnes Byte `R` (100 ms Ruhe davor, 50 ms danach) ruft `boot::reset_to_bootloader()`; ein `R` in laufenden Daten wird zurückgeschickt. `stm32_metapac` muss wegen der Vektortabelle in beiden Programmen eingebunden sein.
- Motorpins PB0, PB1, PB6, PB9 und PC13 stehen nicht in `ALLOWED_PINS` und werden nirgends erwähnt.
- Die Chipkennung wird noch nicht geprüft, weil ihr Wert im Original nicht steht (Q-04). Als Kommentar in `main.rs` festhalten.
- `xtask`: `STM32G474` → `fw-g474`. In `region_override` für dieses Board `FLASH1` = Anfang 0x0800_6000, 488 KiB: Das C-Linkerskript nennt 496 KiB und reicht damit 8 KiB über das Flash hinaus (F-026). Der Stapelzeiger 0x20020000 ergibt sich aus der Region `CCM` ohne Änderung. `mcus.toml` ist erzeugt und bleibt unverändert. Tests für Paket, Region und Stapelzeiger in `build.rs`; andere Boards unverändert.

## Nicht im Umfang
- Konfiguration, Gyro, App-Anbindung
- jedes Flashen

## Fertig wenn
- Alle drei Tests bestanden
