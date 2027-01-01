// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc_adjustments.c

//! Verstellung im Flug: Reglerwerte und Profile über Schalter und Drehregler
//! der Fernsteuerung ändern (C: `processRcAdjustments`).

use bf_config::gen_pg::{AdjustmentRanges, ControlRateProfiles, PidProfiles};
use bf_config::simplified::apply_pids;
use bf_flight::shared::{mode_step_to_norm, rc_us_to_norm, Shared};

// C: `adjustmentFunction_e` (rc_adjustments.h:30), fortlaufend ab 0.
pub const ADJUSTMENT_NONE: u8 = 0;
pub const ADJUSTMENT_RC_RATE: u8 = 1;
pub const ADJUSTMENT_RC_EXPO: u8 = 2;
pub const ADJUSTMENT_THROTTLE_EXPO: u8 = 3;
pub const ADJUSTMENT_PITCH_ROLL_RATE: u8 = 4;
pub const ADJUSTMENT_YAW_RATE: u8 = 5;
pub const ADJUSTMENT_PITCH_ROLL_P: u8 = 6;
pub const ADJUSTMENT_PITCH_ROLL_I: u8 = 7;
pub const ADJUSTMENT_PITCH_ROLL_D: u8 = 8;
pub const ADJUSTMENT_YAW_P: u8 = 9;
pub const ADJUSTMENT_YAW_I: u8 = 10;
pub const ADJUSTMENT_YAW_D: u8 = 11;
pub const ADJUSTMENT_RATE_PROFILE: u8 = 12;
pub const ADJUSTMENT_PITCH_RATE: u8 = 13;
pub const ADJUSTMENT_ROLL_RATE: u8 = 14;
pub const ADJUSTMENT_PITCH_P: u8 = 15;
pub const ADJUSTMENT_PITCH_I: u8 = 16;
pub const ADJUSTMENT_PITCH_D: u8 = 17;
pub const ADJUSTMENT_ROLL_P: u8 = 18;
pub const ADJUSTMENT_ROLL_I: u8 = 19;
pub const ADJUSTMENT_ROLL_D: u8 = 20;
pub const ADJUSTMENT_RC_RATE_YAW: u8 = 21;
pub const ADJUSTMENT_PITCH_ROLL_F: u8 = 22;
pub const ADJUSTMENT_FEEDFORWARD_TRANSITION: u8 = 23;
pub const ADJUSTMENT_HORIZON_STRENGTH: u8 = 24;
pub const ADJUSTMENT_PID_AUDIO: u8 = 25;
pub const ADJUSTMENT_PITCH_F: u8 = 26;
pub const ADJUSTMENT_ROLL_F: u8 = 27;
pub const ADJUSTMENT_YAW_F: u8 = 28;
pub const ADJUSTMENT_OSD_PROFILE: u8 = 29;
pub const ADJUSTMENT_LED_PROFILE: u8 = 30;
pub const ADJUSTMENT_LED_DIMMER: u8 = 31;
pub const ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER: u8 = 32;
pub const ADJUSTMENT_BATTERY_PROFILE: u8 = 33;

/// C: `MAX_ADJUSTMENT_RANGE_COUNT` (rc_adjustments.h:62).
const MAX_ADJUSTMENT_RANGE_COUNT: usize = 30;
/// C: `NON_AUX_CHANNEL_COUNT` (rx/rx.h:83).
const NON_AUX_CHANNEL_COUNT: usize = 4;
/// C: `MIN_MODE_RANGE_STEP` / `MAX_MODE_RANGE_STEP` (rc_modes.h:110-111).
const MIN_MODE_RANGE_STEP: u8 = 0;
const MAX_MODE_RANGE_STEP: u8 = 48;
/// C: `RESET_FREQUENCY_2HZ` (rc_adjustments.c:740): 500 ms zwischen zwei Schritten.
const RESET_FREQUENCY_2HZ: u32 = 1000 / 2;
/// C: `ADJUSTMENT_STEP_DEFLECTION` (rc_adjustments.c:741).
const ADJUSTMENT_STEP_DEFLECTION: f32 = 0.4;
/// C: `VALUE_DISPLAY_LATENCY_MS` (rc_adjustments.c:714).
const VALUE_DISPLAY_LATENCY_MS: u32 = 2000;
/// C: `CONTROL_RATE_CONFIG_RC_RATES_MAX` (rc_controls.h:94).
const CONTROL_RATE_CONFIG_RC_RATES_MAX: i32 = 255;
/// C: `CONTROL_RATE_CONFIG_RC_EXPO_MAX` (rc_controls.h:76).
const CONTROL_RATE_CONFIG_RC_EXPO_MAX: i32 = 100;
/// C: `CONTROL_RATE_CONFIG_RATE_MAX` (rc_controls.h:100).
const CONTROL_RATE_CONFIG_RATE_MAX: i32 = 255;
/// C: `BATTERY_PROFILE_COUNT` (target/common_pre.h:381).
const BATTERY_PROFILE_COUNT: u8 = 3;
/// C: `FD_ROLL` / `FD_PITCH` / `FD_YAW` (common/axis.h:35-37).
const FD_ROLL: usize = 0;
const FD_PITCH: usize = 1;
const FD_YAW: usize = 2;
/// C: `PID_LEVEL` (flight/pid.h:145).
const PID_LEVEL: usize = 3;

