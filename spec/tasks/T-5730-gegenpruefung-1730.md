+++
id = "T-5730"
title = "Gegenprüfung T-1730: Hauptschleife: Gyro, Filter, Regler, Empfänger und Lage im Scheduler"
status = "done"
layer = "core"
depends = ["T-1730"]
requirements = ["REQ-MOT-002"]
targets = []
paths = ["crates/bf-core/src/fc.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/tests/fc.rs", "spec/evidence/review/T-1730.md"]
required = ["spec/evidence/review/T-1730.md"]
context = ["spec/tasks/T-1730-hauptschleife.md"]

[[test]]
id = "T-5730-1"
level = "host"
command = 'cargo test -p bf-core --test fc'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-MOT-002"]

[[test]]
id = "T-5730-2"
level = "host"
command = 'cargo clippy -p bf-core --all-targets -- -D warnings && cargo clippy -p bf-core --all-targets --features pilot-diag -- -D warnings'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-MOT-002"]
+++

# Gegenprüfung T-1730

## Ziel
Jemand anderes hat T-1730 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-core/src/fc.rs`, `crates/bf-core/src/lib.rs`, `crates/bf-core/tests/fc.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1730. Neu ist nur der Bericht `spec/evidence/review/T-1730.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Reihenfolge und Teiler von Gyro, Filter und Regler gegen src/main/scheduler/scheduler.c und fc/core.c; Zeitbuchführung des Empfänger-Tasks; Gyro-Ausfall mitten im Flug und Wiederkehr
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
