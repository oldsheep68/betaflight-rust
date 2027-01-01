# Rust auf dem BETAFPVF405 (STM32F405), 1.1.2027

Ohne Akku, Motoren nicht angesteuert. Original (Betaflight 4.5.2) vorher zweimal gleich gelesen.

## Neu für dieses Board
- Analogwandler 2 belegt DMA2 Strom 3; der Gyro sendet deshalb auf Strom 5, wie in C.
- Barometer an SPI3 (`SpiRegisters`), Flash an SPI2.
- `gen-board` wertet `DEFAULT_BARO_DEVICE` aus. Weitere Lücken: `spec/findings-generator.md`.

## Messwerte (Läufe je Sekunde, 10 s, PID-Teiler 1)
GYRO, FILTER, PID 8074; ACC 968; ATTITUDE 100; RX 60; SERIAL 100; Last 42 %.

- ICM42688P: DMA 20 µs, keine abgebrochenen Messungen. Versorgung 3,271 V (Original 3,27 V).
- DPS310 an SPI: 95549 Pa, keine Busfehler. Nach Vorgabe ist das Barometer aus, `set baro_hardware = AUTO` schaltet es ein.
- Flash W25Q128: schreiben, lesen und löschen richtig, auslesen 97,6 kB/s, löschen 35,6 s.
- Stapel: 14408 Bytes nie benutzt (JHEF405PRO mit der alten Startfolge: 8676).

## Offen
- SERIAL braucht im längsten Fall 5,9 ms (Auslesen des Flash-Speichers).
- OSD-Baustein an SPI3, Inverter für UART3 und UART6 sowie die Motorausgabe wurden nicht geprüft.

## Nachtrag Summer (PB4), 1.1.2027
- Diagnose `fc_stats` zählt Wechsel und liest den Pegel am Pin zurück: 40 Wechsel, 0 Fehler. Gehört wurde der Ton nicht.
- Ohne Empfänger piept er wie im Original, mit Abfragen der App (MSP) bleibt er still: +20 in 18 s gegen +0 in 12 s.
- Zwei Tasks mehr (BEEPER 100/s, längstens 29 µs): GYRO, FILTER, PID weiter 8072/s, Last 43 %, Stapel 14216 Bytes frei.
