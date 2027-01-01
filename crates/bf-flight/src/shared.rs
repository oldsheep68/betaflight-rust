// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/runtime_config.{c,h}, rx/rx.h, fc/rc_modes.h
//! Werte, die mehrere Flugmodule lesen: Flags, Knüppel, Sensorwerte, Reglerausgänge.
//! Im C-Original sind das globale Variablen. Jedes Feld nennt sein Gegenstück.

pub const ROLL: usize = 0;
pub const PITCH: usize = 1;
pub const YAW: usize = 2;
pub const THROTTLE: usize = 3;

/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT`, die ersten vier sind Knüppel.
pub const RC_CHANNELS: usize = 18;
pub const NON_AUX_CHANNEL_COUNT: usize = 4;
pub const MAX_MOTORS: usize = 8;

/// C: `armingFlag_e`
pub mod arming {
    pub const ARMED: u8 = 1 << 0;
    pub const WAS_EVER_ARMED: u8 = 1 << 1;
    pub const WAS_ARMED_WITH_PREARM: u8 = 1 << 2;
}

/// C: `armingDisableFlags_e`
pub mod disable {
    pub const NO_GYRO: u32 = 1 << 0;
    pub const FAILSAFE: u32 = 1 << 1;
    pub const RX_FAILSAFE: u32 = 1 << 2;
    pub const NOT_DISARMED: u32 = 1 << 3;
    pub const BOXFAILSAFE: u32 = 1 << 4;
    pub const RUNAWAY_TAKEOFF: u32 = 1 << 5;
    pub const CRASH_DETECTED: u32 = 1 << 6;
    pub const THROTTLE: u32 = 1 << 7;
    pub const ANGLE: u32 = 1 << 8;
    pub const BOOT_GRACE_TIME: u32 = 1 << 9;
    pub const NOPREARM: u32 = 1 << 10;
    pub const LOAD: u32 = 1 << 11;
    pub const CALIBRATING: u32 = 1 << 12;
    pub const CLI: u32 = 1 << 13;
    pub const CMS_MENU: u32 = 1 << 14;
    pub const BST: u32 = 1 << 15;
    pub const MSP: u32 = 1 << 16;
    pub const PARALYZE: u32 = 1 << 17;
    pub const GPS: u32 = 1 << 18;
    pub const RESC: u32 = 1 << 19;
    pub const DSHOT_TELEM: u32 = 1 << 20;
    pub const REBOOT_REQUIRED: u32 = 1 << 21;
    pub const DSHOT_BITBANG: u32 = 1 << 22;
    pub const ACC_CALIBRATION: u32 = 1 << 23;
    pub const MOTOR_PROTOCOL: u32 = 1 << 24;
    pub const CRASHFLIP: u32 = 1 << 25;
    pub const ALTHOLD: u32 = 1 << 26;
    pub const POSHOLD: u32 = 1 << 27;
    pub const AUTOPILOT: u32 = 1 << 28;
    pub const ARM_SWITCH: u32 = 1 << 29;
}

/// C: `flightModeFlags_e`
pub mod mode {
    pub const ANGLE: u16 = 1 << 0;
    pub const HORIZON: u16 = 1 << 1;
    pub const MAG: u16 = 1 << 2;
    pub const ALT_HOLD: u16 = 1 << 3;
    pub const POS_HOLD: u16 = 1 << 5;
    pub const HEADFREE: u16 = 1 << 6;
    pub const CHIRP: u16 = 1 << 7;
    pub const PASSTHRU: u16 = 1 << 8;
    pub const FAILSAFE: u16 = 1 << 10;
    pub const GPS_RESCUE: u16 = 1 << 11;
    pub const AUTOPILOT: u16 = 1 << 12;
    pub const LAUNCH: u16 = 1 << 13;
}

/// C: `features_e`
pub mod feature {
    pub const RX_PPM: u32 = 1 << 0;
    pub const RX_UDP: u32 = 1 << 1;
    pub const INFLIGHT_ACC_CAL: u32 = 1 << 2;
    pub const RX_SERIAL: u32 = 1 << 3;
    pub const MOTOR_STOP: u32 = 1 << 4;
    pub const SERVO_TILT: u32 = 1 << 5;
    pub const SOFTSERIAL: u32 = 1 << 6;
    pub const GPS: u32 = 1 << 7;
    pub const OPTICALFLOW: u32 = 1 << 8;
    pub const RANGEFINDER: u32 = 1 << 9;
    pub const TELEMETRY: u32 = 1 << 10;
    pub const F3D: u32 = 1 << 12;
    pub const RX_PARALLEL_PWM: u32 = 1 << 13;
    pub const RX_MSP: u32 = 1 << 14;
    pub const RSSI_ADC: u32 = 1 << 15;
    pub const LED_STRIP: u32 = 1 << 16;
    pub const DASHBOARD: u32 = 1 << 17;
    pub const OSD: u32 = 1 << 18;
    pub const CHANNEL_FORWARDING: u32 = 1 << 20;
    pub const TRANSPONDER: u32 = 1 << 21;
    pub const AIRMODE: u32 = 1 << 22;
    pub const RX_SPI: u32 = 1 << 25;
    pub const ESC_SENSOR: u32 = 1 << 27;
    pub const ANTI_GRAVITY: u32 = 1 << 28;
}

/// C: `sensors_e`
pub mod sensor {
    pub const GYRO: u32 = 1 << 0;
    pub const ACC: u32 = 1 << 1;
    pub const BARO: u32 = 1 << 2;
    pub const MAG: u32 = 1 << 3;
}

/// C: `boxId_e`, der Name in der CLI steht in `bf_config::gen_tables::BOXES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BoxId {
    Arm = 0,
    Angle,
    Horizon,
    Mag,
    AltHold,
    HeadFree,
    Chirp,
    Passthru,
    Failsafe,
    PosHold,
    GpsRescue,
    Autopilot,
    AntiGravity,
    HeadAdj,
    CamStab,
    BeeperOn,
    LedLow,
    Calib,
    Osd,
    Telemetry,
    Servo1,
    Servo2,
    Servo3,
    Blackbox,
    Airmode,
    Box3d,
    FpvAngleMix,
    BlackboxErase,
    Camera1,
    Camera2,
    Camera3,
    CrashFlip,
    Prearm,
    BeepGpsCount,
    VtxPitMode,
    Paralyze,
    User1,
    User2,
    User3,
    User4,
    PidAudio,
    AcroTrainer,
    VtxControlDisable,
    LaunchControl,
    MspOverride,
    StickCommandDisable,
    BeeperMute,
    Ready,
    LapTimerReset,
    WpCapture,
    Launch,
}
/// C: `CHECKBOX_ITEM_COUNT`
pub const BOX_COUNT: u8 = 51;

