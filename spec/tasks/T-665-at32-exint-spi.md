+++
id = "T-665"
title = "AT32F435: externe Interrupts und SPI1"
status = "done"
layer = "driver"
depends = ["T-610", "T-620", "T-658"]
requirements = ["REQ-GYRO-004"]
targets = []
paths = ["crates/bf-hal-at32/src/exint.rs", "crates/bf-hal-at32/src/spi.rs", "crates/bf-hal-at32/tests/exint.rs", "crates/bf-hal-at32/tests/spi.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "crates/bf-hal-stm32/src/exti.rs:20-41",
  "crates/bf-hal-stm32/src/exti.rs:94-167",
  "ref/betaflight/src/platform/AT32/exti_at32.c:77-170",
  "ref/betaflight/src/platform/AT32/bus_spi_at32bsp.c:45-104",
  "crates/bf-hal-stm32/src/spi.rs:45-75",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_spi.c:49-71",
]

[[test]]
id = "T-665-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test exint --test spi'
measure = 'Registerwerte nach Einrichten, Teiler und Übertragung'
expect = 'gleiche Werte wie das C-Original, Zeitgrenze statt Endlosschleife'
verifies = ["REQ-GYRO-004"]

[[test]]
id = "T-665-T2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --features at32f435 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den Chip'
expect = 'Exitcode 0'
+++

# AT32F435: externe Interrupts und SPI1

## Ziel
Gyro-Interrupt und SPI1 laufen auf dem AT32 mit derselben, schon geprüften Logik wie auf dem F405.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Die benutzten Bits von `CTRL1`, `CTRL2` und `STS` liegen beim AT32 an denselben Stellen wie `CR1`, `CR2` und `SR` beim STM32F4, ebenso `EXINT` und `EXTI`. Darum nur die Register anbinden, die Abläufe **nicht** abschreiben.

## Schnittstelle
```rust
// exint.rs
pub use bf_hal_stm32::exti::{irq_for_line, Edge, Exti, ExtiIrq};
pub struct AtExint<M: Mmio>(pub M);        // impl bf_hal_stm32::exti::ExtiRegs
pub fn enable_scfg(m: &impl Mmio);
/// false: ungültiger Pin, kein Registerzugriff.
pub fn configure<M: Mmio>(exti: &Exti<AtExint<M>>, pin: Pin, edge: Edge) -> bool;
// spi.rs
pub use bf_hal_stm32::spi::{br_bits, Spi, SpiError};
pub const MAX_SPI_HZ: u32 = 36_000_000;
pub struct AtSpi1<M: Mmio, C: Clock> { pub m: M, pub clock: C } // impl bf_hal_stm32::spi::SpiRegs
pub fn enable_spi1(m: &impl Mmio);
/// Teiler für höchstens `max_hz`, begrenzt auf MAX_SPI_HZ.
pub fn divisor(pclk2_hz: u32, max_hz: u32) -> u16;
```

## Vorgaben
- Zuordnung: `exticr(i)` = `SCFG_EXINTC1 + 4 * i` (Index über 3: lesen 0, schreiben nichts), `imr` = `INTEN`, `rtsr` = `POLCFG1` (steigend), `ftsr` = `POLCFG2` (fallend), `pr` = `INTSTS` (1 schreiben löscht). `write_pr` schreibt direkt, nie lesen-ändern-schreiben, sonst gehen andere Merker verloren.
- `cr1`/`cr2`/`sr` = `SPI1_CTRL1`/`CTRL2`/`STS`; `dr` mit `read8`/`write8` auf `SPI1_DT`.
- `enable_scfg`: Bit in `CRM_APB2EN`. `enable_spi1`: Taktbit an, Bit in `CRM_APB2RST` setzen und wieder löschen, danach `SPI1_I2SCTRL` Bit 11 löschen (kein I2S) und `SPI1_CPOLY` = 7.
- `divisor`: `bf_hal_stm32::spi::divisor(pclk2_hz, min(max_hz, MAX_SPI_HZ))`. Bei 144 MHz: 24 MHz → 8, 36 MHz und mehr → 4, 1 MHz → 256 (nächste Zweierpotenz über 144), 0 → 256.
- `Exti::configure` prüft gegen die Ports des F405 (A bis F). Ein AT32-Board im Original benutzt PH2. Darum hier `configure(exti, pin, edge)`: Port bis `gpio::LAST_PORT` und Nummer bis 15 prüfen, dann `Exti::configure_line`, das ohne Chipprüfung auskommt.
- Tests: `Exti` und `Spi` aus dem STM32-Crate über das `Model` laufen lassen. Alle 16 Leitungen; alle drei Flanken; PH2 und PC14; Port 8 abgelehnt; Bits anderer Leitungen bleiben; `init` ergibt `CTRL1` = 0x0357; Übertragung von 3 Byte mit einem Hook, der `TDBE`/`RDBF` setzt und in `SPI1_DT` eine Antwort legt; Zeitgrenze.

## Nicht im Umfang
- DMA (T-670), SPI2 und SPI3, NVIC

## Fertig wenn
- Beide Tests bestanden
