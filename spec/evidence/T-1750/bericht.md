# Flugregler auf dem JHEF405PRO, 31.12.2026

Rust-Firmware `STM32F405` mit `pilot-diag`, kein Akku, Motoren gesperrt, Board unbewegt. Vorher volle Sicherung (bitgleich mit T-005), danach zurückgespielt und verglichen, 833 Einstellungszeilen unverändert.

| Grösse | Rust | Original 4.5.1 auf demselben Board |
|---|---|---|
| Gyro | 8059 je s, 0 abgebrochen | 8058 je s |
| Regler | 8052 je s (Teiler 1) | 4029 je s (Teiler 2, Einstellung des Boards) |
| Beschleunigung | 838 je s | 978 je s |
| Lage | 96 je s | 99 je s |
| Last | 42 % | 43 % |
| Betrag der Beschleunigung | 2046 | 2047 |
| Lage roll / pitch | -69,2 / 19,1 | 44,3 / 61,9 |

- Die Lage unterscheidet sich, weil das Board auf CW180 eingestellt ist und Rust mit dem Standard CW90 lief. Beide Werte stimmen mit der Rechnung aus der jeweiligen Beschleunigung überein.
- Die Last ist nicht direkt vergleichbar: Rust regelt doppelt so oft, dafür fehlen OSD, Telemetrie, Blackbox und die Drehzahlrückmeldung.
- Im Betrieb geht keine Messung verloren. Je Abfrage der Statistik fehlen 33, unabhängig von der Dauer (3 s und 20 s): Die Ausgabe der Befehlszeile hält die Schleife bis zu 5 ms auf.
- Gefunden und behoben: `MSP_STATUS` meldete keine Sensoren.

## Zweiter Lauf mit Teiler 2 wie im Original

| Grösse | Rust | Original 4.5.1 |
|---|---|---|
| Gyro / Filter / Regler | 8057 / 4028 / 4028 je s | 8058 / 4029 / 4029 je s |
| Beschleunigung / Lage | 945 / 99 je s | 978 / 99 je s |
| Last | 26 % | 43 % (mit OSD, Telemetrie, Drehzahlrückmeldung) |
| Beschleunigung, um 90° gedreht | -1461 / 596 / 1301 | -1462 / 594 / 1300 |
| Sensoren in `MSP_STATUS` | 35 | 35 |

`gyro_1_sensor_align` gibt es in der Befehlszeile von 2026.12.2 nicht mehr, darum lief Rust mit CW90 und die Werte sind umgerechnet. Die Beschleunigung kommt auch im Original nicht auf 1000 je s, weil Gyro und Regler Vorrang haben. Danach Original zurückgespielt, 833 Einstellungszeilen gleich.

Offen: Stapelbedarf messen.
