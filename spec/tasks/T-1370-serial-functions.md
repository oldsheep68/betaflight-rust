+++
id = "T-1370"
title = "Schnittstellen: Belegung aus der Konfiguration lesen"
status = "done"
layer = "core"
depends = ["T-615"]
requirements = ["REQ-SERIAL-001"]
targets = []
paths = ["crates/bf-config/src/serial_functions.rs", "crates/bf-config/tests/serial_functions.rs"]
context = [
  "ref/betaflight/src/main/io/serial_feature_map.c:73-93",
  "ref/betaflight/src/main/io/serial_feature_map.c:97-109",
  "ref/betaflight/src/main/io/serial_feature_map.c:113-143",
  "ref/betaflight/src/main/io/serial_feature_map.c:146-225",
  "ref/betaflight/src/main/io/serial_feature_map.c:521-545",
  "ref/betaflight/src/main/io/serial_feature_map.c:547-556",
  "ref/betaflight/src/main/io/serial_feature_map.c:766-786",
  "ref/betaflight/src/main/io/serial_feature_map.c:788-801",
  "ref/betaflight/src/main/io/serial_feature_map.c:803-856",
  "ref/betaflight/src/main/io/serial.h:36-55",
  "ref/betaflight/src/main/io/serial.c:372-382",
  "ref/betaflight/src/main/io/serial.c:384-391",
  "ref/betaflight/src/main/io/serial.c:418-421",
  "ref/betaflight/src/main/io/serial.c:436-473",
  "ref/betaflight/src/main/io/serial.c:475-506",
  "ref/betaflight/src/main/telemetry/telemetry.c:221-252",
]

[[test]]
id = "T-1370-1"
level = "host"
command = 'cargo test -p bf-config --test serial_functions'
measure = 'alle Abfragen gleich C über 20000 Belegungen'
expect = 'gleich'
verifies = ["REQ-SERIAL-001"]
+++

# Schnittstellen: Belegung aus der Konfiguration lesen

## Ziel
Sagt, welche Funktionen an einer Schnittstelle laufen, mit welcher Baudrate, und ob das zusammenpasst.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.
Jede Funktion (GPS, Empfänger, Telemetrie …) merkt sich in ihrer eigenen Konfiguration, an welcher Schnittstelle sie läuft. Die Kennungen: -1 keine, 20 USB, 30/31 Softserial, 40 LPUART1, 51 bis 65 UART1 bis UART15.
Zugriff: `cfg.get::<GpsConfig>().gps_uart`, `cfg.get_mut::<…>()`; Typen in `bf_config::gen_pg`: `MspConfig` (`msp_uart: [i8; 3]`, `msp_baud: [u8; 3]`), `GpsConfig` (`gps_uart`, `gps_baud`), `RxConfig` (`rx_uart`, `serialrx_provider`), `BlackboxConfig` (`blackbox_uart`, `blackbox_baud`), `EscSensorConfig` (`esc_sensor_uart`), `RcdeviceConfig` (`rcdevice_uart`), `VtxSettingsConfig` (`vtx_uart`, `vtx_type`), `RangefinderConfig` (`rangefinder_uart`), `OpticalflowConfig` (`opticalflow_uart`), `OsdConfig` (`osd_uart`, `displayPortDevice`, `osd_custom_text_uart`, `osd_custom_text_baud`), `TelemetryConfig` (`providers_0_protocol`, `providers_0_uart`, `providers_0_baud`, ebenso 1 und 2).

