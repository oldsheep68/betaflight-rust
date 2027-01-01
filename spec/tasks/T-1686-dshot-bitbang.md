+++
id = "T-1686"
title = "DShot über GPIO-Ports (Bitbang): Ausgabe, Antwort, Fehlerbehandlung"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/dshot_port.rs", "crates/bf-hal-stm32/tests/dshot_port.rs"]
context = [
  "crates/bf-hal-stm32/src/motor.rs",
  "crates/bf-hal-stm32/src/timer.rs:pub",
  "crates/bf-hal-stm32/tests/common/mod.rs:pub",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:143-177",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:179-195",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:317-368",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:425-443",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:690-720",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:722-789",
  "ref/betaflight/src/platform/STM32/dshot_bitbang_stdperiph.c:78-109",
  "ref/betaflight/src/platform/STM32/dshot_bitbang_stdperiph.c:132-177",
  "ref/betaflight/src/platform/STM32/dshot_bitbang_stdperiph.c:180-212",
  "ref/betaflight/src/platform/STM32/dshot_bitbang_stdperiph.c:215-259",
]

[[test]]
id = "T-1686-1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test dshot_port'
measure = 'Register und übertragene Wörter nach jedem Schritt gegen das C-Original, F405 und F411'
expect = 'gleich'
verifies = ["REQ-DSHOT-001"]
+++

# DShot über GPIO-Ports (Bitbang): Ausgabe, Antwort, Fehlerbehandlung

## Ziel
Ein DMA-Strom je GPIO-Port schreibt die Pegel aller Motoren dieses Ports nach BSRR, getaktet von TIM1 oder TIM8. Mit Telemetrie tastet derselbe Strom danach den Port ab.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Lies `crates/bf-hal-stm32/src/timer.rs`, `src/pwm_output.rs` und `tests/pwm_output.rs` ganz: Sie sind fertig und geprüft und zeigen, wie ein Treiber und sein Test aussehen.

## Schnittstelle
```rust
pub struct Buffers { pub output: [[u32; 51]; MAX_PORTS], pub input: [[u16; 140]; MAX_PORTS] }   // Default von Hand: alles 0
pub struct DshotPort<M: Mmio> { /* Registerzugang, Setup, Puffer, Zustand je Port */ }
impl<M: Mmio> DshotPort<M> {
    /// Pins als Ausgang auf low, sofort nach dem Start. C: dshotBitbangDevInit, `C-FIX(F-119)`
    pub fn hold_low(mmio: &M, setup: &Setup);
    /// Ports, Timer und Ströme. `None`: falsche Betriebsart, Proshot, Port ohne Taktgeber, Strom hält nicht an. C: bbPostInit
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self>;
    /// Alle Antworten sind da oder überfällig; der Aufrufer fragt vor `reply` und `write` so lange. C: ein Durchgang von
    /// bbTelemetryWait, `waited_us` zählt ab dem ersten Aufruf
    pub fn ready(&mut self, waited_us: u32) -> bool;
    /// Abtastwerte und Bitnummer eines Motors, `None`: abgebrochen oder ohne Telemetrie
    pub fn reply(&self, motor: usize) -> Option<(&[u16], u8)>;
    /// Ein Paket je Motor. C: bbUpdateInit, bbWriteInt, bbUpdateComplete
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32);
    /// C: bbDMAIrqHandler
    pub fn on_interrupt(&mut self, stream: Stream);
    /// Zahl der gescheiterten Pakete. C: debug[2] in bbCheckLastFrame
    pub fn failures(&self) -> u32;
}
```

