+++
id = "T-1626"
title = "MAVLink: Intervalle, Sendezeitpunkte und Meldungen"
status = "done"
layer = "core"
depends = ["T-1624"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/mavlink/schedule.rs", "crates/bf-io/tests/telemetry_mavlink_schedule.rs"]
context = [
  "crates/bf-io/src/telemetry/mavlink/mod.rs",
  "ref/betaflight/src/main/telemetry/mavlink.c:180-189",
  "ref/betaflight/src/main/telemetry/mavlink.c:191-229",
  "ref/betaflight/src/main/telemetry/mavlink.c:1432-1467",
  "ref/betaflight/src/main/telemetry/mavlink.c:1469-1481",
  "ref/betaflight/src/main/telemetry/mavlink.c:424-434",
  "ref/betaflight/src/main/telemetry/mavlink.c:1504-1519",
  "ref/betaflight/src/main/telemetry/mavlink.c:1521-1532",
  "ref/betaflight/src/main/telemetry/mavlink.c:1591-1606",
  "ref/betaflight/src/main/rx/mavlink.c:248-258",
  "crates/bf-io/src/osd/warnings.rs:55-60",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/common/mod.rs:29-32",
  "crates/bf-io/tests/common/mod.rs:61-76",
  "crates/bf-io/tests/common/mod.rs:141-150",
]

[[test]]
id = "T-1626-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_mavlink_schedule'
measure = 'gesendete Bytes und Intervalle gegen das C-Original über 60 s Flug'
expect = 'gleich'
verifies = ["REQ-TLM-002"]
+++

# MAVLink: Intervalle, Sendezeitpunkte und Meldungen

## Ziel
Jede Nachricht zu ihrer Zeit senden, die Intervalle zur Laufzeit ändern und Gründe melden, die das Bewaffnen sperren.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Schedule { … }
impl Schedule {
    /// C: configureMAVLinkOutputMessagesIntervals
    pub fn new(cfg: &TelemetryConfig, now_ms: u32) -> Self;
    /// µs; -1: abgeschaltet, 0: unbekannte Nummer. C: getMessageUpdateInterval
    pub fn interval_us(&self, id: u32) -> i32;
    /// ms; 0: Wert aus der Konfiguration, `u32::MAX`: abschalten. `false`: unbekannte Nummer. C: setMessageUpdateInterval
    pub fn set_interval(&mut self, id: u32, interval_ms: u32, cfg: &TelemetryConfig, now_ms: u32) -> bool;
    /// `tx_free`: freier Sendepuffer im Funkmodul in Prozent, `None` ohne solche Meldung.
    /// C: handleMAVLinkTelemetry nach dem Empfang
    pub fn process(&mut self, input: &MavInput, tx_free: Option<u8>, encoder: &mut Encoder, port: &mut dyn Serial);
}
```
Aus T-1624: `messages::OUTPUTS`, `messages::send_output(id, input, encoder, port)`, `messages::send(kind, target, encoder, port, |w| …)`.

## Vorgaben
- Gruppen in der Reihenfolge von `OUTPUTS`: `mavlink_extended_status_rate`, `mavlink_rc_channels_rate`, viermal `mavlink_position_rate`, `mavlink_extra1_rate`, zweimal `mavlink_extra2_rate`, `mavlink_extra3_rate`.
- Ohne `tx_free` höchstens alle 20 ms (`now_us`, `wrapping_sub`), sonst bei jedem Aufruf mit `tx_free > cfg.mavlink_min_txbuff`.
- `C-FIX(F-109)`: `set_interval` zieht den nächsten Zeitpunkt auf höchstens `now_ms + interval` vor; `interval_us` rechnet in 64 Bit und begrenzt auf `i32::MAX`; fällig ist eine Nachricht bei `now_ms.wrapping_sub(next) as i32 >= 0`. Abgeschaltete Nachrichten, die wieder eingeschaltet werden, kommen nach einem Intervall.
- STATUSTEXT (253, 54, 83): Dringlichkeit `u8` 5, Text 50 Bytes mit 0 aufgefüllt, `u16` 0, `u8` 0. Der Text baut sich wie in C auf, höchstens 49 Zeichen. Nur bei geänderten Sperren, nicht wenn alle weg sind.
- no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
C: `boot_telemetry(5, …)`, dann `fc.set_time(…)` und `fc.call("mavlink.c:configureMAVLinkOutputMessagesIntervals")` zur selben Zeit wie `Schedule::new`; `"mavlink.c:lastMavlinkMessageTime"` und `"mavlink.c:lastArmingDisableFlags"` (`u32`) auf 0. Danach je Schritt `fc.call("handleMAVLinkTelemetry")`. Freier Puffer: `"mavlink.c:txbuff_valid"` (`bool`), `"mavlink.c:txbuff_free"` (`u8`). Die Bytes in Rahmen zerlegen (Länge im zweiten Byte, 12 Bytes Rand) und vergleichen; bei Nummer 33 die Zeit und die Prüfsumme auslassen (F-108).
- 60 s in Schritten von 1 bis 15 ms mit zufälligem Flugzustand, Raten je Gruppe zufällig 0 bis 60; mit und ohne `tx_free`, Grenzwerte `mavlink_min_txbuff` 0, 33, 100
- Intervalle: `interval_us` für alle Nummern und 999 gegen `"mavlink.c:getMessageUpdateInterval"` (`u32 -> i32`); `set_interval` gegen `"mavlink.c:setMessageUpdateInterval"` (`u32, u32 -> bool`) mit 0, 1, 19, 20, 500 und `u32::MAX`, im Vergleich mit C nur Werte, die nicht kürzer sind als das laufende Intervall
- Jede der 30 Sperren einzeln, 500 zufällige Kombinationen, alle zusammen
- Ohne C: 10 Minuten auf 1 s verkürzt, nächste Nachricht nach 1 s; 80 Minuten Intervall meldet `i32::MAX`; Überlauf von `now_ms`

## Nicht im Umfang
- Empfang und Antworten (T-1628), Öffnen der Schnittstelle

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
