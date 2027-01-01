+++
id = "T-650"
title = "F405: Gyro-Rate messen"
status = "done"
layer = "system"
depends = ["T-640", "T-645", "T-525"]
requirements = ["REQ-GYRO-001"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-650-H1", "spec/evidence/T-650-H2", "spec/evidence/T-650-M1"]

[[test]]
id = "T-650-H1"
level = "hil"
setup = 'bench-f405'
instruments = ["pc-usb", "pc-clock"]
stimulus = 'Board liegt still, ICM42688P mit 8 kHz'
max = 0
min = 0
unit = 'Messungen'
samples = 480000
command = 'python3 hil/dfu_flash.py --board STM32F405 dist/f405_diag.hex && python3 hil/gyro_rate.py --seconds 60 --rate 8000 --wait 10 --evidence T-650-H1'
measure = 'fehlende DMA-Abschlüsse je 60 s; `verloren` aus gyro_rate.py; dazu Rate, grösster Abstand, Abbrüche'
verifies = ["REQ-GYRO-001"]

[[test]]
id = "T-650-H2"
level = "hil"
setup = 'bench-f405'
instruments = ["pc-usb", "pc-clock"]
stimulus = 'wie H1, nach Neustart durch Trennen vom USB'
max = 0
min = 0
unit = 'Messungen'
samples = 480000
command = 'python3 hil/gyro_rate.py --seconds 60 --rate 8000 --wait 10 --evidence T-650-H2'
measure = 'fehlende DMA-Abschlüsse, während ein zweites Terminalfenster nichts sendet, aber USB aktiv bleibt'
verifies = ["REQ-GYRO-001"]

[[test]]
id = "T-650-M1"
level = "manual"
setup = 'bench-f405'
procedure = 'Schritte 1 bis 4 unter Vorgaben'
measure = 'gyro_stats bei Drehung und Kippen von Hand'
expect = 'Drehrichtung und Schwerkraft auf der erwarteten Sensorachse, in Ruhe |acc| 2048 ± 10 %'
verifies = ["REQ-GYRO-001"]
+++

# F405: Gyro-Rate messen

## Ziel
Nachweis am JHEF405PRO: Jede Messung des Sensors kommt an, 60 Sekunden lang.

## Kontext
Pins und Ströme stehen in `spec/targets/fc-f405.toml`.

## Schnittstelle
`dist/f405_diag.hex` aus T-640, Skript aus T-645.

## Vorgaben
- Akku ab, Propeller ab, keine Motoren. Kein Gerät `0483:374b` am PC. Vorher prüft ein starkes Modell `gyro_hw.rs`, `spi_dma.rs` und `exti.rs`.
- 1. Board flach hinlegen: `gyro_stats`, eine Achse von `acc` rund ±2048, die anderen nahe 0.
- 2. Um jede Achse von Hand drehen: Vorzeichen und Achse von `gyro` notieren.
- 3. Dieselben Lagen mit dem C-Original in der App ansehen (Reiter Sensoren) und vergleichen. Dort sind die Werte schon ausgerichtet (`CW90`), `gyro_stats` zeigt Rohwerte.
- 4. Danach den ursprünglichen Zustand des Boards wiederherstellen.
- Schlägt H1 fehl: Zähler notieren, nichts am Grenzwert ändern.

## Nicht im Umfang
- Filterwirkung, Regelung

## Fertig wenn
- Protokolle in `spec/evidence/T-650-*`
- Board wiederhergestellt
