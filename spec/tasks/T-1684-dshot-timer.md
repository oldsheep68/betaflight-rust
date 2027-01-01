+++
id = "T-1684"
title = "DShot über Timer: Ausgabe, Burst und Antwort des Reglers"
status = "done"
layer = "core"
depends = ["T-1682"]
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/dshot_timer.rs", "crates/bf-hal-stm32/tests/dshot_timer.rs"]
context = [
  "crates/bf-hal-stm32/src/motor.rs",
  "crates/bf-hal-stm32/src/timer.rs:pub",
  "crates/bf-hal-stm32/tests/common/mod.rs:pub",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:67-112",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:116-150",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:153-180",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:182-221",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:303-453",
  "ref/betaflight/src/platform/common/stm32/pwm_output_dshot_shared.c:265-337",
]

[[test]]
id = "T-1684-1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test dshot_timer'
measure = 'Register und übertragene Wörter nach jedem Schritt gegen das C-Original, F405 und F411'
expect = 'gleich'
verifies = ["REQ-DSHOT-001"]
+++

# DShot über Timer: Ausgabe, Burst und Antwort des Reglers

## Ziel
DShot und Proshot mit einem DMA-Strom je Motor oder einem je Timer (Burst). Mit Telemetrie schaltet der Kanal nach dem Paket auf Empfang.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Lies `crates/bf-hal-stm32/src/timer.rs`, `src/pwm_output.rs` und `tests/pwm_output.rs` ganz: Sie sind fertig und geprüft und zeigen, wie ein Treiber und sein Test aussehen.

## Schnittstelle
```rust
/// Zeile je Motor, beim Burst je Timer
pub struct Buffers(pub [[u32; 72]; MAX_MOTORS]);   // Default von Hand: alles 0
pub struct DshotTimer<M: Mmio> { /* Registerzugang, Setup, Puffer, Zustand */ }
impl<M: Mmio> DshotTimer<M> {
    /// Richtet alles ein, sendet nichts. `None`: falsche Betriebsart, Strom fehlt oder hält nicht an.
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self>;
    /// Ein Paket je Motor. `false`: Die Antwort läuft noch, es wurde nichts geändert (F-120).
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) -> bool;
    /// Strom fertig. C: motor_DMA_IRQHandler
    pub fn on_interrupt(&mut self, stream: Stream, now_us: u32);
    /// Antworten seit dem letzten Paket, danach sind die Kanäle wieder Ausgänge. `None`: keine Antwort des Motors,
    /// 0xFFFF: ungültig. `false`: Die Antwort läuft noch, `out` und Register unverändert. C: pwmTelemetryDecode
    pub fn replies(&mut self, now_us: u32, out: &mut [Option<u32>; MAX_MOTORS]) -> bool;
}
```
Der Aufrufer ruft je Takt `replies` und danach `write`.

