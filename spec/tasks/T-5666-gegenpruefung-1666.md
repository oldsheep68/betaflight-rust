+++
id = "T-5666"
title = "Gegenprüfung T-1666: ExpressLRS: Pakete prüfen, Kanäle lesen, Telemetrie bilden"
status = "done"
layer = "core"
depends = ["T-1666"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/packet.rs", "crates/bf-elrs/tests/packet.rs", "spec/evidence/review/T-1666.md"]
context = ["spec/tasks/T-1666-elrs-pakete.md"]

[[test]]
id = "T-5666-1"
level = "host"
command = 'cargo test -p bf-elrs --test packet'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-ELRS-001"]
+++

# Gegenprüfung T-1666

## Ziel
Jemand anderes hat T-1666 umgesetzt. Du prüfst den Rust-Code Zeile für Zeile gegen das C-Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Rust-Code und seine Tests (`crates/bf-elrs/src/packet.rs`, `crates/bf-elrs/tests/packet.rs`), die dort unter `context` genannten Zeilen des C-Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe Aufgabe T-1666. Neu ist nur der Bericht `spec/evidence/review/T-1666.md`.

## Vorgaben
- Gehe jede C-Funktion durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der Rust gegen das C-Original (oder den Registervergleich der vorhandenen Tests) laufen lässt und vor der Korrektur scheitert. Zeigt der Test keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Rust korrigieren, so klein wie möglich, Test behalten. Ist die Abweichung ein Fehler im C-Original, Rust nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Für dieses Modul gab es keine Probe mit eingebauten Fehlern. Prüfe darum auch die Tests: Baue selbst zehn verschiedene Fehler nacheinander ein (Vergleiche, Konstanten, Vorzeichen), nimm jeden wieder zurück und ergänze Tests für jeden, der unbemerkt blieb. Halte das Ergebnis im Bericht fest.
- Bericht `spec/evidence/review/T-1666.md`, höchstens 60 Zeilen: Tabelle «C-Funktion (Datei:Zeile) | Rust (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler in C: <Zahl>`, `Unsicher: <Zahl>`. Unsicheres mit Begründung nennen. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das C-Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
