+++
id = "T-005"
title = "Pilotboard bestimmen und Original sichern"
status = "done"
layer = "spike"
depends = []
requirements = []
targets = ["fc-f405"]
paths = ["spec/evidence/T-005", "spec/targets/fc-f405.toml", "spec/system.md"]

[[test]]
id = "T-005-M1"
level = "manual"
setup = 'bench-f405'
procedure = 'Schritte unter Vorgaben'
measure = 'Boardname, Chip, Sicherung'
expect = 'Boardname aus version notiert, MCU ist STM32F405, zwei gleiche Flash-Auszüge zu 1048576 Byte, make_image.py check meldet gültige CRC'
+++

# Pilotboard bestimmen und Original sichern

## Ziel
Welches Board genau vorliegt, ist bekannt, und der Originalzustand lässt sich wiederherstellen. Ohne diese Sicherung wird nichts geflasht.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Ergebnis: `spec/evidence/T-005/{version.txt,diff_all.txt,flash1.bin,flash2.bin,config.bin}`

## Vorgaben
- Propeller ab, Akku ab, nur USB.
- In der Betaflight App, Reiter CLI: `version`, `status`, `diff all`, `dump all` speichern. Boardnamen in `spec/system.md` (Q-01) eintragen, Chip in `targets/fc-f405.toml` anpassen.
- Mit `bl` in den Bootloader, dann zweimal lesen: `dfu-util -a 0 -s 0x08000000:1048576 -U flash1.bin` und `… -U flash2.bin`; `cmp flash1.bin flash2.bin` muss gleich melden.
- Konfiguration herausschneiden: `dd if=flash1.bin of=config.bin bs=16384 skip=1 count=1`, dann `python3 spec/tools/make_image.py check config.bin`. Bei anderer Firmware-Version als 2026.12.2 meldet das Werkzeug "Kopf falsch". Das ist hier so (4.5.1) und in Ordnung; den Vergleichsstand für 2026.12.2 erzeugt T-360.
- **Abbruch:** Meldet dfu-util beim Lesen einen Schutz (`ERASE`/`read protected`), nichts aufheben. Der Leseschutz lässt sich nur mit Vollständigem Löschen entfernen; Entscheidung beim Nutzer.
- Quarzfrequenz: `status` zeigt den Takt; `SYSTEM_HSE_MHZ` in `ref/betaflight/src/config/configs/<BOARD>/config.h` nachsehen (A-01).

## Nicht im Umfang
- Flashen eigener Firmware

## Fertig wenn
- Sicherung liegt zusätzlich ausserhalb des Projektordners
- Q-01 ist beantwortet
