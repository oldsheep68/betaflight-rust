// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/test/unit/scheduler_unittest.cc

use bf_core::sched::{
    Queue, SchedIds, Scheduler, TaskAttr, SCHEDULER_DELAY_LIMIT, TASK_PRIORITY_HIGH,
    TASK_PRIORITY_LOW, TASK_PRIORITY_LOWEST, TASK_PRIORITY_MEDIUM, TASK_PRIORITY_MEDIUM_HIGH,
    TASK_PRIORITY_REALTIME, TASK_STATS_MOVING_SUM_COUNT,
};
use bf_hal_api::clock::Clock;

#[derive(Clone, Copy)]
struct TestClock {
    micros: u32,
    cycles_per_us: u32,
}

impl Clock for TestClock {
    fn micros(&self) -> u32 {
        self.micros
    }
    fn millis(&self) -> u32 {
        self.micros / 1000
    }
    fn cycles(&self) -> u32 {
        self.micros.wrapping_mul(self.cycles_per_us)
    }
    fn cycles_per_us(&self) -> u32 {
        self.cycles_per_us
    }
}

fn noop_run(_ctx: &mut (), _now_us: u32) {}

fn make_attrs<const N: usize>(priorities: [i8; N]) -> [TaskAttr<()>; N] {
    core::array::from_fn(|i| TaskAttr {
        name: "task",
        sub_name: None,
        check: None,
        run: noop_run,
        period_us: 1000,
        static_priority: priorities[i],
    })
}

fn make_scheduler<const N: usize>(priorities: [i8; N]) -> Scheduler<(), N> {
    Scheduler::new(
        make_attrs(priorities),
        SchedIds {
            gyro: 2,
            filter: 3,
            pid: 4,
            rx: 5,
            serial: 6,
            osd: None,
        },
    )
}

fn drain<const N: usize>(queue: &mut Queue<N>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(id) = queue.first() {
        out.push(id);
        while let Some(id) = queue.next() {
            out.push(id);
        }
    }
    out
}

#[test]
fn queue_init() {
    // TestQueueInit aus scheduler_unittest.cc
    let mut queue: Queue<8> = Queue::new();
    queue.clear();
    assert_eq!(queue.len(), 0);
    assert_eq!(queue.first(), None);
    assert_eq!(queue.next(), None);
    assert!(queue.ids().is_empty());
}

