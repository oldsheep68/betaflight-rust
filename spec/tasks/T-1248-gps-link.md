+++
id = "T-1248"
title = "GPS: Verbindung zum Empfänger"
status = "done"
layer = "core"
depends = ["T-1240", "T-1243", "T-1245", "T-1247"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/link.rs", "crates/bf-io/tests/gps_link.rs"]
context = [
  "ref/betaflight/src/main/io/gps.h:151-162",
  "ref/betaflight/src/main/io/gps.c:89-126",
  "ref/betaflight/src/main/io/gps.c:364-391",
  "ref/betaflight/src/main/io/gps.c:393-401",
  "ref/betaflight/src/main/io/gps.c:951-1019",
  "ref/betaflight/src/main/io/gps.c:1024-1301",
  "ref/betaflight/src/main/io/gps.c:1613-1665",
  "ref/betaflight/src/main/io/gps.c:1690-1700",
  "ref/betaflight/src/main/io/gps.c:2662-2670",
  "ref/betaflight/src/main/io/gps.c:2787-2800",
  "ref/betaflight/src/main/io/gps.c:3034-3040",
  "crates/bf-io/src/gps/mod.rs",
  "crates/bf-io/src/gps/ubx_config.rs:1-90~",
  "crates/bf-io/src/gps/ubx.rs:1-60~",
  "crates/bf-io/src/gps/nmea.rs:1-50~",
  "crates/bf-io/src/gps/home.rs:1-60~",
  "crates/bf-config/src/gen_pg.rs:1181-1198",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:453-459",
  "crates/bf-io/tests/common/mod.rs:462-470",
  "crates/bf-io/tests/c_side.rs:252-263",
]

[[test]]
id = "T-1248-1"
level = "host"
command = 'cargo test -p bf-io --test gps_link'
measure = 'Zustand und gesendete Bytes je Aufruf gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Verbindung zum Empfänger

## Ziel
Findet die Baudrate, stellt den Empfänger ein und überwacht die Verbindung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Input<'a> { pub now_ms: u32, pub now_us: u32, pub armed: bool, pub min_sats: u8, pub rx: &'a [u8] }
/// Was der Aufrufer danach tut
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Events { pub solution: bool, pub beep: bool, pub led_toggle: bool, pub time: Option<DateTime> }
pub struct Link { … }      // gpsData, Nmea, Ubx, Home und alle `static` aus den C-Funktionen
impl Link {
    /// Baudrate aus `cfg.gps_baud`; stellt sie am Port ein. C: gpsInit
    pub fn new(cfg: &GpsConfig, now_ms: u32, port: &mut dyn GpsPort) -> Self;
    /// C: gpsUpdate für GPS_NMEA und GPS_UBLOX
    pub fn update(&mut self, input: &Input, cfg: &GpsConfig, gps: &mut GpsState, port: &mut dyn GpsPort) -> Events;
    /// Beim Scharfschalten und Abgleich des Kreisels: Home::reset, bei UBLOX danach `sat_info_rate(…, 0)`
    pub fn reset_home(&mut self, cfg: &GpsConfig, min_sats: u8, gps: &mut GpsState, port: &mut dyn GpsPort);
    pub fn state(&self) -> u8;                 // C: gpsState_e
    pub fn position(&self) -> u32;             // C: state_position
    pub fn sensor_present(&self) -> bool;      // C: sensors(SENSOR_GPS)
    pub fn version(&self) -> u8;               // C: ubloxVersion_e
    pub fn home(&self) -> &Home;
}
```

## Vorgaben
- Reihenfolge je Aufruf: Bytes lesen, Zustand bearbeiten, LED, Startpunkt und Ton. Eine Lösung ruft `Home::update` sofort, nicht erst am Ende.
- Alle Bytes aus `rx` werden gelesen; das Zeitlimit und der Wechsel der Taskrate sind Sache der Firmware.
- `Ack` zählt nur, wenn `ackState` wartet und `msg_id` zur letzten Meldung passt; siehe `ubx.rs` und C-Zeilen in `context`.
- `Gnss`: Antwort mit `gnss_reply` und `ubx_config::gnss` sofort senden.
- `C-FIX(F-069)`: Alle Befehle aus `nmeaCustomCommands` senden, einen je 500 ms, erst danach nach `RECEIVING_DATA`. C sendet nur den ersten.
- `C-FIX(F-070)`: Bei `LOST_COMMUNICATION` Version auf unbekannt und `ubloxUsingFlightModel` auf `false` setzen. C sucht nach einem Neustart des Moduls die Baudrate nie wieder.
- `C-COMPAT`: Auch an einen NMEA-Empfänger geht bei `autoConfig` und Fix einmal die Meldung `flight_model`.
- Zeitvergleiche wie `cmp32`: `a.wrapping_sub(b) as i32`.
- Baudraten nach `baudRates[]`: 230400, 115200, 57600, 38400, 19200, 9600; in `gps_baud` stehen dafür 6, 5, 4, 3, 2, 1 (`baudRate_e`). Jeder andere Wert bedeutet 230400.

## Tests
Testdatei beginnt mit `mod common;`. Beide Seiten bekommen dieselben Bytes: C über `gps_task`, Rust über `update` mit einem Port, der Bytes und Baudrate festhält. Ein nachgebildeter Empfänger im Test antwortet auf MON-VER, `$PUBX` und Einstellungen, aber nur, wenn die Baudrate stimmt.
- je Aufruf (10 ms) gleich: gesendete Bytes, Baudrate (`fc.uart_settings`), `gps_link`, Lösung, `gps_state`
- UBX: Baureihen M6 bis M10, jede Anfangsbaudrate, `gps_baud`, `autoConfig`, alle Einstellungen; Antworten mit ACK, NACK, verspätet oder gar nicht; kein Empfänger über 90 s
- NMEA: ohne und mit einem Befehl gleich wie C; mit drei Befehlen eigener Test (F-069)
- Fix kommt, geht, Verbindung bricht 3 s ab; danach in C `platformVersion` und `ubloxUsingFlightModel` von Hand löschen, damit beide weiter gleich laufen (F-070)
- eigener Test: Modul startet mit 9600 Baud neu und wird wiedergefunden
- scharf und unscharf, `reset_home`, Ton genau einmal, LED höchstens alle 150 ms

## Nicht im Umfang
- GPS über MSP, virtuelles GPS, DroneCAN, Debugwerte, Zeitplanung des Tasks

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
