// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer_init.c
//! Mischer-Tabellen und Profilwerte: `mixerInit`, `mixerInitProfile`,
//! `initEscEndpoints`, `mixerResetRpmLimiter`, `mixerLoadMix`.
//! Die C-Globale `mixerRuntime` wird hier als `MixerRuntime` getragen;
//! `currentMixerMode` wird als `mixer_mode` mitgefuehrt.

use crate::motor_range::{endpoints, estimate_max_rpm, is_dshot, MotorEndpoints};
use crate::shared::feature;
use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_config::gen_pg::{CustomMotorMixer, Flight3DConfig, MixerConfig, MotorConfig, PidProfiles};
use bf_config::gen_tables::MIXERS;

/// C: `MAX_SUPPORTED_MOTORS`
pub const MAX_SUPPORTED_MOTORS: usize = 8;

/// C: `MIXER_CUSTOM`, `MIXER_CUSTOM_AIRPLANE`, `MIXER_CUSTOM_TRI`
/// (`src/main/flight/mixer.h`): benutzen die eigenen `customMotorMixer`-Zeilen.
const MIXER_CUSTOM: u8 = 23;
const MIXER_CUSTOM_AIRPLANE: u8 = 24;
const MIXER_CUSTOM_TRI: u8 = 25;

/// C: `CELL_VOLTAGE_FULL_CV` (`src/main/sensors/battery.h:31`)
const CELL_VOLTAGE_FULL_CV: f32 = 420.0;

/// Eingabe fuer `MixerRuntime::new` / `set_profile`.
///
/// `pid_dt` entspricht `pidRuntime.dT` (`pidGetDT()`), `features` der
/// Feature-Maske (`featureIsEnabled(FEATURE_3D)`), `vbat_warning` dem
/// `vbatwarningcellvoltage` des aktiven Batteri­profils,
/// `battery_voltage` dem `getBatteryVoltage()` (`voltageMeter.displayFiltered`)
/// zum Zeitpunkt von `mixerInitProfile`.
pub struct MixerSetup<'a> {
    pub mixer: &'a MixerConfig,
    pub motor: &'a MotorConfig,
    pub flight3d: &'a Flight3DConfig,
    pub profile: &'a PidProfiles,
    pub custom: &'a [CustomMotorMixer; 8],
    pub features: u32,
    pub pid_dt: f32,
    pub vbat_warning: u16,
    pub battery_voltage: u16,
}

/// C: `mixerRuntime_t` (`src/main/flight/mixer_init.h:28`).
/// Die Feldreihenfolge folgt der C-Struktur; die bedingten Blöcke
/// (`USE_DYN_IDLE`, `USE_BATTERY_VOLTAGE_SAG_COMPENSATION`, `USE_RPM_LIMIT`,
/// `USE_LAUNCH_CONTROL`) sind in der Oracle-Build alle aktiv und daher
/// hier immer vorhanden.
pub struct MixerRuntime {
    pub mixer_mode: u8,
    pub motor_count: usize,
    pub current: [CustomMotorMixer; 8],
    pub launch: [CustomMotorMixer; 8],
    pub feature3d_enabled: bool,
    pub ends: MotorEndpoints,
    pub dyn_idle_max_increase: f32,
    pub dyn_idle_start_increase: f32,
    pub dyn_idle_min_rps: f32,
    pub dyn_idle_p_gain: f32,
    pub prev_min_rps: f32,
    pub dyn_idle_i_gain: f32,
    pub dyn_idle_d_gain: f32,
    pub dyn_idle_i: f32,
    pub min_rps_delay_k: f32,
    pub vbat_sag_compensation_factor: f32,
    pub vbat_full: f32,
    pub vbat_range_to_compensate: f32,
    pub rpm_limiter_rpm_limit: f32,
    pub rpm_limiter_throttle_scale: f32,
    pub rpm_limiter_initial_throttle_scale: f32,
    pub rpm_limiter_p_gain: f32,
    pub rpm_limiter_i_gain: f32,
    pub rpm_limiter_d_gain: f32,
    pub rpm_limiter_i: f32,
    pub rpm_limiter_average_rpm_filter: Pt1Filter,
    pub rpm_limiter_throttle_scale_offset_filter: Pt1Filter,
    pub ez_landing_threshold: f32,
    pub ez_landing_limit: f32,
    pub ez_landing_speed: f32,
}

