+++
id = "T-210"
title = "CLI: dump, diff, version, save, exit, bl"
status = "done"
layer = "core"
depends = ["T-205", "T-150", "T-180"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-cli/src/dump.rs", "crates/bf-cli/tests/dump.rs"]
context = [
  "ref/betaflight/src/main/cli/cli.c:834-845",
  "ref/betaflight/src/main/cli/cli.c:942-983",
  "ref/betaflight/src/main/cli/cli.c:4466-4510",
  "ref/betaflight/src/main/cli/cli.c:5050-5125",
  "ref/betaflight/src/main/cli/cli.c:5201-5215",
  "ref/betaflight/src/main/cli/cli.c:6811-6870",
  "ref/betaflight/src/main/cli/cli.c:8475-8525",
  "ref/betaflight/src/main/cli/cli.c:8618-8692",
]

[[test]]
id = "T-210-T1"
level = "host"
command = 'cargo test -p bf-cli --test dump'
measure = 'set-Zeilen von dump nach reset_all; diff nach einer Änderung'
expect = 'dump enthält jeden Parameter der 49 Gruppen ohne Reset-Funktion genau einmal, in Reihenfolge des Vertrags; diff enthält nur die Änderung; dump all hat Überschriften und Profilwechsel wie contracts/golden/sitl-dump-all.txt'
verifies = ["REQ-CLI-001"]
+++

# CLI: dump, diff, version, save, exit, bl

## Ziel
Die Konfiguration lässt sich als Text sichern; Speichern und Neustart sind bedienbar.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct VersionInfo<'a> { pub target: &'a str, pub board_id: &'a str, pub date: &'a str, pub time: &'a str, pub revision: &'a str }
pub enum Request { None, Save { reboot: bool }, Exit { reboot: bool }, BootloaderRom }
pub fn cmd_dump(cfg: &Config, prof: &Profiles, version: &VersionInfo, out: &mut dyn Out, args: &str);
pub fn cmd_diff(cfg: &Config, prof: &Profiles, version: &VersionInfo, out: &mut dyn Out, args: &str);
pub fn cmd_version(version: &VersionInfo, out: &mut dyn Out);
/// save, exit, bl liefern nur einen Wunsch zurück; ausgeführt wird er in bf-core.
pub fn cmd_save(out: &mut dyn Out, args: &str) -> Request; pub fn cmd_exit(out: &mut dyn Out, args: &str) -> Request; pub fn cmd_bl(out: &mut dyn Out, args: &str) -> Request;
```

## Vorgaben
- Umfang von dump in M1: Versionszeile, Überschriften, Profilwechsel und `set`-Zeilen. Der Abschnitt master enthält auch `Section::Hardware`, `all` alle Profile. Die Betaflight App sichert mit `diff all`.
- `batch start`, `defaults nosave` und `save` erst ausgeben, wenn alle Abschnitte portiert sind: Sonst löscht das Einspielen eines unvollständigen Dumps Einstellungen. Die übrigen Befehle (resource, serial, aux …) folgen mit ihren Modulen.
- Vor den `set`-Zeilen steht eine Kommentarzeile `# rust port: <n> of 98 groups available`, damit niemand einen unvollständigen Dump für vollständig hält.
- Parameter aus `Unported`-Gruppen auslassen.
- `write_value` bekommt den Befehlsnamen: `"dump"` oder `"diff"`.
- `diff`: Bei geladenen Gruppen mit `ResetKind::Function` ist der Standardwert unbekannt; ihre Werte immer ausgeben.

## Nicht im Umfang
- dump der Hardwarebelegung

## Fertig wenn
- Test bestanden
