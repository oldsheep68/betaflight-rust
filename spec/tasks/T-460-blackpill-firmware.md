+++
id = "T-460"
title = "Black Pill: Pilotfirmware auf Hardware"
status = "done"
layer = "system"
depends = ["T-440", "T-445", "T-455"]
requirements = ["REQ-CLK-001", "REQ-MSP-002", "REQ-CLI-001", "REQ-CFG-004", "REQ-USB-001", "REQ-UPD-002"]
targets = ["bp-f411"]
paths = ["spec/evidence/T-460", "crates/bf-fw-stm32/src", "crates/bf-hal-stm32/src", "firmware/f411/src"]

[[test]]
id = "T-460-H1"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb"]
command = 'python3 hil/fc_app.py ident --board STM32F411 --evidence T-460'
stimulus = 'MSP 1, 2, 3, 4, 160, CLI version und get für 20 Parameter'
measure = 'Abweichungen von der Erwartung, die auch das C-Original in T-450 erfüllt'
min = 0
max = 0
unit = 'Abweichungen'
samples = 26
verifies = ["REQ-MSP-002", "REQ-CLI-001"]

[[test]]
id = "T-460-H2"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb", "pc-clock"]
command = 'python3 hil/fc_app.py clock --board STM32F411 --seconds 60 --runs 5 --evidence T-460'
stimulus = 'CLI-Befehl uptime_ms am Anfang und Ende'
measure = 'Laufzeit der Firmware minus PC-Zeit, bezogen auf 60 s, Mittel aus 5 Läufen'
min = -0.05
max = 0.05
unit = '%'
samples = 5
verifies = ["REQ-CLK-001"]

[[test]]
id = "T-460-H3"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb"]
command = 'python3 hil/fc_app.py config --board STM32F411 --evidence T-460'
stimulus = 'set einer Zahl, save, Neustart, Wert lesen, zurücksetzen, save'
measure = 'Wert nach dem Neustart weicht ab'
min = 0
max = 0
unit = 'Abweichungen'
samples = 2
verifies = ["REQ-CFG-004"]

[[test]]
id = "T-460-H4"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb"]
command = 'python3 hil/fc_app.py reboot --board STM32F411 --count 100 --evidence T-460'
stimulus = '100 Neustarts über CLI exit'
measure = 'fehlgeschlagene Verbindungen'
min = 0
max = 0
unit = 'Fehler'
samples = 100
verifies = ["REQ-USB-001"]

[[test]]
id = "T-460-H5"
level = "hil"
setup = 'bench-bp'
instruments = ["pc-usb"]
command = 'python3 hil/fc_app.py bootloader --board STM32F411 --count 10 --evidence T-460'
stimulus = 'abwechselnd CLI bl und MSP_REBOOT Modus 1'
measure = 'längste Zeit bis 0483:df11 mit dem Speicherplan des F411 erscheint'
min = 0
max = 5
unit = 's'
samples = 10
verifies = ["REQ-UPD-002"]
+++

# Black Pill: Pilotfirmware auf Hardware

## Ziel
MSP, CLI, Uhr, Einstellungen im Flash, Neustart und Bootloader funktionieren auf einem echten Chip.

## Kontext
Erster Lauf der Rust-Firmware auf Hardware. Der F405-Flugcontroller folgt erst, wenn hier alles besteht.

## Schnittstelle
Rohdaten in `spec/evidence/T-460/`.

## Vorgaben
- Flashen: `python3 hil/dfu_flash.py --board STM32F411 --mass-erase dist/bp_diag.hex` (8 MHz: `bp_diag_hse8.hex`). Das Diagnose-Hex ist für H2 nötig.
- Reihenfolge H1 bis H5. Bei einem Fehler Rohdaten sichern und dort aufhören.
- Nach H3 Board stromlos machen und `get failsafe_delay` nochmals prüfen: 15.
- Nach H4 darf das Board nicht im Bootloader stehen; sonst zählen gewollte Neustarts als Absturz.

## Nicht im Umfang
- Sensoren, Motoren, UARTs

## Fertig wenn
- Alle Tests bestanden
