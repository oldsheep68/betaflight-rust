+++
id = "T-1628"
title = "MAVLink: Empfang, Anfragen und Antworten"
status = "done"
layer = "core"
depends = ["T-1622", "T-1626", "T-1630"]
requirements = ["REQ-TLM-030"]
targets = []
paths = ["crates/bf-io/src/telemetry/mavlink/requests.rs", "crates/bf-io/tests/telemetry_mavlink_requests.rs"]
context = [
  "crates/bf-io/src/telemetry/mavlink/mod.rs",
  "ref/betaflight/src/main/telemetry/mavlink.c:139-148",
  "ref/betaflight/src/main/telemetry/mavlink.c:253-354",
  "ref/betaflight/src/main/telemetry/mavlink.c:380-412",
  "ref/betaflight/src/main/telemetry/mavlink.c:425-514",
  "ref/betaflight/src/main/telemetry/mavlink.c:696-710",
  "ref/betaflight/src/main/telemetry/mavlink.c:713-767",
  "ref/betaflight/src/main/telemetry/mavlink.c:797-812",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/common/mod.rs:29-32",
  "crates/bf-io/tests/common/mod.rs:61-76",
  "crates/bf-io/tests/common/mod.rs:141-150",
]

[[test]]
id = "T-1628-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_mavlink_requests'
measure = 'Antworten und Handlungen gegen das C-Original über 20000 Nachrichten'
expect = 'gleich'
verifies = ["REQ-TLM-030"]
+++

# MAVLink: Empfang, Anfragen und Antworten

## Ziel
Bytes der Bodenstation annehmen, Anfragen beantworten und Befehle weiterreichen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Eine Nachricht beantworten; auch für Nachrichten, die der Empfänger zerlegt hat. C: mavlinkDispatch
pub fn dispatch(msg: &Message, input: &MavInput, schedule: &mut Schedule, encoder: &mut Encoder,
    port: &mut dyn Serial) -> Option<Action>;

