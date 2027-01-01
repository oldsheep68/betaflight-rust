// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, spec/oracle/scheduler/driver.c

//! Nachbau von `spec/oracle/scheduler/driver.c`. Task-Liste und Einstellungen
//! kommen aus dem Kopf der Referenzdatei, die Ausgabe wird Zeile für Zeile
//! mit ihr verglichen.

use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;

use bf_core::sched::run::{GyroSync, SchedHooks};
use bf_core::sched::{SchedIds, Scheduler, TaskAttr};
use bf_hal_api::clock::Clock;

/// Grösser als jede Task-Nummer in den Referenzdateien.
const N: usize = 32;
const NAMES: [&str; 4] = ["scheduler", "determinism", "timing", "task"];

/// Zeile `task` der Referenzdatei (`def_t` in driver.c).
#[derive(Clone, Copy)]
struct Def {
    id: char,
    task: usize,
    period: i32,
    prio: i8,
    cost: u32,
    jitter: u32,
    event: i32,
}

struct Ctx {
    which: usize,
    defs: Vec<Def>,
    runs: [u32; N],
    load_request: Option<u32>,
    cycles: Rc<Cell<u32>>,
    trace: String,
    pid_calls: u32,
    rx_checks: u32,
    rx_delta_sum: u32,
    failsafe_ticks: u32,
}

impl Ctx {
    fn advance(&self, cycles: u32) {
        self.cycles.set(self.cycles.get() + cycles);
    }
}

struct SimClock(Rc<Cell<u32>>);

impl Clock for SimClock {
    fn micros(&self) -> u32 {
        self.0.get() / 168
    }
    fn millis(&self) -> u32 {
        self.micros() / 1000
    }
    /// Jeder Aufruf kostet 17 Takte.
    fn cycles(&self) -> u32 {
        self.0.set(self.0.get() + 17);
        self.0.get()
    }
    fn cycles_per_us(&self) -> u32 {
        168
    }
}

impl SchedHooks for Ctx {
    fn filter_ready(&mut self) -> bool {
        true
    }
    fn pid_ready(&mut self) -> bool {
        if self.which < 3 {
            return true;
        }
        self.pid_calls += 1;
        self.pid_calls % 2 == 1
    }
    fn gyro_sync(&self) -> GyroSync {
        let period = match self.which {
            3 => 20900,
            4 => 21130,
            _ => {
                return GyroSync {
                    has_exti: false,
                    detected_exti: 0,
                    sync_exti_cycles: 0,
                    short_period: false,
                }
            }
        };
        let at = |n: u32| 5000 + n * period + (n % 5) * 7;
        let now = self.cycles.get();
        let mut n = now.saturating_sub(5000) / period;
        if n > 0 && now < at(n) {
            n -= 1;
        }
        let short_period = self.which == 4;
        GyroSync {
            has_exti: true,
            detected_exti: n + 1,
            sync_exti_cycles: at(if short_period { n & !7 } else { n }),
            short_period,
        }
    }
    fn rx_frame_check(&mut self, _now_us: u32, delta_us: i32) -> bool {
        self.rx_checks += 1;
        self.rx_delta_sum = self.rx_delta_sum.wrapping_add(delta_us as u32);
        false
    }
    fn failsafe_tick(&mut self) {
        self.failsafe_ticks += 1;
    }
    fn take_system_load_request(&mut self) -> Option<u32> {
        self.load_request.take()
    }
}

fn run_task<const POS: usize>(ctx: &mut Ctx, t: u32) {
    let d = ctx.defs[POS];
    ctx.advance(168 * (d.cost + (ctx.runs[d.task] % 4) * d.jitter));
    ctx.runs[d.task] += 1;
    ctx.trace.push(d.id);
    if d.id == 'S' {
        ctx.load_request = Some(t);
    }
}