## Vorgaben
- `new` ist `pwmDshotMotorHardwareConfig` für alle Motoren; `dshotPwmEnableMotors` danach ändert nichts mehr. Takt von Timer und DMA mit `enable_clock` und `enable_dma_clock`.
- PSC: `lrintf(clock_hz as f32 / counter_hz as f32 + 0.01) - 1`, ARR `period() - 1`. Widerstand: `PullTo::Low`, wenn `line.inverted`, sonst `High`; Pin schnell (`fast = true`). Telemetrie kehrt nur die Polarität um (`invert = bidirectional`) und schreibt am Ende von `new` 0xFFFF in CCRx.
- SxCR: Richtung zur Peripherie 1<<6, MINC 1<<10, PSIZE 2<<11, MSIZE 2<<13, Vorrang hoch 2<<16, TCIE 1<<4. SxFCR: Kanal 0x24 (FIFO an, ein Viertel), Burst 0x27 (voll). Der Test vergleicht jedes Register, Abweichungen dort ablesen.
- NDTR: 18 Wörter DShot, 6 Proshot, Burst das Vierfache. Burst schreibt nach DMAR, DCR ist 0x030D, Anforderung ist UDE (DIER Bit 8). Kein Burst zusammen mit `bidirectional`: `new` gibt `None`.
- Wörter: `bf_drivers::dshot::load_dma` und `load_dmar` mit 7 und 14, Proshot mit `bf_drivers::dshot_edges::load_proshot`. `bf-drivers` ist als dependency eingetragen.
- Reihenfolge beim Schreiben: erst alle Puffer und Ströme, dann je Timer ARR, Zähler auf 0 und die DMA-Anforderungen aller Kanäle in einem Zugriff; so senden alle Motoren gleichzeitig.
- Interrupt: Strom und Anforderung aus, warten bis EN 0 ist (`stop`), alle Merker löschen, dann mit Telemetrie auf Empfang: 22 Werte, TCIE aus.
- `C-FIX(F-120)`: `replies` und `write` tun nichts, solange `now_us` weniger als 35 µs + 16 Bits (`1000000 * 16 * 20 / counter_hz`) nach dem Umschalten auf Empfang liegt; Zeiten mit `wrapping_sub`. Der Zeitpunkt des Umschaltens ist der des ersten Stroms.
- Antwort: `22 - NDTR` Flanken, über 7 mit `decode_edges` lesen, sonst `None`.
- Speicheradressen für M0AR: `core::ptr::from_ref(..).addr() as u32`. Vor dem Start der Ströme und vor dem Lesen `core::sync::atomic::compiler_fence(SeqCst)`; Puffer mit `read_volatile` braucht es dann nicht.
- Je DMA-Strom nur einmal einrichten: Beim Burst teilen sich die Motoren eines Timers den Strom. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`. Register nur über `Mmio` und die Bausteine in `timer.rs`. Fehlt dort etwas, eine private Funktion im eigenen Modul schreiben, `timer.rs` nicht ändern.

## Tests
`mod common; use common::*;`. `c_side(chip, &cfg)` ist der C-Treiber, `Sim::like(chip, &hw)` das Registermodell für Rust; beide vor `motor_init` anlegen. `setup(chip, &hw, mode, protocol, bidirectional)` liefert die Aufteilung (nach `c_side`, vor `motor_init` aufrufen). C einrichten: `motor_init(4)`, `motor_post_init()`, `motor_enable()`. Zeit in C: `hw.set("bf_time", us)`; bei Bitbang mit Telemetrie zuerst `hw.on_micros(1, None)`, sonst steht die Uhr. Ein Strom läuft fertig: C `hw.finish(controller, stream)` (löst den Interrupt aus), Rust `sim.complete(strom, marke)` und danach `treiber.on_interrupt(strom, zeit)`; beide geben die übertragenen Wörter zurück. Empfang: C `hw.receive(controller, stream, &werte)`, Rust `sim.receive(strom, marke, &werte)`. `marke` ist eine beliebige Referenz auf den Heap, z. B. `&*Box::leak(Box::new(0u8))`, die Puffer kommen aus `Box::leak(Box::default())`. Nach jedem Schritt `same(&sim, &hw, "…")` und `sim.check()`. Pakete für Rust: `bf_drivers::dshot::packet`, in C derselbe Wert über `motor_write` (Werte 48 bis 2047, als `f32`). `bf-drivers` ist als dev-dependency eingetragen.
Einstellungen in `config(&pins(chip), |m| …)`: `dev_motorProtocol` 5 bis 8, `dev_useBurstDshot` 0 oder 1, `dev_useDshotTelemetry`, `dev_useDshotBitbang = 0`, dazu einmal `dev_motorInversion = 1` (dann im Setup jedes `inverted` umkehren).
- F405 und F411, alle vier Protokolle, Kanäle, Burst, Kanäle mit Telemetrie (ohne Proshot): 30 Runden im Abstand von 500 µs mit zufälligen Werten; alle Wörter und Register gleich
- Mit Telemetrie je Runde und Motor zufällig: gültige Antwort (`edges(wert, start)`), verfälschte, keine. In C steht das Ergebnis nach dem nächsten `motor_write` in `hw.telemetry(motor)`: Rohwert gleich, Zähler der gelesenen und ungültigen Pakete gleich
- F-120: DShot150 mit Telemetrie, `write` 125 µs nach dem vorigen liefert `false`, alle Register bleiben gleich, `sim.check()` meldet nichts, der nächste Aufruf nach 250 µs sendet
- Gleichzeitig: Im Protokoll `sim.0.borrow_mut().log()` kommt je Timer genau ein Schreibzugriff auf DIER vor, der Anforderungen einschaltet
- `new` mit Burst und Telemetrie, mit `Mode::Port` und mit fehlendem Strom: `None`

## Nicht im Umfang
- DShot-Befehle, Prüfsumme und Umrechnung der Antwort (`bf-drivers`), NVIC, Bitbang

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-hal-stm32 --all-targets -- -D warnings` ohne Meldung
