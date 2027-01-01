+++
id = "T-5792"
title = "Gegenprüfung T-1792: AT32F435: DShot über GPIO-Ports, Ausgabe und Antwort des Reglers"
status = "done"
layer = "driver"
depends = ["T-1792"]
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-hal-at32/src/dshot_port.rs", "crates/bf-hal-at32/src/lib.rs", "crates/bf-hal-at32/src/regs.rs", "crates/bf-hal-at32/tests/dshot_port.rs", "spec/evidence/review/T-1792.md"]
required = ["spec/evidence/review/T-1792.md"]
context = ["spec/tasks/T-1792-at32-dshot-port.md"]

[[test]]
id = "T-5792-1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test dshot_port'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-DSHOT-001"]

[[test]]
id = "T-5792-2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --all-targets -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-at32f435 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio'
measure = 'Alle bisherigen und neuen Vergleiche mit dem Original'
expect = 'bestanden'
verifies = ["REQ-DSHOT-001"]
+++

# Gegenprüfung T-1792

## Ziel
Jemand anderes hat T-1792 umgesetzt. Du prüfst den Code Zeile für Zeile gegen das Original und findest Abweichungen, die die Tests nicht bemerkt haben.

## Kontext
Unter `context` steht die ursprüngliche Aufgabe. Lies selbst: den Code und seine Tests (`crates/bf-hal-at32/src/dshot_port.rs`, `crates/bf-hal-at32/src/lib.rs`, `crates/bf-hal-at32/src/regs.rs`, `crates/bf-hal-at32/tests/dshot_port.rs`), die dort genannten Zeilen des Originals in `ref/betaflight` und alles, was diese aufrufen. `spec/c-findings.md` nennt die gewollten Abweichungen (`C-FIX`); sie sind keine Fehler.

## Schnittstelle
Unverändert, siehe T-1792. Neu ist nur der Bericht `spec/evidence/review/T-1792.md`.

## Vorgaben
- Gehe jede Funktion des Originals durch: Bedingungen und ihre Reihenfolge, Vergleiche (`<` oder `<=`), Konstanten, Einheiten, Typen und Überlauf, Vorzeichen, Rundung, Startwerte, was beim zweiten Aufruf noch gespeichert ist, frühe Rücksprünge, vergessene Zweige.
- Jeder Verdacht braucht einen Beweis: ein neuer Test, der beide Seiten laufen lässt und vor der Korrektur scheitert. Zeigt er keine Abweichung, war es keine; behalte ihn nur, wenn er etwas Neues abdeckt.
- Bewiesene Abweichung: Code korrigieren, so klein wie möglich, Test behalten. Liegt der Fehler im Original, Code nicht ändern, sondern im Bericht beschreiben.
- Keinen bestehenden Test ändern, abschwächen oder löschen. Schnittstellen nicht ändern. Kein Umbau, keine Stilfragen.
- Zusätzlich: Besonders prüfen: Bitfelder von Timer, GPIO, DMA und DMAMUX in den Headern unter lib/main/AT32F43x/drivers/inc, Wechsel zwischen Senden und Empfang.
- Bericht, höchstens 60 Zeilen: Tabelle «Original (Datei:Zeile) | Neu (Datei:Zeile) | Urteil», darunter je Abweichung Ursache, Wirkung, Name des Tests, dann eigene Zeilen `Behoben: <Zahl>`, `Fehler im Original: <Zahl>`, `Unsicher: <Zahl>`. Als behoben zählt nur geändertes Verhalten, nicht ein Kommentar. «Keine Abweichung gefunden» ist ein gültiges Ergebnis; erfinde nichts.

## Nicht im Umfang
- Andere Module, `spec/c-findings.md`, das Original

## Fertig wenn
- Bericht geschrieben, Tests bestanden
