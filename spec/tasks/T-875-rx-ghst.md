+++
id = "T-875"
title = "Empfänger GHST (ImmersionRC Ghost)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/ghst.rs", "crates/bf-rx/tests/ghst.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-common/src/crc.rs:1-87",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/ghst_protocol.h:25-157",
  "ref/betaflight/src/main/rx/ghst.c:138-146",
  "ref/betaflight/src/main/rx/ghst.c:156-197",
  "ref/betaflight/src/main/rx/ghst.c:208-404",
  "ref/betaflight/src/main/rx/ghst.c:414-457",
]

[[test]]
id = "T-875-1"
level = "host"
command = 'cargo test -p bf-rx --test ghst'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger GHST (ImmersionRC Ghost)

## Ziel
Der Decoder für GHST mit 12-Bit- und alten Rahmen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Ghst { … }
impl Ghst {
    pub const CHANNELS: usize = 16;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
impl Ghst { /// ghstProcessFrame: nach `status` mit PROCESSING_REQUIRED aufrufen
    pub fn process(&mut self, link: &mut LinkReport); }
```

## Vorgaben
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- Die Kanäle ändern sich erst in `process`, nicht in `status`.
- Erst ein Rahmen mit Funkdaten (`…_RSSI`) legt `ghstRfProtocol` fest; vorher werden Kanäle verworfen.
- Umrechnung alter Rahmen: `(5 * x >> 2) - 430` in `int`, dann `u16` (Überlauf möglich, `as u16`). Die Schleife zählt `startIdx` zurück; Reihenfolge übernehmen.
- Kanäle 1..4 haben 12 Bit und den Faktor 0,25.
- RSSI: `scaleRange(-rssi, -117, -60, 0, 1023)` in `int`, dann `u16`, dann höchstens 1023: Ein schwächeres Signal als −117 dBm wird in C durch den Überlauf zu 1023 (Fund F-021). Hier 0, `C-FIX(F-021)`, eigener Test mit −117, −118 und −125 dBm; diesen Bereich vom Vergleich ausnehmen.
- `rssi` und `rssi_dbm` als `Filtered`, `link_quality` direkt.
- Paketlängen über der Puffergrösse werden nie fertig; nach 500 µs beginnt ein neuer Rahmen.
- Provider 14: 420000 Baud, sendet auch, Eindraht, Gegentakt.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie, MSP über GHST

## Fertig wenn
- Alle Tests bestanden
