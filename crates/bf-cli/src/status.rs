// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! `status`, `tasks`, `rc_smoothing_info` und `sensor_hardware`. Die laufenden Werte übergibt die Firmware.

use crate::print::{print, print_line, print_linefeed, Out};
use crate::section::{errorf_line, printf, printf_line};
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{FeatureConfig, RxConfig, SystemConfig};
use bf_config::pg::Config;
use libm::rintf;

/// C: `lookupTableGyroHardware` (src/main/sensors/sensors.c:42)
const GYRO_NAMES: [&str; 30] = [
    "NONE",
    "AUTO",
    "MPU6050",
    "L3GD20",
    "MPU6000",
    "MPU6500",
    "MPU9250",
    "ICM20601",
    "ICM20602",
    "ICM20608G",
    "ICM20649",
    "ICM20689",
    "ICM42605",
    "ICM42688P",
    "BMI160",
    "BMI270",
    "LSM6DSO",
    "LSM6DSV16X",
    "IIM42653",
    "ICM45605",
    "ICM45686",
    "ICM40609D",
    "IIM42652",
    "LSM6DSK320X",
    "ICM42622P",
    "ICM42686P",
    "ICM56686",
    "BMI423",
    "VIRTUAL",
    "LSM6DSV32X",
];

/// Sensorart: Name des Befehls, Name in `status`, Einstellung mit der Namensliste.
/// C: `sensorTypeNames` (sensors.c:187), `sensorTypeDisplayNames` (cli.c:283)
const SENSORS: [(&str, &str, &str); 7] = [
    ("gyro", "GYRO", ""),
    ("acc", "ACC", "acc_hardware"),
    ("baro", "BARO", "baro_hardware"),
    ("mag", "MAG", "mag_hardware"),
    ("rangefinder", "RANGEFINDER", "rangefinder_hardware"),
    ("opticalflow", "OPTICAL-FLOW", "opticalflow_hardware"),
    ("pitot", "PITOT", ""),
];

/// C: `sensorHardwareNames` (src/main/sensors/sensors.c:231)
fn hardware_names(sensor: usize) -> &'static [&'static str] {
    match SENSORS.get(sensor) {
        Some(("gyro", ..)) => &GYRO_NAMES,
        Some(("pitot", ..)) => &["AUTO", "NONE", "MS4525"],
        Some((.., setting)) => CLI_VALUES
            .iter()
            .find(|v| v.name == *setting)
            .and_then(|v| match v.mode {
                Mode::Lookup { table } => LOOKUP.get(usize::from(table)).copied(),
                _ => None,
            })
            .unwrap_or_default(),
        None => &[],
    }
}

/// C: src/main/cli/cli.c:5662 (`cliSensorHardware`)
#[inline(never)]
pub fn cmd_sensor_hardware(out: &mut dyn Out, name: &str, args: &str) {
    // C-FIX(F-139): C gibt bei einer einzelnen Sensorart auch leere Plätze aus.
    let list = |out: &mut dyn Out, sensor: usize| {
        let names = hardware_names(sensor).iter().filter(|n| !n.is_empty());
        for (i, hardware) in names.enumerate() {
            print(out, if i > 0 { "," } else { "" });
            print(out, hardware);
        }
        print_linefeed(out);
    };
    if args.is_empty() {
        for (sensor, (kind, ..)) in SENSORS.iter().enumerate() {
            printf(out, format_args!("{kind}: "));
            list(out, sensor);
        }
        return;
    }
    match SENSORS
        .iter()
        .position(|(kind, ..)| kind.eq_ignore_ascii_case(args))
    {
        Some(sensor) => list(out, sensor),
        None => errorf_line(out, name, format_args!("INVALID SENSOR TYPE: {args}")),
    }
}

/// Ein Task für [`cmd_tasks`]. C: `taskInfo_t` (src/main/scheduler/scheduler.h:86)
#[derive(Clone, Copy, Debug, Default)]
pub struct TaskRow {
    /// Nummer aus `taskId_e`
    pub id: u8,
    pub enabled: bool,
    pub name: &'static str,
    /// Zeiten in 0,1 µs, wo C das auch tut
    pub average_delta_10th_us: u32,
    pub average_10th_us: u32,
    pub max_us: u32,
    pub total_us: u32,
    /// 0,1 %
    pub max_load: u32,
    pub average_load: u32,
    pub late: u32,
    pub runs: u32,
    pub required_us: u32,
}