/// Rückwirkungen auf den Rest der Firmware
pub trait AdjustHost {
    /// C: `beeperConfirmationBeeps`
    fn beep(&mut self, count: u8);
    /// C: `blackboxLogInflightAdjustmentEvent`
    fn log(&mut self, function: u8, value: i32);
    /// C: `pidInitConfig`
    fn pid_changed(&mut self);
    /// C: `initRcProcessing`
    fn rates_changed(&mut self);
    /// C: `setConfigDirty`
    fn config_dirty(&mut self);
    fn rate_profile(&self) -> u8;
    fn select_rate_profile(&mut self, index: u8);
    fn battery_profile(&self) -> u8;
    fn select_battery_profile(&mut self, index: u8);
    /// PID_AUDIO, OSD_PROFILE, LED_PROFILE, LED_DIMMER: `position` wie in C,
    /// Vergleich mit dem alten Wert macht der Host
    fn select_other(&mut self, function: u8, position: u8);
}

/// C: `adjustmentMode_e` (rc_adjustments.h:59).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Step,
    Select,
}

/// C: `adjustmentConfig_t` (rc_adjustments.h:66): Funktion, Art und Schrittweite
/// (`Step`) bzw. Zahl der Rastpositionen (`Select`).
#[derive(Clone, Copy)]
struct Config {
    function: u8,
    mode: Mode,
    data: u8,
}

/// C: `defaultAdjustmentConfigs` (rc_adjustments.c:112), Index = Funktionsnummer - 1.
const CONFIGS: [Config; 33] = [
    Config {
        function: ADJUSTMENT_RC_RATE,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_RC_EXPO,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_THROTTLE_EXPO,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_ROLL_RATE,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_YAW_RATE,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_ROLL_P,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_ROLL_I,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_ROLL_D,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_YAW_P,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_YAW_I,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_YAW_D,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_RATE_PROFILE,
        mode: Mode::Select,
        data: 3,
    },
    Config {
        function: ADJUSTMENT_PITCH_RATE,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_ROLL_RATE,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_P,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_I,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_D,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_ROLL_P,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_ROLL_I,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_ROLL_D,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_RC_RATE_YAW,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_PITCH_ROLL_F,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_FEEDFORWARD_TRANSITION,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_HORIZON_STRENGTH,
        mode: Mode::Select,
        data: 255,
    },
    // C: ARRAYLEN(pidAudioPositionToModeMap) (rc_adjustments.c:76)
    Config {
        function: ADJUSTMENT_PID_AUDIO,
        mode: Mode::Select,
        data: 7,
    },
    Config {
        function: ADJUSTMENT_PITCH_F,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_ROLL_F,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_YAW_F,
        mode: Mode::Step,
        data: 1,
    },
    Config {
        function: ADJUSTMENT_OSD_PROFILE,
        mode: Mode::Select,
        data: 3,
    },
    Config {
        function: ADJUSTMENT_LED_PROFILE,
        mode: Mode::Select,
        data: 3,
    },
    Config {
        function: ADJUSTMENT_LED_DIMMER,
        mode: Mode::Select,
        data: 100,
    },
    Config {
        function: ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER,
        mode: Mode::Select,
        data: 100,
    },
    Config {
        function: ADJUSTMENT_BATTERY_PROFILE,
        mode: Mode::Select,
        data: BATTERY_PROFILE_COUNT,
    },
];

/// C: `adjustmentLabels` (rc_adjustments.c:249), Index = Funktionsnummer - 1.
const LABELS: [&str; 33] = [
    "RC RATE",
    "RC EXPO",
    "THROTTLE EXPO",
    "ROLL RATE",
    "YAW RATE",
    "PITCH/ROLL P",
    "PITCH/ROLL I",
    "PITCH/ROLL D",
    "YAW P",
    "YAW I",
    "YAW D",
    "RATE PROFILE",
    "PITCH RATE",
    "ROLL RATE",
    "PITCH P",
    "PITCH I",
    "PITCH D",
    "ROLL P",
    "ROLL I",
    "ROLL D",
    "RC RATE YAW",
    "PITCH/ROLL F",
    "FF TRANSITION",
    "HORIZON STRENGTH",
    "PID AUDIO",
    "PITCH F",
    "ROLL F",
    "YAW F",
    "OSD PROFILE",
    "LED PROFILE",
    "LED DIMMER",
    "SLIDER MASTER MULTIPLIER",
    "BATTERY PROFILE",
];

/// C: `defaultAdjustmentConfigs[range->adjustmentConfig - 1]`.
/// C-FIX(F-061): Zeilen mit Funktion 0 oder über 33 überspringen, C liest dort vor der Tabelle.
fn config_for(range: &AdjustmentRanges) -> Option<&'static Config> {
    let index = range.adjustmentConfig.checked_sub(1)?;
    CONFIGS.get(usize::from(index))
}

/// C: `memcmp(adjustmentRange, &defaultAdjustmentRange, sizeof)` gegen eine genullte Zeile
/// (rc_adjustments.c:693).
fn is_zeroed(range: &AdjustmentRanges) -> bool {
    range.auxChannelIndex == 0
        && range.range_startStep == 0
        && range.range_endStep == 0
        && range.adjustmentConfig == 0
        && range.auxSwitchChannelIndex == 0
        && range._pad5 == [0]
        && range.adjustmentCenter == 0
        && range.adjustmentScale == 0
}

/// C: `rcGetChannel(channel)` = `rcData[channel]` (rx/rx.h:127); fehlende Kanäle gelten als 0.
fn channel_value(sh: &Shared, channel: usize) -> f32 {
    sh.rc_data.get(channel).copied().unwrap_or(0.0)
}

