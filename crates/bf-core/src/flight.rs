// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c, src/main/fc/tasks.c,
// src/main/rx/rx.c, src/main/scheduler/scheduler.c
//! Regelkreis: hält alle Teile des Flugreglers und bietet die Schritte, die
//! der Taktgeber aufruft — die Empfängeraufgabe (`taskUpdateRxMain`,
//! tasks.c:219), den Reglertakt (`taskMainPidLoop`, core.c:1598), die
//! Lageberechnung und den Failsafe-Takt (scheduler.c:588).
//!
//! Dieses Modul verbindet nur; die Rechnungen stehen in den vorhandenen
//! Modulen. Wie in C ist `millis()` (`Env::now_ms`) eine eigene Uhr des
//! Aufrufers und wird nie aus `now_us` berechnet (`micros()` läuft nach
//! 71 Minuten über, das ergäbe einen Failsafe im Flug).

use bf_config::gen_pg::{
    AccelerometerConfig, ArmingConfig, BatteryProfiles, ControlRateProfiles, CustomMotorMixer,
    FailsafeConfig, FeatureConfig, Flight3DConfig, ImuConfig, MixerConfig,
    ModeActivationConditions, MotorConfig, PidConfig, PidProfiles, RcControlsConfig,
    RxChannelRangeConfigs, RxConfig, SystemConfig, ThrottleCorrectionConfig,
};
use bf_config::pg::Config;
use bf_flight::imu_update::{AccInput, Attitude};
use bf_flight::mixer::{MixInput, Mixer};
use bf_flight::mixer_init::{MixerRuntime, MixerSetup};
use bf_flight::motor_range::is_dshot;
use bf_flight::pid::Pid;
use bf_flight::pid_init::PidRuntime;
use bf_flight::rc::{reset_yaw_axis, update_rc_commands, RcParams};
use bf_flight::rc_feedforward::RcProcessor;
use bf_flight::shared::{
    disable, feature, rc_us_to_norm, sensor, BoxId, DisarmReason, Shared, THROTTLE,
};
use bf_rx::channels::{initial_rc_data, Channels};
use bf_rx::frame::LinkReport;
use bf_rx::link::Link;
use bf_rx::receiver::Receiver;
use bf_rx::signal::Signal;
use bf_sensors::battery::Battery;

use crate::adjustments::Adjustments;
use crate::arm::{ArmControl, ArmEvent, ArmInputs};
use crate::arming::{ArmingActions, ArmingInputs, ArmingStatus, CrashFlipRevert};
use crate::failsafe::{Failsafe, PROCEDURE_GPS_RESCUE};
use crate::modes::{ModeProcess, MIXER_AIRPLANE, MIXER_FLYING_WING};
use crate::rc_controls::{throttle_low, StickCommand, StickHost, Sticks};
use crate::rc_modes::{is_present, Conditions, Modes, MAX_MODE_ACTIVATION_CONDITION_COUNT};
use crate::rx_process::{RxCtx, RxProcess};

/// C: `RX_PROVIDER_SERIAL` (`src/main/rx/rx.h`)
const RX_PROVIDER_SERIAL: u8 = 3;
/// C: `RX_PROVIDER_MSP` (`src/main/rx/rx.h`)
const RX_PROVIDER_MSP: u8 = 4;

/// Features, die dieser Port umsetzt. Wie `featuresSupportedByBuild`
/// (`src/main/config/feature.c:37`) filtert [`Flight::new`] die konfigurierten
/// Features darauf. Nicht dabei sind z. B. GPS, Telemetrie, Servo-Tilt und
/// Kanalweiterleitung, deren Verbraucher nicht Teil dieses Flugreglers sind.
const BUILT_IN_FEATURES: u32 = feature::RX_SERIAL
    | feature::RX_MSP
    | feature::MOTOR_STOP
    | feature::F3D
    | feature::INFLIGHT_ACC_CAL
    | feature::RSSI_ADC
    | feature::AIRMODE
    | feature::ANTI_GRAVITY
    | feature::ESC_SENSOR
    | feature::OSD;

/// C: `currentPidProfile`
fn active_pid_profile(cfg: &Config) -> &PidProfiles {
    cfg.get_at::<PidProfiles>(usize::from(cfg.get::<SystemConfig>().pidProfileIndex))
}

/// Beim Start übernommene Funktionen. C: `featureInit` (feature.c:107)
pub fn runtime_features(cfg: &Config) -> u32 {
    cfg.get::<FeatureConfig>().enabledFeatures & BUILT_IN_FEATURES
}

/// Zustand der Umgebung je Aufruf. `now_ms` ist `millis()` und kommt vom
/// Aufrufer; nie aus `now_us` berechnen.
#[derive(Clone, Copy, Default)]
pub struct Env {
    /// C: `micros()`
    pub now_us: u32,
    /// C: `millis()`, eigene Uhr des Aufrufers
    pub now_ms: u32,
    /// 12-Bit-Rohwert des RSSI-Eingangs, wenn es einen gibt. C: `adcGetValue(ADC_RSSI)`
    pub rssi_adc: Option<u16>,
    /// C: `!gyroIsCalibrationComplete()`
    pub gyro_calibrating: bool,
    /// C: `!accIsCalibrationComplete()`
    pub acc_calibrating: bool,
    /// C: `dshotStreamingCommandsAreEnabled()`
    pub dshot_ready: bool,
    /// C: `mspSerialIsConfiguratorActive()`
    pub configurator: bool,
}

/// Aufträge an die Hardware, in der Reihenfolge ihrer Entstehung.
/// `Copy` wie in der Aufgabe gefordert ist nicht möglich, weil `ArmEvent`
/// nur `Clone` ist.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// C: Folgen von `tryArm()`/`disarm()` (core.c:637, core.c:574)
    Arm(ArmEvent),
    /// C: Befehl einer Knüppelkombination (rc_controls.c:149)
    Stick(StickCommand),
    /// C: `rescheduleTask(TASK_ATTITUDE, …)` in `processRxModes` (core.c:1330)
    AttitudeRate { fast: bool },
    /// C: `dynLpfGyroUpdate` mit dem Gaswert aus `mixTable` (mixer.c:567)
    GyroDynLpf(f32),
    /// C: `gyroStartCalibration(first_arm)` (core.c:639, rc_controls.c:270)
    GyroCalibration { first_arm: bool },
    /// C: `beeperSilence()` in `processRxModes` (core.c:1062)
    BeeperSilence,
    /// C: `dshotCommandWrite(ALL_MOTORS, …, dshotBeaconTone, …)` in `beeperUpdate` (beeper.c:470)
    DshotBeacon { tone: u8 },
    /// C: `beeperConfirmationBeeps(count)`
    ConfirmationBeeps(u8),
}

