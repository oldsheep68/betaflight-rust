+++
id = "T-870"
title = "Empfänger SRXL2 (Spektrum)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/srxl2.rs", "crates/bf-rx/tests/srxl2.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-common/src/crc.rs:1-87",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/srxl2.c:52-125",
  "ref/betaflight/src/main/rx/srxl2.c:127-476",
  "ref/betaflight/src/main/rx/srxl2_types.h:20-138",
]

[[test]]
id = "T-870-1"
level = "host"
command = 'cargo test -p bf-rx --test srxl2'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger SRXL2 (Spektrum)

## Ziel
Der Decoder für SRXL2 mit Anmeldung, Umschaltung der Baudrate und Antwortrahmen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Srxl2 { … }
impl Srxl2 {
    pub const CHANNELS: usize = 32;
    pub fn new(cfg: &RxConfig, now_us: u32) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
impl Srxl2 {
    pub fn idle(&mut self, now_us: u32);                                    // Leerlauf der Leitung nach einem Paket
    pub fn take_baud(&mut self) -> Option<u32>;                             // neue Baudrate, einmal gemeldet
    pub fn process(&mut self, now_us: u32, out: &mut [u8; 80]) -> usize;    // srxl2ProcessFrame: zu sendende Bytes
}
```

## Vorgaben
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- Zwei Paketpuffer wie C, umgeschaltet in `idle`. Strukturen aus `srxl2_types.h` als Byteabstände lesen, kein `unsafe`.
- `globalResult` ist eine Variable des Moduls; `srxl2DataReceive` kann sie setzen, `status` überschreibt sie am Anfang.
- `srxl2ProcessChannelData` liest je gesetztem Maskenbit zwei Bytes. Endet das Paket vorher, das Paket als `DROPPED` behandeln statt über das Ende zu lesen; dieser Fall ist vom Vergleich ausgenommen.
- Rahmenzeit wird bei jedem `status` ohne Failsafe und Verlust auf die letzte Leerlaufzeit gesetzt, auch ohne neues Paket.
- `lastValidPacketTimestamp == 0` heisst „noch keins". `cmpTimeUs` mit Vorzeichen.
- Baudrate: Zustand merken (`serialGetBaudRate`), Start 115200.
- RSSI: `Filtered(scale 0..100 auf 0..1023)`, bei Failsafe-Paket `Direct(0)`. VTX-Daten ignorieren.
- C-Seite: Provider 13; Leerlauf mit `rx.fc.call("srxl2Idle")` nach `rx.fc.set_time(…)`. Gesendetes mit `rx.fc.serial_tx(0)`, Baudrate mit `rx.fc.uart_settings(0)`. Zustand `state` (`"srxl2.c:state"`, `u8`).
- Test: Anmeldung an alle mit `baudSupported` 0 und 1, Anmeldung an die eigene Kennung mit Antwort, Kanaldaten, Zeitüberschreitung nach 50 ms, Rückkehr; `srxl2_unit_id` 0 und 1.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Telemetrie, Binden, VTX-Steuerung

## Fertig wenn
- Alle Tests bestanden