/// C: `boxBitmask_t`, Bitnummer = `boxId_e`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxMask(pub u64);

impl BoxMask {
    pub fn get(self, id: u8) -> bool {
        id < 64 && self.0 & (1 << id) != 0
    }
    pub fn set(&mut self, id: u8, on: bool) {
        if id < 64 {
            self.0 = self.0 & !(1 << id) | u64::from(on) << id;
        }
    }
}

/// C: `flightLogDisarmReason_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DisarmReason {
    ArmingDisabled = 0,
    Failsafe = 1,
    ThrottleTimeout = 2,
    Sticks = 3,
    Switch = 4,
    CrashProtection = 5,
    RunawayTakeoff = 6,
    GpsRescue = 7,
    SerialCommand = 8,
    Landing = 9,
    CrashFlip = 10,
    LaunchAbort = 11,
    System = 255,
}

/// C: `pidAxisData_t`, gleiche Reihenfolge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PidAxis {
    pub p: f32,
    pub i: f32,
    pub d: f32,
    pub f: f32,
    pub s: f32,
    pub sum: f32,
}

/// Gemeinsame Flugdaten. Winkel in 0,1 Grad, Drehraten in Grad/s, Knüppel -1..1, Gas 0..1.
#[derive(Clone, Debug)]
pub struct Shared {
    /// C: `runtimeFeatureMask`, siehe [`feature`]
    pub features: u32,
    /// C: `enabledSensors`, siehe [`sensor`]
    pub sensors: u32,
    /// C: `armingFlags`, siehe [`arming`]
    pub arming_flags: u8,
    /// C: `armingDisableFlags`, siehe [`disable`]
    pub arming_disabled: u32,
    /// C: `flightModeFlags`, siehe [`mode`]
    pub flight_mode: u16,
    /// C: `rcModeActivationMask`
    pub boxes: BoxMask,
    /// C: `isAirmodeEnabled()`
    pub airmode: bool,
    /// C: `failsafeIsActive()`
    pub failsafe_active: bool,
    /// C: `crashFlipModeActive`
    pub crash_flip: bool,
    /// C: `isLaunchControlActive()`
    pub launch_control: bool,
    /// C: `wasThrottleRaised()`
    pub throttle_raised: bool,
    /// C: `disarm()` lief; Tonfolge, Drehrichtung und Zeitstempel erledigt `bf-core`.
    pub disarm_event: Option<DisarmReason>,
    /// C: letzter Aufruf von `beeper(mode)`, Nummer wie `beeperMode_e`; 0 = keiner
    pub beeper: u8,

