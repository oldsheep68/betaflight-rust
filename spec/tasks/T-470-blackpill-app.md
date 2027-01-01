+++
id = "T-470"
title = "Black Pill: Update mit der unveränderten Betaflight App"
status = "done"
layer = "system"
depends = ["T-460"]
requirements = ["REQ-UPD-001"]
targets = ["bp-f411"]
paths = ["spec/evidence/T-470"]

[[test]]
id = "T-470-M1"
level = "manual"
setup = 'bench-bp'
procedure = 'Schritte 1 bis 5 unter Vorgaben'
measure = 'jeder Schritt mit Bildschirmfoto'
expect = 'Schritte 1 bis 5 ohne Fehlermeldung'
verifies = ["REQ-UPD-001"]
+++

# Black Pill: Update mit der unveränderten Betaflight App

## Ziel
Der Updateweg ist erprobt, bevor ein Flugcontroller ihn braucht.

## Kontext
Die App flasht eine lokale Datei. Sie wählt das Gerät selbst nach USB-Kennung und kennt den Schutz aus `dfu_flash.py` nicht.

## Schnittstelle
Protokoll `spec/evidence/T-470/protokoll.md` mit App-Version, Hex-Datei samt SHA-256 und Ergebnis je Schritt.

## Vorgaben
- **Vorher das ESC-Board vom PC abstecken.** Kein anderes Gerät im DFU-Modus.
- 1. Rust-Firmware läuft, App verbindet sich, Version 2026.12.2 und `BLACKPILLF411` erscheinen, CLI-Reiter antwortet.
- 2. In der CLI `set failsafe_delay = 17`, `save`.
- 3. Firmware flashen, lokale Datei `dist/betaflight_2026.12.2_STM32F411.hex`, **ohne** "Vollständiges Löschen". Die App schaltet selbst in den DFU-Modus. Danach steht `failsafe_delay` weiterhin auf 17.
- 4. Mit "Vollständiges Löschen" `dist/c_BLACKPILLF411.hex` flashen, das C-Original meldet sich.
- 5. Mit "Vollständiges Löschen" zurück zur Rust-Firmware, `failsafe_delay` steht auf 15.
- Bei 8-MHz-Quarz überall die `hse8`- beziehungsweise `H8`-Dateien.

## Nicht im Umfang
- Reiter der App für Funktionen ab M2; sie dürfen leer sein

## Fertig wenn
- Protokoll vollständig
