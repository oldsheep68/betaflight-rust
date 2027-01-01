# Datenspeicher der Aufzeichnung am JHEF405PRO, 31.12.2026

Firmware: Commit 8e72ae4, STM32F405 mit `pilot-diag`. Chip W25Q64 (JEDEC EF4017, 8 MiB), vorher leer (C: usedSize 0).

## Vorfall
Der erste Versuch (Commit davor) blieb kurz nach dem USB-Start stehen, nur der BOOT-Taster half. Ursache laut
Stapelrahmen im Abbild: `run` 41,7 kB und `run_fc` 31,6 kB lagen gleichzeitig auf dem Stapel, das CCM hat 64 kB.
App, Port und Regler liegen jetzt statisch (`place.rs`), der Aufbau läuft in eigenen Funktionen.

## Messwerte nach der Korrektur
| Prüfung | Ergebnis |
|---|---|
| Stapel nie benutzt (`stack_free`) | 8676 Bytes von 65536; Spitze beim Start |
| `flash_info` | Grösse, Sektoren und Kennung wie C |
| Schreiben 10 Bytes ab 0, 6 Bytes ab 254 (über die Seitengrenze) | über Befehlszeile und MSP gleich zurückgelesen |
| Belegung danach | 260 |
| Auslesen über MSP, 256 kB | 75,0 kB/s |
| Löschen | 20,2 s, 78 MSP-Abfragen währenddessen beantwortet |
| nach dem Löschen | Belegung 0, geprüfte Bytes 0xFF |
| Last | 42 %, längster SERIAL-Task 5763 µs |

Danach Original 4.5.1 zurückgespielt: ganzer Speicher verglichen, 0 Unterschiede in 1419 Zeilen `dump all`, Chip leer.

## Offen
- Startspitze des Stapels von rund 57 kB verkleinern (`build_fc`, `Place::put`).
- SERIAL blockiert den Regler bis 5,8 ms; mit dem Original vergleichen.
- Motorwerte (T-1812) am Board nicht geprüft.
