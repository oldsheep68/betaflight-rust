+++
id = "T-1632"
title = "MAVLink-Empfänger"
status = "done"
layer = "core"
depends = ["T-1622"]
requirements = ["REQ-RX-020"]
targets = []
paths = ["crates/bf-rx/src/mavlink.rs", "crates/bf-rx/tests/mavlink.rs"]
context = [
  "ref/betaflight/src/main/rx/mavlink.c:58-65",
  "ref/betaflight/src/main/rx/mavlink.c:78-108",
  "ref/betaflight/src/main/rx/mavlink.c:110-118",
  "ref/betaflight/src/main/rx/mavlink.c:134-154",
  "ref/betaflight/src/main/rx/mavlink.c:157-167",
  "ref/betaflight/src/main/rx/mavlink.c:169-188",
  "ref/betaflight/src/main/rx/mavlink.c:190-241",
  "crates/bf-rx/src/frame.rs:23-56",
  "crates/bf-oracle-fc/src/flight.rs:111-163",
  "crates/bf-oracle-fc/src/mavlink.rs",
]

[[test]]
id = "T-1632-1"
level = "host"
command = 'cargo test -p bf-rx --test mavlink'
measure = 'Kanäle, Verbindungswerte und weitergereichte Nachrichten gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-RX-020"]
+++

# MAVLink-Empfänger

## Ziel
Steuerkanäle und Funkwerte aus MAVLink lesen (ELRS im MAVLink-Betrieb), alles andere für die Telemetrie aufheben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Mavlink { … }
impl Mavlink {
    pub const CHANNELS: usize = 18;
    /// C: mavlinkRxInit
    pub fn new(cfg: &RxConfig) -> Self;
    /// `telemetry_baud`: Rate der Telemetrie am selben Port, sonst 460800. Senden an, `serialrx_inverted` gilt.
    pub fn settings(cfg: &RxConfig, telemetry_baud: Option<u32>) -> SerialSettings;
    /// C: mavlinkDataReceive
    pub fn byte(&mut self, now_us: u32, b: u8);
    /// C: mavlinkFrameStatus; meldet auch die letzten Funkwerte
    pub fn status(&mut self, link: &mut LinkReport) -> u8;
    /// µs. C: mavlinkReadRawRC
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
    /// Freier Sendepuffer im Funkmodul in Prozent, `None` vor der ersten Meldung. C: txbuff_free, txbuff_valid
    pub fn tx_free(&self) -> Option<u8>;
    /// Nächste Nachricht für die Telemetrie. C: mavlinkGetNextQueueMessage
    pub fn take_message(&mut self) -> Option<Message>;
}
```
`Parser`, `Message`, `kind` kommen aus `bf_common::mavlink` (T-1622).

## Vorgaben
- RC_CHANNELS_OVERRIDE: Kanal 1 bis 8 `u16` ab Byte 0, Ziel in Byte 16 und 17, Kanal 9 bis 18 ab Byte 18. Fehlende Bytes sind 0 und ändern nichts. Das Ziel wird wie in C nicht geprüft.
- RADIO_STATUS: `u16` Fehler, `u16` behoben, `rssi`, `remrssi`, `txbuf`, `noise`, `remnoise` je `u8`.
- Funkwerte: `rssi = 1023 * (130 - remrssi) / 130` in `i32` (auf gleiche Rundung wie `scaleRange(-remrssi, -130, 0, 0, 1023)` achten), `rssi_dbm = -remrssi`, `rsnr = noise`, `link_quality = 100 * rssi / 255`; die ersten drei als `Report::Filtered`.
- `C-FIX(F-110)`: `remrssi` über 130 ergibt RSSI 0.
- Warteschlange für 4 Nachrichten; ist sie voll, fällt die neue weg. Aufgehoben werden nur PING, TIMESYNC, COMMAND_LONG und COMMAND_INT, denn nur sie wertet die Telemetrie aus (C hebt 15 Nachrichten jeder Art auf).
- no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
`CReceiver::full(16, |_| {})` startet C. Rahmen mit `bf_oracle_fc::mavlink::pack(&c.fc, 1, …)` bauen (Empfang läuft in C auf Kanal 0). In C lesen: `"mavlink.c:txbuff_free"` (`u8`), `"mavlink.c:txbuff_valid"` (`bool`); RSSI nach dem Filter ist schwer zu vergleichen, darum die Werte in C direkt aus `scaleRange` (`i32` fünfmal, Rückgabe `i32`) holen.
- 5000 Rahmen mit zufälligen Kanälen, auch 0 und 65535, kurze Nutzdaten ab 1 Byte, falsche Prüfsumme, Müll dazwischen; nach jedem Byte Zustand, nach jedem Rahmen alle 18 Kanäle und die Rahmenzeit gleich
- Alle Werte 0 bis 255 für `remrssi`, `rssi`, `noise`, `txbuf`
- Weitergereichte Nachrichten gegen `mavlinkGetNextQueueMessage` über den Umweg `CParser` auf Kanal 1 mit denselben Bytes; Überlauf der Warteschlange; HEARTBEAT wird nicht aufgehoben
- `settings` gegen `c.fc.uart_settings(0)`; vor dem ersten Rahmen stehen alle Kanäle auf `midrc`

## Nicht im Umfang
- Auswerten der weitergereichten Nachrichten (T-1628), Wahl der Quelle für RSSI

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-rx --all-targets -- -D warnings` ohne Meldung