## Schnittstelle
```rust
/// C: serialPortFunction_e
pub mod function {
    pub const MSP: u32 = 1 << 0;
    pub const GPS: u32 = 1 << 1;
    pub const TELEMETRY_FRSKY_HUB: u32 = 1 << 2;
    pub const TELEMETRY_HOTT: u32 = 1 << 3;
    pub const TELEMETRY_LTM: u32 = 1 << 4;
    pub const TELEMETRY_SMARTPORT: u32 = 1 << 5;
    pub const RX_SERIAL: u32 = 1 << 6;
    pub const BLACKBOX: u32 = 1 << 7;
    pub const TELEMETRY_MAVLINK: u32 = 1 << 9;
    pub const ESC_SENSOR: u32 = 1 << 10;
    pub const VTX_SMARTAUDIO: u32 = 1 << 11;
    pub const TELEMETRY_IBUS: u32 = 1 << 12;
    pub const VTX_TRAMP: u32 = 1 << 13;
    pub const RCDEVICE: u32 = 1 << 14;
    pub const LIDAR: u32 = 1 << 15;
    pub const FRSKY_OSD: u32 = 1 << 16;
    pub const VTX_MSP: u32 = 1 << 17;
    pub const OSD_CUSTOM_TEXT: u32 = 1 << 19;
}
/// C: SERIAL_PORT_NONE, SERIAL_PORT_USB_VCP
pub const NONE: i8 = -1;
pub const USB: i8 = 20;
/// C: baudRates, Index wie in der Konfiguration
pub const BAUD_RATES: [u32; 16] = [0, 9600, 19200, 38400, 57600, 115200, 230400, 250000, 400000, 460800, 500000, 921600, 1000000, 1500000, 2000000, 2470000];
/// C: serialBaudClass_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BaudClass { Msp = 0, Gps, Telemetry, Blackbox }
/// C: portSharing_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing { Unused, NotShared, Shared }

/// Bits aus [`function`]. C: serialSynthesizeFunctionMask
pub fn functions(cfg: &Config, port: i8) -> u32;
/// C: serialSynthesizePortBaud, serialDefaultPortBaud
pub fn baud(cfg: &Config, port: i8, class: BaudClass) -> u8;
pub fn default_baud(class: BaudClass) -> u8;
/// Schnittstellen, die ohne eigenen Eintrag MSP sprechen: OSD, dann Videosender; gleiche nur einmal. C: serialImpliedMspPorts
pub fn implied_msp_ports(cfg: &Config) -> [Option<i8>; 2];
/// Bits eines alten `serial`-Befehls umrechnen. C: serialFunctionMaskFromLegacy
pub fn from_legacy(mask: u32) -> u32;
/// C: determinePortSharing
pub fn sharing(cfg: &Config, port: i8, function: u32) -> Sharing;
/// Erste Schnittstelle aus `ports`, an der beides läuft. C: findSharedSerialPort ohne die Suche nach der offenen Schnittstelle
pub fn find_shared(cfg: &Config, ports: &[i8], mask: u32, with: u32) -> Option<i8>;
/// C: serialPortFunctionsConflict
pub fn conflict(cfg: &Config, port: i8) -> bool;
/// `ports`: Schnittstellen des Boards, C: serialPortIdentifiers. C: isSerialConfigValid
pub fn is_valid(cfg: &Config, ports: &[i8]) -> bool;
/// Empfänger und Telemetrie dürfen sich die Schnittstelle teilen. C: telemetryCheckRxPortShared
pub fn rx_and_telemetry_share(cfg: &Config, port: i8) -> bool;
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_GIMBAL`: dieser Zweig entfällt.
- `vtx_type`: 3 SmartAudio, 4 Tramp, 5 MSP. `displayPortDevice`: 3 MSP, 4 FrSky OSD.
- Telemetrie-Protokoll: 0 keins, 1 FrSky Hub, 2 HoTT, 3 LTM, 4 SmartPort, 5 MAVLink, 6 IBUS.
- Kein `unwrap`, kein Panic bei beliebigem Inhalt der Konfiguration.
- `TELEMETRY_SHAREABLE_PORT_FUNCTIONS_MASK` ist FrSky Hub, LTM und MAVLink; `TELEMETRY_PORT_FUNCTIONS_MASK` ist FrSky Hub, HoTT, LTM, SmartPort und MAVLink, ohne IBUS.
- Softserial sind die Kennungen 30 bis 39.
- `determinePortSharing` nimmt `function` in C als `serialPortFunction_e`; `mask == function` vergleicht die ganze Maske.
- `serialrx_provider`: Spektrum2048 1, SBUS 2, SUMD 3, SUMH 4, XBUS B 5, XBUS B RJ01 6, IBUS 7, Spektrum1024 15, MAVLink 16.

## Tests
C starten: `Fc::full()`, `fc.boot(&test_config())` (`bf_oracle_fc::flight::test_config`), danach je Runde `fc.set_config(&cfg)` mit derselben Konfiguration wie in Rust. C-Funktionen: `fc.func::<extern "C" fn(i8) -> u32>("serialSynthesizeFunctionMask")`; `serialPortIdentifier_e` ist `i8`, `serialBaudClass_e` ist `u8`.
Der Vergleichsbuild kennt USB und UART1 bis UART8 (Kennungen 20, 51 bis 58) und hat weder `RcdeviceConfig`, `RangefinderConfig` noch `OpticalflowConfig`: diese drei im Vergleich auf -1 lassen und einzeln gegen feste Erwartungen prüfen. Vorher mit `fc.addr` nachsehen ist nicht nötig.
Zufällige Konfiguration: jedes `…_uart` aus -1, 20, 51, 52, 53, 54, damit Belegungen oft zusammenfallen; Protokoll 0 bis 6, `vtx_type` 0 bis 5, `displayPortDevice` 0 bis 5, `serialrx_provider` 0 bis 16, Baudraten 0 bis 15.
- 20000 zufällige Konfigurationen, je Runde alle Kennungen -1, 20, 30, 40, 51 bis 58: `functions`, `baud` mit allen Klassen, `sharing` mit jedem Bit, `conflict`; dazu `implied_msp_ports` (`serialImpliedMspPorts(*mut i8, u32) -> u32`) und `is_valid` mit `ports = [20, 51, …, 58]`
- jede Runde zählt, wie oft `conflict` und `is_valid` wahr und falsch waren; alle vier Zähler müssen über 100 liegen. Dafür in jeder zweiten Runde wenige Funktionen belegen und `msp_uart[0] = 20` setzen
- `from_legacy` mit allen einzelnen Bits und 1000 zufälligen Werten
- feste Erwartung: RC-Gerät, Abstands- und Flusssensor

## Nicht im Umfang
- Belegung ändern (T-1372), Schnittstellen öffnen, CLI und MSP

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-config --all-targets -- -D warnings` ohne Meldung
