+++
id = "T-1352"
title = "OSD: Startbild, ARMED und Statistik anzeigen"
status = "done"
layer = "core"
depends = ["T-1346", "T-1350"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/session.rs", "crates/bf-io/tests/osd_session.rs"]
context = [
  "ref/betaflight/src/main/osd/osd.c:502-517",
  "ref/betaflight/src/main/osd/osd.c:519-570",
  "ref/betaflight/src/main/osd/osd.c:1110-1180",
  "ref/betaflight/src/main/osd/osd.c:1180-1231",
  "ref/betaflight/src/main/osd/osd.c:1233-1256",
  "ref/betaflight/src/main/osd/osd.c:1261-1336",
  "ref/betaflight/src/main/osd/osd.c:1338-1364",
  "ref/betaflight/src/main/osd/osd.c:1366-1376",
  "crates/bf-io/src/osd/mod.rs:384-422",
  "spec/tasks/T-1350-osd-stats.md:45-81~",
  "crates/bf-io/tests/common/osd.rs:392-451",
]

[[test]]
id = "T-1352-1"
level = "host"
command = 'cargo test -p bf-io --test osd_session'
measure = 'Bildschirm, Aufrufe und Zustand gleich C über 500 Flüge'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Startbild, ARMED und Statistik anzeigen

## Ziel
Alles, was das OSD ausser den Elementen zeigt: Startbild mit Logo, `ARMED` beim Scharfschalten, Statistik nach dem Flug. Dazu die Zeiten, die einige Elemente anzeigen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.
Fertig sind auch `format` (T-1330), `labels::clock` (T-1340) und `render::Renderer` (T-1346).

## Schnittstelle
```rust
pub struct Session { … }
impl Session {
    /// `armed`: Zustand beim Start
    pub fn new(armed: bool) -> Self;
    /// Logo, Version, Hilfe zum Menü, Datum; danach 4 s Pause. Das Laden der Elemente macht der Aufrufer. C: osdCompleteInitialization
    pub fn start_screen(&mut self, screen: &mut dyn Display, input: &Input, version: &str, now_us: u32);
    /// `true`: Die Statistik muss neu gezeichnet werden. C: osdProcessStats1
    pub fn step1(&mut self, screen: &mut dyn Display, positions: &[u16; item::COUNT], input: &Input, totals: &Totals, now_us: u32) -> bool;
    /// Ein Teilschritt; `true`: fertig. C: osdRefreshStats
    pub fn refresh(&mut self, screen: &mut dyn Display, input: &Input, totals: &Totals) -> bool;
    /// `true`: Die Pause ist gerade zu Ende, die Laufzeit dieses Schritts zählt nicht. C: osdProcessStats2
    pub fn step2(&mut self, screen: &mut dyn Display, input: &Input, now_us: u32) -> bool;
    /// C: osdProcessStats3
    pub fn step3(&mut self, positions: &[u16; item::COUNT], input: &Input, totals: &Totals);
    /// Pause läuft, Elemente werden nicht gezeichnet. C: resumeRefreshAt != 0
    pub fn paused(&self) -> bool;
    /// C: osdSuppressStats
    pub fn suppress_stats(&mut self, flag: bool);
    pub fn stats(&self) -> &Stats;
    /// Trägt `fly_time_us`, `launch_time_us`, `armed_time_us`, `g_force`, `aux_value` ein
    pub fn export(&self, values: &mut Values);
}
```

## Vorgaben
- `screen` ist `osdDisplayPort`, `displayWrite` ist `write` mit Stufe 0. Koordinaten rechnen in `u8` mit Überlauf wie in C. Eine eigene Hintergrundebene gibt es nicht.
- Sichtbar ist ein Element, wenn das Bit des gewählten Profils (`values.osd_profile`, ab 1) in seiner Lage gesetzt ist, wie in `render`.
- Kanäle: `IS_HI(THROTTLE)` ist `input.channel(3) > 0.5`, `IS_HI(PITCH)` `input.channel(1) > 0.5`. Schalter aus `boxId_e`: `BOXOSD` ist 18, `BOXCRASHFLIP` 31, Abfrage mit `input.data.active(nummer)`.
- `ARMING_DISABLED_RUNAWAY_TAKEOFF` ist `1 << 5`, `ARMING_DISABLED_CRASH_DETECTED` `1 << 6`.
- `osdLaunchTime`: `values.launch_control`; `isCrashFlipModeActive`: `values.crash_flip`; `failsafeIsActive`: `data.failsafe_active`.
- `CRASHFLIP_WARNING` ist `">CRASH FLIP<"`. Texte der Hilfe: `"MENU:THR MID"`, `"+ YAW LEFT"`, `"+ PITCH UP"`.
- Die Pause endet, wenn `now_us - ende` mit Vorzeichen nicht negativ ist. Ein Ende von genau 0 heisst in C „keine Pause“; hier `Option<u32>`.
- `C-FIX(F-082)`: `osdAuxRefreshTimeUs` und `osdStatsRefreshTimeUs` über `now_us.wrapping_sub(…) as i32` vergleichen; ein erster Aufruf ist immer fällig. `scaleRangef` und `constrainf` stehen in `bf_common::maths`.
- `C-FIX(F-080)`: Datum im Startbild mit `labels::clock(…, 0)`.
- Logo: 4 Zeilen zu 24 Zeichen ab `SYM_LOGO_START` bis `SYM_END_OF_FONT`, jedes Zeichen ein eigener `write`; vorher `screen.logo()` fragen.

## Tests
Beginn wie in den übrigen OSD-Tests (`mod common;`, `use common::osd::*;`, `boot_osd`, `random_scene`, `osd_input`, `random_totals`). C-Seite: `osdProcessStats1(u32) -> bool` global, `osd.c:osdProcessStats2`, `osd.c:osdProcessStats3`, `osd.c:osdRefreshStats`, `osd.c:osdCompleteInitialization` und `osdSuppressStats(bool)` über `fc.func` und `fc.call`. `TestScreen` gegen `c_cells` und `take_calls`. Pause in C: `resumeRefreshAt` (u32).
- Startbild; die Version aus C steht in Zeile 10 ab Spalte 26
- 500 Abläufe mit je 60 Schritten: scharf und unscharf (Bit 0 in `arming_flags`), Zeitsprünge von 1 ms bis 2 s, zufällige Schalter, Gas, `logo_on_arming` 0..2, Statistik mit zufälligen `enabled_stats` (höchstens 18 Zeilen und auch mehr als 20); nach jedem Schritt Rückgabewerte, Zellen, Aufrufe und die fünf Werte aus `export` gegen `bf_osd_read` vergleichen
- gesperrter Bildschirm: `displayGrab(bf_screen_port())` und `displayRelease`
- Zeiten nicht über den Überlauf legen; der Überlauf (F-082) nur in Rust
- Strom unter 327 A, Entfernung unter 32768 m

## Nicht im Umfang
- Zustandsautomat (T-1356), Seite vor dem Start (T-1354)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
