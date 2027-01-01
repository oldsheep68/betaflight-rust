+++
id = "T-450"
title = "Black Pill: Board bestimmen und mit C-Original prüfen"
status = "done"
layer = "spike"
depends = ["T-405", "T-410", "T-445"]
requirements = []
targets = ["bp-f411"]
paths = ["spec/evidence/T-450", "spec/targets/bp-f411.toml", "spec/system.md"]

[[test]]
id = "T-450-M1"
level = "manual"
setup = 'bench-bp'
procedure = 'Schritte 1 bis 6 unter Vorgaben'
measure = 'Aufdruck, DFU-Speicherplan, Blinken, Kennung des C-Originals'
expect = 'Chip F411, Quarz bekannt, C-Original besteht ident, LED blinkt mit 1 Hz'
+++

# Black Pill: Board bestimmen und mit C-Original prüfen

## Ziel
Board, Kabel, Quarz und Prüfskript sind erwiesenermassen in Ordnung, bevor die Rust-Firmware dran ist. Danach auftretende Fehler liegen an der Rust-Firmware.

## Kontext
Der ROM-Bootloader braucht keinen ST-Link. Das ESC-Board am ST-Link bleibt unberührt; am sichersten ist es während dieser Tests abgesteckt.

## Schnittstelle
Ergebnis: `spec/evidence/T-450/` mit Foto oder Abschrift des Aufdrucks, `original.bin`, `ident-c.json`.

## Vorgaben
1. Das Board mit `F411CEU6` und 25-MHz-Quarz nehmen (A-08 ist bestätigt), Aufdruck notieren. Die Black Pill mit F401 bleibt abgesteckt: Im DFU-Modus sieht sie gleich aus, das Flashwerkzeug kann sie nicht sicher unterscheiden.
2. DFU: BOOT0 halten, NRST drücken und loslassen, BOOT0 loslassen. `dfu-util -l` muss genau ein Gerät mit `04*016Kg,01*064Kg,03*128Kg` zeigen. Erscheint nichts: anderes Kabel, Chip handwarm werden lassen, PA10 mit 10 kΩ an GND (häufige Forenhinweise, nicht selbst geprüft).
3. Vorhandenen Inhalt sichern: `python3 hil/dfu_flash.py --board STM32F411 --read 0x08000000:524288 spec/evidence/T-450/original.bin`. **Der nächste Schritt löscht das Board vollständig.**
4. `sh hil/build_c_blackpill.sh`, dann `python3 hil/dfu_flash.py --board STM32F411 --mass-erase dist/c_BLACKPILLF411.hex` (Quarz 8 MHz: `…H8.hex`).
5. `python3 hil/fc_app.py ident --board STM32F411 --firmware c --evidence T-450`. Schlägt eine Prüfung fehl, stimmt die Erwartung im Skript nicht: melden, nicht mit Rust weitermachen.
6. Takt der Rust-Firmware: wieder in den DFU-Modus, `dist/bp_usb_echo.hex` mit `--mass-erase` flashen, LED ansehen. 1 Hz: Quarz läuft. 5 Hz: Quarz läuft nicht an, USB bleibt dann aus. Kein Blinken: falscher Chip oder Absturz. Nicht die Pilotfirmware nehmen: Sie startet ohne Quarz dreimal neu und steht dann im Bootloader.

- Meldet `dfu-util` nach einem Neustart in den Bootloader per CLI (`bl`) `MASS_ERASE not correctly executed`: denselben Aufruf einmal wiederholen. Der Flash war beim ersten Auftreten trotzdem leer.
- Meldet das Flashwerkzeug `Vergleich fehlgeschlagen`: Schreibschutz prüfen, nicht weiter flashen. Option Bytes nur mit Freigabe des Nutzers ändern.
- Mit dem 25-MHz-Hex beginnen. Auf einem 8-MHz-Board läuft es nur zu langsam oder gar nicht an, umgekehrt würde der Chip stark übertaktet.
- Zwischen C und Rust immer `--mass-erase`: Die Konfigurationen haben auf dem F411 verschiedenen Aufbau (D-12).

## Nicht im Umfang
- ST-Link in jeder Form

## Fertig wenn
- A-09 beantwortet, LED-Pin in `bp-f411.toml` bestätigt
