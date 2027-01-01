+++
id = "T-885"
title = "Empfänger XBUS (JR)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/xbus.rs", "crates/bf-rx/tests/xbus.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-common/src/crc.rs:1-87",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/xbus.c:48-292",
]

[[test]]
id = "T-885-1"
level = "host"
command = 'cargo test -p bf-rx --test xbus'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger XBUS (JR)

## Ziel
Der Decoder für XBUS Mode B und die Bauform RJ01.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Xbus { … }
impl Xbus {
    pub const CHANNELS: usize = 12;
    pub fn new(cfg: &RxConfig, provider: u8) -> Self;     // 5 = Mode B, 6 = RJ01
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
- Mode B: nach `xBusUnpackModeBFrame` läuft durch das fehlende `break` auch `xBusUnpackRJ01Frame`. Übernehmen: Nur bei passender Länge an Stelle 1 und passender äusserer Prüfsumme wirkt es.
- 27 Byte bei 0xA1, 35 Byte bei 0xA2; RJ01 immer 33 Byte.
- Umrechnung `800 + ((V * 1400) >> 12)`: Das Makro klammert `V` nicht, `V` ist hier eine einfache Variable, `int`, danach `u16`.
- Startwert der Kanäle ist 0. Rahmenzeit immer 0. RJ01 mit 250000 Baud.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie

## Fertig wenn
- Alle Tests bestanden