impl TaskRow {
    /// C: src/main/cli/cli.c:6210 (`getTaskAverageRateHz`)
    fn rate_hz(&self) -> i32 {
        match self.average_delta_10th_us {
            0 => 0,
            delta => rintf(1e7 / delta as f32) as i32,
        }
    }
}

/// Zeiten der Prüffunktionen. C: `cfCheckFuncInfo_t` (src/main/scheduler/scheduler.h:73)
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckRow {
    pub max_us: u32,
    pub average_us: u32,
    pub total_us: u32,
}

/// Werte der letzten Ausgabe. C: `lastTasksTimeUs`, `lastCheckFuncTotalUs` (cli.c:6747)
#[derive(Clone, Copy, Debug, Default)]
pub struct LastTasks {
    now_us: u32,
    check_us: u32,
}

/// C: src/main/cli/cli.c:6742 (`cliTasks`). Die Zeile mit `debug_mode = SCHEDULER_DETERMINISM` fehlt.
/// Der Aufrufer setzt danach die Höchstwerte zurück.
#[inline(never)]
pub fn cmd_tasks(
    cfg: &Config,
    tasks: &[TaskRow],
    check: &CheckRow,
    last: &mut LastTasks,
    now_us: u32,
    out: &mut dyn Out,
) {
    let statistics = cfg.get::<SystemConfig>().task_statistics != 0;
    print(out, "Task list");
    if statistics {
        print(out, "             rate/hz  max/us  avg/us maxload avgload");
        print(out, "  total/ms   late    run reqd/us");
    }
    print_linefeed(out);
    let mut load_sum = 0;
    for t in tasks.iter().filter(|t| t.enabled) {
        printf(out, format_args!("{:02} - ({:>15}) ", t.id, t.name));
        printf(out, format_args!("{:6}", t.rate_hz()));
        load_sum += t.average_load;
        if statistics {
            let (average_us, total_ms) = (t.average_10th_us / 10, t.total_us / 1000);
            printf(out, format_args!(" {:7} {average_us:7}", t.max_us));
            for load in [t.max_load, t.average_load] {
                printf(out, format_args!(" {:4}.{:1}%", load / 10, load % 10));
            }
            printf(out, format_args!(" {total_ms:9} {:6}", t.late));
            printf(out, format_args!(" {:6} {:7}", t.runs, t.required_us));
        }
        print_linefeed(out);
    }
    if statistics {
        let since_check = check.total_us.wrapping_sub(last.check_us) as i32;
        last.check_us = check.total_us;
        let load = match now_us.wrapping_sub(last.now_us) as i32 {
            0 => 0,
            since => (since_check as f32 * 1000.0 / since as f32) as u32,
        };
        print(out, "Check Functions (RX, ...) ");
        printf(
            out,
            format_args!("{:11} {:7} ", check.max_us, check.average_us),
        );
        printf(out, format_args!("{:12}.{:1}% ", load / 10, load % 10));
        printf_line(out, format_args!("{:9}", check.total_us / 1000));
        printf_line(
            out,
            format_args!("Total {:52}.{:1}%", load_sum / 10, load_sum % 10),
        );
    }
    last.now_us = now_us;
}

/// Empfänger und Glättung. C: `getCurrentRxRateHz`, `getRxRateValid` (rc.c), `rcSmoothingData`
#[derive(Clone, Copy, Debug, Default)]
pub struct RxInfo {
    pub rate_valid: bool,
    pub rate_hz: f32,
    /// Grenzfrequenz in Hz und ob sie von Hand eingestellt ist
    pub setpoint: (u16, bool),
    pub throttle: (u16, bool),
}