#[test]
fn queue_order() {
    // TestQueue aus scheduler_unittest.cc:
    // SYSTEM (MEDIUM_HIGH), SERIAL (LOW), BATTERY_VOLTAGE (MEDIUM), RX (HIGH)
    let priorities = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
    ];
    let mut queue: Queue<8> = Queue::new();
    queue.clear();

    assert!(queue.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.first(), Some(0));

    assert!(queue.add(1, priorities[1], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.first(), Some(0));
    assert_eq!(queue.next(), Some(1));
    assert_eq!(queue.next(), None);

    assert!(queue.add(2, priorities[2], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 3);
    assert_eq!(queue.first(), Some(0));
    assert_eq!(queue.next(), Some(2));
    assert_eq!(queue.next(), Some(1));
    assert_eq!(queue.next(), None);

    assert!(queue.add(3, priorities[3], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 4);
    assert_eq!(queue.first(), Some(3));
    assert_eq!(queue.next(), Some(0));
    assert_eq!(queue.next(), Some(2));
    assert_eq!(queue.next(), Some(1));
    assert_eq!(queue.next(), None);

    assert!(queue.remove(0));
    assert_eq!(queue.len(), 3);
    assert_eq!(queue.first(), Some(3));
    assert_eq!(queue.next(), Some(2));
    assert_eq!(queue.next(), Some(1));
    assert_eq!(queue.next(), None);
}

#[test]
fn queue_add_and_remove_full() {
    // TestQueueAddAndRemove aus scheduler_unittest.cc
    let priorities: [i8; 8] = [4, 2, 3, 5, 1, -1, 6, 0];
    let mut queue: Queue<8> = Queue::new();
    queue.clear();
    for task_id in 0..8 {
        assert!(
            queue.add(task_id as u8, priorities[task_id], |id| priorities
                .get(id as usize)
                .copied()),
            "add {task_id}"
        );
        assert_eq!(queue.len(), task_id + 1);
        assert_eq!(queue.ids().len(), task_id + 1);
    }
    assert_eq!(queue.len(), 8);
    assert!(queue.ids().last().is_some());
    // Voll: weiterer Add ist unmöglich (Duplicate), Warteschlange bleibt voll.
    assert!(!queue.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 8);

    for task_id in 0..8 {
        assert!(queue.remove(task_id as u8), "remove {task_id}");
        assert_eq!(queue.len(), 8 - task_id - 1);
    }
    assert_eq!(queue.len(), 0);
    assert!(queue.ids().is_empty());
    assert_eq!(queue.first(), None);
}

#[test]
fn queue_duplicate_and_realtime() {
    let priorities: [i8; 4] = [
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_REALTIME,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
    ];
    let mut queue: Queue<4> = Queue::new();
    assert!(queue.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert!(!queue.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.len(), 1);
    // REALTIME (-1) geht ans Ende, HIGH ans Anfang.
    assert!(queue.add(1, priorities[1], |id| priorities.get(id as usize).copied()));
    assert!(queue.add(2, priorities[2], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.ids(), [2, 0, 1]);
    assert!(!queue.remove(3));
    assert_eq!(queue.len(), 3);
}

#[test]
fn scheduler_init_and_set_enabled() {
    // TestSchedulerInit aus scheduler_unittest.cc
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    let clk = TestClock {
        micros: 100,
        cycles_per_us: 10,
    };
    sched.init(&clk);
    assert_eq!(sched.queue_len(), 1);
    assert_eq!(sched.queue_ids(), [0]);
    assert!(sched.is_enabled(0));
    assert!(!sched.is_enabled(1));

    // RX (HIGH) vor SYSTEM (MEDIUM_HIGH), SERIAL (LOW) ans Ende.
    sched.set_enabled(3, true);
    sched.set_enabled(6, true);
    assert_eq!(sched.queue_ids(), [3, 0, 6]);
    // Duplikat ändert nichts.
    sched.set_enabled(3, true);
    assert_eq!(sched.queue_len(), 3);
    sched.set_enabled(0, false);
    assert_eq!(sched.queue_ids(), [3, 6]);
    // Ungültige ID wird ignoriert.
    sched.set_enabled(99, true);
    assert_eq!(sched.queue_len(), 2);
}

#[test]
fn scheduler_reschedule() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    let clk = TestClock {
        micros: 0,
        cycles_per_us: 10,
    };
    sched.init(&clk);
    // Gyro-Periode 1000 us * 10 Zyklen/us = 10000.
    assert_eq!(sched.desired_period_cycles(), 10000);
    sched.reschedule(2, 125, &clk);
    assert_eq!(sched.attr(2).map(|a| a.period_us), Some(125));
    assert_eq!(sched.desired_period_cycles(), 1250);
    // Unter SCHEDULER_DELAY_LIMIT (10) wird begrenzt.
    sched.reschedule(2, 5, &clk);
    assert_eq!(sched.attr(2).map(|a| a.period_us), Some(10));
    assert_eq!(sched.desired_period_cycles(), 100);
    // Nicht-Gyro ändert desired_period_cycles nicht.
    sched.reschedule(5, 500, &clk);
    assert_eq!(sched.attr(5).map(|a| a.period_us), Some(500));
    assert_eq!(sched.desired_period_cycles(), 100);
    // Ungültige ID: keine Änderung.
    sched.reschedule(99, 1, &clk);
    assert_eq!(sched.desired_period_cycles(), 100);
}

#[test]
fn scheduler_info_and_resets() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    let clk = TestClock {
        micros: 0,
        cycles_per_us: 10,
    };
    sched.init(&clk);
    sched.set_enabled(4, true);

    if let Some(task) = sched.task_mut(4) {
        task.moving_sum_delta_time_10th_us = 16;
        task.moving_sum_execution_time_10th_us = 24;
        task.moving_sum_states_exec_time_10th_us = 32;
        task.max_states_exec_time_us = 64;
        task.max_execution_time_us = 50;
        task.total_execution_time_us = 100;
        task.task_latest_delta_time_us = 42;
        task.run_count = 3;
        task.late_count = 1;
        task.exec_time = 7;
    }
    let info = sched.info(4);
    assert!(info.is_enabled);
    assert_eq!(info.desired_period_us, 1000);
    assert_eq!(info.static_priority, TASK_PRIORITY_LOW);
    assert_eq!(info.average_execution_time_10th_us, 3); // 24 / 8
    assert_eq!(info.average_delta_time_10th_us, 2); // 16 / 8
    assert_eq!(info.latest_delta_time_us, 42);
    assert_eq!(info.moving_average_load_10th_pct, 2000); // 32*1000/16
    assert_eq!(info.max_load_10th_pct, 320000); // 64*10000/2
    assert_eq!(info.run_count, 3);
    assert_eq!(info.late_count, 1);
    assert_eq!(info.exec_time, 7);

    // Dezaktivierter Task: is_enabled false, Load 0 bei Delta 0.
    assert!(!sched.info(1).is_enabled);
    assert_eq!(sched.info(1).moving_average_load_10th_pct, 0);

    sched.reset_task_statistics(4);
    let task = sched.task(4).unwrap();
    assert_eq!(task.anticipated_execution_time, 0);
    assert_eq!(task.moving_sum_delta_time_10th_us, 0);
    assert_eq!(task.total_execution_time_us, 0);
    assert_eq!(task.max_execution_time_us, 0);
    assert_eq!(task.max_states_exec_time_us, 0);

    if let Some(task) = sched.task_mut(4) {
        task.max_execution_time_us = 9;
        task.max_states_exec_time_us = 9;
        task.run_count = 9;
        task.late_count = 9;
    }
    sched.reset_task_max_execution_time(4);
    let task = sched.task(4).unwrap();
    assert_eq!(task.max_execution_time_us, 0);
    assert_eq!(task.max_states_exec_time_us, 0);
    assert_eq!(task.run_count, 0);
    assert_eq!(task.late_count, 0);
}

#[test]
fn system_load() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    sched.task_system_load(100);
    // Erster Aufruf: delta 100, taskTotal 0 -> 0 %, last = 100.
    assert_eq!(sched.average_system_load_percent(), 0);
    // delta 0: ignore-Flag wird gesetzt (schedulerIgnoreTaskExecTime).
    sched.task_system_load(100);
    assert!(sched.get_ignore_task_exec_time());
    assert_eq!(sched.cpu_percentage_late(), 0);
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

#[test]
fn queue_random_sequences_match_model() {
    // 10000 zufällige Folgen gegen ein einfaches Vergleichsmodell.
    const N: usize = 16;
    let priorities: [i8; N] = [4, 2, 3, 5, 1, -1, 6, 0, 2, 5, 3, 1, 4, 6, -1, 2];
    let mut queue: Queue<N> = Queue::new();
    let mut model: Vec<u8> = Vec::new();
    let mut rng = Rng(0x1234_5678);

    for _ in 0..10_000 {
        let id = (rng.next() % N as u32) as u8;
        match rng.next() % 3 {
            0 => {
                let added = queue.add(id, priorities[id as usize], |existing| {
                    priorities.get(existing as usize).copied()
                });
                let expected = !model.contains(&id) && model.len() < N;
                assert_eq!(added, expected);
                if expected {
                    let pos = model
                        .iter()
                        .position(|existing| {
                            priorities[*existing as usize] < priorities[id as usize]
                        })
                        .unwrap_or(model.len());
                    model.insert(pos, id);
                }
            }
            1 => {
                let removed = queue.remove(id);
                assert_eq!(removed, model.contains(&id));
                model.retain(|existing| *existing != id);
            }
            _ => {
                queue.clear();
                model.clear();
            }
        }
        assert!(queue.len() <= N);
        assert_eq!(queue.ids(), model.as_slice());
        // Iteration first/next entspricht dem Modell.
        assert_eq!(drain(&mut queue), model);
        // `first`/`next` nach dem Drain: Warteschlange unverändert.
        assert_eq!(queue.len(), model.len());
    }
}

#[test]
fn constants_match_c() {
    // Werte aus src/main/scheduler/scheduler.h.
    assert_eq!(TASK_PRIORITY_REALTIME, -1);
    assert_eq!(TASK_PRIORITY_LOWEST, 1);
    assert_eq!(TASK_PRIORITY_LOW, 2);
    assert_eq!(TASK_PRIORITY_MEDIUM, 3);
    assert_eq!(TASK_PRIORITY_MEDIUM_HIGH, 4);
    assert_eq!(TASK_PRIORITY_HIGH, 5);
    assert_eq!(TASK_STATS_MOVING_SUM_COUNT, 8);
    assert_eq!(SCHEDULER_DELAY_LIMIT, 10);
}

#[test]
fn scheduler_new_initial_state() {
    // `new` entspricht der Null-Initialisierung der C-Globalen.
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    assert_eq!(sched.queue_len(), 0);
    assert!(sched.queue_ids().is_empty());
    assert_eq!(sched.current_task(), None);
    assert_eq!(sched.average_system_load_percent(), 0);
    assert_eq!(sched.cpu_percentage_late(), 0);
    assert_eq!(sched.desired_period_cycles(), 0);
    assert_eq!(sched.last_target_cycles(), 0);
    assert_eq!(sched.next_timing_cycles(), 0);
    assert_eq!(sched.last_failsafe_check_ms(), 0);
    assert_eq!(sched.task_total_execution_time(), 0);
    assert!(!sched.get_ignore_task_exec_time());
    assert!(!sched.get_ignore_task_exec_rate());
    assert_eq!(sched.sched_loop_start_cycles(), 0);
    assert_eq!(sched.sched_loop_start_min_cycles(), 0);
    assert_eq!(sched.sched_loop_start_max_cycles(), 0);
    assert_eq!(sched.sched_loop_start_delta_down_cycles(), 0);
    assert_eq!(sched.sched_loop_start_delta_up_cycles(), 0);
    assert_eq!(sched.task_guard_cycles(), 0);
    assert_eq!(sched.task_guard_min_cycles(), 0);
    assert_eq!(sched.task_guard_max_cycles(), 0);
    assert_eq!(sched.task_guard_delta_down_cycles(), 0);
    assert_eq!(sched.task_guard_delta_up_cycles(), 0);
    assert_eq!(sched.check_func_max_execution_time_us(), 0);
    assert_eq!(sched.check_func_total_execution_time_us(), 0);
    assert_eq!(sched.check_func_moving_sum_execution_time_us(), 0);
    assert_eq!(sched.check_func_moving_sum_delta_time_us(), 0);
    assert_eq!(sched.check_func_info().max_execution_time_us, 0);
    assert_eq!(sched.check_func_info().total_execution_time_us, 0);
    assert_eq!(sched.check_func_info().average_execution_time_us, 0);
    assert_eq!(sched.check_func_info().average_delta_time_us, 0);
    if let Some(task) = sched.task(0) {
        assert_eq!(task.anticipated_execution_time, 0);
        assert_eq!(task.moving_sum_delta_time_10th_us, 0);
        assert_eq!(task.total_execution_time_us, 0);
        assert_eq!(task.max_execution_time_us, 0);
        assert_eq!(task.max_states_exec_time_us, 0);
    }

    sched.ignore_task_exec_rate();
    assert!(sched.get_ignore_task_exec_rate());
    assert!(!sched.get_ignore_task_exec_time());
    sched.ignore_task_exec_time();
    assert!(sched.get_ignore_task_exec_time());

    let mut fresh = make_scheduler(priorities);
    fresh.ignore_task_state_time();
    assert!(fresh.get_ignore_task_exec_rate());
    assert!(fresh.get_ignore_task_exec_time());
}

#[test]
fn scheduler_init_cycle_values() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    // 1 Zyklus/us: Min/Max direkt aus den Mikrosekunden-Konstanten.
    let mut sched = make_scheduler(priorities);
    if let Some(task) = sched.task_mut(4) {
        task.anticipated_execution_time = 99;
        task.moving_sum_delta_time_10th_us = 99;
        task.total_execution_time_us = 99;
        task.max_execution_time_us = 99;
        task.max_states_exec_time_us = 99;
        task.run_count = 5;
    }
    sched.init(&TestClock {
        micros: 37,
        cycles_per_us: 1,
    });
    assert_eq!(sched.sched_loop_start_min_cycles(), 1);
    assert_eq!(sched.sched_loop_start_max_cycles(), 12);
    assert_eq!(sched.sched_loop_start_cycles(), 1);
    assert_eq!(sched.sched_loop_start_delta_down_cycles(), 0); // 1 / 50
    assert_eq!(sched.sched_loop_start_delta_up_cycles(), 1); // 1 / 1
    assert_eq!(sched.task_guard_min_cycles(), 3);
    assert_eq!(sched.task_guard_max_cycles(), 6);
    assert_eq!(sched.task_guard_cycles(), 3);
    assert_eq!(sched.task_guard_delta_down_cycles(), 0); // 1 / 50
    assert_eq!(sched.task_guard_delta_up_cycles(), 1); // 1 / 1
    assert_eq!(sched.desired_period_cycles(), 1000);
    assert_eq!(sched.last_target_cycles(), 37);
    assert_eq!(sched.next_timing_cycles(), 37);
    assert_eq!(sched.queue_ids(), [0]);
    // init setzt die Task-Statistiken zurück, run_count bleibt.
    if let Some(task) = sched.task(4) {
        assert_eq!(task.anticipated_execution_time, 0);
        assert_eq!(task.moving_sum_delta_time_10th_us, 0);
        assert_eq!(task.total_execution_time_us, 0);
        assert_eq!(task.max_execution_time_us, 0);
        assert_eq!(task.max_states_exec_time_us, 0);
        assert_eq!(task.run_count, 5);
    }

    // 1000 Zyklen/us: Down-Schritt ist 1000 / 50 = 20 (nicht 1000 * 50).
    let mut sched = make_scheduler(priorities);
    sched.init(&TestClock {
        micros: 5,
        cycles_per_us: 1000,
    });
    assert_eq!(sched.sched_loop_start_min_cycles(), 1000);
    assert_eq!(sched.sched_loop_start_max_cycles(), 12_000);
    assert_eq!(sched.sched_loop_start_cycles(), 1000);
    assert_eq!(sched.sched_loop_start_delta_down_cycles(), 20);
    assert_eq!(sched.sched_loop_start_delta_up_cycles(), 1000);
    assert_eq!(sched.task_guard_min_cycles(), 3000);
    assert_eq!(sched.task_guard_max_cycles(), 6000);
    assert_eq!(sched.task_guard_cycles(), 3000);
    assert_eq!(sched.task_guard_delta_down_cycles(), 20);
    assert_eq!(sched.task_guard_delta_up_cycles(), 1000);
    assert_eq!(sched.desired_period_cycles(), 1_000_000);
    assert_eq!(sched.last_target_cycles(), 5000);
    assert_eq!(sched.next_timing_cycles(), 5000);
}

#[test]
fn check_func_info_division_and_reset() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    sched.set_check_func_stats(77, 123, 24, 16);
    assert_eq!(sched.check_func_max_execution_time_us(), 77);
    assert_eq!(sched.check_func_total_execution_time_us(), 123);
    assert_eq!(sched.check_func_moving_sum_execution_time_us(), 24);
    assert_eq!(sched.check_func_moving_sum_delta_time_us(), 16);
    let info = sched.check_func_info();
    assert_eq!(info.max_execution_time_us, 77);
    assert_eq!(info.total_execution_time_us, 123);
    assert_eq!(info.average_execution_time_us, 3); // 24 / 8
    assert_eq!(info.average_delta_time_us, 2); // 16 / 8

    // Ganzzahldivision: Rest wird abgeschnitten.
    sched.set_check_func_stats(0, 0, 7, 7);
    assert_eq!(sched.check_func_info().average_execution_time_us, 0);
    assert_eq!(sched.check_func_info().average_delta_time_us, 0);
    sched.set_check_func_stats(0, 0, 8, 15);
    assert_eq!(sched.check_func_info().average_execution_time_us, 1);
    assert_eq!(sched.check_func_info().average_delta_time_us, 1);

    sched.set_check_func_stats(77, 123, 24, 16);
    sched.reset_check_function_max_execution_time();
    assert_eq!(sched.check_func_max_execution_time_us(), 0);
    assert_eq!(sched.check_func_info().max_execution_time_us, 0);
    // Die übrigen Check-Funktions-Werte bleiben.
    assert_eq!(sched.check_func_info().total_execution_time_us, 123);
    assert_eq!(sched.check_func_info().average_execution_time_us, 3);
    assert_eq!(sched.check_func_info().average_delta_time_us, 2);
}

