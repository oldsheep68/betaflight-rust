+++
id = "T-682"
title = "STM32G474: Pins nur nach Whitelist"
status = "done"
layer = "driver"
depends = ["T-320"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["crates/bf-hal-g4/src/gpio.rs", "crates/bf-hal-g4/tests/gpio.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-stm32/src/gpio.rs:12-50",
  "crates/bf-hal-at32/src/gpio.rs",
  "ref/betaflight/src/platform/STM32/io_stm32.c:60-80",
]

[[test]]
id = "T-682-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test gpio && cargo xtask check-gpio'
measure = 'jeder Port und Pin von 0 bis 255 gegen die Whitelist; Registerwerte je Modus'
expect = 'kein Registerzugriff für nicht erlaubte Pins; Nachbarpins unverändert'
verifies = ["REQ-SAFE-001"]
+++

# STM32G474: Pins nur nach Whitelist

## Ziel
Nur die Pins der Whitelist lassen sich einstellen. Motorausgänge bleiben, wie sie nach dem Reset sind.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Vorlage für Aufbau und Text ist `bf-hal-at32/src/gpio.rs`. Achtung: Basisadresse, Taktregister, Portzahl und Geschwindigkeit sind anders.

## Schnittstelle
```rust
pub use bf_hal_stm32::gpio::{Error, Mode, Pin, USB_PINS}; // nicht neu definieren
pub const LAST_PORT: u8 = 6; // Port G
pub struct Gpio<M: Mmio> { /* m, allowed */ }
impl<M: Mmio> Gpio<M> {
    pub const fn new(m: M, allowed: &'static [Pin]) -> Self;
    pub fn check(&self, pin: Pin) -> Result<(), Error>;
    pub fn configure(&self, pin: Pin, mode: Mode) -> Result<(), Error>;
    pub fn write(&self, pin: Pin, high: bool) -> Result<(), Error>;
}
```

## Vorgaben
- Port A liegt bei 0x4800_0000, jeder weitere 0x400 höher. Abstände: `MODER` 0x00, `OTYPER` 0x04, `OSPEEDR` 0x08, `PUPDR` 0x0C, `BSRR` 0x18, `AFRL` 0x20, `AFRH` 0x24. Diese Konstanten nur in `gpio.rs`.
- `check`: Port über 6 oder Nummer über 15 ist `Invalid`. PA13 und PA14 (SWD) sind immer `NotAllowed`, auch wenn sie in der Liste stehen. Sonst entscheidet `allowed`.
- `configure`: erst `check`; `Alternate { af }` mit `af > 15` ist `Invalid`. Danach das Taktbit des Ports in `RCC_AHB2ENR` (Bit = Portnummer).
  - `Input`: `PUPDR` 0, dann `MODER` 0.
  - `Output { high }`: Pegel zuerst über `BSRR`, dann `OTYPER` 0, `OSPEEDR` 0, `PUPDR` 0, zuletzt `MODER` 1. So entsteht kein Störimpuls.
  - `Alternate`: `OTYPER` 0, `OSPEEDR` 3, `PUPDR` 0, `AFRL` oder `AFRH`, zuletzt `MODER` 2.
- `write`: `BSRR` mit Bit `num` für high, Bit `num + 16` für low. Ein einziger Schreibzugriff, kein Lesen.
- `MODER`, `OSPEEDR`, `PUPDR` haben 2 Bit je Pin, `OTYPER` 1 Bit, `AFRL`/`AFRH` 4 Bit. Immer `modify`, Nachbarpins bleiben.
- Nach dem Reset stehen die meisten Pins auf Analog (`MODER` 3). Darum die alten Bits immer löschen.
- Tests: Register vorher mit 0xFFFF_FFFF und mit 0 füllen; Pins 0, 7, 8, 15 auf Port A und G; Reihenfolge für `Output` und `Alternate`; abgelehnte Pins hinterlassen ein leeres Protokoll.

## Nicht im Umfang
- Pull-Widerstände, Open-Drain, PA13 als Schaltausgang (PINIO1 des BETAFPVG473_V3)

## Fertig wenn
- Test bestanden
