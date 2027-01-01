+++
id = "T-5712"
title = "Gegenprüfung T-1712: Motorausgabe in die F405- und F411-Firmware einbauen"
status = "done"
layer = "app"
depends = ["T-1712"]
requirements = ["REQ-SAFE-001", "REQ-MOT-002"]
targets = []
paths = ["crates/bf-fw-stm32/src/motor_hw.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/src/run.rs", "crates/bf-fw-stm32/src/motor_test.rs", "crates/bf-fw-stm32/tests/motor_test.rs", "crates/bf-core/src/app.rs", "crates/bf-core/src/commands.rs", "crates/bf-core/tests/motor_command.rs", "firmware/f405/src/main.rs", "firmware/f411/src/main.rs", "spec/evidence/review/T-1712.md"]
required = ["spec/evidence/review/T-1712.md"]
context = ["spec/tasks/T-1712-motor-einbau.md"]

[[test]]
id = "T-5712-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test motor_test && cargo test -p bf-core --test motor_command && cargo test -p bf-core --features pilot-diag --test motor_command'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-SAFE-001", "REQ-MOT-002"]

[[test]]
id = "T-5712-2"
level = "host"
command = 'CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f405,pilot-diag --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f405 --target thumbv7em-none-eabihf && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f411 --target thumbv7em-none-eabihf'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-SAFE-001", "REQ-MOT-002"]
+++

# Gegenprüfung T-1712

## Ziel
Jemand anderes hat T-1712 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-fw-stm32/src/motor_hw.rs`, `crates/bf-fw-stm32/src/lib.rs`, `crates/bf-fw-stm32/src/run.rs`, `crates/bf-fw-stm32/src/motor_test.rs`, `crates/bf-fw-stm32/tests/motor_test.rs`, `crates/bf-core/src/app.rs`, `crates/bf-core/src/commands.rs`, `crates/bf-core/tests/motor_command.rs`, `firmware/f405/src/main.rs`, `firmware/f411/src/main.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1712. Neu ist nur der Bericht `spec/evidence/review/T-1712.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Kann ein Motor ohne gültigen Auftrag, nach Ablauf der 2 s, nach einem Absturz oder während eines Neustarts einen Wert ungleich 0 bekommen? Jeden Weg einzeln nennen
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
