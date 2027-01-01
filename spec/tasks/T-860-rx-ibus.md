+++
id = "T-860"
title = "Empfänger IBUS (FlySky)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/ibus.rs", "crates/bf-rx/tests/ibus.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/ibus.c:52-240",
  "ref/betaflight/src/main/telemetry/ibus_shared.c:210-240~",
]

[[test]]
id = "T-860-1"
level = "host"
command = 'cargo test -p bf-rx --test ibus'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger IBUS (FlySky)

## Ziel
Der Decoder für IBUS in den Bauformen IA6B und IA6.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Ibus { … }
impl Ibus {
    pub const CHANNELS: usize = 18;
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
- `isChecksumOkIa6b`: Startwert 0xFFFF, jedes Byte ausser den letzten zwei abziehen; Vergleich mit den letzten zwei Bytes (niederwertiges zuerst). Quelle `telemetry/ibus_shared.c`.
- Rahmen der Länge 4 sind Telemetrieanfragen: Im Orakel ist die Leitung nicht geteilt; der Status bleibt 0.
- Nach dem letzten Byte bleibt `ibusFramePosition` stehen, bis eine Lücke von mehr als 500 µs kommt. Jedes weitere Byte überschreibt die letzte Stelle und meldet erneut einen fertigen Rahmen: genau so.
- Kanäle 15..18 stecken in den oberen vier Bits der ersten Kanäle.
- Provider 7. Für IA6 (31 Byte, Beginn 0x55, Prüfsumme als Summe der Kanäle) ein eigener Lauf mit frischem Empfänger.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie auf derselben Leitung

## Fertig wenn
- Alle Tests bestanden
