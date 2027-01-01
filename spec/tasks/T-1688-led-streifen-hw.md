+++
id = "T-1688"
title = "LED-Streifen: Ausgabe über Timer und DMA"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/led_strip.rs", "crates/bf-hal-stm32/tests/led_strip.rs"]
context = [
  "crates/bf-hal-stm32/src/motor.rs",
  "crates/bf-hal-stm32/src/timer.rs:pub",
  "crates/bf-hal-stm32/tests/common/mod.rs:pub",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "ref/betaflight/src/platform/STM32/light_ws2811strip_stdperiph.c:54-78",
  "ref/betaflight/src/platform/STM32/light_ws2811strip_stdperiph.c:80-209",
  "ref/betaflight/src/platform/STM32/light_ws2811strip_stdperiph.c:211-217",
  "ref/betaflight/src/platform/common/stm32/ledstrip_ws2811_stm32.c:75-106",
]

[[test]]
id = "T-1688-1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test led_strip'
measure = 'Register und übertragene Wörter gegen das C-Original, drei Farbreihenfolgen'
expect = 'gleich'
verifies = ["REQ-DSHOT-001"]
+++

# LED-Streifen: Ausgabe über Timer und DMA

## Ziel
WS2811, WS2812 und SK6812 am Pin des LED-Streifens.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Lies `crates/bf-hal-stm32/src/timer.rs`, `src/pwm_output.rs` und `tests/pwm_output.rs` ganz: Sie sind fertig und geprüft und zeigen, wie ein Treiber und sein Test aussehen.

## Schnittstelle
```rust
/// 32 LEDs zu höchstens 32 Bit und 42 Wörter Pause. C: WS2811_DMA_BUFFER_SIZE
pub const WORDS: usize = 32 * 32 + 42;
/// C: ledStripFormatRGB_e, 0 bis 2
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format { Grb, Rgb, Grbw }
pub struct LedStrip<M: Mmio> { /* … */ }
impl<M: Mmio> LedStrip<M> {
    /// `None`: kein Strom am Pin oder er hält nicht an. C: ws2811LedStripInit und ws2811LedStripHardwareInit
    pub fn new(mmio: M, line: &Line, format: Format, buffer: &'static mut [u32; WORDS]) -> Option<Self>;
    /// Ab 32 ohne Wirkung. C: ws2811LedStripUpdateTransferBuffer
    pub fn set(&mut self, index: usize, rgb: [u8; 3]);
    /// `false`: Die vorige Übertragung läuft noch. C: ws2811LedStripStartTransfer
    pub fn start(&mut self) -> bool;
    /// C: WS2811_DMA_IRQHandler
    pub fn on_interrupt(&mut self);
}
```

## Vorgaben
- PSC und ARR wie `timerGetPrescalerByDesiredMhz(tim, 48)` und `timerGetPeriodByPrescaler(tim, prescaler, 800000)` in `ref/betaflight/src/platform/STM32/timer_stdperiph.c` und `src/main/drivers/timer_common.c`; dort nachlesen, die Taktfrequenz ist `line.clock_hz`.
- Pin schnell, `PullTo::High`. Vorrang des Stroms sehr hoch (3<<16), SxFCR und übrige Bits aus dem Vergleich mit C ablesen.
- C schaltet im Interrupt erst den Strom ab und löscht dann nur TCIF; Rust löscht alle Merker mit `clear_flags`. Weicht deshalb nur HTIF ab, ist das gewollt: im Test vor `same` auch in C mit `hw.regs.write(strom.status() + 8, 0x3D << strom.shift())` löschen.
- Während `set` darf eine Übertragung laufen, wie in C. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`. Register nur über `Mmio` und die Bausteine in `timer.rs`. Fehlt dort etwas, eine private Funktion im eigenen Modul schreiben, `timer.rs` nicht ändern.

## Tests
`mod common; use common::*;`. `c_side(chip, &cfg)` ist der C-Treiber, `Sim::like(chip, &hw)` das Registermodell für Rust; beide vor `motor_init` anlegen. `setup(chip, &hw, mode, protocol, bidirectional)` liefert die Aufteilung (nach `c_side`, vor `motor_init` aufrufen). C einrichten: `motor_init(4)`, `motor_post_init()`, `motor_enable()`. Zeit in C: `hw.set("bf_time", us)`; bei Bitbang mit Telemetrie zuerst `hw.on_micros(1, None)`, sonst steht die Uhr. Ein Strom läuft fertig: C `hw.finish(controller, stream)` (löst den Interrupt aus), Rust `sim.complete(strom, marke)` und danach `treiber.on_interrupt(strom, zeit)`; beide geben die übertragenen Wörter zurück. Empfang: C `hw.receive(controller, stream, &werte)`, Rust `sim.receive(strom, marke, &werte)`. `marke` ist eine beliebige Referenz auf den Heap, z. B. `&*Box::leak(Box::new(0u8))`, die Puffer kommen aus `Box::leak(Box::default())`. Nach jedem Schritt `same(&sim, &hw, "…")` und `sim.check()`. Pakete für Rust: `bf_drivers::dshot::packet`, in C derselbe Wert über `motor_write` (Werte 48 bis 2047, als `f32`). `bf-drivers` ist als dev-dependency eingetragen.
Hier statt der Motoren: `config(&[(0x19, 1, 1)], |_| {})` (PA9), `line(&hw, 0x19)`, C mit `hw.led_init(0x19, format)`, `hw.led_color(i, rgb)`, `hw.led_start()`, Strom aus `line.stream`.
- F405 und F411, drei Formate, 20 Runden mit zufälligen Farben an allen 32 Plätzen: Wörter und Register gleich, Länge `hw.led_size()`
- Ein neuer Streifen ohne `set` sendet nur Nullbits und am Ende 42 Wörter 0
- `start` während der Übertragung: `false`, kein Zugriff auf Register; nach dem Interrupt wieder `true`
- `set(32, …)` ändert nichts; `new` ohne Strom: `None`

## Nicht im Umfang
- Farben, Muster und Helligkeit (T-890 und folgende)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-hal-stm32 --all-targets -- -D warnings` ohne Meldung
