# T-1405-H1 am JHEF405PRO, 2026-12-30

- Chip-Kennung 000000000000000000000000, kein Akku. Vorher ausgelesener Flash identisch mit `T-005/flash1.bin`.
- Firmware `f405_diag.hex`, SHA-256 beginnt mit c421ea76, Stand 2c331f8. Bootloader über USB, ohne Taste.
- 60 s: 20,4 Messwerte je s, 0 Busfehler, 0 verlorene Gyro-Messungen, Druck 95735 bis 95738 Pa, Streuung 0,60 Pa. BESTANDEN.
- Danach Originalfirmware zurückgespielt, ganzer Flash verglichen, Sensoren wieder erkannt.

**Offen:** Das Barometer meldet 14,3 bis 14,6 °C, der Gyro daneben 39 bis 40 °C. Der Treiber rechnet am PC bitgleich mit C und
sendet dieselben Busvorgänge, C müsste also denselben Wert zeigen. Am Board nicht verglichen: 4.5.1 gibt die Temperatur nur
nach gespeicherter Änderung von `debug_mode` aus.
