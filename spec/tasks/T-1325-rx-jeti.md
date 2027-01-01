+++
id = "T-1325"
title = "Empfänger Jeti EX Bus"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/jeti.rs", "crates/bf-rx/tests/jeti.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/jetiexbus.h:25-60",
  "ref/betaflight/src/main/rx/jetiexbus.c:63-93",
  "ref/betaflight/src/main/rx/jetiexbus.c:96-132",
  "ref/betaflight/src/main/rx/jetiexbus.c:132-136",
  "ref/betaflight/src/main/rx/jetiexbus.c:139-147",
  "ref/betaflight/src/main/rx/jetiexbus.c:149-282",
  "ref/betaflight/src/main/rx/jetiexbus.c:282-309",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:556-587",
]

[[test]]
id = "T-1325-1"
level = "host"
command = 'cargo test -p bf-rx --test jeti'
measure = 'Status, Kanäle, Rahmenzeit und Sendeerlaubnis nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger Jeti EX Bus

## Ziel
Der Decoder für Empfänger von Jeti. Auf derselben Leitung fragt der Empfänger nach Telemetrie; der Decoder erkennt die Anfragen, die Antwort baut T-1327.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Muster: `crates/bf-rx/src/sumd.rs` mit `tests/sumd.rs`.

## Schnittstelle
```rust
pub struct Jeti { … }
impl Jeti {
    pub const CHANNELS: usize = 16;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
    /// Nummer einer gültigen Telemetrieanfrage, die jetzt beantwortet werden darf. `rx_pending`: Es liegen
    /// schon weitere Bytes an. C: handleJetiExBusTelemetry ohne das Senden
    pub fn request(&mut self, now_us: u32, rx_pending: bool) -> Option<u8>;
    /// Die Antwort ist gesendet. C: jetiExBusTxDone
    pub fn answered(&mut self);
}
/// Auch für die Telemetrie. C: jetiExBusCalcCRC16
pub fn crc16(data: &[u8]) -> u16;
```

## Vorgaben
- Schnittstelle aller Decoder wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- Provider 8, 125000 Baud, 8N1, Eindraht, sendet auch (`tx`).
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`. Die Pausengrenze ist 1000 µs.
- `raw(ch)` liefert ausserhalb der Kanäle 0.0. Beliebige Bytefolgen führen nie zu einem Panic.
- Die zwei Rahmen (Kanäle, Anfrage) haben eigene Puffer. In C zeigt `jetiExBusFrame` vor dem ersten Rahmen auf nichts; das kann nicht vorkommen, weil Position 0 immer den Puffer wählt.
- `decode` liest so viele Kanäle, wie `SUBLEN / 2` angibt, höchstens 16, auch über das Ende der Nachricht hinaus: Dort stehen Bytes früherer Rahmen im Puffer. Genau so lassen, `C-COMPAT`.
- `status` setzt die Rahmenzeit nur bei richtiger Prüfsumme. RSSI meldet das Protokoll nicht, `link` bleibt unverändert.
- `request`: nur mit Sendeerlaubnis (zweites Byte 0x01) und empfangener Anfrage. Mehr als 3000 µs nach der Anfrage verfällt sie. Falsche Art oder Prüfsumme verwirft sie. Liegen weitere Bytes an, bleibt sie stehen. Nach `Some` gilt sie als bearbeitet (`EXBUS_STATE_PROCESSED`).

## Tests
- C-Seite: `CReceiver::new(8, |_| {})` aus `bf_oracle_fc::flight`, dann `byte`, `status`, `raw`, `frame_time`. Nach jedem Byte Status, alle 16 Kanäle (`to_bits()`) und Rahmenzeit vergleichen, dazu `jetiExBusRequestState` (`u8`) und `jetiExBusCanTx` (`bool`) mit passenden Methoden nur für Tests.
- 500 gültige Kanalrahmen mit 4 bis 16 Kanälen, dazwischen Anfragen, verfälschte, abgeschnittene, zu lange (Länge 41 bis 255), doppelte und zeitlich gedehnte Rahmen sowie Müll. Zähler für gültige, verworfene und abgebrochene Rahmen müssen über 0 sein.
- 200000 Zufallsbytes mit gehäuften Startbytes 0x3E und 0x3D
- `request` ohne C: Grenze 3000 µs, weitere Bytes, falsche Art, falsche Prüfsumme, ohne Sendeerlaubnis, zweimal hintereinander
- `crc16` gegen `jetiExBusCalcCRC16` (`extern "C" fn(*const u8, u8) -> u16`) mit 1000 Zufallsfolgen

## Nicht im Umfang
- Inhalt der Antwort (T-1327), Eintrag in `receiver.rs`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-rx --all-targets -- -D warnings` ohne Meldung
