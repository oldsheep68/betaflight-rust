# T-1712: Motorausgabe in der F411-Firmware

31.12.2026, Black Pill mit `dist/f411_diag.hex`, Logic Analyzer an PA8, PA9, PA10, PB0, kein Regler angeschlossen.
Motoren 1 bis 4 mit `resource`, `timer`, `dma` eingestellt.

| Fall | Ergebnis |
|---|---|
| vor dem ersten Auftrag, nach `motor_test 5 100` und `motor_test 1 201` | kein Pegelwechsel auf allen vier Leitungen |
| Burst, DSHOT600, Motor 1 bis 4 mit 48, 100, 150, 200 | nur der gewählte Motor hat den Wert, die übrigen 0, alle Prüfsummen richtig |
| 2,3 s nach dem letzten Auftrag, nach `motor_test stop` | alle 0 |
| Kanal-Betrieb mit gemeinsamem DMA-Strom (PA8, PA9, PA10 mit Option 0) | Einrichtung abgelehnt, kein Pegelwechsel |
| Rückmeldung (Bitbang), DSHOT300 und DSHOT600, umgekehrtes Signal | Zeiten, Prüfsummen und Gleichzeitigkeit bestanden |

Offen: Bei abgelehnter Einrichtung druckt `motor_test` trotzdem `start = OK`. Rückmeldungen eines echten Reglers sind nicht geprüft.
Messung: `python3 bp_motor.py <Ordner> ON|OFF`, `python3 bp_bidir.py <Ordner> 300|600` aus diesem Ordner.
