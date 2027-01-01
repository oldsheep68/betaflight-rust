+++
id = "T-405"
title = "F411: Firmwarepaket, Blinktest und Build je Board"
status = "done"
layer = "board"
depends = ["T-400"]
requirements = ["REQ-MEM-001", "REQ-MEM-002", "REQ-MEM-003"]
targets = []
paths = ["Cargo.toml", "firmware/f411", "xtask/src/build.rs"]
context = [
  "Cargo.toml:1-32",
  "firmware/f405/Cargo.toml",
  "firmware/f405/build.rs",
  "firmware/f405/src/main.rs",
  "xtask/src/build.rs:29-62",
  "xtask/src/build.rs:157-268",
  "ref/betaflight/src/platform/STM32/link/stm32_flash_f411.ld:13-41",
]

[[test]]
id = "T-405-T1"
level = "host"
command = 'cargo test -p xtask'
measure = 'Tests in build.rs nach der Liste unter Vorgaben'
expect = 'alle bestanden'

[[test]]
id = "T-405-T2"
level = "host"
command = 'cargo xtask build --board STM32F411 --report-size && cargo xtask check-layout --board STM32F411 && cargo xtask build --board STM32F411 --features hse8 --out dist/bp_hse8.hex && cargo xtask check-layout --board STM32F411 --hex dist/bp_hse8.hex && ! cmp -s dist/bp_hse8.hex dist/betaflight_2026.12.2_STM32F411.hex'
measure = 'Hex für beide Quarze, belegte Bereiche, Stapelzeiger, Grösse'
expect = 'nur 0x08000000-0x08003FFF und 0x08008000-0x0807FFFF, Stapelzeiger 0x20020000, beide Hex verschieden'
verifies = ["REQ-MEM-002", "REQ-MEM-003"]

[[test]]
id = "T-405-T3"
level = "host"
command = 'cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405 && cargo xtask check-gpio'
measure = 'F405 weiterhin richtig'
expect = 'Stapelzeiger 0x10010000, Exitcode 0'
verifies = ["REQ-MEM-001"]
+++

# F411: Firmwarepaket, Blinktest und Build je Board

## Ziel
Für die Black Pill entsteht ein Hex mit richtigem Speicherlayout. Es stellt den Takt ein und lässt die LED blinken: der erste Lebenstest, noch ohne USB.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Neues Paket `firmware/f411`, Name `fw-f411`, aufgebaut wie `firmware/f405` mit Feature `stm32f411`. In der Wurzel-`Cargo.toml` nur unter `members` eintragen, nicht unter `default-members`. Zusätzliches Feature `hse8 = []`.

Geprüfte Grundlage für `memory.x`:
```ld
MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
}
_stext = 0x08008000;
```
```rust
// firmware/f411/src/board.rs
pub const HSE_MHZ: u32;              // 25, mit Feature hse8: 8
pub const LED: Pin;                  // PC13
pub static ALLOWED_PINS: &[Pin];     // PA11, PA12, PC13
```
```
cargo xtask build        --board <MCU> [--features a,b] [--example <name>] [--out <datei>] [--report-size]
cargo xtask check-layout --board <MCU> [--hex <datei>]
```

## Vorgaben
**main.rs**, in dieser Reihenfolge: `persistent::init()`, `boot::check_bootloader_request()`, Chipkennung prüfen, `clock::init(HSE_MHZ, 0)`, `time::init_time(clocks.sysclk_hz)`, `Gpio`, Endlosschleife mit Blinken.
- `CHIP.accepts(device_id())` ist falsch: weder Takt noch sonst etwas einstellen, Endlosschleife mit `cortex_m::asm::wfi()`. Die LED bleibt dunkel.
- Blinken nach `Stm32Clock.millis()`: Takt aus dem Quarz 500 ms an, 500 ms aus; Rückfall auf HSI 100 ms an, 100 ms aus. So sieht man ohne Messgerät, ob der Quarz läuft.
- Handler: `#[cortex_m_rt::exception] fn SysTick()` ruft `time::on_systick()`. Panic: Reset wie beim F405.

**xtask**
- Neue Zuordnung `STM32F411` → `fw-f411`.
- Erwarteter Stapelzeiger = Ende von `CCM`, falls das Board diesen Bereich in `mcus.toml` hat, sonst Ende von `RAM`. Kein fester Wert mehr.
- `--features` geht als `--features` an `cargo build`. `--example` baut `--example <name>`, die ELF liegt dann unter `release/examples/<name>`.
- `--out`/`--hex`: Pfad relativ zur Projektwurzel. Ohne Angabe wie bisher `dist/betaflight_2026.12.2_<MCU>.hex`. Mit `--example` ist `--out` Pflicht, sonst Fehler: Ein Testprogramm darf nie wie eine Firmware heissen.
- `--report-size` gibt eine Zeile `Flash <n> Byte, RAM <n> Byte` aus. Flash = Datenbytes im Hex. RAM = `.data` + `.bss` + `.uninit` aus `arm-none-eabi-size -A`. Fehler bei mehr als 204800 Byte Flash oder 65536 Byte RAM.
- Unbekannte Option und Option ohne Wert: Fehler wie bisher.
- Tests direkt in `build.rs` (`#[cfg(test)] mod tests`): Stapelzeiger für F405 0x10010000 und F411 0x20020000 aus der echten `mcus.toml`; alle Optionen einzeln und zusammen; `--example` ohne `--out`; Option ohne Wert; Auswertung einer `size -A`-Ausgabe mit `.data 1016`, `.bss 1716`, `.uninit 8` = 2740, `.debug_info` zählt nicht; Grenzen 204800 und 65536 gerade noch erlaubt, je 1 Byte mehr nicht.

## Nicht im Umfang
- USB, Konfiguration
- `firmware/f405`

## Fertig wenn
- Alle Tests bestanden
