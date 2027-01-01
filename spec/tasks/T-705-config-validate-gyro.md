+++
id = "T-705"
title = "Konfiguration prüfen: Gyrofilter, Reglertakt, Motorprotokoll"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SET-001"]
targets = []
paths = ["crates/bf-config/src/validate_gyro.rs", "crates/bf-config/tests/validate_gyro.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-config/src/gen_pg.rs:554-580",
  "crates/bf-config/src/gen_pg.rs:2055-2061",
  "crates/bf-config/src/gen_pg.rs:86-106",
  "crates/bf-config/src/gen_pg.rs:1413-1430",
  "ref/betaflight/src/main/config/config.c:332-345",
  "ref/betaflight/src/main/config/config.c:546-565",
  "ref/betaflight/src/main/config/config.c:639-757",
]

[[test]]
id = "T-705-1"
level = "host"
command = 'cargo test -p bf-config --test validate_gyro'
measure = '300 Konfigurationen gegen C, Grenzwerte, zufällige Bytes'
expect = 'gleich, kein Panic'
verifies = ["REQ-SET-001"]
+++

# Konfiguration prüfen: Gyrofilter, Reglertakt, Motorprotokoll

## Ziel
Berichtigt Gyrofilter und wählt den Reglertakt so, dass das Motorprotokoll mitkommt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// `gyro_rate_hz` 0: noch kein Sensor erkannt, dann entfällt die Prüfung des Takts
pub fn validate_gyro(cfg: &mut Config, gyro_rate_hz: u32);
/// Motorprotokoll und Pieper-/Telemetriefolgen aus validateAndFixConfig. `n_channel`: ein Motorpin liegt auf einem N-Kanal
pub fn validate_motor(cfg: &mut Config, n_channel: bool);
pub fn is_dshot(protocol: u8) -> bool;
```

## Vorgaben
- Protokolle: PWM 0, ONESHOT125 1, ONESHOT42 2, MULTISHOT 3, BRUSHED 4, DSHOT150 5, DSHOT300 6, DSHOT600 7, PROSHOT1000 8, DISABLED 9. `BRUSHLESS_MOTORS_PWM_RATE` 480.
- `USE_PID_DENOM_CHECK` gilt auf dem F405, `USE_PID_DENOM_OVERCLOCK_LEVEL` nicht: DSHOT600 mit Rückkanal wird DSHOT300.
- Rechnung in `f32` und in der Reihenfolge von C; `minPidProcessDenom` ist `u8` (abschneiden, dann aufrunden).
- `cfg.count::<…>()` liefert die Anzahl der Profile. Ungültige Profilnummern ergeben 0.
- `useDshotTelemetry` fällt weg, wenn kein DShot, oder Bitbang aus (0) und zugleich Burst an (1) oder N-Kanal.
- Im Orakel ist `gyro.sampleRateHz` 8000. `USE_PID_DENOM_CHECK` und die Prüfung des N-Kanals können dort fehlen: Stimmt der Vergleich für DSHOT600 mit Rückkanal nicht, diesen Fall mit eigenen Zahlen prüfen (8 kHz ergibt DSHOT300 und Teiler 2) und im Test kommentieren.
- Gerechnet wird nur über `cfg.get_mut::<…>()`. Kein Panic bei beliebigen Bytes in der Konfiguration: Test mit 2000 zufällig gefüllten Gruppen (Funktion läuft durch, zweiter Lauf ändert nichts mehr).
- Test gegen C: zufällige Werte in genau den behandelten Feldern, gültig und ungültig gemischt, 300 Konfigurationen mit je neuem `Fc`; `fc.boot(&cfg)`, danach die behandelten Felder mit den Bytes von `fc.pg(…)` vergleichen. Die Funktion zum Lesen steht in `crates/bf-oracle-fc/src/lib.rs` (`pg`). Das Orakel ist mit `fc.boot` durch die **ganze** Prüfung gegangen; nur die Felder dieser Aufgabe zählen.

## Nicht im Umfang
- Erkennung des Sensors

## Fertig wenn
- Alle Tests bestanden
