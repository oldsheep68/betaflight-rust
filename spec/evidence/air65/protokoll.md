# OSD-Testbild auf einer BETAFPV Air65, 2026-12-30

- Board BETAFPVG473 (erste Ausführung), Chip-Kennung 000000000000000000000000, USB-Seriennummer nicht veröffentlicht, Betaflight 4.5.1.
- Nur USB, kein Akku; Kamera und Videosender laufen mit USB-Strom. Sendekanal Raceband 4, 5769 MHz, Stufe 2 (100 mW).
- Sicherung `flash.bin` zweimal gelesen, beide gleich (sha256 75d051ac…).
- Testprogramm `firmware/g474/examples/osd_test.rs`: Rust-Treiber `max7456` über SPI2 ohne DMA.
- Gemessen: MAX7456 erkannt, 13 Zeilen NTSC, 0 Übertragungsfehler in 269 s (`osd_test.txt`).
- **Bestätigt vom Nutzer durch die Videobrille:** beide Seiten wechseln sich ab, Text und alle Zeichen gut lesbar, über das ganze Bild verteilt.
- Original zurückgespielt, ganzer Flash (mit Einstellungen) byteweise gleich.
- Danach nahm Betaflight 4.5.1 am USB keine Daten an und zeigte ein vergrössertes, verschobenes OSD, auch nach kurzem Aus- und Einstecken.
  Nach längerer Pause startet es wieder und antwortet: Einstellungen gleich (`nachher.txt`), Gyro, OSD, Flash erkannt, Kanal Raceband 4.
- **Offen:** Der OSD-Text erscheint laut Nutzer auch danach zu gross, wie es vor dem Test aussah, wurde nicht festgehalten. Ursache unbekannt.
  Das Testprogramm ruft `write_nvm` nicht auf (Suche in `firmware/`), der Schriftspeicher des MAX7456 wurde also nicht absichtlich beschrieben.
  Der Ventilator scheidet aus (eigener Akku). Der Nutzer will das später ansehen.

`flash.bin`, `vorher.txt` und `nachher.txt` liegen nur lokal, sie enthalten die Einstellungen der Drohne.

Nicht geprüft: PAL, Schrift laden, Betrieb mit DMA, OSD-Aufgabe der Firmware.