## Vorgaben
- Taktgeber: PSC 0, ARR `clock_hz / (bit_rate * 3) - 1`, Kanal wie `bbTimerChannelInit` (PWM-Modus 1, Polarität low, Vergleichswert 10, kein Preload, Ruhepegel an, kein `enable_outputs`), ARPE und CEN an. `output_channel` schaltet Preload an, deshalb hier eine private Funktion.
- Empfang: Abtastrate `bit_rate * 3 * 5 * 2 * 3 / 24`, ARR `clock_hz / rate - 1`, 140 Halbwörter von IDR; Wartezeit höchstens `(140 * 1000000 / rate) * 5 / 4` µs. Ein gesendetes Paket gilt nach `51 * 1000000 / (bit_rate * 3) * 2` µs als hängend.
- SxCR Ausgabe: DIR 1<<6, MINC 1<<10, PSIZE 2<<11, MSIZE 2<<13, Vorrang 2<<16, TCIE 1<<4. Empfang: PSIZE 1<<11, MSIZE 2<<13, Vorrang 3<<16, MINC, TCIE, Richtung 0. SxFCR 0x24. Ziel BSRR (+0x18), Quelle IDR (+0x10).
- Umkehrung nur nach `bidirectional`. Ruhepegel: mit Telemetrie high, sonst low, immer das ganze Wort nach BSRR (`C-FIX(F-121)`). Widerstand aus `line.inverted` (`PullTo::Low`, sonst `High`).
- Reihenfolge beim Wechsel zur Ausgabe: Strom anhalten, warten, Ruhepegel, MODER in einem Zugriff für alle Pins des Ports, Strom, ARR. Hält der Strom nicht an, bleibt der Pin Eingang und das Paket entfällt.
- Der Zeitpunkt des Sendens wird am Ende von `write` gemerkt. Alle Kanäle eines Taktgebers in einem Zugriff auf DIER einschalten.
- Fehler (TEIF, DMEIF, FEIF im Interrupt): `bbDMAServiceFlags` in `ref/betaflight/src/platform/common/stm32/dshot_bitbang_impl.h` nachlesen; der Port wird beim nächsten `write` neu geladen.
- Der Puffer der Ausgabe wird in `new` einmal vorbereitet, `write` ändert nur die mittleren Wörter.
- Speicheradressen für M0AR: `core::ptr::from_ref(..).addr() as u32`; vor dem Start und vor dem Lesen `compiler_fence(SeqCst)`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`. Register nur über `Mmio` und die Bausteine in `timer.rs`. Fehlt dort etwas, eine private Funktion im eigenen Modul schreiben, `timer.rs` nicht ändern.

## Tests
`mod common; use common::*;`. `c_side(chip, &cfg)` ist der C-Treiber, `Sim::like(chip, &hw)` das Registermodell für Rust; beide vor `motor_init` anlegen. `setup(chip, &hw, mode, protocol, bidirectional)` liefert die Aufteilung (nach `c_side`, vor `motor_init` aufrufen). C einrichten: `motor_init(4)`, `motor_post_init()`, `motor_enable()`. Zeit in C: `hw.set("bf_time", us)`; bei Bitbang mit Telemetrie zuerst `hw.on_micros(1, None)`, sonst steht die Uhr. Ein Strom läuft fertig: C `hw.finish(controller, stream)` (löst den Interrupt aus), Rust `sim.complete(strom, marke)` und danach `treiber.on_interrupt(strom, zeit)`; beide geben die übertragenen Wörter zurück. Empfang: C `hw.receive(controller, stream, &werte)`, Rust `sim.receive(strom, marke, &werte)`. `marke` ist eine beliebige Referenz auf den Heap, z. B. `&*Box::leak(Box::new(0u8))`, die Puffer kommen aus `Box::leak(Box::default())`. Nach jedem Schritt `same(&sim, &hw, "…")` und `sim.check()`. Pakete für Rust: `bf_drivers::dshot::packet`, in C derselbe Wert über `motor_write` (Werte 48 bis 2047, als `f32`). `bf-drivers` ist als dev-dependency eingetragen.
Einstellungen: `dev_motorProtocol` 5 bis 7, `dev_useDshotBitbang = 1`, `dev_useDshotTelemetry`, `dev_useBurstDshot = 0`. Mit Telemetrie wartet C selbst in `motor_write`: Alle Empfänge vorher abschliessen.
- F405 und F411, drei Protokolle, mit und ohne Telemetrie: 30 Runden im Abstand von 500 µs mit zufälligen Werten; Wörter und Register gleich
- Mit Telemetrie `samples(&[(pin, wert), …], 20)` an beide Seiten geben; `bf_drivers::dshot_bitbang::Decoder` liest aus `reply` denselben Wert, der in C in `hw.telemetry(motor)` steht
- `hold_low`: Alle Motorpins sind Ausgang und low, mit und ohne Telemetrie (F-119)
- Hängendes Paket: `sim.complete` weglassen, nächstes `write` nach Ablauf der Zeit lädt den Strom neu und sendet, `failures()` ist 1; gleich in C
- Hängender Empfang: `ready` wird nach der Wartezeit wahr, `reply` ist `None`, das nächste Paket geht hinaus
- DMA-Fehler: TEIF mit `sim.0.borrow_mut().poke` ins Statusregister setzen, `on_interrupt`, danach sendet das nächste `write` wieder
- `new` mit Proshot, mit `Mode::Channels` und mit einem Motor an einem Port ohne Taktgeber: `None`

## Nicht im Umfang
- Wahl der Taktgeber (T-1680), Dekodieren, DShot-Befehle, NVIC, Bitband

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-hal-stm32 --all-targets -- -D warnings` ohne Meldung
