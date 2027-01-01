+++
id = "T-300"
title = "F405: Speicherlayout, Start, Bootloader-Sprung"
status = "done"
layer = "board"
depends = ["T-010"]
requirements = ["REQ-MEM-001"]
targets = []
paths = ["firmware/f405/memory.x", "firmware/f405/build.rs", "crates/bf-hal-stm32/src/persistent.rs", "crates/bf-hal-stm32/src/boot.rs", "xtask/src/build.rs", "hil/dfu_flash.py"]
context = [
  "ref/betaflight/src/platform/STM32/persistent.c:98-146",
  "ref/betaflight/src/platform/STM32/system_stm32f4xx.c:35-77",
  "ref/betaflight/src/main/drivers/persistent.h:20-58",
  "ref/betaflight/src/platform/STM32/link/stm32_flash_f405.ld:12-42",
]

[[test]]
id = "T-300-T1"
level = "host"
command = 'cargo xtask build --board STM32F405 && cargo xtask check-layout --board STM32F405'
measure = 'belegte Adressen im erzeugten Hex'
expect = 'nur 0x08000000-0x08003FFF und 0x08008000-0x080FFFFF; Vektortabelle beginnt mit Stapelzeiger 0x10010000'
verifies = ["REQ-MEM-001"]
+++

# F405: Speicherlayout, Start, Bootloader-Sprung

## Ziel
Das Abbild passt in die Speicheraufteilung des Originals, und der Weg in den ROM-Bootloader ist vorhanden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// persistent.rs, Nummern = RTC-Backup-Register
#[repr(u8)] pub enum Obj { Magic = 0, HseValue = 1, OverclockLevel = 2, ResetReason = 3, RtcHigh = 4, RtcLow = 5, SerialRxBaud = 6 }
pub fn init(); pub fn read(o: Obj) -> u32; pub fn write(o: Obj, v: u32);
// boot.rs
/// Erste Anweisung in main: bei Wunsch Merker löschen und in den ROM-Bootloader springen.
pub fn check_bootloader_request();
pub fn reset() -> !; pub fn reset_to_bootloader() -> !;
```

Geprüfte Grundlage für `memory.x`:
```ld
MEMORY {
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1024K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
  CCM (rwx)  : ORIGIN = 0x10000000, LENGTH = 64K
}
_stext = 0x08008000;
_stack_start = ORIGIN(CCM) + LENGTH(CCM);
_stack_end = ORIGIN(CCM) + 32K;
```

## Vorgaben
- Reihenfolge in `main`: `persistent::init()`, `check_bootloader_request()`, danach alles andere. Takt ist dabei noch HSI wie in C.
- Sprung mit `cortex_m::asm::bootload(0x1FFF_0000 as *const u32)`. Merker vorher auf 0 setzen, `SCB.VTOR` auf 0 wie im Original an dieser Stelle.
- `persistent::init`: PWR-Takt an, Backup-Schreibschutz aus, RTC-Schreibschutz aus. Kein Software-Reset (`RCC_CSR.SFTRSTF`) oder Magic falsch: Register 1 bis 6 löschen, Magic aus `persistent.h` schreiben.
- Nach der Auswertung `RCC_CSR.RMVF` setzen wie `RCC_ClearFlag` in `systemInit`, damit ein alter Software-Reset nicht beim nächsten Einschalten gilt.
- `xtask build` erzeugt mit `arm-none-eabi-objcopy -O ihex` die Datei `dist/betaflight_2026.12.2_<BOARD>.hex`. `check-layout` liest das Hex und prüft gegen die Bereiche in `spec/plan/mcus.toml`.
- `hil/dfu_flash.py <hex>`: schreibt nur die belegten Bereiche mit `dfu-util -d 0483:df11 -a 0 -s <adresse> -D <teil.bin>`, die Vektortabelle ab 0x08000000 zuletzt und mit `-s 0x08000000:leave`, denn dorthin springt der Bootloader. Verweigert die Arbeit, wenn das Hex den Bereich 0x08004000-0x08007FFF berührt oder `spec/evidence/T-005/flash1.bin` fehlt; `--dry-run` geht auch ohne.
- Kein `probe-rs erase`, kein Aufheben des Leseschutzes.

## Nicht im Umfang
- Takt, USB

## Fertig wenn
- Test bestanden
- `dfu_flash.py --dry-run` zeigt die geplanten Bereiche