/// C: src/main/cli/cli.c:7131 (`cliRcSmoothing`)
#[inline(never)]
pub fn cmd_rc_smoothing(cfg: &Config, rx: &RxInfo, out: &mut dyn Out) {
    print(out, "# Detected Rx frequency: ");
    if rx.rate_valid {
        printf_line(out, format_args!("{}Hz", rintf(rx.rate_hz) as i32));
    } else {
        print_line(out, "NO SIGNAL");
    }
    let on = cfg.get::<RxConfig>().rc_smoothing != 0;
    print(out, "# RC Smoothing: ");
    print_line(out, if on { "ON" } else { "OFF" });
    if !on {
        return;
    }
    for (title, (cutoff, manual)) in [("setpoint and FF", rx.setpoint), ("throttle", rx.throttle)] {
        printf(out, format_args!("# Active {title} cutoff: {cutoff}Hz "));
        print_line(out, if manual { "(manual)" } else { "(auto)" });
    }
}

/// Was das Board beim Start über sich herausgefunden hat.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hardware {
    pub clock_mhz: u16,
    /// Taktquelle, z. B. `PLLP-HSE`; leer bei Chips, die C nicht unterscheidet.
    pub clock_source: &'static str,
    pub stack_size: u32,
    /// Oberes Ende des Stapels
    pub stack_top: u32,
    /// Belegter und ganzer Platz für die Einstellungen in Bytes
    pub config_size: u32,
    pub config_space: u32,
    /// Name des Gyros, leer: keiner gefunden
    pub gyro: &'static str,
    /// Gyro mit Interrupt-Leitung und mit DMA
    pub gyro_locked: bool,
    pub gyro_dma: bool,
    /// Gefundener Sensor je Art in der Reihenfolge von C `sensorIndex_e` ab ACC; leer: keiner
    pub sensors: [&'static str; 6],
    /// Gefundene OSD-Anzeige mit Spalten und Zeilen
    pub osd: Option<(&'static str, u8, u8)>,
}

/// Laufende Werte für [`cmd_status`].
pub struct StatusView<'a> {
    pub mcu: &'a str,
    pub hardware: &'a Hardware,
    /// Kennung und Grösse des Flash-Speichers in Bytes; 0: keiner
    pub flash: (u32, u32),
    pub vref_mv: u16,
    pub core_temp_c: i16,
    pub spi_devices: u8,
    pub spi_errors: u16,
    pub i2c_devices: u8,
    pub i2c_errors: u16,
    pub uptime_ms: u32,
    pub load_percent: u16,
    pub tasks: &'a [TaskRow],
    pub rx: &'a RxInfo,
    /// 0,01 V
    pub vbat: u16,
    pub cells: u8,
    /// C: `batteryState_e`
    pub battery_state: u8,
    pub arming_disable: u32,
}

/// C: src/main/cli/cli.c:294 (`configResetReasonNames`)
const RESET_REASONS: [&str; 12] = [
    "NONE",
    "EMPTY",
    "CORRUPT",
    "VERSION",
    "PG_MISSING",
    "PG_VERSION",
    "BOARD",
    "CLI",
    "MSP",
    "BUTTON",
    "SERIAL",
    "PG_SIZE",
];

/// C: src/main/fc/runtime_config.c:38 (`armingDisableFlagNames`)
#[rustfmt::skip]
const ARMING_DISABLE_NAMES: [&str; 30] = [
    "NOGYRO", "FAILSAFE", "RXLOSS", "NOT_DISARMED", "BOXFAILSAFE", "RUNAWAY", "CRASH", "THROTTLE", "ANGLE",
    "BOOTGRACE", "NOPREARM", "LOAD", "CALIB", "CLI", "CMS", "BST", "MSP", "PARALYZE", "GPS", "RESCUE_SW",
    "DSHOT_TELEM", "REBOOT_REQD", "DSHOT_BBANG", "NO_ACC_CAL", "MOTOR_PROTO", "FLIP_SWITCH", "ALT_HOLD_SW",
    "POS_HOLD_SW", "AUTOPILOT_SW", "ARM_SWITCH",
];

