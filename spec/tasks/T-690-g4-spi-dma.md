+++
id = "T-690"
title = "STM32G474: SPI1 mit DMA2 und DMAMUX"
status = "done"
layer = "driver"
depends = ["T-640", "T-688"]
requirements = ["REQ-GYRO-005"]
targets = []
paths = ["crates/bf-hal-g4/src/spi_dma.rs", "crates/bf-hal-g4/tests/spi_dma.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-at32/src/spi_dma.rs",
  "ref/betaflight/src/platform/STM32/bus_spi_ll.c:615-642",
]

[[test]]
id = "T-690-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test spi_dma'
measure = 'Schreibfolge, Merker, Fehler in beiden Kanälen, verbotene Speicherbereiche'
expect = 'fremde Kanäle unverändert; nie DMA in CCM'
verifies = ["REQ-GYRO-005"]

[[test]]
id = "T-690-T2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzung für den Chip'
expect = 'Exitcode 0'
+++

# STM32G474: SPI1 mit DMA2 und DMAMUX

## Ziel
Der Gyro wird ohne Warten der CPU gelesen.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Vorlage ist `bf-hal-at32/src/spi_dma.rs`: Kanalaufbau, Merker und Ablauf sind gleich. Anders sind Adressen, Kanäle, der fehlende Schalter für den DMAMUX und die Prüfung der Pufferadressen.

## Schnittstelle
```rust
pub use bf_hal_stm32::spi_dma::DmaEvent;
pub const RX_CHANNEL: u32 = 6; // DMA2, Zählung ab 1; wie SPI1_RX_DMA_OPT 13 des BETAFPVG473
pub const TX_CHANNEL: u32 = 7; // wie SPI1_TX_DMA_OPT 14
/// Ganzer Puffer ausserhalb des CCM.
pub fn dma_capable(addr: u32, len: u16) -> bool;
pub struct SpiDma<M: Mmio> { pub m: M }
impl<M: Mmio> SpiDma<M> {
    pub fn init(&self);                                  // Takt und DMAMUX, einmal beim Start
    pub fn start(&self, tx: u32, rx: u32, len: u16) -> bool;
    pub fn is_running(&self) -> bool;
    pub fn on_rx_interrupt(&self) -> DmaEvent;
    pub fn abort(&self);
}
```

## Vorgaben
Kanal n: `CCR` = `DMA2_CH1_CCR + 0x14 * (n - 1)`, danach `CNDTR`, `CPAR`, `CMAR` je 4 Byte weiter. Merker in `DMA2_ISR`/`DMA2_IFCR`: 4 Bit je Kanal ab Bit `4 * (n - 1)`: 0 GIF, 1 TCIF (fertig), 2 HTIF, 3 TEIF (Fehler).
- `init`: `RCC_AHB1ENR_DMA2 | RCC_AHB1ENR_DMAMUX1` setzen, `RCC_AHB1ENR` zurücklesen. `DMAMUX_DMA2_CH1_CCR + 4 * (n - 1)`: Bits 0–6 = `DMAMUX_SPI1_RX` für Kanal 6, `DMAMUX_SPI1_TX` für Kanal 7, übrige Bits bleiben.
- `dma_capable`: `false`, wenn ein Byte des Puffers in 0x1000_0000–0x1000_7FFF oder 0x2001_8000–0x2001_FFFF liegt oder die Adresse überläuft. C prüft nur die Startadresse (`IS_CCM`).
- `start`: `len == 0`, einer der Puffer nicht `dma_capable` oder Übertragung läuft schon: nichts schreiben, `false`. Sonst höchstens 10000-mal auf `SPI_SR_BSY` = 0 warten (sonst `false`). Merker beider Kanäle löschen (**ein** Schreibzugriff, je 0xF). Beide `CCR` = 0. `CNDTR`, `CPAR` = `SPI1_DR`, `CMAR` je Kanal. Empfang `CCR` = 0x108A (Priorität mittel, MINC, TCIE, TEIE), Senden 0x0098 (Priorität tief, MINC, DIR, TEIE). Danach dieselben Werte mit Bit 0 (EN): erst Empfang, dann Senden. `SPI1_CR2`: erst `RXDMAEN`, dann `TXDMAEN`, übrige Bits bleiben. `true`.
- `on_rx_interrupt`: TEIF des Empfangskanals **oder** des Sendekanals → `abort`, `Failed`. TCIF des Empfangskanals → Merker löschen, beide `CCR` = 0, `TXDMAEN` und `RXDMAEN` aus, `Done`. Sonst `Spurious` ohne Schreibzugriff.
- `abort`: beide `CCR` = 0, Anforderungen aus, höchstens 10000-mal auf `BSY` = 0 warten, solange `RXNE` gesetzt ist `SPI1_DR` mit `read8` lesen (höchstens 4-mal), danach `SPI1_DR` und `SPI1_SR` je einmal lesen (löscht `OVR`), Merker beider Kanäle löschen.
- `DMA2_IFCR` direkt schreiben, nie lesen-ändern-schreiben.
- Tests: vollständige Schreibfolge von `init` und `start`; Merker fremder Kanäle ändern nichts; Fehler nur im Sendekanal; `BSY` bleibt hängen; zweites `start` während der Übertragung; Puffer direkt vor, über und in beiden CCM-Bereichen; `CR2` behält 0x1700.

## Nicht im Umfang
- Pufferverwaltung, CS, Interruptfreigabe

## Fertig wenn
- Beide Tests bestanden
