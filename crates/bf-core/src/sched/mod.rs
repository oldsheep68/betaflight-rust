// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/scheduler/scheduler.c

pub mod queue;
pub mod run;

pub use queue::Queue;

use bf_hal_api::clock::{micros_to_cycles, Clock};

/// C: src/main/scheduler/scheduler.h:26 (`TASK_STATS_MOVING_SUM_COUNT`).
pub const TASK_STATS_MOVING_SUM_COUNT: u32 = 8;

/// C: src/main/scheduler/scheduler.h:56 (`TASK_PRIORITY_REALTIME`).
pub const TASK_PRIORITY_REALTIME: i8 = -1;

/// C: src/main/scheduler/scheduler.h:57 (`TASK_PRIORITY_LOWEST`).
pub const TASK_PRIORITY_LOWEST: i8 = 1;

/// C: src/main/scheduler/scheduler.h:58 (`TASK_PRIORITY_LOW`).
pub const TASK_PRIORITY_LOW: i8 = 2;

/// C: src/main/scheduler/scheduler.h:59 (`TASK_PRIORITY_MEDIUM`).
pub const TASK_PRIORITY_MEDIUM: i8 = 3;

/// C: src/main/scheduler/scheduler.h:60 (`TASK_PRIORITY_MEDIUM_HIGH`).
pub const TASK_PRIORITY_MEDIUM_HIGH: i8 = 4;

/// C: src/main/scheduler/scheduler.h:61 (`TASK_PRIORITY_HIGH`).
pub const TASK_PRIORITY_HIGH: i8 = 5;

/// Untergrenze für `rescheduleTask`. STM32 F4/F7/G4/H5/C5/N6 geben 10,
/// andere Plattformen 100 (`platform.h`); der Pilot ist F405.
/// Die Aufgabe nennt keinen Wert, daher wird die F4/F7-Zeile verwendet.
///
/// C: src/main/scheduler/scheduler.c:278 (`SCHEDULER_DELAY_LIMIT`).
pub const SCHEDULER_DELAY_LIMIT: i32 = 10;

/// C: src/main/scheduler/scheduler.h:33 (`SCHED_START_LOOP_MIN_US`).
const SCHED_START_LOOP_MIN_US: u32 = 1;
/// C: src/main/scheduler/scheduler.h:34 (`SCHED_START_LOOP_MAX_US`).
const SCHED_START_LOOP_MAX_US: u32 = 12;
/// C: src/main/scheduler/scheduler.h:35 (`SCHED_START_LOOP_DOWN_STEP`).
const SCHED_START_LOOP_DOWN_STEP: u32 = 50;
/// C: src/main/scheduler/scheduler.h:36 (`SCHED_START_LOOP_UP_STEP`).
const SCHED_START_LOOP_UP_STEP: u32 = 1;
/// C: src/main/scheduler/scheduler.h:38 (`TASK_GUARD_MARGIN_MIN_US`).
const TASK_GUARD_MARGIN_MIN_US: u32 = 3;
/// C: src/main/scheduler/scheduler.h:39 (`TASK_GUARD_MARGIN_MAX_US`).
const TASK_GUARD_MARGIN_MAX_US: u32 = 6;
/// C: src/main/scheduler/scheduler.h:40 (`TASK_GUARD_MARGIN_DOWN_STEP`).
const TASK_GUARD_MARGIN_DOWN_STEP: u32 = 50;
/// C: src/main/scheduler/scheduler.h:41 (`TASK_GUARD_MARGIN_UP_STEP`).
const TASK_GUARD_MARGIN_UP_STEP: u32 = 1;

