// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/scheduler/scheduler.c

use super::{Scheduler, TASK_PRIORITY_REALTIME, TASK_STATS_MOVING_SUM_COUNT};
use bf_hal_api::clock::{micros_to_cycles, Clock};

/// C: src/main/scheduler/scheduler.h:51 (`TASK_EXEC_TIME_SHIFT`).
pub const TASK_EXEC_TIME_SHIFT: u32 = 7;
/// C: src/main/scheduler/scheduler.h:57 (`TASK_EXEC_TIME_CLAMP_US`).
/// Nur SITL setzt 100; auf dem F405 ist es 0, also keine Begrenzung.
pub const TASK_EXEC_TIME_CLAMP_US: u32 = 0;
/// C: src/main/scheduler/scheduler.h:35 (`SCHED_TASK_DEFER_MASK`).
pub const SCHED_TASK_DEFER_MASK: u32 = 0x07;
/// C: src/main/scheduler/scheduler.h:47 (`CHECK_GUARD_MARGIN_US`).
pub const CHECK_GUARD_MARGIN_US: u32 = 2;
/// C: src/main/scheduler/scheduler.h:63 (`TASK_AGE_EXPEDITE_COUNT`).
pub const TASK_AGE_EXPEDITE_COUNT: u16 = 1;
/// C: src/main/scheduler/scheduler.h:64 (`TASK_AGE_EXPEDITE_SCALE`).
pub const TASK_AGE_EXPEDITE_SCALE: f32 = 0.9;
/// C: src/main/scheduler/scheduler.h:67 (`GYRO_RATE_COUNT`).
pub const GYRO_RATE_COUNT: u32 = 25000;
/// C: src/main/scheduler/scheduler.h:68 (`GYRO_LOCK_COUNT`).
pub const GYRO_LOCK_COUNT: u32 = 50;
/// C: src/main/flight/failsafe.h:31 (`PERIOD_RXDATA_FAILURE`).
pub const PERIOD_RXDATA_FAILURE: i32 = 10;

/// `DEBUG_SCHEDULER` in `Scheduler::debug` (build/debug.h).
pub const DEBUG_SCHEDULER: usize = 0;
/// `DEBUG_SCHEDULER_DETERMINISM` in `Scheduler::debug`.
pub const DEBUG_SCHEDULER_DETERMINISM: usize = 1;
/// `DEBUG_TIMING_ACCURACY` in `Scheduler::debug`.
pub const DEBUG_TIMING_ACCURACY: usize = 2;
/// `DEBUG_TASK` in `Scheduler::debug`.
pub const DEBUG_TASK: usize = 3;

/// Gyro-EXTI-Information, die der Kontext aus `gyroActiveDev()` liefert.
///
/// C: `gyroDev_t` in src/main/drivers/accgyro/accgyro.h
/// (`gyroModeSPI != GYRO_EXTI_NO_INT`, `detectedEXTI`,
/// `gyroSyncEXTI`, `gyroShortPeriod != 0`).
#[derive(Clone, Copy, Debug)]
pub struct GyroSync {
    pub has_exti: bool,
    pub detected_exti: u32,
    pub sync_exti_cycles: u32,
    pub short_period: bool,
}

/// Kontext-Hooks der Hauptschleife.
///
/// C: `gyroFilterReady`, `pidLoopReady`, `gyroActiveDev`,
/// `rxFrameCheck`, `failsafeCheckDataFailurePeriod` und
/// `failsafeUpdateState` in src/main/scheduler/scheduler.c.
pub trait SchedHooks {
    /// C: `gyroFilterReady()`.
    fn filter_ready(&mut self) -> bool;
    /// C: `pidLoopReady()`.
    fn pid_ready(&mut self) -> bool;
    /// C: `gyroActiveDev()`.
    fn gyro_sync(&self) -> GyroSync;
    /// C: `rxFrameCheck(currentTimeUs, cmpTimeUs(...))`.
    fn rx_frame_check(&mut self, now_us: u32, delta_us: i32) -> bool;
    /// C: `failsafeCheckDataFailurePeriod()` + `failsafeUpdateState()`.
    fn failsafe_tick(&mut self);
    /// Anforderung von `taskSystemLoad`, die ein Task (in C direkt
    /// im `taskFunc`) setzt. `step` führt sie direkt nach dem Task
    /// aus, bevor die Ausführungszeit gemessen wird; der Wert ist
    /// die übergebene Startzeit `currentTimeBeforeTaskCallUs`.
    /// C: `taskSystemLoad()` in src/main/scheduler/scheduler.c:200.
    fn take_system_load_request(&mut self) -> Option<u32> {
        None
    }
    /// Nach jeder Messung der Gyrorate: Solltakt durch gemessenen Takt.
    /// C: `schedulerGetCycleTimeMultiplier()` (scheduler.c:859)
    fn set_cycle_time_multiplier(&mut self, _multiplier: f32) {}
    /// Direkt vor jedem Task: seine erwartete Ausführungszeit.
    /// C: `schedulerGetNextStateTime()`, das der Task dort selbst liest.
    fn set_anticipated_time(&mut self, _anticipated_us: i32) {}
    /// Direkt nach jedem Task: was er in C selbst am Scheduler einstellt.
    fn take_task_timing(&mut self) -> TaskTiming {
        TaskTiming::default()
    }
}

