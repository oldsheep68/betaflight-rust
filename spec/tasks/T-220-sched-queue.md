+++
id = "T-220"
title = "Scheduler: Warteschlange und Statistik"
status = "done"
layer = "core"
depends = ["T-010"]
requirements = ["REQ-SCH-001"]
targets = []
paths = ["crates/bf-core/src/sched/mod.rs", "crates/bf-core/src/sched/queue.rs", "crates/bf-core/tests/sched_queue.rs", "crates/bf-hal-api/src/clock.rs"]
context = [
  "ref/betaflight/src/main/scheduler/scheduler.c:137-400",
  "ref/betaflight/src/main/scheduler/scheduler.h:26-60",
  "ref/betaflight/src/main/scheduler/scheduler.h:200-255",
]

[[test]]
id = "T-220-T1"
level = "host"
command = 'cargo test -p bf-core --test sched_queue'
measure = 'Fälle aus scheduler_unittest.cc zu queueAdd, queueRemove, queueFirst, queueNext; 10000 zufällige Folgen gegen ein einfaches Vergleichsmodell im Test'
expect = 'gleiche Reihenfolge, Warteschlange nie grösser als Taskzahl'
verifies = ["REQ-SCH-001"]
+++

# Scheduler: Warteschlange und Statistik

## Ziel
Tasks sind nach fester Priorität eingereiht und führen Buch über ihre Laufzeiten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// bf-hal-api/src/clock.rs
pub trait Clock { fn micros(&self) -> u32; fn millis(&self) -> u32; fn cycles(&self) -> u32; fn cycles_per_us(&self) -> u32; }
// bf-core/src/sched/mod.rs
pub struct TaskAttr<C> { pub name: &'static str, pub sub_name: Option<&'static str>,
    pub check: Option<fn(&mut C, u32, i32) -> bool>, pub run: fn(&mut C, u32), pub period_us: i32, pub static_priority: i8 }
pub struct Task { /* Felder aus task_t ohne attribute, gleiche Namen in snake_case */ }
pub struct Scheduler<C: 'static, const N: usize> { /* attrs: [TaskAttr<C>; N], tasks: [Task; N], queue: Queue<N>, Zustand aus scheduler.c:85-133 */ }
#[derive(Clone, Copy)] pub struct SchedIds { pub gyro: usize, pub filter: usize, pub pid: usize, pub rx: usize, pub serial: usize, pub osd: Option<usize> }
impl<C, const N: usize> Scheduler<C, N> {
    pub fn new(attrs: [TaskAttr<C>; N], ids: SchedIds) -> Self;
    pub fn init(&mut self, clk: &impl Clock);
    pub fn set_enabled(&mut self, id: usize, on: bool);
    pub fn reschedule(&mut self, id: usize, period_us: i32, clk: &impl Clock);
    pub fn info(&self, id: usize) -> TaskInfo; // getTaskInfo
}
// queue.rs
pub struct Queue<const N: usize> { ids: [u8; N], len: usize, pos: usize }
```

## Vorgaben
- Einfügen vor dem ersten Task mit kleinerer Priorität, wie `queueAdd`. Priorität `TASK_PRIORITY_REALTIME` ist -1.
- Alle Zeitdifferenzen mit `wrapping_sub`.
- `USE_LATE_TASK_STATISTICS` ist immer an.

## Nicht im Umfang
- Ablauf der Hauptschleife (T-230)

## Fertig wenn
- Test bestanden