fn check_task<const POS: usize>(ctx: &mut Ctx, _t: u32, dt: i32) -> bool {
    if ctx.which == 4 {
        ctx.advance(350);
    }
    dt >= ctx.defs[POS].event
}

const RUN: [fn(&mut Ctx, u32); 9] = [
    run_task::<0>,
    run_task::<1>,
    run_task::<2>,
    run_task::<3>,
    run_task::<4>,
    run_task::<5>,
    run_task::<6>,
    run_task::<7>,
    run_task::<8>,
];
const CHECK: [fn(&mut Ctx, u32, i32) -> bool; 9] = [
    check_task::<0>,
    check_task::<1>,
    check_task::<2>,
    check_task::<3>,
    check_task::<4>,
    check_task::<5>,
    check_task::<6>,
    check_task::<7>,
    check_task::<8>,
];

fn golden(which: usize) -> String {
    let path = format!(
        "{}/../../spec/contracts/golden/scheduler-{which}.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Wert von `key=` in einer Zeile der Referenzdatei.
fn field(line: &str, key: &str) -> i32 {
    line.split_whitespace()
        .find_map(|w| w.strip_prefix(key)?.strip_prefix('='))
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("{key} fehlt in: {line}"))
}

fn build(which: usize, golden: &str) -> (Scheduler<Ctx, N>, Ctx, SimClock) {
    let defs: Vec<Def> = golden
        .lines()
        .filter_map(|l| l.strip_prefix("task "))
        .map(|l| Def {
            id: l.chars().next().unwrap(),
            task: field(l, "id") as usize,
            period: field(l, "period_us"),
            prio: field(l, "prio") as i8,
            cost: field(l, "cost_us") as u32,
            jitter: field(l, "jitter_us") as u32,
            event: field(l, "event_after_us"),
        })
        .collect();
    let id = |c: char| defs.iter().find(|d| d.id == c).map(|d| d.task);
    let ids = SchedIds {
        gyro: id('G').unwrap(),
        filter: id('F').unwrap(),
        pid: id('P').unwrap(),
        rx: id('R').unwrap(),
        serial: id('E').unwrap(),
        osd: id('O'),
    };
    let attrs = std::array::from_fn(|task| match defs.iter().position(|d| d.task == task) {
        Some(pos) => TaskAttr {
            name: "x",
            sub_name: None,
            check: (defs[pos].event != 0).then_some(CHECK[pos]),
            run: RUN[pos],
            period_us: defs[pos].period,
            static_priority: defs[pos].prio,
        },
        None => TaskAttr {
            name: "-",
            sub_name: None,
            check: None,
            run: |_, _| {},
            period_us: 1_000_000,
            static_priority: 1,
        },
    });
    let cycles = Rc::new(Cell::new(0));
    let ctx = Ctx {
        which,
        defs,
        runs: [0; N],
        load_request: None,
        cycles: cycles.clone(),
        trace: String::new(),
        pid_calls: 0,
        rx_checks: 0,
        rx_delta_sum: 0,
        failsafe_ticks: 0,
    };
    let clock = SimClock(cycles);
    let mut sched = Scheduler::new(attrs, ids);
    sched.init(&clock);
    for d in &ctx.defs {
        sched.set_enabled(d.task, true);
    }
    sched.enable_gyro();
    (sched, ctx, clock)
}

/// Gleiche Ausgabe wie `main` in driver.c.
fn simulate(which: usize, golden: &str) -> String {
    let (mut sched, mut ctx, clock) = build(which, golden);
    // Ablauf 0 bis 2 laufen mit den Vorgaben von `Scheduler::new`.
    let (rx_relax, osd_relax, debug_task) = match which {
        3 => (25, 25, 5),
        4 => (2, 3, 7),
        _ => (25, 25, 0),
    };
    if which >= 3 {
        sched.set_config(rx_relax, osd_relax, debug_task);
    }
    let duration_us = if which < 3 { 250_000 } else { 7_000_000 };
    while clock.0.get() < 168 * duration_us {
        sched.step(&mut ctx, &clock);
    }

    let mut out = String::new();
    for d in &ctx.defs {
        writeln!(
            out,
            "task {} id={} period_us={} prio={} cost_us={} jitter_us={} event_after_us={}",
            d.id, d.task, d.period, d.prio, d.cost, d.jitter, d.event
        )
        .unwrap();
    }
    writeln!(
        out,
        "config rx_relax={rx_relax} osd_relax={osd_relax} debug_task={debug_task}"
    )
    .unwrap();
    let show = if which < 3 { ctx.trace.len() } else { 2000 };
    for block in ctx.trace.as_bytes()[..show].chunks(100) {
        writeln!(out, "trace {}", std::str::from_utf8(block).unwrap()).unwrap();
    }
    let hash = ctx.trace.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ b as u32).wrapping_mul(16_777_619)
    });
    writeln!(out, "trace_len {}\ntrace_fnv1a {hash}", ctx.trace.len()).unwrap();
    for d in &ctx.defs {
        let t = sched.task(d.task).unwrap();
        assert_eq!(t.run_count, ctx.runs[d.task], "run_count {}", d.id);
        writeln!(
            out,
            "runs {} {} anticipated={} late={} max_us={} total_us={} states_max_us={} age={}",
            d.id,
            ctx.runs[d.task],
            t.anticipated_execution_time,
            t.late_count,
            t.max_execution_time_us,
            t.total_execution_time_us,
            t.max_states_exec_time_us,
            t.task_age_periods
        )
        .unwrap();
    }
    let cf = sched.check_func_info();
    writeln!(
        out,
        "check max_us={} total_us={} avg_us={} avg_delta_us={}",
        cf.max_execution_time_us,
        cf.total_execution_time_us,
        cf.average_execution_time_us,
        cf.average_delta_time_us
    )
    .unwrap();
    writeln!(
        out,
        "hooks rx_checks={} rx_delta_sum={} failsafe={} late_percent={}",
        ctx.rx_checks,
        ctx.rx_delta_sum,
        ctx.failsafe_ticks,
        sched.cpu_percentage_late()
    )
    .unwrap();
    for (name, values) in NAMES.iter().zip(sched.debug_values()) {
        let values: Vec<String> = values.iter().map(i32::to_string).collect();
        writeln!(out, "debug {name} {}", values.join(" ")).unwrap();
    }
    writeln!(
        out,
        "load {}\nend_cycles {}",
        sched.average_system_load_percent(),
        clock.0.get()
    )
    .unwrap();
    out
}

