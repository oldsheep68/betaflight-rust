// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c
//! Kopfzeilen des Flugschreibers mit Firmware, Board und Einstellungen.
//!
//! Die Tabelle [`LINES`] ist aus `blackboxWriteSysinfo` erzeugt, Reihenfolge und Namen wie im Original.
//! Fast alle Zeilen geben Einstellungen als Zahl aus; der Rest steht in [`Value`].

use super::encoding::Sink;
use bf_common::printf::{format, Arg};
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::*;
use bf_config::pg::{find, Config};
use bf_config::view::PgView;
use core::mem::offset_of;

/// Angaben, die nicht in der Konfiguration stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct System<'a> {
    /// C: `FC_VERSION_STRING`
    pub version: &'a str,
    /// C: `shortGitRevision`
    pub revision: &'a str,
    /// C: `targetName`
    pub target: &'a str,
    pub build_date: &'a str,
    pub build_time: &'a str,
    /// Nur bei Builds aus der Cloud. C: `buildKey`
    pub build_key: Option<&'a str>,
    /// C: `releaseName`
    pub release_name: Option<&'a str>,
    pub uid: [u32; 3],
    /// C: `getManufacturerId`
    pub manufacturer: &'a str,
    /// C: `getBoardName`
    pub board: &'a str,
    /// Ortszeit beim Start, ohne Uhr `0000-01-01T00:00:00.000+00:00`. C: `blackboxGetStartDateTime`
    pub start: &'a str,
    /// Schleifen je I- und P-Rahmen. C: `blackboxIInterval`, `blackboxPInterval`
    pub i_interval: i16,
    pub p_interval: i8,
    /// C: `getMotorOutputLow`, `getMotorOutputHigh`
    pub motor_output: [f32; 2],
    /// C: `acc.dev.acc_1G`
    pub acc_1g: u16,
    /// Die Spannung wird aufgezeichnet. C: `testBlackboxCondition(…_VBAT)`
    pub vbat_logged: bool,
    /// C: `vbatReference`
    pub vbat_reference: u16,
    /// µs. C: `gyro.sampleLooptime`
    pub looptime: u32,
    /// C: `activePidLoopDenom`
    pub pid_denom: u8,
    /// C: `useDshotTelemetry`
    pub dshot_telemetry: bool,
    /// C: `debugMode`
    pub debug_mode: u8,
    /// C: `rcSmoothingData->setpointCutoffSetting`, `throttleCutoffSetting`
    pub smoothing_setting: [u8; 2],
    /// C: `rcSmoothingData->debugAxis`
    pub smoothing_axis: u8,
    /// C: `rcSmoothingData->setpointCutoffFrequency`, `throttleCutoffFrequency`
    pub smoothing_cutoff: [u16; 2],
    /// C: `getCurrentRxRateHz`
    pub rx_rate_hz: f32,
    /// Die Firmware enthält Kompass und optischen Flusssensor. C: `USE_MAG`, `USE_OPTICALFLOW`
    pub has_mag: bool,
    pub has_optical_flow: bool,
    /// Gewählte Profile
    pub pid_profile: u8,
    pub rate_profile: u8,
    pub battery_profile: u8,
}

/// rcCommand steht als -1..1 mal diesem Wert im Protokoll. C: `BLACKBOX_RC_COMMAND_SCALE`
pub const RC_COMMAND_SCALE: i32 = 1000;

/// Herkunft einer Zahl in der Konfiguration.
#[derive(Clone, Copy)]
struct Src {
    pgn: u16,
    offset: u16,
    ty: Ty,
}

#[derive(Clone, Copy)]
enum Ty {
    U8,
    I8,
    U16,
    I16,
    U32,
}

struct Line {
    name: &'static str,
    value: Value,
}

