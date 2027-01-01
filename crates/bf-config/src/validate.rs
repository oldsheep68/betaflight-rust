// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/config.c

use crate::gen_pg::*;
use crate::gen_tables::MIXERS;
use crate::pg::Config;

// C: `LPF_MAX_HZ` in src/main/flight/pid.h
const LPF_MAX_HZ: u16 = 1000;
// C: `MOTOR_OUTPUT_LIMIT_PERCENT_MIN`/`MOTOR_OUTPUT_LIMIT_PERCENT_MAX` in
// src/main/flight/pid.h
const MOTOR_OUTPUT_LIMIT_PERCENT_MIN: u8 = 1;
const MOTOR_OUTPUT_LIMIT_PERCENT_MAX: u8 = 100;
// C: `MAX_AUTO_DETECT_CELL_COUNT`, `AUTO_PROFILE_CELL_COUNT_STAY` und
// `AUTO_PROFILE_CELL_COUNT_CHANGE` in src/main/flight/pid.h
const MAX_AUTO_DETECT_CELL_COUNT: i8 = 8;
const AUTO_PROFILE_CELL_COUNT_STAY: i8 = 0;
const AUTO_PROFILE_CELL_COUNT_CHANGE: i8 = -1;
// C: `VOLTAGE_METER_ADC` in src/main/sensors/voltage.h
const VOLTAGE_METER_ADC: u8 = 1;
// C: `VBAT_CELL_VOLTAGE_DEFAULT_MIN`/`VBAT_CELL_VOLTAGE_DEFAULT_MAX` in
// src/main/sensors/battery.h; die Warn- und Voll-Spannung stehen als
// Literale 350 und 410 in `validateAndFixConfig`.
const VBAT_CELL_VOLTAGE_DEFAULT_MIN: u16 = 330;
const VBAT_CELL_VOLTAGE_DEFAULT_MAX: u16 = 430;
const VBAT_CELL_VOLTAGE_DEFAULT_WARNING: u16 = 350;
const VBAT_CELL_VOLTAGE_DEFAULT_FULL: u16 = 410;
// C: `BATTERY_FORCE_CELL_COUNT_MAX` in src/main/sensors/battery.h
const BATTERY_FORCE_CELL_COUNT_MAX: u8 = 24;
// C: `BATTERY_CONSUMPTION_WARNING_PERCENT_MAX` in src/main/sensors/battery.h;
// der Resetwert 10 steht als Literal in `validateAndFixConfig`.
const BATTERY_CONSUMPTION_WARNING_PERCENT_MAX: u8 = 100;
const BATTERY_CONSUMPTION_WARNING_PERCENT_RESET: u8 = 10;

// C: `MIXER_QUADX`, `MIXER_CUSTOM`, `MIXER_CUSTOM_AIRPLANE` und
// `MIXER_CUSTOM_TRI` in src/main/flight/mixer.h
const MIXER_QUADX: u8 = 3;
const MIXER_CUSTOM: u8 = 23;
const MIXER_CUSTOM_AIRPLANE: u8 = 24;
const MIXER_CUSTOM_TRI: u8 = 25;

// C: `RATES_TYPE_ACTUAL` in src/main/fc/controlrate_profile.h
const RATES_TYPE_ACTUAL: u8 = 3;

// C: `ratesSettingLimits` in src/main/config/config.c, Reihenfolge
// `RATES_TYPE_BETAFLIGHT`, `RATES_TYPE_RACEFLIGHT`, `RATES_TYPE_KISS`,
// `RATES_TYPE_ACTUAL`, `RATES_TYPE_QUICK`; jedes Tupel ist
// (`rc_rate_limit`, `srate_limit`, `expo_limit`).
const RATES_SETTING_LIMITS: [(u8, u8, u8); 5] = [
    (255, 100, 100),
    (200, 255, 100),
    (255, 99, 100),
    (200, 200, 100),
    (255, 200, 100),
];

/// C: `adjustFilterLimit` (src/main/config/config.c:198): Werte ueber
/// `LPF_MAX_HZ` werden auf `resetValue` zurueckgesetzt.
fn adjust_filter_limit(value: &mut u16, reset_value: u16) {
    if *value > LPF_MAX_HZ {
        *value = reset_value;
    }
}

