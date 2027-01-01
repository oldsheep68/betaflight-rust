+++
id = "T-4694"
title = "Gegenprüfung T-694: STM32G474: Firmwarepaket, Blinktest und USB-Echo"
status = "done"
layer = "board"
depends = ["T-694"]
requirements = ["REQ-MEM-005"]
targets = []
paths = ["xtask/src/build.rs", "spec/evidence/review/T-694.md"]
context = ["spec/tasks/T-694-g4-firmware.md"]

[[test]]
id = "T-4694-1"
level = "host"
command = 'cargo test -p xtask'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-MEM-005"]


[[test]]
id = "T-4694-2"
level = "host"
command = 'cargo xtask build --board STM32G474 --report-size && cargo xtask check-layout --board STM32G474 && cargo xtask build --board STM32G474 --example usb_echo --out dist/g473_usb_echo.hex && cargo xtask check-layout --board STM32G474 --hex dist/g473_usb_echo.hex && cargo xtask build --board STM32G474 --features v3 --example usb_echo --out dist/g473_v3_usb_echo.hex && cargo xtask check-layout --board STM32G474 --hex dist/g473_v3_usb_echo.hex'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-MEM-005"]


[[test]]
id = "T-4694-3"
level = "host"
command = 'cargo clippy -p fw-g474 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo clippy -p fw-g474 --features v3 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio && cargo xtask build --board STM32F405 --out dist/g4_f405.hex && cargo xtask check-layout --board STM32F405 --hex dist/g4_f405.hex'
measure = 'Alle bisherigen und neuen Vergleiche mit dem C-Original'
expect = 'bestanden'
verifies = ["REQ-MEM-005"]
+++

# Gegenprüfung T-694

## Ziel
Jemand anderes hat T-694 umgesetzt. Du prüfst den Rust-Code Zeile für Zeile gegen das C-Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Rust-Code und seine Tests (`xtask/src/build.rs`), die dort unter `context` genannten Zeilen des C-Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe Aufgabe T-694. Neu ist nur der Bericht `spec/evidence/review/T-694.md`.

## Vorgaben
- Gehe jede C-Funktion durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der Rust gegen das C-Original (oder den Registervergleich der vorhandenen Tests) laufen lässt und vor der Korrektur scheitert. Zeigt der Test keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Rust korrigieren, so klein wie möglich, Test behalten. Ist die Abweichung ein Fehler im C-Original, Rust nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Bericht `spec/evidence/review/T-694.md`, höchstens 60 Zeilen: Tabelle «C-Funktion (Datei:Zeile) | Rust (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler in C: <Zahl>`, `Unsicher: <Zahl>`. Unsicheres mit Begründung nennen. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das C-Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