/// Was App und Befehlszeile an der Scharfschaltung sperren oder lockern.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmingLocks {
    pub msp: bool,
    pub cli: bool,
    /// C: `runawayTakeoffTemporaryDisable(1)`
    pub runaway_off: bool,
}

/// C: `rxState_e` (`src/main/fc/tasks.c:206`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RxState {
    /// C: `RX_STATE_CHECK`
    Check,
    /// C: `RX_STATE_MODES`
    Modes,
    /// C: `RX_STATE_UPDATE`
    Update,
}

/// Wie weit eine geänderte Einstellung in die laufende Flugsteuerung reicht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConfigChange {
    /// Nur Werte, die jeder Schritt direkt aus der Konfiguration liest
    #[default]
    Values,
    /// Zeilen der Verstellung im Flug (`activeAdjustmentRangeReset`)
    Ranges,
    /// Reglerwerte und Knüppelkurven (`pidInitConfig`, `initRcProcessing`)
    Tuning,
    /// Alles ausser den Gyro-Filtern (`activateConfig`)
    Full,
    /// Wie `Full`, dazu die Gyro-Filter (`gyroInitFilters`)
    Filters,
}

/// Alle Teile des Flugreglers. Der Taktgeber besitzt die Struktur und ruft
/// die Schritte; die Konfiguration wird bei jedem Aufruf übergeben und nicht
/// hier gespeichert.
pub struct Flight {
    /// Gemeinsame Flugdaten (C: die Globalen aus `runtime_config.h`, `rx.h` u. a.)
    pub sh: Shared,
    /// C: Zustand von `imuCalculateEstimatedAttitude` (imu.c)
    pub attitude: Attitude,
    /// C: `processRcCommand` und seine Statics (rc.c:635)
    pub rc: RcProcessor,
    /// C: `pidController` und `pidRuntime` (pid.c:1160)
    pub pid: Pid,
    /// C: `mixTable` und `mixerRuntime` (mixer.c:693)
    pub mixer: Mixer,
    /// C: `updateActivatedModes` (rc_modes.c:161)
    pub modes: Modes,
    /// C: `processRcStickPositions` (rc_controls.c:149)
    pub sticks: Sticks,
    /// C: Zustand aus rc_adjustments.c
    pub adjustments: Adjustments,
    /// Knüppelbefehl, der Einstellungen ändert, für [`Flight::pilot_changes`]
    pub(crate) stick_command: Option<StickCommand>,
    /// `processRxModes` lief im letzten Schritt
    pub(crate) modes_done: bool,
    /// Der letzte Schritt dauerte ausnahmsweise lange. C: `schedulerIgnoreTaskExecTime`
    pub(crate) slow_step: bool,
    /// C: `failsafeState` (failsafe.h:93)
    pub failsafe: Failsafe,
    /// C: `hadRx` in `updateArmingStatus` (core.c:402)
    pub arming: ArmingStatus,
    /// C: `tryArm()`/`disarm()` und Runaway-Schutz (core.c)
    pub arm: ArmControl,
    /// C: Signalzustand des Empfängers (rx.c:355)
    pub signal: Signal,
    /// C: Kanalaufbereitung (rx.c:345)
    pub channels: Channels,
    /// C: Funkstrecke (RSSI, Linkqualität, rx.c)
    pub link: Link,
    /// C: `rxRuntimeState` mit den Protokoll-Funktionszeigern (rx.c:321)
    pub receiver: Receiver,
    /// C: `batteryState` u. a. (battery.c:74)
    pub battery: Battery,
    /// C: `getBatteryVoltage()` (`voltageMeter.displayFiltered`). Der Aufrufer
    /// stellt den Wert ein, wie `Mixer::maxthrottle`; `new` startet mit 0 wie
    /// C vor der ersten Spannungsmessung.
    pub battery_voltage: u16,
    /// C: `targetPidLooptime`
    looptime_us: u32,
    /// C: `processRx` (core.c:882)
    rx_process: RxProcess,
    /// C: `processRxModes` (core.c:1025)
    mode_process: ModeProcess,
    /// C: `rxState` (tasks.c:206)
    rx_state: RxState,
    /// `updateRcCommands` lief seit dem letzten Reglertakt; C liest `rcCommand`
    /// in `processRcCommand` einfach immer wieder.
    new_rc_data: bool,
    /// Letzter Aufruf von [`Flight::rx_step`] für `getTaskDeltaTimeUs(TASK_SELF)`
    /// und den Rahmen-Check (scheduler.c:583).
    last_rx_step_us: u32,
    /// C: `lastStatsAtUs` und `taskLatestDeltaTimeUs` der Empfängeraufgabe (scheduler.c:439)
    last_rx_update_us: u32,
    rx_period_us: i32,
}

/// C: die `modeActivationConditions`-Reihe aus der Konfiguration.
fn conditions(cfg: &Config) -> Conditions {
    let mut c: Conditions = [ModeActivationConditions {
        modeId: 0,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 0,
        modeLogic: 0,
        linkedTo: 0,
    }; MAX_MODE_ACTIVATION_CONDITION_COUNT];
    for (i, slot) in c.iter_mut().enumerate() {
        *slot = *cfg.get_at::<ModeActivationConditions>(i);
    }
    c
}

/// C: `checkMotorProtocolEnabled` (`src/main/drivers/motor.c:156`): PWM bis
/// PROSHOT1000 sind freigegeben; DISABLED und DRONECAN (nicht im Build) nicht.
fn motor_protocol_ok(motor: &MotorConfig) -> bool {
    matches!(motor.dev_motorProtocol, 0..=8)
}

