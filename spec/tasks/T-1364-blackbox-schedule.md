+++
id = "T-1364"
title = "Flugschreiber: Takt und Ereignisse"
status = "done"
layer = "core"
depends = ["T-1205"]
requirements = ["REQ-BBX-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/schedule.rs", "crates/bf-io/tests/blackbox_schedule.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox.c:1107-1114",
  "ref/betaflight/src/main/blackbox/blackbox.c:1059-1083",
  "ref/betaflight/src/main/blackbox/blackbox.c:2046-2051",
  "ref/betaflight/src/main/blackbox/blackbox.c:2051-2054",
  "ref/betaflight/src/main/blackbox/blackbox.c:2064-2073",
  "ref/betaflight/src/main/blackbox/blackbox.c:2077-2089",
  "ref/betaflight/src/main/blackbox/blackbox.c:2350-2374",
  "ref/betaflight/src/main/blackbox/blackbox.c:2374-2384",
  "ref/betaflight/src/main/blackbox/blackbox.c:2389-2417",
  "ref/betaflight/src/main/blackbox/blackbox.c:1976-2019",
  "ref/betaflight/src/main/blackbox/blackbox_fielddefs.h:165-194",
  "spec/tasks/T-1205-blackbox-encoding.md:36-50",
  "crates/bf-io/tests/common/blackbox.rs",
]

[[test]]
id = "T-1364-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_schedule'
measure = 'Zähler, Rahmenwahl und Ereignisse gegen C über 200000 Takte'
expect = 'gleich'
verifies = ["REQ-BBX-002"]
+++

# Flugschreiber: Takt und Ereignisse

## Ziel
Zählt die Schleifen mit und sagt, wann welcher Rahmen fällig ist. Schreibt Ereignisse wie Entschärfen oder geänderte Werte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Gemeinsame Typen stehen in `crates/bf-io/src/blackbox/mod.rs`, die Zahlenkodierung in `encoding`, die Feldtabellen in `fields`. Diese Dateien nicht ändern. Fehlt dort etwas, als Befund melden.

## Schnittstelle
```rust
/// C: BLACKBOX_SAMPLE_RATE_MAX
pub const SAMPLE_RATE_MAX: u8 = 4;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    /// C: blackboxIteration, blackboxLoopIndex, blackboxPFrameIndex, blackboxIFrameIndex, blackboxSlowFrameIterationTimer
    pub iteration: u32,
    pub loop_index: u16,
    pub p_index: u16,
    pub i_index: u16,
    pub slow_timer: i32,
    /// C: blackboxIInterval, blackboxPInterval, blackboxSInterval
    pub i_interval: i16,
    pub p_interval: i8,
    pub s_interval: i32,
}
impl Schedule {
    /// `sample_rate` über dem Höchstwert zählt als Höchstwert; die Konfiguration berichtigt der Aufrufer. C: blackboxInit
    pub fn new(pid_looptime_us: u32, sample_rate: u8) -> Self;
    /// C: blackboxResetIterationTimers
    pub fn reset(&mut self);
    /// C: blackboxAdvanceIterationTimers
    pub fn advance(&mut self);
    /// C: blackboxShouldLogIFrame, blackboxShouldLogPFrame, blackboxIsOnlyLoggingIntraframes
    pub fn i_frame(&self) -> bool;
    pub fn p_frame(&self) -> bool;
    pub fn only_i_frames(&self) -> bool;
    /// Alle 128 I-Rahmen den Startpunkt wiederholen. C: zweiter Teil von blackboxShouldLogGpsHomeFrame
    pub fn repeat_home(&self) -> bool;
    /// S-Rahmen ist wieder fällig. C: Anfang von writeSlowFrameIfNeeded
    pub fn slow_due(&self) -> bool;
    /// Beim nächsten Mal sofort. C: blackboxSetState bei BLACKBOX_STATE_RUNNING
    pub fn force_slow(&mut self);
    /// C: blackboxGetPRatio
    pub fn p_ratio(&self) -> u16;
}
/// C: blackboxCalculatePDenom
pub fn p_denom(i_interval: i16, num: i32, denom: i32) -> i32;
/// C: blackboxCalculateSampleRate
pub fn sample_rate(pid_looptime_us: u32, p_ratio: u16) -> u8;

/// C: FlightLogEvent, flightLogEventData_t
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    SyncBeep { time: u32 },
    Adjustment { function: u8, value: i32 },
    AdjustmentFloat { function: u8, value: f32 },
    Resume { iteration: u32, time: u32 },
    Disarm { reason: u32 },
    FlightMode { flags: u32, last: u32 },
    LogEnd,
}
/// Schreibt das Ereignis; ob gerade aufgezeichnet wird, prüft der Aufrufer. C: blackboxLogEvent
pub fn event(out: &mut impl Sink, event: &Event);
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_WING`, `USE_PITOT`, `USE_FLASH_TEST_PRBS`, `USE_BLACKBOX_VIRTUAL` und `UNIT_TEST`: diese Zweige entfallen.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kennungen aus `blackbox.h`: SyncBeep 0, Adjustment 13, Resume 14, Disarm 15, FlightMode 30, LogEnd 255.
- `targetPidLooptime` 0 darf nie zum Absturz führen: dann `i_interval` 0 und `p_interval` 0; `sample_rate` liefert `SAMPLE_RATE_MAX`. Dasselbe, wenn `pid_looptime_us * p_ratio` 0 ist oder überläuft wie in C.
- `llog2(n)` ist `31 - (n | 1).leading_zeros()`.
- `i_interval` ist in C `(uint16_t)(32000 / looptime)`, abgelegt in `int16_t`.

## Tests
Testdatei beginnt mit `mod common;`. `common::blackbox::boot` startet C mit Aufzeichnung an UART3, `open` öffnet nur die Schnittstelle; was C schreibt, liefert `fc.serial_tx(PORT)`. C-Funktionen in `blackbox.c` heissen `"blackbox.c:name"`, auch die Variablen (`fc.read`, `fc.write`); sie sind alle `static`. Nach höchstens 1000 Bytes mit `fc.serial_tx` abholen.
- `new`: Schleifenzeiten 31, 62, 125, 250, 312, 500, 625, 1000, 2000, 32000 µs und `sample_rate` 0 bis 6. In C `"targetPidLooptime"` (`u32`) und `BlackboxConfig` setzen, `blackboxInit` aufrufen, alle Variablen vergleichen.
- je Paar 20000 Takte `advance`, vorher jeweils alle Abfragen gegen C (`fc.func::<extern "C" fn() -> bool>`). Für `repeat_home` in C `gpsSol` und Startpunkt gleich lassen und die Feldgruppe GPS einschalten.
- Zähler vor dem Überlauf starten lassen (`iteration`, `i_index`).
- `p_denom`, `sample_rate`: 20000 zufällige Werte gegen C, ohne die Fälle, in denen C durch 0 teilt.
- Ereignisse: `common::blackbox::open`, `blackbox.c:blackboxState` auf `RUNNING`, dann `blackboxLogEvent(u8, *const c_void)` mit der passenden C-Struktur (`repr(C)`, höchstens 12 Bytes); 5000 zufällige je Art.

## Nicht im Umfang
- Zustände der Aufzeichnung, Datenrahmen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
