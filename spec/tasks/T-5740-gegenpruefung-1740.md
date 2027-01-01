+++
id = "T-5740"
title = "Gegenprüfung T-1740: STM32G474: serielle Schnittstellen"
status = "done"
layer = "driver"
depends = ["T-1740"]
requirements = ["REQ-UART-001"]
targets = []
paths = ["crates/bf-hal-g4/src/uart.rs", "crates/bf-hal-g4/src/lib.rs", "crates/bf-hal-g4/src/regs.rs", "crates/bf-hal-g4/tests/uart.rs", "crates/bf-hal-stm32/src/uart.rs", "crates/bf-hal-stm32/src/uart_ring.rs", "crates/bf-hal-stm32/src/lib.rs", "spec/evidence/review/T-1740.md"]
required = ["spec/evidence/review/T-1740.md"]
context = ["spec/tasks/T-1740-g4-uart.md"]

[[test]]
id = "T-5740-1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test uart && cargo test -p bf-hal-stm32 --test uart && cargo test -p bf-fw-stm32 --test uart'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-UART-001"]

[[test]]
id = "T-5740-2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 -p bf-hal-stm32 --all-targets -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-g474 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f405 --target thumbv7em-none-eabihf'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-UART-001"]
+++

# Gegenprüfung T-1740

## Ziel
Jemand anderes hat T-1740 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-hal-g4/src/uart.rs`, `crates/bf-hal-g4/src/lib.rs`, `crates/bf-hal-g4/src/regs.rs`, `crates/bf-hal-g4/tests/uart.rs`, `crates/bf-hal-stm32/src/uart.rs`, `crates/bf-hal-stm32/src/uart_ring.rs`, `crates/bf-hal-stm32/src/lib.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1740. Neu ist nur der Bericht `spec/evidence/review/T-1740.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Pins, Alternativfunktionen, Takt- und Auswahlbits gegen die CMSIS-Header des Chips; jeder Fehlermerker einzeln und zusammen mit einem neuen Byte
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