/// C: `isRangeActive` (rc_modes.c:101): Bereich nutzbar (`startStep < endStep`,
/// `IS_RANGE_USABLE` rc_modes.h:148), Grenze 0 oder 48 gilt als offen.
fn range_active(sh: &Shared, range: &AdjustmentRanges) -> bool {
    if range.range_startStep >= range.range_endStep {
        return false;
    }
    let value = channel_value(
        sh,
        NON_AUX_CHANNEL_COUNT + usize::from(range.auxChannelIndex),
    );
    (range.range_startStep == MIN_MODE_RANGE_STEP
        || value >= mode_step_to_norm(range.range_startStep))
        && (range.range_endStep == MAX_MODE_RANGE_STEP
            || value < mode_step_to_norm(range.range_endStep))
}

/// C: `constrainf` (common/maths.h:185), mit dem NaN-Verhalten des Originals.
fn constrainf(value: f32, low: f32, high: f32) -> f32 {
    if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    }
}

/// C: `currentPidProfile->pid[axis].P`; die Achse stammt aus der internen Tabelle (0..=4).
fn pid_p(pid: &PidProfiles, axis: usize) -> u8 {
    match axis {
        0 => pid.pid_0_P,
        1 => pid.pid_1_P,
        2 => pid.pid_2_P,
        3 => pid.pid_3_P,
        _ => pid.pid_4_P,
    }
}
/// C: `currentPidProfile->pid[axis].I`, siehe `pid_p`.
fn pid_i(pid: &PidProfiles, axis: usize) -> u8 {
    match axis {
        0 => pid.pid_0_I,
        1 => pid.pid_1_I,
        2 => pid.pid_2_I,
        3 => pid.pid_3_I,
        _ => pid.pid_4_I,
    }
}
/// C: `currentPidProfile->pid[axis].D`, siehe `pid_p`.
fn pid_d(pid: &PidProfiles, axis: usize) -> u8 {
    match axis {
        0 => pid.pid_0_D,
        1 => pid.pid_1_D,
        2 => pid.pid_2_D,
        3 => pid.pid_3_D,
        _ => pid.pid_4_D,
    }
}
/// C: `currentPidProfile->pid[axis].F`, siehe `pid_p`.
fn pid_f(pid: &PidProfiles, axis: usize) -> u16 {
    match axis {
        0 => pid.pid_0_F,
        1 => pid.pid_1_F,
        2 => pid.pid_2_F,
        3 => pid.pid_3_F,
        _ => pid.pid_4_F,
    }
}
/// C: `currentPidProfile->pid[axis].P = value`, siehe `pid_p`.
fn set_pid_p(pid: &mut PidProfiles, axis: usize, value: i32) {
    let value = value as u8;
    match axis {
        0 => pid.pid_0_P = value,
        1 => pid.pid_1_P = value,
        2 => pid.pid_2_P = value,
        3 => pid.pid_3_P = value,
        _ => pid.pid_4_P = value,
    }
}
/// C: `currentPidProfile->pid[axis].I = value`, siehe `pid_p`.
fn set_pid_i(pid: &mut PidProfiles, axis: usize, value: i32) {
    let value = value as u8;
    match axis {
        0 => pid.pid_0_I = value,
        1 => pid.pid_1_I = value,
        2 => pid.pid_2_I = value,
        3 => pid.pid_3_I = value,
        _ => pid.pid_4_I = value,
    }
}
/// C: `currentPidProfile->pid[axis].D = value`, siehe `pid_p`.
fn set_pid_d(pid: &mut PidProfiles, axis: usize, value: i32) {
    let value = value as u8;
    match axis {
        0 => pid.pid_0_D = value,
        1 => pid.pid_1_D = value,
        2 => pid.pid_2_D = value,
        3 => pid.pid_3_D = value,
        _ => pid.pid_4_D = value,
    }
}
/// C: `currentPidProfile->pid[axis].F = value`, siehe `pid_p`.
fn set_pid_f(pid: &mut PidProfiles, axis: usize, value: i32) {
    let value = value as u16;
    match axis {
        0 => pid.pid_0_F = value,
        1 => pid.pid_1_F = value,
        2 => pid.pid_2_F = value,
        3 => pid.pid_3_F = value,
        _ => pid.pid_4_F = value,
    }
}

/// Feld, das eine Wertverstellung ändert (C: die Fälle in `applyStepAdjustment`
/// und `applyAbsoluteAdjustment`). Die Achse stammt aus der internen Tabelle.
#[derive(Clone, Copy)]
enum Field {
    None,
    /// C: `controlRateConfig->rcRates[axis]`
    RcRate(usize),
    /// C: `controlRateConfig->rcExpo[axis]`
    RcExpo(usize),
    /// C: `controlRateConfig->rates[axis]`
    Rate(usize),
    /// C: `controlRateConfig->thrExpo8`
    ThrExpo,
    /// C: `currentPidProfile->pid[axis].P`
    PidP(usize),
    /// C: `currentPidProfile->pid[axis].I`
    PidI(usize),
    /// C: `currentPidProfile->pid[axis].D`
    PidD(usize),
    /// C: `currentPidProfile->pid[axis].F`
    PidF(usize),
    /// C: `currentPidProfile->feedforward_transition`
    FeedforwardTransition,
}

