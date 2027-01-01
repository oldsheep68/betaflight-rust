// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c und src/main/scheduler/scheduler.c
//! Laufende Werte für die Befehle `status`, `tasks` und `rc_smoothing_info`.
//!
//! Die Befehle laufen in der Aufgabe der Schnittstelle, dort sind Scheduler und Regler schon ausgeliehen. Die
//! Hauptschleife legt die Werte deshalb regelmässig in [`LiveStatus`] ab.

use crate::app::App;
use crate::dataflash::with_flash_store;
use crate::fc::{id, TASKS};
use crate::sched::Scheduler;
use bf_cli::flash::FlashStore;
use bf_cli::print::Out;
pub use bf_cli::status::Hardware;
use bf_cli::status::{
    cmd_rc_smoothing, cmd_status, cmd_tasks, CheckRow, LastTasks, RxInfo, StatusView, TaskRow,
};
use bf_flight::rc_feedforward::RcProcessor;

/// Reihenfolge und Nummern wie C `taskId_e` (src/main/scheduler/scheduler.h:107); die Nummer von PINIOBOX
/// hängt dort vom Umfang des Builds ab.
const TASK_IDS: [(usize, u8); TASKS] = [
    (id::SYSTEM, 0),
    (id::GYRO, 2),
    (id::FILTER, 3),
    (id::PID, 4),
    (id::ACC, 5),
    (id::ATTITUDE, 6),
    (id::RX, 7),
    (id::SERIAL, 8),
    (id::BATTERY_VOLTAGE, 10),
    (id::BATTERY_CURRENT, 11),
    (id::BATTERY_ALERTS, 12),
    (id::BEEPER, 13),
    (id::TELEMETRY, 24),
    (id::OSD, 27),
    (id::VTXCTRL, 30),
    (id::PINIOBOX, 34),
];

#[derive(Default)]
pub struct LiveStatus {
    /// Einmal beim Start gefüllt
    pub hardware: Hardware,
    pub tasks: [TaskRow; TASKS],
    pub check: CheckRow,
    pub rx: RxInfo,
    last: LastTasks,
    /// Höchstwerte nach der Ausgabe zurücksetzen
    reset: bool,
}

/// Übernimmt die Werte von Scheduler und Regler in `App`; die Firmware ruft das etwa alle 16 ms auf.
///
/// C: `getTaskInfo`, `getCheckFuncInfo` (scheduler.c:220), nach der Ausgabe `schedulerResetTaskMaxExecutionTime`
/// und `schedulerResetCheckFunctionMaxExecutionTime`
pub fn collect<C>(live: &mut LiveStatus, rc: &RcProcessor, sched: &mut Scheduler<C, TASKS>) {
    if core::mem::take(&mut live.reset) {
        for (index, _) in TASK_IDS {
            sched.reset_task_max_execution_time(index);
        }
        sched.reset_check_function_max_execution_time();
    }
    for (row, (index, number)) in live.tasks.iter_mut().zip(TASK_IDS) {
        let info = sched.info(index);
        *row = TaskRow {
            id: number,
            enabled: info.is_enabled,
            name: info.task_name,
            average_delta_10th_us: info.average_delta_time_10th_us,
            average_10th_us: info.average_execution_time_10th_us,
            max_us: info.max_execution_time_us,
            total_us: info.total_execution_time_us,
            max_load: info.max_load_10th_pct,
            average_load: info.moving_average_load_10th_pct,
            late: info.late_count,
            runs: info.run_count,
            required_us: info.exec_time,
        };
    }
    let check = sched.check_func_info();
    live.check = CheckRow {
        max_us: check.max_execution_time_us,
        average_us: check.average_execution_time_us,
        total_us: check.total_execution_time_us,
    };
    let (rate, smoothing) = (&rc.rate, &rc.smoothing);
    live.rx = RxInfo {
        rate_valid: rate.valid,
        rate_hz: rate.rate_hz,
        setpoint: (
            smoothing.setpoint_cutoff_hz as u16,
            smoothing.setpoint_cutoff_setting != 0,
        ),
        throttle: (
            smoothing.throttle_cutoff_hz as u16,
            smoothing.throttle_cutoff_setting != 0,
        ),
    };
}

/// C: `cliStatus` (src/main/cli/cli.c:6226)
pub fn show_status(app: &mut App, now_ms: u32, out: &mut dyn Out) {
    let flash = with_flash_store(app, |store: &mut dyn FlashStore| store.geometry());
    let live = &app.live_status;
    let view = StatusView {
        mcu: app.board.mcu_type_name,
        hardware: &live.hardware,
        flash: flash.map_or((0, 0), |g| (g.jedec_id, g.total_size)),
        vref_mv: app.status.analog.vref_mv,
        core_temp_c: app.status.cpu_temp_c,
        spi_devices: app.board.spi_devices,
        spi_errors: app.status.spi_errors,
        i2c_devices: app.board.i2c_devices,
        i2c_errors: app.status.i2c_errors,
        uptime_ms: now_ms,
        load_percent: app.status.load_percent,
        tasks: &live.tasks,
        rx: &live.rx,
        vbat: app.flight.vbat,
        cells: app.flight.cells,
        battery_state: app.flight.battery_state,
        arming_disable: app
            .status
            .to_status(&app.cfg, &app.flight)
            .arming_disable_flags,
    };
    cmd_status(&app.cfg, &view, out);
}

/// C: `cliTasks` (src/main/cli/cli.c:6742)
pub fn show_tasks(app: &mut App, now_ms: u32, out: &mut dyn Out) {
    let live = &mut app.live_status;
    let now_us = now_ms.wrapping_mul(1000);
    cmd_tasks(
        &app.cfg,
        &live.tasks,
        &live.check,
        &mut live.last,
        now_us,
        out,
    );
    live.reset = true;
}

/// C: `cliRcSmoothing` (src/main/cli/cli.c:7131)
pub fn show_rc_smoothing(app: &App, out: &mut dyn Out) {
    cmd_rc_smoothing(&app.cfg, &app.live_status.rx, out);
}
