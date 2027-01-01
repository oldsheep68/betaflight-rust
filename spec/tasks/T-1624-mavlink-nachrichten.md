+++
id = "T-1624"
title = "MAVLink: Nachrichten mit Flugdaten"
status = "done"
layer = "core"
depends = ["T-1622"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/mavlink/messages.rs", "crates/bf-io/tests/telemetry_mavlink_messages.rs"]
context = [
  "crates/bf-io/src/telemetry/mavlink/mod.rs",
  "ref/betaflight/src/main/telemetry/mavlink.c:170-178",
  "ref/betaflight/src/main/telemetry/mavlink.c:231-245",
  "ref/betaflight/src/main/telemetry/mavlink.c:354-378",
  "ref/betaflight/src/main/telemetry/mavlink.c:880-907",
  "ref/betaflight/src/main/telemetry/mavlink.c:992-1013",
  "ref/betaflight/src/main/telemetry/mavlink.c:1161-1224",
  "ref/betaflight/src/main/telemetry/mavlink.c:1244-1273",
  "ref/betaflight/src/main/telemetry/mavlink.c:1278-1320",
  "crates/bf-flight/src/shared.rs:412-414",
  "crates/bf-common/src/sbuf.rs:83-106",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/common/mod.rs:29-32",
  "crates/bf-io/tests/common/mod.rs:61-76",
  "crates/bf-io/tests/common/mod.rs:141-150",
]

[[test]]
id = "T-1624-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_mavlink_messages'
measure = 'gesendete Bytes gegen das C-Original, 2000 zufällige Flugzustände je Nachricht'
expect = 'gleich'
verifies = ["REQ-TLM-002"]
+++

# MAVLink: Nachrichten mit Flugdaten

## Ziel
Die elf Nachrichten mit Flugdaten bauen und senden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Nummern der zehn regelmässigen Nachrichten, in der Reihenfolge von C (mavTelemetryOutputMessages)
pub const OUTPUTS: [u32; 10] = [1, 35, 24, 33, 49, 242, 30, 0, 74, 147];
/// Sendet die Nachricht `id` aus [`OUTPUTS`], sofern Daten da sind; nach SYS_STATUS folgt SYSTEM_TIME.
/// C: mavTelemetryOutputMessages[].sendMessageFunc
pub fn send_output(id: u32, input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial);
/// Packt und sendet einen Rahmen, auch für andere Module. C: mavlinkSendMessage
pub fn send(kind: Kind, target: u32, encoder: &mut Encoder, port: &mut dyn Serial, payload: impl FnOnce(&mut Writer));
/// Wert für `custom_mode`, siehe [`mav_mode`]. C: mavlinkComputeCustomMode
pub fn custom_mode(d: &FlightData) -> u8;
```

## Felder auf der Leitung
`Encoder::encode(kind, target, |w| …, &mut out) -> usize` aus `bf_common::mavlink` packt den Rahmen; `Kind { id, len, crc_extra }`. Alles klein zuerst, `f32` als `to_bits`. Nummer, Länge, CRC-Zusatz, dann die Felder in Sendereihenfolge:
- SYS_STATUS (1, 43, 124): Sensoren `u32` dreimal (vorhanden, eingeschaltet, `& 1023`), Last `u16` 0, Spannung `u16`, Strom `i16`, sechsmal `u16` 0, Restladung `i8`, dreimal `u32` 0
- SYSTEM_TIME (2, 12, 137): µs seit 1970 `u64` (`clock_ms * 1000`, 0 wenn `clock_ms <= 0`), `now_ms`
- RC_CHANNELS_RAW (35, 22, 244): `now_ms`, acht Kanäle `u16`, Port `u8` 0, RSSI `u8`. Kanal: `rc_data[i] * 500.0 + 1500.0` als `u16`, 0 ab `channel_count`. RSSI: `254 * rssi / 1023` in `i32`
- GPS_RAW_INT (24, 52, 24): `now_us` als `u64`, Breite, Länge, Höhe `i32` (`alt_cm * 10`), hdop, vdop, `ground_speed`, `ground_course * 10` `u16`, Fix, Satelliten `u8`, Höhe `i32` noch einmal, `h_acc`, `v_acc`, `s_acc`, `u32::MAX`, `u16` 0
- GLOBAL_POSITION_INT (33, 28, 104): Zeit `u32`, Breite, Länge, Höhe `i32` (`* 10`), `altitude_cm * 10`, `velocity` dreimal `i16`, `attitude[2] * 10` als `u16`
- GPS_GLOBAL_ORIGIN (49, 20, 39): Startpunkt Breite, Länge, Höhe (`* 10`), `now_us` als `u64`
- HOME_POSITION (242, 60, 104): Startpunkt wie oben, `f32` 0 dreimal, `1.0, 0.0, 0.0, 0.0`, 0 dreimal, `now_us` als `u64`
- ATTITUDE (30, 28, 39): `now_ms`, Rollen, Nicken, Gieren `f32`, dreimal `0.0`. Umrechnung `w as f32 / 10.0 * 0.0174532925`, Nicken mit negiertem Vorzeichen
- HEARTBEAT (0, 9, 50): Modus `u32`, Art, 22, Betriebsart, Zustand, 3 je `u8`
- VFR_HUD (74, 20, 20): `0.0`, Geschwindigkeit m/s, Höhe m, `0.0`, Kurs `i16`, Gas `u16`
- BATTERY_STATUS (147, 54, 154): verbraucht `i32` in mAh, `-1`, Temperatur `i16::MAX`, 10 Spannungen `u16` in mV, Strom `i16`, dreimal `u8` 0, Restladung `i8`, Restzeit `i32` 0, `u8` 0, 4 Spannungen `u16`, `u8` 0, `u32` 0

## Vorgaben
- `C-FIX(F-108)`: GLOBAL_POSITION_INT trägt `now_ms`.
- Mit `*  10` in Ganzzahlen `wrapping_mul`, Verkürzungen mit `as` wie in C (Spannung `* 10` in `u16`, Strom in `i16`).
- Art aus `mixer_mode`: 1 → 15; 2, 3, 9, 17 → 2; 6, 7, 10 → 13; 11, 27, 12, 13 → 14; 8, 14, 24 → 1; 15, 16 → 4; sonst 0. Betriebsart: 64, bewaffnet `| 192`, Modus nicht Acro `| 16`. Zustand: 3 am Boden, 4 bewaffnet, 5 bewaffnet mit Failsafe.
- Ausgelassen: `flightPlanNavIsRescuePlanActive` (Wegpunkte gibt es nicht).
- Gas: `rc_data[3]` auf -1..1 begrenzt, dann `100 * (x + 1) / 2` in `f32` in der Reihenfolge von `scaleRangef(x, -1, 1, 0, 100)`: `a = (100.0 - 0.0) * (x - -1.0); b = 1.0 - -1.0; a / b + 0.0`, dann `as u16`. Kurs siehe Kontext, `mah_drawn / divisor` als `i16`.
- GPS: `d.sensor(…)` oder `d.sensors & sensors::GPS != 0`; `GPS_MIN_SAT_COUNT` = 4. Batterie fehlt: `state >= 3`.
- no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
C: `let (fc, cfg) = boot_telemetry(5, |cfg| …)`; `apply(&fc, &d)`, `fc.set_time(us)`, dann die Funktion rufen, zum Beispiel `fc.call("mavlink.c:mavlinkSendAttitude")`, und `fc.serial_tx(PORT)` mit den Bytes in `Pipe::tx` vergleichen. Namen in der Reihenfolge von `OUTPUTS`: `mavlinkSendSystemStatus`, `…RCChannelsAndRSSI`, `…GpsRaw`, `…GpsGlobalPosition`, `…GpsGlobalOrigin`, `…HomePosition`, `…Attitude`, `…Heartbeat`, `…HUD`, `…BatteryStatus`. Der Encoder beginnt auf beiden Seiten bei 0, wenn vorher nichts gesendet wurde.
- Je Nachricht 2000 zufällige Zustände (`random_data`), Zeiten unter 71 Minuten; bei GLOBAL_POSITION_INT in C die Zeit prüfen und die vier Bytes samt Prüfsumme vom Vergleich ausnehmen
- `report_cell_voltage` 0 und 1 mit 0, 1, 4, 10, 12, 14 und 15 Zellen; `mavlink_mah_as_heading_divisor` 0, 1, 100
- Alle `mixer_mode` 0 bis 27 (C: `mixerConfig` ändern mit `fc.set_field("mixerConfig.mixerMode", …)` oder Neustart mit der Konfiguration); jeder Flugmodus einzeln
- Uhrzeit wie in `tests/telemetry_srxl.rs` über `rtcSet` (`*const i64`, ms); unbekannte Uhrzeit
- Unbekannte Nummer sendet nichts

## Nicht im Umfang
- Sendezeitpunkte und STATUSTEXT (T-1626), Antworten an die Bodenstation (T-1628)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