    /// C: `rcData`, -1..1
    pub rc_data: [f32; RC_CHANNELS],
    /// C: `rxSignalReceived`
    pub rx_receiving: bool,
    /// C: `rcCommand`
    pub rc_command: [f32; 4],
    /// C: `getSetpointRate(axis)`
    pub setpoint: [f32; 3],
    /// C: `getFeedforward(axis)`
    pub feedforward: [f32; 3],
    /// C: `getRcDeflection(axis)`
    pub rc_deflection: [f32; 3],
    /// C: `getRcDeflectionAbs(axis)`
    pub rc_deflection_abs: [f32; 3],
    /// C: `getMaxRcDeflectionAbs()`
    pub max_rc_deflection_abs: f32,
    /// C: `getMaxRcRate(axis)`
    pub max_rc_rate: [f32; 3],
    /// C: `isMotorsReversed()`
    pub motors_reversed: bool,

    /// C: `gyro.gyroADCf`
    pub gyro: [f32; 3],
    /// C: `gyroYawSpinDetected()`
    pub yaw_spin: bool,
    /// C: `gyroOverflowDetected()`
    pub gyro_overflow: bool,
    /// C: `acc.jerkMagnitude`
    pub jerk_magnitude: f32,
    /// C: `attitude.raw`: Roll, Nick, Gier in 0,1 Grad
    pub attitude: [i16; 3],
    /// C: `throttleAngleCorrection`
    pub throttle_angle_correction: i32,

    /// C: `pidData`
    pub pid: [PidAxis; 3],
    /// C: `motorMixRange`
    pub motor_mix_range: f32,
    /// C: `mixerRcThrottle()`
    pub rc_throttle: f32,

    /// C: `getMinMotorFrequencyHz()`
    pub min_motor_hz: f32,
    /// C: `useDshotTelemetry && !isDshotTelemetryActive()`
    pub dshot_telemetry_missing: bool,
    /// Das OSD läuft; dann kann es den Beschleunigungssensor verlangen.
    pub osd_running: bool,
    /// C: `getDshotRpmAverage()`
    pub motor_rpm_average: f32,
    /// C: `getBatterySagCellVoltage()`, 0,01 V
    pub sag_cell_voltage: u16,
    /// C: `getLowVoltageCutoff()`: Prozent, `None` = nicht aktiv
    pub low_voltage_cutoff: Option<u8>,
}

impl Shared {
    pub const fn new() -> Self {
        Self {
            features: 0,
            sensors: 0,
            arming_flags: 0,
            arming_disabled: 0,
            flight_mode: 0,
            boxes: BoxMask(0),
            airmode: false,
            failsafe_active: false,
            crash_flip: false,
            launch_control: false,
            throttle_raised: false,
            disarm_event: None,
            beeper: 0,
            rc_data: [0.0; RC_CHANNELS],
            rx_receiving: false,
            rc_command: [0.0; 4],
            setpoint: [0.0; 3],
            feedforward: [0.0; 3],
            rc_deflection: [0.0; 3],
            rc_deflection_abs: [0.0; 3],
            max_rc_deflection_abs: 0.0,
            max_rc_rate: [0.0; 3],
            motors_reversed: false,
            gyro: [0.0; 3],
            yaw_spin: false,
            gyro_overflow: false,
            jerk_magnitude: 0.0,
            attitude: [0; 3],
            throttle_angle_correction: 0,
            pid: [PidAxis {
                p: 0.0,
                i: 0.0,
                d: 0.0,
                f: 0.0,
                s: 0.0,
                sum: 0.0,
            }; 3],
            motor_mix_range: 0.0,
            rc_throttle: 0.0,
            min_motor_hz: 0.0,
            dshot_telemetry_missing: false,
            osd_running: false,
            motor_rpm_average: 0.0,
            sag_cell_voltage: 0,
            low_voltage_cutoff: None,
        }
    }

    /// C: `ARMING_FLAG(ARMED)`
    pub fn armed(&self) -> bool {
        self.arming_flags & arming::ARMED != 0
    }

    /// C: `FLIGHT_MODE(mask)`
    pub fn in_mode(&self, mask: u16) -> bool {
        self.flight_mode & mask != 0
    }

