+++
id = "T-880"
title = "Empfänger FPort (FrSky)"
status = "done"
layer = "driver"
depends = ["T-855"]
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/fport.rs", "crates/bf-rx/tests/fport.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/fport.c:48-150",
  "ref/betaflight/src/main/rx/fport.c:162-230",
  "ref/betaflight/src/main/rx/fport.c:244-352",
  "ref/betaflight/src/main/rx/fport.c:385-420",
  "ref/betaflight/src/main/rx/frsky_crc.c:25-60~",
  "crates/bf-rx/src/sbus.rs:1-40~",
]

[[test]]
id = "T-880-1"
level = "host"
command = 'cargo test -p bf-rx --test fport'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger FPort (FrSky)

## Ziel
Der Decoder für FPort 1: SBUS-Kanäle in einem Rahmen mit Marken, Ersatzzeichen und Prüfsumme.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Fport { … }
impl Fport {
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
- Drei Puffer als Ring wie C; ein voller Ring verwirft den neuen Rahmen.
- Ein Rahmen wird erst durch die **nächste** Marke 0x7E abgeschlossen.
- Zeitgrenze 3500 µs nur bei `framePosition > 1`. `escapedCharacter` bleibt dabei stehen: so übernehmen.
- Kanäle über `sbus::decode_channels`. RSSI `Filtered(scaleRange(rssi, 0, 100, 0, 1023))` in `int`.
- Mehr als 500 ms ohne Steuerrahmen: einmal `rssi = Direct(0)`. Gerechnet in Millisekunden.
- Telemetrieanfragen erkennen, aber nie `PROCESSING_REQUIRED` melden (`telemetryEnabled` ist im Orakel falsch).
- `frskyCheckSumIsGood`: Summe mit Übertrag, Ergebnis 0xFF.
- Rahmenzeit ist der Beginn des Rahmens. Provider 12.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- SmartPort-Telemetrie, MSP über FPort

## Fertig wenn
- Alle Tests bestanden
