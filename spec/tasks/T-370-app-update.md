+++
id = "T-370"
title = "Update mit der unveränderten Betaflight App"
status = "done"
layer = "system"
depends = ["T-360"]
requirements = ["REQ-UPD-001"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-370"]

[[test]]
id = "T-370-M1"
level = "manual"
setup = 'bench-f405'
procedure = 'Schritte 1 bis 6 unter Vorgaben'
measure = 'jeder Schritt mit Bildschirmfoto'
expect = 'Schritte 1 bis 6 ohne Fehlermeldung, Einstellungen nach Schritt 5 gleich wie vor Schritt 1'
verifies = ["REQ-UPD-001"]
+++

# Update mit der unveränderten Betaflight App

## Ziel
Nachweis, dass Anwender den Port wie eine normale Betaflight-Version installieren und wieder entfernen können.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Protokoll `spec/evidence/T-370/protokoll.md` mit App-Version, Hex-Datei samt SHA-256 und Ergebnis je Schritt.

## Vorgaben
- 1. C-Original läuft, `diff all` sichern.
- 2. App, Firmware flashen, lokale Datei: `dist/betaflight_2026.12.2_<BOARD>.hex`, **ohne** "Vollständiges Löschen". Die App muss selbst in den DFU-Modus schalten.
- 3. Verbinden: Version 2026.12.2 und Boardname erscheinen, CLI-Reiter funktioniert.
- 4. In der CLI einen Wert ändern, `save`, neu verbinden, Wert prüfen, zurückstellen.
- 5. Aus der Rust-Firmware heraus mit der App die offizielle Firmware laden, wieder ohne Vollständiges Löschen; `diff all` vergleichen.
- 6. Dasselbe einmal mit "Vollständiges Löschen": Die Rust-Firmware startet mit leerer Konfiguration.
- Danach Pilotauswertung nach `spec/local-model.md` und Entscheidung über M2.

## Nicht im Umfang
- Reiter der App für Funktionen ab M2; sie dürfen leer sein

## Fertig wenn
- Protokoll vollständig
- C-Original und Einstellungen wiederhergestellt
