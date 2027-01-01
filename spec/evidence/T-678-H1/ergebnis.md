# DAKEFPVF435, 2026-12-30

- Takt: 288 MHz aus dem Quarz, SysTick 100 ms in 100 ms (Zykluszähler).
- Chipkennung `0xE0042000` = 0x7008334D, Flash 1024 KiB, EOPB0 0xFFFFFA05 (nur gelesen).
- USB: `GUID` 0x2000. Ohne VBUSIG (`GCCFG` 0x00010000) keine Anmeldung, mit VBUSIG (0x00210000) sofort.
- Echo: 3 x 1 000 000 Byte ohne Fehler, je rund 13 s; dazu 200 000 Byte nach den Wechseln.
- Wechsel Firmware -> Bootloader -> Firmware ohne Taste: 5 von 5, je 1,7 s.
- Danach Sicherung zurückgespielt, Vergleich ok, C-Firmware 2026.6.1 antwortet.
- Nicht geprüft: LED an PA15, Blinkprogramm nach der Korrektur.
