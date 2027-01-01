+++
id = "T-455"
title = "Black Pill: USB-Echo auf Hardware"
status = "done"
layer = "driver"
depends = ["T-420", "T-425", "T-450"]
requirements = ["REQ-USB-001"]
targets = ["bp-f411"]
paths = ["spec/evidence/T-455-H1", "crates/bf-hal-stm32/src/usb.rs", "crates/bf-hal-stm32/src/usb_ring.rs"]

[[test]]
id = "T-455-H1"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb"]
command = 'python3 hil/dfu_flash.py --board STM32F411 --mass-erase dist/bp_usb_echo.hex && python3 hil/usb_echo.py --bytes 1000000 --product BLACKPILLF411 --wait 10 --evidence T-455-H1'
stimulus = '1000000 Zufallsbytes in Blöcken von 1 bis 512 Byte'
measure = 'verlorene oder falsche Bytes im Echo'
min = 0
max = 0
unit = 'Byte'
samples = 1000000
verifies = ["REQ-USB-001"]
+++

# Black Pill: USB-Echo auf Hardware

## Ziel
Der USB-Treiber verliert auf echter Hardware kein Byte.

## Kontext
Bis hier ist der Treiber nur übersetzt und mit Attrappen geprüft worden. Quarz 8 MHz: `dist/bp_usb_echo_hse8.hex`.

## Schnittstelle
`spec/evidence/T-455-H1/echo.json`, dazu die Ausgabe von `lsusb -v -d 0483:5740`.

## Vorgaben
- Board vorher in den DFU-Modus bringen (BOOT0 halten, NRST).
- Drei Läufe hintereinander, dazwischen einmal ab- und anstecken.
- Meldet sich kein USB-Gerät, zuerst die LED ansehen: 1 Hz heisst Takt in Ordnung, Fehler im USB-Teil. Dann `sudo dmesg | tail` sichern.

## Nicht im Umfang
- Durchsatz optimieren

## Fertig wenn
- Drei Läufe mit 0 Fehlern