/// Die Eingaben von `updateArmingStatus` (core.c:381) aus Konfiguration und
/// Umgebung. `upright`, `using_sticks` und `user_disarm_requested` reichen die
/// Aufrufer durch, weil sie je nach Pfad aus unterschiedlichen
/// Besitzverhältnissen lesen.
#[allow(clippy::too_many_arguments)]
fn arming_inputs<'a>(
    cfg: &'a Config,
    env: &Env,
    conditions: &'a Conditions,
    upright: bool,
    using_sticks: bool,
    user_disarm_requested: bool,
    dshot_telemetry_missing: bool,
    osd_running: bool,
) -> ArmingInputs<'a> {
    let system_cfg = cfg.get::<SystemConfig>();
    let motor_cfg = cfg.get::<MotorConfig>();
    let profile = cfg.get_at::<PidProfiles>(usize::from(system_cfg.pidProfileIndex));
    ArmingInputs {
        conditions,
        arming: cfg.get::<ArmingConfig>(),
        rx: cfg.get::<RxConfig>(),
        flight3d: cfg.get::<Flight3DConfig>(),
        now_ms: env.now_ms,
        grace_s: system_cfg.powerOnArmingGraceTime,
        dshot: is_dshot(motor_cfg.dev_motorProtocol),
        dshot_ready: env.dshot_ready,
        dshot_telemetry_missing,
        // Dshot-Bitbang ist nicht portiert.
        bitbang_error: false,
        motor_protocol_ok: motor_protocol_ok(motor_cfg),
        upright,
        gyro_calibrating: env.gyro_calibrating,
        acc_calibrating: env.acc_calibrating,
        acc_calibrated: cfg
            .get::<AccelerometerConfig>()
            .accZero_values_calibrationCompleted
            != 0,
        launch_angle_limit: profile.launchControlAngleLimit,
        osd_needs_acc: osd_running && crate::osd::needs_accelerometer(cfg),
        failsafe_gps_rescue: cfg.get::<FailsafeConfig>().failsafe_procedure == PROCEDURE_GPS_RESCUE,
        using_sticks,
        user_disarm_requested,
    }
}

/// Folgen von `updateArmingStatus` ausserhalb von `Shared` (core.c:381).
/// Liefert `true`, wenn `clear_user_disarm` angefordert wurde; das Löschen von
/// `Sticks::disarm_requested` macht der Aufrufer (Besitzverhältnisse).
/// `warn_led` ist die Warn-LED (Hardware), dafür gibt es keinen Auftrag.
fn apply_arming_actions(
    arm: &mut ArmControl,
    sh: &mut Shared,
    cfg: &Config,
    now_us: u32,
    actions: &ArmingActions,
    orders: &mut dyn FnMut(Order),
) -> bool {
    match actions.crash_flip_reverted {
        CrashFlipRevert::No => {}
        CrashFlipRevert::Disarmed => {
            // C: `disarm(DISARM_REASON_CRASHFLIP)` in `updateArmingStatus`
            // (core.c:370); `Shared::disarm` lief bereits in
            // `ArmingStatus::update`, die Folgen (Drehrichtung, Ton) holt
            // `after_disarm` nach.
            let dshot = is_dshot(cfg.get::<MotorConfig>().dev_motorProtocol);
            let mut emit = |e: ArmEvent| orders(Order::Arm(e));
            arm.after_disarm(sh, now_us, dshot, &mut emit);
        }
        CrashFlipRevert::SpinNormal => {
            // C: `setMotorSpinDirection(DSHOT_CMD_SPIN_DIRECTION_NORMAL)` (core.c:377)
            orders(Order::Arm(ArmEvent::SpinDirection { reversed: false }));
        }
    }
    actions.clear_user_disarm
}

