# T-1720: Gyro und Datenspeicher am BETAFPVG473

31.12.2026, AIO (Board A), ohne Akku, Motoren nicht angesteuert.

- Vollständige Sicherung zweimal gelesen, bitgleich (`flash-vorher.bin`, nicht im Git).
- `dist/g473_sensor_test.hex` aufgespielt, 61 Zeilen in `messung.txt`.
- Gyro ICM42688P an SPI1: 8039 Interrupts und ebenso viele DMA-Übertragungen je Sekunde, 0 Fehler. Schwerkraft 2020 von 2048 Schritten.
- Datenspeicher: Kennung 852018 in jeder Zeile. Beim ersten Lauf `none`, weil die Aufgabe SPI2 nannte; `FLASH_SPI_INSTANCE` ist SPI3 (PB3, PB4, PB5).
- Original zurückgespielt, Vergleich bitgleich. Danach meldete sich die C-Firmware am USB an, nahm aber keine Daten an. Sie braucht nach `:leave` einmal Strom weg; der Vergleich der Einstellungen steht darum noch aus.

Nachtrag 31.12.2026: Nach dem Umstecken läuft das Original wieder, alle 814 Einstellungszeilen und `flash_info` wie vorher.