/// Statische Beschreibung eines Tasks.
///
/// C: `task_attribute_t` in src/main/scheduler/scheduler.h:229.
/// `name`/`sub_name` entsprechen `taskName`/`subTaskName`,
/// `check` entspricht `checkFunc`, `run` entspricht `taskFunc`,
/// `period_us` entspricht `desiredPeriodUs`.
#[derive(Clone, Copy, Debug)]
pub struct TaskAttr<C> {
    pub name: &'static str,
    pub sub_name: Option<&'static str>,
    pub check: Option<fn(&mut C, u32, i32) -> bool>,
    pub run: fn(&mut C, u32),
    pub period_us: i32,
    pub static_priority: i8,
}

/// Laufzeit-Zustand eines Tasks.
///
/// C: `task_t` in src/main/scheduler/scheduler.h:241 ohne `attribute`;
/// die Attribute liegen getrennt in `Scheduler::attrs`. `USE_LATE_TASK_STATISTICS`
/// ist immer an.
///
/// Feldtypen: `timeUs_t` ist `u32`, `timeDelta_t` ist `i32`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Task {
    pub dynamic_priority: u16,
    pub task_age_periods: u16,
    pub task_latest_delta_time_us: i32,
    pub last_executed_at_us: u32,
    pub last_signaled_at_us: u32,
    pub last_desired_at: u32,
    pub anticipated_execution_time: u32,
    pub moving_sum_delta_time_10th_us: u32,
    pub moving_sum_execution_time_10th_us: u32,
    pub max_execution_time_us: u32,
    pub total_execution_time_us: u32,
    pub last_stats_at_us: u32,
    pub exec_time_since_states_time: u32,
    pub moving_sum_states_exec_time_10th_us: u32,
    pub max_states_exec_time_us: u32,
    pub run_count: u32,
    pub late_count: u32,
    pub exec_time: u32,
}

/// Kennungen der festen Tasks, die der Scheduler kennt.
///
/// C: `TASK_GYRO`, `TASK_FILTER`, `TASK_PID`, `TASK_RX`, `TASK_SERIAL`,
/// `TASK_OSD` in src/main/scheduler/scheduler.h:187.
#[derive(Clone, Copy, Debug)]
pub struct SchedIds {
    pub gyro: usize,
    pub filter: usize,
    pub pid: usize,
    pub rx: usize,
    pub serial: usize,
    pub osd: Option<usize>,
}

/// Statistik eines Tasks.
///
/// C: `taskInfo_t` in src/main/scheduler/scheduler.h:86.
#[derive(Clone, Copy, Debug, Default)]
pub struct TaskInfo {
    pub is_enabled: bool,
    pub desired_period_us: i32,
    pub static_priority: i8,
    pub task_name: &'static str,
    pub sub_task_name: Option<&'static str>,
    pub max_execution_time_us: u32,
    pub total_execution_time_us: u32,
    pub average_execution_time_10th_us: u32,
    pub average_delta_time_10th_us: u32,
    pub latest_delta_time_us: i32,
    pub moving_average_load_10th_pct: u32,
    pub max_load_10th_pct: u32,
    pub run_count: u32,
    pub late_count: u32,
    pub exec_time: u32,
}

/// Statistik der Check-Funktionen.
///
/// C: `cfCheckFuncInfo_t` in src/main/scheduler/scheduler.h:73.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckFuncInfo {
    pub max_execution_time_us: u32,
    pub total_execution_time_us: u32,
    pub average_execution_time_us: u32,
    pub average_delta_time_us: u32,
}