impl Flight {
    /// C: der Start wie `fc.boot` (init.c): Boot-Sperre gesetzt
    /// (init.c:1050), Failsafe noch nicht überwacht (`failsafeInit`),
    /// Mischer und Regler initialisiert, `rcData` auf den Startwerten
    /// (rx.c:354). `sensors` ist `enabledSensors`, `looptime_us` die
    /// Regler-Taktzeit.
    pub fn new(cfg: &Config, now_us: u32, looptime_us: u32, sensors: u32) -> Self {
        let rx_cfg = cfg.get::<RxConfig>();
        let system_cfg = cfg.get::<SystemConfig>();
        let motor_cfg = cfg.get::<MotorConfig>();
        let profile = cfg.get_at::<PidProfiles>(usize::from(system_cfg.pidProfileIndex));
        let rates = cfg.get_at::<ControlRateProfiles>(usize::from(system_cfg.activeRateProfile));
        let battery_profile =
            cfg.get_at::<BatteryProfiles>(usize::from(system_cfg.activeBatteryProfile));

        // C: `featureInit` (feature.c:107) mit den im Build vorhandenen Features.
        let features = runtime_features(cfg);

        // C: `analyzeModeActivationConditions` (rc_modes.c:267)
        let conditions = conditions(cfg);

        let mut sh = Shared::new();
        sh.features = features;
        sh.sensors = sensors;
        // C: `setArmingDisabled(ARMING_DISABLED_BOOT_GRACE_TIME)` (init.c:1050)
        sh.set_arming_disabled(disable::BOOT_GRACE_TIME, true);
        // C: Startwerte von `rcData` (rx.c:354)
        sh.rc_data = initial_rc_data(rx_cfg, &conditions, features & feature::F3D != 0);
        // Akkuwerte: `Battery::new` entspricht `batteryInit`; ohne
        // Spannungsmesser ist die Sag-Spannung 0 und die Abschaltung aus.
        sh.sag_cell_voltage = 0;
        sh.low_voltage_cutoff = None;

        let modes = Modes::new(&conditions);
        // C: `rcControlsInit` (rc_controls.c:442)
        let using_sticks =
            !is_present(&conditions, BoxId::Arm as u8) && system_cfg.enableStickArming != 0;
        let sticks = Sticks::new(using_sticks);

        // C: `rxInit` (rx.c:321) und `serialRxInit` (rx.c:241)
        let receiver = Receiver::new(rx_cfg, features, now_us);
        let ranges: [RxChannelRangeConfigs; 4] =
            core::array::from_fn(|i| *cfg.get_at::<RxChannelRangeConfigs>(i));
        let channels = Channels::new(rx_cfg, &ranges, receiver.channel_count());
        // C: `rxInit` (rx.c:355). `millis()` ist bei der Konstruktion 0 (Boot);
        // die Schnittstelle von `new` hat kein `now_ms` (offen).
        let signal = Signal::new(0);
        let provider = if features & feature::RX_SERIAL != 0 {
            RX_PROVIDER_SERIAL
        } else if features & feature::RX_MSP != 0 {
            RX_PROVIDER_MSP
        } else {
            0
        };
        let link = Link::new(rx_cfg, provider, features & feature::RSSI_ADC != 0);
        // C: `failsafeInit` + `failsafeReset` (failsafe.c) — noch nicht überwacht.
        let failsafe = Failsafe::new(cfg.get::<FailsafeConfig>());
        let battery = Battery::new();

        let attitude = Attitude::new(
            cfg.get::<ImuConfig>(),
            cfg.get::<ThrottleCorrectionConfig>(),
        );
        let pid = Pid::new(
            profile,
            looptime_us,
            sensors & sensor::ACC != 0,
            rx_cfg.serialrx_provider,
        );
        // C: `mixerInit` (mixer_init.c:501) mit `mixerInitProfile`; die
        // Batteriespannung ist vor der ersten Messung 0 wie in C.
        let custom: [CustomMotorMixer; 8] =
            core::array::from_fn(|i| *cfg.get_at::<CustomMotorMixer>(i));
        let rt = MixerRuntime::new(&MixerSetup {
            mixer: cfg.get::<MixerConfig>(),
            motor: motor_cfg,
            flight3d: cfg.get::<Flight3DConfig>(),
            profile,
            custom: &custom,
            features,
            pid_dt: pid.rt.dt,
            vbat_warning: battery_profile.vbatwarningcellvoltage,
            battery_voltage: 0,
        });
        let mut mixer = Mixer::new(rt);
        mixer.maxthrottle = motor_cfg.maxthrottle;
        let rc = RcProcessor::new(rates, rx_cfg, &pid.rt.ff, &mut sh);

        Self {
            sh,
            attitude,
            rc,
            pid,
            mixer,
            modes,
            sticks,
            failsafe,
            arming: ArmingStatus::default(),
            arm: ArmControl::new(),
            signal,
            channels,
            link,
            receiver,
            battery,
            battery_voltage: 0,
            looptime_us,
            adjustments: Adjustments::new(),
            stick_command: None,
            modes_done: false,
            slow_step: false,
            rx_process: RxProcess::new(),
            mode_process: ModeProcess::new(),
            rx_state: RxState::Check,
            new_rc_data: false,
            last_rx_step_us: now_us,
            last_rx_update_us: now_us,
            rx_period_us: 0,
        }
    }

    /// Geänderte Einstellungen übernehmen, ohne neu zu starten.
    ///
    /// Scharf werden auch bei `Full` nur Reglerwerte und Knüppelkurven übernommen: Filter und Betriebsarten
    /// wechseln nicht im Flug. C lässt `MSP_EEPROM_WRITE` scharf ebenfalls nicht zu (msp.c:3837).
    ///
    /// C: `activateConfig` (config.c:168), `changePidProfile` (config.c:893), `MSP_SET_PID` (msp.c:3137)
    #[inline(never)]
    pub fn apply_config(&mut self, cfg: &Config, change: ConfigChange) {
        if change == ConfigChange::Values {
            return;
        }
        if change == ConfigChange::Ranges {
            self.adjustments.ranges_changed();
            return;
        }
        if change == ConfigChange::Tuning || self.sh.armed() {
            let has_acc = self.sh.sensors & sensor::ACC != 0;
            let provider = cfg.get::<RxConfig>().serialrx_provider;
            self.pid
                .rt
                .set_config(active_pid_profile(cfg), has_acc, provider);
            self.init_rates(cfg);
            return;
        }
        self.init_pid_profile(cfg);
        self.init_rates(cfg);
        // C: `activeAdjustmentRangeReset` in `activateConfig`
        self.adjustments.ranges_changed();

        let conditions = conditions(cfg);
        self.modes.analyze(&conditions);
        self.sticks.using_sticks_to_arm = !is_present(&conditions, BoxId::Arm as u8)
            && cfg.get::<SystemConfig>().enableStickArming != 0;
        self.failsafe.reset(cfg.get::<FailsafeConfig>());
        self.attitude.configure(
            cfg.get::<ImuConfig>(),
            cfg.get::<ThrottleCorrectionConfig>(),
        );
    }

    /// Kurven und Glättung aus dem aktiven Ratenprofil. C: `initRcProcessing` (rc.c:827)
    pub(crate) fn init_rates(&mut self, cfg: &Config) {
        let index = usize::from(cfg.get::<SystemConfig>().activeRateProfile);
        self.rc.reinit(
            cfg.get_at::<ControlRateProfiles>(index),
            cfg.get::<RxConfig>(),
            &self.pid.rt.ff,
            &mut self.sh,
        );
    }

    /// Regler und Mischer für das aktive PID-Profil neu einrichten, nur unscharf.
    ///
    /// C: `pidInit`, `initEscEndpoints` und `mixerInitProfile` in `changePidProfile` (config.c:893)
    #[inline(never)]
    pub(crate) fn init_pid_profile(&mut self, cfg: &Config) {
        let profile = active_pid_profile(cfg);
        let has_acc = self.sh.sensors & sensor::ACC != 0;
        let provider = cfg.get::<RxConfig>().serialrx_provider;
        // `pidInit` rührt diese Schalter nicht an
        let on = self.pid.rt.pid_stabilisation_enabled;
        let anti_gravity = self.pid.rt.anti_gravity_enabled;
        self.pid.rt = PidRuntime::new(profile, self.looptime_us, has_acc, provider);
        self.pid.rt.pid_stabilisation_enabled = on;
        self.pid.rt.anti_gravity_enabled = anti_gravity;
        let custom: [CustomMotorMixer; 8] =
            core::array::from_fn(|i| *cfg.get_at::<CustomMotorMixer>(i));
        let battery = cfg
            .get_at::<BatteryProfiles>(usize::from(cfg.get::<SystemConfig>().activeBatteryProfile));
        self.mixer.rt.set_profile(&MixerSetup {
            mixer: cfg.get::<MixerConfig>(),
            motor: cfg.get::<MotorConfig>(),
            flight3d: cfg.get::<Flight3DConfig>(),
            profile,
            custom: &custom,
            features: self.sh.features,
            pid_dt: self.pid.rt.dt,
            vbat_warning: battery.vbatwarningcellvoltage,
            battery_voltage: self.battery_voltage,
        });
    }

