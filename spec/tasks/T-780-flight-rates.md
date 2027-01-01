+++
id = "T-780"
title = "Raten und Gaskurve"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RC-001"]
targets = []
paths = ["crates/bf-flight/src/rates.rs", "crates/bf-flight/tests/rates.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/fc/rc.c:165-260",
  "ref/betaflight/src/main/fc/rc.c:786-870",
  "crates/bf-config/src/gen_pg.rs:470-484",
]

[[test]]
id = "T-780-1"
level = "host"
command = 'cargo test -p bf-flight --test rates'
measure = 'fünf Ratenformeln und Gaskurve bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-RC-001"]
+++

# Raten und Gaskurve

## Ziel
Der Knüppelausschlag wird über eine der fünf Ratenformeln zur Drehrate, der Gasknüppel über eine Kurve zum Gas.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const SETPOINT_RATE_LIMIT: f32 = 1998.0;
/// `rates_type`: 0 BETAFLIGHT, 1 RACEFLIGHT, 2 KISS, 3 ACTUAL, 4 QUICK; unbekannt wie 0
pub fn apply_rates(p: &ControlRateProfiles, axis: usize, cmd: f32, cmd_abs: f32) -> f32;
pub struct ThrottleCurve { table: [f32; 12] }
impl ThrottleCurve { pub fn new(p: &ControlRateProfiles) -> Self; pub fn lookup(&self, throttle: f32) -> f32; }
```

## Vorgaben
- `power3(x)` ist `x * x * x`, `power5(x)` ist `x * x * x * x * x`, von links nach rechts gerechnet.
- `constrainf(x, lo, hi)`: zuerst `< lo`, dann `> hi`, sonst `x`. NaN bleibt NaN.
- `QUICK`: `rcRate` und `maxDPS` sind `uint16_t`. `rcRates[axis] == 0` ergibt in C NaN (Fund F-017). Hier dann 0 zurückgeben, Kommentar `C-FIX(F-017)`, eigener Test; diesen Fall vom Vergleich mit C ausnehmen.
- `MAX(0, x)` bei `float`: `if 0.0 > x { 0.0 } else { x }`.
- `axis` ausserhalb 0..2: 0 zurückgeben.
- Tests gegen C: die fünf `static` Funktionen einzeln, je 20000 zufällige Profile und Ausschläge. In C liest die Formel das Profil über `currentControlRateProfile` (Zeiger): die Bytes des Profils dorthin schreiben mit `fc.set_pg(12, …)` (vier Profile) oder `fc.boot` mit passender Konfiguration. Randwerte: Ausschlag −1, 0, 1; `rates` 0 und 255.
- Gaskurve: `initRcProcessing` aufrufen und `lookupThrottleRC` (`[f32; 12]`) vergleichen, für `thrMid8` 0, 1, 50, 99, 100, `thrExpo8` 0, 50, 100, `thrHover8` 0, 50, 100. Danach `rcLookupThrottle(f32) -> f32` für −0,1..1,1.

## Nicht im Umfang
- Anwendung auf die Kanäle (T-785, T-795)

## Fertig wenn
- Alle Tests bestanden