#[test]
fn system_load_division_and_boundaries() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    sched.set_task_total_execution_time(50);
    sched.task_system_load(100);
    assert_eq!(sched.average_system_load_percent(), 50); // 100 * 50 / 100
    assert_eq!(sched.task_total_execution_time(), 0);
    assert!(!sched.get_ignore_task_exec_time());

    sched.set_task_total_execution_time(100);
    sched.task_system_load(200);
    assert_eq!(sched.average_system_load_percent(), 100); // 100 * 100 / 100
    assert_eq!(sched.task_total_execution_time(), 0);

    // delta 0: Prozent und Summe bleiben, nur der Ignore-Flag wird gesetzt.
    sched.set_task_total_execution_time(25);
    sched.task_system_load(200);
    assert_eq!(sched.average_system_load_percent(), 100);
    assert_eq!(sched.task_total_execution_time(), 25);
    assert!(sched.get_ignore_task_exec_time());
    // last_executed_at_us ist noch 200: delta 100 -> 25 %.
    sched.task_system_load(300);
    assert_eq!(sched.average_system_load_percent(), 25);
    assert_eq!(sched.task_total_execution_time(), 0);

    // Wrapping-Delta (5 - 300): als u32 ist der Divisor gross, Ergebnis 0.
    sched.set_task_total_execution_time(20);
    sched.task_system_load(5);
    assert_eq!(sched.average_system_load_percent(), 0);
    assert_eq!(sched.task_total_execution_time(), 0);
    sched.set_task_total_execution_time(10);
    sched.task_system_load(6);
    assert_eq!(sched.average_system_load_percent(), 1000); // 100 * 10 / 1
}