impl MixerRuntime {
    fn zero() -> Self {
        Self {
            mixer_mode: 0,
            motor_count: 0,
            current: [CustomMotorMixer {
                throttle: 0.0,
                roll: 0.0,
                pitch: 0.0,
                yaw: 0.0,
            }; 8],
            launch: [CustomMotorMixer {
                throttle: 0.0,
                roll: 0.0,
                pitch: 0.0,
                yaw: 0.0,
            }; 8],
            feature3d_enabled: false,
            ends: MotorEndpoints {
                low: 0.0,
                high: 0.0,
                disarm: 0.0,
                deadband3d_high: 0.0,
                deadband3d_low: 0.0,
            },
            dyn_idle_max_increase: 0.0,
            dyn_idle_start_increase: 0.0,
            dyn_idle_min_rps: 0.0,
            dyn_idle_p_gain: 0.0,
            prev_min_rps: 0.0,
            dyn_idle_i_gain: 0.0,
            dyn_idle_d_gain: 0.0,
            dyn_idle_i: 0.0,
            min_rps_delay_k: 0.0,
            vbat_sag_compensation_factor: 0.0,
            vbat_full: 0.0,
            vbat_range_to_compensate: 0.0,
            rpm_limiter_rpm_limit: 0.0,
            rpm_limiter_throttle_scale: 0.0,
            rpm_limiter_initial_throttle_scale: 0.0,
            rpm_limiter_p_gain: 0.0,
            rpm_limiter_i_gain: 0.0,
            rpm_limiter_d_gain: 0.0,
            rpm_limiter_i: 0.0,
            rpm_limiter_average_rpm_filter: Pt1Filter::new(0.0),
            rpm_limiter_throttle_scale_offset_filter: Pt1Filter::new(0.0),
            ez_landing_threshold: 0.0,
            ez_landing_limit: 0.0,
            ez_landing_speed: 0.0,
        }
    }

    /// C: `mixerInit` (`src/main/flight/mixer_init.c:501`) gefolgt von
    /// `mixerInitProfile` (`src/main/flight/mixer_init.c:353`).
    /// `mixerTricopterInit` (Servos) ist hier nicht enthalten.
    pub fn new(setup: &MixerSetup) -> Self {
        let mut rt = Self::zero();
        rt.mixer_init(setup);
        rt.mixer_init_profile(setup);
        rt
    }

    /// C: `initEscEndpoints` (`src/main/flight/mixer_init.c:330`) gefolgt
    /// von `mixerInitProfile` (`src/main/flight/mixer_init.c:353`) –
    /// die Reihenfolge von `changePidProfile` (`src/main/fc/init.c:751`).
    pub fn set_profile(&mut self, setup: &MixerSetup) {
        self.init_esc_endpoints(setup);
        self.mixer_init_profile(setup);
    }

    /// C: `mixerResetRpmLimiter` (`src/main/flight/mixer_init.c:407`).
    /// `battery_voltage` ist `getBatteryVoltage()` zum Aufrufzeitpunkt.
    pub fn reset_rpm_limiter(&mut self, kv: u16, battery_voltage: u16) {
        self.rpm_limiter_i = 0.0;
        self.rpm_limiter_throttle_scale = constrainf(
            self.rpm_limiter_rpm_limit / estimate_max_rpm(kv, battery_voltage),
            0.0,
            1.0,
        );
        self.rpm_limiter_initial_throttle_scale = self.rpm_limiter_throttle_scale;
    }

