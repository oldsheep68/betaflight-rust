+++
id = "T-985"
title = "Sicherheit: Motoren aus bei jedem Fehler"
status = "done"
layer = "system"
depends = ["T-970"]
requirements = ["REQ-MOT-002", "REQ-FS-001"]
targets = []
paths = ["crates/bf-core/tests/motor_off.rs", "crates/bf-core/src/flight.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-core/src/flight.rs:pub",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-oracle-fc/src/flight.rs:80-115",
]

[[test]]
id = "T-985-1"
level = "host"
command = 'cargo test -p bf-core --test motor_off'
measure = 'alle Auslöser aus vollem Gas; Zeit bis Ruhewert; 1 Mio. zufällige Schritte'
expect = 'Ruhewert spätestens mit dem Takt wie in C, nie Leistung ohne scharf'
verifies = ["REQ-MOT-002", "REQ-FS-001"]
+++

# Sicherheit: Motoren aus bei jedem Fehler

## Ziel
Ein eigener Test, der nur eine Frage stellt: Stehen die Motoren, wenn sie stehen müssen?

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// true, wenn alle vier Ausgabewerte im Ruhewert sind
fn stopped(m: &[f32; 8], disarm: f32) -> bool;
```

## Vorgaben
- Auslöser aus Schweben bei 60 % Gas: ARM-Schalter aus, Knüppel-Entschärfen, Verbindung weg (DROP, Gas vorher oben und unten), Failsafe-Schalter KILL, Absturzerkennung mit DISARM, Durchgehschutz, `emergency_stop`, NaN in den Gyrowerten.
- Zeit bis zum Stillstand je Auslöser in C und Rust messen; Rust höchstens einen Reglertakt später.
- NaN oder unendlich als Gyro- oder Kanalwert darf nie zu einem NaN als Motorwert führen. C gibt NaN weiter; hier muss die Ausgabe dann Ruhewert sein. Der Schutz fehlt noch und gehört in `crates/bf-core/src/flight.rs`, sonst wird dort nichts geändert:
  - Eingang: Ist einer der drei Gyrowerte eines Reglertakts nicht endlich, gibt dieser Takt sofort den Ruhewert für alle Motoren aus. Kein Filter, kein Regler und kein Integral sieht den Wert. Der nächste gültige Takt läuft normal weiter.
  - Ausgang: Ist ein Motorwert nach dem Mischer nicht endlich, gibt der Takt für alle Motoren den Ruhewert aus und entschärft auf demselben Weg wie `emergency_stop`; danach läuft nichts ohne neues Schärfen an.
  - Markieren mit `C-FIX(F-123)`. Für gültige Werte bleibt jede Ausgabe bitgleich, `flight_compare` muss weiter bestehen.
- `tests/motor_off.rs` enthält schon den Prüfstand und fünf abgeschaltete Tests zu diesem Befund. Einschalten, an den Schutz anpassen und die fehlenden Auslöser ergänzen. `#[ignore]` ist nicht erlaubt.
- Zufallslauf: 1 Mio. Schritte mit zufälligen Kanälen, Aussetzern und Drehraten. In jedem Takt: nicht scharf und kein Crashflip → alle Ruhewert; Werte immer 0 oder 48..=2047.
- Nach dem Verlust und der Rückkehr der Verbindung darf der Kopter nicht von selbst wieder anlaufen: ARM-Schalter bleibt an, 10 s warten.

## Nicht im Umfang
- Abschaltung an der Hardware (Watchdog, Fehlerinterrupt)

## Fertig wenn
- Alle Tests bestanden
