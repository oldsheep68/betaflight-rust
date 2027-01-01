+++
id = "T-1420"
title = "F405: Flash-Speicher am JHEF405PRO prüfen"
status = "done"
layer = "system"
depends = ["T-1415"]
requirements = ["REQ-FLASH-002"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-1420-H1"]

[[test]]
id = "T-1420-H1"
level = "hil"
setup = "bench-f405"
instruments = ["pc-usb", "pc-clock"]
stimulus = "Board liegt still, Gyro läuft mit 8 kHz, letzter Sektor leer"
min = 0
max = 0
unit = "falsche Bytes, Busfehler und verlorene Gyro-Messungen"
samples = 12
command = "python3 hil/dfu_flash.py --board STM32F405 dist/f405_diag.hex && python3 hil/flash_check.py --evidence T-1420-H1"
measure = "Kennung, Grösse, 65536 Bytes schreiben, lesen, löschen; Schreib- und Löschzeit; OSD-Baustein; verlorene Gyro-Messungen"
verifies = ["REQ-FLASH-002"]
+++

# F405: Flash-Speicher am JHEF405PRO prüfen

## Ziel
Nachweis, dass SPI3 und der NOR-Treiber am echten Baustein laufen und den Gyro nicht stören.

## Kontext
Der Selbsttest verweigert einen beschriebenen Sektor (`NOT_EMPTY`), Aufzeichnungen gehen also nicht verloren.

## Schnittstelle
`dist/f405_diag.hex` aus T-1415, `hil/flash_check.py`.

## Vorgaben
- Akku ab, kein Gerät `0483:374b` am PC. Vorher den internen Flash lesen und sichern.
- Prüfung zwölfmal wiederholen, jeder Durchlauf muss bestehen.
- Danach Originalfirmware zurückspielen und den ganzen Flash vergleichen.

## Nicht im Umfang
- Dauer- und Temperaturversuche, OSD-Bild

## Fertig wenn
- Protokoll in `spec/evidence/T-1420-H1`
- Board wiederhergestellt
