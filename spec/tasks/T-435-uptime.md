+++
id = "T-435"
title = "CLI: Diagnosebefehl uptime_ms"
status = "done"
layer = "app"
depends = ["T-350"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-core/src/port.rs", "crates/bf-core/tests/port.rs", "crates/bf-core/tests/uptime.rs"]
context = [
  "crates/bf-core/Cargo.toml",
  "crates/bf-core/src/port.rs:281-332",
  "crates/bf-core/src/port.rs:391-507",
  "crates/bf-core/tests/port.rs:1-90",
]

[[test]]
id = "T-435-T1"
level = "host"
command = 'cargo test -p bf-core --features pilot-diag'
measure = 'uptime_ms gibt die Zeit aus, help enthält den Befehl; alle vorhandenen Tests laufen auch mit dem Feature'
expect = 'alle bestanden'

[[test]]
id = "T-435-T2"
level = "host"
command = 'cargo test -p bf-core && sh hil/sitl_compare.sh cli'
measure = 'ohne Feature kein Unterschied zum C-Original'
expect = 'alle bestanden, abweichend 0'
verifies = ["REQ-CLI-001"]
+++

# CLI: Diagnosebefehl uptime_ms

## Ziel
Der PC kann die Uhr der Firmware auf 1 ms genau auslesen. `status` des Originals zeigt nur ganze Sekunden, das ist für 0,05 % zu grob.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Feature `pilot-diag` steht schon in `Cargo.toml`.

## Schnittstelle
CLI-Befehl `uptime_ms`, Ausgabe genau eine Zeile: `uptime_ms = <Zahl>` mit `\r\n` am Ende.

## Vorgaben
- Nur mit `#[cfg(feature = "pilot-diag")]`. Ohne das Feature steht der Befehl weder in der Tabelle noch in `help`, und `uptime_ms` ergibt dieselbe Meldung wie jeder unbekannte Befehl.
- Tabelle bleibt alphabetisch: zwischen `set` und `version`. Beschreibung `firmware time in milliseconds`, Argumente leer.
- Der Wert ist das `now_ms`, mit dem `Port::process` aufgerufen wurde, als `u32`. Dazu bekommt `CliCtx` ein Feld.
- Neue Datei `tests/uptime.rs` mit Tests für beide Fälle (`#[cfg(feature = …)]` und `#[cfg(not(…))]`): Werte 0, 1234 und `u32::MAX`; Zeile in `help`; ohne Feature keine Zeile in `help` und Fehlermeldung.
- `cli_commands_are_sorted_and_complete` in `tests/port.rs` prüft die genaue Befehlsliste. Mit dem Feature erwartet er zusätzlich `uptime_ms`, ohne bleibt die Liste gleich. Sonst wird an `tests/port.rs` nichts geändert.

## Nicht im Umfang
- Andere Diagnosebefehle

## Fertig wenn
- Beide Tests bestanden