    /// C: `mixerInit` (`src/main/flight/mixer_init.c:501`)
    fn mixer_init(&mut self, setup: &MixerSetup) {
        self.mixer_mode = setup.mixer.mixerMode;
        self.feature3d_enabled = setup.features & feature::F3D != 0;
        self.init_esc_endpoints(setup);
        // C: `USE_DYN_IDLE`-Reset vor `mixerConfigureOutput`.
        self.dyn_idle_i = 0.0;
        self.prev_min_rps = 0.0;
        self.configure_output(setup);
    }

    /// C: `initEscEndpoints` (`src/main/flight/mixer_init.c:330`),
    /// die Endpunkte selbst kommen aus `motorInitEndpoints`
    /// (`src/main/drivers/motor.c:237`) via `motor_range::endpoints`.
    fn init_esc_endpoints(&mut self, setup: &MixerSetup) {
        let limit = if setup.profile.motor_output_limit < 100 {
            f32::from(setup.profile.motor_output_limit) / 100.0
        } else {
            1.0
        };
        // `motorInitEndpoints` setzt bei deaktivierten Protokollen die
        // Werte nicht; `endpoints` deckt PWM und DShot ab.
        if is_dshot(setup.motor.dev_motorProtocol) || matches!(setup.motor.dev_motorProtocol, 0..=4)
        {
            let f3d = if setup.features & feature::F3D != 0 {
                Some(setup.flight3d)
            } else {
                None
            };
            self.ends = endpoints(setup.motor, f3d, limit);
        }
    }

    /// C: `mixerInitProfile` (`src/main/flight/mixer_init.c:353`)
    fn mixer_init_profile(&mut self, setup: &MixerSetup) {
        let pid_frequency = 1.0 / setup.pid_dt;
        // C: `USE_DYN_IDLE`
        let use_dshot_telemetry =
            is_dshot(setup.motor.dev_motorProtocol) && setup.motor.dev_useDshotTelemetry != 0;
        if use_dshot_telemetry {
            self.dyn_idle_min_rps = f32::from(setup.profile.dyn_idle_min_rpm) * 100.0 / 60.0;
        } else {
            self.dyn_idle_min_rps = 0.0;
        }
        self.dyn_idle_p_gain = f32::from(setup.profile.dyn_idle_p_gain) * 0.00015;
        self.dyn_idle_i_gain = f32::from(setup.profile.dyn_idle_i_gain) * 0.01 * setup.pid_dt;
        self.dyn_idle_d_gain = f32::from(setup.profile.dyn_idle_d_gain) * 0.0000003 * pid_frequency;
        self.dyn_idle_max_increase = f32::from(setup.profile.dyn_idle_max_increase) * 0.001;
        self.dyn_idle_start_increase = f32::from(setup.motor.motorIdle) * 0.0001;
        self.min_rps_delay_k = 800.0 * setup.pid_dt / 20.0;
        if !self.feature3d_enabled && self.dyn_idle_min_rps != 0.0 {
            self.ends.low = 48.0;
        }
        // C: `USE_BATTERY_VOLTAGE_SAG_COMPENSATION`
        self.vbat_sag_compensation_factor = 0.0;
        if setup.profile.vbat_sag_compensation > 0 && setup.mixer.rpm_limit == 0 {
            self.vbat_full = CELL_VOLTAGE_FULL_CV;
            self.vbat_range_to_compensate = self.vbat_full - f32::from(setup.vbat_warning);
            if self.vbat_range_to_compensate > 0.0 {
                self.vbat_sag_compensation_factor =
                    f32::from(setup.profile.vbat_sag_compensation) / 100.0;
            }
        }
        // C: `USE_RPM_LIMIT`
        self.rpm_limiter_rpm_limit = f32::from(setup.mixer.rpm_limit_value);
        self.rpm_limiter_p_gain = f32::from(setup.mixer.rpm_limit_p) * 15e-6;
        self.rpm_limiter_i_gain = f32::from(setup.mixer.rpm_limit_i) * 1e-3 * setup.pid_dt;
        self.rpm_limiter_d_gain = f32::from(setup.mixer.rpm_limit_d) * 3e-7 * pid_frequency;
        self.rpm_limiter_i = 0.0;
        self.rpm_limiter_average_rpm_filter = Pt1Filter::new(pt1_filter_gain(6.0, setup.pid_dt));
        self.rpm_limiter_throttle_scale_offset_filter =
            Pt1Filter::new(pt1_filter_gain(2.0, setup.pid_dt));
        self.reset_rpm_limiter(setup.motor.kv, setup.battery_voltage);
        // C: `ezLanding*` (immer)
        self.ez_landing_threshold = 2.0 * f32::from(setup.profile.ez_landing_threshold) / 100.0;
        self.ez_landing_limit = f32::from(setup.profile.ez_landing_limit) / 100.0;
        self.ez_landing_speed = 2.0 * f32::from(setup.profile.ez_landing_speed) / 10.0;
    }

