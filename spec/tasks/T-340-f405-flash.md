+++
id = "T-340"
title = "F405: Konfiguration im Flash"
status = "done"
layer = "driver"
depends = ["T-150", "T-310"]
requirements = ["REQ-CFG-002"]
targets = []
paths = ["crates/bf-hal-stm32/src/flash.rs", "crates/bf-hal-stm32/tests/flash.rs"]
context = [
  "ref/betaflight/src/platform/common/stm32/config_flash.c:120-172",
  "ref/betaflight/src/platform/common/stm32/config_flash.c:438-503",
  "ref/betaflight/src/platform/common/stm32/config_flash.c:679-692",
  "ref/betaflight/src/main/config/config_streamer.c:40-120",
  "ref/betaflight/lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:414-434",
  "ref/betaflight/lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:472-525",
  "ref/betaflight/lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:788-812",
  "ref/betaflight/lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:1582-1605",
]

[[test]]
id = "T-340-T1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test flash'
measure = 'Adressprüfung für jeden Offset 0 bis 20000 und Reihenfolge der Registerzugriffe gegen ein Registermodell im Test'
expect = 'Schreiben nur in 0x08004000-0x08007FFF; genau ein Löschen von Sektor 1 vor dem ersten Wort; Sperren auch nach Fehler'
+++

# F405: Konfiguration im Flash

## Ziel
Einstellungen bleiben nach dem Ausschalten erhalten, ohne Programmcode zu gefährden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub trait FlashRegs { fn read_sr(&mut self) -> u32; fn write_sr(&mut self, v: u32); fn read_cr(&mut self) -> u32; fn write_cr(&mut self, v: u32);
                      fn write_key(&mut self, v: u32); fn program(&mut self, addr: u32, word: u32);
                      fn memory(&self) -> &[u8]; /* echter Inhalt von Sektor 1 */ fn read_acr(&mut self) -> u32; fn write_acr(&mut self, v: u32);
                      fn cycles(&mut self) -> u32; fn cycles_per_us(&self) -> u32; }
pub struct HwFlashRegs; // Umsetzung für den Chip
pub enum FlashError { OutOfRange, Unaligned, Protected, Sequence, Timeout }
pub struct ConfigFlash<R: FlashRegs> { /* … */ }
impl<R: FlashRegs> bf_hal_api::storage::Storage for ConfigFlash<R> { type Error = FlashError; /* … */ }
```

## Vorgaben
- Sektor 1, wortweise (PSIZE 32 Bit), Spannung 2,7 bis 3,6 V.
- Adressgrenzen als Konstanten, Prüfung vor jedem Zugriff.
- `image()` liest immer das echte Flash, nie eine Kopie im RAM. Sonst sind die Einstellungen nach dem Einschalten weg, und `check()` prüft nichts.
- Vor dem Lesen nach dem Schreiben Daten-Cache leeren: `DCEN` aus, `DCRST` setzen und löschen, `DCEN` wieder an. Bei eingeschaltetem Cache wirkt `DCRST` nicht.
- `PG` und `SER` auch nach einem Fehler zurücksetzen wie C.
- Zeitgrenze Löschen 1 s, Wort 1 ms, über den Zykluszähler. Während des Löschens steht die CPU bei Flash-Zugriff; das ist im unscharfen Zustand zulässig.
- Interrupts bleiben an wie im Original.

## Nicht im Umfang
- andere Sektoren, andere MCUs

## Fertig wenn
- Test bestanden; auf Hardware prüft T-360
