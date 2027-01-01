// SPDX-License-Identifier: GPL-3.0-or-later
//! Ausgaben gegen Mitschriften des Originals auf echten Boards (`status`, `tasks`) und gegen das laufende C.

use bf_cli::print::Out;
use bf_cli::shell::{Cmd, Shell};
use bf_cli::status::{
    cmd_rc_smoothing, cmd_sensor_hardware, cmd_status, cmd_tasks, CheckRow, Hardware, LastTasks,
    RxInfo, StatusView, TaskRow,
};
use bf_config::gen_pg::{FeatureConfig, RxConfig, SystemConfig};
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

struct Capture(Vec<u8>);

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.0.push(b);
    }
    fn flush(&mut self) {}
}

impl Capture {
    fn text(self) -> String {
        String::from_utf8(self.0).unwrap().replace("\r\n", "\n")
    }
}

/// Mittlere Periode in 0,1 µs zu einer Rate
fn period(hz: u32) -> u32 {
    (10_000_000 + hz / 2) / hz
}

/// JHEF405PRO, spec/evidence/T-525/4-c-nach-wechsel.txt
#[test]
fn status_like_the_original_f405() {
    let mut cfg = Config::new();
    let system = cfg.get_mut::<SystemConfig>();
    system.configurationState = 1;
    system.configResetReason = 0;
    system.configResetDetail = 0;
    cfg.get_mut::<FeatureConfig>().enabledFeatures = 0;
    let hardware = Hardware {
        clock_mhz: 168,
        clock_source: "PLLP-HSE",
        stack_size: 2048,
        stack_top: 0x1000_fff0,
        config_size: 4577,
        config_space: 16384,
        gyro: "ICM42688P",
        gyro_locked: true,
        gyro_dma: true,
        sensors: ["ICM42688P", "DPS310", "", "", "", ""],
        osd: Some(("MSP", 53, 20)),
    };
    let tasks = [
        TaskRow {
            id: 0,
            average_delta_10th_us: period(10),
            ..TaskRow::default()
        },
        TaskRow {
            id: 2,
            average_delta_10th_us: 1240,
            ..TaskRow::default()
        },
    ];
    let rx = RxInfo {
        rate_hz: 150.0,
        ..RxInfo::default()
    };
    let view = StatusView {
        mcu: "STM32F405xx",
        hardware: &hardware,
        flash: (0xEF_4017, 8 << 20),
        vref_mv: 3305,
        core_temp_c: 47,
        spi_devices: 1,
        spi_errors: 0,
        i2c_devices: 1,
        i2c_errors: 0,
        uptime_ms: 6999,
        load_percent: 41,
        tasks: &tasks,
        rx: &rx,
        vbat: 1,
        cells: 0,
        battery_state: 3,
        arming_disable: 1 << 2 | 1 << 13,
    };
    let mut out = Capture(Vec::new());
    cmd_status(&cfg, &view, &mut out);
    assert_eq!(
        out.text(),
        "\
MCU: STM32F405xx CLK=168MHz (PLLP-HSE), Vref=3.30V, Core temp=47degC
STACK: 2048b (0x1000fff0)
CONFIG: CONFIGURED (4577b / 16384b), last reset: NONE

DEVICES DETECTED: SPI=1 (0 errors), I2C=1 (0 errors)
GYRO: (1) ICM42688P enabled locked dma
ACC: ICM42688P
BARO: DPS310
GPS: NOT ENABLED
OSD: MSP (53 x 20)
FLASH: JEDEC ID=0x00ef4017 8M

System Uptime: 6 seconds
CPU:41%, cycle time: 124, GYRO rate: 8065, RX rate: 0, System rate: 10
Voltage: 0.01V (0S battery - NOT PRESENT)
Arming disable flags: RXLOSS CLI
"
    );
}

