+++
id = "T-635"
title = "CLI: Diagnosebefehl gyro_stats"
status = "done"
layer = "app"
depends = ["T-515"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-core/src/app.rs", "crates/bf-core/src/port.rs", "crates/bf-core/tests/port.rs", "crates/bf-core/tests/gyro_stats.rs"]
context = [
  "crates/bf-core/src/app.rs:95-127",
  "crates/bf-core/src/port.rs:391-554",
  "crates/bf-core/tests/uptime.rs",
]

[[test]]
id = "T-635-T1"
level = "host"
command = 'cargo test -p bf-core --features pilot-diag'
measure = 'Ausgabe Zeile für Zeile, help, vorhandene Tests'
expect = 'alle bestanden'

[[test]]
id = "T-635-T2"
level = "host"
command = 'cargo test -p bf-core && sh hil/sitl_compare.sh cli'
measure = 'ohne Feature kein Unterschied zum C-Original'
expect = 'alle bestanden, abweichend 0'
verifies = ["REQ-CLI-001"]
+++

# CLI: Diagnosebefehl gyro_stats

## Ziel
Der PC kann prüfen, ob der Sensor läuft und ob Messungen verloren gehen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, Default)]
pub struct GyroDiag { pub sensor: &'static str, pub mode: &'static str, pub exti: u32, pub done: u32, pub aborted: u32,
    pub frames: u32, pub min_us: u32, pub max_us: u32, pub dma_us: u32, pub gyro: [i16; 3], pub acc: [i16; 3], pub temp: i16 }
// App: pub gyro_diag: GyroDiag, pub gyro_diag_reset: bool
```
`gyro_stats` gibt genau 12 Zeilen `name = wert` aus, in der Reihenfolge der Felder; Vektoren als `gyro = x,y,z`. Leerer Sensorname: `sensor = NONE`. `gyro_stats reset` setzt `gyro_diag_reset` und gibt `reset = OK` aus.

## Vorgaben
- Muster ist `uptime_ms` (T-435): nur mit `#[cfg(feature = "pilot-diag")]`, auch die Felder in `App`. Zeilenende `\r\n`. Vor `help` in der alphabetischen Tabelle, Beschreibung `gyro read statistics`, Argumente `[reset]`. `COMMANDS` anpassen.
- Andere Argumente: gleiche Fehlermeldung wie bei anderen Befehlen mit falschem Argument (Muster `run_save`/`cmd_save` ansehen).
- Negative Zahlen richtig ausgeben, auch −32768.
- `tests/port.rs`: nur die Befehlsliste für den Fall mit Feature ergänzen.

## Nicht im Umfang
- Füllen der Werte (T-640)

## Fertig wenn
- Alle Tests bestanden
