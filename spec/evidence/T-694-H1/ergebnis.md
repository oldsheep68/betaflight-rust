# BETAFPVG473 (V1), 2026-12-30

- Takt: 168 MHz aus HSI, HSI48 läuft, SysTick 100 ms in 100 ms (Zykluszähler).
- Chipkennung 0x20036469, Flash 512 KiB, zwei Bänke (nur gelesen).
- USB: 0483:5740, Seriennummer Board A wie mit der C-Firmware.
- Flash-Treiber: Diagnosewerte im Konfigurationsbereich geschrieben und per Bootloader gelesen.
- Erster Echo-Lauf: 1 von 3 Durchgängen fehlerhaft, Ursache F-033. Nach der Korrektur 14 x 400 000 und 3 x 1 000 000 Byte ohne Fehler.
- Wechsel Firmware -> Bootloader -> Firmware ohne Taste: 5 von 5.
- Danach Sicherung zurückgespielt, Vergleich ok, C-Firmware 2026.12.2 antwortet.
- Nicht geprüft: LED an PC15, Variante _V3 mit Quarz, Gyro, Motoren.