#[test]
fn status_of_a_bare_board() {
    let mut cfg = Config::new();
    let system = cfg.get_mut::<SystemConfig>();
    system.configurationState = 0;
    system.configResetReason = 5;
    system.configResetDetail = 18;
    let hardware = Hardware::default();
    let view = StatusView {
        mcu: "AT32F435",
        hardware: &hardware,
        flash: (0, 0),
        vref_mv: 0,
        core_temp_c: -7,
        spi_devices: 0,
        spi_errors: 3,
        i2c_devices: 0,
        i2c_errors: 7,
        uptime_ms: 999,
        load_percent: 250,
        tasks: &[],
        rx: &RxInfo {
            rate_valid: true,
            rate_hz: 249.6,
            ..RxInfo::default()
        },
        vbat: 1687,
        cells: 4,
        battery_state: 1,
        arming_disable: 1 << 29 | 1,
    };
    let mut out = Capture(Vec::new());
    cmd_status(&cfg, &view, &mut out);
    let text = out.text();
    for line in [
        "MCU: AT32F435 CLK=0MHz, Vref=0.00V, Core temp=-7degC",
        "CONFIG: UNCONFIGURED (0b / 0b), last reset: PG_VERSION 18",
        "DEVICES DETECTED: SPI=0 (3 errors), I2C=0 (7 errors)",
        "GYRO: None",
        "OSD: NONE ",
        "CPU:100%, cycle time: 0, GYRO rate: 0, RX rate: 250, System rate: 0",
        "Voltage: 16.87V (4S battery - WARNING)",
        "Arming disable flags: NOGYRO ARM_SWITCH",
    ] {
        assert!(text.contains(&format!("{line}\n")), "{line}\n{text}");
    }
    assert!(!text.contains("FLASH"));
}

