# G473-Firmware am losen BETAFPVG473 (Board A), 1.1.2027, ohne Akku und Motoren

Volle Sicherung vorher (zweimal gelesen, gleich), danach zurückgespielt und verglichen; Einstellungen des Originals unverändert.

| Grösse | Rust `s` | Rust `2` | Original |
|---|---|---|---|
| Last | 62 % | 48 bis 49 % | 52 % |
| GYRO / FILTER / PID, Mittel | 11 / 26 / 39 µs | 8 / 18 / 31 µs | 3 / 15 / 45 µs |
| Beschleunigungssensor | 560 bis 760 je s | 951 je s | 981 je s |
| Gyro | 8026 bis 8063 je s, 0 verloren | 8032 bis 8064 je s, 0 verloren | 8032 bis 8045 je s |

Im Original laufen dabei schon Motorausgabe, Telemetrie, OSD und VTX mit, in Rust noch nicht.

- **Motorsignale** (`hil/motor_loopback.py`, 8 Aufnahmen je Betriebsart): DShot150, 300 und 600 mit und ohne Telemetrie, 180 von 180
  Prüfungen bestanden. Der Chip liest seine Pins selbst mit; was am ESC ankommt, ist damit nicht gezeigt. Mit Telemetrie liegt
  die Leitung in Ruhe auf low, obwohl der Pull-up gesetzt ist (Pin Eingang, PUPDR = 1): vermutlich der ESC ohne Strom.
- **Schnittstellen 1 bis 4:** ohne FIFO gingen 3 bis 7 von 4688 Bytes verloren, mit FIFO in 12 Durchgängen keines (bis 1,87 MBaud).
- **Akkueingang:** ohne Akku Rohwert 0; sobald DShot läuft, steigt er auf 51 (Original: 68, dort läuft DShot immer). Damit ist die
  Abweichung aus T-1770 erklärt. Die Skala ist mit Akku noch zu prüfen.
- **Blackbox-Ziel** sprang beim Speichern auf NONE, auf allen Chips. Behoben (`setup.rs`).
- **Offen:** Eine von drei Gyro-Messungen über 5 s (direkt nach dem Schnittstellentest) war nicht bestanden, die Einzelheiten sind
  nicht aufgehoben. Die Messungen über 10 und 20 s waren bestanden. Beim nächsten Mal wiederholen.
