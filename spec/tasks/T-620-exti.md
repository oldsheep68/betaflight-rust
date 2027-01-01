+++
id = "T-620"
title = "Externer Interrupt"
status = "done"
layer = "driver"
depends = ["T-400"]
requirements = ["REQ-GYRO-001", "REQ-SAFE-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/exti.rs", "crates/bf-hal-stm32/tests/exti.rs"]
context = [
  "ref/betaflight/src/platform/STM32/exti.c:74-92",
  "ref/betaflight/src/platform/STM32/exti.c:200-222",
  "ref/betaflight/src/platform/STM32/exti.c:270-300",
  "crates/bf-hal-stm32/src/gpio.rs:14-62",
  "crates/bf-hal-stm32/src/lib.rs",
]

[[test]]
id = "T-620-T1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test exti'
measure = 'Registermodell: alle 16 Leitungen, Ports A bis F, Merker'
expect = 'alle bestanden'

[[test]]
id = "T-620-T2"
level = "host"
command = 'cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings && cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f411 -- -D warnings && cargo xtask check-gpio'
measure = 'Übersetzung für beide Chips, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
verifies = ["REQ-SAFE-001"]
+++

# Externer Interrupt

## Ziel
Eine steigende Flanke am Datenausgang des Sensors löst einen Interrupt aus.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub trait ExtiRegs {
    fn read_exticr(&self, index: usize) -> u32;  fn write_exticr(&self, index: usize, v: u32);   // SYSCFG_EXTICR1..4 = Index 0..3
    fn read_imr(&self) -> u32;  fn write_imr(&self, v: u32);
    fn read_rtsr(&self) -> u32; fn write_rtsr(&self, v: u32);
    fn read_ftsr(&self) -> u32; fn write_ftsr(&self, v: u32);
    fn read_pr(&self) -> u32;   fn write_pr(&self, v: u32);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Edge { Rising, Falling, Both }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ExtiIrq { Exti0, Exti1, Exti2, Exti3, Exti4, Exti9_5, Exti15_10 }
pub fn irq_for_line(line: u8) -> Option<ExtiIrq>;
pub struct Exti<R: ExtiRegs> { pub regs: R }
impl<R: ExtiRegs> Exti<R> {
    pub fn configure(&self, pin: Pin, edge: Edge) -> bool;   // Leitung bleibt gesperrt; false: ungültiger Pin
    pub fn enable(&self, line: u8);  pub fn disable(&self, line: u8);
    /// Liest die anstehenden und freigegebenen Leitungen aus `mask` und quittiert genau diese.
    pub fn take_pending(&self, mask: u32) -> u32;
}
#[cfg(feature = "stm32f4")] pub struct HwExti;  #[cfg(feature = "stm32f4")] pub fn enable_syscfg();
```

## Vorgaben
- `configure`: erst sperren und Merker löschen, dann Port in 4 Bits von `EXTICR[line / 4]` (A = 0 … F = 5), dann RTSR/FTSR. Andere Leitungen unverändert.
- PR wird durch Schreiben einer 1 gelöscht: **nur** das eigene Bit schreiben, kein Lesen-Ändern-Schreiben.
- `Pin` prüfen mit `pin_exists(CHIP, pin)`; `line` über 15: nichts tun.
- `take_pending`: `IMR & PR & mask`, quittieren, zurückgeben.
- Der Pin selbst wird vom Aufrufer mit `Gpio::configure(pin, Mode::Input)` eingestellt; nach dem Reset ist kein Widerstand aktiv.
- `HwExti` als leerer Typ über `stm32_metapac::EXTI` und `SYSCFG`.
- Tests am Modell (PR mit richtigem Löschverhalten): alle 16 Leitungen mit 6 Ports; Nachbarleitungen bleiben; alle drei Flanken, auch Wechsel von Both auf Rising; Zuordnung der Interrupts; `take_pending` lässt fremde und gesperrte Leitungen stehen.

## Nicht im Umfang
- NVIC, Handler (T-625)

## Fertig wenn
- Alle Tests bestanden
