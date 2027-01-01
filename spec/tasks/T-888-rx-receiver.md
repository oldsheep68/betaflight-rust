+++
id = "T-888"
title = "Empfänger: Auswahl des Protokolls"
status = "done"
layer = "core"
depends = ["T-850", "T-855", "T-860", "T-862", "T-865", "T-870", "T-875", "T-880", "T-885"]
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/receiver.rs", "crates/bf-rx/tests/receiver.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-rx/src/crsf.rs:pub",
  "crates/bf-rx/src/spektrum.rs:pub",
  "crates/bf-rx/src/srxl2.rs:pub",
  "crates/bf-rx/src/ghst.rs:pub",
  "ref/betaflight/src/main/rx/rx.c:175-181",
  "ref/betaflight/src/main/rx/rx.c:241-318",
  "ref/betaflight/src/main/rx/msp.c:35-110~",
]

[[test]]
id = "T-888-1"
level = "host"
command = 'cargo test -p bf-rx --test receiver'
measure = 'jeder Provider: Einstellung der Schnittstelle und 50 Rahmen gegen C; unbekannter Provider; MSP-Empfänger'
expect = 'kein Unterschied'
verifies = ["REQ-RX-001"]
+++

# Empfänger: Auswahl des Protokolls

## Ziel
Eine Stelle, die je nach Konfiguration das richtige Protokoll benutzt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub enum Receiver { None, Crsf(Crsf), Sbus(Sbus), Ibus(Ibus), Sumd(Sumd), Sumh(Sumh), Spektrum(Spektrum), Srxl2(Srxl2), Ghst(Ghst), Fport(Fport), Xbus(Xbus), Msp(MspRx) }
pub struct MspRx { … }
impl MspRx { pub fn frame(&mut self, channels_us: &[u16]); }          // rxMspFrameReceive
impl Receiver {
    pub fn new(cfg: &RxConfig, features: u32, now_us: u32) -> Self;
    pub fn settings(cfg: &RxConfig) -> Option<SerialSettings>;       // None: Provider nicht vorhanden
    pub fn channel_count(&self) -> usize;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn idle(&mut self, now_us: u32);                             // nur SRXL2
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn process(&mut self, now_us: u32, link: &mut LinkReport, out: &mut [u8; 80]) -> usize;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
```

## Vorgaben
- Nummern: 1 SPEKTRUM2048, 2 SBUS, 3 SUMD, 4 SUMH, 5 XBUS_MODE_B, 6 XBUS_RJ01, 7 IBUS, 9 CRSF, 10 SRXL, 12 FPORT, 13 SRXL2, 14 GHST, 15 SPEKTRUM1024. 0, 8 (Jeti), 11 (eigene), 16 (MAVLink) und alles andere: `None`.
- `feature::RX_SERIAL` wählt den seriellen Empfänger, sonst `RX_MSP`, sonst `None`. Reihenfolge wie `rxInit`. `rx_uart == SERIAL_PORT_NONE` (-1) ergibt `None`.
- `None`: `status` 0, `raw` 0.0 (`PPM_RCVR_TIMEOUT`), 0 Kanäle.
- MSP: Kanalwerte über 18 hinaus ignorieren, fehlende Kanäle auf 0 wie C, `status` meldet `COMPLETE` einmal je Rahmen.
- `process` leitet nur an SRXL2 und GHST weiter.
- `match` ohne `_`-Zweig, damit ein neues Protokoll einen Fehler beim Übersetzen auslöst.
- Test: Tabelle aller Provider gegen `CReceiver` und `fc.uart_settings(0)` (Baud, Betriebsart 1 = RX oder 3 = RXTX, Optionen als Bits aus `drivers/serial.h`).

## Nicht im Umfang
- SPI-Empfänger, PPM, PWM, Jeti, MAVLink

## Fertig wenn
- Alle Tests bestanden
