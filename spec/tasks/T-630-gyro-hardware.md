+++
id = "T-630"
title = "F405: Gyro lesen per Interrupt und DMA"
status = "done"
layer = "board"
depends = ["T-600", "T-605", "T-610", "T-615", "T-620", "T-625"]
requirements = ["REQ-GYRO-001", "REQ-SAFE-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/gyro_hw.rs", "crates/bf-fw-stm32/Cargo.toml", "firmware/f405/src/main.rs"]
context = [
  "firmware/f405/src/main.rs",
  "crates/bf-fw-stm32/src/gyro_wiring.rs",
  "crates/bf-drivers/src/gyro_read.rs:1-90~",
  "crates/bf-hal-stm32/src/spi.rs:1-70~",
  "crates/bf-hal-stm32/src/spi_dma.rs:1-70~",
  "crates/bf-hal-stm32/src/exti.rs:1-60~",
  "crates/bf-drivers/src/detect.rs",
  "crates/bf-drivers/src/imu.rs:1-70~",
  "crates/bf-hal-api/src/bus.rs",
  "crates/bf-fw-stm32/Cargo.toml",
]

[[test]]
id = "T-630-T1"
level = "host"
command = 'cargo clippy -p fw-f405 --bins --release --target thumbv7em-none-eabihf -- -D warnings && cargo clippy -p fw-f411 --bins --release --target thumbv7em-none-eabihf -- -D warnings && cargo test -p bf-fw-stm32 --features stm32f405'
measure = 'Übersetzung beider Firmwares, vorhandene Tests'
expect = 'Exitcode 0'

[[test]]
id = "T-630-T2"
level = "host"
command = 'cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405 && cargo xtask check-gpio && E=${CARGO_TARGET_DIR:-target}/thumbv7em-none-eabihf/release/fw-f405 && arm-none-eabi-nm $E | grep -E " T (EXTI15_10|DMA2_STREAM2)$" | wc -l | grep -qx 2'
measure = 'Layout, GPIO-Regel, eigene Handler für EXTI15_10 und DMA2_STREAM2 eingebunden'
expect = 'Exitcode 0'
verifies = ["REQ-SAFE-001"]
+++

# F405: Gyro lesen per Interrupt und DMA

## Ziel
Die geprüften Bausteine werden für die echte Hardware verbunden. Danach laufen die Messwerte des Sensors von selbst ein.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct GyroHw { … }
impl GyroHw {
    /// Pins, SPI, Erkennung, Einrichtung, EXTI. Blockiert bis zu 0,5 s; nur vor der Hauptschleife aufrufen.
    pub fn init(cfg: &Config, gpio: &'static Gpio, sysclk_hz: u32) -> Result<GyroHw, GyroError>;
    pub fn kind(&self) -> ImuKind;
    /// Neue Messwerte, falls vorhanden. Entscheidet beim ersten Aufruf ab 500 ms nach init über die Betriebsart.
    pub fn poll(&mut self, now_ms: u32) -> Option<Frame>;
    pub fn stats(&self) -> ReadStats;
}
pub fn on_exti_irq(mask: u32);   pub fn on_dma_irq();     // aus den Interrupt-Handlern in main.rs
```
`GyroError`: Verdrahtungsfehler aus T-625, `NotFound`, `InitFailed`.

## Vorgaben
- Vorhanden: `Gpio::configure(pin, Mode::Input | Mode::Output { high } | Mode::Alternate { af })` und `Gpio::write(pin, high)` in `bf-hal-stm32/src/gpio.rs`, beide `Result`; `write` ist auch im Interrupt erlaubt. `Stm32Clock` (Trait `Clock`: `micros`, `millis`, `cycles`) in `time.rs`.
- Statische Daten: `static READER: GyroReader`, ein Puffer für Senden und einer für Empfang (je 16 Byte, 4-Byte-Ausrichtung) in einem Typ mit `UnsafeCell` und `unsafe impl Sync`, Begründung als `// SAFETY:`. Kein `static mut`. Normale `static` liegen im SRAM ab 0x20000000; das CCM (0x10000000) kann der DMA nicht erreichen.
- `SensorBus` für einen privaten Typ mit `Spi<HwSpi1>`, `&'static Gpio` und CS-Pin: jede Übertragung CS low, `transfer`, CS high; Registeradresse und Daten in **einer** CS-Phase. Höchstens 32 Byte in einem Puffer auf dem Stapel, längere Blöcke (BMI270) stückweise bei gehaltenem CS mit `Spi::write`. SPI-Fehler merken; danach liefert `init` `InitFailed`. Warten über den Zykluszähler von `Stm32Clock`.
- Reihenfolge `init`: Verdrahtung prüfen → CS als Ausgang high → SPI-Takt und Pins (AF) → `Spi::init` → warten bis 100 ms nach dem Start → `detect` → `init` → Sendepuffer füllen (Byte 0 = Startregister | 0x80, Rest 0xFF, beim BMI270 0x00) → DMA2 und Syscfg einschalten → EXTI steigend, freigeben → NVIC: EXTI-Interrupt und `DMA2_STREAM2` Priorität 0.
- `on_exti_irq`: `Exti::take_pending(mask)`, nur bei der eigenen Leitung `READER.on_exti(...)`. `DmaRead::start` = CS low und `SpiDma::start`; `abort` = `SpiDma::abort` und CS high.
- `on_dma_irq`: bei `Done` CS high und `READER.on_dma_done`; bei `Failed` nur CS high.
- Solange die Betriebsart `Init` ist, darf der Interrupt den Bus nicht benutzen. In `IntDma` benutzt nur noch der Interrupt den Bus.
- Nach dem Füllen des Sendepuffers und vor dem Freigeben von EXTI `core::sync::atomic::fence(Ordering::SeqCst)`, sonst darf der Compiler das Schreiben hinter den DMA-Start schieben.
- 500 ms sind nötig, weil der BMI270 mit 3200 Hz für mehr als 1000 Flanken 313 ms braucht. Vorher liefert `poll` `None`.
- `poll` in `IntDma`: `take_data_ready`, dann Puffer mit `begin_copy`/`end_copy` byteweise per `read_volatile` kopieren, `ImuKind::decode`. In `Int` bei Datenmeldung, in `NoInt` höchstens einmal je Millisekunde: blockierend lesen, Länge und Startregister aus `layout`.
- `main.rs` des F405: Handler `EXTI0` bis `EXTI4`, `EXTI9_5`, `EXTI15_10` mit den Masken 0x0001, 0x0002, 0x0004, 0x0008, 0x0010, 0x03E0, 0xFC00 und `DMA2_STREAM2`.
- Auf dem F411 muss das Modul mitübersetzen, wird aber nicht benutzt; `main.rs` dort bleibt unverändert.
- Unbenutztes ist bis T-640 erlaubt: `#[allow(dead_code)]` mit Verweis auf T-640.

## Nicht im Umfang
- Hauptschleife (T-640), Filter, zweites Gyro, SPI2 und SPI3

## Fertig wenn
- Tests bestanden
- **Vor dem Hardwaretest prüft ein starkes Modell oder ein Mensch diese Datei**
