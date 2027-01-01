+++
id = "T-1316"
title = "LED-Kette: bewegte Muster"
status = "done"
layer = "core"
depends = ["T-1312"]
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/motion.rs", "crates/bf-io/tests/led_motion.rs"]
context = [
  "ref/betaflight/src/main/io/ledstrip.c:89-130",
  "ref/betaflight/src/main/io/ledstrip.c:96-101",
  "ref/betaflight/src/main/io/ledstrip.c:989-1034",
  "ref/betaflight/src/main/io/ledstrip.c:1034-1065",
  "ref/betaflight/src/main/io/ledstrip.c:1067-1095",
  "ref/betaflight/src/main/io/ledstrip.c:1097-1179",
  "crates/bf-io/src/led/mod.rs:25-29",
  "crates/bf-io/src/led/mod.rs:96-148",
  "crates/bf-io/src/led/mod.rs:171-173",
  "crates/bf-io/src/led/mod.rs:202-240",
  "crates/bf-io/src/led/layout.rs",
  "crates/bf-io/tests/common/led.rs:54-163",
]

[[test]]
id = "T-1316-1"
level = "host"
command = 'cargo test -p bf-io --test led_motion'
measure = 'alle Farben und Zeitpunkte von fünf Schichten gegen C'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: bewegte Muster

## Ziel
Fünf Schichten über den Grundfarben: Regenbogen, Blinken, Lauflicht, Richtungsanzeige, drehender Ring.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Modul `crates/bf-io/src/led/mod.rs` ist fertig: Typen, Zugriff auf die Einstellungen, Eingaben. Nicht ändern.

## Schnittstelle
Jede Schicht hat dieselbe Schnittstelle:
```rust
#[derive(Default)] // oder ein eigenes `new`, wo C nicht bei 0 beginnt
pub struct NAME { … }   // die statischen Variablen der C-Funktion
impl NAME {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    pub fn apply(&mut self, update: bool, timer: &mut u32, strip: &mut Strip, layout: &Layout, input: &LedInput);
}
```

`Rainbow` (applyRainbowLayer), `Larson` (applyLarsonScannerLayer), `Blink` (applyLedBlinkLayer), `Indicator` (applyLedIndicatorLayer), `Ring` (applyLedThrustRingLayer).

## Vorgaben
- `HZ_TO_US(hz)` ist `(1_000_000 / hz) as i32`; mit einer Kommazahl (2.5) rechnet C in `double`, das Ergebnis ist 400000. `timer` läuft über: `wrapping_add`.
- Zustände werden nur bei `update` weitergezählt, gezeichnet wird immer.
- Regenbogen: `offset` läuft in C über. In Rust nach jedem Schritt modulo 21600 (360 mal 60) nehmen, die Farben bleiben gleich: `C-FIX(F-074)`. `rainbowLedIndex` ist `u8`.
- Lauflicht: `currentBrightness` ist `u8` und läuft über, `currentIndex` und `direction` sind `i8`; Start 0, 0, 1. Die Helligkeit wird beim Schreiben auf `u8` abgeschnitten.
- Ring: `rotationPhase` ist `u8`; `ring_seq_len` ist nie 0, trotzdem ohne Panic rechnen. Gas ist Kanal 3.
- Richtungsanzeige: `45 * (deflection - 0.05) / (1.0 - 0.05)` in `f32`, dann nach `int` abschneiden. Mit Knüppeln in der Mitte wird der Wert negativ.
- Blinken: Muster 0x8005, Start 0.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`. Start mit `boot_led`, die Kette setzt `set_leds`, Eingaben kommen aus `random_inputs` und gehen mit `apply_led` nach C. `led_strip` in `c_side.rs` zeigt das Zusammenspiel.
- je Schicht 200 Folgen zu 300 Durchgängen mit neu gestartetem C (`boot_led`), sonst beginnen die statischen Variablen nicht gleich; einmal starten je Schicht genügt, wenn Rust und C danach dieselbe lange Folge durchlaufen
- jeder Durchgang: `update` meist an, `timer` zufällig, Eingaben alle 5 Durchgänge neu, Kette alle 100 neu; vorher beide Ketten mit `random_strip` füllen; danach alle Farben und den neuen Zeitpunkt vergleichen (`c_layer`)
- Lauflicht: 5000 Schritte mit 1, 2, 5 und 32 LED
- Regenbogen: `ledstrip_rainbow_delta` und `ledstrip_rainbow_freq` mit Grenzwerten (0, 359, 1, 2000) beim Start setzen; dazu 100000 Schritte ohne C, der Farbton bleibt unter 360

## Nicht im Umfang
- Warnung, Videosender, GPS, Akku, Empfang (T-1318)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