impl Field {
    /// Alter Wert des Feldes als `int`, wie in C vor der Addition.
    fn get(self, rates: &ControlRateProfiles, pid: &PidProfiles) -> i32 {
        match self {
            Field::None => 0,
            Field::RcRate(axis) => i32::from(rates.rcRates[axis]),
            Field::RcExpo(axis) => i32::from(rates.rcExpo[axis]),
            Field::Rate(axis) => i32::from(rates.rates[axis]),
            Field::ThrExpo => i32::from(rates.thrExpo8),
            Field::PidP(axis) => i32::from(pid_p(pid, axis)),
            Field::PidI(axis) => i32::from(pid_i(pid, axis)),
            Field::PidD(axis) => i32::from(pid_d(pid, axis)),
            Field::PidF(axis) => i32::from(pid_f(pid, axis)),
            Field::FeedforwardTransition => i32::from(pid.feedforward_transition),
        }
    }

    /// C: Zuweisung des begrenzten `int` an das Feld (uint8_t/uint16_t).
    fn set(self, rates: &mut ControlRateProfiles, pid: &mut PidProfiles, value: i32) {
        match self {
            Field::None => {}
            Field::RcRate(axis) => rates.rcRates[axis] = value as u8,
            Field::RcExpo(axis) => rates.rcExpo[axis] = value as u8,
            Field::Rate(axis) => rates.rates[axis] = value as u8,
            Field::ThrExpo => rates.thrExpo8 = value as u8,
            Field::PidP(axis) => set_pid_p(pid, axis, value),
            Field::PidI(axis) => set_pid_i(pid, axis, value),
            Field::PidD(axis) => set_pid_d(pid, axis, value),
            Field::PidF(axis) => set_pid_f(pid, axis, value),
            Field::FeedforwardTransition => pid.feedforward_transition = value as u8,
        }
    }
}

/// C: die Meldung (`blackboxLogInflightAdjustmentEvent`) je Fall.
#[derive(Clone, Copy)]
enum Log {
    /// Eine Meldung je Feld, Nummer wie in C.
    Each([u8; 2]),
    /// Eine Meldung nach allen Feldern mit dem letzten Wert (RC RATE, RC EXPO).
    Last(u8),
}

/// C: ein Fall der beiden `switch` in `applyStepAdjustment` (rc_adjustments.c:289) und
/// `applyAbsoluteAdjustment` (:436), zusammengeführt: Felder mit Grenzen und Meldung.
#[derive(Clone, Copy)]
struct ValueSpec {
    /// Felder mit Unter- und Obergrenze; unbenutzte Einträge sind `Field::None`.
    fields: [(Field, i32, i32); 2],
    log: Log,
    /// C: `initRcProcessing()` im Fall (nur `ADJUSTMENT_THROTTLE_EXPO`).
    rates_changed: bool,
}

impl ValueSpec {
    const fn one(field: Field, low: i32, high: i32, log: u8) -> Self {
        Self {
            fields: [(field, low, high), (Field::None, 0, 0)],
            log: Log::Each([log, 0]),
            rates_changed: false,
        }
    }

    const fn two(fields: [(Field, i32, i32); 2], logs: [u8; 2]) -> Self {
        Self {
            fields,
            log: Log::Each(logs),
            rates_changed: false,
        }
    }

    const fn two_last(fields: [(Field, i32, i32); 2], log: u8) -> Self {
        Self {
            fields,
            log: Log::Last(log),
            rates_changed: false,
        }
    }
}

