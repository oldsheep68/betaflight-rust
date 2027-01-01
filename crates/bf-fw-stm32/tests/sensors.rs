// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c und
// acceleration.c (Kalibrierung, Filterung, Ausrichtung)

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::{find, Config};
use bf_drivers::gyro_read::{ReadMode, ReadStats};
use bf_drivers::imu::looptimes;
use bf_drivers::imu::{Frame, ImuKind};
use bf_flight::dyn_notch::DynNotchConfig;
use bf_flight::rpm_filter::{MotorRpm, RpmFilterConfig};
use bf_fw_stm32::sensors::{diag_times, mode_name, status_flags, DiagTimes, Sensors};
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro::{Gyro, GyroSetup};
use bf_sensors::gyro_config::{board_alignment_degrees, GyroConfig, GyroDeviceConfig};

fn frame(gyro: [i16; 3], acc: [i16; 3]) -> Frame {
    Frame {
        gyro,
        acc,
        temp_c: Some(25),
    }
}

fn feed(sensors: &mut Sensors, gyro: [i16; 3], acc: [i16; 3], count: u32) {
    let mut now_us = 0u32;
    for _ in 0..count {
        now_us = now_us.wrapping_add(125);
        sensors.on_frame(&frame(gyro, acc), now_us, 12);
    }
}

fn close(actual: f32, expected: f32, rel: f32) {
    assert!(
        (actual - expected).abs() <= expected.abs() * rel + 1e-6,
        "actual {actual} expected {expected} rel {rel}"
    );
}

#[test]
fn size_under_8kib() {
    let size = core::mem::size_of::<Sensors>();
    println!("Sensors size: {size} bytes");
    assert!(size < 8192, "Sensors too large: {size}");
}

#[test]
fn quiet_10000_calibrates() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut sensors = Sensors::new(&cfg, ImuKind::Icm42688p, ImuKind::Icm42688p.gyro_rate_hz(0))
        .expect("Sensors from JHEF405PRO");
    feed(&mut sensors, [100, -50, 25], [0, 0, 2048], 10_000);
    assert!(sensors.gyro.is_calibrated());
    assert_eq!(sensors.frames(), 10_000);
    // PID-Teiler der JHEF405PRO-Konfiguration: Filter je Teiler.
    assert_eq!(sensors.filter_count * sensors.pid_denom as u32, 10_000);
    assert!(sensors.acc.updated_once);
    close(sensors.acc.magnitude, 1.0, 0.01);
}

#[test]
fn cw90_rotation_axis_and_sign() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    // Ausrichtung Cw90 in Gruppe 540, Offset 7.
    let idx = find(540).expect("PGN 540");
    cfg.set_u8(idx, 7, 2);
    let mut sensors = Sensors::new(&cfg, ImuKind::Icm42688p, ImuKind::Icm42688p.gyro_rate_hz(0))
        .expect("Sensors");
    // Ruhig kalibrieren.
    feed(&mut sensors, [0, 0, 0], [0, 0, 2048], 10_000);
    assert!(sensors.gyro.is_calibrated());
    // Feste Drehung um die Sensor-x-Achse: Rohwert 16384 =
    // 1000 deg/s bei 2000 deg/s Skalierung (32768/2).
    // Cw90: x -> -y (apply: x=v.y, y=-v.x), also gyro.imu.y
    // wird -1000 deg/s, x und z bleiben 0.
    feed(&mut sensors, [16384, 0, 0], [0, 0, 2048], 200);
    let scale = 2000.0 / 32768.0;
    close(sensors.gyro.imu[1], -16384.0 * scale, 0.01);
    close(sensors.gyro.imu[0], 0.0, 0.01);
    close(sensors.gyro.imu[2], 0.0, 0.01);
}

#[test]
fn unloaded_groups_return_none() {
    // Config::new() ohne Board: Gruppen sind `Unported` und
    // enthalten nur Nullen, also kein Aufbau.
    assert!(Sensors::new(
        &Config::new(),
        ImuKind::Icm42688p,
        ImuKind::Icm42688p.gyro_rate_hz(0)
    )
    .is_none());
}

fn with_denom(denom: u8, kind: ImuKind) -> Sensors {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.set_u8(find(504).expect("PGN 504"), 0, denom);
    Sensors::new(&cfg, kind, kind.gyro_rate_hz(0)).expect("Sensors")
}

#[test]
fn filter_runs_every_pid_denom_frames() {
    for (denom, frames, expected) in [(1, 5, 5), (2, 1, 0), (2, 2, 1), (2, 5, 2), (4, 8, 2)] {
        let mut sensors = with_denom(denom, ImuKind::Icm42688p);
        feed(&mut sensors, [0; 3], [0, 0, 2048], frames);
        assert_eq!(sensors.filter_count, expected, "denom {denom}");
    }
    // 0 ist ungueltig und zaehlt wie 1, statt durch 0 zu teilen.
    let mut sensors = with_denom(0, ImuKind::Icm42688p);
    feed(&mut sensors, [0; 3], [0, 0, 2048], 3);
    assert_eq!((sensors.pid_denom, sensors.filter_count), (1, 3));
}

