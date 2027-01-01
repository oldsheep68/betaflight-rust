+++
id = "T-710"
title = "Ersteinrichtung: Laden, Prüfen, Zurücksetzen, Speichern"
status = "done"
layer = "core"
depends = ["T-700", "T-702", "T-705", "T-712"]
requirements = ["REQ-SET-001", "REQ-CFG-004"]
targets = []
paths = ["crates/bf-config/src/setup.rs", "crates/bf-config/tests/setup.rs", "crates/bf-core/src/app.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-config/src/gen_pg.rs:1413-1430",
  "crates/bf-config/src/eeprom.rs:28-66",
  "crates/bf-config/src/eeprom.rs:300-330",
  "crates/bf-config/src/pg.rs:180-255",
  "crates/bf-config/src/validate.rs:1-40~",
  "crates/bf-config/src/validate_rx.rs:1-40~",
  "crates/bf-config/src/validate_gyro.rs:1-40~",
  "crates/bf-config/src/simplified.rs:1-40~",
  "ref/betaflight/src/main/config/config.c:777-850",
  "crates/bf-core/src/app.rs:100-184",
  "ref/betaflight/src/main/config/config.c:759-774",
]

[[test]]
id = "T-710-1"
level = "host"
command = 'cargo test -p bf-config --test setup'
measure = 'Laden, beschädigtes Abbild, Zurücksetzen, Speichern, Zustand der Einrichtung'
expect = 'wie beschrieben'
verifies = ["REQ-SET-001", "REQ-CFG-004"]

[[test]]
id = "T-710-2"
level = "host"
command = 'cargo test -p bf-core'
measure = 'alle Tests von bf-core'
expect = 'weiterhin bestanden'
verifies = ["REQ-SET-001"]
+++

# Ersteinrichtung: Laden, Prüfen, Zurücksetzen, Speichern

## Ziel
Ab jetzt verhält sich der Port beim ersten Start und beim Speichern wie das Original: Werte werden geprüft und der Zustand „eingerichtet" bleibt erhalten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] #[repr(u8)]
pub enum ResetReason { None, Empty, Corrupt, Version, PgMissing, PgVersion, Board, Cli, Msp, Button, Serial, PgSize }
/// ganze Prüfung in der Reihenfolge von C, ein Durchlauf
pub fn validate_all(cfg: &mut Config, gyro_rate_hz: u32);
/// nach dem Einschalten: Abbild laden, prüfen. `true`: Abbild war gültig
pub fn start(cfg: &mut Config, image: &[u8], gyro_rate_hz: u32) -> bool;
/// `resetConfig` und Grund eintragen
pub fn reset(cfg: &mut Config, reason: ResetReason, detail: u16);
/// `writeEEPROM` ohne das Schreiben: prüfen und als eingerichtet markieren
pub fn prepare_save(cfg: &mut Config, gyro_rate_hz: u32);
/// `writeUnmodifiedConfigToEEPROM` ohne das Schreiben: nur prüfen
pub fn prepare_save_unmodified(cfg: &mut Config, gyro_rate_hz: u32);
```

## Vorgaben
- Reihenfolge in `validate_all`: Mischer, Empfänger, Reglerprofile, Motor, Gyro, Features, Schalter, Ausgabegeräte, Raten, Akkuprofile, Blackbox. Die Umordnung der Motoren (`motorOutputReordering`) prüft hier eine kleine eigene Schleife: Die Liste muss jede Nummer 0..=7 genau einmal enthalten, sonst 0..=7.
- `acc_calibration`: sind die drei Werte nicht alle 0, wird `calibrationCompleted` 1.
- Ist der Grund bei ungültigem Abbild nicht genauer bekannt: leerer Speicher (0xFF) `Empty`, sonst `Corrupt`; `Invalid` aus `eeprom.rs` benutzen.
- `configurationState`: 0 nie eingerichtet, 1 eingerichtet (`CONFIGURATION_STATE_CONFIGURED`). Nur `prepare_save` setzt ihn.
- In `app.rs` ruft `run_once` vor `eeprom::save` `prepare_save` auf (Gyrorate aus `app.board.gyro_rate_hz`); `app.board.configuration_state` folgt der Konfiguration, damit die App es sieht. Sonst nichts ändern.
- `prepare_save` und `prepare_save_unmodified` rufen `mark_clean` nicht auf, sonst überspringt `eeprom::save` das Schreiben.
- Nach dem Laden bleibt die Konfiguration „unverändert" (`is_dirty` falsch), wenn die Prüfung nichts geändert hat.
- Ein zweiter Lauf darf bei beliebigen Bytes noch etwas ändern (F-022: verknüpfte Schalter rücken nach). Speichern und Laden prüfen in C je einmal, `initPhase3` speichert manchmal noch einmal. Darum im Test nicht `fc.boot`, sondern die Schritte einzeln wie in `crates/bf-config/tests/validate_rx.rs`.
- Test gegen C: für 50 Konfigurationen `validate_all` zweimal und danach alle Gruppen mit den Bytes aus `fc.pg` vergleichen. Unterschiede sind nur in den bekannten Fällen erlaubt (Liste im Test mit Begründung: ADC, Features, Raten 0, Schnittstellen).

## Nicht im Umfang
- Umbau der Firmware `bf-fw-stm32`, serielle Schnittstellen

## Fertig wenn
- Alle Tests bestanden
