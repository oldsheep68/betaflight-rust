# T-1445-H2 am JHEF405PRO, 2026-12-30: UART mit Lötbrücke TX–RX

- Chip-Kennung 000000000000000000000000, kein Akku. Firmware `dist/f405_diag.hex` (a361fc4b…) mit `uart_test wire`.
- **UART4 (TX4–RX4) und UART2 (TX2–RX2): 10 von 10 bestanden.** Je Lauf 4688 Bytes in sechs Einstellungen von 9600 bis 1870000 Baud,
  dazu das SBUS-Format. 0 fehlend, 0 falsch, 0 verloren, Dauer auf unter 1 Promille genau.
- Gegenprobe: UART1, 3 und 6 ohne Brücke empfangen nichts. Ohne Kabel (Eindraht) laufen alle fünf fehlerfrei.
- Erster Anlauf nicht bestanden: Die Brücke berührte das Quarzgehäuse und damit Masse. RX4 blieb auf low, UART4 las auch
  ohne Kabel nur Falsches (`bruecke1.txt`, `ohne_kabel.txt`). Nach der Korrektur arbeitet TX4 wieder fehlerfrei.
- Danach Original zurückgespielt, ganzer Flash verglichen, Einstellungen gleich (`vorher.txt`, `nachher.txt`).

Nicht geprüft: RX1, RX3, RX6 mit Brücke, echte Gegenstelle, Inverter.
