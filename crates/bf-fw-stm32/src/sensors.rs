// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/tasks.c (Sensorzyklus)
// und src/main/sensors/gyro_init.c / acceleration_init.c

//! Sensoren ohne Hardware: Gyro und Beschleunigung aus der
//! Konfiguration aufgebaut, je Messung gefüttert.
//!
//! `build_kit` liest die Gruppen 2 (`boardAlignment`), 10
//! (`gyroConfig`), 35 (`accelerometerConfig`), 540
//! (`gyroDeviceConfig`), 544 (`rpmFilterConfig`), 554
//! (`dynNotchConfig`) und den PID-Teiler aus Gruppe 504
//! (`pidConfig`, Offset 0). Fehlt eine Gruppe oder ist sie zu
//! kurz, ist das Ergebnis `None`. `Sensors::new` und der
//! Flugregler in `fc_hw.rs` benutzen denselben Aufbau, damit
//! nicht zwei Wege dieselben Filter einzeln zusammenbauen.

use bf_config::pg::{find, Config, PgState};
use bf_drivers::gyro_read::{ReadMode, ReadStats};
use bf_drivers::imu::{looptimes, Frame, ImuKind};
use bf_flight::dyn_notch::DynNotchConfig;
use bf_flight::rpm_filter::{MotorRpm, RpmFilterConfig};
use bf_sensors::acceleration::Acceleration;
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro::{Gyro, GyroSetup};
use bf_sensors::gyro_config::{
    board_alignment_degrees, AccelerometerConfig, GyroConfig, GyroDeviceConfig,
};

/// PID-Teiler, `u8` an Offset 0 der Gruppe 504.
///
/// C: `pidConfig_t.pid_process_denom` in `src/main/flight/pid.h:364`.
const PGN_PID_CONFIG: u16 = 504;

/// `max_yaw_rate` für den Gierspin-Schutz.
///
/// C: `initYawSpinRecovery(maxYawRate)` in `src/main/fc/rc.c:922`; der Wert
/// kommt dort aus dem Ratenprofil, hier fest bis zur Portierung von `rc.c`.
const MAX_YAW_RATE: i32 = 1998;

fn group_bytes(cfg: &Config, pgn: u16) -> Option<&[u8]> {
    let idx = find(pgn)?;
    // Nicht geladene Gruppen enthalten nur Nullen (`Unported`).
    if cfg.state(idx) == PgState::Unported {
        return None;
    }
    Some(cfg.bytes(idx))
}

/// Aufbau von Gyro und Beschleunigung aus der Konfiguration.
///
/// C: `gyroInit`/`accelerationInit` (gyro_init.c,
/// acceleration_init.c) mit `gyroStartCalibration(false)` danach.
/// Beide Wege — [`Sensors::new`] und der Flugregler in
/// `fc_hw.rs` — benutzen denselben Code, damit die Filter nicht
/// zweimal einzeln aufgebaut werden.
pub struct SensorKit {
    /// C: `gyro_t` (T-230/T-970), Kalibrierung läuft bereits.
    pub gyro: Gyro,
    /// C: `acc_t`
    pub acc: Acceleration,
    /// C: `accelerometerConfig()` als eigene Kopie für `accUpdate`.
    pub acc_cfg: AccelerometerConfig,
    /// C: `activePidLoopDenom` (gyro.c:96); 0 zählt wie 1.
    pub pid_denom: u8,
    /// C: `gyro.sampleLooptime` — Takt des Gyro-Tasks in µs.
    pub sample_looptime_us: u32,
    /// C: `gyro.targetLooptime` — Takt der Regelung in µs.
    pub target_looptime_us: u32,
    /// Jeder wievielte Messwert die Beschleunigung nachführt.
    pub acc_divisor: u32,
}

/// Vorhandene Sensoren für `MSP_STATUS`: ACC Bit 0, BARO Bit 1, GYRO Bit 5. Die App zeigt danach
/// ihre Symbole, und die Modi ANGLE und HORIZON gibt es nur mit ACC. `sensors()` liefert `bool`.
///
/// C: `MSP_STATUS` (src/main/msp/msp.c:1206), `acc_hardware` 1 = `ACC_NONE`
pub fn status_flags(cfg: &Config, gyro: bool, baro: bool) -> u16 {
    // `acc_hardware` liegt an Offset 2 der Gruppe 35.
    let acc = group_bytes(cfg, 35).and_then(|b| b.get(2)) != Some(&1);
    u16::from(gyro && acc) | u16::from(baro) << 1 | u16::from(gyro) << 5
}

