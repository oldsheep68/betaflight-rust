+++
id = "T-1405"
title = "F405: Barometer am JHEF405PRO messen"
status = "done"
layer = "system"
depends = ["T-1400"]
requirements = ["REQ-BARO-002"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-1405-H1"]

[[test]]
id = "T-1405-H1"
level = "hil"
setup = "bench-f405"
instruments = ["pc-usb", "pc-clock"]
stimulus = "Board liegt still, Gyro läuft mit 8 kHz"
min = 0
max = 0
unit = "Busfehler und verlorene Gyro-Messungen"
samples = 1200
command = "python3 hil/dfu_flash.py --board STM32F405 dist/f405_diag.hex && python3 hil/baro_check.py --seconds 60 --sensor DPS310 --evidence T-1405-H1"
measure = "Busfehler, Messwerte je Sekunde, Druck, Temperatur, Streuung, verlorene Gyro-Messungen"
verifies = ["REQ-BARO-002"]
+++

# F405: Barometer am JHEF405PRO messen

## Ziel
Nachweis, dass I2C-Treiber und DPS310-Treiber am echten Baustein laufen und den Gyro nicht stören.

## Kontext
Sicherung des Boards: `spec/evidence/T-005/flash1.bin`, Chip-Kennung in `dump_all.txt` vergleichen.

## Schnittstelle
`dist/f405_diag.hex` aus T-1400, `hil/baro_check.py`.

## Vorgaben
- Akku ab, kein Gerät `0483:374b` am PC.
- Druck 85000 bis 107000 Pa, Temperatur 5 bis 70 °C, Streuung unter 30 Pa.
- Danach die Originalfirmware zurückspielen und den Druck mit C vergleichen, falls lesbar.

## Nicht im Umfang
- Höhenberechnung

## Fertig wenn
- Protokoll in `spec/evidence/T-1405-H1`
- Board wiederhergestellt