    /// C: Empfangsinterrupt (`…DataReceive`, z. B. crsf.c:162): ein Byte trifft ein.
    pub fn rx_byte(&mut self, now_us: u32, b: u8) {
        self.receiver.byte(now_us, b);
    }

    /// C: `rxMspFrameReceive` (src/main/rx/msp.c:61); ohne MSP-Empfänger wirkungslos.
    pub fn msp_frame(&mut self, channels_us: &[u16]) {
        if let Receiver::Msp(rx) = &mut self.receiver {
            rx.frame(channels_us);
        }
    }

    /// C: `rxUpdateCheck` (rx.c:558) zusammen mit `rxFrameCheck` (rx.c:566),
    /// den der Scheduler bei jedem Gyrotakt aufruft (scheduler.c:583): Rahmen
    /// lesen, Signal prüfen, bei neuem Rahmen die Funkstrecke melden. Liefert,
    /// ob ein Schritt der Empfängeraufgabe nötig ist. `cfg` gehört zur
    /// einheitlichen Schnittstelle der Schritte; der Rahmen-Check braucht sie
    /// nicht (der MSP-Override-Pfad ist nicht portiert).
    pub fn rx_pending(&mut self, _cfg: &Config, env: &Env) -> bool {
        if self.rx_state == RxState::Check {
            // C: `rxFrameCheck` läuft nur, wenn kein Schritt in Arbeit ist
            // (rx.c:574).
            let mut report = LinkReport::default();
            let status = self.receiver.status(env.now_us, &mut report);
            let new_frame = self.signal.check(env.now_us, status);
            // C: `setLinkQuality(rxDataReceived, currentDeltaTimeUs)` (rx.c:515)
            // mit dem Abstand zum letzten Lauf der Empfängeraufgabe
            // (scheduler.c:583).
            let delta_us = env.now_us.wrapping_sub(self.last_rx_step_us) as i32;
            self.link.frame(new_frame, delta_us);
            // C wendet den Decoder-Bericht innerhalb von `rcFrameStatusFn`
            // an jedem Rahmen-Check an (z. B. `crsfCheckRssi`, crsf.c:519,
            // oder `srxl2ProcessChannelData` über `srxl2FrameStatus`) bzw. im
            // Empfangsinterrupt (`handleCrsfLinkStatisticsFrame`, crsf.c:464) —
            // nicht erst bei einem neuen RC-Rahmen. Darum unbedingt anwenden.
            self.link.report(&report);
        }
        self.rx_state != RxState::Check
            || self.signal.processing_required
            || self.signal.aux_required
    }

    /// Ein Schritt der Empfängeraufgabe wie `taskUpdateRxMain` (tasks.c:219):
    /// je Aufruf genau einer der drei Zustände CHECK (Paket), MODES
    /// (Betriebsarten), UPDATE (Steuerwerte).
    pub fn rx_step(&mut self, cfg: &Config, env: &Env, orders: &mut dyn FnMut(Order)) {
        self.last_rx_step_us = env.now_us;

        match self.rx_state {
            RxState::Check => {
                // C: `calculateRxChannelsAndUpdateFailsafe` (rx.c:836)
                // bearbeitet zuerst einen anstehenden Rahmen (SRXL2/GHST-
                // Antwort, `rcProcessFrameFn`).
                if self.signal.aux_required {
                    let mut report = LinkReport::default();
                    let mut out = [0u8; 80];
                    self.receiver.process(env.now_us, &mut report, &mut out);
                    self.link.report(&report);
                    self.signal.aux_required = false;
                    // Die Antwortbytes gehen in C an die serielle
                    // Schnittstelle; diese Schnittstelle hat dafür keinen
                    // Auftrag (offen).
                }
                let frame_us = self.receiver.frame_time_us();
                let mut ctx = RxCtx {
                    sh: &mut self.sh,
                    signal: &mut self.signal,
                    channels: &mut self.channels,
                    link: &mut self.link,
                    failsafe: &mut self.failsafe,
                    arm: &mut self.arm,
                    pid: &mut self.pid,
                    rate: &mut self.rc.rate,
                    rssi_adc: env.rssi_adc,
                };
                // C: `processRx` (core.c:882)
                if self.rx_process.run(
                    &mut ctx,
                    &self.receiver,
                    cfg,
                    env.now_us,
                    env.now_ms,
                    frame_us,
                ) {
                    self.rx_state = RxState::Modes;
                }
            }
            RxState::Modes => {
                // C: `processRxModes` (core.c:1025)
                // `disarmAt` liegt in `ArmControl`, das der Host leiht; darum
                // vorher auslesen und lokal durchreichen. Zurückgeschrieben wird
                // nur, wenn der Host nicht selbst scharfgeschaltet hat:
                // `tryArm` schreibt `disarmAt` dann später im selben Lauf
                // (core.c:752) und sein Wert ist der neuere (der Auto-Disarm-
                // Abschnitt lief vor `sticks.process`).
                let mut disarm_at_us = self.arm.disarm_at_us;
                let mut host = FlightStickHost {
                    cfg,
                    env,
                    arming: &mut self.arming,
                    arm: &mut self.arm,
                    attitude: &self.attitude,
                    failsafe: &self.failsafe,
                    using_sticks: self.sticks.using_sticks_to_arm,
                    disarm_requested: self.sticks.disarm_requested,
                    clear_disarm_requested: false,
                    armed_during_run: false,
                    config_command: None,
                    orders: &mut *orders,
                };
                let result = self.mode_process.run(
                    &mut self.sh,
                    cfg,
                    env.now_us,
                    self.rx_period_us,
                    &mut self.sticks,
                    &mut self.modes,
                    &mut host,
                    &mut disarm_at_us,
                );
                let clear_disarm = host.clear_disarm_requested;
                let armed_during_run = host.armed_during_run;
                self.stick_command = host.config_command;
                self.modes_done = true;
                if !armed_during_run {
                    self.arm.disarm_at_us = disarm_at_us;
                }
                if clear_disarm {
                    self.sticks.disarm_requested = false;
                }
                // C: `rescheduleTask(TASK_ATTITUDE, …)` (core.c:1330)
                orders(Order::AttitudeRate {
                    fast: result.attitude_fast,
                });
                if result.headfree_offset {
                    // C: `imuQuaternionHeadfreeOffsetSet()` (core.c:1357)
                    orders(Order::Arm(ArmEvent::HeadfreeOffset));
                }
                if result.silence_beeper {
                    orders(Order::BeeperSilence);
                }
                // C: `pidSetAntiGravityState(...)` (core.c:1382)
                self.pid.set_anti_gravity(result.anti_gravity);
                self.rx_state = RxState::Update;
            }
            RxState::Update => {
                // C: Nur dieser Zustand zählt für `getTaskDeltaTimeUs(TASK_SELF)`, die anderen rufen
                // `schedulerIgnoreTaskExecRate` (tasks.c:229). Der neue Wert gilt erst im nächsten Durchgang.
                self.rx_period_us = env.now_us.wrapping_sub(self.last_rx_update_us) as i32;
                self.last_rx_update_us = env.now_us;
                // C: `updateRcCommands` (rc.c:706); merkt „neue Daten" für
                // `rc.process` im nächsten Reglertakt.
                let params = RcParams {
                    rx: cfg.get::<RxConfig>(),
                    controls: cfg.get::<RcControlsConfig>(),
                    flight3d: cfg.get::<Flight3DConfig>(),
                    curve: &self.rc.curve,
                };
                update_rc_commands(&mut self.sh, &mut self.attitude.imu, &params);
                self.new_rc_data = true;
                // C: `updateArmingStatus` (core.c:381)
                let actions = self.arming_update(cfg, env);
                if apply_arming_actions(
                    &mut self.arm,
                    &mut self.sh,
                    cfg,
                    env.now_us,
                    &actions,
                    orders,
                ) {
                    self.sticks.disarm_requested = false;
                }
                self.rx_state = RxState::Check;
            }
        }

        // Entschärfen nachholen, das `processRx` selbst ausgelöst hat
        // (3D-Schalter, core.c:896); in C wirkt `disarm()` sofort.
        let dshot = is_dshot(cfg.get::<MotorConfig>().dev_motorProtocol);
        let mut emit = |e: ArmEvent| orders(Order::Arm(e));
        self.arm
            .after_disarm(&mut self.sh, env.now_us, dshot, &mut emit);
    }

