+++
id = "T-1320"
title = "LED-Kette: Ablauf der Schichten"
status = "done"
layer = "core"
depends = ["T-1314", "T-1316", "T-1318"]
requirements = ["REQ-LED-001"]
targets = []
paths = ["crates/bf-io/src/led/profile.rs", "crates/bf-io/tests/led_profile.rs"]
context = [
  "ref/betaflight/src/main/io/ledstrip.c:91-130",
  "ref/betaflight/src/main/io/ledstrip.c:107-112",
  "ref/betaflight/src/main/io/ledstrip.c:1179-1227",
  "ref/betaflight/src/main/io/ledstrip.c:1251-1304",
  "ref/betaflight/src/main/io/ledstrip.c:1411-1513",
  "crates/bf-io/src/led/mod.rs:202-216",
  "crates/bf-io/src/led/mod.rs:148-149",
  "crates/bf-io/src/led/layout.rs",
  "crates/bf-io/src/led/motion.rs",
  "crates/bf-io/src/led/state.rs",
  "crates/bf-io/tests/common/led.rs:54-153",
  "crates/bf-io/tests/common/led.rs:163-183",
  "crates/bf-io/src/vtx/table.rs:8-50",
]

[[test]]
id = "T-1320-1"
level = "host"
command = 'cargo test -p bf-io --test led_profile'
measure = 'Farben und Rückgabe nach jedem Durchgang gegen C, 60 Sekunden je Kette'
expect = 'gleich'
verifies = ["REQ-LED-001"]
+++

# LED-Kette: Ablauf der Schichten

## Ziel
Ruft die Schichten zur richtigen Zeit in der richtigen Reihenfolge auf. Dazu die zwei einfachen Betriebsarten RACE und BEACON, bei denen alle LED dieselbe Farbe haben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Das Modul `crates/bf-io/src/led/mod.rs` ist fertig: Typen, Zugriff auf die Einstellungen, Eingaben. Nicht ändern.

## Schnittstelle
```rust
/// C: ledProfileSequence_t
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { /// nichts geändert
    Slow, /// noch nicht fertig, gleich wieder aufrufen
    Fast, /// fertig, übertragen
    Advance }

pub struct StatusProfile { … }   // timerVal, timId, timActive, fixedLayersApplied und die zehn Schichten
impl StatusProfile {
    pub fn new() -> Self;
    /// `expired`: Seit Beginn dieses Aufrufs sind mehr als 20 µs vergangen; wird nach jeder Schicht gefragt.
    /// C: applyStatusProfile
    pub fn apply(&mut self, now_us: u32, strip: &mut Strip, layout: &Layout, input: &LedInput, expired: &mut dyn FnMut() -> bool) -> Step;
}

/// Eingaben der einfachen Betriebsarten
pub struct SimpleInput<'a> {
    pub now_us: u32,
    pub now_ms: u32,
    /// Videosender vorhanden: seine Tabelle
    pub table: Option<&'a VtxTable<'a>>,
    pub vtx: &'a VtxSettingsConfig,
    /// C: IS_RC_MODE_ACTIVE(BOXBEEPERON)
    pub beeper_switch: bool,
}
pub struct SimpleProfile { … }   // colorUpdateTimeUs, previousHsv
impl SimpleProfile {
    pub fn new() -> Self;
    /// `Some`: alle LED bekommen diese Farbe. C: applySimpleProfile
    pub fn apply(&mut self, s: &SimpleInput, input: &LedInput) -> Option<Hsv>;
}
```

## Vorgaben
- Reihenfolge der Schichten wie `timId_e`: Rainbow, Blink, Larson, Ring, Indicator, Vtx, Gps, Battery, Rssi, Warning. Spätere überschreiben frühere.
- `disabledTimerMask`: Schichten für Rainbow, Blink, Larson, Warning, Vtx und Indicator ohne passende LED (`layout.uses`) stellen keinen Zeitpunkt. Gezeichnet werden trotzdem alle zehn, mit `update` aus.
- `delta > MAX_TIMER_DELAY` stellt den Zeitpunkt auf jetzt; `cmpTimeUs` ist die Differenz als `i32`.
- Nach `Fast` geht der nächste Aufruf mit der folgenden Schicht weiter, ohne die Zeitpunkte neu zu prüfen.
- In der Betriebsart STATUS (2) liefert `SimpleProfile` die Farbe schwarz, der Aufrufer ruft es dann nicht auf.
- `millis() % flashPeriod` mit 0 darf nicht zum Panic führen: dann gilt die Farbe als aus.
- `colorUpdateTimeUs = currentTimeUs + 1e6f` rechnet in C in `float` und rundet: genau so nachrechnen, `(now_us as f32 + 1e6) as u32`, `C-COMPAT`.

## Tests
Testdatei beginnt mit `mod common;` und `use common::led::*;`. Start mit `boot_led`, die Kette setzt `set_leds`, Eingaben kommen aus `random_inputs` und gehen mit `apply_led` nach C. `led_strip` in `c_side.rs` zeigt das Zusammenspiel.
- STATUS: 60 Ketten aus `random_leds` mit allen Funktionen und Zusätzen; je 3000 Durchgänge im Abstand von 1 bis 20 ms, neues C je Kette (`boot_led(true, …)`); Eingaben alle 50 Durchgänge neu; Rückgabe (`ledstrip.c:applyStatusProfile`, `extern "C" fn(u32) -> i32`: 0, 1, 2) und alle Farben vergleichen. Die Uhr stellt `fc.set_time`, sie steht während des Aufrufs, `expired` liefert also `false`.
- `Fast`: ohne C. `expired` liefert bei jedem Aufruf `true`; zehn Aufrufe ergeben dieselbe Kette wie ein Aufruf ohne Unterbrechung.
- Zeit läuft über `u32::MAX` hinweg; eine Pause von mehr als 5 s
- RACE und BEACON: `ledstrip_race_color` 0 bis 13, mit und ohne Videosender, Band und Kanal 0 mit freier Frequenz, Failsafe, Pieper, Schalter BEEPERON (Bit 15 in `rcModeActivationMask`); C schreibt mit `setStripColor`, `usedLedCount` muss dafür grösser als 0 sein

## Nicht im Umfang
- `ledStripUpdate` mit Zeitplanung und Übertragung

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
