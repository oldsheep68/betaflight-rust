+++
id = "T-5750"
title = "Gegenprüfung T-1750: F405/F411: Flugregler läuft in der Firmware mit, Motoren gesperrt"
status = "done"
layer = "app"
depends = ["T-1750"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/fc_hw.rs", "crates/bf-fw-stm32/src/fc_wiring.rs", "crates/bf-fw-stm32/tests/fc_wiring.rs", "spec/evidence/review/T-1750.md"]
required = ["spec/evidence/review/T-1750.md"]
context = ["spec/tasks/T-1750-regler-firmware.md"]

[[test]]
id = "T-5750-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test fc_wiring && cargo test -p bf-core --features pilot-diag --test fc_command'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-5750-2"
level = "host"
command = 'CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f405,pilot-diag --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings && cargo xtask build --board STM32F405 --features pilot-diag --out dist/f405_diag.hex --report-size && cargo xtask check-layout --board STM32F405 --hex dist/f405_diag.hex && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f411 --target thumbv7em-none-eabihf && cargo xtask check-gpio'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-SAFE-001"]
+++

# Gegenprüfung T-1750

## Ziel
Jemand anderes hat T-1750 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies nur: `crates/bf-fw-stm32/src/fc_wiring.rs`, `crates/bf-fw-stm32/src/fc_hw.rs`, `crates/bf-fw-stm32/tests/fc_wiring.rs`, in `crates/bf-fw-stm32/src/run.rs` die Stellen, die `fc_hw` aufrufen (mit `grep -n` suchen), und im Original `src/main/fc/tasks.c`, `src/main/fc/core.c` (`taskMainPidLoop` und was es direkt aufruft) sowie `src/main/drivers/accgyro/accgyro_mpu.c` (Interrupt und Lesen). Alles andere ist schon geprüft. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1750. Neu ist nur der Bericht `spec/evidence/review/T-1750.md`.

## Vorgaben
- **Arbeite in dieser Reihenfolge:** Erst lesen (höchstens 25 Werkzeugaufrufe), dann sofort den Bericht mit der Tabelle schreiben, danach einzelne Verdachte mit Tests klären und den Bericht nachführen. Ohne Bericht gilt die Aufgabe als nicht erledigt.
- Baue keine Fehler zur Probe ein; das macht das Werkzeug nachher selbst.
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Besonders prüfen: Reihenfolge der Schritte je Durchgang, Zeitangaben und Einheiten zwischen Sensoren, Flugregler und Motorwerten, Achsen und Vorzeichen des Gyros, Verhalten ohne Gyro oder Empfänger. Motoren bleiben gesperrt, das ist gewollt.
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