    /// C: `updateArmingStatus` (core.c:381) mit den Eingaben aus Konfiguration,
    /// Umgebung und eigenem Zustand.
    fn arming_update(&mut self, cfg: &Config, env: &Env) -> ArmingActions {
        let conditions = conditions(cfg);
        let upright = self.attitude.is_upright(&self.sh);
        let inp = arming_inputs(
            cfg,
            env,
            &conditions,
            upright,
            self.sticks.using_sticks_to_arm,
            self.sticks.disarm_requested,
            self.sh.dshot_telemetry_missing,
            self.sh.osd_running,
        );
        let crashflip_auto_rearm = cfg.get::<MixerConfig>().crashflip_auto_rearm != 0;
        self.arming.update(&mut self.sh, &inp, crashflip_auto_rearm)
    }

    /// C: Lageberechnung aus dem ATTITUDE-Task (`imuUpdateAttitude`,
    /// imu.c:910). `gyro_avg` in Grad/s.
    pub fn attitude_step(&mut self, env: &Env, gyro_avg: [f32; 3], acc: &AccInput) {
        // C-FIX(F-123): Wie am Reglertakt-Eingang nimmt auch die
        // Lageberechnung keinen nicht endlichen Gyro-Wert in ihren
        // Filterzustand auf — sonst vergiftet er `cos_tilt`, und jeder
        // spätere Reglertakt müsste über den Ausgangs-Schutz entschärfen,
        // statt normal weiterzulaufen. C rechnet mit dem Wert weiter.
        if !gyro_avg.iter().all(|v| v.is_finite()) {
            return;
        }
        self.attitude
            .update(env.now_us, &mut self.sh, gyro_avg, acc);
    }

    /// C: `failsafeCheckDataFailurePeriod` und `failsafeUpdateState`
    /// (scheduler.c:588), alle 10 ms.
    pub fn failsafe_step(&mut self, cfg: &Config, env: &Env) {
        self.failsafe.check_period(env.now_ms, &mut self.sh);
        let low = throttle_low(&self.sh, cfg.get::<RxConfig>(), cfg.get::<Flight3DConfig>());
        // C: `crashRecoveryModeActive()` (pid.c)
        let crash_recovery = self.pid.crash.active;
        self.failsafe.update(
            env.now_ms,
            &mut self.sh,
            cfg.get::<FailsafeConfig>(),
            low,
            crash_recovery,
            env.configurator,
        );
    }