/// Scheduler-Zustand.
///
/// C: globale Variablen in src/main/scheduler/scheduler.c:85-133
/// (`currentTask`, `ignoreCurrentTaskExecRate`, `ignoreCurrentTaskExecTime`,
/// `schedLoopStart*`, `taskGuard*`, `averageSystemLoadPercent`,
/// `gyroEnabled`, `desiredPeriodCycles`, `lastTargetCycles`,
/// `skippedRxAttempts`, `skippedOSDAttempts`, die `USE_LATE_TASK_STATISTICS`-
/// Variablen, `lastFailsafeCheckMs`), `taskTotalExecutionTime` und die
/// Check-Funktions-Statistiken.
///
/// Task-IDs sind die Indizes in `attrs`/`tasks`. `N` ist `TASK_NONE`
/// und `N + 1` ist `TASK_SELF` (src/main/scheduler/scheduler.h:222).
pub struct Scheduler<C: 'static, const N: usize> {
    attrs: [TaskAttr<C>; N],
    tasks: [Task; N],
    queue: Queue<N>,
    ids: SchedIds,
    current_task: Option<usize>,
    ignore_current_task_exec_rate: bool,
    ignore_current_task_exec_time: bool,
    sched_loop_start_cycles: i32,
    sched_loop_start_min_cycles: i32,
    sched_loop_start_max_cycles: i32,
    sched_loop_start_delta_down_cycles: u32,
    sched_loop_start_delta_up_cycles: u32,
    task_guard_cycles: i32,
    task_guard_min_cycles: i32,
    task_guard_max_cycles: i32,
    task_guard_delta_down_cycles: u32,
    task_guard_delta_up_cycles: u32,
    average_system_load_percent: u16,
    gyro_enabled: bool,
    desired_period_cycles: i32,
    last_target_cycles: u32,
    skipped_rx_attempts: u8,
    skipped_osd_attempts: u8,
    late_task_count: u32,
    late_task_total: u32,
    task_count: u32,
    late_task_percentage: u32,
    next_timing_cycles: u32,
    gyro_cycles_now: i32,
    last_failsafe_check_ms: u32,
    task_total_execution_time: u32,
    system_load_last_executed_at_us: u32,
    check_func_max_execution_time_us: u32,
    check_func_total_execution_time_us: u32,
    check_func_moving_sum_execution_time_us: u32,
    check_func_moving_sum_delta_time_us: u32,
    run: run::RunState,
}

