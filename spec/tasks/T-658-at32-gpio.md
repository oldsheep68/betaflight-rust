+++
id = "T-658"
title = "AT32F435: Pins nur nach Whitelist"
status = "done"
layer = "driver"
depends = ["T-320"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["crates/bf-hal-at32/src/gpio.rs", "crates/bf-hal-at32/tests/gpio.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "crates/bf-hal-stm32/src/gpio.rs:12-50",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_gpio.c:101-126",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_gpio.c:489-507",
  "ref/betaflight/src/platform/AT32/io_at32.c:63-69",
]

[[test]]
id = "T-658-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test gpio && cargo xtask check-gpio'
measure = 'jeder Port und Pin von 0 bis 255 gegen die Whitelist; Registerwerte je Modus'
expect = 'kein Registerzugriff für nicht erlaubte Pins; Nachbarpins unverändert'
verifies = ["REQ-SAFE-001"]
+++

# AT32F435: Pins nur nach Whitelist

## Ziel
Nur die Pins der Whitelist lassen sich einstellen. Motorausgänge bleiben, wie sie nach dem Reset sind.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

## Schnittstelle
```rust
pub use bf_hal_stm32::gpio::{Error, Mode, Pin, USB_PINS}; // nicht neu definieren
pub const LAST_PORT: u8 = 7; // Port H
pub struct Gpio<M: Mmio> { /* m, allowed */ }
impl<M: Mmio> Gpio<M> {
    pub const fn new(m: M, allowed: &'static [Pin]) -> Self;
    pub fn check(&self, pin: Pin) -> Result<(), Error>;
    pub fn configure(&self, pin: Pin, mode: Mode) -> Result<(), Error>;
    pub fn write(&self, pin: Pin, high: bool) -> Result<(), Error>;
}
```

## Vorgaben
- Port A liegt bei 0x4002_0000, jeder weitere 0x400 höher. Abstände: `CFGR` 0x00, `OMODE` 0x04, `ODRVR` 0x08, `PULL` 0x0C, `SCR` 0x18, `MUXL` 0x20, `MUXH` 0x24. Diese Konstanten nur in `gpio.rs`.
- `check`: Port über 7 oder Nummer über 15 ist `Invalid`. PA13 und PA14 (SWD) sind immer `NotAllowed`, auch wenn sie in der Liste stehen. Sonst entscheidet `allowed`.
- `configure`: erst `check`; `Alternate { af }` mit `af > 15` ist `Invalid`. Danach das Taktbit des Ports in `CRM_AHBEN1` (Bit = Portnummer).
  - `Input`: `PULL` 0, dann `CFGR` 0.
  - `Output { high }`: Pegel zuerst über `SCR`, dann `OMODE` 0, `ODRVR` 2, `PULL` 0, zuletzt `CFGR` 1. So entsteht kein Störimpuls.
  - `Alternate`: `OMODE` 0, `ODRVR` 1 (kräftig), `PULL` 0, `MUXL` oder `MUXH`, zuletzt `CFGR` 2.
- `write`: `SCR` mit Bit `num` für high, Bit `num + 16` für low. Ein einziger Schreibzugriff, kein Lesen.
- `CFGR`, `ODRVR`, `PULL` haben 2 Bit je Pin, `OMODE` 1 Bit, `MUXL`/`MUXH` 4 Bit. Immer `modify`, Nachbarpins bleiben.
- Tests: Register vorher mit 0xFFFF_FFFF und mit 0 füllen; Pins 0, 7, 8, 15 auf Port A und H; Reihenfolge für `Output` und `Alternate`; abgelehnte Pins hinterlassen ein leeres Protokoll.

## Nicht im Umfang
- `enableGPIOPowerUsageAndNoiseReductions`: ändert alle Pins, wird bewusst nicht übernommen
- Pull-Widerstände, Open-Drain

## Fertig wenn
- Test bestanden
