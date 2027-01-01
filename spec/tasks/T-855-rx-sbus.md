+++
id = "T-855"
title = "Empfänger SBUS"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/sbus.rs", "crates/bf-rx/tests/sbus.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/sbus.c:55-175",
  "ref/betaflight/src/main/rx/sbus.c:178-230",
  "ref/betaflight/src/main/rx/sbus_channels.c:32-104",
  "ref/betaflight/src/main/rx/sbus_channels.h:25-56",
]

[[test]]
id = "T-855-1"
level = "host"
command = 'cargo test -p bf-rx --test sbus'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger SBUS

## Ziel
Der Decoder für SBUS mit 18 Kanälen, Verlust- und Failsafe-Bit.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Sbus { … }
impl Sbus {
    pub const CHANNELS: usize = 18;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
/// auch für FPort: 22 Byte Kanäle und 1 Byte Flags
pub fn decode_channels(data: &[u8; 23], channels: &mut [u16; 18]) -> u8;
pub fn channel_us(raw: u16) -> f32;
```

## Vorgaben
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- 100000 Baud, mit `sbus_baud_fast` 200000; 8E2; `inverted` ist bei SBUS der Normalfall und fällt mit `serialrx_inverted` weg; `half_duplex` nach `halfDuplex`.
- Die 16 Kanäle zu 11 Bit liegen lückenlos, niederwertigstes Bit zuerst.
- `(5 * (float)raw / 8) + 880` in dieser Reihenfolge mit `f32`.
- `frame_time_us` ist der **Beginn** des Rahmens und wird nur bei gutem Rahmen neu gesetzt.
- `rssi_src_frame_errors` betrifft `link.rs`, nicht den Decoder. `LinkReport` bleibt unverändert.
- Provider 2. Test zusätzlich mit gesetzten Flagbits 0..3 einzeln und zusammen.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie auf derselben Leitung

## Fertig wenn
- Alle Tests bestanden