/// Gyro und Beschleunigung aus der Konfiguration aufbauen.
///
/// `None` wie bei [`Sensors::new`]: eine Gruppe fehlt oder ist zu
/// kurz. Die Gyro-Kalibrierung startet hier
/// (`gyroStartCalibration(false)` nach `gyroInit` in
/// `src/main/sensors/gyro_init.c`), nicht erst beim ersten Messwert.
pub fn build_kit(cfg: &Config, kind: ImuKind, gyro_rate_hz: u16) -> Option<SensorKit> {
    let board_degrees = board_alignment_degrees(group_bytes(cfg, 2)?)?;
    let gyro_cfg = GyroConfig::from_bytes(group_bytes(cfg, 10)?)?;
    let acc_cfg = AccelerometerConfig::from_bytes(group_bytes(cfg, 35)?)?;
    let dev = GyroDeviceConfig::from_bytes(group_bytes(cfg, 540)?)?;
    let rpm_cfg = RpmFilterConfig::from_bytes(group_bytes(cfg, 544)?)?;
    let dyn_cfg = DynNotchConfig::from_bytes(group_bytes(cfg, 554)?)?;
    let pid_denom_raw = *group_bytes(cfg, PGN_PID_CONFIG)?.first()?;
    let pid_denom = if pid_denom_raw == 0 { 1 } else { pid_denom_raw };

    let info = kind.info();
    let (sample_looptime_us, target_looptime_us) = looptimes(gyro_rate_hz, pid_denom);
    let orientation = SensorOrientation {
        align: SensorAlign::from_u8(dev.alignment),
        custom: matrix_from_decidegrees(dev.custom_alignment),
        board: BoardAlignment::new(board_degrees),
    };

    let mut gyro = Gyro::new(&GyroSetup {
        config: gyro_cfg,
        dyn_notch: dyn_cfg,
        rpm: rpm_cfg,
        orientation,
        scale: info.scale,
        has_overflow_protection: info.has_overflow_protection,
        sample_looptime_us,
        target_looptime_us,
        max_yaw_rate: MAX_YAW_RATE,
    });
    // C: `gyroStartCalibration(false)` nach `gyroInit` in
    // `src/main/sensors/gyro_init.c`.
    gyro.start_calibration(false);

    // Gerundet: der LSM6DSO meldet eine Rate knapp neben dem achtfachen der Beschleunigung.
    let acc_rate = u32::from(info.acc_rate_hz).max(1);
    let acc_divisor = ((u32::from(gyro_rate_hz) + acc_rate / 2) / acc_rate).max(1);
    let acc = Acceleration::new(&acc_cfg, orientation, info.acc_1g, info.acc_rate_hz);

    Some(SensorKit {
        gyro,
        acc,
        acc_cfg,
        pid_denom,
        sample_looptime_us,
        target_looptime_us,
        acc_divisor,
    })
}

pub struct Sensors {
    pub gyro: Gyro,
    pub acc: Acceleration,
    acc_config: AccelerometerConfig,
    pub pid_denom: u8,
    acc_divisor: u32,
    pub filter_count: u32,
    frames_count: u32,
}

impl Sensors {
    pub fn new(cfg: &Config, kind: ImuKind, gyro_rate_hz: u16) -> Option<Self> {
        let kit = build_kit(cfg, kind, gyro_rate_hz)?;
        Some(Self {
            gyro: kit.gyro,
            acc: kit.acc,
            acc_config: kit.acc_cfg,
            pid_denom: kit.pid_denom,
            acc_divisor: kit.acc_divisor,
            filter_count: 0,
            frames_count: 0,
        })
    }

    pub fn on_frame(&mut self, frame: &Frame, now_us: u32, cycles_per_us: u32) {
        let _ = cycles_per_us;
        self.frames_count = self.frames_count.wrapping_add(1);
        self.gyro.update(frame.gyro);
        if self.frames_count.is_multiple_of(self.pid_denom as u32) {
            let motors = MotorRpm {
                telemetry: false,
                hz: &[],
                cycle_time_multiplier: 1.0,
            };
            self.gyro.filter(now_us, &motors, 0);
            self.filter_count = self.filter_count.wrapping_add(1);
        }
        if self.frames_count.is_multiple_of(self.acc_divisor) {
            self.acc.update(frame.acc, &mut self.acc_config);
        }
    }

    /// Jeder wievielte Messwert die Beschleunigung nachführt.
    pub fn acc_divisor(&self) -> u32 {
        self.acc_divisor
    }

    pub fn frames(&self) -> u32 {
        self.frames_count
    }
}

/// Zeiten von `gyro_stats` in Mikrosekunden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagTimes {
    pub min_us: u32,
    pub max_us: u32,
    pub dma_us: u32,
}

/// Zyklen in µs: `max_us` aufgerundet, die anderen abgerundet.
pub fn diag_times(stats: &ReadStats, cycles_per_us: u32) -> DiagTimes {
    let cpu = cycles_per_us.max(1);
    DiagTimes {
        min_us: stats.min_period / cpu,
        max_us: stats.max_period.div_ceil(cpu),
        dma_us: stats.max_dma / cpu,
    }
}

/// Name der Betriebsart in `gyro_stats`.
pub fn mode_name(mode: ReadMode) -> &'static str {
    match mode {
        ReadMode::Init => "INIT",
        ReadMode::IntDma => "INT_DMA",
        ReadMode::Int => "INT",
        ReadMode::NoInt => "NO_INT",
    }
}
