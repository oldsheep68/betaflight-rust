+++
id = "T-1678"
title = "ExpressLRS: Knopf, Leuchte und ganze Flüge"
status = "done"
layer = "core"
depends = ["T-1660", "T-1662", "T-1664", "T-1666", "T-1668", "T-1670"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/front.rs", "crates/bf-elrs/tests/front.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:246-251",
  "ref/betaflight/src/main/rx/rx_spi_common.c:34-143",
  "ref/betaflight/src/main/rx/expresslrs.c:1286-1293",
  "crates/bf-elrs/tests/common/mod.rs:270-315",
  "crates/bf-elrs/tests/common/mod.rs:400-411",
  "crates/bf-elrs/tests/common/mod.rs:695-713",
  "crates/bf-elrs/tests/common/mod.rs:63-65",
  "crates/bf-config/src/gen_pg.rs:1275-1287",
  "crates/bf-elrs/tests/world.rs",
]

[[test]]
id = "T-1678-1"
level = "host"
command = 'cargo test -p bf-elrs --test front'
measure = 'Leuchte und Knopf gegen das C-Original; 20 Flüge zu 60 s, Rust und C nebeneinander ohne Kopieren'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Knopf, Leuchte und ganze Flüge

## Ziel
Kopplungsknopf und Leuchte des Empfängers, dazu der Nachweis, dass alle Teile zusammen über lange Zeit gleich bleiben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Leuchte. C: ledPin, ledInversion und die Zeiten in rx_spi_common.c
pub struct Led { /* invertiert, Pegel, Zeiten */ }
impl Led {
    /// Ausgeschaltet. C: rxSpiCommonIOInit
    pub fn new(inverted: bool) -> Self;
    /// Pegel für den Pin
    pub fn level(&self) -> bool;
    /// C: rxSpiLedBlinkBind
    pub fn blink_bind(&mut self, now_ms: u32);
    /// C: rxSpiLedBlinkRxLoss
    pub fn blink_loss(&mut self, now_ms: u32, packet: bool);
}
/// Knopf, gedrückt ist 0. C: lastBindPinStatus
pub struct Button { /* letzter Pegel */ }
impl Button {
    pub fn new(high: bool) -> Self;
    /// `true`: eben gedrückt. C: rxSpiCheckBindRequested, der Teil mit dem Pin
    pub fn pressed(&mut self, high: bool) -> bool;
}
/// Empfänger mit Knopf und Leuchte; beide fehlen auf vielen Boards.
pub struct Front { pub button: Option<Button>, pub led: Option<Led> }
impl Front {
    /// Ein Durchgang der Hauptschleife. `button`: Pegel am Knopf
    pub fn poll<H: Hardware>(&mut self, link: &mut Link<H>, ready: bool, button: bool) -> Poll;
}
```

## Vorgaben
- `Front::poll`: Knopf gedrückt → `link.bind()`, dann `link.poll(ready)`, dann die Leuchte: beim Koppeln (`link.binding` nach dem `poll`) `blink_bind`, sonst `blink_loss` mit `Poll::packet`.
- Die beiden Zeiten sind getrennt, 250 ms und 1000 ms. Die Vergleiche `(alt + abstand) > jetzt` laufen in C über; `wrapping_add` benutzen, damit das Verhalten gleich bleibt.
- `blink_loss`: Mit Paket leuchtet sie dauernd, die Zeit wird jedes Mal neu gesetzt.
- Ohne Knopf koppelt nur `Link::bind` (CLI und MSP). no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`mod common; use common::*;`
- Leuchte und Knopf: vor `c.start(…)` in C `c.c.write("rxSpiConfig_System", RxSpiConfig { ledIoTag: 5, bindIoTag: 4, ledInversion: …, … })` und `c.set_pin(4, true)`. Pegel der Leuchte in C: `c.c.read::<[bool; 8]>("bf_pin")[5]`. 30 s mit und ohne Sender, dann Knopf 0, 2 s, Knopf 1; nach jedem `poll` gleicher Pegel, beide Polungen
- Ganze Flüge: `World::new(v4, rate, seed)`, `let mut r = w.rust();` nur einmal am Anfang. Danach läuft jeder Schritt auf beiden Seiten: vor dem Schritt `r.hw.us`, `r.hw.ms` (aus `w.now as u32`, `/ 1000`) und bei `Packet` `r.hw.stats` setzen; `Packet` → `r.packet`, `Hop` → `r.hop_due`, `TelemetryDue` → `r.telemetry_due`, `Telemetry` → `r.telemetry` (vorher `r.frame = w.c.next_frame()` vor dem Schritt in C), `Timer` → `r.on_timer`, `Poll` → `r.poll(true)`. Rückgaben, `r.hw.events` (danach leeren) und `same` nach jedem Schritt
- 20 Flüge zu 60 s simulierter Zeit: beide Versionen, zehn Startwerte, Betriebsart `seed % 6`. Unterwegs zufällig: Sender 0,1 bis 8 s aus, Betriebsart, Verhältnis und Schaltermodus wechseln, Modellnummer setzen, MSP-Anfragen, Verluste 0 bis 50 %, einmal koppeln
- Der Test läuft in unter 60 s; sonst weniger Schritte vergleichen, nicht weniger Flüge

## Nicht im Umfang
- Auswahl des Empfängers beim Start, Anbindung an Aufgaben und Boards

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
