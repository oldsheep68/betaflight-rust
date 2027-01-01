+++
id = "T-862"
title = "Empfänger SUMD und SUMH (Graupner)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/sumd.rs", "crates/bf-rx/src/sumh.rs", "crates/bf-rx/tests/sumd.rs", "crates/bf-rx/tests/sumh.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-common/src/crc.rs:1-87",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/sumd.c:45-221",
  "ref/betaflight/src/main/rx/sumh.c:48-122",
]

[[test]]
id = "T-862-1"
level = "host"
command = 'cargo test -p bf-rx --test sumd'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]

[[test]]
id = "T-862-2"
level = "host"
command = 'cargo test -p bf-rx --test sumh'
measure = 'Status, Kanäle nach jedem Byte gegen C'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger SUMD und SUMH (Graupner)

## Ziel
Die Decoder für SUMD (18 Kanäle) und SUMH (8 Kanäle).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Sumd { … }
impl Sumd {
    pub const CHANNELS: usize = 18;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
pub struct Sumh { … }
impl Sumh {
    pub const CHANNELS: usize = 8;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
```

## Vorgaben
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- SUMD ist Provider 3, SUMH Provider 4, beide 115200 8N1.
- SUMD: `status` setzt die Rahmenzeit auch, wenn die Prüfsumme falsch ist (die Bedingung prüft nur Failsafe und Verlust). So übernehmen.
- SUMD: Die Prüfsumme läuft über Kopf und Kanäle; `sumdIndex` wird vor dem Vergleich erhöht. Vor dem ersten Rahmen ist die Kanalzahl 0.
- SUMH: Rechnung `(u32 als f32) / 6.4 - 375` und dann in `uint32_t`; negative Werte sind in C nicht definiert, hier 0. Diesen Fall vom Vergleich ausnehmen. Zeitgrenze 5000 µs mit `u32`. Rahmenzeit immer 0.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie (HoTT)

## Fertig wenn
- Alle Tests bestanden
