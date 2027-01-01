+++
id = "T-1384"
title = "Flugzähler und Gasstatistik"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-STAT-001"]
targets = []
paths = ["crates/bf-io/src/flight_stats.rs", "crates/bf-io/tests/flight_stats.rs"]
context = [
  "ref/betaflight/src/main/fc/stats.c:45-122",
  "ref/betaflight/src/main/rx/rc_stats.c:36-94",
  "ref/betaflight/src/main/fc/dispatch.c:45-77",
  "crates/bf-config/src/gen_pg.rs:2247-2256",
  "crates/bf-io/tests/c_side.rs:19-22",
  "crates/bf-io/tests/common/mod.rs:59-74",
]

[[test]]
id = "T-1384-1"
level = "host"
command = 'cargo test -p bf-io --test flight_stats'
measure = 'Zähler, Speicherzeitpunkt und Gasstatistik gegen stats.c und rc_stats.c über 2000 zufällige Flüge'
expect = 'gleich, ausser bei F-083'
verifies = ["REQ-STAT-001"]
+++

# Flugzähler und Gasstatistik

## Ziel
Flüge, Flugzeit und Strecke zählen, nach dem Entschärfen zur richtigen Zeit speichern lassen und das Gas auswerten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Was `PersistentStats::poll` verlangt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsAction { None, /// writeEEPROM und danach BEEPER_DISARMING
    Save }
/// C: fc/stats.c mit dem einen Eintrag aus fc/dispatch.c
#[derive(Default)]
pub struct PersistentStats { … }
impl PersistentStats {
    pub fn on_arm(&mut self, now_ms: u32, distance_cm: u32);
    pub fn on_disarm(&mut self, cfg: &mut StatsConfig, now_us: u32, now_ms: u32, distance_cm: u32, mah_drawn: i32);
    /// In jedem Durchlauf. C: dispatchProcess und writeStats
    pub fn poll(&mut self, now_us: u32, armed: bool, config_dirty: bool, gyro: &[f32; 3], cfg: &StatsConfig) -> StatsAction;
}
/// C: rx/rc_stats.c
#[derive(Default)]
pub struct ThrottleStats { … }
impl ThrottleStats {
    pub fn on_arm(&mut self);                                    // C: NotifyRcStatsArming
    pub fn update(&mut self, now_us: u32, throttle_percent: i8, armed: bool, crash_flip: bool);
    pub fn full_throttle_count(&self) -> u32;
    pub fn full_throttle_us(&self) -> u32;
    pub fn average(&self) -> i8;                                 // C: RcStatsGetAverageThrottle
}
```

## Vorgaben
- `on_disarm` merkt `now_us + 500_000` vor, wenn noch nichts vorgemerkt ist; ist schon etwas vorgemerkt, bleibt der alte Zeitpunkt. Fällig ist es, sobald `now_us.wrapping_sub(faellig) as i32 >= 0`.
- `writeStats` genau lesen: Ist beim Fälligwerden wieder scharf, geschieht nichts, aber `saveRequired` bleibt stehen. Ist die Konfiguration verändert und nicht gespeichert, verfällt das Speichern. Bewegt sich das Fluggerät, wird erneut 500 ms gewartet.
- Alle Zähler laufen wie in C über (`wrapping_add`), keine Panic.
- `// C-FIX(F-083)`: Summe des Gases mit Vorzeichen (`i32`); ohne negative Werte gleich wie C.
- `average` ohne einen einzigen Messwert liefert 0, wie die Umwandlung von NaN auf dem Chip.

## Tests
`crates/bf-io/tests/c_side.rs` zeigt den Start von C. `micros()` und `millis()` stellt `fc.set_time`.
- C-Funktionen: `statsOnArm`, `statsOnDisarm`, `dispatchProcess(uint32_t)`, `rcStatsUpdate(uint32_t)`, `NotifyRcStatsArming`, `RcStatsGet…`
- C-Werte: `GPS_distanceFlownInCm`, `armingFlags`, `"stats.c:saveRequired"`, Konfiguration über `fc.pg`; gespeichert wurde, wenn `writeStatsEntry` nicht mehr in der Warteschlange ist und `saveRequired` 0 ist. Findet sich ein Name nicht, mit `grep` in `crates/bf-oracle-fc` nach dem Weg suchen und im Test beschreiben
- `statsConfig` in C ist die Parametergruppe, deren Nummer `Pg::PGN` von `StatsConfig` nennt
- 2000 zufällige Flüge: Dauer 0 bis 300 s, `stats_min_armed_time_s` -1, 0, 10 und 127, Grenze für die Bewegung 0, 10 und 100, Drehrate knapp darunter und darüber, erneutes Schärfen innert 500 ms, veränderte Konfiguration
- Gas: `calculateThrottlePercent` in C aufrufen und den Wert an Rust übergeben; Folgen um 14, 15, 99 und 100 Prozent, Überlauf der Uhr
- F-083: negative Werte nur gegen die eigene Rechnung prüfen

## Nicht im Umfang
- Anzeige im OSD, `calculateThrottlePercent` selbst, das Schreiben in den Flash

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
