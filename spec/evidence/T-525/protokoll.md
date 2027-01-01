# T-525: Konfiguration bleibt beim Wechsel zu C erhalten, JHEF405PRO, 2026-12-29

Board direkt am PC, ohne Akku. Schritt 1 hat der Nutzer mit der Betaflight App ausgeführt, die übrigen das Modell mit `hil/dfu_flash.py` (schreibt nur belegte Sektoren, nie FLASH_CONFIG; entspricht Flashen ohne vollständiges Löschen).

- Rust: `betaflight_2026.12.2_STM32F405.hex`, SHA-256 eb7d58adc1a6945de830dcd1cd870607766d80cde2022ab51831f2046ba747c4
- C: `c_JHEF405PRO.hex`, SHA-256 1e05f7bb81b77107f536bc8fd73e1beb843746edea7c8b8c222ca436d2f4225d

| | Schritt | Ergebnis | Datei |
|---|---|---|---|
| 1, 2 | Rust, vollständiges Löschen | `get gyro_lpf1` zeigt Werte, `diff all` ohne `set`-Zeile | `1-rust-geloescht.txt` |
| 3 | `set failsafe_delay = 25`, `save`, Neustart | 25 | `2-rust-save.txt`, `3-rust-nach-neustart.txt` |
| 4 | C-Original ohne Löschen | 25, `last reset: NONE`, einzige `set`-Zeile | `4-c-nach-wechsel.txt` |
| 5 | Rust ohne Löschen | 25 | `5-rust-nach-c.txt` |
| 6 | Sicherung 4.5.1 zurück | ganzer Flash bytegleich, Einstellungen gleich `T-005/diff_all.txt` | `restore.log` |

C schrieb den Konfigurationsbereich beim ersten Start neu (`config-rust.bin`, `config-nach-c.bin`): 91 statt 98 Gruppen, weil dieser C-Build sieben Gruppen nicht enthält; dazu die einmalige Einrichtung bei `configurationState` = 0 (`config.c:474`: Telemetrie, OSD, LED-Streifen ein), der erkannte Gyro und RSSI-ADC aus. Diese Einrichtung fehlt in Rust noch.

Abweichungen vom Ablauf:
- Der erste Versuch von Schritt 3 setzte nichts, weil das Prüfskript `#` vor den Befehl hängte. Wiederholt.
- Das erste Flashen in Schritt 5 brach mit `LIBUSB_ERROR_BUSY` vor dem Schreiben ab. Wiederholt.
