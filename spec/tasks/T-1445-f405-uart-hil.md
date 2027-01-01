+++
id = "T-1445"
title = "F405: Serielle Schnittstellen am JHEF405PRO prüfen"
status = "done"
layer = "system"
depends = ["T-1440"]
requirements = ["REQ-UART-002"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-1445-H1"]

[[test]]
id = "T-1445-H1"
level = "hil"
setup = "bench-f405"
instruments = ["pc-usb", "pc-clock"]
stimulus = "Eindrahtbetrieb ohne Kabel, 9600 bis 1870000 Baud, einmal mit Parität und zwei Stoppbits; Gyro läuft mit 8 kHz"
min = 0
max = 0
unit = "falsche, fehlende und verlorene Bytes"
samples = 100
command = "python3 hil/dfu_flash.py --board STM32F405 dist/f405_diag.hex && python3 hil/uart_check.py --runs 20 --evidence T-1445-H1"
measure = "4688 Bytes je Schnittstelle und Durchgang, Dauer gegen Baudrate, verlorene Gyro-Messungen"
verifies = ["REQ-UART-002"]
+++

# F405: Serielle Schnittstellen am JHEF405PRO prüfen

## Ziel
Nachweis, dass Takt, Teiler, Interrupts und Puffer am echten Chip stimmen und den Gyro nicht stören.

## Kontext
Im Eindrahtbetrieb verbindet der Chip Sender und Empfänger. RX-Pins und Lötstellen sind damit nicht geprüft.

## Schnittstelle
`dist/f405_diag.hex` aus T-1440, `hil/uart_check.py`.

## Vorgaben
- Kein Gerät `0483:374b` am PC, nichts an den TX-Pins. Vorher den internen Flash lesen und sichern.
- Danach Originalfirmware zurückspielen und den ganzen Flash vergleichen.

## Nicht im Umfang
- RX-Pins, Empfänger oder GPS am Board, Inverter

## Fertig wenn
- Protokoll in `spec/evidence/T-1445-H1`
- Board wiederhergestellt
