+++
id = "T-5800"
title = "Gegenprüfung T-1800: Aufzeichnung über MSP auslesen: Übersicht, Lesen mit und ohne Kompression, Löschen"
status = "done"
layer = "app"
depends = ["T-1800"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-io/src/blackbox/download.rs", "crates/bf-io/src/blackbox/mod.rs", "crates/bf-io/tests/blackbox_download.rs", "spec/evidence/review/T-1800.md"]
required = ["spec/evidence/review/T-1800.md"]
context = ["spec/tasks/T-1800-msp-dataflash.md"]

[[test]]
id = "T-5800-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_download'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-FLASH-001"]

[[test]]
id = "T-5800-2"
level = "host"
command = 'cargo clippy -p bf-io --all-targets -- -D warnings'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-FLASH-001"]
+++

# Gegenprüfung T-1800

## Ziel
Jemand anderes hat T-1800 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-io/src/blackbox/download.rs`, `crates/bf-io/src/blackbox/mod.rs`, `crates/bf-io/tests/blackbox_download.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1800. Neu ist nur der Bericht `spec/evidence/review/T-1800.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