/// C: die Fälle der beiden `switch` je Funktionsnummer: Feld, Grenzen und Meldung.
/// Nummern ohne Wertfeld (Select-Funktionen) liefern `None`, wie der `default`-Fall in C.
fn value_spec(function: u8) -> Option<ValueSpec> {
    Some(match function {
        ADJUSTMENT_RC_RATE => ValueSpec::two_last(
            [
                (Field::RcRate(FD_ROLL), 1, CONTROL_RATE_CONFIG_RC_RATES_MAX),
                (Field::RcRate(FD_PITCH), 1, CONTROL_RATE_CONFIG_RC_RATES_MAX),
            ],
            ADJUSTMENT_RC_RATE,
        ),
        ADJUSTMENT_RC_EXPO => ValueSpec::two_last(
            [
                (Field::RcExpo(FD_ROLL), 0, CONTROL_RATE_CONFIG_RC_EXPO_MAX),
                (Field::RcExpo(FD_PITCH), 0, CONTROL_RATE_CONFIG_RC_EXPO_MAX),
            ],
            ADJUSTMENT_RC_EXPO,
        ),
        ADJUSTMENT_THROTTLE_EXPO => ValueSpec {
            rates_changed: true,
            ..ValueSpec::one(Field::ThrExpo, 0, 100, ADJUSTMENT_THROTTLE_EXPO)
        },
        ADJUSTMENT_PITCH_ROLL_RATE => ValueSpec::two(
            [
                (Field::Rate(FD_PITCH), 0, CONTROL_RATE_CONFIG_RATE_MAX),
                (Field::Rate(FD_ROLL), 0, CONTROL_RATE_CONFIG_RATE_MAX),
            ],
            [ADJUSTMENT_PITCH_RATE, ADJUSTMENT_ROLL_RATE],
        ),
        ADJUSTMENT_YAW_RATE => ValueSpec::one(
            Field::Rate(FD_YAW),
            0,
            CONTROL_RATE_CONFIG_RATE_MAX,
            ADJUSTMENT_YAW_RATE,
        ),
        ADJUSTMENT_PITCH_ROLL_P => ValueSpec::two(
            [
                (Field::PidP(FD_PITCH), 0, 200),
                (Field::PidP(FD_ROLL), 0, 200),
            ],
            [ADJUSTMENT_PITCH_P, ADJUSTMENT_ROLL_P],
        ),
        ADJUSTMENT_PITCH_ROLL_I => ValueSpec::two(
            [
                (Field::PidI(FD_PITCH), 0, 200),
                (Field::PidI(FD_ROLL), 0, 200),
            ],
            [ADJUSTMENT_PITCH_I, ADJUSTMENT_ROLL_I],
        ),
        ADJUSTMENT_PITCH_ROLL_D => ValueSpec::two(
            [
                (Field::PidD(FD_PITCH), 0, 200),
                (Field::PidD(FD_ROLL), 0, 200),
            ],
            [ADJUSTMENT_PITCH_D, ADJUSTMENT_ROLL_D],
        ),
        ADJUSTMENT_YAW_P => ValueSpec::one(Field::PidP(FD_YAW), 0, 200, ADJUSTMENT_YAW_P),
        ADJUSTMENT_YAW_I => ValueSpec::one(Field::PidI(FD_YAW), 0, 200, ADJUSTMENT_YAW_I),
        ADJUSTMENT_YAW_D => ValueSpec::one(Field::PidD(FD_YAW), 0, 200, ADJUSTMENT_YAW_D),
        ADJUSTMENT_PITCH_RATE => ValueSpec::one(
            Field::Rate(FD_PITCH),
            0,
            CONTROL_RATE_CONFIG_RATE_MAX,
            ADJUSTMENT_PITCH_RATE,
        ),
        ADJUSTMENT_ROLL_RATE => ValueSpec::one(
            Field::Rate(FD_ROLL),
            0,
            CONTROL_RATE_CONFIG_RATE_MAX,
            ADJUSTMENT_ROLL_RATE,
        ),
        ADJUSTMENT_PITCH_P => ValueSpec::one(Field::PidP(FD_PITCH), 0, 200, ADJUSTMENT_PITCH_P),
        ADJUSTMENT_PITCH_I => ValueSpec::one(Field::PidI(FD_PITCH), 0, 200, ADJUSTMENT_PITCH_I),
        ADJUSTMENT_PITCH_D => ValueSpec::one(Field::PidD(FD_PITCH), 0, 200, ADJUSTMENT_PITCH_D),
        ADJUSTMENT_ROLL_P => ValueSpec::one(Field::PidP(FD_ROLL), 0, 200, ADJUSTMENT_ROLL_P),
        ADJUSTMENT_ROLL_I => ValueSpec::one(Field::PidI(FD_ROLL), 0, 200, ADJUSTMENT_ROLL_I),
        ADJUSTMENT_ROLL_D => ValueSpec::one(Field::PidD(FD_ROLL), 0, 200, ADJUSTMENT_ROLL_D),
        ADJUSTMENT_RC_RATE_YAW => ValueSpec::one(
            Field::RcRate(FD_YAW),
            1,
            CONTROL_RATE_CONFIG_RC_RATES_MAX,
            ADJUSTMENT_RC_RATE_YAW,
        ),
        ADJUSTMENT_PITCH_ROLL_F => ValueSpec::two(
            [
                (Field::PidF(FD_PITCH), 0, 2000),
                (Field::PidF(FD_ROLL), 0, 2000),
            ],
            [ADJUSTMENT_PITCH_F, ADJUSTMENT_ROLL_F],
        ),
        ADJUSTMENT_FEEDFORWARD_TRANSITION => ValueSpec::one(
            Field::FeedforwardTransition,
            1,
            100,
            ADJUSTMENT_FEEDFORWARD_TRANSITION,
        ),
        ADJUSTMENT_PITCH_F => ValueSpec::one(Field::PidF(FD_PITCH), 0, 2000, ADJUSTMENT_PITCH_F),
        ADJUSTMENT_ROLL_F => ValueSpec::one(Field::PidF(FD_ROLL), 0, 2000, ADJUSTMENT_ROLL_F),
        ADJUSTMENT_YAW_F => ValueSpec::one(Field::PidF(FD_YAW), 0, 2000, ADJUSTMENT_YAW_F),
        _ => return None,
    })
}

/// Neuer Wert als Differenz zum alten (Schritt) oder absolut (Mittelwert).
#[derive(Clone, Copy)]
enum Change {
    Delta(i32),
    Absolute(i32),
}

/// C: `applyStepAdjustment` (rc_adjustments.c:289) und `applyAbsoluteAdjustment` (:436)
/// in einer Funktion: je Nummer Feld, Grenzen und Meldung; der neue Wert kommt als
/// Differenz oder absolut. Rückgabe wie in C: der letzte gesetzte Wert, -1 bei
/// unbekannter Nummer.
fn apply_value<H: AdjustHost>(
    function: u8,
    change: Change,
    rates: &mut ControlRateProfiles,
    pid: &mut PidProfiles,
    host: &mut H,
) -> i32 {
    // C: `beeperConfirmationBeeps(delta > 0 ? 2 : 1)` vor dem switch, nur bei Schrittverstellung.
    if let Change::Delta(delta) = change {
        host.beep(if delta > 0 { 2 } else { 1 });
    }
    let Some(spec) = value_spec(function) else {
        return -1;
    };
    let mut new_value = -1;
    let mut values = [0; 2];
    let mut count = 0;
    for (field, low, high) in spec.fields {
        if matches!(field, Field::None) {
            break;
        }
        let raw = match change {
            Change::Delta(delta) => field.get(rates, pid) + delta,
            Change::Absolute(value) => value,
        };
        let value = raw.clamp(low, high);
        field.set(rates, pid, value);
        values[count] = value;
        count += 1;
        new_value = value;
    }
    if spec.rates_changed {
        host.rates_changed();
    }
    match spec.log {
        Log::Each(functions) => {
            for (index, &function) in functions.iter().enumerate().take(count) {
                host.log(function, values[index]);
            }
        }
        Log::Last(function) => host.log(function, new_value),
    }
    new_value
}

