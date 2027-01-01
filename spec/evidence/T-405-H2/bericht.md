# Rust auf dem JHEF411 (STM32F411), 1.1.2027

Ohne Akku, Motoren nicht angesteuert. Original (Betaflight 2026.6.1) vorher zweimal gleich gelesen.

## Zwei Fehler, erst am Board gefunden
1. **Absturz nach dem Start.** Der F411-Firmware fehlten 13 Interrupt-Funktionen (Gyro, Barometer, serielle Schnittstellen), weil die
   Black Pill diese Teile nicht hat. Der Absturzschutz führte nach drei Versuchen selbst in den Bootloader. Jetzt stehen
   alle an einer Stelle (`vectors.rs`), `hil/check_vectors.py` prüft die fertige Datei.
2. **ACC, ATTITUDE und RX verhungerten.** Die Hauptschleife füllte nach jedem Durchlauf des Schedulers Diagnosewerte und
   bediente Barometer, Analogwandler und LED. Jetzt höchstens einmal je Millisekunde, die Diagnose alle 16 ms.

## Messwerte (Läufe je Sekunde, 10 s, Gyro 8 kHz, PID-Teiler 2, Takt 96 MHz)
| Task | vorher | nachher |
|---|---|---|
| GYRO | 7906 | 7893 |
| FILTER, PID | 3953 | 3947 |
| ACC | 54 | 985 |
| ATTITUDE | 5 | 99 |
| RX | 4 | 60 |
| SERIAL | 23 | 99 |
| Last | 39 % | 41 % |

- Stapel: 24592 Bytes nie benutzt.
- ICM42688P und DPS310 erkannt, keine Busfehler, Betrag der Beschleunigung 2069 (1 g = 2048).
- Flash W25Q64 an SPI2: schreiben, lesen und löschen richtig, auslesen 26,9 kB/s, löschen 18,3 s.

## Offen
- SERIAL braucht im längsten Fall 9,3 ms (Auslesen von 4 kB ohne DMA, Speichertakt).
- Der F411 läuft mit 96 statt 108 MHz: `cpu_overclock` wird noch nicht ausgewertet.
- Dieselbe Änderung der Hauptschleife am F405 nachmessen.
- DPS310 an I2C meldet 2,2 °C bei 30 °C am Gyro; am JHEF405PRO waren es 14 statt 40 °C, am BETAFPVF405 (SPI) stimmt der Wert.
  Rechnung wie in C. Ursache offen: Chip oder I2C. Nächster Schritt: Koeffizienten c0/c1, Register 0x28 und 0x32 und die
  Rohwerte am Board auslesen. Die Temperatur wirkt nur auf `baroTempDriftCmPer10C` (ab Werk 0) und über die Koeffizienten
  auf den Druck. Die Linux-Korrektur für alte DPS310 betrifft zu hohe Werte und wurde nicht übernommen.
