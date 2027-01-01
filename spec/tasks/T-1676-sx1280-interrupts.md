+++
id = "T-1676"
title = "SX1280: Empfangen und Senden im Interrupt"
status = "done"
layer = "core"
depends = ["T-1662", "T-1666", "T-1668", "T-1670", "T-1674"]
requirements = ["REQ-ELRS-003"]
targets = []
paths = ["crates/bf-elrs/src/chain.rs", "crates/bf-elrs/tests/chain.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:490-575",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:137-192",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:630-723",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:723-771",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:825-873",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:895-923",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:947-954",
  "crates/bf-elrs/tests/common/chip.rs",
]

[[test]]
id = "T-1676-1"
level = "host"
command = 'cargo test -p bf-elrs --test chain'
measure = 'Zugriffe und Zustand über 200000 zufällige Interrupts gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-ELRS-003"]
+++

# SX1280: Empfangen und Senden im Interrupt

## Ziel
Die Kette vom Interrupt des Bausteins bis zum erneuten Empfang, ohne im Interrupt zu warten: Jeder Schritt startet eine Übertragung, der nächste folgt, wenn sie fertig und BUSY wieder 0 ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<B: Bus> Link<Sx1280<B>> {
    /// Steigende Flanke an DIO1. C: rxSpiExtiHandler mit sx1280ISR
    pub fn on_dio(&mut self);
    /// Fallende Flanke an BUSY. C: die Funktion in busyIntContext
    pub fn on_busy(&mut self);
    /// Übertragung fertig, `rx` ist die Antwort. C: die Rückrufe der busSegment_t
    pub fn on_transfer(&mut self, rx: &[u8]);
    /// Überlauf des Timers: `on_timer`, dann sx1280HandleFromTick oder sx1280HandleFromTock
    pub fn on_overflow(&mut self);
}
```

## Vorgaben
- Kern ist eine Funktion `go(op)`: BUSY 1 → `waiting = Some(op)`, `bus.watch_busy(true)`; BUSY 0 → `bus.watch_busy(false)` und gleich ausführen. `on_busy` holt `waiting`, schaltet `watch_busy(false)` und führt aus; ohne `waiting` tut es nichts.
- Ausführen heisst `running = Some(op)` und `bus.start(bytes)`:

| `Op` | Bytes | danach, in `on_transfer` |
|---|---|---|
| `GetIrq` | `15 00 00 00` | `reason` aus Bytes 2 und 3 (zuerst Bit 0 gesendet, dann Bit 1 empfangen), `ClearIrq` |
| `ClearIrq` | `97 FF FF` | `Broken`: nichts, der Timer bricht ab; `Received`: `GetAddress`; sonst `Receive` |
| `GetAddress` | `17 00 00 00` | `address` ist Byte 3, `ReadPacket` |
| `ReadPacket` | `1B address 00` und acht Nullen | Paket ab Byte 3, `GetStats` |
| `GetStats` | `1D 00 00 00` | `status` aus Bytes 2 und 3, Paket verarbeiten, Wechsel oder weiter |
| `SetFrequency` | `86` und drei Bytes | `hop_pending = false`, weiter |
| `Receive` | `82 00 FF FF` | Ende |
| `WriteTelemetry` | `1A 00` und das Paket | `Transmit` |
| `Transmit` | `83 00 FF FF` | Ende |

- Paket verarbeiten: `let ok = self.packet(&packet, dio_us)`. Dann `hop_due()`: ja → `hop_pending = true`, `SetFrequency`; nein → weiter.
- Weiter (C: `sx1280SetFreqComplete`): `telemetry_due()` → `hw.telemetry = self.telemetry()`, `WriteTelemetry`; sonst `Receive`.
- Ende (C: `sx1280EnableIRQs`): `hop_pending` → `SetFrequency`; sonst `since = None` und `bus.listen()`. Meldet `listen`, dass der Pin schon 1 ist, sofort `on_dio`.
- `on_dio`: `dio_us` immer setzen; nur wenn `since` leer ist, `since = Some(micros)` und `go(GetIrq)`.
- `on_overflow`: nach `Tick` prüfen, ob `since` mehr als 1000 µs her ist (`wrapping_sub`, als `i32`); dann `waiting = None`, `watch_busy(false)`, `since = None`, `listen()`. Nach `Tock`: `hop_due()` immer aufrufen; fällig oder `hop_pending` → `hop_pending = true`, und wenn `since` leer ist, `since = Some(micros)` und `go(SetFrequency)`.
- Läuft beim Abbruch noch eine Übertragung, bleibt `running` stehen. Solange `running` gesetzt ist, startet nichts Neues: `on_dio` und der Wechsel nach `Tock` tun dann nichts weiter (C hängt den Vorgang an die Warteschlange des Busses). Der nächste `Tock` holt den Wechsel nach.
- `on_transfer` mit zu kurzer Antwort oder ohne `running` tut nichts. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben: `#[path = "common/chip.rs"] mod common; use common::*;`. C: `CElrs::new(v4, true)` mit `start(settings, false)` (keine Telemetrierahmen, `r.frame` bleibt `None`), Rust: `Link::new(Sx1280::new(SimBus { us: 1_000_000, ..Default::default() }), version, cfg)`, `hw.begin()`, `init()`, `hw.bus.listen()`; Einstellungen auf beiden Seiten gleich. Beide laufen von da an ohne Kopieren nebeneinander.
- Eine Funktion `step(&mut c, &mut r, ereignis)` für: Uhr stellen (`c.set_time`, `r.hw.bus.us`), Paket ablegen und Flanke (`c.chip().receive(…)`, `r.hw.bus.chip.receive(…)`, `c.edge(DIO)`, `r.on_dio()`), Übertragung beenden (`c.transfer_done()`; `let rx = r.hw.bus.finish(); r.on_transfer(&rx)`), BUSY setzen (`c.set_pin(BUSY, …)`, `r.hw.bus.busy`) und beim Fallen die Flanke (`if c.edge(BUSY)`, `if r.hw.bus.watching { r.on_busy() }`), Überlauf (`c.timer()`, `r.on_overflow()`), Hauptschleife (`c.poll()`, `r.poll(true)`; nur bei BUSY 0 und ohne laufende Übertragung)
- Nach jedem Schritt: `c_events(&c)` gleich `std::mem::take(&mut r.hw.bus.events)`, `c.transferring()` gleich `running.is_some()`, `c.waits(BUSY)` gleich `watching`, `c.state()` gleich dem Zustand in Rust (mindestens `freq`, `nonce`, `fhss_index`, `connection`, `hopped`, `replied`)
- Gültige Pakete bildet der Test mit `c.crc(…)`: Abgleichpakete mit passender Kennung, danach Kanalpakete; Aufbau wie in `tests/common/mod.rs`, Funktion `transmit`. Zufällig ungültige dazu, bei FLRC (Betriebsart 0 und 1) auch mit Interruptbits 0x42, 0x0A und 0x02
- 200000 zufällige Schritte über beide Versionen und die Betriebsarten 0, 2 und 5; mindestens 1000 gesendete Telemetriepakete und 1000 Frequenzwechsel
- BUSY hängt länger als 1 ms: Abbruch nach dem nächsten `Tick`, `Listen` erscheint, ein offener Frequenzwechsel wird beim nächsten `Tock` nachgeholt
- DIO1 ist bei `listen` schon 1 (`c.set_pin(DIO, true)`, `bus.dio = true`): Die Kette läuft gleich weiter

## Nicht im Umfang
- DMA, Pins und Interruptnummern der Boards

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