/// C: die `static`-Variablen von `applySelectAdjustment` (rc_adjustments.c:72 und :614-615):
/// Merker, Mitte und erster Wert des Master-Multipliers, Startwerte 0 und 100.
#[derive(Clone, Copy)]
struct Simplified {
    pot_base_position_initialized: bool,
    center_position: i32,
    base_multiplier: i32,
}

/// C: `applySelectAdjustment` (rc_adjustments.c:581).
// Das `beeps = 1` im Fall SIMPLIFIED_MASTER_MULTIPLIER ist wie in C durch das frühe
// `return` tot (C-Fund); die Zuweisung bleibt zur Dokumentation des Originals stehen.
#[allow(unused_assignments)]
fn apply_select<H: AdjustHost>(
    simplified: &mut Simplified,
    function: u8,
    position: u8,
    scale: u16,
    pid: &mut PidProfiles,
    host: &mut H,
) -> i32 {
    let mut beeps = 0u8;
    match function {
        ADJUSTMENT_RATE_PROFILE => {
            if host.rate_profile() != position {
                host.select_rate_profile(position);
                host.log(ADJUSTMENT_RATE_PROFILE, i32::from(position));
                beeps = position.wrapping_add(1);
            }
        }
        ADJUSTMENT_BATTERY_PROFILE => {
            if host.battery_profile() != position {
                host.select_battery_profile(position);
                host.log(ADJUSTMENT_BATTERY_PROFILE, i32::from(position));
                beeps = position.wrapping_add(1);
            }
        }
        ADJUSTMENT_HORIZON_STRENGTH => {
            // C: `uint8_t newValue = constrain(position, 0, 200)`
            let new_value = i32::from(position).clamp(0, 200) as u8;
            let old = pid_d(pid, PID_LEVEL);
            if old != new_value {
                // C-FIX(F-062): Zahl der Töne aus dem Betrag, C rechnet mit dem
                // Vorzeichen und lässt `uint8_t beeps` überlaufen.
                beeps = ((i32::from(new_value) - i32::from(old)).abs() / 8 + 1) as u8;
                set_pid_d(pid, PID_LEVEL, i32::from(new_value));
                host.log(ADJUSTMENT_HORIZON_STRENGTH, i32::from(position));
            }
        }
        ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER => {
            // When first entering adjustment range, initialize
            if !simplified.pot_base_position_initialized {
                simplified.center_position = i32::from(position);
                simplified.base_multiplier = i32::from(pid.simplified_master_multiplier);
                simplified.pot_base_position_initialized = true;
            }
            // Use adjustmentScale (default to 125 = 1.25x if not set)
            let scale_factor = (if scale > 0 { i32::from(scale) } else { 125 }).clamp(0, 250);
            // Scale by dividing by 100
            let delta = (i32::from(position) - simplified.center_position) * scale_factor / 100;
            let new_value = (simplified.base_multiplier + delta).clamp(20, 200);
            // Apply PID update immediately if changed
            if new_value != i32::from(pid.simplified_master_multiplier) {
                pid.simplified_master_multiplier = new_value as u8;
                apply_pids(pid);
                host.pid_changed();
                host.log(ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER, new_value);
                beeps = 1;
            }
            // C: frühes `return` im Fall; das gesetzte `beeps = 1` erreicht den
            // Pieper nicht (C-Fund, Verhalten nachgebildet).
            return i32::from(pid.simplified_master_multiplier);
        }
        ADJUSTMENT_PID_AUDIO
        | ADJUSTMENT_OSD_PROFILE
        | ADJUSTMENT_LED_PROFILE
        | ADJUSTMENT_LED_DIMMER => {
            host.select_other(function, position);
        }
        _ => {}
    }
    if beeps != 0 {
        host.beep(beeps);
    }
    i32::from(position)
}

/// C: `setConfigDirtyIfNotPermanent` (rc_adjustments.c:804): nur wenn der Bereich
/// nicht dauerhaft aktiv ist (Grenzen 0 und 48).
fn set_dirty_if_not_permanent<H: AdjustHost>(range: &AdjustmentRanges, host: &mut H) {
    if !(range.range_startStep == MIN_MODE_RANGE_STEP && range.range_endStep == MAX_MODE_RANGE_STEP)
    {
        host.config_dirty();
    }
}

/// C: `adjustmentRangeNameIndex`, `adjustmentRangeValue` (rc_adjustments.c:285-287) und
/// der Zeitstempel aus `updateOsdAdjustmentData` (:716).
#[derive(Clone, Copy)]
struct Osd {
    name_index: u8,
    value: i32,
    last_change_ms: u32,
}

/// C: `updateOsdAdjustmentData` (rc_adjustments.c:716). `USE_OSD_PROFILES` ist im
/// Vergleichsbuild an, darum ist auch OSD_PROFILE von der Anzeige ausgenommen.
fn update_osd(osd: &mut Osd, now_ms: u32, new_value: i32, function: u8) {
    if new_value != -1 && function != ADJUSTMENT_RATE_PROFILE && function != ADJUSTMENT_OSD_PROFILE
    {
        osd.name_index = function;
        osd.value = new_value;
        osd.last_change_ms = now_ms;
    }
    // C: `cmp32(currentTimeMs, lastValueChangeMs + VALUE_DISPLAY_LATENCY_MS) >= 0`
    if now_ms.wrapping_sub(osd.last_change_ms.wrapping_add(VALUE_DISPLAY_LATENCY_MS)) as i32 >= 0 {
        osd.name_index = 0;
    }
}