/// C: src/main/config/config.c:224 (`validateAndFixConfig`, Mischer-Teil).
///
/// Der `servoMixers`-Teil von C (`if (mixers[mixerMode].useServo &&
/// servoMixers[mixerMode].servoRuleCount == 0)`) ist hier ausgelassen,
/// weil die Servo-Regeln noch nicht portiert sind. Die Motor- und
/// Index-Pruefung unten ist unveraendert.
pub fn validate_mixer(cfg: &mut Config) {
    let mixer_mode = cfg.get_mut::<MixerConfig>().mixerMode;
    // C: `mixers` hat 28 Eintraege; ein Index ueber 27 ist in C ein
    // undefinierter Zugriff und hier auf `MIXER_QUADX` festgelegt.
    if mixer_mode > 27 {
        cfg.get_mut::<MixerConfig>().mixerMode = MIXER_QUADX;
        return;
    }
    if mixer_mode == MIXER_CUSTOM
        || mixer_mode == MIXER_CUSTOM_AIRPLANE
        || mixer_mode == MIXER_CUSTOM_TRI
    {
        return;
    }
    // C: `mixers[mixerMode].motor != NULL && mixers[mixerMode].motorCount > 0`
    // heisst in Rust: `motor_count > 0` und leere `motors` (NULL).
    if let Some(mixer) = MIXERS.get(usize::from(mixer_mode)) {
        if mixer.motor_count > 0 && mixer.motors.is_empty() {
            cfg.get_mut::<MixerConfig>().mixerMode = MIXER_CUSTOM;
        }
    }
}

/// C: src/main/config/config.c:280 (`validateAndFixConfig`, PID-Profile).
pub fn validate_pid_profiles(cfg: &mut Config) {
    // C: `batteryConfig()->voltageMeterSource` wird je Profil gelesen;
    // die Gruppe wird hier einmal gelesen, sie wird im Port nicht geaendert.
    let voltage_meter_source = cfg.get_mut::<BatteryConfig>().voltageMeterSource;
    let count = cfg.count::<PidProfiles>();
    for i in 0..count {
        let profile = cfg.get_at_mut::<PidProfiles>(i);
        // Fix filter settings to handle cases where an older configurator was used
        // that allowed higher cutoff limits from previous firmware versions.
        adjust_filter_limit(&mut profile.dterm_lpf1_static_hz, LPF_MAX_HZ);
        adjust_filter_limit(&mut profile.dterm_lpf2_static_hz, LPF_MAX_HZ);
        adjust_filter_limit(&mut profile.dterm_notch_hz, LPF_MAX_HZ);
        adjust_filter_limit(&mut profile.dterm_notch_cutoff, 0);

        // Prevent invalid notch cutoff
        if profile.dterm_notch_cutoff >= profile.dterm_notch_hz {
            profile.dterm_notch_hz = 0;
        }

        // Prevent invalid dynamic lowpass
        if profile.dterm_lpf1_dyn_min_hz > profile.dterm_lpf1_dyn_max_hz {
            profile.dterm_lpf1_dyn_min_hz = 0;
        }

        if profile.motor_output_limit > MOTOR_OUTPUT_LIMIT_PERCENT_MAX
            || profile.motor_output_limit < MOTOR_OUTPUT_LIMIT_PERCENT_MIN
        {
            profile.motor_output_limit = MOTOR_OUTPUT_LIMIT_PERCENT_MAX;
        }

        if profile.auto_profile_cell_count > MAX_AUTO_DETECT_CELL_COUNT
            || profile.auto_profile_cell_count < AUTO_PROFILE_CELL_COUNT_CHANGE
        {
            profile.auto_profile_cell_count = AUTO_PROFILE_CELL_COUNT_STAY;
        }

        // If the d_max value for any axis is <= the D gain then reset d_max to 0
        // for consistent Configurator behavior.
        let d_gains = [profile.pid_0_D, profile.pid_1_D, profile.pid_2_D];
        for axis in 0..3 {
            let Some(d_max) = profile.d_max.get_mut(axis) else {
                continue;
            };
            let Some(d_gain) = d_gains.get(axis) else {
                continue;
            };
            if *d_max < *d_gain {
                *d_max = 0;
            }
        }

        if voltage_meter_source != VOLTAGE_METER_ADC {
            profile.vbat_sag_compensation = 0;
        }
    }
}