#[test]
fn task_delta_time_and_self() {
    const SELF: usize = 9; // N + 1 mit N = 8
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    let clk = TestClock {
        micros: 0,
        cycles_per_us: 10,
    };
    sched.init(&clk);
    assert_eq!(sched.task_delta_time_us(99), 0);
    assert_eq!(sched.task_delta_time_us(SELF), 0); // kein currentTask
    if let Some(task) = sched.task_mut(4) {
        task.task_latest_delta_time_us = 42;
    }
    assert_eq!(sched.task_delta_time_us(4), 42);
    sched.set_current_task(Some(4));
    assert_eq!(sched.task_delta_time_us(SELF), 42);
    assert_eq!(sched.current_task(), Some(4));
    sched.set_enabled(SELF, true);
    assert_eq!(sched.queue_ids(), [0, 4]);
    sched.set_enabled(SELF, false);
    assert_eq!(sched.queue_ids(), [0]);
    sched.set_current_task(None);
    sched.set_enabled(SELF, true);
    assert_eq!(sched.queue_len(), 1);

    // reset_task_statistics(TASK_SELF) betrifft den aktuellen Task.
    sched.set_current_task(Some(4));
    if let Some(task) = sched.task_mut(4) {
        task.anticipated_execution_time = 9;
        task.moving_sum_delta_time_10th_us = 9;
        task.total_execution_time_us = 9;
        task.max_execution_time_us = 9;
        task.max_states_exec_time_us = 9;
        task.late_count = 7;
        task.run_count = 7;
    }
    sched.reset_task_statistics(SELF);
    if let Some(task) = sched.task(4) {
        assert_eq!(task.anticipated_execution_time, 0);
        assert_eq!(task.moving_sum_delta_time_10th_us, 0);
        assert_eq!(task.total_execution_time_us, 0);
        assert_eq!(task.max_execution_time_us, 0);
        assert_eq!(task.max_states_exec_time_us, 0);
        assert_eq!(task.late_count, 7);
        assert_eq!(task.run_count, 7);
    }

    // reset_task_max_execution_time(TASK_SELF) setzt in C nur die Max-Werte.
    if let Some(task) = sched.task_mut(4) {
        task.max_execution_time_us = 9;
        task.max_states_exec_time_us = 9;
        task.late_count = 7;
        task.run_count = 7;
    }
    sched.reset_task_max_execution_time(SELF);
    if let Some(task) = sched.task(4) {
        assert_eq!(task.max_execution_time_us, 0);
        assert_eq!(task.max_states_exec_time_us, 0);
        assert_eq!(task.late_count, 7);
        assert_eq!(task.run_count, 7);
    }
    sched.reset_task_max_execution_time(4);
    if let Some(task) = sched.task(4) {
        assert_eq!(task.late_count, 0);
        assert_eq!(task.run_count, 0);
    }

    // reschedule(TASK_SELF) wirkt auf den aktuellen Task, nicht auf den Gyro.
    sched.reschedule(SELF, 200, &clk);
    assert_eq!(sched.attr(4).map(|a| a.period_us), Some(200));
    assert_eq!(sched.desired_period_cycles(), 10_000);
    sched.reschedule(99, 1, &clk);
    assert_eq!(sched.attr(4).map(|a| a.period_us), Some(200));
}

