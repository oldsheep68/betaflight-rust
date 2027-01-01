+++
id = "T-688"
title = "STM32G474: externe Interrupts und SPI1"
status = "done"
layer = "driver"
depends = ["T-610", "T-630", "T-682"]
requirements = ["REQ-GYRO-005"]
targets = []
paths = ["crates/bf-hal-g4/src/exti.rs", "crates/bf-hal-g4/src/spi.rs", "crates/bf-hal-g4/tests/exti.rs", "crates/bf-hal-g4/tests/spi.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-at32/src/exint.rs",
  "crates/bf-hal-at32/src/spi.rs",
  "crates/bf-hal-stm32/src/spi.rs:69-90",
  "crates/bf-hal-g4/src/gpio.rs",
]

[[test]]
id = "T-688-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test exti --test spi'
measure = 'alle 16 Leitungen, Ports A bis G, Flanken, Registerwerte, Übertragung, Zeitgrenze'
expect = 'Bits anderer Leitungen unverändert; CR2 immer mit FRXTH'
verifies = ["REQ-GYRO-005"]

[[test]]
id = "T-688-T2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzung für den Chip'
expect = 'Exitcode 0'
+++

# STM32G474: externe Interrupts und SPI1

## Ziel
Gyro-Interrupt und SPI1 laufen auf dem G474 mit derselben, schon geprüften Logik wie auf dem F405.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Die benutzten Bits von `CR1`, `SR`, `EXTI` und `EXTICR` liegen beim G4 an denselben Stellen wie beim STM32F4. Darum nur die Register anbinden, die Abläufe **nicht** abschreiben. Vorlage sind `exint.rs` und `spi.rs` aus `bf-hal-at32`.

## Schnittstelle
```rust
// exti.rs
pub use bf_hal_stm32::exti::{irq_for_line, Edge, Exti, ExtiIrq};
pub struct G4Exti<M: Mmio>(pub M);         // impl bf_hal_stm32::exti::ExtiRegs
pub fn enable_syscfg(m: &impl Mmio);
/// false: ungültiger Pin, kein Registerzugriff.
pub fn configure<M: Mmio>(exti: &Exti<G4Exti<M>>, pin: Pin, edge: Edge) -> bool;
// spi.rs
pub use bf_hal_stm32::spi::{br_bits, divisor, Spi, SpiError};
pub struct G4Spi1<M: Mmio, C: Clock> { pub m: M, pub clock: C } // impl bf_hal_stm32::spi::SpiRegs
pub fn enable_spi1(m: &impl Mmio);
```

## Vorgaben
- Zuordnung: `exticr(i)` = `SYSCFG_EXTICR1 + 4 * i` (Index über 3: lesen 0, schreiben nichts), `imr`, `rtsr`, `ftsr`, `pr` = `EXTI_IMR1`, `EXTI_RTSR1`, `EXTI_FTSR1`, `EXTI_PR1`. `write_pr` schreibt direkt, nie lesen-ändern-schreiben.
- `configure`: Port bis `gpio::LAST_PORT` und Nummer bis **15** prüfen, dann `Exti::configure_line`.
- `cr1`, `sr` = `SPI1_CR1`, `SPI1_SR`; `dr` mit `read8`/`write8` auf `SPI1_DR`.
- `write_cr2(v)` schreibt `v | SPI_CR2_FRXTH | SPI_CR2_DS_8BIT`. Ohne `FRXTH` meldet der G4 erst nach zwei Byte Daten, und die gemeinsame Logik bliebe beim ersten Byte hängen. `read_cr2` liefert den Wert unverändert.
- `enable_syscfg`: Bit in `RCC_APB2ENR`, danach zurücklesen. `enable_spi1`: Taktbit an, zurücklesen, Bit in `RCC_APB2RSTR` setzen und wieder löschen. Kein I2S-Register, SPI1 hat beim G4 keines.
- SPI1 läuft mit dem vollen Systemtakt. `divisor(168_000_000, 24_000_000)` ergibt 8 (21 MHz), mit 1 MHz 256; beide Werte im Test festhalten.
- Tests: `Exti` und `Spi` aus dem STM32-Crate über das `Model` laufen lassen. Alle 16 Leitungen; alle drei Flanken; PC4 (V1), PC15 (V3) und PG2; Port 7 und Nummer 16 abgelehnt; Bits anderer Leitungen bleiben; `Spi::init` ergibt `CR2` = 0x1700 und `CR1` = 0x0357; Übertragung von 3 Byte mit einem Hook, der `RXNE` nur setzt, wenn `FRXTH` gesetzt ist; Zeitgrenze.

## Nicht im Umfang
- DMA (T-690), SPI2 und SPI3, NVIC

## Fertig wenn
- Beide Tests bestanden
