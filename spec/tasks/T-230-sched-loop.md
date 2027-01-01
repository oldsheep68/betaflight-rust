+++
id = "T-230"
title = "Scheduler: Hauptschleife"
status = "done"
layer = "core"
depends = ["T-220"]
requirements = ["REQ-SCH-001"]
targets = []
paths = ["crates/bf-core/src/sched/run.rs", "crates/bf-core/src/sched/mod.rs", "crates/bf-core/Cargo.toml", "crates/bf-core/tests/sched_trace.rs"]
context = [
  "ref/betaflight/src/main/scheduler/scheduler.c:403-494",
  "ref/betaflight/src/main/scheduler/scheduler.c:503-862",
  "spec/contracts/golden/scheduler-2.txt:1-10",
]

[[test]]
id = "T-230-T1"
level = "host"
command = 'cargo test -p bf-core --test sched_trace'
measure = 'Nachbau von spec/oracle/scheduler/driver.c in Rust, Ausgabe gegen contracts/golden/scheduler-0.txt, -1.txt (Überlast), -2.txt (1 kHz), -3.txt (Gyro-Interrupt), -4.txt (Gyro-Interrupt, Überlast, OSD)'
expect = 'alle Zeilen gleich, einschliesslich Statistik, Debug-Werten, load und end_cycles'
verifies = ["REQ-SCH-001"]

[[test]]
id = "T-230-T2"
level = "host"
command = 'cargo test -p bf-core --test sched_trace first_loop'
measure = 'erster Durchlauf direkt nach init, bevor ein Task gezählt wurde'
expect = 'kein Panic (F-002)'
+++

# Scheduler: Hauptschleife

## Ziel
Rust ruft Tasks in genau derselben Reihenfolge und zum selben Zeitpunkt auf wie das C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct GyroSync { pub has_exti: bool, pub detected_exti: u32, pub sync_exti_cycles: u32, pub short_period: bool }
/// Vom Kontext C der Tasks erfüllt; entspricht gyroFilterReady, pidLoopReady, gyroActiveDev, failsafe…
pub trait SchedHooks { fn filter_ready(&mut self) -> bool; fn pid_ready(&mut self) -> bool; fn gyro_sync(&self) -> GyroSync;
    fn rx_frame_check(&mut self, now_us: u32, delta_us: i32) -> bool; fn failsafe_tick(&mut self);
    fn take_system_load_request(&mut self) -> Option<u32> { None } }
impl<C: SchedHooks, const N: usize> Scheduler<C, N> {
    pub fn enable_gyro(&mut self);
    pub fn set_config(&mut self, rx_relax: u16, osd_relax: u16, debug_task: u8); // schedulerConfig()
    pub fn debug_values(&self) -> &[[i32; 8]; 4];
    pub fn step(&mut self, ctx: &mut C, clk: &impl Clock); // ein Aufruf von scheduler()
    fn execute(&mut self, id: usize, now_us: u32, ctx: &mut C, clk: &impl Clock) -> u32;
}
```

## Vorgaben
- **`clk.cycles()` und `clk.micros()` an genau denselben Stellen aufrufen wie C.** Die Testuhr zählt bei jedem `cycles()` 17 Takte weiter; ein Aufruf zu viel ändert `end_cycles`.
- Zweig ohne `UNIT_TEST` übernehmen. `TASK_EXEC_TIME_CLAMP_US` ist 0, also keine Begrenzung (nur SITL setzt 100).
- F-002: `(1000 * late).checked_div(count).unwrap_or(0)`. F-012: Streuung in `f32` rechnen.
- `anticipatedExecutionTime *= TASK_AGE_EXPEDITE_SCALE`: Umwandlung u32 → f32 → u32 wie in C.
- `DEBUG_SET` wird zu `self.debug[mode][i]`-Schreibzugriff in ein Feld der Struktur; Umschalten des Debug-Modus folgt in M2.
- Treiber liegt in `spec/oracle/scheduler/driver.c`; Zeitmodell und Task-Liste stehen dort und am Anfang jeder Referenzdatei. Laufzeit je Aufruf: `cost + (Laufnummer mod 4) * jitter` in Mikrosekunden mal 168 Takte.
- `sqrtf` und `rintf` aus `libm`, nicht selbst schreiben.
- Task S ruft `taskSystemLoad` auf, eine Methode von `Scheduler`. Da Tasks nur den Kontext sehen, setzt der Kontext eine Anforderung, die `step` direkt nach dem Task ausführt.

## Nicht im Umfang
- EXTI-Kopplung mit echter Hardware
- Task-Tabelle der Firmware

## Fertig wenn
- Beide Tests bestanden, Referenzdateien unverändert