/// C: `timedAdjustmentState_t` (rc_adjustments.h:78).
#[derive(Clone, Copy)]
struct TimedState {
    timeout_at: u32,
    range_index: u8,
    ready: bool,
}

/// C: `continuosAdjustmentState_t` (rc_adjustments.h:83).
#[derive(Clone, Copy)]
struct ContinuousState {
    range_index: u8,
    last_rc_data: f32,
}

/// Zustand der Verstellung im Flug; der Aufrufer besitzt ihn (C: Modul-`static`).
pub struct Adjustments {
    /// C: `stepwiseAdjustmentCount == ADJUSTMENT_RANGE_COUNT_INVALID` (rc_adjustments.c:70).
    ranges_dirty: bool,
    stepwise_count: usize,
    /// C: `stepwiseAdjustments` (rc_adjustments.c:71).
    stepwise: [TimedState; MAX_ADJUSTMENT_RANGE_COUNT],
    continuous_count: usize,
    /// C: `continuosAdjustments` (rc_adjustments.c:73-74).
    continuous: [ContinuousState; MAX_ADJUSTMENT_RANGE_COUNT],
    simplified: Simplified,
    osd: Osd,
}

impl Default for Adjustments {
    fn default() -> Self {
        Self::new()
    }
}

impl Adjustments {
    pub const fn new() -> Self {
        Self {
            ranges_dirty: true,
            stepwise_count: 0,
            stepwise: [TimedState {
                timeout_at: 0,
                range_index: 0,
                ready: false,
            }; MAX_ADJUSTMENT_RANGE_COUNT],
            continuous_count: 0,
            continuous: [ContinuousState {
                range_index: 0,
                last_rc_data: 0.0,
            }; MAX_ADJUSTMENT_RANGE_COUNT],
            simplified: Simplified {
                pot_base_position_initialized: false,
                center_position: 0,
                base_multiplier: 100,
            },
            osd: Osd {
                name_index: 0,
                value: -1,
                last_change_ms: 0,
            },
        }
    }

    /// C: `activeAdjustmentRangeReset` (rc_adjustments.c:908).
    pub fn ranges_changed(&mut self) {
        self.ranges_dirty = true;
    }

    /// Der nächste Aufruf baut die Listen neu auf und dauert darum länger.
    pub fn rebuild_due(&self) -> bool {
        self.ranges_dirty
    }

    /// C: `calcActiveAdjustmentRanges` (rc_adjustments.c:685): aus den Zeilen die
    /// schrittweisen und stufenlosen Verstellungen neu aufbauen.
    fn calc_active(&mut self, ranges: &[AdjustmentRanges; MAX_ADJUSTMENT_RANGE_COUNT]) {
        self.stepwise_count = 0;
        self.continuous_count = 0;
        for (index, range) in ranges.iter().enumerate() {
            if is_zeroed(range) {
                continue;
            }
            // C-FIX(F-061): Funktion 0 oder über 33 überspringen, C liest dort vor der Tabelle.
            let Some(config) = config_for(range) else {
                continue;
            };
            if range.adjustmentCenter == 0 && config.mode != Mode::Select {
                let state = &mut self.stepwise[self.stepwise_count];
                state.range_index = index as u8;
                state.timeout_at = 0;
                state.ready = true;
                self.stepwise_count += 1;
            } else {
                let state = &mut self.continuous[self.continuous_count];
                state.range_index = index as u8;
                state.last_rc_data = 0.0;
                self.continuous_count += 1;
            }
        }
    }

    /// C: `processRcAdjustments` (rc_adjustments.c:869).
    #[allow(clippy::too_many_arguments)]
    pub fn process<H: AdjustHost>(
        &mut self,
        now_ms: u32,
        sh: &Shared,
        midrc: u16,
        six_pos_rate_profile: bool,
        ranges: &[AdjustmentRanges; MAX_ADJUSTMENT_RANGE_COUNT],
        rates: &mut ControlRateProfiles,
        pid: &mut PidProfiles,
        host: &mut H,
    ) {
        // Recalculate the new active adjustments if required
        if self.ranges_dirty {
            self.calc_active(ranges);
            self.ranges_dirty = false;
        }
        let can_use_rx = sh.rx_receiving;
        let Self {
            stepwise,
            stepwise_count,
            continuous,
            continuous_count,
            simplified,
            osd,
            ..
        } = self;
        process_stepwise(
            now_ms,
            sh,
            midrc,
            can_use_rx,
            ranges,
            stepwise,
            *stepwise_count,
            osd,
            rates,
            pid,
            host,
        );
        if can_use_rx {
            process_continuous(
                now_ms,
                sh,
                six_pos_rate_profile,
                ranges,
                continuous,
                *continuous_count,
                simplified,
                osd,
                rates,
                pid,
                host,
            );
        }
        // Hide the element if there is no change
        update_osd(osd, now_ms, -1, ADJUSTMENT_NONE);
    }

