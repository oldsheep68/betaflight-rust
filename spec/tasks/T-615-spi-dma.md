+++
id = "T-615"
title = "SPI der STM32F4: Übertragung mit DMA"
status = "done"
layer = "driver"
depends = ["T-610"]
requirements = ["REQ-GYRO-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/spi_dma.rs", "crates/bf-hal-stm32/tests/spi_dma.rs"]
context = [
  "ref/betaflight/src/platform/STM32/bus_spi_stdperiph.c:112-161",
  "ref/betaflight/src/platform/STM32/bus_spi_stdperiph.c:232-330",
  "ref/betaflight/src/platform/STM32/dma_reqmap_mcu.c:986-995",
  "ref/betaflight/src/platform/STM32/dma_stm32f4xx.c:34-56",
  "crates/bf-hal-stm32/src/spi.rs:1-60~",
]

[[test]]
id = "T-615-T1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test spi_dma'
measure = 'Registermodell zweier DMA-Ströme: Start, Ende, Fehler, Abbruch'
expect = 'alle bestanden'
verifies = ["REQ-GYRO-001"]

[[test]]
id = "T-615-T2"
level = "host"
command = 'cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings && cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f411 -- -D warnings'
measure = 'Übersetzung für beide Chips'
expect = 'Exitcode 0'
+++

# SPI der STM32F4: Übertragung mit DMA

## Ziel
Die 15 Bytes einer Messung laufen ohne Mitwirkung der CPU ein. Am Ende meldet sich ein Interrupt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Ein DMA-Strom und die Merker seines Controllers
pub trait StreamRegs {
    fn read_cr(&self) -> u32;  fn write_cr(&self, v: u32);  fn write_ndtr(&self, n: u16);
    fn write_par(&self, a: u32);  fn write_m0ar(&self, a: u32);  fn write_fcr(&self, v: u32);
    fn flags(&self) -> u32;          // 6 Bits dieses Stroms, nach Bit 0 geschoben
    fn clear_flags(&self);           // alle 6 Bits dieses Stroms
}
pub trait SpiDmaRegs { type Rx: StreamRegs; type Tx: StreamRegs; fn rx(&self) -> &Self::Rx; fn tx(&self) -> &Self::Tx;
    fn dr_address(&self) -> u32;  fn set_requests(&self, on: bool);  fn spi_busy(&self) -> bool;  fn drain(&self);   // DR, dann SR lesen
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum DmaEvent { Done, Failed, Spurious }
pub struct SpiDma<R: SpiDmaRegs> { pub regs: R, pub channel: u8 }
impl<R: SpiDmaRegs> SpiDma<R> {
    pub fn start(&self, tx: u32, rx: u32, len: u16);     // Adressen und Länge der Puffer
    pub fn is_running(&self) -> bool;                    // EN des Empfangsstroms
    pub fn on_rx_interrupt(&self) -> DmaEvent;
    pub fn abort(&self);
}
#[cfg(feature = "stm32f4")] pub struct HwSpi1Dma;         // Empfang DMA2 Strom 2, Senden DMA2 Strom 3, Kanal 3
#[cfg(feature = "stm32f4")] pub fn enable_dma2();
```

## Vorgaben
- Ströme: C nimmt ohne Vorgabe zuerst Strom 0 für den Empfang. Der JHEF405PRO belegt Strom 0 aber mit ADC1 (`ADC1_DMA_OPT 0`), darum fest die zweite Möglichkeit: Strom 2. Beides Kanal 3.
- Bits SxCR: EN 0, DMEIE 1, TEIE 2, HTIE 3, TCIE 4, DIR 6 (Speicher → Peripherie), MINC 10, PL 16-17, CHSEL 25-27. Merker je Strom: FEIF 0, DMEIF 2, TEIF 3, HTIF 4, TCIF 5; im Register `LISR`/`LIFCR` verschoben um 0, 6, 16, 22 für Strom 0 bis 3.
- `start`: Merker beider Ströme löschen, beide CR = 0, warten bis EN beider 0 liest (höchstens 1000 Abfragen, sonst nichts starten), FCR = 0 (Direktbetrieb), NDTR, PAR, M0AR schreiben, dann CR: Empfang = Kanal, PL mittel (1), MINC, TCIE, TEIE; Senden = Kanal, PL niedrig (0), MINC, DIR, TEIE. Danach EN zuerst beim Senden, dann beim Empfang, zuletzt `set_requests(true)`.
- `on_rx_interrupt`: TEIF → `abort`, `Failed`; TCIF → Merker löschen, beide CR = 0, Anforderungen aus, `Done`; sonst `Spurious` ohne Änderung an CR.
- `abort` wie `spiInternalAbortDMA`: beide CR = 0, Anforderungen aus, auf Ende von BSY warten (höchstens 10000 Abfragen), `drain`, Merker löschen.
- `len` 0: nichts starten.
- `HwSpi1Dma` ist ein leerer Typ, damit Interrupt und Hauptschleife ihn frei erzeugen können. Er erlaubt Zugriffe nur über `stm32_metapac::DMA2` und `SPI1`; jeder rohe Zugriff mit `// SAFETY:`.
- Modell im Test: protokolliert alle Zugriffe; Testfehler, wenn NDTR/PAR/M0AR/FCR bei gesetztem EN geschrieben werden, wenn EN bei stehenden Merkern gesetzt wird oder wenn die Anforderung vor beiden EN kommt. EN liest sich nach dem Ausschalten noch zweimal als 1.
- Tests: vollständige Schreibfolge und Endwerte beider CR als Zahl (Empfang 0x06010415, Senden 0x06000445); `Done`, `Failed`, `Spurious`; Abbruch mitten in der Übertragung, danach neuer Start; EN bleibt hängen.

## Nicht im Umfang
- Pufferverwaltung und NVIC (T-625)

## Fertig wenn
- Alle Tests bestanden
