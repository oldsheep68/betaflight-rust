# T-1420-H1 am JHEF405PRO, 2026-12-30

- Chip-Kennung 000000000000000000000000, kein Akku gemeldet. Vorher gelesener Flash identisch mit `T-005/flash1.bin`.
- C-Firmware vorher: W25Q64 (EF4017), 8 MiB, Dateisystem leer (usedSize 0).
- **Erste Firmware: 1 von 3 Durchläufen bestanden.** Ursache war der Selbsttest: Sprang der Millisekundenzähler im selben Schritt um,
  ergab sich eine negative Dauer und damit eine falsche Zeitüberschreitung. Mit `the_millisecond_may_change_at_any_moment` am PC nachgestellt und behoben.
- **Korrigierte Firmware (f31662b1): 12 von 12 bestanden.** Je 65536 Bytes ohne Fehler, 0 Busfehler, 0 verlorene Gyro-Messungen.
  Schreiben samt Leerprüfung 177 bis 178 ms, Löschen 237 bis 265 ms. OSD-Baustein erkannt (OSDM 27).
- Danach Original zurückgespielt, ganzer Flash verglichen, Einstellungen gleich, Speicher weiterhin leer (usedSize 0).

Nicht geprüft: Bild des OSD, DMA an SPI3, andere Speicherbausteine.
