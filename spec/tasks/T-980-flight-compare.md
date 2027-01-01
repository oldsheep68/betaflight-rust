+++
id = "T-980"
title = "Vergleichsflüge gegen das C-Original"
status = "done"
layer = "system"
depends = ["T-970"]
requirements = ["REQ-PID-001", "REQ-FS-001"]
targets = []
paths = ["crates/bf-core/tests/flight_compare.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-core/src/flight.rs:pub",
  "crates/bf-oracle-fc/src/flight.rs:80-115",
  "crates/bf-oracle-fc/src/lib.rs:200-275",
  "crates/bf-sensors/src/gyro.rs:1-60",
]

[[test]]
id = "T-980-1"
level = "host"
command = 'cargo test -p bf-core --test flight_compare'
measure = 'sechs Flüge zu 20 s mit 8 kHz: Motorwerte, Lage, Sollrate, Sperren in jedem Reglertakt'
expect = 'höchstens 1e-4 relative Abweichung, Zustände gleich'
verifies = ["REQ-PID-001", "REQ-FS-001"]
+++

# Vergleichsflüge gegen das C-Original

## Ziel
Dieselben Sensor- und Funkdaten gehen durch Original und Port. Beide müssen dieselben Motorwerte liefern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
struct Pair { c: Fc, rust: Flight, cfg: Config }
impl Pair { fn new(edit: impl Fn(&mut Config)) -> Self; fn step(&mut self, gyro: [i16; 3], acc: [i16; 3], frame: Option<&[u16; 16]>); fn compare(&self) -> f32; }
```

## Vorgaben
- Die Gyrowerte für Rust nach der Filterung aus C nehmen (`gyro.gyroADCf[i]`, `gyroFilteredDownsampled`), damit nur der Flugregler geprüft wird. Beschleunigung: `acc.accADC.v[i]`.
- Ablauf je 125 µs wie `Fc::fly`; Reihenfolge und Zeitpunkte der Rust-Schritte genau gleich (Empfänger, Lage, Failsafe).
- Konfiguration nach `fc.boot` aus C zurücklesen, weil C sie prüft und ändert.
- Flüge: 1 Schweben in Acro mit Knüppelbewegung, 2 ANGLE, 3 HORIZON mit Rollen, 4 Verbindungsverlust im Flug mit DROP, 5 Verbindungsverlust mit Landen und Rückkehr, 6 Airmode, Gas auf 0 und zurück.
- Bewegung: einfaches Modell, in dem die Drehrate den Motorwerten **von C** folgt, dazu Rauschen aus `Rng`. Beide Seiten bekommen dieselben Werte.
- Vergleich je Reglertakt: vier Motorwerte, `attitude`, `setpointRate`, `armingFlags`, `armingDisableFlags`, `flightModeFlags`, Failsafe-Phase. Bei Abweichung Zeitpunkt, Grösse und beide Werte ausgeben.
- Der Test zeigt vorher, dass etwas geschieht: Motorwerte über 200 Punkte Unterschied, Failsafe-Phase gewechselt, Lage über 20° bewegt.
- Laufzeit unter 60 s im Testprofil; sonst Flüge kürzen, nicht den Vergleich ausdünnen.
- Wird die Grenze nicht erreicht, ist der Fehler im jeweiligen Modul: Aufgabe mit Befund beenden, Grenzwert nicht ändern.

## Nicht im Umfang
- Änderungen an den Modulen

## Fertig wenn
- Alle Tests bestanden