    /// C: `enableFlightMode`/`disableFlightMode`
    pub fn set_mode(&mut self, mask: u16, on: bool) {
        if on {
            self.flight_mode |= mask;
        } else {
            self.flight_mode &= !mask;
        }
    }

    /// C: `IS_RC_MODE_ACTIVE(box)`
    pub fn box_active(&self, id: BoxId) -> bool {
        self.boxes.get(id as u8)
    }

    /// C: `featureIsEnabled(mask)`
    pub fn has_feature(&self, mask: u32) -> bool {
        self.features & mask != 0
    }

    /// C: `sensors(mask)`
    pub fn has_sensor(&self, mask: u32) -> bool {
        self.sensors & mask != 0
    }

    /// C: `setArmingDisabled`/`unsetArmingDisabled`
    pub fn set_arming_disabled(&mut self, flag: u32, on: bool) {
        if on {
            self.arming_disabled |= flag;
        } else {
            self.arming_disabled &= !flag;
        }
    }

    /// C: src/main/fc/core.c:574 (`disarm`), der Teil, der sofort wirken muss: Der Mischer gibt im selben
    /// Durchlauf keine Leistung mehr aus.
    pub fn disarm(&mut self, reason: DisarmReason) {
        if self.armed() {
            if !self.crash_flip {
                self.arming_flags |= arming::WAS_EVER_ARMED;
            }
            self.arming_flags &= !arming::ARMED;
            self.crash_flip = false;
            self.disarm_event = Some(reason);
        }
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// C: src/main/rx/rx.h:96
pub fn rc_us_to_norm(us: f32) -> f32 {
    (us - 1500.0) * 2.0 / 1000.0
}
/// C: src/main/rx/rx.h:101
pub fn rc_norm_to_us(norm: f32) -> f32 {
    norm * (1000.0 / 2.0) + 1500.0
}
/// C: src/main/rx/rx.h:106
pub fn rc_us_span_to_norm(us: f32) -> f32 {
    us * 2.0 / 1000.0
}
/// C: src/main/rx/rx.h:111
pub fn rc_us_to_throttle(us: f32) -> f32 {
    (us - 1000.0) / 1000.0
}
/// C: src/main/rx/rx.h:116
pub fn rc_us_span_to_throttle(us: f32) -> f32 {
    us / 1000.0
}
/// C: src/main/fc/rc_modes.h:108
pub fn mode_step_to_norm(step: u8) -> f32 {
    rc_us_to_norm(900.0 + 25.0 * f32::from(step))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disarm_clears_and_remembers() {
        let mut sh = Shared::new();
        sh.disarm(DisarmReason::Switch);
        assert_eq!((sh.arming_flags, sh.disarm_event), (0, None));
        sh.arming_flags = arming::ARMED;
        sh.crash_flip = true;
        sh.disarm(DisarmReason::Switch);
        assert_eq!((sh.arming_flags, sh.crash_flip), (0, false));
        assert_eq!(sh.disarm_event, Some(DisarmReason::Switch));
        sh.arming_flags = arming::ARMED;
        sh.disarm(DisarmReason::Failsafe);
        assert_eq!(sh.arming_flags, arming::WAS_EVER_ARMED);
    }

    #[test]
    fn box_mask_and_flags() {
        let mut m = BoxMask::default();
        m.set(BoxId::Launch as u8, true);
        m.set(3, true);
        m.set(3, false);
        m.set(200, true);
        assert_eq!(m.0, 1 << 50);
        assert!(m.get(50) && !m.get(3) && !m.get(200));
        assert_eq!(BoxId::Launch as u8 + 1, BOX_COUNT);
        let mut sh = Shared::new();
        sh.set_mode(mode::ANGLE | mode::FAILSAFE, true);
        sh.set_mode(mode::ANGLE, false);
        assert_eq!(sh.flight_mode, mode::FAILSAFE);
        sh.set_arming_disabled(disable::CLI | disable::MSP, true);
        sh.set_arming_disabled(disable::CLI, false);
        assert_eq!(sh.arming_disabled, disable::MSP);
    }

    #[test]
    fn stick_units() {
        assert_eq!((rc_us_to_norm(2000.0), rc_norm_to_us(-1.0)), (1.0, 1000.0));
        assert_eq!(
            (rc_us_span_to_norm(50.0), rc_us_to_throttle(1250.0)),
            (0.1, 0.25)
        );
        assert_eq!(
            (rc_us_span_to_throttle(50.0), mode_step_to_norm(24)),
            (0.05, 0.0)
        );
    }
}
