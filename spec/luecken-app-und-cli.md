# Lücken bei App und Befehlszeile (1.1.2027)

Gezählt gegen `msp.c` und `cmdTable` in `cli.c`. Grundlage sind Konstanten und Namen im Port, nicht jede einzelne Antwort.

## App (MSP): 36 von 172 Nachrichten fehlen

Alle zwölf Einstellungsseiten lesen und speichern. Es fehlen:

- **Akku und Motoren:** VOLTAGE_METERS, CURRENT_METERS, MOTOR_TELEMETRY, ESC_SENSOR_DATA, MSP2_SEND_DSHOT_COMMAND, SERVO
- **Sensoren:** ALTITUDE, SONAR_ALTITUDE, PITOT, MAG_CALIBRATION, DEBUG, MSP2_SENSOR_CONFIG_ACTIVE, MSP2_GYRO_SENSOR_ACTIVE
- **GPS:** RAW_GPS, COMP_GPS, GPSSVINFO, SET_RAW_GPS, MSP2_SENSOR_GPS
- **Empfänger und VTX:** TX_INFO, SET_TX_INFO, MSP2_BETAFLIGHT_BIND
- **OSD:** OSD_CHAR_WRITE, MSP2_GET_OSD_WARNINGS
- **Board und Übriges:** SET_BOARD_INFO, SET_SIGNATURE, RTC, MULTIPLE_MSP, CAMERA_CONTROL, TRANSPONDER_CONFIG,
  SET_TRANSPONDER_CONFIG, WING, SET_WING, MSP2_CLI_COMMAND, MSP2_CLI_SETTING, MSP2_CLI_SETTING_INFO

Vorhanden, aber unvollständig: Vom VTX sind SmartAudio und Tramp angeschlossen; MSP-VTX, Spektrum-VTX und SoftSerial fehlen. In RX_CONFIG sind die Felder für SPI-Empfänger 0.
Die Übersichten für Blackbox, Datenspeicher und SD-Karte in `status.rs` antworten mit Nullen.

## Befehlszeile: 18 von 68 Befehlen fehlen

- **Durchleitung:** `serialpassthrough`, `gpspassthrough`, `escprog`, `msc`
- **Regler und Empfänger:** `dshotprog`, `dshot_telemetry_info`, `bind_rx`
- **Auskunft:** `env`, `peripherals`, `options`, `vtx_info`, `sd_info`, `play_sound`, `gyroregisters`, `lcd`
- **Übriges:** `dxr`, `dxw`, `waypoint`

`status` zeigt noch keine GPS-Daten, SD-Karte, Uhrzeit und keinen Build-Schlüssel; die OSD-Zeile sagt immer `NONE`, solange
die Firmware kein OSD ansteuert. `tasks` lässt die Zeile für `debug_mode = SCHEDULER_DETERMINISM` weg.

## Bei der Einbindung des AT32 beachten

Die Puffer der seriellen Schnittstellen in `bf-hal-at32` stecken noch in `Uart`. Statisch angelegt belegen sie rund 19 kB Flash,
weil `Uart` nicht mit lauter Nullen beginnt. `bf-hal-stm32` und `bf-hal-g4` trennen sie als `Buffers`.

## Firmware für den STM32G473: was noch fehlt

- Kein I2C-Treiber: Ein Barometer oder Kompass an I2C wird nicht gesucht. Die Baros an SPI gehen.
- BETAFPVG473_V3: PINIO1 (Strom des VTX) liegt auf PA13 und bleibt gesperrt; der LSM6DSK320X fehlt. Nur gebaut, nie auf einem Board.
- DShot300 dreht die Motoren der Air65 (`evidence/air65-motoren`); DShot-Telemetrie ist an einem ESC unter Strom noch nicht geprüft.
- BETAFPVG473_V3: Das Original legt `osd_uart` auf UART4, wenn es mit `USE_OSD_HD` gebaut ist. Die Vorgaben stammen aus einem Bau ohne
  diese Option, darum steht dort NONE.
- Mit DShot-Telemetrie vergehen vor dem Senden rund 50 µs für die Auswertung der Antworten, bei einem Takt von 125 µs zu viel. Vor dem
  Anschluss an den Flugregler beschleunigen oder mit dem Original vergleichen.
- Die Motorausgabe hängt wie auf dem F4 noch nicht am Flugregler, nur an `motor_test` (Merkmal `pilot-diag`).

## Flash-Chip der CRAZYBEEF4DX

Der Chip (JEDEC 0x00ef4018, 16 MB) wird nicht erkannt: `FLASH_CS` liegt auf PA14, und `Gpio::check` sperrt die Debug-Pins PA13 und
PA14 immer (T-320). Das Original benutzt den Pin. Lösung: PA14 zulassen, wenn das Board ihn ausdrücklich nennt, und das am Board
mit `flash_info` prüfen. Bis dahin kann dieses Board nicht in den Flash aufzeichnen.
- **Modusliste der App:** ACRO TRAINER, BLACKBOX, CAMERA CONTROL, ALTHOLD, POS HOLD, GPS RESCUE und MSP
  OVERRIDE fehlen, weil die Bausteine nicht portiert oder nicht angeschlossen sind (`modes_match_c_except_unported_features`).
- **DShot-Telemetrie:** Die Drehzahlen erreichen den Drehzahlfilter noch nicht (`Fc::task_filter` rechnet ohne Telemetrie).
- **Last auf dem G4:** Das Original legt den Reglercode ins CCM-RAM, die Rust-Firmware führt ihn aus dem Flash aus.
