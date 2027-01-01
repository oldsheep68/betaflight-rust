+++
id = "T-1664"
title = "ExpressLRS: Telemetrie und MSP in bestätigten Stücken"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/stubborn.rs", "crates/bf-elrs/tests/stubborn.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:34-42",
  "crates/bf-elrs/src/lib.rs:160-193",
  "crates/bf-elrs/src/lib.rs:397-423",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:79-203",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:238-277",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:284-291",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:324-332",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.h:31-39",
  "crates/bf-oracle-fc/src/elrs.rs:335-342",
]

[[test]]
id = "T-1664-1"
level = "host"
command = 'cargo test -p bf-elrs --test stubborn'
measure = 'Zufällige Folgen aus Senden, Bestätigen und Empfangen gegen das C-Original, 200000 Schritte'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Telemetrie und MSP in bestätigten Stücken

## Ziel
Beide Richtungen des Datenkanals: Der Empfänger sendet einen Rahmen in Stücken und wartet auf Bestätigung, und er setzt MSP-Nachrichten des Senders zusammen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl Sender {
    /// Neuer Rahmen, bricht den laufenden ab; höchstens FRAME Bytes, mehr wird abgeschnitten. C: setTelemetryDataToTransmit
    pub fn set(&mut self, data: &[u8]);
    /// C: isTelemetrySenderActive
    pub fn active(&self) -> bool;
    /// Nächstes Stück in `out`, Rückgabe ist die Stücknummer. C: getCurrentTelemetryPayload
    pub fn next(&mut self, version: Version, out: &mut [u8]) -> u8;
    /// Bestätigung aus einem Kanalpaket. C: confirmCurrentTelemetryPayload
    pub fn confirm(&mut self, value: bool);
    /// C: updateTelemetryRate
    pub fn set_rate(&mut self, denominator: u8, burst: u8);
}
impl Receiver {
    /// C: receiveMspData
    pub fn receive(&mut self, package: u8, data: &[u8; 5]);
    /// C: mspReceiverUnlock
    pub fn unlock(&mut self);
}
```

## Vorgaben
- `SenderState::WaitConfirm` ist `ELRS_WAIT_UNTIL_NEXT_CONFIRM`.
- Die Stücknummer für den Neuabgleich ist 63 bei Version 3 und 127 bei Version 4 (`255 >> ELRS_TELEMETRY_SHIFT`), beim Empfang von MSP immer 14.
- In C zeigt `data` auf einen fremden Puffer, hier kopiert `set` die Bytes.
- `next` überschreibt nur so viele Bytes von `out`, wie das Stück hat; der Rest bleibt. `out` ist 5 Bytes lang, bei Version 4 im Verbindungspaket nur 1.
- `offset`, `last`, `package` und `waits` rechnen wie in C in 8 und 16 Bit mit Überlauf. `len - offset` in `next` ist eine Rechnung in `u8` (`wrapping_sub`).
- `set_rate`: Rechnung in `u32`, Ergebnis mit `as u16`; `burst` 0 darf nicht teilen (dann nichts ändern).
- `receive`: Sind schon 65 Bytes da, kommen keine dazu, Nummer und Bestätigung laufen weiter wie in C. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
C laden wie `CElrs::new(v4, false)` mit `start(Settings { uid: [0, 0, 1, 2, 3, 4], ..Default::default() }, true)`. Die C-Funktionen über `c.c.func::<extern "C" fn(…)>("…")` aufrufen: `setTelemetryDataToTransmit(u8, *const u8)`, `getCurrentTelemetryPayload(*mut u8, u8) -> u8`, `confirmCurrentTelemetryPayload(bool)`, `updateTelemetryRate(u16, u8, u8)`, `receiveMspData(u8, *const u8)`, `mspReceiverUnlock()`. Der Puffer für `setTelemetryDataToTransmit` muss 64 Bytes lang sein und weiterleben. Zustand: `c.state()`, Felder `sender…` und `msp_…`; `bytesLastPayload` und `mspBuffer` mit `c.c.read`. `Rng` aus `bf_oracle`.
- Beide Versionen, je 100000 zufällige Schritte: `set` (selten, Länge 1 bis 64), `next` mit 5 und 1 Bytes, `confirm` mit dem erwarteten Wert in 80 % der Fälle, `set_rate`; nach jedem Schritt alle Felder und die gelieferten Bytes gleich
- Je 100000 Schritte Empfang: meist die passende Nummer, sonst 0, 1, 14 und zufällige; nach `finished` meistens `unlock`; Felder und Puffer gleich
- Ein Rahmen mit 23 Bytes kommt bei einem Gegenüber an, das jede Nummer richtig bestätigt; ebenso, wenn jedes dritte Stück verloren geht
- Neuabgleich: 81 falsche Bestätigungen ergeben `Resync`, danach geht es weiter

## Nicht im Umfang
- Was gesendet wird (T-1672), Bits im Paket (T-1666)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