    /// C: `getAdjustmentsRangeName` (rc_adjustments.c:893).
    pub fn osd_name(&self) -> Option<&'static str> {
        if self.osd.name_index > 0 {
            LABELS.get(usize::from(self.osd.name_index) - 1).copied()
        } else {
            None
        }
    }

    /// C: `getAdjustmentsRangeValue` (rc_adjustments.c:902), Anfang -1.
    pub fn osd_value(&self) -> i32 {
        self.osd.value
    }
}

/// C: `processStepwiseAdjustments` (rc_adjustments.c:742).
#[allow(clippy::too_many_arguments)]
fn process_stepwise<H: AdjustHost>(
    now_ms: u32,
    sh: &Shared,
    midrc: u16,
    can_use_rx: bool,
    ranges: &[AdjustmentRanges; MAX_ADJUSTMENT_RANGE_COUNT],
    stepwise: &mut [TimedState; MAX_ADJUSTMENT_RANGE_COUNT],
    count: usize,
    osd: &mut Osd,
    rates: &mut ControlRateProfiles,
    pid: &mut PidProfiles,
    host: &mut H,
) {
    for state in &mut stepwise[..count] {
        let Some(range) = ranges.get(usize::from(state.range_index)) else {
            continue;
        };
        let Some(config) = config_for(range) else {
            // C-FIX(F-061): Zeile überspringen.
            state.timeout_at = 0;
            continue;
        };
        let function = config.function;
        if !range_active(sh, range) || function == ADJUSTMENT_NONE {
            state.timeout_at = 0;
            continue;
        }
        // C: `cmp32(now, adjustmentState->timeoutAt) >= 0`
        if now_ms.wrapping_sub(state.timeout_at) as i32 >= 0 {
            state.timeout_at = now_ms.wrapping_add(RESET_FREQUENCY_2HZ);
            state.ready = true;
        }
        if !can_use_rx {
            continue;
        }
        if config.mode == Mode::Step {
            let channel = NON_AUX_CHANNEL_COUNT + usize::from(range.auxSwitchChannelIndex);
            let deflection = channel_value(sh, channel) - rc_us_to_norm(f32::from(midrc));
            let delta = if deflection > ADJUSTMENT_STEP_DEFLECTION {
                i32::from(config.data)
            } else if deflection < -ADJUSTMENT_STEP_DEFLECTION {
                -i32::from(config.data)
            } else {
                // returning the switch to the middle immediately resets the ready state
                state.ready = true;
                state.timeout_at = now_ms.wrapping_add(RESET_FREQUENCY_2HZ);
                continue;
            };
            if !state.ready {
                continue;
            }
            let new_value = apply_value(function, Change::Delta(delta), rates, pid, host);
            host.config_dirty();
            host.pid_changed();
            state.ready = false;
            update_osd(osd, now_ms, new_value, function);
        }
    }
}

/// C: `processContinuosAdjustments` (rc_adjustments.c:812).
#[allow(clippy::too_many_arguments)]
fn process_continuous<H: AdjustHost>(
    now_ms: u32,
    sh: &Shared,
    six_pos_rate_profile: bool,
    ranges: &[AdjustmentRanges; MAX_ADJUSTMENT_RANGE_COUNT],
    continuous: &mut [ContinuousState; MAX_ADJUSTMENT_RANGE_COUNT],
    count: usize,
    simplified: &mut Simplified,
    osd: &mut Osd,
    rates: &mut ControlRateProfiles,
    pid: &mut PidProfiles,
    host: &mut H,
) {
    for state in &mut continuous[..count] {
        let Some(range) = ranges.get(usize::from(state.range_index)) else {
            continue;
        };
        let channel = NON_AUX_CHANNEL_COUNT + usize::from(range.auxSwitchChannelIndex);
        let Some(config) = config_for(range) else {
            // C-FIX(F-061): Zeile überspringen.
            continue;
        };
        let function = config.function;
        if range_active(sh, range) && function != ADJUSTMENT_NONE {
            let rc = channel_value(sh, channel);
            if rc != state.last_rc_data {
                let mut new_value = -1;
                if config.mode == Mode::Select {
                    let mut switch_positions = i32::from(config.data);
                    if function == ADJUSTMENT_RATE_PROFILE && six_pos_rate_profile {
                        switch_positions = 6;
                    }
                    let low = mode_step_to_norm(MIN_MODE_RANGE_STEP);
                    let high = mode_step_to_norm(MAX_MODE_RANGE_STEP);
                    let fraction = (constrainf(rc, low, high) - low) / (high - low);
                    // C: `MIN((int)(fraction * switchPositions), switchPositions - 1)`
                    let position = ((fraction * switch_positions as f32) as i32)
                        .min(switch_positions - 1) as u8;
                    new_value = apply_select(
                        simplified,
                        function,
                        position,
                        range.adjustmentScale,
                        pid,
                        host,
                    );
                    set_dirty_if_not_permanent(range, host);
                } else if range.adjustmentCenter != 0 && config.mode == Mode::Step {
                    // If setting is defined for step adjustment and center value has been
                    // specified, apply values directly (scaled) from aux channel
                    let value = (rc * f32::from(range.adjustmentScale)
                        + f32::from(range.adjustmentCenter)) as i32;
                    new_value = apply_value(function, Change::Absolute(value), rates, pid, host);
                    set_dirty_if_not_permanent(range, host);
                    host.pid_changed();
                }
                update_osd(osd, now_ms, new_value, function);
                state.last_rc_data = rc;
            }
        } else {
            state.last_rc_data = 0.0;
            if function == ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER {
                simplified.pot_base_position_initialized = false;
            }
        }
    }
}