/// Zeilen vom F411-Board mit dem Original, Werte daraus zurückgerechnet.
#[test]
fn tasks_like_the_original_f411() {
    let mut cfg = Config::new();
    cfg.get_mut::<SystemConfig>().task_statistics = 1;
    let row =
        |id, name, hz, max_us, average, max_load, load, ms, late, runs, required_us| TaskRow {
            id,
            enabled: true,
            name,
            average_delta_10th_us: period(hz),
            average_10th_us: average * 10u32 + 9,
            max_us,
            total_us: ms * 1000u32 + 999,
            max_load,
            average_load: load,
            late,
            runs,
            required_us,
        };
    let tasks = [
        row(2, "GYRO", 7918, 20, 11, 158, 93, 546, 0, 57120, 0),
        row(5, "ACC", 990, 21, 12, 20, 12, 84, 2, 7069, 20),
        TaskRow {
            id: 6,
            average_load: 500,
            ..TaskRow::default()
        },
        row(10, "BATTERY_VOLTAGE", 50, 4, 2, 0, 0, 0, 0, 359, 3),
        row(27, "SPEED_NEGOT'N", 99, 8, 1, 0, 0, 0, 1, 710, 7),
    ];
    let check = CheckRow {
        max_us: 9,
        average_us: 4,
        total_us: 5900,
    };
    let mut last = LastTasks::default();
    let mut out = Capture(Vec::new());
    cmd_tasks(&cfg, &tasks, &check, &mut last, 100_000, &mut out);
    assert_eq!(
        out.text(),
        "\
Task list             rate/hz  max/us  avg/us maxload avgload  total/ms   late    run reqd/us
02 - (           GYRO)   7918      20      11   15.8%    9.3%       546      0  57120       0
05 - (            ACC)    990      21      12    2.0%    1.2%        84      2   7069      20
10 - (BATTERY_VOLTAGE)     50       4       2    0.0%    0.0%         0      0    359       3
27 - (  SPEED_NEGOT'N)     99       8       1    0.0%    0.0%         0      1    710       7
Check Functions (RX, ...)           9       4            5.9%         5
Total                                                   10.5%
"
    );

    // Die Last der Prüffunktionen zählt ab der letzten Ausgabe.
    let check = CheckRow {
        total_us: 6900,
        ..check
    };
    let mut out = Capture(Vec::new());
    cmd_tasks(&cfg, &tasks, &check, &mut last, 110_000, &mut out);
    assert!(out.text().contains("           10.0%         6\n"));

    cfg.get_mut::<SystemConfig>().task_statistics = 0;
    let mut out = Capture(Vec::new());
    cmd_tasks(&cfg, &tasks[..1], &check, &mut last, 110_000, &mut out);
    assert_eq!(out.text(), "Task list\n02 - (           GYRO)   7918\n");
}

fn run(
    cfg: &mut Config,
    name: &'static str,
    run: fn(&mut Config, &mut dyn Out, &str, &str),
    lines: &str,
) -> String {
    let table = [Cmd {
        name,
        description: "",
        args: "",
        run,
    }];
    let mut out = Capture(Vec::new());
    let mut shell = Shell::new();
    shell.enter(&mut out, true);
    for b in lines.bytes() {
        shell.push(b, &table, cfg, &mut out);
    }
    String::from_utf8(out.0).unwrap()
}

#[test]
fn sensor_hardware_matches_c() {
    // `mag` und `pitot` allein haben in C leere Plätze (F-139)
    let lines = "sensor_hardware\nsensor_hardware gyro\nsensor_hardware ACC\nsensor_hardware baro\n\
        sensor_hardware rangefinder\nsensor_hardware opticalflow\nsensor_hardware pito\nsensor_hardware foo\n";
    let mut cfg = test_config();
    let fc = Fc::full();
    fc.boot(&cfg);
    let c_text = fc.cli(lines);
    let text = run(
        &mut cfg,
        "sensor_hardware",
        |_, o, n, a| cmd_sensor_hardware(o, n, a),
        lines,
    );
    for (rust, c) in text.lines().zip(c_text.lines()) {
        assert_eq!(rust, c);
    }
    assert_eq!(text, c_text);

    for (kind, end) in [
        ("mag", "QMC5883P,BMM350,AK9916"),
        ("pitot", "AUTO,NONE,MS4525"),
    ] {
        let line = format!("sensor_hardware {kind}\n");
        let text = run(
            &mut cfg,
            "sensor_hardware",
            |_, o, n, a| cmd_sensor_hardware(o, n, a),
            &line,
        );
        assert!(text.contains(&format!("{end}\r\n")), "{text}");
        assert!(fc
            .cli(&line)
            .contains(if kind == "mag" { "P,,B" } else { "MS4525,\r\n" }));
    }
}

#[test]
fn rc_smoothing_matches_c() {
    for (on, setpoint, throttle) in [(0, 0, 0), (1, 0, 0), (1, 30, 0), (1, 0, 45)] {
        let mut cfg = test_config();
        let rx = cfg.get_mut::<RxConfig>();
        rx.rc_smoothing = on;
        rx.rc_smoothing_setpoint_cutoff = setpoint;
        rx.rc_smoothing_throttle_cutoff = throttle;
        let fc = Fc::full();
        fc.boot(&cfg);
        let c_text = fc.cli("rc_smoothing_info\n").replace("\r\n", "\n");
        let info = RxInfo {
            setpoint: (setpoint.into(), setpoint != 0),
            throttle: (throttle.into(), throttle != 0),
            ..RxInfo::default()
        };
        let mut out = Capture(Vec::new());
        cmd_rc_smoothing(&cfg, &info, &mut out);
        assert!(
            c_text.contains(&format!("info\n{}\n# ", out.text())),
            "{c_text}"
        );
    }
    let mut out = Capture(Vec::new());
    let info = RxInfo {
        rate_valid: true,
        rate_hz: 249.6,
        ..RxInfo::default()
    };
    cmd_rc_smoothing(&test_config(), &info, &mut out);
    assert!(out.text().starts_with("# Detected Rx frequency: 250Hz\n"));
}
