# Betaflight in Rust

## Zweck
Die Flugsteuerungs-Firmware Betaflight 2026.12.2 wird vollständig nach Rust portiert. Für Anwender und Werkzeuge ist kein Unterschied sichtbar: gleiche Speicheraufteilung, gleicher Updateweg, gleiche MSP-Schnittstelle, gleiche CLI, gleiche Blackbox-Dateien. Die Betaflight App wird unverändert benutzt.

## Umfang
- Enthalten: die 35 veröffentlichten MCUs, dazu STM32C591 und vier ESP32-Varianten (40 insgesamt, siehe `plan/mcus.toml`), 641 Board-Definitionen, SITL.
- Diese Fassung arbeitet den **Piloten** voll aus: STM32F405 bis zur verbundenen App. Der Rest ist lückenlos eingeplant (`plan/units.toml`) und wird nach der Pilotauswertung im selben Format ausgearbeitet.
- Ausgeschlossen: Änderungen an der Betaflight App, ein eigener Build-Server, neue Funktionen.

## Kompatibilität nach aussen
| Schnittstelle | Vorgabe | Quelle |
|---|---|---|
| Flash-Aufteilung | identisch je MCU | `plan/mcus.toml` |
| EEPROM-Abbild | Bytes identisch, Version 178 | `contracts/pg/` |
| MSP | API 1.49, V1, V1 Jumbo, V2 über V1, V2 nativ | `contracts/msp/` |
| CLI | Namen, Reihenfolge, Texte, Grenzen identisch | `contracts/cli/` |
| USB (F4) | 0483:5740, CDC; mit HID 0483:3256 | `usbd_desc.c` |
| Update | ROM-Bootloader (DFU), `.hex`, `.uf2`, EXST-Abbild | `plan/roadmap.md` |
| Kennung | `BTFL`, `Betaflight` | `version.h` |

## Betriebszustände
| Zustand | Eintritt | Verhalten | Austritt |
|---|---|---|---|
| Start | Reset | Bootloader-Wunsch prüfen, Takt, Konfiguration laden | Initialisierung fertig |
| Unscharf | nach Start | Motoren aus, MSP und CLI verfügbar | Scharfschalten |
| Scharf | alle Sperrgründe weg | Regelung aktiv, CLI gesperrt | Unscharf, Failsafe |
| CLI | `#` über MSP-Port | Scharfschalten gesperrt | `exit`, `save` |
| Bootloader | `bl` oder MSP 68 | ROM-DFU | Reset |

**Sicherer Zustand:** Motorsignale auf Disarm-Wert oder Pin hochohmig, Scharfschalten gesperrt. In der Pilotphase werden Motorpins gar nicht konfiguriert und bleiben im Reset-Zustand.

## Fehlerreaktionen
| Fehler | Erkennung | Reaktion | Frist |
|---|---|---|---|
| EEPROM ungültig | CRC, Version | Standardwerte laden, Grund in `status` melden | beim Start |
| Fehlerhafte MSP-Nachricht | Prüfsumme, Länge | verwerfen, keine Antwort | sofort |
| Panic | Panic-Handler | Motoren aus, Reset | 10 ms |
| USB abgesteckt | Verbindungsstatus | Sendepuffer verwerfen, nicht blockieren | 50 ms (`USB_TIMEOUT`) |

## Annahmen
| ID | Annahme | Begründung | Folge, falls falsch |
|---|---|---|---|
| A-01 | Pilotboard hat einen STM32F405 mit 8-MHz-Quarz | bestätigt am 2026-12-29: `status` zeigt 168 MHz aus HSE, `config.h` des JHEF405PRO nennt 8 MHz | Takttabelle und Grenzwert in T-310 ändern |
| A-02 | Kontext 32k Token, davon höchstens 20k Eingabe je Aufgabe | Vorgabe des Nutzers | Aufgaben zusammenlegen oder teilen |
| A-03 | Das lokale Modell kann Dateien schreiben und Befehle ausführen (Agent-Umgebung) | übliche Nutzung über LM Studio mit Agent | Ausgabe wird von Hand übernommen |
| A-04 | "Footprint" heisst Speicheraufteilung und Einpassung in dieselben Bereiche, nicht gleiche Bytezahl | anderer Compiler | Grössenvorgaben je Aufgabe nötig |
| A-05 | Der Port steht unter GPL-3.0 | abgeleitetes Werk von Betaflight | - |
| A-06 | Funktionen werden pro lokalem Build gewählt; bei Platzmangel weniger gleichzeitig | Entscheid des Nutzers | - |
| A-07 | F411 und F722 sind im C-Vollausbau zu 94 bis 95 % belegt (Bereich FLASH1, 480 KiB) | Auswertung der offiziellen Hex-Dateien | - |
| A-08 | Die Black Pill hat einen STM32F411CEU6 mit 25-MHz-Quarz | verbreitetste Ausführung; **bestätigt** vom Nutzer am 2026-12-28 (F411, 25 MHz) | Hex mit Feature `hse8` benutzen, sonst keine Änderung |
| A-09 | Die Black Pill darf vollständig gelöscht werden | bestätigt vom Nutzer am 2026-12-28; Originalinhalt (nur WeAct-Bootloader) in `spec/evidence/T-450/original.bin` | vorher sichern |

## Offene Fragen
| ID | Frage | Wer klärt | Blockiert |
|---|---|---|---|
| Q-02 | MCU der BETAFPV Matrix 1S und des F722-Boards | Nutzer mit Configurator | Reihenfolge nach dem Piloten |
| Q-03 | Chipkennung (PID) des AT32F435G; steht nicht im Original | **gelesen** am DAKEFPVF435 am 2026-12-30: `0xE0042000` = 0x7008334D, Flash 1024 KiB, EOPB0 0xFFFFFA05 | Prüfung auf falschen Chip (wie REQ-SAFE-003) |
| Q-04 | Chipkennung (`DBGMCU_IDCODE`) des STM32G473; steht nicht im Original | **gelesen** am BETAFPVG473 am 2026-12-30: `0xE0042000` = 0x20036469, Flash 512 KiB, `FLASH_OPTR` 0xFFEFF8AA (zwei Bänke) | Prüfung auf falschen Chip (wie REQ-SAFE-003) |

## Fremde Hardware am selben PC
Am PC steckt per ST-Link ein STM32G431-ESC-Board aus einem anderen Vorhaben. Es wird nicht benutzt, nicht geflasht und nicht zurückgesetzt. Darum in diesem Projekt: kein `st-flash`, `st-info`, `openocd`, `probe-rs`; Flashen nur über `hil/dfu_flash.py`; serielle Schnittstellen nur nach USB-Kennung auswählen, nie `/dev/ttyACM0` annehmen.