#[test]
fn acceleration_runs_at_its_own_rate() {
    // ICM: 8000/1000 = 8, BMI270: 3200/800 = 4.
    for (kind, every) in [(ImuKind::Icm42688p, 8), (ImuKind::Bmi270, 4)] {
        let mut sensors = with_denom(1, kind);
        feed(&mut sensors, [0; 3], [0, 0, 2048], every - 1);
        assert!(!sensors.acc.updated_once);
        feed(&mut sensors, [0; 3], [0, 0, 2048], 1);
        assert!(sensors.acc.updated_once);
    }
}

/// Der Aufbau aus der Konfiguration muss bitgleich dasselbe ergeben
/// wie ein von Hand aus den einzelnen Gruppen gebauter Gyro.
#[test]
fn filtered_values_match_hand_built_gyro() {
    let cfg = Config::with_board(&JHEF405PRO);
    let group = |pgn| cfg.bytes(find(pgn).expect("PGN"));
    let kind = ImuKind::Icm42688p;
    let dev = GyroDeviceConfig::from_bytes(group(540)).expect("540");
    let mut sensors = Sensors::new(&cfg, kind, kind.gyro_rate_hz(0)).expect("Sensors");
    let denom = u32::from(group(504)[0]);
    let (sample, target) = looptimes(kind.info().gyro_rate_hz, group(504)[0]);
    let mut gyro = Gyro::new(&GyroSetup {
        config: GyroConfig::from_bytes(group(10)).expect("10"),
        dyn_notch: DynNotchConfig::from_bytes(group(554)).expect("554"),
        rpm: RpmFilterConfig::from_bytes(group(544)).expect("544"),
        orientation: SensorOrientation {
            align: SensorAlign::from_u8(dev.alignment),
            custom: matrix_from_decidegrees(dev.custom_alignment),
            board: BoardAlignment::new(board_alignment_degrees(group(2)).expect("2")),
        },
        scale: kind.info().scale,
        has_overflow_protection: kind.info().has_overflow_protection,
        sample_looptime_us: sample,
        target_looptime_us: target,
        max_yaw_rate: 1998,
    });
    gyro.start_calibration(false);
    let motors = MotorRpm {
        telemetry: false,
        hz: &[],
        cycle_time_multiplier: 1.0,
    };
    for n in 1..=30_000u32 {
        // Nach der Kalibrierung Drehung mit 200 Hz Stoerung.
        let raw = if n <= 12_000 {
            [3, -2, 1]
        } else {
            let wave = if n % 40 < 20 { 900 } else { -900 };
            [2000 + wave, -1500 + wave, 700 - wave]
        };
        let now_us = n * 125;
        sensors.on_frame(&frame(raw, [0, 0, 2048]), now_us, 168);
        gyro.update(raw);
        if n % denom == 0 {
            gyro.filter(now_us, &motors, 0);
        }
        assert_eq!(sensors.gyro.filtered, gyro.filtered, "Messung {n}");
    }
    assert!(gyro.is_calibrated() && gyro.filtered[0].abs() > 1.0);
}

#[test]
fn diag_times_round_up_max_only() {
    let stats = ReadStats {
        min_period: 20_999,
        max_period: 21_001,
        max_dma: 1_679,
        ..ReadStats::default()
    };
    let times = |min_us, max_us, dma_us| DiagTimes {
        min_us,
        max_us,
        dma_us,
    };
    assert_eq!(diag_times(&stats, 168), times(124, 126, 9));
    let exact = ReadStats {
        max_period: 21_000,
        ..stats
    };
    assert_eq!(diag_times(&exact, 168).max_us, 125);
    // Ohne Takt nicht durch 0 teilen.
    assert_eq!(diag_times(&stats, 0), times(20_999, 21_001, 1_679));
}

#[test]
fn mode_names_match_test_script() {
    let names = [
        ReadMode::Init,
        ReadMode::IntDma,
        ReadMode::Int,
        ReadMode::NoInt,
    ]
    .map(mode_name);
    assert_eq!(names, ["INIT", "INT_DMA", "INT", "NO_INT"]);
}

/// BMI270 ohne Hardware-Filter: 6400 Hz, die Beschleunigung weiter mit 800 Hz.
/// LSM6DSO mit gemessener Rate: der Teiler rundet auf den achten Messwert.
#[test]
fn rates_from_the_sensor_set_the_looptime_and_divider() {
    let cfg = Config::with_board(&JHEF405PRO);
    for (kind, rate, looptime, divider) in [
        (ImuKind::Bmi270, 3200, 312, 4),
        (ImuKind::Bmi270, 6400, 156, 8),
        (ImuKind::Lsm6dso, 6600, 151, 8),
        (ImuKind::Icm45686, 6400, 156, 4),
    ] {
        let sensors = Sensors::new(&cfg, kind, rate).expect("Sensors");
        assert_eq!(looptimes(rate, 1).0, looptime);
        assert_eq!(sensors.acc_divisor(), divider, "{kind:?} {rate}");
    }
}

/// C: `MSP_STATUS` (src/main/msp/msp.c:1206)
#[test]
fn sensoren_in_msp_status() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    assert_eq!(status_flags(&cfg, true, true), 0b10_0011);
    assert_eq!(status_flags(&cfg, true, false), 0b10_0001);
    assert_eq!(status_flags(&cfg, false, true), 0b00_0010);
    let acc = find(35).expect("Gruppe 35");
    cfg.bytes_mut(acc)[2] = 1; // ACC_NONE
    assert_eq!(status_flags(&cfg, true, true), 0b10_0010);
}