impl<C: 'static, const N: usize> Scheduler<C, N> {
    /// C: `tasks[]` / `task_attributes[]` in src/main/fc/tasks.c.
    pub fn new(attrs: [TaskAttr<C>; N], ids: SchedIds) -> Self {
        Self {
            attrs,
            tasks: core::array::from_fn(|_| Task::default()),
            queue: Queue::new(),
            ids,
            current_task: None,
            ignore_current_task_exec_rate: false,
            ignore_current_task_exec_time: false,
            sched_loop_start_cycles: 0,
            sched_loop_start_min_cycles: 0,
            sched_loop_start_max_cycles: 0,
            sched_loop_start_delta_down_cycles: 0,
            sched_loop_start_delta_up_cycles: 0,
            task_guard_cycles: 0,
            task_guard_min_cycles: 0,
            task_guard_max_cycles: 0,
            task_guard_delta_down_cycles: 0,
            task_guard_delta_up_cycles: 0,
            average_system_load_percent: 0,
            gyro_enabled: false,
            desired_period_cycles: 0,
            last_target_cycles: 0,
            skipped_rx_attempts: 0,
            skipped_osd_attempts: 0,
            late_task_count: 0,
            late_task_total: 0,
            task_count: 0,
            late_task_percentage: 0,
            next_timing_cycles: 0,
            gyro_cycles_now: 0,
            last_failsafe_check_ms: 0,
            task_total_execution_time: 0,
            system_load_last_executed_at_us: 0,
            check_func_max_execution_time_us: 0,
            check_func_total_execution_time_us: 0,
            check_func_moving_sum_execution_time_us: 0,
            check_func_moving_sum_delta_time_us: 0,
            run: run::RunState::default(),
        }
    }

    /// C: src/main/scheduler/scheduler.c:366 (`schedulerInit`).
    pub fn init(&mut self, clk: &impl Clock) {
        self.queue.clear();
        // `queueAdd(getTask(TASK_SYSTEM))`: TASK_SYSTEM ist Index 0.
        self.queue_add(0);
        self.sched_loop_start_min_cycles =
            micros_to_cycles(SCHED_START_LOOP_MIN_US, clk.cycles_per_us()) as i32;
        self.sched_loop_start_max_cycles =
            micros_to_cycles(SCHED_START_LOOP_MAX_US, clk.cycles_per_us()) as i32;
        self.sched_loop_start_cycles = self.sched_loop_start_min_cycles;
        self.sched_loop_start_delta_down_cycles =
            micros_to_cycles(1, clk.cycles_per_us()) / SCHED_START_LOOP_DOWN_STEP;
        self.sched_loop_start_delta_up_cycles =
            micros_to_cycles(1, clk.cycles_per_us()) / SCHED_START_LOOP_UP_STEP;
        self.task_guard_min_cycles =
            micros_to_cycles(TASK_GUARD_MARGIN_MIN_US, clk.cycles_per_us()) as i32;
        self.task_guard_max_cycles =
            micros_to_cycles(TASK_GUARD_MARGIN_MAX_US, clk.cycles_per_us()) as i32;
        self.task_guard_cycles = self.task_guard_min_cycles;
        self.task_guard_delta_down_cycles =
            micros_to_cycles(1, clk.cycles_per_us()) / TASK_GUARD_MARGIN_DOWN_STEP;
        self.task_guard_delta_up_cycles =
            micros_to_cycles(1, clk.cycles_per_us()) / TASK_GUARD_MARGIN_UP_STEP;
        if let Some(gyro_attr) = self.attrs.get(self.ids.gyro) {
            self.desired_period_cycles =
                micros_to_cycles(gyro_attr.period_us as u32, clk.cycles_per_us()) as i32;
        }
        self.last_target_cycles = clk.cycles();
        self.next_timing_cycles = self.last_target_cycles;
        for task_id in 0..N {
            self.reset_task_statistics(task_id);
        }
    }

    /// C: src/main/scheduler/scheduler.c:283 (`setTaskEnabled`).
    /// `TASK_SELF` (`N + 1`) bezieht sich auf den aktuellen Task.
    pub fn set_enabled(&mut self, id: usize, on: bool) {
        let Some(task_id) = self.resolve_task_id(id) else {
            return;
        };
        if on {
            // In C nur, wenn `taskFunc` gesetzt ist; hier ist `run` immer
            // ein Funktionszeiger.
            self.queue_add(task_id);
        } else {
            self.queue_remove(task_id);
        }
    }

    /// C: src/main/scheduler/scheduler.c:267 (`rescheduleTask`).
    pub fn reschedule(&mut self, id: usize, period_us: i32, clk: &impl Clock) {
        let Some(task_id) = self.resolve_task_id(id) else {
            return;
        };
        if let Some(attr) = self.attrs.get_mut(task_id) {
            // Limit delay to 100us (10 kHz) to prevent scheduler clogging
            attr.period_us = if period_us < SCHEDULER_DELAY_LIMIT {
                SCHEDULER_DELAY_LIMIT
            } else {
                period_us
            };
        }
        // Catch the case where the gyro loop is adjusted
        if id == self.ids.gyro {
            if let Some(gyro_attr) = self.attrs.get(self.ids.gyro) {
                self.desired_period_cycles =
                    micros_to_cycles(gyro_attr.period_us as u32, clk.cycles_per_us()) as i32;
            }
        }
    }

    /// C: src/main/scheduler/scheduler.c:235 (`getTaskInfo`).
    /// Ungültige IDs geben eine leere Statistik zurück.
    pub fn info(&self, id: usize) -> TaskInfo {
        let (Some(task), Some(attr)) = (self.tasks.get(id), self.attrs.get(id)) else {
            return TaskInfo::default();
        };
        let average_execution_time_10th_us =
            task.moving_sum_execution_time_10th_us / TASK_STATS_MOVING_SUM_COUNT;
        let average_delta_time_10th_us =
            task.moving_sum_delta_time_10th_us / TASK_STATS_MOVING_SUM_COUNT;
        TaskInfo {
            is_enabled: id <= u8::MAX as usize && self.queue.contains(id as u8),
            desired_period_us: attr.period_us,
            static_priority: attr.static_priority,
            task_name: attr.name,
            sub_task_name: attr.sub_name,
            max_execution_time_us: task.max_execution_time_us,
            total_execution_time_us: task.total_execution_time_us,
            average_execution_time_10th_us,
            average_delta_time_10th_us,
            latest_delta_time_us: task.task_latest_delta_time_us,
            moving_average_load_10th_pct: task
                .moving_sum_states_exec_time_10th_us
                .wrapping_mul(1000)
                .checked_div(task.moving_sum_delta_time_10th_us)
                .unwrap_or(0),
            max_load_10th_pct: task
                .max_states_exec_time_us
                .wrapping_mul(10000)
                .checked_div(average_delta_time_10th_us)
                .unwrap_or(0),
            run_count: task.run_count,
            late_count: task.late_count,
            exec_time: task.exec_time,
        }
    }

    /// C: src/main/scheduler/scheduler.c:220 (`getCheckFuncInfo`).
    pub fn check_func_info(&self) -> CheckFuncInfo {
        CheckFuncInfo {
            max_execution_time_us: self.check_func_max_execution_time_us,
            total_execution_time_us: self.check_func_total_execution_time_us,
            average_execution_time_us: self.check_func_moving_sum_execution_time_us
                / TASK_STATS_MOVING_SUM_COUNT,
            average_delta_time_us: self.check_func_moving_sum_delta_time_us
                / TASK_STATS_MOVING_SUM_COUNT,
        }
    }

    /// C: src/main/scheduler/scheduler.c:200 (`taskSystemLoad`).
    /// `cmpTimeUs` ist `a.wrapping_sub(b) as i32`; der Divisor wird
    /// wie in C als `u32` ausgewertet.
    pub fn task_system_load(&mut self, current_time_us: u32) {
        let delta_time = current_time_us.wrapping_sub(self.system_load_last_executed_at_us) as i32;
        if delta_time != 0 {
            self.average_system_load_percent =
                (100u32.wrapping_mul(self.task_total_execution_time) / (delta_time as u32)) as u16;
            self.task_total_execution_time = 0;
            self.system_load_last_executed_at_us = current_time_us;
        } else {
            self.ignore_task_exec_time();
        }
    }

    /// C: src/main/scheduler/scheduler.c:217 (`getCpuPercentageLate`).
    /// `USE_LATE_TASK_STATISTICS` ist immer an.
    pub fn cpu_percentage_late(&self) -> u32 {
        self.late_task_percentage
    }

    /// C: src/main/scheduler/scheduler.c:301 (`schedulerIgnoreTaskStateTime`).
    pub fn ignore_task_state_time(&mut self) {
        self.ignore_current_task_exec_rate = true;
        self.ignore_current_task_exec_time = true;
    }

    /// C: src/main/scheduler/scheduler.c:307 (`schedulerIgnoreTaskExecRate`).
    pub fn ignore_task_exec_rate(&mut self) {
        self.ignore_current_task_exec_rate = true;
    }

    /// C: src/main/scheduler/scheduler.c:312 (`schedulerIgnoreTaskExecTime`).
    pub fn ignore_task_exec_time(&mut self) {
        self.ignore_current_task_exec_time = true;
    }

    /// C: src/main/scheduler/scheduler.c:317 (`schedulerGetIgnoreTaskExecTime`).
    pub fn get_ignore_task_exec_time(&self) -> bool {
        self.ignore_current_task_exec_time
    }

    /// C: src/main/scheduler/scheduler.c:322 (`schedulerResetTaskStatistics`).
    pub fn reset_task_statistics(&mut self, id: usize) {
        let Some(task_id) = self.resolve_task_id(id) else {
            return;
        };
        if let Some(task) = self.tasks.get_mut(task_id) {
            task.anticipated_execution_time = 0;
            task.moving_sum_delta_time_10th_us = 0;
            task.total_execution_time_us = 0;
            task.max_execution_time_us = 0;
            task.max_states_exec_time_us = 0;
        }
    }

    /// C: src/main/scheduler/scheduler.c:341 (`schedulerResetTaskMaxExecutionTime`).
    /// Bei `TASK_SELF` (`N + 1`) setzt C nur die beiden Max-Werte zurück;
    /// `late_count` und `run_count` bleiben unverändert.
    pub fn reset_task_max_execution_time(&mut self, id: usize) {
        let Some(task_id) = self.resolve_task_id(id) else {
            return;
        };
        if let Some(task) = self.tasks.get_mut(task_id) {
            task.max_execution_time_us = 0;
            task.max_states_exec_time_us = 0;
            if id != N + 1 {
                task.late_count = 0;
                task.run_count = 0;
            }
        }
    }

    /// C: src/main/scheduler/scheduler.c:361 (`schedulerResetCheckFunctionMaxExecutionTime`).
    pub fn reset_check_function_max_execution_time(&mut self) {
        self.check_func_max_execution_time_us = 0;
    }

    /// Setzt die Check-Funktions-Statistiken, die die Hauptschleife
    /// (T-230) fortlaufend aktualisiert.
    pub fn set_check_func_stats(
        &mut self,
        max_execution_time_us: u32,
        total_execution_time_us: u32,
        moving_sum_execution_time_us: u32,
        moving_sum_delta_time_us: u32,
    ) {
        self.check_func_max_execution_time_us = max_execution_time_us;
        self.check_func_total_execution_time_us = total_execution_time_us;
        self.check_func_moving_sum_execution_time_us = moving_sum_execution_time_us;
        self.check_func_moving_sum_delta_time_us = moving_sum_delta_time_us;
    }

    /// `taskTotalExecutionTime`, die die Hauptschleife (T-230) sammelt.
    pub fn set_task_total_execution_time(&mut self, value: u32) {
        self.task_total_execution_time = value;
    }

    /// C: src/main/scheduler/scheduler.c:300 (`getTaskDeltaTimeUs`).
    pub fn task_delta_time_us(&self, id: usize) -> i32 {
        self.resolve_task_id(id)
            .and_then(|task_id| self.tasks.get(task_id))
            .map_or(0, |task| task.task_latest_delta_time_us)
    }

    /// Anzahl eingetragener Tasks.
    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    /// Eingetragene Task-IDs in Warteschlangen-Reihenfolge.
    pub fn queue_ids(&self) -> &[u8] {
        self.queue.ids()
    }

    /// Ob ein Task eingetragen ist.
    pub fn is_enabled(&self, id: usize) -> bool {
        self.queue.contains(id as u8)
    }

    /// Statistik eines Tasks, falls die ID gültig ist.
    pub fn task(&self, id: usize) -> Option<&Task> {
        self.tasks.get(id)
    }

    /// Mutierbarer Zugriff auf die Statistik eines Tasks.
    pub fn task_mut(&mut self, id: usize) -> Option<&mut Task> {
        self.tasks.get_mut(id)
    }

    /// Attribute eines Tasks, falls die ID gültig ist.
    pub fn attr(&self, id: usize) -> Option<&TaskAttr<C>> {
        self.attrs.get(id)
    }

    /// Aktueller Task (`currentTask`).
    pub fn current_task(&self) -> Option<usize> {
        self.current_task
    }

    /// Setzt den aktuellen Task (`currentTask`).
    pub fn set_current_task(&mut self, id: Option<usize>) {
        self.current_task = id;
    }

    /// `averageSystemLoadPercent`.
    pub fn average_system_load_percent(&self) -> u16 {
        self.average_system_load_percent
    }

    /// `desiredPeriodCycles` in Zyklen.
    pub fn desired_period_cycles(&self) -> i32 {
        self.desired_period_cycles
    }

    /// `ignoreCurrentTaskExecRate`.
    pub fn get_ignore_task_exec_rate(&self) -> bool {
        self.ignore_current_task_exec_rate
    }

    /// `schedLoopStartCycles`.
    pub fn sched_loop_start_cycles(&self) -> i32 {
        self.sched_loop_start_cycles
    }

    /// `schedLoopStartMinCycles`.
    pub fn sched_loop_start_min_cycles(&self) -> i32 {
        self.sched_loop_start_min_cycles
    }

    /// `schedLoopStartMaxCycles`.
    pub fn sched_loop_start_max_cycles(&self) -> i32 {
        self.sched_loop_start_max_cycles
    }

    /// `schedLoopStartDeltaDownCycles`.
    pub fn sched_loop_start_delta_down_cycles(&self) -> u32 {
        self.sched_loop_start_delta_down_cycles
    }

    /// `schedLoopStartDeltaUpCycles`.
    pub fn sched_loop_start_delta_up_cycles(&self) -> u32 {
        self.sched_loop_start_delta_up_cycles
    }

    /// `taskGuardCycles`.
    pub fn task_guard_cycles(&self) -> i32 {
        self.task_guard_cycles
    }

    /// `taskGuardMinCycles`.
    pub fn task_guard_min_cycles(&self) -> i32 {
        self.task_guard_min_cycles
    }

    /// `taskGuardMaxCycles`.
    pub fn task_guard_max_cycles(&self) -> i32 {
        self.task_guard_max_cycles
    }

    /// `taskGuardDeltaDownCycles`.
    pub fn task_guard_delta_down_cycles(&self) -> u32 {
        self.task_guard_delta_down_cycles
    }

    /// `taskGuardDeltaUpCycles`.
    pub fn task_guard_delta_up_cycles(&self) -> u32 {
        self.task_guard_delta_up_cycles
    }

    /// `lastTargetCycles`.
    pub fn last_target_cycles(&self) -> u32 {
        self.last_target_cycles
    }

    /// `nextTimingCycles`.
    pub fn next_timing_cycles(&self) -> u32 {
        self.next_timing_cycles
    }

    /// `lastFailsafeCheckMs`.
    pub fn last_failsafe_check_ms(&self) -> u32 {
        self.last_failsafe_check_ms
    }

    /// `taskTotalExecutionTime`.
    pub fn task_total_execution_time(&self) -> u32 {
        self.task_total_execution_time
    }

    /// `checkFuncMaxExecutionTimeUs`.
    pub fn check_func_max_execution_time_us(&self) -> u32 {
        self.check_func_max_execution_time_us
    }

    /// `checkFuncTotalExecutionTimeUs`.
    pub fn check_func_total_execution_time_us(&self) -> u32 {
        self.check_func_total_execution_time_us
    }

    /// `checkFuncMovingSumExecutionTimeUs`.
    pub fn check_func_moving_sum_execution_time_us(&self) -> u32 {
        self.check_func_moving_sum_execution_time_us
    }

    /// `checkFuncMovingSumDeltaTimeUs`.
    pub fn check_func_moving_sum_delta_time_us(&self) -> u32 {
        self.check_func_moving_sum_delta_time_us
    }

    fn resolve_task_id(&self, id: usize) -> Option<usize> {
        if id < N {
            Some(id)
        } else if id == N + 1 {
            self.current_task
        } else {
            None
        }
    }

    fn queue_add(&mut self, id: usize) -> bool {
        let Some(attr) = self.attrs.get(id) else {
            return false;
        };
        if id > u8::MAX as usize {
            return false;
        }
        self.queue.add(id as u8, attr.static_priority, |existing| {
            self.attrs
                .get(existing as usize)
                .map(|attr| attr.static_priority)
        })
    }

    fn queue_remove(&mut self, id: usize) -> bool {
        if id > u8::MAX as usize {
            return false;
        }
        self.queue.remove(id as u8)
    }
}
