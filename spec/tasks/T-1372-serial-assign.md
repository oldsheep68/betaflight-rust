+++
id = "T-1372"
title = "Schnittstellen: Belegung ändern"
status = "done"
layer = "core"
depends = ["T-1370"]
requirements = ["REQ-SERIAL-001"]
targets = []
paths = ["crates/bf-config/src/serial_assign.rs", "crates/bf-config/tests/serial_assign.rs"]
context = [
  "ref/betaflight/src/main/io/serial_feature_map.c:335-405",
  "ref/betaflight/src/main/io/serial_feature_map.c:412-421",
  "ref/betaflight/src/main/io/serial_feature_map.c:423-446",
  "ref/betaflight/src/main/io/serial_feature_map.c:454-464",
  "ref/betaflight/src/main/io/serial_feature_map.c:469-517",
  "ref/betaflight/src/main/io/serial_feature_map.c:558-693",
  "ref/betaflight/src/main/io/serial_feature_map.c:695-746",
  "ref/betaflight/src/main/io/serial_feature_map.c:858-867",
  "ref/betaflight/src/main/io/serial_feature_map.c:869-880",
  "spec/tasks/T-1370-serial-functions.md:48-104",
]

[[test]]
id = "T-1372-1"
level = "host"
command = 'cargo test -p bf-config --test serial_assign'
measure = 'Konfiguration nach jeder Änderung gleich C, 20000 Fälle'
expect = 'gleich'
verifies = ["REQ-SERIAL-001"]
+++

# Schnittstellen: Belegung ändern

## Ziel
Ändert, welche Funktion an welcher Schnittstelle läuft: für alte `serial`-Befehle, MSP und zum Aufräumen einer unmöglichen Belegung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.
Jede Funktion (GPS, Empfänger, Telemetrie …) merkt sich in ihrer eigenen Konfiguration, an welcher Schnittstelle sie läuft. Die Kennungen: -1 keine, 20 USB, 30/31 Softserial, 40 LPUART1, 51 bis 65 UART1 bis UART15.
Zugriff: `cfg.get::<GpsConfig>().gps_uart`, `cfg.get_mut::<…>()`; Typen in `bf_config::gen_pg`: `MspConfig` (`msp_uart: [i8; 3]`, `msp_baud: [u8; 3]`), `GpsConfig` (`gps_uart`, `gps_baud`), `RxConfig` (`rx_uart`, `serialrx_provider`), `BlackboxConfig` (`blackbox_uart`, `blackbox_baud`), `EscSensorConfig` (`esc_sensor_uart`), `RcdeviceConfig` (`rcdevice_uart`), `VtxSettingsConfig` (`vtx_uart`, `vtx_type`), `RangefinderConfig` (`rangefinder_uart`), `OpticalflowConfig` (`opticalflow_uart`), `OsdConfig` (`osd_uart`, `displayPortDevice`, `osd_custom_text_uart`, `osd_custom_text_baud`), `TelemetryConfig` (`providers_0_protocol`, `providers_0_uart`, `providers_0_baud`, ebenso 1 und 2).
Fertig ist `serial_functions` (T-1370).

## Schnittstelle
```rust
/// Belegt `port` neu; `false`: geht nicht, dann bleibt alles unverändert. C: serialApplyFunctionMask
pub fn apply(cfg: &mut Config, port: i8, functions: u32) -> bool;
/// C: serialApplyPortBaud
pub fn set_baud(cfg: &mut Config, port: i8, class: BaudClass, baud: u8);
/// Räumt Schnittstellen mit unmöglicher Belegung, MSP bleibt. C: serialDropConflictingAssignments
pub fn drop_conflicts(cfg: &mut Config, ports: &[i8]);
/// Alles frei, MSP an der ersten. C: serialResetFeatureAssignments
pub fn reset(cfg: &mut Config, ports: &[i8]);
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_GIMBAL`: dieser Zweig entfällt.
- `vtx_type`: 3 SmartAudio, 4 Tramp, 5 MSP. `displayPortDevice`: 3 MSP, 4 FrSky OSD.
- Telemetrie-Protokoll: 0 keins, 1 FrSky Hub, 2 HoTT, 3 LTM, 4 SmartPort, 5 MAVLink, 6 IBUS.
- Kein `unwrap`, kein Panic bei beliebigem Inhalt der Konfiguration.
- Reihenfolge der Schritte in `serialApplyFunctionMask` genau einhalten: Der Zweig `USE_MSP_DISPLAYPORT` am Ende liest `osd_uart`, nachdem die Zeilen davor es schon gesetzt haben können.
- `reset` mit leerem `ports` ändert nichts an MSP.

## Tests
C starten: `Fc::full()`, `fc.boot(&test_config())` (`bf_oracle_fc::flight::test_config`), danach je Runde `fc.set_config(&cfg)` mit derselben Konfiguration wie in Rust. C-Funktionen: `fc.func::<extern "C" fn(i8) -> u32>("serialSynthesizeFunctionMask")`; `serialPortIdentifier_e` ist `i8`, `serialBaudClass_e` ist `u8`.
Der Vergleichsbuild kennt USB und UART1 bis UART8 (Kennungen 20, 51 bis 58) und hat weder `RcdeviceConfig`, `RangefinderConfig` noch `OpticalflowConfig`: diese drei im Vergleich auf -1 lassen und einzeln gegen feste Erwartungen prüfen. Vorher mit `fc.addr` nachsehen ist nicht nötig.
Zufällige Konfiguration: jedes `…_uart` aus -1, 20, 51, 52, 53, 54, damit Belegungen oft zusammenfallen; Protokoll 0 bis 6, `vtx_type` 0 bis 5, `displayPortDevice` 0 bis 5, `serialrx_provider` 0 bis 16, Baudraten 0 bis 15.
Nach jeder Änderung alle beteiligten Gruppen vergleichen: `fc.pg(pgn)` gegen `cfg.bytes(find(pgn))`, PGN aus `<Typ as bf_config::view::PgView>::PGN`.
- `apply`: 20000 zufällige Konfigurationen mal zufällige Masken aus 0 bis 3 Bits aus `function` (ohne RCDEVICE und LIDAR), dazu MSP + VTX_MSP bei vollen MSP-Plätzen; Rückgabe und Konfiguration vergleichen. Zähler: abgelehnt und angenommen je über 1000.
- `set_baud` für alle Klassen, `drop_conflicts` und `reset` nach zufälligen Belegungen, `ports = [20, 51, …, 58]`
- feste Erwartung: RC-Gerät, Abstands- und Flusssensor in `apply`, `drop_conflicts` und `reset`

## Nicht im Umfang
- Änderungen an `serial_functions.rs`, CLI und MSP

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-config --all-targets -- -D warnings` ohne Meldung
