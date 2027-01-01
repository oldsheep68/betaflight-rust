# AT32F435 am JHEF435: serielle Schnittstelle und Analogwandler, 1.1.2027

Ohne Kabel und ohne Akku, `hil/io_check.py`. Vorher gesichert (gleich wie `spec/evidence/jhef435/flash1.bin`).

| Prüfung | Ergebnis |
|---|---|
| UART3 senden 8N1, 8E1, 8E2 (Pin vom Programm abgetastet) | 32 von 32 Bytes, Parität und Stoppbits richtig, Rahmen 10, 11, 12 Bit |
| UART3 empfangen, Eindraht an PB11 (Signal über Pull-Widerstände) | 32 von 32, nichts verloren, alle drei Formate |
| UART3 empfangen am RX-Pin, 8N1 und 8E2 | 32 von 32 |
| Paritätseinstellung des Originals (Gegenprobe) | Senden mit 8E1 und 8E2 falsch, vom Messprogramm erkannt; Empfang richtig (F-134) |
| Referenz, Versorgung | Rohwert 1495, 3286 mV (Original: 3,28 V) |
| Chiptemperatur | Rohwert 1761, nach der Formel in C rund 60 °C (Original: 63 °C) |
| Eingänge PA0, PA1 ohne Akku | 5 und 0, keine verlorenen Werte |

## Korrekturen an T-1794
- Die Aufgabe verlangte den Empfang des eigenen Echos. Der AT32F435 empfängt im Eindrahtbetrieb nicht, was er selbst
  sendet (vier Pinvarianten, 256 Bytes gesendet, 0 empfangen), der STM32F405 schon. Folge fürs Original: F-137.
- Das alte Messprogramm vertauschte Temperatur und Referenz in der Ausgabe; der Treiber war richtig.
- Die Grenze für die Temperatur war geschätzt (1100 bis 1700), jetzt 1400 bis 1900.

## Offen
- Gemessen wurde bei 9600 Baud; höhere Raten und Dauerlast nur auf dem F405 geprüft.
- Analogeingänge mit bekannter Spannung.
