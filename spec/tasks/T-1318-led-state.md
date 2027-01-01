+++
id = "T-1318"
title = "LED-Kette: Zustand und Warnungen"
status = "done"
layer = "core"
depends = ["T-1310", "T-1312"]
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/state.rs", "crates/bf-io/tests/led_state.rs"]
context = [
  "ref/betaflight/src/main/io/ledstrip.c:89-130",
  "ref/betaflight/src/main/io/ledstrip.c:96-101",
  "ref/betaflight/src/main/io/ledstrip.c:742-812",
  "ref/betaflight/src/main/io/ledstrip.c:812-885",
  "ref/betaflight/src/main/io/ledstrip.c:888-989",
  "ref/betaflight/src/main/io/ledstrip.h:58-59",
  "crates/bf-io/src/led/mod.rs:25-29",
  "crates/bf-io/src/led/mod.rs:171-173",
  "crates/bf-io/src/led/mod.rs:191-225",
  "crates/bf-io/src/led/mod.rs:234-237",
  "crates/bf-io/src/led/mod.rs:240-246",
  "crates/bf-io/tests/common/led.rs:54-163",
  "crates/bf-io/tests/common/led.rs:163-183",
]

[[test]]
id = "T-1318-1"
level = "host"
command = 'cargo test -p bf-io --test led_state'
measure = 'alle Farben und Zeitpunkte von fünf Schichten gegen C'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: Zustand und Warnungen

## Ziel
Fünf Schichten, die etwas melden: Warnungen, Videosender, GPS, Akku, Empfang.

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

`Warning` (applyLedWarningLayer), `Vtx` (applyLedVtxLayer), `Gps` (applyLedGpsLayer), `Battery` (applyLedBatteryLayer), `Rssi` (applyLedRssiLayer).

## Vorgaben
- `HZ_TO_US(hz)` ist `(1_000_000 / hz) as i32`; mit einer Kommazahl (2.5) rechnet C in `double`, das Ergebnis ist 400000. `timer` läuft über: `wrapping_add`.
- Zustände werden nur bei `update` weitergezählt, gezeichnet wird immer.
- Masken: `LED_MOV_FUNCTION(fn)` ist `fn << 8`, `LED_MOV_OVERLAY(1 << id)` ist `1 << id << 12`; mit `apply_mask` anwenden. Die Maske für `RSSI` (4) trifft deshalb auch LED mit den Funktionen 5, 6, 7, die für `BATTERY` (3) auch 7: genau so lassen, `C-COMPAT`.
- Warnung: `getBatteryState()` ist `data.battery.state` (0 gut), `voltageMeterSource != NONE` ist `data.battery.voltage_configured`, `isArmingDisabled()` ist `arming_disable_flags != 0`. Reihenfolge der Bits: 0 Schärfen gesperrt, 1 Akku, 2 Failsafe, 3 Crashflip. Leuchtet keine Warnung, gilt der Pieper mit `palette::get(strip.ledstrip_visual_beeper_color)`.
- Videosender: Startwerte `power` 255, `status` 0xFFFF_FFFF, sonst 0. Wo `VtxState` `None` meldet, bleiben `power` und `status` stehen, Band und Kanal gelten als 255. Ohne Videosender (`input.vtx` ist `None`) geschieht nichts, auch `timer` bleibt. Die Prüfsumme `check` ist `u16`.
- Farbe der Frequenz: `super::color::from_vtx_frequency`.
- GPS: `gpsFlashCounter` und `gpsPauseCounter` sind `u8`.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`. Start mit `boot_led`, die Kette setzt `set_leds`, Eingaben kommen aus `random_inputs` und gehen mit `apply_led` nach C. `led_strip` in `c_side.rs` zeigt das Zusammenspiel.
- je Schicht 200 Folgen zu 300 Durchgängen mit neu gestartetem C (`boot_led`), sonst beginnen die statischen Variablen nicht gleich; einmal starten je Schicht genügt, wenn Rust und C danach dieselbe lange Folge durchlaufen
- jeder Durchgang: `update` meist an, `timer` zufällig, Eingaben alle 5 Durchgänge neu, Kette alle 100 neu; vorher beide Ketten mit `random_strip` füllen; danach alle Farben und den neuen Zeitpunkt vergleichen (`c_layer`)
- Warnung: jede Ursache einzeln und mehrere zugleich, mindestens 64 Durchgänge mit denselben Eingaben, mit und ohne Pieper
- Videosender: `boot_led(true, …)`. Den Zustand des Tramp-Geräts direkt setzen: `trampStatus` (`i32`, 0 bis 4), `trampRFFreqMin`, `trampCurFreq`, `trampCurPitMode`, `trampConfFreq`, `trampConfPower`; fehlt eines dieser Symbole, die Namen in `ref/betaflight/src/main/io/vtx_tramp.c` nachsehen. Danach `c_vtx_state` abfragen und an Rust geben. Mindestens einmal muss `frequency` ungleich 0 sein, einmal der Pit-Modus an, einmal `None`.
- GPS: 0 bis 20 Satelliten, mit und ohne Fix, mit und ohne Sensor

## Nicht im Umfang
- Bewegte Muster (T-1316)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