    /// `taskMainPidLoop` (core.c:1598): ein Reglertakt, liefert die Motorwerte.
    /// Reihenfolge wie C: `subTaskRcCommand`, `processRcCommand`,
    /// `pidController` mit Runaway-Prüfung, `mixTable`, danach die Folgen von
    /// `disarm()`.
    pub fn pid_step(
        &mut self,
        cfg: &Config,
        env: &Env,
        gyro: [f32; 3],
        orders: &mut dyn FnMut(Order),
    ) -> &[f32; 8] {
        let rx_cfg = cfg.get::<RxConfig>();
        let f3d_cfg = cfg.get::<Flight3DConfig>();
        let mixer_cfg = cfg.get::<MixerConfig>();
        let motor_cfg = cfg.get::<MotorConfig>();
        let system_cfg = cfg.get::<SystemConfig>();
        let rates = cfg.get_at::<ControlRateProfiles>(usize::from(system_cfg.activeRateProfile));
        let profile = cfg.get_at::<PidProfiles>(usize::from(system_cfg.pidProfileIndex));

        // C-FIX(F-123) Eingang: Ist einer der drei Gyrowerte dieses Takts
        // nicht endlich, gibt der Takt sofort den Ruhewert für alle Motoren
        // aus. Kein Filter, kein Regler und kein Integral sieht den Wert,
        // der nächste gültige Takt läuft normal weiter. C reicht den Wert
        // unverändert bis zu den Motoren durch (spec/c-findings.md F-123).
        if !gyro.iter().all(|v| v.is_finite()) {
            let disarm = self.mixer.rt.ends.disarm;
            for m in self.mixer.motor.iter_mut() {
                *m = disarm;
            }
            // Die Folgen eines Entschärfens, das der RX-Task in diesem Takt
            // ausgelöst hat, dürfen nicht bis zum nächsten gültigen Takt
            // liegen bleiben.
            let dshot = is_dshot(motor_cfg.dev_motorProtocol);
            let mut emit = |e: ArmEvent| orders(Order::Arm(e));
            self.arm
                .after_disarm(&mut self.sh, env.now_us, dshot, &mut emit);
            return &self.mixer.motor;
        }

        // Gyro des Takts (C: `gyroFiltering` schreibt `gyro.gyroADCf` vor dem Task).
        self.sh.gyro = gyro;

        // C: `subTaskRcCommand` (core.c:1537): bei Knüppel-Scharfschalten und
        // low Gas die Gier ignorieren, damit die Motoren beim Scharfschalten
        // nicht anlaufen. Der Tri-Servo-Zusatz (USE_SERVOS) ist nicht portiert.
        if self.sticks.using_sticks_to_arm
            && self.sh.rc_data.get(THROTTLE).copied().unwrap_or(0.0)
                <= rc_us_to_norm(f32::from(rx_cfg.mincheck))
            && mixer_cfg.mixerMode != MIXER_AIRPLANE
            && mixer_cfg.mixerMode != MIXER_FLYING_WING
        {
            reset_yaw_axis(&mut self.sh);
        }

        // C: `processRcCommand` (rc.c:635)
        let new_data = self.new_rc_data;
        self.new_rc_data = false;
        self.rc.process(
            &mut self.sh,
            new_data,
            rates,
            rx_cfg,
            &self.pid.rt.ff,
            self.pid.rt.dt,
        );

        // C: `pidController` (pid.c:1160)
        let acc_cfg = cfg.get::<AccelerometerConfig>();
        let trim = [
            acc_cfg.accelerometerTrims_values_roll,
            acc_cfg.accelerometerTrims_values_pitch,
        ];
        self.pid.run(&mut self.sh, profile, trim, env.now_us);

        // C: Runaway-Abschnitt von `subTaskPidController` (core.c:1470)
        let throttle_is_low = throttle_low(&self.sh, rx_cfg, f3d_cfg);
        self.arm.runaway_check(
            &mut self.sh,
            cfg.get::<PidConfig>(),
            env.now_us,
            throttle_is_low,
        );

        // C: `mixTable` (mixer.c:693) aus `subTaskMotorUpdate`
        let inp = MixInput {
            mixer: mixer_cfg,
            flight3d: f3d_cfg,
            rates,
            profile,
            rx: rx_cfg,
            kv: motor_cfg.kv,
            dshot: is_dshot(motor_cfg.dev_motorProtocol),
            dshot_telemetry: motor_cfg.dev_useDshotTelemetry != 0,
            battery_voltage: self.battery_voltage,
            cos_tilt: self.attitude.imu.cos_tilt(),
        };
        let gas = self
            .mixer
            .run(&mut self.sh, &mut self.pid, &inp, env.now_us);
        // C-FIX(F-123) Ausgang: Ist ein Motorwert nach dem Mischer nicht
        // endlich, gibt der Takt für alle Motoren den Ruhewert aus und
        // entschärft auf demselben Weg wie `emergency_stop`; danach läuft
        // nichts ohne neues Schärfen an. C reicht NaN unverändert an die
        // Motoren weiter (spec/c-findings.md F-123).
        if self.mixer.motor.iter().any(|v| !v.is_finite()) {
            self.sh.disarm(DisarmReason::System);
            let disarm = self.mixer.rt.ends.disarm;
            for m in self.mixer.motor.iter_mut() {
                *m = disarm;
            }
        } else if let Some(gas) = gas {
            // C: `dynLpfGyroUpdate(gas)` — der Gyro-Filter steht nicht in `Flight`.
            orders(Order::GyroDynLpf(gas));
        }

        // C: die Folgen von `disarm()` (core.c:574), das in diesem Takt oder
        // im RX-Task lief.
        let dshot = is_dshot(motor_cfg.dev_motorProtocol);
        let mut emit = |e: ArmEvent| orders(Order::Arm(e));
        self.arm
            .after_disarm(&mut self.sh, env.now_us, dshot, &mut emit);

        &self.mixer.motor
    }

    /// Sperren, die App und Befehlszeile setzen. Die Sperre der App entschärft sofort.
    ///
    /// C: `MSP_SET_ARMING_DISABLED` (msp.c:4157), `cliEnter` (cli.c:9170)
    pub fn set_arming_locks(
        &mut self,
        cfg: &Config,
        now_us: u32,
        locks: ArmingLocks,
        orders: &mut dyn FnMut(Order),
    ) {
        self.sh.set_arming_disabled(disable::CLI, locks.cli);
        self.sh.set_arming_disabled(disable::MSP, locks.msp);
        self.arm.runaway_temporarily_disabled = locks.runaway_off && !locks.msp;
        if locks.msp && self.sh.armed() {
            self.sh.disarm(DisarmReason::ArmingDisabled);
            let dshot = is_dshot(cfg.get::<MotorConfig>().dev_motorProtocol);
            let mut emit = |e: ArmEvent| orders(Order::Arm(e));
            self.arm
                .after_disarm(&mut self.sh, now_us, dshot, &mut emit);
        }
    }

    /// Panik, Fehler, Neustart: sofort Ruhewert. Rechnet nichts — nur
    /// entschärfen und die Motoren auf den Disarm-Wert stellen. Das
    /// `disarm_event` bleibt stehen; in einem Notpfad läuft kein `pid_step`
    /// mehr, der es in Töne verwandeln würde.
    pub fn emergency_stop(&mut self) -> &[f32; 8] {
        self.sh.disarm(DisarmReason::System);
        self.mixer.stop();
        &self.mixer.motor
    }
}