/// C: src/main/config/config.c:205 (`validateAndFixRatesSettings`).
pub fn validate_rates(cfg: &mut Config) {
    let count = cfg.count::<ControlRateProfiles>();
    for i in 0..count {
        let profile = cfg.get_at_mut::<ControlRateProfiles>(i);
        // C laesst `rates_type` unveraendert; der Wert ist bei
        // beschadigten Daten groesser als 4 und wird hier auf
        // `RATES_TYPE_ACTUAL` gesetzt, damit die Limits lesbar sind.
        let rates_type = if profile.rates_type > 4 {
            profile.rates_type = RATES_TYPE_ACTUAL;
            RATES_TYPE_ACTUAL
        } else {
            profile.rates_type
        };
        let Some((rc_rate_limit, srate_limit, expo_limit)) =
            RATES_SETTING_LIMITS.get(usize::from(rates_type))
        else {
            continue;
        };
        for axis in 0..3 {
            // C-FIX(F-017): C clampiert `rcRates` nach unten auf 0, Rust auf 1.
            if let Some(rc_rate) = profile.rcRates.get_mut(axis) {
                *rc_rate = (*rc_rate).clamp(1, *rc_rate_limit);
            }
            if let Some(rate) = profile.rates.get_mut(axis) {
                *rate = (*rate).clamp(0, *srate_limit);
            }
            if let Some(rc_expo) = profile.rcExpo.get_mut(axis) {
                *rc_expo = (*rc_expo).clamp(0, *expo_limit);
            }
        }
    }
}

/// C: src/main/config/config.c:586 (`validateAndFixConfig`, Akku-Profile).
pub fn validate_battery_profiles(cfg: &mut Config) {
    let count = cfg.count::<BatteryProfiles>();
    for i in 0..count {
        let profile = cfg.get_at_mut::<BatteryProfiles>(i);
        // C liest die Profile vor der Pruefung (`const batteryProfile_t *profile`);
        // die Werte werden daher vor der Zuweisung festgehalten.
        let vbatmaxcellvoltage = profile.vbatmaxcellvoltage;
        let vbatmincellvoltage = profile.vbatmincellvoltage;
        let vbatwarningcellvoltage = profile.vbatwarningcellvoltage;
        let vbatfullcellvoltage = profile.vbatfullcellvoltage;
        let force_battery_cell_count = profile.forceBatteryCellCount;
        let consumption_warning_percentage = profile.consumptionWarningPercentage;
        if vbatmincellvoltage >= vbatmaxcellvoltage
            || vbatwarningcellvoltage < vbatmincellvoltage
            || vbatwarningcellvoltage > vbatmaxcellvoltage
            || vbatfullcellvoltage < vbatwarningcellvoltage
            || vbatfullcellvoltage > vbatmaxcellvoltage
        {
            profile.vbatmincellvoltage = VBAT_CELL_VOLTAGE_DEFAULT_MIN;
            profile.vbatmaxcellvoltage = VBAT_CELL_VOLTAGE_DEFAULT_MAX;
            profile.vbatwarningcellvoltage = VBAT_CELL_VOLTAGE_DEFAULT_WARNING;
            profile.vbatfullcellvoltage = VBAT_CELL_VOLTAGE_DEFAULT_FULL;
        }
        if force_battery_cell_count > BATTERY_FORCE_CELL_COUNT_MAX {
            profile.forceBatteryCellCount = 0;
        }
        if consumption_warning_percentage > BATTERY_CONSUMPTION_WARNING_PERCENT_MAX {
            profile.consumptionWarningPercentage = BATTERY_CONSUMPTION_WARNING_PERCENT_RESET;
        }
    }
}
