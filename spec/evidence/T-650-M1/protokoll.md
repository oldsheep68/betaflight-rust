# T-650-M1: Achsen und Vorzeichen, JHEF405PRO, 2026-12-29

Firmware `dist/f405_diag.hex`, SHA-256 73c146eab176590d5bcac0333048f600cec084c870cc116bc61889aab8dc363e. Bewegt vom Nutzer, vorne = Pfeil auf dem Board. Rohwerte des Sensors (ohne Ausrichtung) in `lagen.csv`: Unixzeit; gyro; acc. 1 g = 2048.

| Bewegung | acc roh | gyro roh |
|---|---|---|
| flach, ruhig | z = +2040, Betrag 2041 | nahe 0 |
| Nase nach unten | x = +2000 | y negativ, rund -90 Grad |
| rechte Seite nach unten | y = -2000 | x negativ, rund -90 Grad |
| im Uhrzeigersinn, von oben | z bleibt +2040 | z negativ |

- Gyro und Beschleunigung passen in beiden Kippbewegungen zueinander (Drehung und Wanderung der Schwerkraft).
- Betaflight erwartet bei Nase unten acc x = -1 g, bei rechter Seite unten acc y = +1 g. Zum Pfeil passt darum `CW180`. Genau das steht in den gesicherten Einstellungen des Nutzers (`T-005/diff_all.txt`). Die Boardvorgabe von C und Rust ist `CW90`; das ist keine Abweichung des Ports.
- Schritt 3, Vergleich mit dem C-Original (`MSP_RAW_IMU`, `lagen-c.csv`, ausgerichtet mit `CW90`: x = roh y, y = -roh x):

| Bewegung | Rust roh | umgerechnet | C |
|---|---|---|---|
| Nase nach unten, acc | x = +2000 | y = -2000 | y = -2040 |
| Nase nach unten, gyro | y negativ | x negativ | x negativ |
| rechte Seite nach unten, acc | y = -2000 | x = -2000 | x = -2010 |
| rechte Seite nach unten, gyro | x negativ | y positiv | y positiv |

- Schritt 4: Board wiederhergestellt, siehe `T-525/protokoll.md`.
