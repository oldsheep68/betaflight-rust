+++
id = "T-678"
title = "AT32F435: Firmwarepaket, Blinktest und USB-Echo"
status = "done"
layer = "board"
depends = ["T-405", "T-420", "T-655", "T-658", "T-660", "T-675"]
requirements = ["REQ-MEM-004"]
targets = []
paths = ["Cargo.toml", "firmware/at32f435", "xtask/src/build.rs"]
context = [
  "Cargo.toml:1-50",
  "firmware/f411/Cargo.toml",
  "firmware/f411/src/board.rs",
  "firmware/f411/examples/usb_echo.rs",
  "crates/bf-hal-at32/src/clock.rs",
  "ref/betaflight/src/platform/AT32/link/at32_flash_f43xg.ld:21-43",
]

[[test]]
id = "T-678-T1"
level = "host"
command = 'cargo test -p xtask'
measure = 'Zuordnung und Stapelzeiger in build.rs'
expect = 'alle bestanden'

[[test]]
id = "T-678-T2"
level = "host"
command = 'cargo xtask build --board AT32F435G --report-size && cargo xtask check-layout --board AT32F435G && cargo xtask build --board AT32F435G --example usb_echo --out dist/at32_usb_echo.hex && cargo xtask check-layout --board AT32F435G --hex dist/at32_usb_echo.hex'
measure = 'belegte Bereiche, Stapelzeiger, Grösse'
expect = 'nur 0x08000000-0x08003FFF und 0x08008000-0x080FFFFF, Stapelzeiger 0x20020000'
verifies = ["REQ-MEM-004"]

[[test]]
id = "T-678-T3"
level = "host"
command = 'cargo clippy -p fw-at32f435 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio && cargo xtask build --board STM32F405 --out dist/at32_f405.hex && cargo xtask check-layout --board STM32F405 --hex dist/at32_f405.hex'
measure = 'F405 weiterhin richtig, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
+++

# AT32F435: Firmwarepaket, Blinktest und USB-Echo

## Ziel
Für den JHEF435 entsteht ein Hex mit richtigem Speicherlayout: LED blinkt, dazu als Beispiel ein USB-Echo. Geflasht wird erst später, nach Freigabe durch den Nutzer.

## Kontext
Paket `firmware/at32f435`, Name `fw-at32f435`, aufgebaut wie `firmware/f411`, aber mit `bf-hal-at32` und Feature `at32f435` statt `bf-hal-stm32`. Ohne `bf-fw-stm32`, `bf-core` und `bf-config`. In der Wurzel-`Cargo.toml` nur unter `members`.

Geprüfte Grundlage für `memory.x`:
```ld
MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1024K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
}
_stext = 0x08008000;
```
128 KiB RAM hat der Chip bei jeder Einstellung der User System Data. C verlangt 192 KiB und schreibt dafür die User System Data um; das lassen wir.

## Schnittstelle
```rust
// board.rs
pub const LED: Pin;              // PC13, leuchtet bei low
pub static ALLOWED_PINS: &[Pin]; // PA11, PA12, PC13
```

## Vorgaben
- `main.rs`: `persistent::init(&HwMmio)`, `boot::check_bootloader_request()`, `clock::init(&HwMmio)`, `time::init_time(clocks.sysclk_hz)`, `Gpio::new(HwMmio, ALLOWED_PINS)`, Endlosschleife mit Blinken: aus dem Quarz 500 ms an, 500 ms aus; aus HICK 100/100 ms. `SysTick` ruft `time::on_systick()`, Panic setzt zurück.
- Der Bootloader-Wunsch muss **vor** dem Takt geprüft werden, wie in C.
- `examples/usb_echo.rs` wie beim F411, Interrupt `OTGFS1`, Produkttext `Betaflight (JHEF435)`. Der Interrupt braucht `use at32f4xx_pac::at32f435::interrupt;`, und `at32f4xx_pac` muss wegen der Vektortabelle in beiden Programmen eingebunden sein. Zusätzlich: Empfängt es ein einzelnes Byte `R` (100 ms Ruhe davor, 50 ms danach), ruft es `boot::reset_to_bootloader()`. Ein `R` in laufenden Daten ist ein normales Byte und wird zurückgeschickt. So kommt man ohne Taste zurück.
- Motorpins PB6, PB7, PA3, PA2 stehen nicht in `ALLOWED_PINS` und werden nirgends erwähnt.
- Die Chipkennung wird noch nicht geprüft, weil ihr Wert im Original nicht steht (Q-03). Als Kommentar in `main.rs` festhalten.
- `xtask`: `AT32F435G` → `fw-at32f435`. Erwarteter Stapelzeiger für dieses Board 0x20020000, nicht das Ende von `RAM` aus `mcus.toml` (dort 192K). `mcus.toml` ist erzeugt und bleibt unverändert. Tests für beides in `build.rs`; F405 und F411 unverändert.

## Nicht im Umfang
- Konfiguration, Gyro, App-Anbindung, AT32F435M
- jedes Flashen

## Fertig wenn
- Alle drei Tests bestanden
