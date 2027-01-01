# Motoren am Flugregler, loses BETAFPVG473 (Board A), 1.1.2027, ohne Akku

`hil/msp_flight.py`: Der PC ist der Sender (`MSP_SET_RAW_RC`), die Motorwerte gehen mit DShot300 an die Pins. Gelesen werden sie
über `MSP_MOTOR`; ein ESC war nicht angeschlossen. 8 von 8 Prüfungen bestanden:

| Ablauf | Motoren 1 bis 4 |
|---|---|
| unscharf | 1000, keine Sperre |
| scharf, Gas unten | 1056 bis 1057 |
| Gas 1300 | 1295 bis 1312 |
| Gas 1300, Rollen rechts | 1056, 1081, 2000, 1980 (links hebt) |
| Schalter aus | 1000, unscharf |
| Funkausfall bei Gas 1300 | 1000 und unscharf nach 1,46 s |
| Funk zurück, Schalter noch an | bleibt aus |
| Schalter aus und wieder an | scharf |

- **Ausgabe:** je Reglertakt genau eine Übertragung je Port, 478060 in 239029 Takten.
- **Last:** 67 % bei 8 kHz Reglertakt, 36 % bei 4 kHz (Einstellung der Air65). Das Original brauchte bei 8 kHz 52 %.
- **Gyro:** vier Messungen über 5 s, 0 verloren, 0 abgebrochen. Eine fünfte kam nicht zustande, weil die Befehlszeile noch offen war.
- **Gefunden und behoben:** `MSP_STATUS` meldete die Flugmodi fest als 0, die App hätte nie «scharf» gezeigt. In der Modusliste
  fehlten FLIP OVER AFTER CRASH und LAUNCH CONTROL.
- Original danach zurückgespielt, Einstellungen unverändert.

Nicht geprüft: Funkempfänger, ESC und Motoren am Regler, Telemetrie vom ESC im Flugregler, Akkuwarnungen im Flug.

## CRAZYBEEF4DX (STM32F411, Board E), ohne Akku

DShot300 über die Timer, derselbe Ablauf: 8 von 8 ohne und 8 von 8 mit Rückkanal (`dshot_bidir`). Funkausfall: aus nach 1,48 und 1,47 s.

| | ohne Rückkanal | mit Rückkanal | Original, mit Rückkanal |
|---|---|---|---|
| Last | 48 % | 66 % | 47 % |
| PID-Task, Mittel | 80 µs | 141 µs | nicht gemessen |

Gyro mit Rückkanal über 5 s: 3229 Hz, 0 verloren. Das Auswerten der Antworten kostet rund 60 µs je Takt und soll schneller
werden. Original 4.5.2 danach zurückgespielt, Einstellungen unverändert.

## Einstellungen der Air65 auf dem losen BETAFPVG473

106 von 113 Zeilen aus `diff all` des 4.5.1 angenommen. Abgelehnt: `debug_mode = GYRO_SCALED`, `d_min_*` und `simplified_dmax_gain`
(heissen jetzt anders; `d_max_* = 0` ergibt dasselbe). Ablauf mit MSP-Empfänger 8 von 8, Last 39 %, Funkausfall: aus nach 1,47 s.