/// MAVLink an einer eigenen Schnittstelle.
pub struct Mavlink { pub schedule: Schedule, pub encoder: Encoder, … }
impl Mavlink {
    /// C: configureMAVLinkTelemetryPort, configureMAVLinkOutputMessagesIntervals
    pub fn new(cfg: &TelemetryConfig, now_ms: u32) -> Self;
    /// Liest höchstens 64 Bytes, antwortet, sendet fällige Nachrichten. `action` bekommt jede Handlung.
    /// C: handleMAVLinkTelemetry
    pub fn process(&mut self, input: &MavInput, port: &mut dyn Serial, action: &mut dyn FnMut(Action));
}
```
Vorhanden: `bf_common::mavlink::{Encoder, Kind, Message, Parser}`; `messages::send(kind, target, encoder, port, |w| …)`; `Schedule::{new, interval_us, set_interval, process}` (`process` bekommt `None` für `tx_free`); `commands::{param_to_u32, execute}`.

## Felder auf der Leitung
Empfangen, klein zuerst: PING `u64` Zeit, `u32` Nummer, `u8` Zielsystem, `u8` Zielgerät. TIMESYNC `i64` tc1, `i64` ts1, Ziel wie PING. COMMAND_LONG sieben `f32`, `u16` Befehl, Zielsystem, Zielgerät. COMMAND_INT vier `f32`, `i32` x, `i32` y, `f32` z, `u16` Befehl, Zielsystem, Zielgerät. Fehlende Bytes sind 0.

Gesendet (Nummer, Länge, CRC-Zusatz):
- PING (4, 14, 237), TIMESYNC (111, 18, 34): Felder wie oben, Ziel ist der Absender; tc1 = `now_us * 1000` in `i64`
- COMMAND_ACK (77, 10, 143): Befehl `u16`, Antwort `u8`, `u8` 0, `i32` 0, Zielsystem, Zielgerät `u8`
- AUTOPILOT_VERSION (148, 78, 178): `u64` 8192, `u64` `uid[0] << 32 | uid[1]`, `u32` `26 << 24 | 12 << 16`, dreimal `u32` 0, zweimal `u16` 0, 24 Bytes 0, `uid` in 12 Bytes, 6 Bytes 0
- PROTOCOL_VERSION (300, 22, 217): 200, 100, 200 `u16`, 16 Bytes 0
- COMPONENT_INFORMATION (395, 212, 0): `now_ms`, sonst 0
- AVAILABLE_MODES (435, 47, 134): Nummer ab 0 `u32`, Eigenschaften `u32`, 8, Nummer ab 1, Standardmodus `u8`, Name in 35 Bytes, `u8` 1. Standardmodus: Alt Hold 4, Pos Hold 1, Autopilot 6, RTL und Failsafe 5, sonst 0; Failsafe hat Eigenschaft 2
- AVAILABLE_MODES_MONITOR (437, 1, 30): 1
- MESSAGE_INTERVAL (244, 6, 95): `i32` µs, `u16` Nummer

Befehle: 520 Fähigkeiten, 512 Nachricht anfordern, 511 Intervall setzen.

## Vorgaben
- Ziel des Rahmens (`target` in `send`): bei PING und TIMESYNC die ganze Kennung des Absenders (`msg.sysid`, `u32`), im Feld steht dann bei Werten über 255 der Platzhalter `MAVLINK_TARGET_SYSTEM_SENTINEL` = UINT8_MAX (`mavlink_msg_target_field`). Bei COMMAND_ACK nur das niedrige Byte der Kennung.
- Reihenfolge: zuerst die angeforderte Nachricht, dann COMMAND_ACK.
- `C-FIX(F-109)`: `param2` in 511, das nicht endlich ist, ergibt `DENIED` (auch -unendlich); sonst `(param2 / 1000.0) as u32`, unter 1000 gilt 1.
- COMMAND_LONG 179 trägt Breite und Länge in Grad: `libm::roundf(p5 * 1.0e7) as i32`, Höhe `libm::roundf(p7 * 100.0) as i32`, nur wenn alle drei endlich sind.
- 520, 512 und 511 gelten nur als COMMAND_LONG; als COMMAND_INT gehen sie an `commands::execute`.
- Der Neustart selbst liegt beim Aufrufer (`Action::Reboot`). no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
C: `boot_telemetry(5, …)`; Rahmen mit `bf_oracle_fc::mavlink::pack(&fc, 1, …)` bauen (Kanal 1, damit die Laufnummer der Antworten stimmt) und mit `fc.serial_rx(PORT, …)` übergeben, dann `fc.call("handleMAVLinkTelemetry")`. Andere Absender: Bytes 5 und 6 ändern und die Prüfsumme neu rechnen, oder in Rust mit eigenem Hilfscode packen. Alle Raten in der Konfiguration 0, damit nur Antworten kommen; `arming_disable_flags` 0. Neustart (246 mit 1 und 3) nicht an C schicken.
- 20000 zufällige Nachrichten aller vier Arten: Ziel 0/0, 1/1, 1/2, 2/1; bekannte und unbekannte Befehle; `param1` aus den Nummern oben, 0, 999, -1, NaN; `param2` 0 bis 9, -1, 999, 1000, 50000, 1e7; auch abgeschnittene Nutzdaten. Antworten gleich, `interval_us` aller Nummern danach gleich
- 200 Bytes auf einmal: 64 je Aufruf, wie in C
- Raten eingeschaltet, 5 s Betrieb mit Anfragen dazwischen: gleiche Reihenfolge der Rahmen (Nummer 33 ohne Zeit, F-108)
- Ohne C: `param2` unendlich und -unendlich ergibt `DENIED`; Neustart liefert die Handlung und eine Antwort

## Nicht im Umfang
- Ausführen der Handlungen, Wegpunkte, Öffnen und Teilen der Schnittstelle

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
