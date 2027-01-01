+++
id = "T-5710"
title = "Gegenprüfung T-1710: Motorausgabe: Werte, DShot-Befehle und Telemetrie über dem Treiber"
status = "done"
layer = "core"
depends = ["T-1710"]
requirements = ["REQ-DSHOT-001", "REQ-MOT-003"]
targets = []
paths = ["crates/bf-fw-stm32/src/motor_out.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/tests/motor_out.rs", "spec/evidence/review/T-1710.md"]
required = ["spec/evidence/review/T-1710.md"]
context = ["spec/tasks/T-1710-motor-ausgabe.md"]

[[test]]
id = "T-5710-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test motor_out'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-DSHOT-001", "REQ-MOT-003"]

[[test]]
id = "T-5710-2"
level = "host"
command = 'cargo clippy -p bf-fw-stm32 --all-targets -- -D warnings'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-DSHOT-001", "REQ-MOT-003"]
+++

# Gegenprüfung T-1710

## Ziel
Jemand anderes hat T-1710 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-fw-stm32/src/motor_out.rs`, `crates/bf-fw-stm32/src/lib.rs`, `crates/bf-fw-stm32/tests/motor_out.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1710. Neu ist nur der Bericht `spec/evidence/review/T-1710.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Zeitgrenzen und Warteschlange der DShot-Befehle gegen src/main/drivers/dshot_command.c, jeden Vergleich einzeln; Verhalten beim Überlauf der Uhr
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