    /// C: `mixerConfigureOutput` (`src/main/flight/mixer_init.c:428`)
    fn configure_output(&mut self, setup: &MixerSetup) {
        self.motor_count = 0;
        if matches!(
            setup.mixer.mixerMode,
            MIXER_CUSTOM | MIXER_CUSTOM_AIRPLANE | MIXER_CUSTOM_TRI
        ) {
            for i in 0..MAX_SUPPORTED_MOTORS {
                if setup.custom[i].throttle == 0.0 {
                    break;
                }
                self.current[i] = setup.custom[i];
                self.motor_count += 1;
            }
        } else if let Some(mixer) = MIXERS.get(usize::from(setup.mixer.mixerMode)) {
            self.motor_count = usize::from(mixer.motor_count).min(MAX_SUPPORTED_MOTORS);
            for i in 0..self.motor_count {
                if let Some(m) = mixer.motors.get(i) {
                    self.current[i] = CustomMotorMixer {
                        throttle: m.throttle,
                        roll: m.roll,
                        pitch: m.pitch,
                        yaw: m.yaw,
                    };
                }
            }
        }
        self.load_launch_control_mixer();
    }

    /// C: `loadLaunchControlMixer` (`src/main/flight/mixer_init.c:419`)
    fn load_launch_control_mixer(&mut self) {
        for i in 0..MAX_SUPPORTED_MOTORS {
            self.launch[i] = self.current[i];
            if self.launch[i].pitch < 0.0 {
                self.launch[i].pitch = 0.0;
                self.launch[i].throttle = 0.0;
            }
        }
    }
}

/// C: `constrainf` (`src/main/common/maths.h:185`)
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `mixerLoadMix` (`src/main/flight/mixer_init.c:455`).
/// `mode_index` ist der 0-basierte Index in `mixerNames` (CLI `mixer load`);
/// C rechnet `index++`, also `mixers[mode_index + 1]`. Nur `throttle`
/// wird geloescht, die anderen Felder bleiben bestehen.
pub fn load_mix(mode_index: usize, custom: &mut [CustomMotorMixer; 8]) {
    let index = mode_index + 1;
    for row in custom.iter_mut() {
        row.throttle = 0.0;
    }
    if let Some(mixer) = MIXERS.get(index) {
        for (i, row) in custom
            .iter_mut()
            .enumerate()
            .take(usize::from(mixer.motor_count).min(MAX_SUPPORTED_MOTORS))
        {
            if let Some(m) = mixer.motors.get(i) {
                *row = CustomMotorMixer {
                    throttle: m.throttle,
                    roll: m.roll,
                    pitch: m.pitch,
                    yaw: m.yaw,
                };
            }
        }
    }
}