fn assert_matches_golden(which: usize) {
    let golden = golden(which);
    let actual = simulate(which, &golden);
    for (n, (a, g)) in actual.lines().zip(golden.lines()).enumerate() {
        assert_eq!(a, g, "scheduler-{which}.txt, Zeile {}", n + 1);
    }
    assert_eq!(actual.lines().count(), golden.lines().count());
}

#[test]
fn trace_0_8khz() {
    assert_matches_golden(0);
}

#[test]
fn trace_1_overload() {
    assert_matches_golden(1);
}

#[test]
fn trace_2_1khz() {
    assert_matches_golden(2);
}

#[test]
fn trace_3_gyro_interrupt() {
    assert_matches_golden(3);
}

#[test]
fn trace_4_gyro_interrupt_overload_osd() {
    assert_matches_golden(4);
}

/// F-002: Auswertung im ersten Gyro-Durchlauf, bevor ein Task gezählt wurde.
#[test]
fn first_loop_does_not_panic() {
    let (mut sched, mut ctx, clock) = build(0, &golden(0));
    while ctx.trace.is_empty() {
        sched.step(&mut ctx, &clock);
        assert!(clock.0.get() < 168 * 1000, "Gyro-Task läuft nie");
    }
    assert!(ctx.trace.starts_with("GFP"));
    assert_eq!(sched.cpu_percentage_late(), 0);
}
