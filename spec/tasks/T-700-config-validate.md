+++
id = "T-700"
title = "Konfiguration prüfen: Regler, Mischer, Raten, Akku"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SET-001"]
targets = []
paths = ["crates/bf-config/src/validate.rs", "crates/bf-config/tests/validate.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-config/src/gen_pg.rs:840-1008",
  "crates/bf-config/src/gen_pg.rs:470-484",
  "crates/bf-config/src/gen_pg.rs:502-512",
  "ref/betaflight/src/main/config/config.c:196-232",
  "ref/betaflight/src/main/config/config.c:285-330",
  "ref/betaflight/src/main/config/config.c:592-618",
  "crates/bf-config/src/gen_tables.rs:285-319",
  "ref/betaflight/src/main/fc/controlrate_profile.h:28-60",
]

[[test]]
id = "T-700-1"
level = "host"
command = 'cargo test -p bf-config --test validate'
measure = '300 Konfigurationen gegen C, Grenzwerte, zufällige Bytes'
expect = 'gleich, kein Panic'
verifies = ["REQ-SET-001"]
+++

# Konfiguration prüfen: Regler, Mischer, Raten, Akku

## Ziel
Der Teil von `validateAndFixConfig`, der Mischer, Reglerprofile, Raten und Akkuprofile berichtigt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn validate_mixer(cfg: &mut Config);
pub fn validate_pid_profiles(cfg: &mut Config);
pub fn validate_rates(cfg: &mut Config);
pub fn validate_battery_profiles(cfg: &mut Config);
```

## Vorgaben
- Konstanten: `LPF_MAX_HZ` 1000, `MOTOR_OUTPUT_LIMIT_PERCENT_MIN/MAX` 1/100, `MAX_AUTO_DETECT_CELL_COUNT` 8, `AUTO_PROFILE_CELL_COUNT_STAY` 0, `…_CHANGE` -1, `VOLTAGE_METER_ADC` 1, Zellen 330/430/350/410 (0,01 V), `BATTERY_FORCE_CELL_COUNT_MAX` 24, Warnung über 100 % ergibt 10.
- `adjustFilterLimit(x, y)`: grösser als 1000 ergibt `y`.
- `ratesSettingLimits` steht in `controlrate_profile.c`: BETAFLIGHT {255, 100, 100}, RACEFLIGHT {200, 255, 100}, KISS {255, 99, 100}, ACTUAL {200, 200, 100}, QUICK {255, 200, 100} für {rc_rate, srate, expo}. `rates_type` über 4 kommt nur bei beschädigten Daten vor: dann ACTUAL (3) setzen; dieser Fall ist vom Vergleich ausgenommen.
- `rcRates` ist mindestens 1, C erlaubt 0: `C-FIX(F-017)`; der Test rechnet das beim Vergleich heraus.
- Mischer: Betriebsart mit Motorenzahl aber ohne Motorliste wird CUSTOM (23). Servoregeln gibt es im Port noch nicht: Den Teil mit `servoMixers` weglassen und kommentieren. `MIXERS` ist mit der Betriebsart als Index angelegt; Index über 27 ergibt QUADX (3).
- Gerechnet wird nur über `cfg.get_mut::<…>()`. Kein Panic bei beliebigen Bytes in der Konfiguration: Test mit 2000 zufällig gefüllten Gruppen (Funktion läuft durch, zweiter Lauf ändert nichts mehr).
- Test gegen C: zufällige Werte in genau den behandelten Feldern, gültig und ungültig gemischt, 300 Konfigurationen mit je neuem `Fc`; `fc.boot(&cfg)`, danach die behandelten Felder mit den Bytes von `fc.pg(…)` vergleichen. Die Funktion zum Lesen steht in `crates/bf-oracle-fc/src/lib.rs` (`pg`). Das Orakel ist mit `fc.boot` durch die **ganze** Prüfung gegangen; nur die Felder dieser Aufgabe zählen.

## Nicht im Umfang
- Funktionen des Empfängers (T-702), Gyro (T-705)

## Fertig wenn
- Alle Tests bestanden
