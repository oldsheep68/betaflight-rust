+++
id = "T-1670"
title = "ExpressLRS: Empfangene Pakete verarbeiten"
status = "done"
layer = "core"
depends = ["T-1664", "T-1666", "T-1668"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/receive.rs", "crates/bf-elrs/tests/receive.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:255-345",
  "crates/bf-elrs/src/lib.rs:198-216",
  "ref/betaflight/src/main/rx/expresslrs_common.h:220-262",
  "ref/betaflight/src/main/rx/expresslrs_common.h:271-305",
  "ref/betaflight/src/main/rx/expresslrs_common.h:50-56",
  "ref/betaflight/src/main/rx/expresslrs.c:619-633",
  "ref/betaflight/src/main/rx/expresslrs.c:713-843",
  "ref/betaflight/src/main/rx/expresslrs.c:863-929",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:300-316",
  "crates/bf-elrs/tests/common/mod.rs:270-315",
]

[[test]]
id = "T-1670-1"
level = "host"
command = 'cargo test -p bf-elrs --test receive'
measure = 'Jedes Paket in 40 Funkstrecken samt Abgleich, MSP und Koppeln gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Empfangene Pakete verarbeiten

## Ziel
Ein Paket prüfen und je nach Art Kanäle, MSP-Stücke, Kopplung oder den Abgleich mit dem Sender übernehmen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<H: Hardware> Link<H> {
    /// `time_us`: Zeitpunkt des Interrupts. `true`: gültig. Setzt auch `received`. C: processRFPacket
    pub fn packet(&mut self, packet: &[u8; PACKET], time_us: u32) -> bool;
}
```

## Vorgaben
- `time_us + 250` geht mit `wrapping_add` nach `phase.external`, sobald die Prüfsumme stimmt.
- Paketarten: 0 Kanäle, 1 MSP oder Kopplung, 2 Abgleich; 3 liefert `false`, `last_valid_ms` und `phase.external` sind dann trotzdem schon gesetzt.
- `received = true` nur bei Rückgabe `true`; ein ungültiges Paket löscht den Merker (C: `expressLrsSetRfPacketStatus(RX_SPI_RECEIVED_NONE)`).
- MSP-Paket, Byte 1: Version 3 ist es die Stücknummer, Version 4 nur die unteren 7 Bits. Abgleich, Version 3: Byte 3 ist `switchEncMode | newTlmRatio << 1 | rateIndex << 4`, Bytes 4 bis 6 die Kennung 3, 4, 5. Version 4: Byte 3 die Betriebsart, Byte 4 `switchEncMode | newTlmRatio << 1`, Bytes 5 und 6 die Kennung 4, 5.
- Die Bestätigung für `Sender::confirm` ist Bit 6 von Byte 6. Wann sie gilt, steht im Zweig für Kanalpakete und hängt von der Version ab.
- Koppeln: `cfg.UID` und `uid` setzen, `binding = false`, `update_crc_init()`, `config_changed`.
- Die ganze MSP-Nachricht steht in `msp.data`: Modellnummer ist Byte 9, wenn Byte 7 den Wert 45 und Byte 8 den Wert 0x0A hat. Sonst, nur bei passendem Modell, nach Byte 2: 0x28 setzt `ping`, 0x7A und 0x7C legen `data[5..13]` nach `request`. In C steht dort mehr: Die Antwort entsteht im Interrupt; hier macht das die Hauptschleife.
- Die Diagnosewerte (`resyncTrigger` und folgende, `lastRcPacketMs`) entfallen. `freqOffset` ist immer 0.
- Timer starten heisst `let r = self.timer.start(); self.hw.timer_start(r);`, ganz am Ende.
- `hw.stats()` erst nach der Paketart lesen, dann `snr_mean.add`, `quality.increase`, `cycle_multiplier = 10`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben in die Testdatei: `mod common; use common::*;`. `World::new(v4, rate, seed)` ist eine simulierte Funkstrecke mit Sender, Verlusten, Uhrabweichung und Telemetrie, der Empfänger darin ist das C-Original. Ablauf je Schritt:
```rust
let step = w.next();          // nächstes Ereignis, die Uhr steht darauf
let mut r = w.rust();         // Link<Sim> im selben Zustand wie C, hw.events ist leer
let out = w.apply(step);      // derselbe Schritt in C
```
Danach den Schritt in Rust ausführen, falls er zu dieser Aufgabe gehört, und vergleichen: Rückgabe mit `out`, `r.hw.events == out.events`, dann `same(&r, &w.c, "…")` für den ganzen Zustand. Andere Schritte nur in C ausführen. `w.connect()` läuft bis zur Verbindung.
- `Step::Packet { data, time_us, .. }`: `r.packet(&data, time_us) == out.flag`; ist `out.flag` gesetzt, dann `r.received` und `r.payload == w.c.payload()`. Beide Versionen, alle sechs Betriebsarten, `seed` 1 und 2, je 20000 Schritte ab dem Start, also mit Verbindungsaufbau; `w.damage = 100`
- Falsches Modell: `w.tx.model = 9` ohne Nachricht an den Empfänger; die Verbindung steht, aber `payload` ändert sich nicht
- MSP: `w.tx.send_msp(&[0, 0, 0x7A, 0, 0, 0x30, 0, 100, 1, 2, 3, 4, 5])` alle 200 ms; `r.request == out.request`. Ebenso mit 0x7C und mit 0x28, dort `r.ping`
- `w.tx.set_model(5)`; Koppeln wie in `tests/world.rs`
- Verhältnis und Schaltermodus im Flug wechseln: `w.tx.ratio`, `w.tx.hybrid`
- Nach jedem Schritt `r.cfg` mit `w.c.settings()` vergleichen (Kennung, Modell)

## Nicht im Umfang
- Beantworten von MSP (T-1672)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
