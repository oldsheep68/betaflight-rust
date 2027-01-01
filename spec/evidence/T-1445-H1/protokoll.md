# T-1445-H1 am JHEF405PRO, 2026-12-30

- Chip-Kennung 000000000000000000000000, kein Akku gemeldet. Einstellungen vorher gleich wie bei T-1435-H1, der Flash wurde dort gelesen und verglichen.
- **Erste Firmware: nicht bestanden.** Alle Bytes richtig, aber einzelne Zeitstempel 16 s zu alt: Das Byte traf ein,
  nachdem die Hauptschleife die Uhr gelesen hatte. Am PC nachgestellt (`byte_newer_than_the_clock_reading`) und behoben.
- **Korrigierte Firmware (ac2f3747): 20 von 20 bestanden** an UART 1, 2, 3, 4 und 6, zusammen 468800 Bytes.
  0 falsch, 0 fehlend, 0 verloren, Dauer auf unter 1 Promille genau, 0 verlorene Gyro-Messungen.
- Nebenbei: `set failsafe_delay = 17`, `save`, Neustart ergibt 17 (`speichern.txt`). Das Speichern war seit T-710 wirkungslos.
- Danach Original zurückgespielt, ganzer Flash verglichen, Einstellungen gleich.

Nicht geprüft: RX-Pins und Lötstellen, Eindraht mit Gegenstelle, `check_tx`, Inverter.
