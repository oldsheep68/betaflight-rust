+++
id = "T-680"
title = "STM32G474: Systemtakt 168 MHz"
status = "done"
layer = "driver"
depends = ["T-310"]
requirements = ["REQ-CLK-003"]
targets = []
paths = ["crates/bf-hal-g4/src/clock.rs", "crates/bf-hal-g4/tests/clock.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:203-309",
  "ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:380-435",
  "ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:464-479",
]

[[test]]
id = "T-680-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test clock'
measure = 'Reihenfolge und Werte der Registerzugriffe, jede Zeitgrenze einzeln'
expect = '168 MHz aus 8-MHz-Quarz und aus HSI; bei Ausfall nie eine Endlosschleife'
verifies = ["REQ-CLK-003"]
+++

# STM32G474: Systemtakt 168 MHz

## Ziel
Der Chip läuft mit 168 MHz, mit Quarz (BETAFPVG473_V3) und ohne (BETAFPVG473). Fehlt ein erwarteter Quarz, läuft er mit HSI weiter, statt wie C stehen zu bleiben.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

## Schnittstelle
```rust
pub use bf_hal_stm32::clock::ClockSource; // Hse, Hsi
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pll { pub source: ClockSource, pub m: u32, pub n: u32, pub sysclk_hz: u32 }
/// `usb_ok`: Der 48-MHz-Takt HSI48 läuft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks { pub sysclk_hz: u32, pub source: ClockSource, pub usb_ok: bool }
pub const POLLS: u32 = 20_000;
pub const HSE_POLLS: u32 = 200_000;
/// `hse_mhz` 0: kein Quarz.
pub fn pll_for(hse_mhz: u32, level: u32) -> Pll;
pub fn init(m: &impl Mmio, hse_mhz: u32, level: u32) -> Clocks;
```

## Vorgaben
`pll_for` (m und n sind die wirklichen Faktoren, der Teiler am Ausgang R ist immer 2):

| Quarz | m | n je Stufe 0–3 | MHz je Stufe |
|---|---|---|---|
| 8, 16, 24 | Quarz / 8 | 42, 48, 54, 60 | 168, 192, 216, 240 |
| 26 | 2 | 26, 30, 34, 38 | 169, 195, 221, 247 |
| 27 | 3 | 38, 44, 50, 56 | 171, 198, 225, 252 |
| 0 (HSI, 16 MHz) | 2 | immer 42 | immer 168 |

- Stufe über 3 wie Stufe 0, unbekannter Quarz wie 0. C liest dort hinter der Tabelle: `C-FIX(F-025)`.

`init`, genau diese Reihenfolge, jedes Warten mit `m.wait(.., POLLS)`, beim Quarz `HSE_POLLS`:
1. `RCC_APB1_PWR` in `RCC_APB1ENR1` setzen. `PWR_CR5_R1MODE` löschen (Boost). `PWR_CR3_UCPD_DBDIS` setzen.
2. `HSION` setzen, auf `HSIRDY` warten.
3. Bei `pll.source == Hse`: `HSEON` setzen, auf `HSERDY` warten. Bleibt es aus: `HSEON` löschen und mit `pll_for(0, 0)` weiter.
4. `RCC_PLLCFGR` ganz schreiben: Quelle (2 HSI, 3 HSE) | (m − 1) << 4 | n << 8 | 1 << 24. `PLLON` setzen, auf `PLLRDY` warten.
5. `FLASH_ACR` = 0x0004_0708 (8 Wartezyklen), warten bis Bits 0–3 = 8.
6. `RCC_CFGR` mit `modify`: Bits 4–7 = 8 (HCLK halbiert) zusammen mit Bits 0–1 = 3 (PLL). Warten bis Bits 2–3 = 3. Danach `RCC_CFGR` 100-mal lesen (mindestens 1 µs Pause). Bits 4–13 = 0.
7. `FLASH_ACR` = 0x0004_0704.
8. `HSI48ON` setzen, auf `HSI48RDY` warten; Ergebnis ist `usb_ok`. `RCC_CCIPR_CLK48SEL` löschen.
9. `RCC_APB1_CRS`: Takt an, Reset setzen, Reset löschen. `CRS_CFGR` = 0x2022_BB7F. In `CRS_CR` `AUTOTRIMEN | CEN` setzen, sonst nichts ändern.

- Zeitgrenze in 4, 5 oder 6: `RCC_CFGR` Bits 0–1 = 1 (HSI), Bits 4–13 = 0, `PLLON` und `HSEON` löschen, `FLASH_ACR` bleibt, dann ab Schritt 8 weiter. Ergebnis 16 MHz, `Hsi`. Ebenso ohne `HSIRDY` in Schritt 2, dann ohne 3 bis 7.
- C bleibt in all diesen Fällen in `Error_Handler` stehen: `C-FIX(F-024)`.
- C schreibt 32 in das Feld TRIM von `CRS_CR`. Das Feld hat 7 Bit, die Mitte und der Wert nach dem Reset ist 64. TRIM darum nicht anfassen: `C-FIX(F-028)`.
- Tests: Hook setzt die Bereit-Bits. Fälle: V3 mit Quarz und V1 ohne (ganze Folge aus `writes()` vergleichen), Quarz fehlt, PLL fehlt, Umschalten bleibt aus, kein HSI48. Startwerte ungleich 0 in den mit `modify` geänderten Registern, damit falsche Masken auffallen. Die ganze Tabelle, Stufe 4 und Quarz 12.

## Nicht im Umfang
- LSI, RTC-Takt, ADC-Takt, GPIO-Takte

## Fertig wenn
- Test bestanden
