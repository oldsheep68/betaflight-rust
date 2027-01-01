+++
id = "T-1435"
title = "F405: Analogwandler am JHEF405PRO prüfen"
status = "done"
layer = "system"
depends = ["T-1430"]
requirements = ["REQ-ADC-002"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-1435-H1"]

[[test]]
id = "T-1435-H1"
level = "hil"
setup = "bench-f405"
instruments = ["pc-usb", "pc-clock"]
stimulus = "Board liegt still, kein Akku, Gyro läuft mit 8 kHz, 180 s"
min = 3200
max = 3400
unit = "mV Versorgungsspannung"
samples = 1198
command = "python3 hil/dfu_flash.py --board STM32F405 dist/f405_diag.hex && python3 hil/adc_check.py --seconds 180 --evidence T-1435-H1"
measure = "Versorgung, Chiptemperatur, Rohwerte ohne Akku, verpasste Werte, verlorene Gyro-Messungen"
verifies = ["REQ-ADC-002"]
+++

# F405: Analogwandler am JHEF405PRO prüfen

## Ziel
Nachweis, dass Wandler, DMA und Werkskalibrierung am echten Chip stimmen und den Gyro nicht stören.

## Kontext
Ohne Akku sind Akku- und Stromeingang nahe 0. Der Massstab der Akkuspannung ist damit nicht geprüft.

## Schnittstelle
`dist/f405_diag.hex` aus T-1430, `hil/adc_check.py`. Mit Akku oder Netzteil: `--battery <Volt>`, nur mit Freigabe.

## Vorgaben
- Kein Gerät `0483:374b` am PC. Vorher den internen Flash lesen und sichern.
- Danach Originalfirmware zurückspielen und den ganzen Flash vergleichen.

## Nicht im Umfang
- Messung unter Akkuspannung, Strommessung

## Fertig wenn
- Protokoll in `spec/evidence/T-1435-H1`
- Board wiederhergestellt
