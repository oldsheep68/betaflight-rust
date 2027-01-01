+++
id = "T-610"
title = "SPI der STM32F4: Einrichten und blockierende Übertragung"
status = "done"
layer = "driver"
depends = ["T-400"]
requirements = ["REQ-GYRO-003"]
targets = []
paths = ["crates/bf-hal-stm32/src/spi.rs", "crates/bf-hal-stm32/tests/spi.rs"]
context = [
  "ref/betaflight/src/platform/STM32/bus_spi_stdperiph.c:45-110",
  "ref/betaflight/src/platform/STM32/bus_spi_stdperiph.c:163-184",
  "ref/betaflight/src/platform/common/stm32/bus_spi_hw.c:163-167",
  "ref/betaflight/src/platform/common/stm32/bus_spi_hw.c:206-213",
  "crates/bf-hal-stm32/src/chip.rs:18-35",
  "crates/bf-hal-stm32/src/flash.rs:36-62",
  "crates/bf-hal-stm32/src/lib.rs",
]

[[test]]
id = "T-610-T1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test spi'
measure = 'Registermodell: Einrichtung, Übertragung, Zeitüberschreitung; Teiler für alle Takte'
expect = 'alle bestanden'

[[test]]
id = "T-610-T2"
level = "host"
command = 'cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings && cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f411 -- -D warnings'
measure = 'Übersetzung für beide Chips'
expect = 'Exitcode 0'
+++

# SPI der STM32F4: Einrichten und blockierende Übertragung

## Ziel
SPI-Übertragungen für das Einrichten des Sensors. Die Logik läuft gegen ein Registermodell am PC, die Registerzugriffe selbst sind so dünn wie möglich.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub trait SpiRegs {
    fn read_cr1(&mut self) -> u32;  fn write_cr1(&mut self, v: u32);
    fn read_cr2(&mut self) -> u32;  fn write_cr2(&mut self, v: u32);
    fn read_sr(&mut self) -> u32;   fn read_dr(&mut self) -> u8;  fn write_dr(&mut self, v: u8);   // DR als Byte
    fn cycles(&mut self) -> u32;    fn cycles_per_us(&self) -> u32;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum SpiError { Timeout }
/// Takt des Busses, an dem die SPI hängt: 2 und 3 an APB1, alle anderen an APB2.
pub fn bus_clock(chip: &Chip, spi: u8, sysclk_hz: u32) -> u32;
/// Kleinste Zweierpotenz 2..=256 mit `bus_hz / divisor <= max_hz`, sonst 256.
pub fn divisor(bus_hz: u32, max_hz: u32) -> u16;
pub fn br_bits(divisor: u16) -> u32;
pub struct Spi<R: SpiRegs> { … }
impl<R: SpiRegs> Spi<R> {
    pub fn new(regs: R) -> Self;
    pub fn init(&mut self);
    pub fn set_divisor(&mut self, divisor: u16);
    /// Sendet und empfängt gleichzeitig: `buf` wird durch die empfangenen Bytes ersetzt.
    pub fn transfer(&mut self, buf: &mut [u8]) -> Result<(), SpiError>;
    pub fn write(&mut self, data: &[u8]) -> Result<(), SpiError>;
    pub fn regs(&mut self) -> &mut R;
}
#[cfg(feature = "stm32f4")] pub struct HwSpi1;                       // impl SpiRegs über stm32_metapac::SPI1
#[cfg(feature = "stm32f4")] pub fn enable_spi1();                    // Takt ein, Reset setzen und lösen (APB2)
```

## Vorgaben
- Bits CR1: CPHA 0x0001, CPOL 0x0002, MSTR 0x0004, BR 0x0038, SPE 0x0040, LSBFIRST 0x0080, SSI 0x0100, SSM 0x0200, DFF 0x0800. SR: RXNE 0x01, TXE 0x02, OVR 0x40, BSY 0x80. Quelle: `stm32f4xx.h`, RM0090.
- `init`: CR2 = 0; CR1 = MSTR | SSM | SSI | CPOL | CPHA mit Teiler 8 und ohne SPE schreiben, danach SPE setzen. Betriebsart 3, 8 Bit, höchstwertiges Bit zuerst.
- `set_divisor`: SPE aus, BR ändern, SPE ein; andere Bits unverändert.
- `br_bits`: auf 2 bis 256 begrenzen, auf die nächste Zweierpotenz aufrunden, `(trailing_zeros(divisor) - 1) << 3`.
- C rechnet immer mit `SystemCoreClock / 2` und halbiert den Teiler für SPI2 und SPI3 nachträglich. Beim F411 ist das falsch (F-015): APB2 läuft dort ungeteilt, SPI1 bekäme 48 statt 24 MHz. Rust rechnet mit dem wirklichen Bustakt `sysclk / ppre1_div` bzw. `sysclk / ppre2_div`.
- Sollwerte: F405, 168 MHz, SPI1 (84 MHz): 24 MHz → 4, 20 MHz → 8, 10 MHz → 16, 1 MHz → 128. F405, SPI3 (42 MHz): 24 MHz → 2, 10 MHz → 8. F411, 96 MHz, SPI1: 24 MHz → 4, 20 MHz → 8, 1 MHz → 128. `max_hz` 0 → 256.
- Test für den F405: Für alle Grenzen von 0,5 bis 30 MHz stimmt der wirkliche Takt mit dem überein, was die C-Formel ergibt; sie steht dafür im Test nachgebaut.
- C wartet ohne Zeitgrenze auf TXE und RXNE. Rust begrenzt jedes Warten auf 1000 µs (Zykluszähler, `wrapping_sub`) und gibt `Timeout` zurück.
- `HwSpi1` schreibt DR als **Byte** (sonst sendet die Hardware 16 Bit): Zeiger auf DR nach `*mut u8` wandeln, `write_volatile`, mit `// SAFETY:`.
- Kein GPIO in dieser Datei.
- Das Modell im Test bildet ab: TXE erst nach n Abfragen, RXNE erst nach dem Senden, Schreiben ohne SPE oder ohne TXE ist ein Testfehler, Lesen von DR löscht RXNE, zweites Senden vor dem Lesen setzt OVR. Es antwortet mit `gesendet ^ 0xA5`.
- Tests: Registerfolge von `init`: CR2 = 0, CR1 = 0x0317, CR1 = 0x0357; `br_bits` für alle Teiler 0 bis 300; Übertragung mit 0, 1, 15 und 329 Byte; Zeitüberschreitung bei TXE und bei RXNE; danach wieder benutzbar.

## Nicht im Umfang
- DMA (T-615), Pins und CS (T-625)

## Fertig wenn
- Alle Tests bestanden
