+++
id = "T-1356"
title = "OSD: Ablauf über die Bilder"
status = "done"
layer = "core"
depends = ["T-1352", "T-1354"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/run.rs", "crates/bf-io/tests/osd_run.rs"]
context = [
  "ref/betaflight/src/main/osd/osd.c:1403-1432",
  "ref/betaflight/src/main/osd/osd.c:1435-1691",
  "crates/bf-io/src/osd/mod.rs:384-422",
  "crates/bf-io/tests/common/osd.rs:414-466",
  "crates/bf-io/tests/common/osd.rs:392-407",
]

[[test]]
id = "T-1356-1"
level = "host"
command = 'cargo test -p bf-io --test osd_run'
measure = 'Bildschirm, Aufrufe, Zustand und Zeitvorgaben gleich C über 20000 Schritte'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Ablauf über die Bilder

## Ziel
Der Zustandsautomat des OSD: Jeder Aufruf erledigt ein kleines Stück, damit die Lageregelung nie lange wartet.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.
Fertig sind auch `format` (T-1330), `labels::clock` (T-1340) und `render::Renderer` (T-1346).
Fertig sind ausserdem `session::Session` (T-1352) und `prearm::Prearm` (T-1354). Ihre Schnittstellen vor Beginn in `crates/bf-io/src/osd/` nachlesen, ebenso `render::Renderer`.

## Schnittstelle
```rust
/// C: osdState_e, gleiche Reihenfolge ab 0
#[repr(u8)] #[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State { Init, Idle, Check, Stats1, RefreshStats, Stats2, Stats3, Alarms, Prearm, Canvas, Draw, Display, Heartbeat, Commit, Transfer }
/// Vorgaben für die Aufgabenplanung nach einem Schritt
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Erwartete Dauer des nächsten Schritts in µs; `None`: unverändert. C: schedulerSetNextStateTime
    pub next_us: Option<i32>,
    /// C: schedulerIgnoreTaskExecRate, schedulerIgnoreTaskExecTime
    pub ignore_rate: bool,
    pub ignore_time: bool,
}
/// Was ein Schritt braucht
pub struct Frame<'a> {
    pub input: &'a Input<'a>,
    pub totals: &'a Totals,
    pub limits: &'a Limits,
    pub positions: &'a [u16; item::COUNT],
    pub version: &'a str,
}
pub struct Osd { pub session: Session, … }
impl Osd {
    pub fn new(armed: bool, framerate_hz: u16) -> Self;
    pub fn state(&self) -> State;
    /// Gibt es etwas zu tun? C: osdUpdateCheck
    pub fn due(&mut self, screen: &dyn Display, framerate_hz: u16, now_us: u32) -> bool;
    /// Ein Schritt; `micros` liest die Uhr. C: osdUpdate
    pub fn update(&mut self, screen: &mut dyn Display, frame: &Frame, now_us: u32, micros: &dyn Fn() -> u32) -> Plan;
    /// `true` seit der letzten Abfrage: sichtbaren Pieper ausschalten (aus `Renderer`)
    pub fn take_beeper_shown(&mut self) -> bool;
}
```

## Vorgaben
- Die `enum` in C hat die Reihenfolge `INIT, IDLE, CHECK, PROCESS_STATS1, REFRESH_STATS, PROCESS_STATS2, PROCESS_STATS3, UPDATE_ALARMS, REFRESH_PREARM, UPDATE_CANVAS, DRAW_ELEMENT, DISPLAY_ELEMENT, UPDATE_HEARTBEAT, COMMIT, TRANSFER`.
- `framerate_hz` 0 darf nicht abbrechen (wie 1). `osdUpdateDueUs == 0` heisst in C „noch kein Termin“.
- Nach langer Pause höchstens so oft weiterzählen, dass der Termin in der Zukunft liegt; rechnen statt schleifen, gleiches Ergebnis.
- Zeiten: `OSD_EXEC_TIME_SHIFT` 5, `OSD_TASK_MARGIN` 1, `OSD_ELEMENT_MARGIN` 4. Die Dauer je Zustand steht in C in `uint16_t`, je Element in `uint32_t`; die Kürzung auf 16 Bit nachbilden.
- `ignore_time` gilt auch, wenn es `session.step2` meldet; dann wird die Dauer nicht gemerkt. Bei vorzeitigem `return` bleibt `next_us` `None`.
- Frsky-OSD entfällt: in `Init` ohne Bereitschaft immer `ignore_time`.
- `session.export` ruft der Aufrufer vor jedem Schritt auf `Values` an.
- Seite vor dem Start: `cfg.osd_show_spec_prearm` und unscharf.

## Tests
Beginn wie in den übrigen OSD-Tests. C-Seite: `osdUpdateCheck(u32, i32) -> bool`, `osdUpdate(u32)`, Zustand `osdState` (u8 lesen), Zeitvorgabe `scheduler.c:taskNextStateTime` (i32), `scheduler.c:ignoreCurrentTaskExecRate` und `…ExecTime` (bool, vor jedem Schritt auf `false`). Beide Bildschirme kosten je Zugriff `cost` µs: in C `bf_screen_cost` (u32), in Rust `TestScreen::cost` mit der gemeinsamen Uhr `now`; vor jedem Schritt `fc.set_time` und `now` gleich setzen.
- 200 Szenen zu 100 Schritten, dazwischen Uhr um 1 µs bis 40 ms weiter; Antworten des Bildschirms (`set_answers`, `answers`) in jedem fünften Schritt zufällig; scharf und unscharf, Menü offen, OSD-Schalter, Seite vor dem Start. Nach jedem Schritt Zustand, Zellen, Aufrufe, `Plan` vergleichen.
- Die Werte für Rust nach jedem Schritt mit `values(&fc)` neu lesen, damit beide dasselbe sehen.
- Darstellung 3 der Koordinaten, den Videosenderkanal und Element 85, 86 auslassen
- nur Rust: `framerate_hz` 0, Uhr über den Überlauf

## Nicht im Umfang
- Bildschirmtreiber, Menü

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