enum Value {
    /// Zahlen aus der Konfiguration, durch Komma getrennt
    Num(&'static [Src]),
    Firmware,
    Revision,
    Date,
    BuildKey,
    ReleaseName,
    Uid,
    Board,
    Start,
    Craft,
    IInterval,
    PInterval,
    PRatio,
    GyroScale,
    MotorOutput,
    Acc1g,
    VbatScale,
    VbatRef,
    CurrentSensor,
    Looptime,
    One,
    PidDenom,
    MixerType,
    DshotBidir,
    AccLpf,
    DebugMode,
    DebugName,
    SmoothingSetpoint,
    SmoothingThrottle,
    SmoothingAxis,
    SmoothingActive,
    RxRate,
    CommandScale,
}

const fn num(name: &'static str, src: &'static [Src]) -> Line {
    Line {
        name,
        value: Value::Num(src),
    }
}

macro_rules! src {
    ($pg:ident.$field:ident $([$i:literal])?: $ty:ident) => {
        Src {
            pgn: <$pg as PgView>::PGN,
            offset: (offset_of!($pg, $field) $(+ $i * size(Ty::$ty))?) as u16,
            ty: Ty::$ty,
        }
    };
}

const fn size(ty: Ty) -> usize {
    match ty {
        Ty::U8 | Ty::I8 => 1,
        Ty::U16 | Ty::I16 => 2,
        Ty::U32 => 4,
    }
}

/// C: src/main/blackbox/blackbox.c:1523 (`blackboxWriteSysinfo`)
static LINES: &[Line] = &[
    Line {
        name: "Firmware type",
        value: Value::Firmware,
    },
    Line {
        name: "Firmware revision",
        value: Value::Revision,
    },
    Line {
        name: "Firmware date",
        value: Value::Date,
    },
    Line {
        name: "Build key",
        value: Value::BuildKey,
    },
    Line {
        name: "Release name",
        value: Value::ReleaseName,
    },
    Line {
        name: "DeviceUID",
        value: Value::Uid,
    },
    Line {
        name: "Board information",
        value: Value::Board,
    },
    Line {
        name: "Log start datetime",
        value: Value::Start,
    },
    Line {
        name: "Craft name",
        value: Value::Craft,
    },
    Line {
        name: "I interval",
        value: Value::IInterval,
    },
    Line {
        name: "P interval",
        value: Value::PInterval,
    },
    Line {
        name: "P ratio",
        value: Value::PRatio,
    },
    num("maxthrottle", &[src!(MotorConfig.maxthrottle: U16)]),
    Line {
        name: "gyro_scale",
        value: Value::GyroScale,
    },
    Line {
        name: "motorOutput",
        value: Value::MotorOutput,
    },
    num("motor_kv", &[src!(MotorConfig.kv: U16)]),
    Line {
        name: "acc_1G",
        value: Value::Acc1g,
    },
    Line {
        name: "vbat_scale",
        value: Value::VbatScale,
    },
    num(
        "vbatcellvoltage",
        &[
            src!(BatteryProfiles.vbatmincellvoltage: U16),
            src!(BatteryProfiles.vbatwarningcellvoltage: U16),
            src!(BatteryProfiles.vbatmaxcellvoltage: U16),
        ],
    ),
    Line {
        name: "vbatref",
        value: Value::VbatRef,
    },
    Line {
        name: "currentSensor",
        value: Value::CurrentSensor,
    },
    Line {
        name: "looptime",
        value: Value::Looptime,
    },
    Line {
        name: "gyro_sync_denom",
        value: Value::One,
    },
    Line {
        name: "pid_process_denom",
        value: Value::PidDenom,
    },
    num("thr_mid", &[src!(ControlRateProfiles.thrMid8: U8)]),
    num("thr_expo", &[src!(ControlRateProfiles.thrExpo8: U8)]),
    num("thr_hover", &[src!(ControlRateProfiles.thrHover8: U8)]),
    num("tpa_mode", &[src!(PidProfiles.tpa_mode: U8)]),
    num("tpa_rate", &[src!(PidProfiles.tpa_rate: U8)]),
    num("tpa_breakpoint", &[src!(PidProfiles.tpa_breakpoint: U16)]),
    num("tpa_low_rate", &[src!(PidProfiles.tpa_low_rate: I8)]),
    num(
        "tpa_low_breakpoint",
        &[src!(PidProfiles.tpa_low_breakpoint: U16)],
    ),
    num("tpa_low_always", &[src!(PidProfiles.tpa_low_always: U8)]),
    Line {
        name: "mixer_type",
        value: Value::MixerType,
    },
    num(
        "ez_landing_threshold",
        &[src!(PidProfiles.ez_landing_threshold: U8)],
    ),
    num(
        "ez_landing_limit",
        &[src!(PidProfiles.ez_landing_limit: U8)],
    ),
    num(
        "ez_landing_speed",
        &[src!(PidProfiles.ez_landing_speed: U8)],
    ),
    num(
        "landing_disarm_threshold",
        &[src!(PidProfiles.landing_disarm_threshold: U8)],
    ),
    num(
        "rc_rates",
        &[
            src!(ControlRateProfiles.rcRates [0]: U8),
            src!(ControlRateProfiles.rcRates [1]: U8),
            src!(ControlRateProfiles.rcRates [2]: U8),
        ],
    ),
    num(
        "rc_expo",
        &[
            src!(ControlRateProfiles.rcExpo [0]: U8),
            src!(ControlRateProfiles.rcExpo [1]: U8),
            src!(ControlRateProfiles.rcExpo [2]: U8),
        ],
    ),
    num(
        "rates",
        &[
            src!(ControlRateProfiles.rates [0]: U8),
            src!(ControlRateProfiles.rates [1]: U8),
            src!(ControlRateProfiles.rates [2]: U8),
        ],
    ),
    num(
        "rate_limits",
        &[
            src!(ControlRateProfiles.rate_limit [0]: U16),
            src!(ControlRateProfiles.rate_limit [1]: U16),
            src!(ControlRateProfiles.rate_limit [2]: U16),
        ],
    ),
    num(
        "rollPID",
        &[
            src!(PidProfiles.pid_0_P: U8),
            src!(PidProfiles.pid_0_I: U8),
            src!(PidProfiles.pid_0_D: U8),
        ],
    ),
    num(
        "pitchPID",
        &[
            src!(PidProfiles.pid_1_P: U8),
            src!(PidProfiles.pid_1_I: U8),
            src!(PidProfiles.pid_1_D: U8),
        ],
    ),
    num(
        "yawPID",
        &[
            src!(PidProfiles.pid_2_P: U8),
            src!(PidProfiles.pid_2_I: U8),
            src!(PidProfiles.pid_2_D: U8),
        ],
    ),
    num(
        "levelPID",
        &[
            src!(PidProfiles.pid_3_P: U8),
            src!(PidProfiles.pid_3_I: U8),
            src!(PidProfiles.pid_3_D: U8),
        ],
    ),
    num(
        "d_max",
        &[
            src!(PidProfiles.d_max [0]: U8),
            src!(PidProfiles.d_max [1]: U8),
            src!(PidProfiles.d_max [2]: U8),
        ],
    ),
    num("d_max_gain", &[src!(PidProfiles.d_max_gain: U8)]),
    num("d_max_advance", &[src!(PidProfiles.d_max_advance: U8)]),
    num("dterm_lpf1_type", &[src!(PidProfiles.dterm_lpf1_type: U8)]),
    num(
        "dterm_lpf1_static_hz",
        &[src!(PidProfiles.dterm_lpf1_static_hz: U16)],
    ),
    num(
        "dterm_lpf1_dyn_hz",
        &[
            src!(PidProfiles.dterm_lpf1_dyn_min_hz: U16),
            src!(PidProfiles.dterm_lpf1_dyn_max_hz: U16),
        ],
    ),
    num(
        "dterm_lpf1_dyn_expo",
        &[src!(PidProfiles.dterm_lpf1_dyn_expo: U8)],
    ),
    num("dterm_lpf2_type", &[src!(PidProfiles.dterm_lpf2_type: U8)]),
    num(
        "dterm_lpf2_static_hz",
        &[src!(PidProfiles.dterm_lpf2_static_hz: U16)],
    ),
    num("yaw_lowpass_hz", &[src!(PidProfiles.yaw_lowpass_hz: U16)]),
    num("dterm_notch_hz", &[src!(PidProfiles.dterm_notch_hz: U16)]),
    num(
        "dterm_notch_cutoff",
        &[src!(PidProfiles.dterm_notch_cutoff: U16)],
    ),
    num("iterm_windup", &[src!(PidProfiles.itermWindup: U8)]),
    num("iterm_relax", &[src!(PidProfiles.iterm_relax: U8)]),
    num(
        "iterm_relax_type",
        &[src!(PidProfiles.iterm_relax_type: U8)],
    ),
    num(
        "iterm_relax_cutoff",
        &[src!(PidProfiles.iterm_relax_cutoff: U8)],
    ),
    num(
        "pid_at_min_throttle",
        &[src!(PidProfiles.pidAtMinThrottle: U8)],
    ),
    num(
        "anti_gravity_gain",
        &[src!(PidProfiles.anti_gravity_gain: U8)],
    ),
    num(
        "anti_gravity_cutoff_hz",
        &[src!(PidProfiles.anti_gravity_cutoff_hz: U8)],
    ),
    num(
        "anti_gravity_p_gain",
        &[src!(PidProfiles.anti_gravity_p_gain: U8)],
    ),
    num(
        "ff_weight",
        &[
            src!(PidProfiles.pid_0_F: U16),
            src!(PidProfiles.pid_1_F: U16),
            src!(PidProfiles.pid_2_F: U16),
        ],
    ),
    num(
        "feedforward_transition",
        &[src!(PidProfiles.feedforward_transition: U8)],
    ),
    num(
        "feedforward_averaging",
        &[src!(PidProfiles.feedforward_averaging: U8)],
    ),
    num(
        "feedforward_smooth_factor",
        &[src!(PidProfiles.feedforward_smooth_factor: U8)],
    ),
    num(
        "feedforward_jitter_factor",
        &[src!(PidProfiles.feedforward_jitter_factor: U8)],
    ),
    num(
        "feedforward_boost",
        &[src!(PidProfiles.feedforward_boost: U8)],
    ),
    num(
        "feedforward_max_rate_limit",
        &[src!(PidProfiles.feedforward_max_rate_limit: U8)],
    ),
    num("angle_feedforward", &[src!(PidProfiles.pid_3_F: U16)]),
    num(
        "angle_feedforward_smoothing_ms",
        &[src!(PidProfiles.angle_feedforward_smoothing_ms: U8)],
    ),
    num(
        "feedforward_yaw_hold_gain",
        &[src!(PidProfiles.feedforward_yaw_hold_gain: U8)],
    ),
    num(
        "feedforward_yaw_hold_time",
        &[src!(PidProfiles.feedforward_yaw_hold_time: U8)],
    ),
    num("angle_limit", &[src!(PidProfiles.angle_limit: U8)]),
    num("angle_earth_ref", &[src!(PidProfiles.angle_earth_ref: U8)]),
    num(
        "horizon_limit_degrees",
        &[src!(PidProfiles.horizon_limit_degrees: U8)],
    ),
    num(
        "horizon_delay_ms",
        &[src!(PidProfiles.horizon_delay_ms: U16)],
    ),
    num("acc_limit_yaw", &[src!(PidProfiles.yawRateAccelLimit: U16)]),
    num("acc_limit", &[src!(PidProfiles.rateAccelLimit: U16)]),
    num("pidsum_limit", &[src!(PidProfiles.pidSumLimit: U16)]),
    num("pidsum_limit_yaw", &[src!(PidProfiles.pidSumLimitYaw: U16)]),
    num("deadband", &[src!(RcControlsConfig.deadband: U8)]),
    num("yaw_deadband", &[src!(RcControlsConfig.yaw_deadband: U8)]),
    num(
        "gyro_hardware_lpf",
        &[src!(GyroConfig.gyro_hardware_lpf: U8)],
    ),
    num("gyro_lpf1_type", &[src!(GyroConfig.gyro_lpf1_type: U8)]),
    num(
        "gyro_lpf1_static_hz",
        &[src!(GyroConfig.gyro_lpf1_static_hz: U16)],
    ),
    num(
        "gyro_lpf1_dyn_hz",
        &[
            src!(GyroConfig.gyro_lpf1_dyn_min_hz: U16),
            src!(GyroConfig.gyro_lpf1_dyn_max_hz: U16),
        ],
    ),
    num(
        "gyro_lpf1_dyn_expo",
        &[src!(GyroConfig.gyro_lpf1_dyn_expo: U8)],
    ),
    num("gyro_lpf2_type", &[src!(GyroConfig.gyro_lpf2_type: U8)]),
    num(
        "gyro_lpf2_static_hz",
        &[src!(GyroConfig.gyro_lpf2_static_hz: U16)],
    ),
    num(
        "gyro_notch_hz",
        &[
            src!(GyroConfig.gyro_soft_notch_hz_1: U16),
            src!(GyroConfig.gyro_soft_notch_hz_2: U16),
        ],
    ),
    num(
        "gyro_notch_cutoff",
        &[
            src!(GyroConfig.gyro_soft_notch_cutoff_1: U16),
            src!(GyroConfig.gyro_soft_notch_cutoff_2: U16),
        ],
    ),
    num(
        "gyro_enabled_bitmask",
        &[src!(GyroConfig.gyro_enabled_bitmask: U8)],
    ),
    num(
        "gyro_debug_axis",
        &[src!(GyroConfig.gyro_filter_debug_axis: U8)],
    ),
    num(
        "dyn_notch_max_hz",
        &[src!(DynNotchConfig.dyn_notch_max_hz: U16)],
    ),
    num(
        "dyn_notch_count",
        &[src!(DynNotchConfig.dyn_notch_count: U8)],
    ),
    num("dyn_notch_q", &[src!(DynNotchConfig.dyn_notch_q: U16)]),
    num(
        "dyn_notch_min_hz",
        &[src!(DynNotchConfig.dyn_notch_min_hz: U16)],
    ),
    Line {
        name: "dshot_bidir",
        value: Value::DshotBidir,
    },
    num("motor_poles", &[src!(MotorConfig.motorPoleCount: U8)]),
    num(
        "rpm_filter_harmonics",
        &[src!(RpmFilterConfig.rpm_filter_harmonics: U8)],
    ),
    num(
        "rpm_filter_weights",
        &[
            src!(RpmFilterConfig.rpm_filter_weights [0]: U8),
            src!(RpmFilterConfig.rpm_filter_weights [1]: U8),
            src!(RpmFilterConfig.rpm_filter_weights [2]: U8),
        ],
    ),
    num("rpm_filter_q", &[src!(RpmFilterConfig.rpm_filter_q: U16)]),
    num(
        "rpm_filter_min_hz",
        &[src!(RpmFilterConfig.rpm_filter_min_hz: U8)],
    ),
    num(
        "rpm_filter_fade_range_hz",
        &[src!(RpmFilterConfig.rpm_filter_fade_range_hz: U16)],
    ),
    num(
        "rpm_filter_lpf_hz",
        &[src!(RpmFilterConfig.rpm_filter_lpf_hz: U16)],
    ),
    Line {
        name: "acc_lpf_hz",
        value: Value::AccLpf,
    },
    num(
        "acc_hardware",
        &[src!(AccelerometerConfig.acc_hardware: U8)],
    ),
    num("baro_hardware", &[src!(BarometerConfig.baro_hardware: U8)]),
    num(
        "baro_drift",
        &[src!(BarometerConfig.baroTempDriftCmPer10C: I16)],
    ),
    num(
        "altitude_source",
        &[src!(PositionConfig.altitude_source: U8)],
    ),
    num(
        "altitude_prefer_baro",
        &[src!(PositionConfig.altitude_prefer_baro: U8)],
    ),
    num("altitude_lpf", &[src!(PositionConfig.altitude_lpf: U16)]),
    num(
        "altitude_d_lpf",
        &[src!(PositionConfig.altitude_d_lpf: U16)],
    ),
    num(
        "ap_landing_altitude_m",
        &[src!(AutopilotConfig.landingAltitudeM: U8)],
    ),
    num(
        "ap_hover_throttle",
        &[src!(AutopilotConfig.hoverThrottle: U16)],
    ),
    num("ap_throttle_min", &[src!(AutopilotConfig.throttleMin: U16)]),
    num("ap_throttle_max", &[src!(AutopilotConfig.throttleMax: U16)]),
    num("ap_altitude_p", &[src!(AutopilotConfig.altitudeP: U8)]),
    num("ap_altitude_i", &[src!(AutopilotConfig.altitudeI: U8)]),
    num("ap_altitude_d", &[src!(AutopilotConfig.altitudeD: U8)]),
    num("ap_altitude_a", &[src!(AutopilotConfig.altitudeA: U8)]),
    num("ap_altitude_f", &[src!(AutopilotConfig.altitudeF: U8)]),
    num("ap_position_p", &[src!(AutopilotConfig.positionP: U8)]),
    num("ap_position_i", &[src!(AutopilotConfig.positionI: U8)]),
    num("ap_position_d", &[src!(AutopilotConfig.positionD: U8)]),
    num("ap_position_a", &[src!(AutopilotConfig.positionA: U8)]),
    num("ap_position_f", &[src!(AutopilotConfig.positionF: U8)]),
    num(
        "ap_position_cutoff",
        &[src!(AutopilotConfig.positionCutoff: U8)],
    ),
    num(
        "ap_stop_threshold",
        &[src!(AutopilotConfig.stopThreshold: U8)],
    ),
    num("ap_max_angle", &[src!(AutopilotConfig.maxAngle: U8)]),
    num("ap_max_yaw_rate", &[src!(AutopilotConfig.maxYawRate: U8)]),
    num("ap_yaw_p", &[src!(AutopilotConfig.yawP: U8)]),
    num("mag_hardware", &[src!(CompassConfig.mag_hardware: U8)]),
    num(
        "opticalflow_hardware",
        &[src!(OpticalflowConfig.opticalflow_hardware: U8)],
    ),
    num(
        "opticalflow_rotation",
        &[src!(OpticalflowConfig.rotation: U16)],
    ),
    num("opticalflow_flip_x", &[src!(OpticalflowConfig.flip_x: U8)]),
    num(
        "gyro_cal_on_first_arm",
        &[src!(ArmingConfig.gyro_cal_on_first_arm: U8)],
    ),
    num(
        "airmode_activate_throttle",
        &[src!(RxConfig.airModeActivateThreshold: U8)],
    ),
    num("serialrx_provider", &[src!(RxConfig.serialrx_provider: U8)]),
    num(
        "use_unsynced_pwm",
        &[src!(MotorConfig.dev_useContinuousUpdate: U8)],
    ),
    num(
        "motor_pwm_protocol",
        &[src!(MotorConfig.dev_motorProtocol: U8)],
    ),
    num("motor_pwm_rate", &[src!(MotorConfig.dev_motorPwmRate: U16)]),
    num("motor_idle", &[src!(MotorConfig.motorIdle: U16)]),
    Line {
        name: "debug_mode",
        value: Value::DebugMode,
    },
    Line {
        name: "debug_mode_name",
        value: Value::DebugName,
    },
    num("features", &[src!(FeatureConfig.enabledFeatures: U32)]),
    num("rc_smoothing", &[src!(RxConfig.rc_smoothing: U8)]),
    num(
        "rc_smoothing_auto_factor",
        &[src!(RxConfig.rc_smoothing_auto_factor_rpy: U8)],
    ),
    num(
        "rc_smoothing_auto_factor_throttle",
        &[src!(RxConfig.rc_smoothing_auto_factor_throttle: U8)],
    ),
    Line {
        name: "rc_smoothing_setpoint_cutoff",
        value: Value::SmoothingSetpoint,
    },
    Line {
        name: "rc_smoothing_throttle_cutoff",
        value: Value::SmoothingThrottle,
    },
    Line {
        name: "rc_smoothing_debug_axis",
        value: Value::SmoothingAxis,
    },
    Line {
        name: "rc_smoothing_active_cutoffs_ff_sp_thr",
        value: Value::SmoothingActive,
    },
    Line {
        name: "rc_smoothing_rx_smoothed",
        value: Value::RxRate,
    },
    num("rates_type", &[src!(ControlRateProfiles.rates_type: U8)]),
    num(
        "fields_disabled_mask",
        &[src!(BlackboxConfig.fields_disabled_mask: U32)],
    ),
    num(
        "blackbox_high_resolution",
        &[src!(BlackboxConfig.high_resolution: U8)],
    ),
    Line {
        name: "rc_command_scale",
        value: Value::CommandScale,
    },
    num(
        "vbat_sag_compensation",
        &[src!(PidProfiles.vbat_sag_compensation: U8)],
    ),
    num(
        "dyn_idle_min_rpm",
        &[src!(PidProfiles.dyn_idle_min_rpm: U8)],
    ),
    num("dyn_idle_p_gain", &[src!(PidProfiles.dyn_idle_p_gain: U8)]),
    num("dyn_idle_i_gain", &[src!(PidProfiles.dyn_idle_i_gain: U8)]),
    num("dyn_idle_d_gain", &[src!(PidProfiles.dyn_idle_d_gain: U8)]),
    num(
        "dyn_idle_max_increase",
        &[src!(PidProfiles.dyn_idle_max_increase: U8)],
    ),
    num(
        "simplified_pids_mode",
        &[src!(PidProfiles.simplified_pids_mode: U8)],
    ),
    num(
        "simplified_master_multiplier",
        &[src!(PidProfiles.simplified_master_multiplier: U8)],
    ),
    num(
        "simplified_i_gain",
        &[src!(PidProfiles.simplified_i_gain: U8)],
    ),
    num(
        "simplified_d_gain",
        &[src!(PidProfiles.simplified_d_gain: U8)],
    ),
    num(
        "simplified_pi_gain",
        &[src!(PidProfiles.simplified_pi_gain: U8)],
    ),
    num(
        "simplified_d_max_gain",
        &[src!(PidProfiles.simplified_d_max_gain: U8)],
    ),
    num(
        "simplified_feedforward_gain",
        &[src!(PidProfiles.simplified_feedforward_gain: U8)],
    ),
    num(
        "simplified_pitch_d_gain",
        &[src!(PidProfiles.simplified_roll_pitch_ratio: U8)],
    ),
    num(
        "simplified_pitch_pi_gain",
        &[src!(PidProfiles.simplified_pitch_pi_gain: U8)],
    ),
    num(
        "simplified_dterm_filter",
        &[src!(PidProfiles.simplified_dterm_filter: U8)],
    ),
    num(
        "simplified_dterm_filter_multiplier",
        &[src!(PidProfiles.simplified_dterm_filter_multiplier: U8)],
    ),
    num(
        "simplified_gyro_filter",
        &[src!(GyroConfig.simplified_gyro_filter: U8)],
    ),
    num(
        "simplified_gyro_filter_multiplier",
        &[src!(GyroConfig.simplified_gyro_filter_multiplier: U8)],
    ),
    num(
        "motor_output_limit",
        &[src!(PidProfiles.motor_output_limit: U8)],
    ),
    num(
        "throttle_limit_type",
        &[src!(ControlRateProfiles.throttle_limit_type: U8)],
    ),
    num(
        "throttle_limit_percent",
        &[src!(ControlRateProfiles.throttle_limit_percent: U8)],
    ),
    num("throttle_boost", &[src!(PidProfiles.throttle_boost: U8)]),
    num(
        "throttle_boost_cutoff",
        &[src!(PidProfiles.throttle_boost_cutoff: U8)],
    ),
    num(
        "thrust_linear",
        &[src!(PidProfiles.thrustLinearization: U8)],
    ),
    num("gps_provider", &[src!(GpsConfig.provider: U8)]),
    num(
        "gps_set_home_point_once",
        &[src!(GpsConfig.gps_set_home_point_once: U8)],
    ),
    num("gps_use_3d_speed", &[src!(GpsConfig.gps_use_3d_speed: U8)]),
    num(
        "gps_rescue_min_start_dist",
        &[src!(GpsRescueConfig.minStartDistM: U16)],
    ),
    num(
        "gps_rescue_alt_mode",
        &[src!(GpsRescueConfig.altitudeMode: U8)],
    ),
    num(
        "gps_rescue_initial_climb",
        &[src!(GpsRescueConfig.initialClimbM: U16)],
    ),
    num(
        "gps_rescue_ascend_rate",
        &[src!(GpsRescueConfig.ascendRate: U16)],
    ),
    num(
        "gps_rescue_return_alt",
        &[src!(GpsRescueConfig.returnAltitudeM: U16)],
    ),
    num(
        "gps_rescue_ground_speed",
        &[src!(GpsRescueConfig.groundSpeedCmS: U16)],
    ),
    num(
        "gps_rescue_descent_dist",
        &[src!(GpsRescueConfig.descentDistanceM: U16)],
    ),
    num(
        "gps_rescue_descend_rate",
        &[src!(GpsRescueConfig.descendRate: U16)],
    ),
    num(
        "gps_rescue_sanity_checks",
        &[src!(GpsRescueConfig.sanityChecks: U8)],
    ),
    num("gps_rescue_min_sats", &[src!(GpsRescueConfig.minSats: U8)]),
    num(
        "gps_rescue_allow_arming_without_fix",
        &[src!(GpsRescueConfig.allowArmingWithoutFix: U8)],
    ),
    num("alt_hold_climb_rate", &[src!(AltHoldConfig.climbRate: U8)]),
    num("alt_hold_deadband", &[src!(AltHoldConfig.deadband: U8)]),
    num("pos_hold_deadband", &[src!(PosHoldConfig.deadband: U8)]),
];

/// C: `lookupTableMixerType` und `debugModeNames` in der Tabelle der CLI
const LOOKUP_MIXER_TYPE: usize = 63;
const LOOKUP_DEBUG: usize = 24;

/// C: `CURRENT_METER_ADC`
const CURRENT_METER_ADC: u8 = 1;

/// Schreibt die Zeile `index` und liefert die Nummer der nächsten, `None` nach der letzten.
/// Erste Zeile: 0. Eine Zeile ist höchstens 64 Zeichen lang, dazu kommen lange Namen im Craft name.
/// C: src/main/blackbox/blackbox.c:1523 (`blackboxWriteSysinfo`)
pub fn line(
    mut index: usize,
    out: &mut impl Sink,
    cfg: &Config,
    sys: &System<'_>,
) -> Option<usize> {
    // Diese Zeilen gibt es im Original nur, wenn sie beim Übersetzen bekannt sind.
    while let Some(l) = LINES.get(index) {
        let skip = match l.value {
            Value::BuildKey => sys.build_key.is_none(),
            Value::ReleaseName => sys.release_name.is_none(),
            Value::Num(src) => match src.first().map(|s| s.pgn) {
                Some(CompassConfig::PGN) => !sys.has_mag,
                Some(OpticalflowConfig::PGN) => !sys.has_optical_flow,
                _ => false,
            },
            _ => false,
        };
        if !skip {
            break;
        }
        index += 1;
    }
    let l = LINES.get(index)?;
    let mut print = |fmt: &str, args: &[Arg<'_>]| {
        let mut put = |b| out.write(b);
        format(&mut put, "H %s:", &[Arg::S(l.name)]);
        format(&mut put, fmt, args);
        put(b'\n');
    };
    let int = |v: u32| Arg::I(v as i32);
    let text = |s| Arg::S(s);
    match l.value {
        Value::Num(src) => {
            let v = |i: usize| Arg::I(src.get(i).map_or(0, |s| number(s, cfg, sys)));
            match src.len() {
                1 => print("%d", &[v(0)]),
                2 => print("%d,%d", &[v(0), v(1)]),
                _ => print("%d,%d,%d", &[v(0), v(1), v(2)]),
            }
        }
        Value::Firmware => print("%s", &[text("Betaflight")]),
        Value::Revision => print(
            "Betaflight %s (%s) %s",
            &[text(sys.version), text(sys.revision), text(sys.target)],
        ),
        Value::Date => print("%s %s", &[text(sys.build_date), text(sys.build_time)]),
        Value::BuildKey => print("%s", &[text(sys.build_key.unwrap_or(""))]),
        Value::ReleaseName => print("%s", &[text(sys.release_name.unwrap_or(""))]),
        Value::Uid => print("%08x%08x%08x", &sys.uid.map(Arg::U)),
        Value::Board => print("%s %s", &[text(sys.manufacturer), text(sys.board)]),
        Value::Start => print("%s", &[text(sys.start)]),
        Value::Craft => {
            let name = &cfg.get::<PilotConfig>().craftName;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            for b in b"H Craft name:".iter().chain(&name[..len]) {
                out.write(*b);
            }
            out.write(b'\n');
        }
        Value::IInterval => print("%d", &[Arg::I(sys.i_interval.into())]),
        Value::PInterval => print("%d", &[Arg::I(sys.p_interval.into())]),
        Value::PRatio => {
            let ratio = i32::from(sys.i_interval).checked_div(sys.p_interval.into());
            print("%d", &[Arg::I(ratio.unwrap_or(0))]);
        }
        Value::GyroScale => print("0x%x", &[Arg::U(1.0f32.to_bits())]),
        Value::MotorOutput => {
            // C speichert das Ergebnis von `lrintf` in `uint16_t`
            let v = |f| Arg::I((libm::rintf(f) as i32 as u16).into());
            print("%d,%d", &[v(sys.motor_output[0]), v(sys.motor_output[1])]);
        }
        Value::Acc1g => print("%d", &[Arg::I(sys.acc_1g.into())]),
        Value::VbatScale => {
            if !sys.vbat_logged {
                return Some(index + 3); // ohne die beiden folgenden Zeilen zur Spannung
            }
            let scale = cfg.get::<VoltageSensorADCConfig>().vbatscale;
            print("%d", &[Arg::I(scale.into())]);
        }
        Value::VbatRef => print("%d", &[Arg::I(sys.vbat_reference.into())]),
        Value::CurrentSensor => {
            if cfg.get::<BatteryConfig>().currentMeterSource == CURRENT_METER_ADC {
                let c = cfg.get::<CurrentSensorADCConfig>();
                print("%d,%d", &[Arg::I(c.offset.into()), Arg::I(c.scale.into())]);
            }
        }
        Value::Looptime => print("%d", &[int(sys.looptime)]),
        Value::One => print("%d", &[Arg::I(1)]),
        Value::PidDenom => print("%d", &[Arg::I(sys.pid_denom.into())]),
        Value::MixerType => {
            let kind = cfg.get::<MixerConfig>().mixer_type;
            print("%s", &[text(name(LOOKUP_MIXER_TYPE, kind).unwrap_or(""))]);
        }
        Value::DshotBidir => print("%d", &[Arg::I(sys.dshot_telemetry.into())]),
        Value::AccLpf => {
            let hz = cfg.get::<AccelerometerConfig>().acc_lpf_hz;
            print("%d", &[Arg::I(i32::from(hz) * 100)]);
        }
        Value::DebugMode => print("%d", &[Arg::I(sys.debug_mode.into())]),
        Value::DebugName => {
            let name = name(LOOKUP_DEBUG, sys.debug_mode).filter(|n| !n.is_empty());
            print("%s", &[text(name.unwrap_or("UNKNOWN"))]);
        }
        Value::SmoothingSetpoint => print("%d", &[Arg::I(sys.smoothing_setting[0].into())]),
        Value::SmoothingThrottle => print("%d", &[Arg::I(sys.smoothing_setting[1].into())]),
        Value::SmoothingAxis => print("%d", &[Arg::I(sys.smoothing_axis.into())]),
        Value::SmoothingActive => print("%d,%d", &sys.smoothing_cutoff.map(|v| Arg::I(v.into()))),
        Value::RxRate => print("%d", &[Arg::I(libm::rintf(sys.rx_rate_hz) as i32)]),
        Value::CommandScale => print("%d", &[Arg::I(RC_COMMAND_SCALE)]),
    }
    Some(index + 1)
}

fn name(table: usize, value: u8) -> Option<&'static str> {
    LOOKUP.get(table)?.get(usize::from(value)).copied()
}

/// Eine Zahl aus der Konfiguration, bei Profilen aus dem gewählten.
fn number(src: &Src, cfg: &Config, sys: &System<'_>) -> i32 {
    let Some(idx) = find(src.pgn) else { return 0 };
    let start = match src.pgn {
        PidProfiles::PGN => usize::from(sys.pid_profile) * size_of::<PidProfiles>(),
        ControlRateProfiles::PGN => {
            usize::from(sys.rate_profile) * size_of::<ControlRateProfiles>()
        }
        BatteryProfiles::PGN => usize::from(sys.battery_profile) * size_of::<BatteryProfiles>(),
        _ => 0,
    };
    let at = start + usize::from(src.offset);
    match src.ty {
        Ty::U8 => cfg.u8_at(idx, at).into(),
        Ty::I8 => (cfg.u8_at(idx, at) as i8).into(),
        Ty::U16 => cfg.u16_at(idx, at).into(),
        Ty::I16 => (cfg.u16_at(idx, at) as i16).into(),
        Ty::U32 => cfg.u32_at(idx, at) as i32,
    }
}
