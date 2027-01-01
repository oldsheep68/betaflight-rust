+++
id = "T-525"
title = "F405: Konfiguration bleibt beim Wechsel zu C erhalten"
status = "done"
layer = "system"
depends = ["T-520"]
requirements = ["REQ-CFG-002", "REQ-CFG-004", "REQ-CFG-005"]
targets = ["fc-f405"]
paths = ["spec/evidence/T-525"]

[[test]]
id = "T-525-M1"
level = "manual"
setup = 'bench-f405'
procedure = 'Schritte 1 bis 6 unter Vorgaben'
measure = 'jeder Schritt mit kopierter CLI-Ausgabe'
expect = 'Schritt 4 zeigt failsafe_delay = 25 und beim Start keine Meldung über zurückgesetzte Einstellungen; Schritt 5 zeigt denselben Wert'
verifies = ["REQ-CFG-002", "REQ-CFG-004", "REQ-CFG-005"]
+++

# F405: Konfiguration bleibt beim Wechsel zu C erhalten

## Ziel
Nachweis am JHEF405PRO: Nach vollständigem Löschen und `save` in Rust übernimmt das C-Original die Einstellungen. In T-370 ging das noch verloren.

## Kontext
Gleicher Ablauf wie T-370, das Protokoll dort dient als Vorlage.

## Schnittstelle
Protokoll `spec/evidence/T-525/protokoll.md` mit SHA-256 der Hex-Dateien und der Ausgabe je Schritt.

## Vorgaben
- Akku ab, Propeller ab. Kein Gerät `0483:374b` am PC. Sicherung aus T-005 liegt bereit.
- 1. Rust-Hex mit der App und **Vollständigem Löschen** flashen.
- 2. CLI: `get gyro_lpf1` muss Werte zeigen, `diff all` keine `set`-Zeilen.
- 3. `set failsafe_delay = 25`, `save`.
- 4. C-Original 2026.12.2 **ohne** Vollständiges Löschen flashen. `get failsafe_delay` und `diff all` sichern.
- 5. Rust-Hex wieder ohne Löschen flashen, `get failsafe_delay`.
- 6. Ursprünglichen Zustand des Boards wiederherstellen.

## Nicht im Umfang
- Funktionen des Flugcontrollers

## Fertig wenn
- Protokoll vollständig, Board wiederhergestellt
