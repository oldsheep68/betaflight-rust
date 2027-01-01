# JHEF435, 2026-12-30

- Vor dem Test Flash zweimal gelesen und verglichen, Sicherung `spec/evidence/jhef435/flash1.bin` (nicht im Git).
- USB-Echo mit Rust: 3 x 1 000 000 Byte ohne Fehler, je 13,1 s.
- Wechsel Firmware -> Bootloader ohne Taste: 5 von 5, je 0,9 s; zurück zur Firmware 4 von 4 (nach dem fünften folgte das Original).
- Danach Sicherung zurückgespielt, ganzer Flash verglichen, Einstellungen gleich, Sensoren erkannt.
- LED an PC13: blau. Testmuster „3 x 150 ms high, dann 2 s low“, Takt aus dem Quarz. Beobachtet: dauernd an mit drei kurzen Unterbrüchen, also leuchtet sie bei low (F-085). Danach Sicherung zurückgespielt, ganzer Flash verglichen, Einstellungen gleich.

## Nebenbefund Barometertemperatur
C-Firmware auf beiden Boards im selben Raum: JHEF435 22,3 bis 22,6 °C, JHEF405PRO 14,1 bis 14,2 °C. Der niedrige Wert des JHEF405PRO kommt also nicht vom Port.
