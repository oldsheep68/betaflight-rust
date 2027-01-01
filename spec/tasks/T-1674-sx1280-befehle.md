+++
id = "T-1674"
title = "SX1280: Befehle, Start und Einrichten"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ELRS-003"]
targets = []
paths = ["crates/bf-elrs/src/chip.rs", "crates/bf-elrs/tests/chip.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:198-228",
  "crates/bf-elrs/src/lib.rs:490-517",
  "crates/bf-elrs/src/lib.rs:549-575",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.h:30-37",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.h:257-293",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:78-90",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:217-238",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:244-303",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:344-473",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:572-578",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.c:580-592",
  "crates/bf-elrs/tests/common/chip.rs",
]

[[test]]
id = "T-1674-1"
level = "host"
command = 'cargo test -p bf-elrs --test chip'
measure = 'Bytefolge beim Start und beim Einrichten aller Betriebsarten gegen das C-Original, dazu Messwerte'
expect = 'gleich'
verifies = ["REQ-ELRS-003"]
+++

# SX1280: Befehle, Start und Einrichten

## Ziel
Der Funkbaustein als `Hardware`: alle Zugriffe, die auf ihr Ende warten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<B: Bus> Sx1280<B> {
    /// Reset, Kennung lesen, hohe Empfindlichkeit. `false`: kein Baustein. C: sx1280Init
    pub fn begin(&mut self) -> bool;
}
/// micros, millis und timer_… gehen an `bus` weiter
impl<B: Bus> Hardware for Sx1280<B> { … }
```

## Vorgaben
- Vor jeder Übertragung auf BUSY = 0 warten, höchstens 1000 µs nach `bus.micros()`, danach trotzdem senden.
- `transfer` bekommt Befehl und Daten in einem Stück, höchstens 11 Bytes, fester Puffer auf dem Stack. Befehle mit einem Datenbyte sind zwei Bytes. Lesen eines Registers: `0x19, hoch, tief, 0, 0`, das Ergebnis steht in Byte 4. C schickt als letztes Byte Zufall vom Stack, Rust 0.
- Reihenfolge und Zahl der Übertragungen genau wie in C, auch wenn sie überflüssig wirken: `sx1280Config` setzt zuletzt 13 dBm, `power` danach ist ein eigener Aufruf.
- `begin`: `reset(Some(false))`, 50 ms, `reset(None)`, 20 ms. Kennung 0 oder 65535 heisst `false`.
- `configure` merkt sich `flrc`. `Setup::modulation.sf` ist bei FLRC der Filter und geht als drittes Byte an den Baustein, bei LoRa als erstes.
- Synchronwort bei FLRC: Bytes tauschen wie in C, die Bedingung für `CR_3_4` gehört dazu.
- `receive` tut nichts, solange eine Kette läuft (`since.is_some()`).
- `stats`: `status` ist `packetStats`. LoRa: `-(status[0] / 2)` als `i8`, bei negativem Rauschabstand dazu ein Viertel davon (Division, kein Schieben); FLRC: `status[1]`, Rauschabstand 0. Mit `wrapping_…` rechnen. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben: `#[path = "common/chip.rs"] mod common; use common::*;`. `SimBus` ist der Bus in Rust mit simuliertem Baustein und Aufzeichnung in `events`, `c_events(&c)` die Aufzeichnung von C.
- Start: `let c = CElrs::new(v4, true); c.set_time(1_000_000); assert!(c.start(settings, false));` in Rust `begin()`: gleich den Ereignissen von C bis vor dem ersten `TimerSetup`; `bus.reset == None`
- Kein Baustein: Register 0x153 und 0x154 beide 0 oder beide 0xFF: in C (`c.chip().registers[…]` vor `start`) und Rust `false`
- Einrichten: `c.c.func::<extern "C" fn(u8, u8, u8, u32, u8, bool, u32, u16, bool)>("sx1280Config")` und `configure` für 3000 zufällige `Setup`: `bw`, `cr`, `sf` aus den Tabellen für LoRa (`sf` 0x50 bis 0xC0) und FLRC (`cr` 0, 2, 4), Präambel 0 bis 255; dazu Synchronwörter, die mit 0x8C38 und 0x630E anfangen, mit letztem Byte 0 bis 255
- `power` von -18 bis 13 mit `sx1280SetOutputPower`, `receive` mit `sx1280StartReceiving`
- `stats`: alle 65536 Werte für beide Funkarten; in C `packetStats` und `sx1280PacketMode` (`u8`, 1 LoRa, 3 FLRC) schreiben, dann `sx1280GetLastPacketStats(*mut i8, *mut i8)`
- BUSY hängt: ein eigener kleiner Bus im Test, dessen `micros` bei jedem Aufruf weiterzählt und dessen `busy` immer `true` ist; `receive` sendet nach gut 1000 µs

## Nicht im Umfang
- Ablauf im Interrupt (T-1676), Schlafmodus, Ranging

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
