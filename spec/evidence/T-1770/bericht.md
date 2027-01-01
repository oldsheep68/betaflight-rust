# Analogwandler am BETAFPVG473 (Board A), 31.12.2026

`firmware/g474/examples/sensor_test.rs`, kein Akku. Volle Sicherung vorher (bitgleich mit der ersten), danach zurückgespielt, verglichen, alle Einstellungszeilen unverändert.

| Grösse | Rust | Original 2026.12.2 |
|---|---|---|
| Versorgung | 3306 bis 3328 mV | 3,31 bis 3,32 V |
| Chiptemperatur | 31 bis 34 °C | 29 °C vor, 42 °C nach dem Lauf |
| verlorene Werte | 0 | |
| Gyro daneben | 8046 bis 8048 je s, 0 Fehler | 8052 je s |
| Akkueingang ohne Akku | Rohwert 11, fallend auf 6 | 0,60 V, entspricht Rohwert 68, gleichbleibend |

Offen: Der offene Akkueingang liest sich verschieden. Mögliche Gründe sind Rückspeisung über Bauteile, die nur die C-Firmware einschaltet, oder ein Unterschied in der Abtastung. Ohne bekannte Spannung am Eingang nicht zu entscheiden. Vor dem Einsatz der Akkuüberwachung mit bekannter Spannung messen.