/// [`StickHost`] für [`ModeProcess::run`]: leiht die Felder von [`Flight`],
/// die `processRcStickPositions` über den Host erreicht. `try_arm` ruft wie C
/// `tryArm` (core.c:637) erst `updateArmingStatus`, dann die eigentliche
/// Prüfung. Werte aus `Sticks`, die der Host während des geliehenen
/// `&mut Sticks` nicht lesen kann, sind Kopien zum Aufrufzeitpunkt; das
/// Löschen von `disarm_requested` meldet der Host über
/// `clear_disarm_requested` zurück.
struct FlightStickHost<'a> {
    cfg: &'a Config,
    env: &'a Env,
    arming: &'a mut ArmingStatus,
    arm: &'a mut ArmControl,
    attitude: &'a Attitude,
    failsafe: &'a Failsafe,
    /// Kopie von `Sticks::using_sticks_to_arm`
    using_sticks: bool,
    /// Kopie von `Sticks::disarm_requested` zum Aufrufzeitpunkt; in C liest
    /// `wasLastDisarmUserRequested()` den laufenden Wert, der sich während
    /// eines `process` nicht ändert (s. `rc_controls.rs`).
    disarm_requested: bool,
    /// Rückmeldung: `ArmingActions::clear_user_disarm` ist angefordert
    clear_disarm_requested: bool,
    /// `try_arm` hat in diesem Lauf scharfgeschaltet und damit `disarmAt`
    /// geschrieben (C: `tryArm`, core.c:752)
    armed_during_run: bool,
    /// Befehl, der Einstellungen ändert; höchstens einer je Lauf
    config_command: Option<StickCommand>,
    orders: &'a mut dyn FnMut(Order),
}

impl StickHost for FlightStickHost<'_> {
    /// C: `tryArm` (core.c:637): Gyro-Kalibrierung vor der Statusprüfung,
    /// dann `updateArmingStatus`, dann die eigentliche Prüfung.
    fn try_arm(&mut self, sh: &mut Shared) {
        let arming_cfg = self.cfg.get::<ArmingConfig>();
        // C: `gyroStartCalibration(true)` (core.c:639)
        if arming_cfg.gyro_cal_on_first_arm != 0 {
            (self.orders)(Order::GyroCalibration { first_arm: true });
        }
        // C: `updateArmingStatus()` (core.c:643)
        let conditions = conditions(self.cfg);
        let upright = self.attitude.is_upright(sh);
        let inp = arming_inputs(
            self.cfg,
            self.env,
            &conditions,
            upright,
            self.using_sticks,
            self.disarm_requested,
            sh.dshot_telemetry_missing,
            sh.osd_running,
        );
        let crashflip_auto_rearm = self.cfg.get::<MixerConfig>().crashflip_auto_rearm != 0;
        let actions = self.arming.update(sh, &inp, crashflip_auto_rearm);
        if apply_arming_actions(
            self.arm,
            sh,
            self.cfg,
            self.env.now_us,
            &actions,
            self.orders,
        ) {
            self.clear_disarm_requested = true;
            self.disarm_requested = false;
        }
        // C: `tryArm` ab der Statusprüfung (core.c:648)
        let motor_cfg = self.cfg.get::<MotorConfig>();
        let inputs = ArmInputs {
            now_us: self.env.now_us,
            dshot: is_dshot(motor_cfg.dev_motorProtocol),
            dshot_telemetry: motor_cfg.dev_useDshotTelemetry != 0,
            edt: motor_cfg.dev_useDshotEdt != 0,
            // Kein Dshot-Beacon-Befehl ist verdrahtet; C liest dort 0, solange
            // keiner gesendet wurde (offen).
            last_beacon_us: 0,
            gyro_cal_on_first_arm: arming_cfg.gyro_cal_on_first_arm != 0,
            auto_disarm_delay_s: arming_cfg.auto_disarm_delay,
            using_sticks: self.using_sticks,
            prearm_present: is_present(&conditions, BoxId::Prearm as u8),
            // `isFirstArmingGyroCalibrationRunning()` ist nicht getrennt
            // verfügbar; die Umgebung meldet jede Gyro-Kalibrierung (offen).
            first_arm_cal_running: self.env.gyro_calibrating,
        };
        let was_armed = sh.armed();
        let orders = &mut *self.orders;
        let mut emit = |e: ArmEvent| orders(Order::Arm(e));
        self.arm.try_arm(sh, &inputs, &mut emit);
        if !was_armed && sh.armed() {
            self.armed_during_run = true;
        }
    }

    /// C: `isTryingToArm()` (core.c)
    fn trying_to_arm(&self) -> bool {
        self.arm.trying_to_arm()
    }

    /// C: `resetTryingToArm()` (core.c)
    fn reset_trying_to_arm(&mut self) {
        self.arm.reset_trying();
    }

    /// C: `resetArmingDisabled()` (core.c)
    fn reset_arming_disabled(&mut self) {
        self.arm.reset_reason();
    }

    /// C: `disarm()` (core.c:574) — Flags und Folgen sofort, wie in C.
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        sh.disarm(reason);
        let dshot = is_dshot(self.cfg.get::<MotorConfig>().dev_motorProtocol);
        let orders = &mut *self.orders;
        let mut emit = |e: ArmEvent| orders(Order::Arm(e));
        self.arm.after_disarm(sh, self.env.now_us, dshot, &mut emit);
    }

    /// C: `failsafeIsReceivingRxData()` (failsafe.c)
    fn failsafe_receiving(&self) -> bool {
        self.failsafe.is_receiving()
    }

    /// C: Befehle der Knüppelkombinationen (rc_controls.c:149).
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        match c {
            // C: `gyroStartCalibration(false)` (rc_controls.c:270)
            StickCommand::CalibrateGyro => {
                (self.orders)(Order::GyroCalibration { first_arm: false })
            }
            _ => {
                self.config_command = Some(c);
                (self.orders)(Order::Stick(c));
            }
        }
    }
}
