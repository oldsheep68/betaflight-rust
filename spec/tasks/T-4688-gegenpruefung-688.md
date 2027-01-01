+++
id = "T-4688"
title = "Gegenprüfung T-688: STM32G474: externe Interrupts und SPI1"
status = "done"
layer = "driver"
depends = ["T-688"]
requirements = ["REQ-GYRO-005"]
targets = []
paths = ["crates/bf-hal-g4/src/exti.rs", "crates/bf-hal-g4/src/spi.rs", "crates/bf-hal-g4/tests/exti.rs", "crates/bf-hal-g4/tests/spi.rs", "spec/evidence/review/T-688.md"]
context = ["spec/tasks/T-688-g4-exti-spi.md"]

[[test]]
id = "T-4688-1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test exti --test spi'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-GYRO-005"]


[[test]]
id = "T-4688-2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-GYRO-005"]
+++

# Gegenprüfung T-688

## Ziel
Jemand anderes hat T-688 umgesetzt. Du prüfst den Rust-Code Zeile für Zeile gegen das C-Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Rust-Code und seine Tests (`crates/bf-hal-g4/src/exti.rs`, `crates/bf-hal-g4/src/spi.rs`, `crates/bf-hal-g4/tests/exti.rs`, `crates/bf-hal-g4/tests/spi.rs`), die dort unter `context` genannten Zeilen des C-Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe Aufgabe T-688. Neu ist nur der Bericht `spec/evidence/review/T-688.md`.

## Vorgaben
- Gehe jede C-Funktion durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der Rust gegen das C-Original (oder den Registervergleich der vorhandenen Tests) laufen lässt und vor der Korrektur scheitert. Zeigt der Test keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Rust korrigieren, so klein wie möglich, Test behalten. Ist die Abweichung ein Fehler im C-Original, Rust nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Bericht `spec/evidence/review/T-688.md`, höchstens 60 Zeilen: Tabelle «C-Funktion (Datei:Zeile) | Rust (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler in C: <Zahl>`, `Unsicher: <Zahl>`. Unsicheres mit Begründung nennen. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das C-Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
