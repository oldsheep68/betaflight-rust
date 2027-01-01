+++
id = "T-1662"
title = "ExpressLRS: Timer und Takt des Senders"
status = "done"
layer = "core"
depends = ["T-1660"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/phase.rs", "crates/bf-elrs/tests/phase.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:93-105",
  "crates/bf-elrs/src/lib.rs:130-155",
  "crates/bf-elrs/src/lib.rs:365-391",
  "crates/bf-elrs/src/lib.rs:198-216",
  "crates/bf-elrs/src/lib.rs:255-345",
  "ref/betaflight/src/main/drivers/rx/expresslrs_driver.c:84-180",
  "ref/betaflight/src/main/rx/expresslrs.c:126-180",
  "ref/betaflight/src/main/rx/expresslrs.c:490-555",
  "crates/bf-elrs/tests/common/mod.rs:270-315",
  "crates/bf-elrs/tests/common/mod.rs:695-713",
]

[[test]]
id = "T-1662-1"
level = "host"
command = 'cargo test -p bf-elrs --test phase'
measure = 'Jeder Überlauf des Timers in 24 Funkstrecken gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Timer und Takt des Senders

## Ziel
Der Timer folgt dem Takt des Senders: Jede Runde vergleicht die Zeit des Pakets mit der eigenen und verschiebt den nächsten Überlauf.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl Timer {
    /// Neuer Paketabstand; Rückgabe ist der Nachladewert. C: expressLrsUpdateTimerInterval
    pub fn set_interval(&mut self, us: u16) -> u16;
    /// Ein Überlauf: welche Flanke, und der Nachladewert der nun laufenden Hälfte. C: expressLrsOnTimerUpdate
    pub fn advance(&mut self) -> (Edge, u16);
    /// Nachladewert beim Start, erste Flanke Tock. C: expressLrsTimerResume
    pub fn start(&mut self) -> u16;
    /// C: expressLrsTimerStop
    pub fn stop(&mut self);
    /// Begrenzt auf den halben Abstand. C: expressLrsUpdatePhaseShift
    pub fn shift(&mut self, us: i32);
}
impl Phase {
    /// Filter und Zeiten; raw_us bis delta_us bleiben. C: expressLrsPhaseLockReset
    pub fn reset(&mut self);
}
impl<H: Hardware> Link<H> {
    /// Überlauf des Timers. C: expressLrsOnTimerUpdate mit expressLrsOnTimerTickISR und expressLrsOnTimerTockISR
    pub fn on_timer(&mut self) -> Edge;
}
```

## Vorgaben
- `on_timer`: zuerst `advance`, dann `hw.timer_reload(…)`, dann die Arbeit der Flanke. `rxHandleFromTick` und `rxHandleFromTock` macht der Aufrufer anhand der Rückgabe.
- Reihenfolge bei `Tick`: Takt nachführen (`updatePhaseLock`), Paketzähler (nicht beim Koppeln), Empfangsgüte merken, neue Periode nur ohne gesendete Telemetrie, Merker löschen.
- `advance` bei `Tock`: Der Nachladewert enthält `shift_us`, danach ist `shift_us` 0. Bei `Tick` bleibt `shift_us` stehen.
- `start` gibt den halben Abstand ohne `- 1` zurück, `set_interval` und `advance` mit `- 1`. Alles in `i32`, erst das Ergebnis mit `as u16`.
- `timerReconfigureTimeBase` braucht den grössten erwarteten Wert, in Rust entfällt er: `Hardware::timer_setup(reload)` bekommt nur den Nachladewert aus `set_interval`.
- Abstand der Zeiten mit `wrapping_sub` und `as i32`. `phaseLockEprReset` am Ende immer, auch ohne Verbindung.
- `>> 1` und `>> 2` auf negativen Zahlen rechnen arithmetisch, nicht mit `/` ersetzen. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben in die Testdatei: `mod common; use common::*;`. `World::new(v4, rate, seed)` ist eine simulierte Funkstrecke mit Sender, Verlusten, Uhrabweichung und Telemetrie, der Empfänger darin ist das C-Original. Ablauf je Schritt:
```rust
let step = w.next();          // nächstes Ereignis, die Uhr steht darauf
let mut r = w.rust();         // Link<Sim> im selben Zustand wie C, hw.events ist leer
let out = w.apply(step);      // derselbe Schritt in C
```
Danach den Schritt in Rust ausführen, falls er zu dieser Aufgabe gehört, und vergleichen: Rückgabe mit `out`, `r.hw.events == out.events`, dann `same(&r, &w.c, "…")` für den ganzen Zustand. Andere Schritte nur in C ausführen. `w.connect()` läuft bis zur Verbindung.
- Beide Versionen, alle sechs Betriebsarten, Startwerte 1 bis 3 für `seed`, je 20000 Schritte: Bei `Step::Timer` ist die Flanke in Rust gleich `Edge::Tock`, wenn vor dem Schritt `w.c.state().tock_next` 1 war; Befehle und Zustand gleich
- Dieselben Strecken mit `w.jitter = 400`; mindestens einmal muss `timer_state` 2 und `offset_ticks` ungleich 0 vorkommen (im Test zählen)
- `set_interval`, `start`, `stop`, `shift` einzeln: `set_interval(6666)` liefert 3332, `start` danach 3333; `shift(5000)` ergibt 3333, `shift(-5000)` ergibt -3333
- `reset` löscht beide Zeiten und die Filter, `offset_us` bleibt

## Nicht im Umfang
- Wann der Timer startet und stoppt (T-1668, T-1670)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