/// Einstellungen eines Tasks an seiner eigenen Zeitbuchführung.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskTiming {
    /// C: `schedulerIgnoreTaskExecRate()`
    pub ignore_exec_rate: bool,
    /// C: `schedulerIgnoreTaskExecTime()`
    pub ignore_exec_time: bool,
    /// C: `schedulerSetNextStateTime()`
    pub next_state_time: Option<i32>,
}

/// C: src/main/common/time.h:48 (`cmpTimeUs`).
fn cmp_time_us(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: src/main/common/time.h:50 (`cmpTimeCycles`).
fn cmp_time_cycles(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: src/main/common/utils.h:128 (`cmp32`).
fn cmp32(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `clockCyclesTo10thMicros` (platform/common/stm32/system.c:189,
/// driver.c: `10 * c / 168`).
fn cycles_to_10th_micros(c: i32, clk: &impl Clock) -> i32 {
    c.wrapping_mul(10) / (clk.cycles_per_us() as i32)
}

/// C: `clockCyclesTo100thMicros` (platform/common/stm32/system.c:195,
/// driver.c: `100 * c / 168`).
fn cycles_to_100th_micros(c: i32, clk: &impl Clock) -> i32 {
    c.wrapping_mul(100) / (clk.cycles_per_us() as i32)
}

/// Zustand der Hauptschleife, der in C als statische / globale
/// Variablen in `scheduler()` und `schedulerExecuteTask()` liegt.
/// Liegt als Feld `run` in `Scheduler`.
#[derive(Debug)]
pub struct RunState {
    /// `static uint32_t checkCycles` in `scheduler()`.
    check_cycles: u32,
    /// `static uint32_t scheduleCount` in `scheduler()`.
    schedule_count: u32,
    /// `static uint32_t gyroCyclesMean` (USE_LATE_TASK_STATISTICS).
    gyro_cycles_mean: u32,
    /// `static uint32_t gyroCyclesCount` (USE_LATE_TASK_STATISTICS).
    gyro_cycles_count: u32,
    /// `static uint64_t gyroCyclesTotal` (USE_LATE_TASK_STATISTICS).
    gyro_cycles_total: u64,
    /// `static float devSquared` (USE_LATE_TASK_STATISTICS).
    dev_squared: f32,
    /// `static timeDelta_t taskNextStateTime`.
    task_next_state_time: i32,
    /// Statische Variablen im EXTI-Zweig von `scheduler()`.
    terminal_gyro_rate_count: u32,
    sample_rate_start_cycles: i32,
    terminal_gyro_lock_count: u32,
    acc_gyro_skew: i32,
    min_gyro_period: i32,
    max_gyro_period: i32,
    last_gyro_sync_exti: u32,
    /// `debug[mode][index]` (`DEBUG_SET`); Modus-Umschalten folgt in M2.
    debug: [[i32; 8]; 4],
    /// `schedulerConfig()->rxRelaxDeterminism` / `osdRelaxDeterminism`
    /// und `debugTask` (Reset-Template, driver.c: {25, 25, 10, 0}).
    rx_relax_determinism: u16,
    osd_relax_determinism: u16,
    debug_task: u8,
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            check_cycles: 0,
            schedule_count: 0,
            gyro_cycles_mean: 0,
            gyro_cycles_count: 0,
            gyro_cycles_total: 0,
            dev_squared: 0.0,
            task_next_state_time: 0,
            terminal_gyro_rate_count: 0,
            sample_rate_start_cycles: 0,
            terminal_gyro_lock_count: 0,
            acc_gyro_skew: 0,
            min_gyro_period: i32::MAX,
            max_gyro_period: i32::MIN,
            last_gyro_sync_exti: 0,
            debug: [[0; 8]; 4],
            rx_relax_determinism: 25,
            osd_relax_determinism: 25,
            debug_task: 0,
        }
    }
}

impl<C: 'static + SchedHooks, const N: usize> Scheduler<C, N> {
    /// C: src/main/scheduler/scheduler.c:849 (`schedulerEnableGyro`).
    pub fn enable_gyro(&mut self) {
        self.gyro_enabled = true;
    }

    /// C: `schedulerConfig()` (src/main/pg/scheduler.h). Vorgabe wie im
    /// Reset-Template: 25, 25, `TASK_SYSTEM`.
    pub fn set_config(&mut self, rx_relax: u16, osd_relax: u16, debug_task: u8) {
        self.run.rx_relax_determinism = rx_relax;
        self.run.osd_relax_determinism = osd_relax;
        self.run.debug_task = debug_task;
    }

    /// RX- und OSD-Wert aus [`Self::set_config`].
    pub fn relax_determinism(&self) -> (u16, u16) {
        (
            self.run.rx_relax_determinism,
            self.run.osd_relax_determinism,
        )
    }

    /// `debug[mode][index]`; `mode` ist eine der Konstanten `DEBUG_*`.
    pub fn debug_values(&self) -> &[[i32; 8]; 4] {
        &self.run.debug
    }

    /// C: src/main/scheduler/scheduler.c:403 (`schedulerSetNextStateTime`).
    pub fn set_next_state_time(&mut self, next_state_time: i32) {
        self.run.task_next_state_time = next_state_time;
    }

    /// C: src/main/scheduler/scheduler.c:407 (`schedulerGetNextStateTime`).
    pub fn get_next_state_time(&self) -> u32 {
        self.current_task
            .and_then(|id| self.tasks.get(id))
            .map_or(0, |task| {
                task.anticipated_execution_time >> TASK_EXEC_TIME_SHIFT
            })
    }

    /// C: src/main/scheduler/scheduler.c:503 (`scheduler`).
    /// Ein Aufruf entspricht einem Aufruf von `scheduler()`.
    /// `clk.cycles()` und `clk.micros()` werden an denselben Stellen
    /// aufgerufen wie `getCycleCounter()` und `micros()` im C-Code.
    pub fn step(&mut self, ctx: &mut C, clk: &impl Clock) {
        // C: `schedulerStartTimeUs = micros()` (`#if !defined(UNIT_TEST)`).
        let scheduler_start_time_us = clk.micros();
        let mut task_execution_time_us: u32 = 0;
        let mut next_target_cycles: u32 = 0;
        let mut first_scheduling_opportunity = false;

        if self.gyro_enabled {
            let (exec_time, first, next_target) = self.gyro_phase(ctx, clk);
            task_execution_time_us = task_execution_time_us.wrapping_add(exec_time);
            first_scheduling_opportunity = first;
            next_target_cycles = next_target;
        }

        task_execution_time_us = task_execution_time_us.wrapping_add(self.checker_phase(
            ctx,
            clk,
            next_target_cycles,
            first_scheduling_opportunity,
        ));

        self.debug_set(
            DEBUG_SCHEDULER,
            2,
            clk.micros()
                .wrapping_sub(scheduler_start_time_us)
                .wrapping_sub(task_execution_time_us) as i32,
        );
        self.run.schedule_count = self.run.schedule_count.wrapping_add(1);
    }

    /// Gyro-Zweig von `scheduler()` (Zeilen 530-718).
    /// Gibt `(taskExecutionTimeUs, firstSchedulingOpportunity,
    /// nextTargetCycles)` zurück; bei deaktiviertem Gyro
    /// `(0, false, 0)`.
    fn gyro_phase(&mut self, ctx: &mut C, clk: &impl Clock) -> (u32, bool, u32) {
        let mut next_target_cycles = self
            .last_target_cycles
            .wrapping_add(self.desired_period_cycles as u32);
        let mut now_cycles = clk.cycles();
        let mut sched_loop_remaining_cycles = cmp_time_cycles(next_target_cycles, now_cycles);

        if sched_loop_remaining_cycles < -self.desired_period_cycles {
            // `nextTargetCycles += desiredPeriodCycles * (1 + (schedLoopRemainingCycles / -desiredPeriodCycles))`
            let add = self
                .desired_period_cycles
                .wrapping_mul(1 + sched_loop_remaining_cycles / -self.desired_period_cycles);
            next_target_cycles = next_target_cycles.wrapping_add(add as u32);
            sched_loop_remaining_cycles = cmp_time_cycles(next_target_cycles, now_cycles);
        }

        if sched_loop_remaining_cycles < self.sched_loop_start_min_cycles
            && self.sched_loop_start_cycles < self.sched_loop_start_max_cycles
        {
            self.sched_loop_start_cycles = self
                .sched_loop_start_cycles
                .wrapping_add(self.sched_loop_start_delta_up_cycles as i32);
        }

        if sched_loop_remaining_cycles < self.sched_loop_start_cycles {
            if self.sched_loop_start_cycles > self.sched_loop_start_min_cycles {
                self.sched_loop_start_cycles = self
                    .sched_loop_start_cycles
                    .wrapping_sub(self.sched_loop_start_delta_down_cycles as i32);
            }
            while sched_loop_remaining_cycles > 0 {
                now_cycles = clk.cycles();
                sched_loop_remaining_cycles = cmp_time_cycles(next_target_cycles, now_cycles);
            }
            let (exec_time, first) = self.gyro_realtime(ctx, clk, next_target_cycles, now_cycles);
            self.gyro_lock(ctx, clk, next_target_cycles, now_cycles);
            return (exec_time, first, next_target_cycles);
        }
        (0, false, next_target_cycles)
    }

    /// Realtime-Tasks und Statistik nach der Warte-Schleife
    /// (Zeilen 564-640).
    /// Gibt `(taskExecutionTimeUs, firstSchedulingOpportunity)` zurück.
    fn gyro_realtime(
        &mut self,
        ctx: &mut C,
        clk: &impl Clock,
        next_target_cycles: u32,
        now_cycles: u32,
    ) -> (u32, bool) {
        let current_time_us = clk.micros();
        let mut task_execution_time_us: u32 = 0;
        task_execution_time_us = task_execution_time_us.wrapping_add(self.execute(
            self.ids.gyro,
            current_time_us,
            ctx,
            clk,
        ));
        if ctx.filter_ready() {
            task_execution_time_us = task_execution_time_us.wrapping_add(self.execute(
                self.ids.filter,
                current_time_us,
                ctx,
                clk,
            ));
        }
        if ctx.pid_ready() {
            task_execution_time_us = task_execution_time_us.wrapping_add(self.execute(
                self.ids.pid,
                current_time_us,
                ctx,
                clk,
            ));
        }
        let rx_last_executed_at_us = self
            .tasks
            .get(self.ids.rx)
            .map_or(0, |task| task.last_executed_at_us);
        ctx.rx_frame_check(
            current_time_us,
            cmp_time_us(current_time_us, rx_last_executed_at_us),
        );

        if cmp32(clk.millis(), self.last_failsafe_check_ms) > PERIOD_RXDATA_FAILURE {
            ctx.failsafe_tick();
            self.last_failsafe_check_ms = clk.millis();
        }
        let first_scheduling_opportunity = true;

        self.gyro_cycles_now = cmp_time_cycles(now_cycles, self.last_target_cycles);
        self.run.gyro_cycles_total = self
            .run
            .gyro_cycles_total
            .wrapping_add(self.gyro_cycles_now as u64);
        self.run.gyro_cycles_count = self.run.gyro_cycles_count.wrapping_add(1);
        self.debug_set(
            DEBUG_SCHEDULER_DETERMINISM,
            0,
            cycles_to_10th_micros(self.gyro_cycles_now, clk),
        );
        let deviation_cycles = self
            .gyro_cycles_now
            .wrapping_sub(self.run.gyro_cycles_mean as i32);
        // F-012: Streuung in `f32` rechnen (`deviationCycles * deviationCycles`
        // in `int32_t` lief über).
        let deviation = deviation_cycles as f32;
        self.run.dev_squared += deviation * deviation;
        self.debug_set(
            DEBUG_TIMING_ACCURACY,
            0,
            self.average_system_load_percent as i32,
        );

        if cmp_time_cycles(self.next_timing_cycles, now_cycles) < 0 {
            self.next_timing_cycles = self
                .next_timing_cycles
                .wrapping_add(micros_to_cycles(1_000_000, clk.cycles_per_us()));
            self.debug_set(DEBUG_TIMING_ACCURACY, 1, self.late_task_count as i32);
            self.debug_set(
                DEBUG_TIMING_ACCURACY,
                2,
                cycles_to_10th_micros(self.late_task_total as i32, clk),
            );
            self.debug_set(DEBUG_TIMING_ACCURACY, 3, self.task_count as i32);
            // F-002: `1000 * lateTaskCount / taskCount` ohne Prüfung
            // auf `taskCount == 0` (erster Gyro-Durchlauf).
            self.late_task_percentage = 1000u32
                .wrapping_mul(self.late_task_count)
                .checked_div(self.task_count)
                .unwrap_or(0);
            self.debug_set(DEBUG_TIMING_ACCURACY, 4, self.late_task_percentage as i32);
            let gyro_cycles_std_dev =
                libm::sqrtf(self.run.dev_squared / self.run.gyro_cycles_count as f32);
            let gyro_cycles_std_dev_100thus =
                cycles_to_100th_micros(gyro_cycles_std_dev as i32, clk);
            self.debug_set(DEBUG_TIMING_ACCURACY, 7, gyro_cycles_std_dev_100thus);
            self.debug_set(DEBUG_SCHEDULER_DETERMINISM, 7, gyro_cycles_std_dev_100thus);
            self.run.gyro_cycles_mean =
                (self.run.gyro_cycles_total / self.run.gyro_cycles_count as u64) as u32;
            self.run.dev_squared = 0.0;
            self.run.gyro_cycles_total = 0;
            self.run.gyro_cycles_count = 0;
            self.late_task_count = 0;
            self.late_task_total = 0;
            self.task_count = 0;
        }
        self.last_target_cycles = next_target_cycles;
        (task_execution_time_us, first_scheduling_opportunity)
    }

    /// EXTI-Kopplung nach `lastTargetCycles = nextTargetCycles`
    /// (Zeilen 641-717).
    fn gyro_lock(
        &mut self,
        ctx: &mut C,
        clk: &impl Clock,
        next_target_cycles: u32,
        now_cycles: u32,
    ) {
        let gyro = ctx.gyro_sync();
        if !gyro.has_exti {
            return;
        }
        if self.run.terminal_gyro_rate_count == 0 {
            self.run.terminal_gyro_rate_count = gyro.detected_exti.wrapping_add(GYRO_RATE_COUNT);
            self.run.sample_rate_start_cycles = now_cycles as i32;
        }
        if gyro.detected_exti >= self.run.terminal_gyro_rate_count {
            let sample_cycles = now_cycles.wrapping_sub(self.run.sample_rate_start_cycles as u32);
            self.desired_period_cycles = (sample_cycles / GYRO_RATE_COUNT) as i32;
            if let Some(gyro_attr) = self.attrs.get(self.ids.gyro) {
                if self.desired_period_cycles > 0 {
                    let wanted = micros_to_cycles(gyro_attr.period_us as u32, clk.cycles_per_us());
                    ctx.set_cycle_time_multiplier(
                        wanted as f32 / self.desired_period_cycles as f32,
                    );
                }
            }
            self.run.sample_rate_start_cycles = now_cycles as i32;
            self.run.terminal_gyro_rate_count = self
                .run
                .terminal_gyro_rate_count
                .wrapping_add(GYRO_RATE_COUNT);
        }
        let mut gyro_skew = if self.desired_period_cycles != 0 {
            cmp_time_cycles(next_target_cycles, gyro.sync_exti_cycles) % self.desired_period_cycles
        } else {
            0
        };
        if gyro_skew > self.desired_period_cycles / 2 {
            gyro_skew = gyro_skew.wrapping_sub(self.desired_period_cycles);
        }
        self.run.acc_gyro_skew = self.run.acc_gyro_skew.wrapping_add(gyro_skew);
        self.gyro_cycles_now = cmp_time_cycles(gyro.sync_exti_cycles, self.run.last_gyro_sync_exti);
        if self.gyro_cycles_now != 0 {
            self.run.last_gyro_sync_exti = gyro.sync_exti_cycles;
            // Der Gyro meldet nur jeden achten Zeitpunkt.
            if gyro.short_period {
                self.gyro_cycles_now /= 8;
            }
            if self.gyro_cycles_now < self.run.min_gyro_period {
                self.run.min_gyro_period = self.gyro_cycles_now;
            }
            if self.gyro_cycles_now > self.run.max_gyro_period
                && self.gyro_cycles_now < self.run.min_gyro_period + self.run.min_gyro_period / 2
            {
                self.run.max_gyro_period = self.gyro_cycles_now;
            }
        }
        if self.run.terminal_gyro_lock_count == 0 {
            self.run.terminal_gyro_lock_count = gyro.detected_exti.wrapping_add(GYRO_LOCK_COUNT);
        }
        if gyro.detected_exti >= self.run.terminal_gyro_lock_count {
            self.run.terminal_gyro_lock_count = self
                .run
                .terminal_gyro_lock_count
                .wrapping_add(GYRO_LOCK_COUNT);
            self.last_target_cycles = self
                .last_target_cycles
                .wrapping_sub((self.run.acc_gyro_skew / GYRO_LOCK_COUNT as i32) as u32);
            self.debug_set(
                DEBUG_SCHEDULER_DETERMINISM,
                3,
                cycles_to_10th_micros(self.run.acc_gyro_skew / GYRO_LOCK_COUNT as i32, clk),
            );
            self.debug_set(
                DEBUG_SCHEDULER_DETERMINISM,
                4,
                cycles_to_100th_micros(self.run.min_gyro_period, clk),
            );
            self.debug_set(
                DEBUG_SCHEDULER_DETERMINISM,
                5,
                cycles_to_100th_micros(self.run.max_gyro_period, clk),
            );
            self.debug_set(
                DEBUG_SCHEDULER_DETERMINISM,
                6,
                cycles_to_100th_micros(
                    self.run
                        .max_gyro_period
                        .wrapping_sub(self.run.min_gyro_period),
                    clk,
                ),
            );
            self.run.min_gyro_period = i32::MAX;
            self.run.max_gyro_period = i32::MIN;
            self.run.acc_gyro_skew = 0;
        }
    }

    /// Checker-Zweig (Zeilen 719-837).
    /// Gibt die im Checker ausgeführte `taskExecutionTimeUs` zurück.
    fn checker_phase(
        &mut self,
        ctx: &mut C,
        clk: &impl Clock,
        next_target_cycles: u32,
        first_scheduling_opportunity: bool,
    ) -> u32 {
        let now_cycles = clk.cycles();
        let sched_loop_remaining_cycles = cmp_time_cycles(next_target_cycles, now_cycles);
        if self.gyro_enabled
            && sched_loop_remaining_cycles
                <= (micros_to_cycles(CHECK_GUARD_MARGIN_US, clk.cycles_per_us()) as i32)
        {
            return 0;
        }
        let current_time_us = clk.micros();
        let (selected_task, selected_task_dynamic_priority) =
            self.update_priorities(ctx, clk, current_time_us, sched_loop_remaining_cycles);
        self.run.check_cycles = cmp_time_cycles(clk.cycles(), now_cycles) as u32;
        let Some(selected_id) = selected_task else {
            return 0;
        };
        let _ = selected_task_dynamic_priority;
        self.run_selected(
            ctx,
            clk,
            selected_id,
            current_time_us,
            next_target_cycles,
            first_scheduling_opportunity,
        )
    }

    /// Prioritäts-Update über die Warteschlange (Zeilen 726-770).
    /// Gibt `(selectedTask, selectedTaskDynamicPriority)` zurück.
    fn update_priorities(
        &mut self,
        ctx: &mut C,
        clk: &impl Clock,
        current_time_us: u32,
        sched_loop_remaining_cycles: i32,
    ) -> (Option<usize>, u16) {
        let mut selected_task: Option<usize> = None;
        let mut selected_task_dynamic_priority: u16 = 0;
        let mut iter_id = self.queue.first();
        while let Some(id_u8) = iter_id {
            let id = id_u8 as usize;
            let Some(attr_ref) = self.attrs.get(id) else {
                iter_id = self.queue.next();
                continue;
            };
            let static_priority = attr_ref.static_priority;
            let period_us = attr_ref.period_us;
            let check = attr_ref.check;
            let Some(task) = self.tasks.get(id).copied() else {
                iter_id = self.queue.next();
                continue;
            };
            if static_priority != TASK_PRIORITY_REALTIME {
                let mut task_age_periods = 0;
                let mut dynamic_priority = task.dynamic_priority;
                let mut last_signaled_at_us = task.last_signaled_at_us;
                let mut check_func_execution_time_us: Option<u32> = None;
                if let Some(check_fn) = check {
                    if task.dynamic_priority > 0 {
                        let age = if period_us != 0 {
                            1 + cmp_time_us(current_time_us, task.last_signaled_at_us) / period_us
                        } else {
                            1
                        };
                        task_age_periods = age as u16;
                        dynamic_priority = (1
                            + (static_priority as i32).wrapping_mul(task_age_periods as i32))
                            as u16;
                    } else if check_fn(
                        ctx,
                        current_time_us,
                        cmp_time_us(current_time_us, task.last_executed_at_us),
                    ) {
                        check_func_execution_time_us =
                            Some(cmp_time_us(clk.micros(), current_time_us) as u32);
                        last_signaled_at_us = current_time_us;
                        task_age_periods = 1;
                        dynamic_priority = (1 + static_priority as i32) as u16;
                    }
                } else {
                    let age = if period_us != 0 {
                        cmp_time_us(current_time_us, task.last_executed_at_us) / period_us
                    } else {
                        0
                    };
                    task_age_periods = age as u16;
                    if task_age_periods > 0 {
                        dynamic_priority = (1
                            + (static_priority as i32).wrapping_mul(task_age_periods as i32))
                            as u16;
                    }
                }
                if let Some(task_mut) = self.tasks.get_mut(id) {
                    task_mut.task_age_periods = task_age_periods;
                    task_mut.dynamic_priority = dynamic_priority;
                    task_mut.last_signaled_at_us = last_signaled_at_us;
                }
                if let Some(check_func_execution_time_us) = check_func_execution_time_us {
                    self.check_func_moving_sum_execution_time_us = self
                        .check_func_moving_sum_execution_time_us
                        .wrapping_add(check_func_execution_time_us.wrapping_sub(
                            self.check_func_moving_sum_execution_time_us
                                / TASK_STATS_MOVING_SUM_COUNT,
                        ));
                    self.check_func_moving_sum_delta_time_us = self
                        .check_func_moving_sum_delta_time_us
                        .wrapping_add((task.task_latest_delta_time_us as u32).wrapping_sub(
                            self.check_func_moving_sum_delta_time_us / TASK_STATS_MOVING_SUM_COUNT,
                        ));
                    self.check_func_total_execution_time_us = self
                        .check_func_total_execution_time_us
                        .wrapping_add(check_func_execution_time_us);
                    if check_func_execution_time_us > self.check_func_max_execution_time_us {
                        self.check_func_max_execution_time_us = check_func_execution_time_us;
                    }
                }
                if dynamic_priority > selected_task_dynamic_priority {
                    let task_required_time_us =
                        (task.anticipated_execution_time >> TASK_EXEC_TIME_SHIFT) as i32;
                    let mut task_required_time_cycles =
                        micros_to_cycles(task_required_time_us as u32, clk.cycles_per_us()) as i32;
                    task_required_time_cycles = task_required_time_cycles
                        .wrapping_add(self.run.check_cycles as i32)
                        .wrapping_add(self.task_guard_cycles);
                    if task_required_time_cycles < sched_loop_remaining_cycles
                        || (self.run.schedule_count & SCHED_TASK_DEFER_MASK) == 0
                        || id == self.ids.serial
                    {
                        selected_task_dynamic_priority = dynamic_priority;
                        selected_task = Some(id);
                    }
                }
            }
            iter_id = self.queue.next();
        }
        (selected_task, selected_task_dynamic_priority)
    }

    /// Ausführungs-Überprüfung und `schedulerExecuteTask` für den
    /// ausgewählten Task (Zeilen 774-836).
    fn run_selected(
        &mut self,
        ctx: &mut C,
        clk: &impl Clock,
        selected_id: usize,
        current_time_us: u32,
        next_target_cycles: u32,
        first_scheduling_opportunity: bool,
    ) -> u32 {
        let Some(selected) = self.tasks.get(selected_id).copied() else {
            return 0;
        };
        let task_required_time_us =
            (selected.anticipated_execution_time >> TASK_EXEC_TIME_SHIFT) as i32;
        if let Some(task) = self.tasks.get_mut(selected_id) {
            task.exec_time = task_required_time_us as u32;
        }
        let mut task_required_time_cycles =
            micros_to_cycles(task_required_time_us as u32, clk.cycles_per_us()) as i32;
        let mut now_cycles = clk.cycles();
        let sched_loop_remaining_cycles = cmp_time_cycles(next_target_cycles, now_cycles);
        task_required_time_cycles = task_required_time_cycles.wrapping_add(self.task_guard_cycles);

        if !self.gyro_enabled
            || first_scheduling_opportunity
            || task_required_time_cycles < sched_loop_remaining_cycles
        {
            let anticipated_end_cycles = now_cycles.wrapping_add(task_required_time_cycles as u32);
            let task_execution_time_us = self.execute(selected_id, current_time_us, ctx, clk);
            now_cycles = clk.cycles();
            let cycles_overdue = cmp_time_cycles(now_cycles, anticipated_end_cycles);
            if cycles_overdue > 0 && self.current_task != Some(self.ids.serial) {
                if let Some(current_id) = self.current_task {
                    self.debug_set(DEBUG_SCHEDULER_DETERMINISM, 1, current_id as i32);
                    self.debug_set(
                        DEBUG_SCHEDULER_DETERMINISM,
                        2,
                        cycles_to_10th_micros(cycles_overdue, clk),
                    );
                    if let Some(task) = self.tasks.get_mut(current_id) {
                        task.late_count = task.late_count.wrapping_add(1);
                    }
                    self.late_task_count = self.late_task_count.wrapping_add(1);
                    self.late_task_total = self.late_task_total.wrapping_add(cycles_overdue as u32);
                }
            }
            if self.current_task == Some(self.ids.rx) {
                self.skipped_rx_attempts = 0;
            } else if self.ids.osd == self.current_task {
                self.skipped_osd_attempts = 0;
            }
            if cycles_overdue > 0 || -cycles_overdue < self.task_guard_min_cycles {
                if self.task_guard_cycles < self.task_guard_max_cycles {
                    self.task_guard_cycles = self
                        .task_guard_cycles
                        .wrapping_add(self.task_guard_delta_up_cycles as i32);
                }
            } else if self.task_guard_cycles > self.task_guard_min_cycles {
                self.task_guard_cycles = self
                    .task_guard_cycles
                    .wrapping_sub(self.task_guard_delta_down_cycles as i32);
            }
            self.task_count = self.task_count.wrapping_add(1);
            task_execution_time_us
        } else {
            // `++skippedOSDAttempts`/`++skippedRxAttempts` werden in C
            // nur ausgewertet, wenn der jeweilige Zweig erreicht wird
            // (Kurzschluss-Auswertung).
            let mut expedite = selected.task_age_periods > TASK_AGE_EXPEDITE_COUNT;
            if !expedite && self.ids.osd == Some(selected_id) && self.run.osd_relax_determinism != 0
            {
                self.skipped_osd_attempts = self.skipped_osd_attempts.wrapping_add(1);
                expedite = (self.skipped_osd_attempts as u16) > self.run.osd_relax_determinism;
            }
            if !expedite && selected_id == self.ids.rx && self.run.rx_relax_determinism != 0 {
                self.skipped_rx_attempts = self.skipped_rx_attempts.wrapping_add(1);
                expedite = (self.skipped_rx_attempts as u16) > self.run.rx_relax_determinism;
            }
            if expedite {
                if let Some(task) = self.tasks.get_mut(selected_id) {
                    task.anticipated_execution_time =
                        (task.anticipated_execution_time as f32 * TASK_AGE_EXPEDITE_SCALE) as u32;
                }
            }
            0
        }
    }

    /// `DEBUG_SET` auf `self.run.debug[mode][index]`.
    fn debug_set(&mut self, mode: usize, index: usize, value: i32) {
        if let Some(slot) = self
            .run
            .debug
            .get_mut(mode)
            .and_then(|row| row.get_mut(index))
        {
            *slot = value;
        }
    }

    /// C: src/main/scheduler/scheduler.c:413 (`schedulerExecuteTask`).
    fn execute(&mut self, id: usize, current_time_us: u32, ctx: &mut C, clk: &impl Clock) -> u32 {
        let Some(attr_ref) = self.attrs.get(id) else {
            return 0;
        };
        let run_fn = attr_ref.run;
        let period_us = attr_ref.period_us;
        let (current_time_before_task_call_us, estimated_execution_us) = {
            let Some(task) = self.tasks.get_mut(id) else {
                return 0;
            };
            self.current_task = Some(id);
            self.ignore_current_task_exec_rate = false;
            self.ignore_current_task_exec_time = false;
            self.run.task_next_state_time = -1;
            task.last_executed_at_us = current_time_us;
            task.last_desired_at = task.last_desired_at.wrapping_add(period_us as u32);
            task.dynamic_priority = 0;
            ctx.set_anticipated_time(
                (task.anticipated_execution_time >> TASK_EXEC_TIME_SHIFT) as i32,
            );
            (clk.micros(), task.exec_time)
        };
        run_fn(ctx, current_time_before_task_call_us);
        let timing = ctx.take_task_timing();
        if timing.ignore_exec_rate {
            self.ignore_current_task_exec_rate = true;
        }
        if timing.ignore_exec_time {
            self.ignore_current_task_exec_time = true;
        }
        if let Some(next) = timing.next_state_time {
            self.run.task_next_state_time = next;
        }
        // `taskSystemLoad` wird vom Kontext als Anforderung gesetzt
        // und hier direkt nach dem Task ausgeführt, wie in C im
        // `taskFunc`; die Messung der Ausführungszeit folgt danach.
        if let Some(request_time_us) = ctx.take_system_load_request() {
            self.task_system_load(request_time_us);
        }
        let task_execution_time_us = clk.micros().wrapping_sub(current_time_before_task_call_us);
        self.task_total_execution_time = self
            .task_total_execution_time
            .wrapping_add(task_execution_time_us);
        let (
            is_debug_task,
            max_execution_time_us,
            moving_sum_execution_time_10th_us,
            moving_sum_delta_time_10th_us,
            late_count,
        ) = {
            let Some(task) = self.tasks.get_mut(id) else {
                return task_execution_time_us;
            };
            if !self.ignore_current_task_exec_time {
                task.exec_time_since_states_time = task
                    .exec_time_since_states_time
                    .wrapping_add(task_execution_time_us);
            }
            task.moving_sum_execution_time_10th_us = task
                .moving_sum_execution_time_10th_us
                .wrapping_add(task_execution_time_us.wrapping_mul(10).wrapping_sub(
                    task.moving_sum_execution_time_10th_us / TASK_STATS_MOVING_SUM_COUNT,
                ));
            if !self.ignore_current_task_exec_rate {
                let delta_state_time = cmp_time_us(current_time_us, task.last_stats_at_us);
                task.task_latest_delta_time_us = delta_state_time;
                task.moving_sum_delta_time_10th_us = task
                    .moving_sum_delta_time_10th_us
                    .wrapping_add((delta_state_time as u32).wrapping_mul(10).wrapping_sub(
                        task.moving_sum_delta_time_10th_us / TASK_STATS_MOVING_SUM_COUNT,
                    ));
                task.last_stats_at_us = current_time_us;
                task.moving_sum_states_exec_time_10th_us =
                    task.moving_sum_states_exec_time_10th_us.wrapping_add(
                        task.exec_time_since_states_time
                            .wrapping_mul(10)
                            .wrapping_sub(
                                task.moving_sum_states_exec_time_10th_us
                                    / TASK_STATS_MOVING_SUM_COUNT,
                            ),
                    );
                if task.exec_time_since_states_time > task.max_states_exec_time_us {
                    task.max_states_exec_time_us = task.exec_time_since_states_time;
                }
                task.exec_time_since_states_time = 0;
            }
            if self.run.task_next_state_time != -1 {
                task.anticipated_execution_time =
                    self.run
                        .task_next_state_time
                        .wrapping_shl(TASK_EXEC_TIME_SHIFT) as u32;
            } else if !self.ignore_current_task_exec_time {
                let mut task_execution_estimate_us = task_execution_time_us;
                if TASK_EXEC_TIME_CLAMP_US != 0
                    && task_execution_estimate_us > TASK_EXEC_TIME_CLAMP_US
                {
                    task_execution_estimate_us = TASK_EXEC_TIME_CLAMP_US;
                }
                if task_execution_estimate_us
                    > (task.anticipated_execution_time >> TASK_EXEC_TIME_SHIFT)
                {
                    task.anticipated_execution_time =
                        task_execution_estimate_us << TASK_EXEC_TIME_SHIFT;
                } else if task.anticipated_execution_time > 1 {
                    task.anticipated_execution_time =
                        task.anticipated_execution_time.wrapping_sub(1);
                }
            }
            if !self.ignore_current_task_exec_time
                && task_execution_time_us > task.max_execution_time_us
            {
                task.max_execution_time_us = task_execution_time_us;
            }
            task.total_execution_time_us = task
                .total_execution_time_us
                .wrapping_add(task_execution_time_us);
            task.run_count = task.run_count.wrapping_add(1);
            (
                id == self.run.debug_task as usize,
                task.max_execution_time_us,
                task.moving_sum_execution_time_10th_us,
                task.moving_sum_delta_time_10th_us,
                task.late_count,
            )
        };
        if is_debug_task {
            let average_delta_time_10th_us =
                moving_sum_delta_time_10th_us / TASK_STATS_MOVING_SUM_COUNT;
            let task_frequency = if average_delta_time_10th_us == 0 {
                0
            } else {
                libm::rintf(10_000_000f32 / average_delta_time_10th_us as f32) as i32
            };
            self.debug_set(DEBUG_TASK, 0, self.run.debug_task as i32);
            self.debug_set(DEBUG_TASK, 1, task_frequency);
            self.debug_set(DEBUG_TASK, 2, max_execution_time_us as i32);
            self.debug_set(
                DEBUG_TASK,
                3,
                (moving_sum_execution_time_10th_us / TASK_STATS_MOVING_SUM_COUNT / 10) as i32,
            );
            self.debug_set(DEBUG_TASK, 4, estimated_execution_us as i32);
            self.debug_set(DEBUG_TASK, 5, task_execution_time_us as i32);
            self.debug_set(
                DEBUG_TASK,
                6,
                estimated_execution_us.wrapping_sub(task_execution_time_us) as i32,
            );
            self.debug_set(DEBUG_TASK, 7, late_count as i32);
        }
        task_execution_time_us
    }
}
