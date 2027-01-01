+++
id = "T-1666"
title = "ExpressLRS: Pakete prüfen, Kanäle lesen, Telemetrie bilden"
status = "done"
layer = "core"
depends = ["T-1660", "T-1664"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/packet.rs", "crates/bf-elrs/tests/packet.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:255-345",
  "ref/betaflight/src/main/rx/expresslrs_common.h:220-262",
  "ref/betaflight/src/main/rx/expresslrs_common.h:271-320",
  "ref/betaflight/src/main/rx/expresslrs.c:197-305",
  "ref/betaflight/src/main/rx/expresslrs.c:401-490",
  "ref/betaflight/src/main/rx/expresslrs.c:843-861",
  "ref/betaflight/src/main/rx/expresslrs.c:931-950",
  "ref/betaflight/src/main/rx/expresslrs.c:1198-1220",
  "crates/bf-elrs/tests/common/mod.rs:270-315",
]

[[test]]
id = "T-1666-1"
level = "host"
command = 'cargo test -p bf-elrs --test packet'
measure = 'Prüfsumme, Kanäle, Frequenzwechsel und Telemetriepakete in 24 Funkstrecken gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Pakete prüfen, Kanäle lesen, Telemetrie bilden

## Ziel
Alles, was am Inhalt der acht Bytes eines Pakets hängt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<H: Hardware> Link<H> {
    /// C: validatePacketCrcStd
    pub fn valid(&self, packet: &[u8; PACKET]) -> bool;
    /// Kanäle aus `self.payload`; Schalter, die das Paket nicht enthält, bleiben in `out` stehen.
    /// C: expressLrsSetRcDataFromPayload
    pub fn channels(&mut self, out: &mut [u16; CHANNELS]);
    /// Frequenz wechseln? Dann steht die neue in `self.freq`. C: expressLrsIsFhssReq
    pub fn hop_due(&mut self) -> bool;
    /// C: expressLrsTelemRespReq
    pub fn telemetry_due(&self) -> bool;
    /// Nächstes Telemetriepaket. C: expressLrsDoTelem mit expressLrsHandleTelemetryUpdate, expressLrsSendTelemResp
    pub fn telemetry(&mut self) -> [u8; PACKET];
}
```

## Vorgaben
- Bitfelder liegen vom niedrigsten Bit an: Byte 0 ist `type | crcHigh << 2`, Byte 7 `crcLow`. Byte 6 im Kanalpaket: Bits 0 bis 6 `switches`, Bit 7 `ch4`. Telemetrie Version 3, Byte 1: `type | packageIndex << 2`, ab Byte 2 `RSSI_1`, `RSSI_2 | modelMatch << 7`, `lq | mspConfirm << 7`, `SNR`. Version 4, Byte 1: `packageIndex | mspConfirm << 7`, die Verbindungswerte ebenso ab Byte 2, aber Bit 7 bei `lq` ist 0 und in Byte 6 steckt ein Byte Nutzdaten.
- Version 4 benutzt für Verbindungswerte die Paketart 0, für Daten 1. Version 3 immer 3.
- Die Prüfsumme gilt über Byte 0 bis 6, wobei Byte 0 nur die Paketart enthält; bei Version 3, Kanalpaket und Schaltermodus `Wide` (`!hybrid`) dazu `(nonce % hop + 1) << 2`. Der Startwert ist `crc_init`, bei Version 4 mit dem Paketzähler verknüpft wie in C.
- Die drei Stellen, an denen C auf `USE_ELRSV4` achtet, je Funktion einzeln prüfen: `setRssiChannelData`, `unpackChannelDataHybridWide`, `expressLrsSendTelemResp`.
- `expressLrsHandleTelemetryUpdate`: Alle Betriebsarten haben Telemetrie, die Abfrage von `tlmInterval` entfällt. Statt `getNextTelemetryPayload` nimmt Rust `self.frame.take()`, nur wenn der Sender nichts zu tun hat und verbunden ist. Leere Rahmen (Länge 0) sendet C auch, also `set` mit leerem Slice.
- `C-FIX(F-118)`: `burst_max` in `u32` ausrechnen, eins abziehen, dann auf 255 begrenzen. C verliert bei 1000 Hz und Verhältnis 1:2 das oberste Bit.
- RSSI-Kanal: `scaleRange` aus `bf_common::maths` benutzen (Name dort nachsehen: `grep -n "fn scale_range" crates/bf-common/src/maths.rs`), `scaleRangeLq` ist `(lq - 0) * (2011 - 988) / 100 + 988` in ganzen Zahlen.
- `uplink_RSSI_1`: nur die unteren 7 Bits. `hop_due` prüft den Rest vor allen Merkern, `hop` ist nie 0. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben in die Testdatei: `mod common; use common::*;`. `World::new(v4, rate, seed)` ist eine simulierte Funkstrecke mit Sender, Verlusten, Uhrabweichung und Telemetrie, der Empfänger darin ist das C-Original. Ablauf je Schritt:
```rust
let step = w.next();          // nächstes Ereignis, die Uhr steht darauf
let mut r = w.rust();         // Link<Sim> im selben Zustand wie C, hw.events ist leer
let out = w.apply(step);      // derselbe Schritt in C
```
Danach den Schritt in Rust ausführen, falls er zu dieser Aufgabe gehört, und vergleichen: Rückgabe mit `out`, `r.hw.events == out.events`, dann `same(&r, &w.c, "…")` für den ganzen Zustand. Andere Schritte nur in C ausführen. `w.connect()` läuft bis zur Verbindung.
- Beide Versionen, alle sechs Betriebsarten, `seed` 1 und 2, `w.tx.ratio` von 1 bis 7, die Hälfte mit `w.tx.hybrid = true`: `Step::Hop`, `Step::TelemetryDue` und `Step::Telemetry` mit `out.flag`, `out.telemetry` und Zustand vergleichen, je 20000 Schritte
- Bei jedem `Step::Packet` in Zuständen mit Verbindung: `r.valid(&data)` vor dem Schritt gleich `out.flag` (jedes gültige Paket meldet C mit `true`, ausser Paketart 3)
- Nach jedem Kanalpaket `r2 = w.rust()`, dann `r2.channels(&mut a)` gleich `w.c.channels()`; `a` über die ganze Strecke behalten, `tx_power` danach gleich `w.c.state().tx_power`
- Betriebsart 0 mit Verhältnis 1:2: `burst_max` ist 255
- 100000 zufällige Pakete für `valid` und `channels` in einem festen verbundenen Zustand: `w.c.c.write("expresslrs.c:dmaBuffer", paket)` und `validatePacketCrcStd` über `func` (Rückgabe `bool`, Zeiger auf das Paket)

## Nicht im Umfang
- Verarbeiten empfangener Pakete (T-1670), Inhalt der Telemetrierahmen (T-1672)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
