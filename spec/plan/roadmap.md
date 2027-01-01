# Fahrplan

Ein Meilenstein wird erst ausgearbeitet (Aufgaben in `tasks/`), wenn der vorherige abgenommen ist. Erkenntnisse aus dem Piloten bestimmen Grösse und Form der weiteren Aufgaben.

| M | Inhalt | Abnahme | Hardware |
|---|---|---|---|
| M1 | **Pilot**: Werkzeuge, Basis, Konfiguration, MSP, CLI, Scheduler, SITL, F405 mit USB | App flasht, verbindet sich, `get`/`set`/`save` | F405-AIO, nur USB |
| M2 | Fliegen: Gyro, Acc, Filter, PID, Mixer, DShot, Empfänger, Scharfschalten, Failsafe | Vergleich mit C über Aufzeichnung; Motorsignale gemessen; danach Erstflug durch den Nutzer | F405-AIO; Motoren erst nach Signalmessung |
| M3 | Funktionen: OSD, CMS, Telemetrie, Blackbox, GPS, VTX, LED, Baro, Mag | `dump all` und alle MSP-Antworten gleich | F405-AIO |
| M4 | übrige STM32: F411, F446, F7, G4, H5, H7, C5, N6 | je MCU T-3xx-Folge wiederholt | Matrix 1S, F722, Nucleos |
| M5 | AT32F435, RP2350 | wie M4 | AT32-FC, RP2350 fehlt |
| M6 | APM32, GD32, CH32H4, UM32, X32 mit Hersteller-SDK | Build; Hardwaretest nur soweit vorhanden | fehlt |
| M7 | ESP32, S3, C5, P4 mit ESP-IDF | wie M6 | fehlt |

**Ohne Hardware gilt eine MCU als "gebaut, nicht getestet"** und wird im Build-Werkzeug so gekennzeichnet.

## Vom Plan zur Aufgabe
`units.toml` teilt den gesamten C-Code in 1609 Einheiten zu höchstens 400 Zeilen, geschnitten an Funktionsgrenzen, soweit möglich. `coverage.md` zeigt die Summen. Die Zuordnung zu Meilensteinen folgt Pfadregeln und wird beim Ausarbeiten nachgeschärft; Module wie `fc/init.c` verteilen sich auf mehrere Meilensteine.

**Nicht in den Einheiten enthalten**, beim Ausarbeiten des jeweiligen Meilensteins zu behandeln:
- Startcode (`.s`), Linkerskripte und Makefiles: je MCU eine Aufgabe nach dem Muster von T-300
- Fremdbibliotheken unter `lib/main` (z. B. MAVLink, DroneCAN, Sensorbibliotheken): je Bibliothek entscheiden, ob ein Rust-Crate, FFI oder ein Port

Eine Einheit wird so zur Aufgabe:
1. Schnittstelle festlegen: Welche Funktionen rufen andere auf? Welcher Zustand gehört dazu? Das macht ein starkes Modell oder ein Mensch.
2. `context` mit der Einheit, ihrem Header und höchstens zwei weiteren Ausschnitten füllen, mit `tools/context.py` das Budget prüfen.
3. Test wählen: vorhandener C-Unittest (`c_test`) übertragen, dazu Vergleich gegen `bf-oracle`. Bei Hardware der passende HIL-Test.
4. Funde in `c-findings.md` für diese Dateien in die Aufgabe übernehmen.

M2, erste Gruppe (T-500 bis T-650): Standardwerte aus Tabellen (T-500 bis T-525, Entscheid D-13), Sensorverarbeitung (T-530 bis T-578), Sensortreiber (T-580 bis T-605), SPI, DMA und EXTI (T-610 bis T-630), Einbau und Messung am Board (T-635 bis T-650).

M2, zweite Gruppe (T-700 bis T-990), vollständig am PC geprüft: Ersteinrichtung (T-700 bis T-712), CLI mit vollständigem `diff all` (T-715 bis T-762), Lage, Raten, PID, Mischer (T-770 bis T-840), Empfänger (T-850 bis T-898), Schalter, Failsafe, Scharfschalten (T-900 bis T-930), DShot-Logik und Akku (T-940 bis T-965), Regelkreis und Vergleichsflüge (T-970 bis T-990).

M2, dritte Gruppe (noch nicht geschrieben): UART, ADC und DShot-Ausgabe auf dem F405, Watchdog und Abschaltung bei Panic, Einbau in die Firmware, Signalmessung **ohne angeschlossene Motoren**, REQ-PID-002, REQ-MOT-001, REQ-MOT-004. Motoren nur nach ausdrücklicher Freigabe.

Verschoben nach M3: Jeti EX Bus, MAVLink, CRSF-Baudaushandlung, Telemetrie, GPS Rescue, Höhen- und Positionshaltung, Verstellung im Flug, Servoregeln.

## Abbildformate
| MCU | Format | Besonderheit |
|---|---|---|
| die meisten | Intel-Hex | Konfigurationsbereich fehlt im Hex |
| H730, H750 | EXST-Abbild | MD5 über das aufgefüllte Abbild in den letzten 16 Byte und im Abschnitt `.exst_hash`, siehe `Makefile:555-600` |
| RP2350 | UF2 | `picotool` |
| ESP32 | bin | `esptool`-Format |

## Referenzmessungen
Wo ein unabhängiger Zeitmaßstab nötig ist (Gyro-Rate, DShot-Bitzeit), dient der FX2-Logikanalysator oder ein Timer eines vorhandenen Nucleo im Input-Capture-Betrieb als zweites Gerät. Nie misst sich der Prüfling selbst.