#[test]
fn queue_boundaries_and_raw_storage() {
    let priorities: [i8; 8] = [3, 3, 3, 4, 3, -1, 2, 0];
    let mut queue: Queue<8> = Queue::new();
    assert_eq!(queue.raw_ids().len(), 8);
    assert!(queue.raw_ids().iter().all(|&v| v == 0));
    assert!(!queue.contains(0)); // Sentinel 0 in leerer Warteschlange
                                 // Gleiche Priorität: Einfuege-Reihenfolge bleibt (nur kleiner geht davor).
    assert!(queue.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert!(queue.add(1, priorities[1], |id| priorities.get(id as usize).copied()));
    assert!(queue.add(2, priorities[2], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.ids(), [0, 1, 2]);
    assert!(queue.add(3, priorities[3], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.ids(), [3, 0, 1, 2]);
    assert!(queue.add(4, priorities[4], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.ids(), [3, 0, 1, 2, 4]);
    assert!(queue.add(5, priorities[5], |id| priorities.get(id as usize).copied()));
    assert_eq!(queue.ids(), [3, 0, 1, 2, 4, 5]);
    assert!(queue.contains(5));
    assert!(!queue.contains(6));
    // Entfernen aus der Mitte, am Ende und am Anfang loescht den letzten Slot.
    assert!(queue.remove(1));
    assert_eq!(queue.ids(), [3, 0, 2, 4, 5]);
    assert!(queue.raw_ids()[queue.len()..].iter().all(|&v| v == 0));
    assert!(queue.remove(5));
    assert_eq!(queue.ids(), [3, 0, 2, 4]);
    assert!(queue.raw_ids()[queue.len()..].iter().all(|&v| v == 0));
    assert!(queue.remove(3));
    assert_eq!(queue.ids(), [0, 2, 4]);
    assert!(queue.raw_ids()[queue.len()..].iter().all(|&v| v == 0));
    assert!(!queue.remove(9));
    assert_eq!(queue.len(), 3);
    queue.clear();
    assert!(queue.raw_ids().iter().all(|&v| v == 0));
    assert!(!queue.contains(0));
    assert_eq!(queue.first(), None);
    assert_eq!(queue.next(), None);

    // next ohne first: pos startet bei 0 und wird zuerst hochgezählt.
    let mut fresh: Queue<8> = Queue::new();
    assert!(fresh.add(0, priorities[0], |id| priorities.get(id as usize).copied()));
    assert!(fresh.add(1, priorities[1], |id| priorities.get(id as usize).copied()));
    assert_eq!(fresh.next(), Some(1));
    assert_eq!(fresh.next(), None);
    assert_eq!(fresh.next(), None);
    assert_eq!(fresh.first(), Some(0));
    assert_eq!(fresh.next(), Some(1));

    // N = 1: voll, Duplikat und fremde ID werden abgelehnt.
    let mut single: Queue<1> = Queue::new();
    assert!(single.add(0, 3, |id| if id == 0 { Some(3) } else { None }));
    assert!(!single.add(1, 4, |id| if id == 0 { Some(3) } else { None }));
    assert!(!single.add(0, 3, |id| if id == 0 { Some(3) } else { None }));
    assert_eq!(single.ids(), [0]);
    assert!(single.remove(0));
    assert!(single.raw_ids().iter().all(|&v| v == 0));

    // Voll (N = 3): neue, nicht-duplizierte ID wird abgelehnt.
    let mut three: Queue<3> = Queue::new();
    let prios3: [i8; 4] = [1, 2, 3, 4];
    for id in 0..3 {
        assert!(three.add(id as u8, prios3[id], |x| prios3.get(x as usize).copied()));
    }
    assert!(!three.add(3, prios3[3], |x| prios3.get(x as usize).copied()));
    assert_eq!(three.ids(), [2, 1, 0]);

    // N = 0: nichts einfuegbar.
    let mut empty: Queue<0> = Queue::new();
    assert!(!empty.add(0, 1, |_| None));
    assert_eq!(empty.first(), None);
    assert!(empty.raw_ids().is_empty());
}

#[test]
fn scheduler_u8_boundary() {
    // N = 300: ID 255 ist die groesste u8-ID, 256 ist nicht darstellbar.
    let attrs: [TaskAttr<()>; 300] = core::array::from_fn(|i| TaskAttr {
        name: "task",
        sub_name: None,
        check: None,
        run: noop_run,
        period_us: 1000,
        static_priority: if i == 255 { 5 } else { 1 },
    });
    let mut sched = Scheduler::new(
        attrs,
        SchedIds {
            gyro: 2,
            filter: 3,
            pid: 4,
            rx: 5,
            serial: 6,
            osd: None,
        },
    );
    sched.init(&TestClock {
        micros: 0,
        cycles_per_us: 10,
    });
    assert_eq!(sched.queue_ids(), [0]);
    sched.set_enabled(255, true);
    assert_eq!(sched.queue_ids(), [255, 0]);
    sched.set_enabled(255, false); // 255 ist gueltig (nicht > u8::MAX)
    assert_eq!(sched.queue_ids(), [0]);
    sched.set_enabled(0, false);
    assert_eq!(sched.queue_len(), 0);
    // 256 darf nicht als abgeschnittene 0 eingetragen werden.
    sched.set_enabled(256, true);
    assert_eq!(sched.queue_len(), 0);
    sched.set_enabled(256, false);
    assert_eq!(sched.queue_len(), 0);
    sched.set_enabled(0, true);
    assert_eq!(sched.queue_ids(), [0]);
    assert!(sched.info(0).is_enabled);
    assert!(!sched.info(256).is_enabled);
    sched.set_enabled(255, true);
    assert_eq!(sched.queue_ids(), [255, 0]);
    assert!(sched.info(255).is_enabled);
}

#[test]
fn info_division_boundaries() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    sched.init(&TestClock {
        micros: 0,
        cycles_per_us: 10,
    });
    sched.set_enabled(4, true);
    if let Some(task) = sched.task_mut(4) {
        task.moving_sum_execution_time_10th_us = 7;
        task.moving_sum_delta_time_10th_us = 0;
        task.moving_sum_states_exec_time_10th_us = 100;
        task.max_states_exec_time_us = 100;
    }
    let info = sched.info(4);
    assert_eq!(info.average_execution_time_10th_us, 0); // 7 / 8
    assert_eq!(info.average_delta_time_10th_us, 0); // 0 / 8
    assert_eq!(info.moving_average_load_10th_pct, 0); // Roh-Delta 0
    assert_eq!(info.max_load_10th_pct, 0); // averageDelta 0

    if let Some(task) = sched.task_mut(4) {
        task.moving_sum_execution_time_10th_us = 16;
        task.moving_sum_delta_time_10th_us = 16;
        task.moving_sum_states_exec_time_10th_us = 16;
        task.max_states_exec_time_us = 80;
    }
    let info = sched.info(4);
    assert_eq!(info.average_execution_time_10th_us, 2);
    assert_eq!(info.average_delta_time_10th_us, 2);
    assert_eq!(info.moving_average_load_10th_pct, 1000); // 16*1000/16
    assert_eq!(info.max_load_10th_pct, 400_000); // 80*10000/2

    if let Some(task) = sched.task_mut(4) {
        task.moving_sum_execution_time_10th_us = 15;
        task.moving_sum_delta_time_10th_us = 8;
        task.moving_sum_states_exec_time_10th_us = 8;
        task.max_states_exec_time_us = 10;
    }
    let info = sched.info(4);
    assert_eq!(info.average_execution_time_10th_us, 1); // 15 / 8
    assert_eq!(info.average_delta_time_10th_us, 1); // 8 / 8
    assert_eq!(info.moving_average_load_10th_pct, 1000); // 8*1000/8 (Roh-Delta)
    assert_eq!(info.max_load_10th_pct, 100_000); // 10*10000/1 (Durchschnitt)

    // Ungueltige ID: leere Statistik.
    let info = sched.info(99);
    assert!(!info.is_enabled);
    assert_eq!(info.desired_period_us, 0);
    assert_eq!(info.static_priority, 0);
    assert_eq!(info.task_name, "");
    assert_eq!(info.sub_task_name, None);
    assert_eq!(info.max_execution_time_us, 0);
    assert_eq!(info.total_execution_time_us, 0);
    assert_eq!(info.average_execution_time_10th_us, 0);
    assert_eq!(info.average_delta_time_10th_us, 0);
    assert_eq!(info.latest_delta_time_us, 0);
    assert_eq!(info.moving_average_load_10th_pct, 0);
    assert_eq!(info.max_load_10th_pct, 0);
    assert_eq!(info.run_count, 0);
    assert_eq!(info.late_count, 0);
    assert_eq!(info.exec_time, 0);
}

#[test]
fn reschedule_boundaries() {
    let priorities: [i8; 8] = [
        TASK_PRIORITY_MEDIUM_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_HIGH,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_MEDIUM,
        TASK_PRIORITY_LOW,
        TASK_PRIORITY_LOW,
    ];
    let mut sched = make_scheduler(priorities);
    let clk = TestClock {
        micros: 0,
        cycles_per_us: 10,
    };
    sched.init(&clk);
    // Untergrenze genau 10, darunter und negativ wird begrenzt.
    for period in [10, 9, 0, -5] {
        sched.reschedule(2, period, &clk);
        assert_eq!(sched.attr(2).map(|a| a.period_us), Some(10));
        assert_eq!(sched.desired_period_cycles(), 100);
    }
    sched.reschedule(2, 11, &clk);
    assert_eq!(sched.attr(2).map(|a| a.period_us), Some(11));
    assert_eq!(sched.desired_period_cycles(), 110);
    sched.reschedule(2, 1000, &clk);
    assert_eq!(sched.desired_period_cycles(), 10_000);
    // Nicht-Gyro: desired_period_cycles bleibt.
    sched.reschedule(5, 11, &clk);
    assert_eq!(sched.attr(5).map(|a| a.period_us), Some(11));
    assert_eq!(sched.desired_period_cycles(), 10_000);
}
