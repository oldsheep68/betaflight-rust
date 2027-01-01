+++
id = "T-4990"
title = "Gegenprüfung T-990: MSP: Fluglage, Knüppel, Motoren, Akku für die App"
status = "done"
layer = "app"
depends = ["T-990"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/flight.rs", "crates/bf-msp/src/lib.rs", "crates/bf-msp/tests/flight.rs", "crates/bf-core/src/port.rs", "crates/bf-core/src/app.rs", "spec/evidence/review/T-990.md"]
context = ["spec/tasks/T-990-msp-flight.md"]

[[test]]
id = "T-4990-1"
level = "host"
command = 'cargo test -p bf-msp --test flight'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-MSP-011"]


[[test]]
id = "T-4990-2"
level = "host"
command = 'cargo test -p bf-core'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-MSP-011"]
+++

# Gegenprüfung T-990

## Ziel
Jemand anderes hat T-990 umgesetzt. Du prüfst den Rust-Code Zeile für Zeile gegen das C-Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Rust-Code und seine Tests (`crates/bf-msp/src/flight.rs`, `crates/bf-msp/src/lib.rs`, `crates/bf-msp/tests/flight.rs`, `crates/bf-core/src/port.rs`, `crates/bf-core/src/app.rs`), die dort unter `context` genannten Zeilen des C-Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe Aufgabe T-990. Neu ist nur der Bericht `spec/evidence/review/T-990.md`.

## Vorgaben
- Gehe jede C-Funktion durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der Rust gegen das C-Original (oder den Registervergleich der vorhandenen Tests) laufen lässt und vor der Korrektur scheitert. Zeigt der Test keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Rust korrigieren, so klein wie möglich, Test behalten. Ist die Abweichung ein Fehler im C-Original, Rust nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Bericht `spec/evidence/review/T-990.md`, höchstens 60 Zeilen: Tabelle «C-Funktion (Datei:Zeile) | Rust (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler in C: <Zahl>`, `Unsicher: <Zahl>`. Unsicheres mit Begründung nennen. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das C-Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
