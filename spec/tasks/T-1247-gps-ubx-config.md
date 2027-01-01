+++
id = "T-1247"
title = "GPS: Einstellungen für u-blox-Empfänger"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/ubx_config.rs", "crates/bf-io/tests/gps_ubx_config.rs"]
context = [
  "ref/betaflight/src/main/io/gps.h:35-125",
  "ref/betaflight/src/main/io/gps.c:136-193",
  "ref/betaflight/src/main/io/gps.c:215-310",
  "ref/betaflight/src/main/io/gps.c:493-499",
  "ref/betaflight/src/main/io/gps.c:511-560",
  "ref/betaflight/src/main/io/gps.c:612-634",
  "ref/betaflight/src/main/io/gps.c:646-665",
  "ref/betaflight/src/main/io/gps.c:726-930",
  "ref/betaflight/src/main/io/gps.c:934-946",
  "crates/bf-config/src/gen_pg.rs:1181-1198",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:439-450",
]

[[test]]
id = "T-1247-1"
level = "host"
command = 'cargo test -p bf-io --test gps_ubx_config'
measure = 'gesendete Bytes gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Einstellungen für u-blox-Empfänger

## Ziel
Baut die Meldungen, mit denen die Firmware einen u-blox-Empfänger einstellt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Fähigkeiten nach Baureihe. C: ubloxM7orAbove, ubloxM8orAbove, ubloxM9orAbove
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Module { pub m7: bool, pub m8: bool, pub m9: bool }
/// Fertige Meldung samt Vorspann und Prüfsumme
#[derive(Clone, Debug, PartialEq)]
pub struct Message { … }                       // Puffer mit 140 Bytes und Länge
impl Message {
    pub fn new(class: u8, id: u8, payload: &[u8]) -> Self;     // Nutzdaten über 132 Bytes werden abgeschnitten
    pub fn bytes(&self) -> &[u8];
    pub fn id(&self) -> u8;                                    // C: ackWaitingMsgId
    /// `true`: Es wird keine Antwort abgewartet. C: skipAck
    pub fn skip_ack(&self) -> bool;
}
pub fn poll_version() -> Message;                              // MON-VER ohne Nutzdaten
pub fn poll_gnss() -> Message;                                 // C: ubloxSendPollMessage(MSG_CFG_GNSS)
pub fn gnss(payload: &[u8]) -> Message;                        // CFG-GNSS, wartet auf Antwort
pub fn flight_model(m: Module, model: u8, cfg: &GpsConfig) -> Message;          // C: ubloxSendNAV5Message
pub fn assist_now(m: Module) -> Message;                       // C: ubloxAssistNowAutonomous
pub fn power_mode(m: Module) -> Option<Message>;               // C: ubloxSendPowerMode; unter M8 `None`
pub fn message_rate(class: u8, id: u8, rate: u8) -> Message;   // C: ubloxSetMessageRate
pub fn message_rate_valset(key: u32, rate: u8) -> Message;     // C: ubloxSetMessageRateValSet
pub fn disable_nmea() -> Message;                              // C: ubloxDisableNMEAValSet
pub fn nav_rate(m: Module, rate_hz: u16) -> Message;           // C: ubloxSetNavRate(rate, 1, 1)
pub fn sbas(m: Module, cfg: &GpsConfig) -> Message;            // C: ubloxSetSbas
pub fn sat_info_rate(m: Module, divisor: u8) -> Message;       // C: setSatInfoMessageRate
```
Die Konstanten der Klassen, Meldungen und Schlüssel, die hier und in T-1248 gebraucht werden, sind `pub`.

## Vorgaben
- Kein `unsafe`: Nutzdaten Byte für Byte in Little Endian schreiben. Die Strukturen in C sind lückenlos (`packed`) oder zufällig ohne Lücken; Längen: NAV5 36, NAV5X 40, SBAS 8, PMS 8, RATE 6, MSG 3.
- `skip_ack` für jede Meldung genau wie in C: Bei `nav_rate` ist es gegenüber den anderen vertauscht (`C-COMPAT`).
- `nav_rate` mit 0 Hz: wie 1 Hz, keine Division durch 0.
- `gps_ublox_utc_standard` über 4: wie 0.
- Reihenfolge der Schlüssel in VALSET wie in C.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_gps(1, …)`. Die C-Funktionen sind `static` und über `fc.func::<…>("gps.c:ubloxSetSbas")` erreichbar; vor jedem Aufruf `fc.serial_tx(PORT)` leeren, danach die Bytes vergleichen. Die Baureihe steht in `gpsData`, Bytes 34 bis 36.
- jede Funktion für die Baureihen M6, M7, M8, M9 und alle Werte der Einstellungen: `sbasMode` 0 bis 5, `sbas_integrity`, `gps_ublox_utc_standard` 0 bis 4, Modelle 0 bis 7, 1 bis 25 Hz
- `skip_ack` gegen `ackState` in `gpsData` (Byte 32: 1 warten, 2 erhalten), `id` gegen Byte 31
- überlange Nutzdaten und 0 Hz ohne Panic
- Fehlt eine Funktion als Symbol, weil der Compiler sie eingefügt hat, über den Ablauf mit `gps_task` prüfen

## Nicht im Umfang
- Ablauf und Wartezeiten (T-1248)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