/// C: src/main/cli/cli.c:6226 (`cliStatus`). Ohne GPS-Angaben, SD-Karte, Uhrzeit und Build-Schlüssel, weil die
/// Firmware diese Teile noch nicht hat.
#[inline(never)]
pub fn cmd_status(cfg: &Config, v: &StatusView<'_>, out: &mut dyn Out) {
    let hw = v.hardware;
    printf(out, format_args!("MCU: {} CLK={}MHz", v.mcu, hw.clock_mhz));
    if !hw.clock_source.is_empty() {
        printf(out, format_args!(" ({})", hw.clock_source));
    }
    let (volt, rest) = (v.vref_mv / 1000, v.vref_mv % 1000 / 10);
    printf(out, format_args!(", Vref={volt}.{rest:02}V, "));
    printf_line(out, format_args!("Core temp={}degC", v.core_temp_c));
    printf_line(
        out,
        format_args!("STACK: {}b (0x{:x})", hw.stack_size, hw.stack_top),
    );

    let system = cfg.get::<SystemConfig>();
    let state = match system.configurationState {
        0 => "UNCONFIGURED",
        _ => "CONFIGURED",
    };
    let reason = RESET_REASONS.get(usize::from(system.configResetReason));
    printf(out, format_args!("CONFIG: {state} "));
    printf(
        out,
        format_args!("({}b / {}b), last reset:", hw.config_size, hw.config_space),
    );
    printf(out, format_args!(" {}", reason.unwrap_or(&"UNKNOWN")));
    if system.configResetDetail != 0 {
        printf(out, format_args!(" {}", system.configResetDetail));
    }
    print_linefeed(out);
    print_linefeed(out);

    print(out, "DEVICES DETECTED:");
    printf(
        out,
        format_args!(" SPI={} ({} errors),", v.spi_devices, v.spi_errors),
    );
    printf_line(
        out,
        format_args!(" I2C={} ({} errors)", v.i2c_devices, v.i2c_errors),
    );

    print(out, "GYRO: ");
    if hw.gyro.is_empty() {
        print(out, "None");
    } else {
        printf(out, format_args!("(1) {} enabled", hw.gyro));
        print(out, if hw.gyro_locked { " locked" } else { "" });
        print(out, if hw.gyro_dma { " dma" } else { "" });
    }
    print_linefeed(out);
    for ((_, title, _), sensor) in SENSORS.iter().skip(1).zip(hw.sensors) {
        if !sensor.is_empty() {
            printf_line(out, format_args!("{title}: {sensor}"));
        }
    }

    // C: FEATURE_GPS
    let gps = cfg.get::<FeatureConfig>().enabledFeatures & 1 << 7 != 0;
    print(out, "GPS: ");
    print_line(
        out,
        if gps {
            "NOT CONNECTED, NOT CONFIGURED"
        } else {
            "NOT ENABLED"
        },
    );

    match hw.osd {
        Some((osd, cols, rows)) => {
            printf_line(out, format_args!("OSD: {osd} ({cols} x {rows})"));
        }
        None => print_line(out, "OSD: NONE "),
    }
    let (jedec, size) = v.flash;
    if jedec != 0 {
        printf_line(
            out,
            format_args!("FLASH: JEDEC ID=0x{jedec:08x} {}M", size >> 20),
        );
    }

    print_linefeed(out);
    printf_line(
        out,
        format_args!("System Uptime: {} seconds", v.uptime_ms / 1000),
    );

    // C: TASK_GYRO und TASK_SYSTEM
    let task = |id: u8| v.tasks.iter().find(|t| t.id == id).copied();
    let gyro = task(2).unwrap_or_default();
    let system_rate = task(0).unwrap_or_default().rate_hz();
    let rx_rate = if v.rx.rate_valid {
        rintf(v.rx.rate_hz) as i32
    } else {
        0
    };
    printf(
        out,
        format_args!(
            "CPU:{}%, cycle time: {}, GYRO rate: {}, ",
            v.load_percent.min(100),
            (gyro.average_delta_10th_us + 5) / 10,
            gyro.rate_hz()
        ),
    );
    printf_line(
        out,
        format_args!("RX rate: {rx_rate}, System rate: {system_rate}"),
    );

    let battery = ["OK", "WARNING", "CRITICAL", "NOT PRESENT", "INIT"]
        .get(usize::from(v.battery_state))
        .unwrap_or(&"INIT");
    printf(
        out,
        format_args!("Voltage: {}.{:02}V ", v.vbat / 100, v.vbat % 100),
    );
    printf_line(out, format_args!("({}S battery - {battery})", v.cells));

    print(out, "Arming disable flags:");
    for (bit, flag) in ARMING_DISABLE_NAMES.iter().enumerate() {
        if v.arming_disable & 1 << bit != 0 {
            printf(out, format_args!(" {flag}"));
        }
    }
    print_linefeed(out);
}
