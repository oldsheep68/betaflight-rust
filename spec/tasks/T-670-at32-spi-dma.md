+++
id = "T-670"
title = "AT32F435: SPI1 mit DMA2 und DMAMUX"
status = "done"
layer = "driver"
depends = ["T-615", "T-665"]
requirements = ["REQ-GYRO-004"]
targets = []
paths = ["crates/bf-hal-at32/src/spi_dma.rs", "crates/bf-hal-at32/tests/spi_dma.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "ref/betaflight/src/platform/AT32/bus_spi_at32bsp.c:201-300",
  "ref/betaflight/src/platform/AT32/bus_spi_at32bsp.c:301-315",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_dma.c:314-329",
  "crates/bf-hal-stm32/src/spi_dma.rs:75-85",
]

[[test]]
id = "T-670-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test spi_dma'
measure = 'Folge der Registerzugriffe bei Start, Ende, Fehler und Abbruch'
expect = 'wie beschrieben; andere Kanäle von DMA2 unverändert'
verifies = ["REQ-GYRO-004"]

[[test]]
id = "T-670-T2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --features at32f435 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den Chip'
expect = 'Exitcode 0'
+++

# AT32F435: SPI1 mit DMA2 und DMAMUX

## Ziel
Der Gyro wird ohne Warten der CPU gelesen.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

## Schnittstelle
```rust
pub use bf_hal_stm32::spi_dma::DmaEvent;
pub const RX_CHANNEL: u32 = 2; // DMA2, Zählung ab 1
pub const TX_CHANNEL: u32 = 3;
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
Kanal n: `CTRL` = `DMA2_CH1_CTRL + 0x14 * (n - 1)`, danach `DTCNT`, `PADDR`, `MADDR` je 4 Byte weiter. Merker in `DMA2_STS`/`DMA2_CLR`: 4 Bit je Kanal ab Bit `4 * (n - 1)`: 0 GL, 1 FDT (fertig), 2 HDT, 3 DTERR (Fehler).
`CTRL`: 0 CHEN, 1 FDTIEN, 3 DTERRIEN, 4 DTD (Speicher zum Gerät), 7 MINCM, 12–13 Priorität. Breiten 0 = Byte.
- `init`: `CRM_AHBEN1_DMA2` setzen, `DMA2_MUXSEL` Bit 0 setzen, `DMA2_MUXC1CTRL + 4 * (n - 1)`: Bits 0–6 = `DMAMUX_SPI1_RX` für Kanal 2, `DMAMUX_SPI1_TX` für Kanal 3, übrige Bits bleiben.
- `start`: `len == 0` oder Übertragung läuft schon: nichts tun, `false`. Sonst: höchstens 10000-mal auf `SPI_STS_BF` = 0 warten (sonst `false`). Merker beider Kanäle löschen (je 0xF, ein Schreibzugriff). Beide `CTRL` = 0. `DTCNT`, `PADDR` = `SPI1_DT`, `MADDR` je Kanal. Empfang `CTRL` = 0x108A ohne CHEN (Priorität mittel, MINCM, FDTIEN, DTERRIEN), Senden 0x0098 ohne CHEN (Priorität tief, MINCM, DTD, DTERRIEN). CHEN Empfang, CHEN Senden. `SPI1_CTRL2`: erst `DMAREN`, dann `DMATEN`. `true`.
- `on_rx_interrupt`: DTERR des Empfangskanals **oder** des Sendekanals → `abort`, `Failed`. FDT des Empfangskanals → Merker löschen, beide `CTRL` = 0, `DMATEN` und `DMAREN` aus, `Done`. Sonst `Spurious` ohne Schreibzugriff.
- `abort`: beide `CTRL` = 0, Anforderungen aus, höchstens 10000-mal auf `BF` = 0 warten, solange `RDBF` gesetzt ist `SPI1_DT` lesen (höchstens 4-mal), danach `SPI1_DT` und `SPI1_STS` je einmal lesen (löscht `ROERR`), Merker beider Kanäle löschen.
- `DMA2_CLR` direkt schreiben, nie lesen-ändern-schreiben.
- Tests: vollständige Schreibfolge von `init` und `start`; Merker fremder Kanäle ändern nichts; Fehler nur im Sendekanal; `BF` bleibt hängen; zweites `start` während der Übertragung.

## Nicht im Umfang
- Pufferverwaltung, CS, Interruptfreigabe

## Fertig wenn
- Beide Tests bestanden
