// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c, src/main/fc/tasks.c,
// src/main/scheduler/scheduler.c, src/main/rx/rx.c
//! Hauptschleife: verbindet Scheduler, Gyro, Beschleunigung und Flugregler
//! zu einem Kontext, den der Scheduler ohne Hardware am PC antreibt. Die
//! Firmware benutzt denselben Kontext unverändert.
//!
//! Die Task-Funktionen bilden die C-Tasks aus `tasks.c` ab; der Scheduler
//! (T-230) ruft sie über Funktionszeiger und die `SchedHooks`. Was der
//! Kontext am Scheduler nicht selbst einstellen kann
//! (`ignore_task_exec_rate`, `set_next_state_time`, `rescheduleTask`), merkt
//! er sich als Wunsch und führt ihn in [`Fc::apply`] aus.

use bf_config::gen_pg::{
    AccelerometerConfig as PgAccelerometerConfig, BatteryConfig, BatteryProfiles, BeeperConfig,
    ControlRateProfiles, Flight3DConfig, ImuConfig, ModeActivationConditions, MotorConfig,
    OsdConfig, PidProfiles, RxConfig, SchedulerConfig, StatsConfig, SystemConfig, VtxConfig,
    VtxSettingsConfig,
};
use bf_config::pg::Config;
use bf_flight::imu_update::AccInput;
use bf_flight::motor_range::{dshot_to_external, is_dshot};
use bf_flight::rpm_filter::MotorRpm;
use bf_flight::shared::{arming, disable, feature, rc_norm_to_us, sensor, BoxId};
use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_io::beeper::{Beeper, BeeperState};
use bf_io::data::{BatteryData, FlightData};
use bf_io::osd::{Display, DshotValues, Totals, Values};
use bf_io::vtx::control::{Step, VtxState};
use bf_msp::flight::{EscView, FlightView};
use bf_sensors::acceleration::{AccEvent, Acceleration};
use bf_sensors::gyro::Gyro;
use bf_sensors::gyro_config::{AccelerometerConfig, GyroConfig};

use crate::flight::{ArmingLocks, ConfigChange, Env, Flight, Order};
use crate::motor_override::{from_external, MotorOverride, UsbLink};
use crate::osd::{self, OsdTask};
use crate::pilot::PilotChange;
use crate::power::{Analog, Load, Power, PowerTasks};
use crate::rc_controls::{throttle_low, throttle_percent, StickCommand};
use crate::rc_modes::range_active;
use crate::sched::run::{GyroSync, SchedHooks, TaskTiming};
use crate::sched::{
    SchedIds, Scheduler, TaskAttr, TASK_PRIORITY_HIGH, TASK_PRIORITY_LOW, TASK_PRIORITY_LOWEST,
    TASK_PRIORITY_MEDIUM, TASK_PRIORITY_MEDIUM_HIGH, TASK_PRIORITY_REALTIME,
};
use crate::signals::{
    pinio_boxes, pinio_states, pinio_used, Sound, SoundQueue, BEEPER_GYRO_CALIBRATED, PINIO_COUNT,
};
use crate::telemetry::{Telemetry, CRSF_PERIOD_US};
use crate::vtx::{Report, Vtx, VtxRequest};

/// Zahl der Tasks in [`Fc::scheduler`].
pub const TASKS: usize = 16;

/// Task-Indizes in [`Fc::scheduler`], in der Reihenfolge der Aufgabe.
pub mod id {
    /// C: `TASK_SYSTEM`
    pub const SYSTEM: usize = 0;
    /// C: `TASK_SERIAL`
    pub const SERIAL: usize = 1;
    /// C: `TASK_BATTERY_ALERTS`
    pub const BATTERY_ALERTS: usize = 2;
    /// C: `TASK_GYRO`
    pub const GYRO: usize = 3;
    /// C: `TASK_FILTER`
    pub const FILTER: usize = 4;
    /// C: `TASK_PID`
    pub const PID: usize = 5;
    /// C: `TASK_ACCEL`
    pub const ACC: usize = 6;
    /// C: `TASK_ATTITUDE`
    pub const ATTITUDE: usize = 7;
    /// C: `TASK_RX`
    pub const RX: usize = 8;
    /// C: `TASK_BEEPER`
    pub const BEEPER: usize = 9;
    /// C: `TASK_PINIOBOX`
    pub const PINIOBOX: usize = 10;
    /// C: `TASK_BATTERY_VOLTAGE`
    pub const BATTERY_VOLTAGE: usize = 11;
    /// C: `TASK_BATTERY_CURRENT`
    pub const BATTERY_CURRENT: usize = 12;
    /// C: `TASK_TELEMETRY`
    pub const TELEMETRY: usize = 13;
    /// C: `TASK_OSD`
    pub const OSD: usize = 14;
    /// C: `TASK_VTXCTRL`
    pub const VTXCTRL: usize = 15;
}

/// C: src/main/scheduler/scheduler.h:27 (`TASK_PERIOD_HZ`).
const fn task_period_hz(hz: u32) -> i32 {
    (1_000_000 / hz) as i32
}

/// C: src/main/fc/tasks.c:125 (`RX_TASK_DECAY_SHIFT`).
const RX_TASK_DECAY_SHIFT: u32 = 6;
/// C: src/main/fc/tasks.c:127 (`RX_TASK_MARGIN`).
const RX_TASK_MARGIN: i32 = 1;
/// Höchstens so viele Empfängerbytes je Aufruf (Aufgabe).
const RX_BYTES_PER_CALL: usize = 256;
/// Gyro-Ausfall: so lange ohne neue Messwerte bis zum Notstopp (Aufgabe).
const GYRO_LOSS_US: i32 = 100_000;

/// Messwerte eines Gyrotakts. `acc`: nur gesetzt, wenn neu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// C: `gyroDev.gyroADCRaw`
    pub gyro: [i16; 3],
    /// C: `acc.accADC` Rohwert, nur bei neuer Probe
    pub acc: Option<[i16; 3]>,
}

/// Drehzahlen aus den Antworten der Motorregler.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotorSpeeds {
    /// C: `motorFrequencyHz`, gefiltert
    pub hz: [f32; 8],
    /// Zahl der Motoren
    pub count: u8,
    /// C: `getMinMotorFrequencyHz()`
    pub min_hz: f32,
    /// C: `getDshotRpmAverage()`
    pub average_rpm: f32,
    /// Alle Motoren antworten. C: `isDshotTelemetryActive()`
    pub all_active: bool,
}

/// Bildschirm und Uhr für [`FcHw::screen`]
pub type Screen<'a> = (&'a mut dyn Display, &'a dyn Fn() -> u32);

/// Was die Hauptschleife von der Hardware braucht.
pub trait FcHw: 'static {
    /// Neuester Messwert, `None`: seit dem letzten Aufruf keiner.
    /// C: gyroUpdate
    fn sample(&mut self) -> Option<Sample>;
    /// C: `gyroActiveDev()`
    fn gyro_sync(&self) -> GyroSync;
    /// Nächstes Byte des Empfängers mit Ankunftszeit.
    /// C: Empfangsinterrupt (z. B. crsf.c:162)
    fn rx_byte(&mut self) -> Option<(u8, u32)>;
    /// Ein Reglertakt ist fertig. C: writeMotors
    fn motors(&mut self, values: &[f32; 8]);
    /// Wertet die letzten Antworten der Motorregler aus; `None` ohne bidirektionales DShot.
    /// C: `updateDshotTelemetry` (dshot.c:264)
    fn motor_speeds(&mut self) -> Option<MotorSpeeds> {
        None
    }
    /// Meldungen der Motorregler für `MSP_MOTOR_TELEMETRY`; ohne Telemetrie bleibt alles 0.
    fn esc_views(&mut self, _out: &mut [EscView; 8]) {}
    /// Auftrag, den `Fc` nicht selbst erledigt (Töne, DShot-Befehle).
    fn order(&mut self, order: &Order);
    /// USB, MSP und Befehlszeile. C: taskHandleSerial
    fn serial(&mut self, view: &FlightView);
    /// Wartender Auftrag der App an die Motoren (`MSP_SET_MOTOR`, Befehl
    /// `motor`, CLI-Ende); holt ab und leert. Vorgabe `None`, damit
    /// bestehende Umsetzungen unverändert bleiben.
    /// C: die Zugriffe auf `motor_disarmed` (msp.c:3373, cli.c:4967)
    fn motor_override(&mut self) -> Option<MotorOverride> {
        None
    }
    /// Kanäle aus `MSP_SET_RAW_RC`; holt ab und leert. C: `rxMspFrameReceive` (src/main/rx/msp.c:61)
    fn msp_channels(&mut self) -> Option<[u16; 18]> {
        None
    }
    /// Seit dem letzten Aufruf geänderte Einstellungen und ihre Reichweite; holt ab und leert.
    fn config_change(&mut self) -> Option<(ConfigChange, &Config)> {
        None
    }
    /// Die App will den Beschleunigungssensor kalibrieren; holt ab und leert. C: `MSP_ACC_CALIBRATION` (msp.c:3822)
    fn acc_calibration(&mut self) -> bool {
        false
    }
    /// Nullpunkte und Trimmung des Beschleunigungssensors sind neu; bitte übernehmen und speichern.
    /// C: `performAccelerometerCalibration` mit `saveConfigAndNotify` (acceleration_init.c:479)
    fn acc_calibrated(&mut self, _zero: [i16; 3], _trims: [i16; 2]) {}
    /// Der Pilot hat Einstellungen geändert: mit [`PilotChange::copy`] übernehmen und bei `save` ohne Neustart speichern.
    fn pilot_changed(&mut self, _change: &PilotChange, _cfg: &Config) {}
    /// Sperren von App und Befehlszeile für die Scharfschaltung
    fn arming_locks(&self) -> ArmingLocks {
        ArmingLocks::default()
    }
    /// C: `usbVcpIsActive()` (tasks.c:146). Vorgabe `true`, damit
    /// bestehende Umsetzungen unverändert bleiben.
    fn usb_connected(&self) -> bool {
        true
    }
    /// Rohwerte für Akkuspannung und Strom. C: `adcGetValue`
    fn analog(&self) -> Analog {
        Analog::default()
    }
    /// Die App ist verbunden. C: `mspSerialIsConfiguratorActive()` (msp_serial.c:691)
    fn configurator_active(&self) -> bool {
        false
    }
    /// Schnittstelle des Videosenders nach [`crate::vtx::port_settings`]; `None`: keine offen.
    /// `write_all` darf hier nicht warten.
    fn vtx_port(&mut self) -> Option<&mut dyn Serial> {
        None
    }
    /// Schalter, Knüppel oder der Start haben Einstellungen des Videosenders geändert; mit `save`
    /// ohne Neustart speichern.
    fn vtx_changed(&mut self, _settings: &VtxSettingsConfig, _save: bool) {}
    /// Zustand des Videosenders für die App.
    fn vtx_report(&mut self, _report: &Report) {}
    /// Aufträge von App und Befehlszeile mit deren Einstellungen; holt ab und leert.
    fn vtx_request(&mut self) -> Option<(VtxRequest, &Config)> {
        None
    }
    /// Telemetrie über die Schnittstelle des Empfängers senden. C: `crsfRxSendTelemetryData` (crsf.c:647)
    fn send_telemetry(&mut self, _data: &[u8]) {}
    /// Bildschirm des OSD und die Uhr in µs; `None`: keiner gefunden oder abgeschaltet.
    fn screen(&mut self) -> Option<Screen<'_>> {
        None
    }
    /// Platz für den Zustand des OSD, nur einmal beim Start und nur mit Bildschirm gefragt.
    fn osd_task(&mut self, _cfg: &Config) -> Option<&'static mut OsdTask> {
        None
    }
    /// Temperatur des Prozessors in °C. C: `getCoreTemperatureCelsius`
    fn core_temperature(&self) -> i16 {
        0
    }
    /// Summer ein oder aus, nur bei Änderung. C: `BEEP_ON`/`BEEP_OFF` (sound_beeper.c)
    fn beep(&mut self, _on: bool) {}
    /// Schaltausgang `index`. C: `pinioSet` (pinio.c:81)
    fn pinio(&mut self, _index: usize, _on: bool) {}
    /// C: `micros()`
    fn micros(&self) -> u32;
    /// C: `millis()`
    fn millis(&self) -> u32;
    /// C: dshotStreamingCommandsAreEnabled
    fn dshot_ready(&mut self) -> bool;
}

/// Spiegel von `Flight`s privatem `rxState` (tasks.c:206). `Flight` hält den
/// Zustand selbst; der Kontext braucht ihn für die Prüffunktion
/// (`rxUpdateCheck`) und die Laufzeitschätzung je Zustand und führt ihn
/// darum parallel. Die Übergänge sind eindeutig: MODES und UPDATE folgen
/// fest, CHECK wechselt zu MODES genau dann, wenn
/// `signal.processing_required` beim Schritt stand (`rx_process.rs` bricht
/// ohne dieses Flag mit `false` ab und `Flight::rx_step` bleibt dann in
/// CHECK).
#[derive(Clone, Copy, PartialEq, Eq)]
enum RxState {
    /// C: `RX_STATE_CHECK`
    Check,
    /// C: `RX_STATE_MODES`
    Modes,
    /// C: `RX_STATE_UPDATE`
    Update,
}

/// Wünsche an den Scheduler, die der Kontext nicht selbst ausführen kann;
/// [`Fc::apply`] führt sie nach jedem Schritt aus.
#[derive(Default)]
struct Wish {
    /// C: `rescheduleTask(TASK_ATTITUDE, …)` aus `processRxModes` (core.c:1344).
    attitude_fast: Option<bool>,
    /// Töne für [`Fc::play_sounds`]
    sounds: SoundQueue,
    /// C: `firstArmingCalibrationWasStarted` (gyro.c)
    first_arm_calibration: bool,
    /// C: `accStartCalibration()` aus einer Knüppelkombination (rc_controls.c:318)
    acc_calibration: bool,
    /// C: `vtxIncrementBand()` und verwandte (rc_controls.c:402)
    vtx_step: Option<Step>,
}

/// Der Kontext der Hauptschleife: Flugregler, Sensoren und Hardware in
/// einer Struktur, die der Scheduler über [`SchedHooks`] antreibt.
pub struct Fc<H: FcHw> {
    /// C: der Flugregler aus T-970
    pub flight: Flight,
    /// C: `gyro_t` (T-230/T-970)
    pub gyro: Gyro,
    /// C: `acc_t`
    pub acc: Acceleration,
    /// C: die Hardware-Schicht darunter
    pub hw: H,
    pub cfg: Config,
    /// C: `accelerometerConfig()` als eigene Kopie für `accUpdate`.
    pub acc_cfg: AccelerometerConfig,
    /// C: `gyro.sampleLooptime` und `gyro.targetLooptime`
    looptimes_us: (u32, u32),
    /// C: `activePidLoopDenom` (gyro.c:96)
    pid_denom: u8,
    /// C: `pidUpdateCounter` (core.c:156)
    pid_update_counter: u8,
    /// C: `schedulerGetCycleTimeMultiplier()`
    cycle_time_multiplier: f32,
    /// Letzter Messwert-Zeitpunkt für die Gyro-Ausfallerkennung (Zusatz).
    last_sample_us: u32,
    /// Letzte Gyro-Rohprobe; C liest ohne neue Daten den letzten
    /// Registerwert erneut (`gyroUpdate` ohne neue Daten).
    last_gyro_raw: [i16; 3],
    /// Gyro-Ausfall erkannt (Zusatz).
    gyro_lost: bool,
    /// Neueste ACC-Rohprobe, die der ACC-Task noch nicht verarbeitet hat.
    acc_pending: Option<[i16; 3]>,
    /// Spiegel von `Flight`s `rxState` (s. [`RxState`]).
    rx_mirror: RxState,
    /// C: `rxStateDurationFractionUs` (tasks.c:222)
    rx_state_fraction_us: [i32; 3],
    /// C: `schedulerGetNextStateTime()` des laufenden Tasks
    anticipated_us: i32,
    /// Einstellungen des laufenden Tasks an seiner Zeitbuchführung
    timing: TaskTiming,
    /// C: Anforderung von `taskSystemLoad` an den Scheduler
    /// (`SchedHooks::take_system_load_request`).
    load_request: Option<u32>,
    /// C: `usbWasActive` in `checkUsbLinkLost` (tasks.c:144)
    usb_link: UsbLink,
    /// Wünsche an den Scheduler, s. [`Wish`].
    wish: Wish,
    /// C: Zustand aus battery.c
    pub power: Power,
    /// C: Zustand aus beeper.c
    beeper: Beeper,
    /// Zuletzt an die Hardware gemeldeter Summer
    beeper_on: bool,
    /// Flugmodi beim letzten Schritt, für `beeperConfirmationBeeps` (runtime_config.c:115)
    seen_flight_mode: u16,
    /// Gyro beim letzten Durchgang kalibriert, für `BEEPER_GYRO_CALIBRATED` (gyro.c:262)
    seen_gyro_ready: bool,
    /// C: `pinioBoxRuntimeConfig`
    pinio_boxes: [Option<u8>; PINIO_COUNT],
    telemetry: Telemetry,
    osd: Option<&'static mut OsdTask>,
    vtx: Option<Vtx>,
}

/// Verteilt einen Auftrag nach den Vorgaben: `AttitudeRate` wird als Wunsch
/// für [`Fc::apply`] gemerkt, `GyroDynLpf` und die Gyrokalibrierung gehen
/// direkt an den Gyro, alles Übrige an die Hardware.
fn route_order<H: FcHw>(gyro: &mut Gyro, hw: &mut H, wish: &mut Wish, order: Order) {
    if let Some(sound) = Sound::from_order(&order) {
        wish.sounds.push(sound);
    }
    match order {
        Order::AttitudeRate { fast } => wish.attitude_fast = Some(fast),
        Order::GyroDynLpf(throttle) => gyro.update_dyn_lpf(throttle),
        Order::GyroCalibration { first_arm } => {
            wish.first_arm_calibration |= first_arm;
            gyro.start_calibration(first_arm);
        }
        Order::Stick(StickCommand::CalibrateAcc) => wish.acc_calibration = true,
        Order::Stick(StickCommand::VtxBand(by)) => {
            wish.vtx_step = Some(if by > 0 { Step::BandUp } else { Step::BandDown });
        }
        Order::Stick(StickCommand::VtxChannel(by)) => {
            wish.vtx_step = Some(if by > 0 {
                Step::ChannelUp
            } else {
                Step::ChannelDown
            });
        }
        order => hw.order(&order),
    }
}

/// Die drei Gruppen, aus denen die Gyro-Filter entstehen.
fn gyro_filter_config(
    cfg: &Config,
) -> Option<(
    GyroConfig,
    bf_flight::dyn_notch::DynNotchConfig,
    bf_flight::rpm_filter::RpmFilterConfig,
)> {
    let bytes = |pgn| bf_config::pg::find(pgn).map(|i| cfg.bytes(i));
    Some((
        GyroConfig::from_bytes(bytes(10)?)?,
        bf_flight::dyn_notch::DynNotchConfig::from_bytes(bytes(554)?)?,
        bf_flight::rpm_filter::RpmFilterConfig::from_bytes(bytes(544)?)?,
    ))
}

impl<H: FcHw> Fc<H> {
    /// C: der Start wie `fc.boot` (init.c) mit den Sensoren aus T-230/T-970.
    /// `pid_looptime_us` ist die Regler-Taktzeit (`gyro.targetLooptime`),
    /// `pid_denom` der PID-Teiler (`activePidLoopDenom`). Die
    /// Gyro-Kalibrierung startet der Aufrufer wie in `bf-fw-stm32`
    /// (`gyroStartCalibration(false)` nach `gyroInit`), nicht hier.
    pub fn new(
        mut cfg: Config,
        gyro: Gyro,
        acc: Acceleration,
        acc_cfg: AccelerometerConfig,
        pid_denom: u8,
        pid_looptime_us: u32,
        mut hw: H,
    ) -> Self {
        let now_us = hw.micros();
        // 0 wäre in C ein Divisionsfehler in `taskGyroSample`; bf-fw-stm32
        // klemmt den Teiler daher auf 1 (sensors.rs).
        let pid_denom = if pid_denom == 0 { 1 } else { pid_denom };
        let canvas = hw.screen().map(|(screen, _)| screen.size());
        if let Some(size) = canvas {
            osd::fit_canvas(&mut cfg, size);
        }
        let pinio_boxes = pinio_boxes(&cfg);
        let power = Power::new(&cfg);
        let seen_gyro_ready = gyro.is_calibrated();
        let mut flight = Flight::new(&cfg, now_us, pid_looptime_us, sensor::GYRO | sensor::ACC);
        let osd = canvas.and_then(|_| hw.osd_task(&cfg));
        flight.sh.osd_running = osd.is_some();
        let telemetry = Telemetry::new(
            &cfg,
            &flight.receiver,
            &FlightData {
                features: flight.sh.features,
                sensors: flight.sh.sensors,
                battery: power.data(&cfg),
                ..Default::default()
            },
        );
        // C: src/main/fc/init.c:886, ohne Schnittstelle wird kein Gerät angemeldet.
        let mut wish = Wish::default();
        let vtx = if hw.vtx_port().is_some() {
            Vtx::new(&mut cfg)
        } else {
            None
        };
        let vtx = vtx.map(|(vtx, save)| {
            if save {
                // C: `saveConfigAndNotify` in `vtxInit` (vtx.c:122)
                hw.vtx_changed(cfg.get::<VtxSettingsConfig>(), true);
                wish.sounds.push(Sound::Confirmation(1));
            }
            hw.vtx_report(&vtx.report());
            vtx
        });
        Self {
            flight,
            gyro,
            acc,
            hw,
            cfg,
            acc_cfg,
            looptimes_us: (pid_looptime_us / u32::from(pid_denom), pid_looptime_us),
            pid_denom,
            pid_update_counter: 0,
            cycle_time_multiplier: 1.0,
            last_sample_us: now_us,
            last_gyro_raw: [0; 3],
            gyro_lost: false,
            acc_pending: None,
            rx_mirror: RxState::Check,
            rx_state_fraction_us: [0; 3],
            anticipated_us: 0,
            timing: TaskTiming::default(),
            load_request: None,
            usb_link: UsbLink::default(),
            wish,
            power,
            beeper: Beeper::new(),
            beeper_on: false,
            seen_flight_mode: 0,
            seen_gyro_ready,
            pinio_boxes,
            telemetry,
            osd,
            vtx,
        }
    }

    /// Task-Liste mit den Zeiten und Prioritäten aus tasks.c, Gyrotakt
    /// `gyro_period_us`.
    ///
    /// Freigabe wie `tasksInit` (tasks.c:568): nach `Scheduler::init` die
    /// Tasks SERIAL, GYRO, FILTER, PID, ACC, ATTITUDE und RX mit
    /// `set_enabled(id, true)` eintragen (SYSTEM trägt `init` selbst ein)
    /// und `enable_gyro()` aufrufen. BATTERY_ALERTS ist hier leer und nach
    /// tasks.c:595 nur mit Akku-Überwachung aktiv.
    ///
    /// Abweichung bei den Perioden: tasks.c:605-608 gibt FILTER und PID die
    /// Ziel-Taktzeit (`gyro.targetLooptime`), die Aufgabe legt für alle drei
    /// REALTIME-Tasks `gyro_period_us` fest; bei REALTIME-Tasks wirkt sich
    /// das nur auf die Statistik aus, angetrieben werden sie über die Hooks.
    pub fn scheduler(gyro_period_us: i32) -> Scheduler<Self, TASKS> {
        let attrs = [
            TaskAttr {
                name: "SYSTEM",
                sub_name: Some("LOAD"),
                check: None,
                run: Self::task_system,
                period_us: task_period_hz(10),
                static_priority: TASK_PRIORITY_MEDIUM_HIGH,
            },
            TaskAttr {
                name: "SERIAL",
                sub_name: None,
                check: None,
                run: Self::task_serial,
                period_us: task_period_hz(100),
                static_priority: TASK_PRIORITY_LOW,
            },
            TaskAttr {
                name: "BATTERY_ALERTS",
                sub_name: None,
                check: None,
                run: Self::task_battery_alerts,
                period_us: task_period_hz(5),
                static_priority: TASK_PRIORITY_MEDIUM,
            },
            TaskAttr {
                name: "GYRO",
                sub_name: None,
                check: None,
                run: Self::task_gyro,
                period_us: gyro_period_us,
                static_priority: TASK_PRIORITY_REALTIME,
            },
            TaskAttr {
                name: "FILTER",
                sub_name: None,
                check: None,
                run: Self::task_filter,
                period_us: gyro_period_us,
                static_priority: TASK_PRIORITY_REALTIME,
            },
            TaskAttr {
                name: "PID",
                sub_name: None,
                check: None,
                run: Self::task_pid,
                period_us: gyro_period_us,
                static_priority: TASK_PRIORITY_REALTIME,
            },
            TaskAttr {
                name: "ACC",
                sub_name: None,
                check: None,
                run: Self::task_acc,
                // C: tasks.c:614 `rescheduleTask(TASK_ACCEL,
                // TASK_PERIOD_HZ(acc.sampleRateHz))`. `Acceleration` gibt
                // ihre Abtastrate nicht heraus und `new` bekommt sie nicht
                // (offen); es gilt der tasks.c-Standard 1000 Hz, bis der
                // Aufrufer mit `reschedule` die Sensorate einstellt.
                period_us: task_period_hz(1000),
                static_priority: TASK_PRIORITY_MEDIUM,
            },
            TaskAttr {
                name: "ATTITUDE",
                sub_name: None,
                check: None,
                run: Self::task_attitude,
                period_us: task_period_hz(100),
                static_priority: TASK_PRIORITY_MEDIUM,
            },
            TaskAttr {
                name: "RX",
                sub_name: None,
                check: Some(Self::check_rx),
                run: Self::task_rx,
                period_us: task_period_hz(33),
                static_priority: TASK_PRIORITY_HIGH,
            },
            TaskAttr {
                name: "BEEPER",
                sub_name: None,
                check: None,
                run: Self::task_beeper,
                period_us: task_period_hz(100),
                static_priority: TASK_PRIORITY_LOW,
            },
            TaskAttr {
                name: "PINIOBOX",
                sub_name: None,
                check: None,
                run: Self::task_pinio,
                period_us: task_period_hz(20),
                static_priority: TASK_PRIORITY_LOWEST,
            },
            TaskAttr {
                name: "BATTERY_VOLTAGE",
                sub_name: None,
                check: None,
                run: Self::task_battery_voltage,
                period_us: task_period_hz(50),
                static_priority: TASK_PRIORITY_MEDIUM,
            },
            TaskAttr {
                name: "BATTERY_CURRENT",
                sub_name: None,
                check: None,
                run: Self::task_battery_current,
                period_us: task_period_hz(50),
                static_priority: TASK_PRIORITY_MEDIUM,
            },
            TaskAttr {
                name: "TELEMETRY",
                sub_name: None,
                check: None,
                run: Self::task_telemetry,
                // C: 250 Hz, für CRSF 500 Hz (tasks.c:703)
                period_us: CRSF_PERIOD_US,
                static_priority: TASK_PRIORITY_LOW,
            },
            TaskAttr {
                name: "OSD",
                sub_name: None,
                check: Some(Self::check_osd),
                run: Self::task_osd,
                // C: `OSD_FRAMERATE_DEFAULT_HZ`; die Firmware stellt `osd_framerate_hz` ein (tasks.c:717).
                period_us: task_period_hz(12),
                static_priority: TASK_PRIORITY_LOW,
            },
            TaskAttr {
                name: "VTXCTRL",
                sub_name: None,
                check: None,
                run: Self::task_vtx,
                // C: tasks.c:495
                period_us: task_period_hz(5),
                static_priority: TASK_PRIORITY_LOWEST,
            },
        ];
        Scheduler::new(
            attrs,
            SchedIds {
                gyro: id::GYRO,
                filter: id::FILTER,
                pid: id::PID,
                rx: id::RX,
                serial: id::SERIAL,
                osd: Some(id::OSD),
            },
        )
    }

    /// [`Fc::scheduler`] mit den Einstellungen aus `schedulerConfig`.
    ///
    /// `debugTask` bleibt auf der Vorgabe 0: Die Nummern in C zählen auch Tasks, die hier noch fehlen.
    pub fn configured_scheduler(&self, gyro_period_us: i32) -> Scheduler<Self, TASKS> {
        let mut sched = Self::scheduler(gyro_period_us);
        let cfg = self.cfg.get::<SchedulerConfig>();
        sched.set_config(cfg.rxRelaxDeterminism, cfg.osdRelaxDeterminism, 0);
        sched
    }

    /// Nach jedem `Scheduler::step`: gewünschte Änderungen am Scheduler
    /// ausführen.
    ///
    /// Nur `rescheduleTask` aus `processRxModes` läuft hier. Was der
    /// RX-Task an seiner eigenen Zeitbuchführung einstellt, übernimmt der
    /// Scheduler direkt nach dem Task (`SchedHooks::take_task_timing`).
    pub fn apply(&mut self, sched: &mut Scheduler<Self, TASKS>, clk: &impl Clock) {
        if let Some(fast) = self.wish.attitude_fast.take() {
            let period_us = if fast {
                // C: core.c:1344 `TASK_PERIOD_HZ(acc.sampleRateHz /
                // (float)imu_process_denom)`. Die Sensorate kennt der
                // Kontext nicht (offen, s. `scheduler`); er rechnet sie aus
                // der eingestellten ACC-Taskperiode zurück, die nach
                // tasks.c:614 genau `TASK_PERIOD_HZ(acc.sampleRateHz)` ist.
                // Die Rückrechnung verliert die Nachkommastellen des
                // ganzzahligen `TASK_PERIOD_HZ`: bei 3200 Hz (Periode 312 µs)
                // ergäben sich 624 µs statt der 625 µs aus core.c:1344.
                // Exakt wäre nur mit der Sensorate selbst (offen).
                let acc_period_us = sched
                    .attr(id::ACC)
                    .map_or(task_period_hz(1000), |attr| attr.period_us);
                let denom = f32::from(self.cfg.get::<ImuConfig>().imu_process_denom);
                let acc_hz = 1_000_000.0 / acc_period_us as f32;
                // Wie C: Division durch 0 ergibt hier 0, `reschedule`
                // klemmt dann auf `SCHEDULER_DELAY_LIMIT`.
                (1_000_000.0 / (acc_hz / denom)) as i32
            } else {
                // C: core.c:1347 `TASK_PERIOD_HZ(100)`.
                task_period_hz(100)
            };
            sched.reschedule(id::ATTITUDE, period_us, clk);
        }
    }

    /// Momentaufnahme für MSP/USB. Füllt jedes Feld von `FlightView`, das
    /// der Port hergibt; Akku und Strom bleiben 0 (nicht im Umfang), die
    /// Spannung kommt aus dem Einspeisepunkt `Flight::battery_voltage`.
    pub fn view(&self) -> FlightView {
        let sh = &self.flight.sh;
        let rx_cfg = self.cfg.get::<RxConfig>();
        let motor_cfg = self.cfg.get::<MotorConfig>();
        let channels = self.flight.receiver.channel_count();
        let mut rc_us = [0u16; 18];
        for (i, slot) in rc_us.iter_mut().enumerate() {
            if i >= channels {
                break;
            }
            // C: `rcNormToUs(rcGetChannel(i))` (rx.h:101) mit impliziter
            // Konvertierung zu uint16_t wie in msp.c.
            if let Some(&v) = sh.rc_data.get(i) {
                *slot = (rc_norm_to_us(v) as i32) as u16;
            }
        }
        let f3d = sh.has_feature(feature::F3D);
        let dshot = is_dshot(motor_cfg.dev_motorProtocol);
        let mut motors = [0u16; 8];
        for (i, slot) in motors.iter_mut().enumerate() {
            let Some(&v) = self.flight.mixer.motor.get(i) else {
                break;
            };
            // C: `motorConvertToExternal` (motor.c:270): DShot über
            // `dshotConvertToExternal` (dshot.c:104), PWM über
            // `(uint16_t)value` (pwm_output_hw.c:230; Rust sättigt statt
            // undefiniert zu überlaufen).
            *slot = if dshot {
                dshot_to_external(v, f3d)
            } else {
                v as u16
            };
        }
        let mut gyro_dps = [0i16; 3];
        for (i, slot) in gyro_dps.iter_mut().enumerate() {
            // C-COMPAT(F-136): `gyroRateDps` (gyro_init.c:836) liefert trotz des Namens Rohschritte.
            if let Some(&v) = self.gyro.filtered.get(i) {
                *slot = libm::rintf(v / self.gyro.scale()) as i16;
            }
        }
        FlightView {
            motor_count: self.flight.mixer.rt.motor_count as u8,
            esc: Default::default(),
            attitude: sh.attitude,
            quaternion: {
                let q = &self.flight.attitude.imu.q;
                [q.w, q.x, q.y, q.z]
            },
            rc_us,
            channels: channels as u8,
            motors,
            acc: [self.acc.adc.x, self.acc.adc.y, self.acc.adc.z],
            gyro_dps,
            cells: self.power.battery.cell_count,
            vbat: self.power.voltage.display,
            amperage: self.power.current.amperage,
            mah: self.power.current.mah,
            rssi: self.flight.link.rssi(rx_cfg),
            battery_state: self.power.battery.state as u8,
            flight_modes: sh.flight_mode,
            boxes: sh.boxes.0,
            armed: sh.armed(),
            arming_disable: sh.arming_disabled,
        }
    }

    /// Notstopp von aussen (MSP, CLI, Gyro-Ausfall): entschärft sofort und
    /// gibt die Ruhewerte aus. C: `updateArmingStatus` sieht Sperren von
    /// aussen, z. B. MSP und CLI — die Sperre selbst setzt der Aufrufer
    /// (der Gyro-Ausfall in [`Fc::task_gyro`] setzt `disable::NO_GYRO`).
    pub fn emergency_stop(&mut self) {
        let rest = *self.flight.emergency_stop();
        self.hw.motors(&rest);
    }

    /// Umgebung eines Schritts. `now_ms` kommt immer aus `hw.millis()`, nie
    /// aus `now_us` (eigene Uhr, s. `Env`).
    fn env(&mut self, now_us: u32) -> Env {
        Env {
            now_us,
            now_ms: self.hw.millis(),
            rssi_adc: None,
            gyro_calibrating: !self.gyro.is_calibrated(),
            acc_calibrating: !self.acc.is_calibrated_now(),
            dshot_ready: self.hw.dshot_ready(),
            configurator: self.hw.configurator_active(),
        }
    }

    /// Liest höchstens `RX_BYTES_PER_CALL` Bytes des Empfängers in
    /// `Flight`. C empfängt interruptgesteuert (z. B. crsf.c:162); hier
    /// pollt der Kontext in `rx_frame_check` und in der Prüffunktion.
    fn feed_rx_bytes(&mut self) {
        for _ in 0..RX_BYTES_PER_CALL {
            let Some((b, at_us)) = self.hw.rx_byte() else {
                break;
            };
            self.flight.rx_byte(at_us, b);
        }
    }

    /// C: src/main/fc/core.c:1560 (`taskGyroSample`) plus Gyro-Ausfall
    /// (Zusatz, s. u.).
    fn task_gyro(&mut self, now_us: u32) {
        match self.hw.sample() {
            Some(sample) => {
                self.last_sample_us = now_us;
                self.last_gyro_raw = sample.gyro;
                let _ = self.gyro.update(sample.gyro);
                if let Some(acc) = sample.acc {
                    self.acc_pending = Some(acc);
                }
                if self.gyro_lost {
                    self.gyro_lost = false;
                    self.flight.sh.set_arming_disabled(disable::NO_GYRO, false);
                }
            }
            None => {
                // C: `gyroUpdate` ohne neue Daten rechnet mit dem letzten
                // Registerwert weiter; der Zähler läuft trotzdem.
                let last = self.last_gyro_raw;
                let _ = self.gyro.update(last);
            }
        }
        // Zusatz (in C nicht vorhanden): Ein Gyro, der 100 ms lang keine
        // neuen Messwerte liefert, lässt den Regler auf eingefrorenen Werten
        // fliegen — der Notstopp entschärft und sperrt über das vorhandene
        // Bit, das zum Gyro passt, bis wieder Werte kommen.
        if !self.gyro_lost && now_us.wrapping_sub(self.last_sample_us) as i32 >= GYRO_LOSS_US {
            self.gyro_lost = true;
            self.flight.sh.set_arming_disabled(disable::NO_GYRO, true);
            let rest = *self.flight.emergency_stop();
            self.hw.motors(&rest);
        }
        // C: core.c:1564-1567
        if self.pid_update_counter.is_multiple_of(self.pid_denom) {
            self.pid_update_counter = 0;
        }
        self.pid_update_counter = self.pid_update_counter.wrapping_add(1);
    }

    /// C: src/main/fc/core.c:1587 (`taskFiltering`)
    fn task_filter(&mut self, now_us: u32) {
        let speeds = self.hw.motor_speeds();
        let sh = &mut self.flight.sh;
        sh.dshot_telemetry_missing = speeds.is_some_and(|s| !s.all_active);
        if let Some(s) = &speeds {
            sh.min_motor_hz = s.min_hz;
            sh.motor_rpm_average = s.average_rpm;
        }
        let motors = MotorRpm {
            telemetry: speeds.is_some(),
            hz: speeds
                .as_ref()
                .and_then(|s| s.hz.get(..usize::from(s.count)))
                .unwrap_or(&[]),
            cycle_time_multiplier: self.cycle_time_multiplier,
        };
        // C: `calculateThrottlePercentAbs()` (dyn_notch_filter.c:419).
        let throttle = throttle_percent(
            &self.flight.sh,
            self.cfg.get::<RxConfig>(),
            self.cfg.get::<Flight3DConfig>(),
        )
        .unsigned_abs();
        self.gyro.filter(now_us, &motors, throttle);
    }

    /// C: src/main/fc/core.c:1598 (`taskMainPidLoop`): ein Reglertakt mit
    /// dem gefilterten Gyro (`gyroADCf`), danach die Motorwerte.
    fn task_pid(&mut self, now_us: u32) {
        let env = self.env(now_us);
        let gyro = self.gyro.filtered;
        let cfg = &self.cfg;
        let flight = &mut self.flight;
        let gyro_state = &mut self.gyro;
        let hw = &mut self.hw;
        let wish = &mut self.wish;
        let mut emit = |order: Order| route_order(&mut *gyro_state, &mut *hw, &mut *wish, order);
        let motors = *flight.pid_step(cfg, &env, gyro, &mut emit);
        hw.motors(&motors);
    }

    /// C: src/main/fc/tasks.c (`taskUpdateAccelerometer`): verarbeitet die
    /// neueste ACC-Rohprobe, die der Gyrotakt abgelegt hat. Wie in C liest
    /// der Task die Sensorrate; ohne neue Probe tut er nichts.
    fn task_acc(&mut self, _now_us: u32) {
        if let Some(raw) = self.acc_pending.take() {
            if core::mem::take(&mut self.wish.acc_calibration) {
                self.acc.start_calibration();
            }
            if self.acc.update(raw, &mut self.acc_cfg) == AccEvent::Save {
                self.hw
                    .acc_calibrated(self.acc_cfg.zero, self.acc_cfg.trims);
                // C: `beeperConfirmationBeeps(1)` in `saveConfigAndNotify` (config.c:855)
                self.wish.sounds.push(Sound::Confirmation(1));
            }
        }
    }

    /// C: src/main/flight/imu.c:910 (`imuUpdateAttitude`) mit dem
    /// heruntergeteilten Gyro (`gyroGetFilteredDownsampled`).
    fn task_attitude(&mut self, now_us: u32) {
        let env = self.env(now_us);
        let gyro_avg = self.gyro.imu;
        let acc = AccInput {
            adc: [self.acc.adc.x, self.acc.adc.y, self.acc.adc.z],
            magnitude: self.acc.magnitude,
            updated_once: self.acc.updated_once,
        };
        self.flight.attitude_step(&env, gyro_avg, &acc);
    }

    /// C: src/main/fc/tasks.c (`taskHandleSerial`) mit `checkUsbLinkLost`
    /// (tasks.c:143) und den `motor_disarmed`-Zugriffe aus msp.c:3367
    /// (`MSP_SET_MOTOR`) und cli.c:4927 (`cliMotor`).
    fn task_serial(&mut self, _now_us: u32) {
        let mut view = self.view();
        self.hw.esc_views(&mut view.esc);
        self.hw.serial(&view);
        self.take_config_change();
        self.take_vtx_request();
        self.take_arming_locks();
        if let Some(channels) = self.hw.msp_channels() {
            self.flight.msp_frame(&channels);
        }
        if self.hw.acc_calibration() && !self.flight.sh.armed() {
            self.acc.start_calibration();
        }
        let connected = self.hw.usb_connected();
        // C verwirft in `checkUsbLinkLost` die übrig gebliebenen
        // Eingangsdaten, damit ein wartender MSP_SET_MOTOR die Motoren
        // nach dem Abriss nicht wieder startet (tasks.c:150-155); hier
        // wird ein wartender `Set`-Auftrag bei getrennter Verbindung
        // verworfen und stattdessen zurückgesetzt.
        match self.hw.motor_override() {
            Some(MotorOverride::Set(slots)) if connected => self.apply_motor_set(&slots),
            Some(_) => self.reset_disarmed_motors(),
            None => {}
        }
        // C prüft `checkUsbLinkLost` vor der MSP-Verarbeitung
        // (tasks.c:181); die Reihenfolge ist hier umgekehrt (gewollt),
        // damit ein letzter Rahmen den Schutz nicht überschreibt.
        if self.usb_link.lost(connected)
            && !self.flight.sh.armed()
            && self.flight.mixer.motors_running(&self.flight.sh)
        {
            self.reset_disarmed_motors();
        }
    }

    /// Übernimmt Einstellungen, die die App geändert oder gespeichert hat. C liest sie ohnehin direkt aus dem
    /// gemeinsamen Speicher; hier hat der Regler eine eigene Kopie.
    #[inline(never)]
    fn take_config_change(&mut self) {
        let Some((change, cfg)) = self.hw.config_change() else {
            return;
        };
        let old_battery_profile = self.cfg.get::<SystemConfig>().activeBatteryProfile;
        self.cfg.copy_from(cfg);
        let acc = self.cfg.get::<PgAccelerometerConfig>();
        self.acc_cfg.zero = [
            acc.accZero_values_roll,
            acc.accZero_values_pitch,
            acc.accZero_values_yaw,
        ];
        self.acc_cfg.trims = [
            acc.accelerometerTrims_values_roll,
            acc.accelerometerTrims_values_pitch,
        ];
        self.flight.apply_config(&self.cfg, change);
        self.osd_changed();
        if self.cfg.get::<SystemConfig>().activeBatteryProfile != old_battery_profile {
            self.power.profile_changed(&self.cfg, old_battery_profile);
            self.share_power();
        }
        if change >= ConfigChange::Full {
            // Das Speichern hält alles eine Weile an; das ist kein Verbindungsverlust.
            // C: `resumeRxSignal` in `readEEPROM` (config.c:790)
            let now_ms = self.hw.millis();
            self.flight.failsafe.resume(now_ms);
        }
        if change == ConfigChange::Filters && !self.flight.sh.armed() {
            if let Some((gyro, notch, rpm)) = gyro_filter_config(&self.cfg) {
                let (sample_us, target_us) = self.looptimes_us;
                self.gyro
                    .init_filters(&gyro, &notch, &rpm, sample_us, target_us);
            }
        }
    }

    /// Ein Videosender ist eingerichtet, der Task muss laufen. C: tasks.c:747
    pub fn vtx_used(&self) -> bool {
        self.vtx.is_some()
    }

    /// C: src/main/io/vtx.c:253 (`vtxUpdate`)
    fn task_vtx(&mut self, now_us: u32) {
        if self.hw.arming_locks().cli {
            return;
        }
        let now_ms = self.hw.millis();
        let sh = &self.flight.sh;
        let state = VtxState {
            armed: sh.armed(),
            ever_armed: sh.arming_flags & arming::WAS_EVER_ARMED != 0,
            failsafe: sh.failsafe_active,
            pit_switch: sh.box_active(BoxId::VtxPitMode),
        };
        let disabled = sh.box_active(BoxId::VtxControlDisable);
        let (Some(vtx), Some(port)) = (&mut self.vtx, self.hw.vtx_port()) else {
            return;
        };
        vtx.update(&self.cfg, &state, disabled, (now_us, now_ms), port);
        let report = vtx.report();
        self.hw.vtx_report(&report);
    }

    /// Was App und Befehlszeile in C direkt am Gerät und an den Einstellungen tun.
    #[inline(never)]
    fn take_vtx_request(&mut self) {
        let Some((request, app)) = self.hw.vtx_request() else {
            return;
        };
        if request.sync_settings {
            *self.cfg.get_mut::<VtxSettingsConfig>() = *app.get::<VtxSettingsConfig>();
            *self.cfg.get_mut::<VtxConfig>() = *app.get::<VtxConfig>();
        }
        let Some(vtx) = &mut self.vtx else {
            return;
        };
        if request.reload_table {
            vtx.reload_table(&self.cfg);
        }
        if let Some(on) = request.pit_mode {
            vtx.set_pit_mode(on);
        }
        let report = vtx.report();
        self.hw.vtx_report(&report);
    }

    /// Knüppelbefehl und Schalter. C: `processRcStickPositions` und `vtxUpdateActivatedChannel`
    /// (core.c:1400); beides nur mit angemeldetem Gerät.
    #[inline(never)]
    fn vtx_inputs(&mut self, modes_ran: bool) {
        let step = self.wish.vtx_step.take();
        let Some(vtx) = &mut self.vtx else {
            return;
        };
        let before = *self.cfg.get::<VtxSettingsConfig>();
        let armed = self.flight.sh.armed();
        if let Some(step) = step {
            vtx.step(&mut self.cfg, armed, step);
        }
        if modes_ran {
            let sh = &self.flight.sh;
            vtx.apply_switches(&mut self.cfg, armed, &|aux, start, end| {
                range_active(
                    sh,
                    &ModeActivationConditions {
                        modeId: 0,
                        auxChannelIndex: aux,
                        range_startStep: start,
                        range_endStep: end,
                        modeLogic: 0,
                        linkedTo: 0,
                    },
                )
            });
        }
        let after = self.cfg.get::<VtxSettingsConfig>();
        if (before.band, before.channel, before.power) != (after.band, after.channel, after.power) {
            self.hw.vtx_changed(after, false);
        }
    }

    /// In C setzen App und Befehlszeile die Sperren direkt.
    fn take_arming_locks(&mut self) {
        let now_us = self.hw.micros();
        let locks = self.hw.arming_locks();
        let Self {
            flight,
            cfg,
            gyro,
            hw,
            wish,
            ..
        } = self;
        let mut emit = |order: Order| route_order(gyro, hw, wish, order);
        flight.set_arming_locks(cfg, now_us, locks, &mut emit);
        self.play_sounds();
    }

    /// Was der Pilot geändert hat, an Sensoren, Akku und App weitergeben.
    #[inline(never)]
    fn pilot_changed(&mut self, change: &PilotChange) {
        if change.trims {
            let acc = self.cfg.get::<PgAccelerometerConfig>();
            self.acc_cfg.trims = [
                acc.accelerometerTrims_values_roll,
                acc.accelerometerTrims_values_pitch,
            ];
        }
        if let Some(old) = change.old_battery_profile {
            self.power.profile_changed(&self.cfg, old);
            self.share_power();
        }
        self.osd_changed();
        self.hw.pilot_changed(change, &self.cfg);
    }

    /// C: `mixerResetDisarmedMotors` (mixer_init.c:503): alle acht
    /// Motoren auf den Disarm-Wert.
    fn reset_disarmed_motors(&mut self) {
        let disarm = self.flight.mixer.rt.ends.disarm;
        for slot in self.flight.mixer.motor_disarmed.iter_mut() {
            *slot = disarm;
        }
    }

    /// `MSP_SET_MOTOR` (msp.c:3373) und `cliMotor` (cli.c:4967): die
    /// externen Werte je Motor unter der Motorzahl wie
    /// `motorConvertFromExternal` (motor.c:265) umrechnen und in
    /// `motor_disarmed` schreiben. Scharf werden die Werte wie in C
    /// gespeichert, aber erst unscharf ausgegeben (`apply_mix`).
    fn apply_motor_set(&mut self, slots: &[Option<u16>; 8]) {
        let dshot = is_dshot(self.cfg.get::<MotorConfig>().dev_motorProtocol);
        let f3d = self.flight.sh.has_feature(feature::F3D);
        for i in 0..self.flight.mixer.rt.motor_count {
            let (Some(Some(us)), Some(disarmed)) =
                (slots.get(i), self.flight.mixer.motor_disarmed.get_mut(i))
            else {
                continue;
            };
            *disarmed = from_external(*us, dshot, f3d);
        }
    }

    /// C: src/main/scheduler/scheduler.c:200 (`taskSystemLoad`) als
    /// Anforderung an den Scheduler; `step` führt sie direkt nach dem Task
    /// aus.
    fn task_system(&mut self, now_us: u32) {
        self.load_request = Some(now_us);
    }

    /// Umgebung für `bf_io::beeper`.
    fn beeper_state(&self) -> (FlightData, BeeperState) {
        let sh = &self.flight.sh;
        let data = FlightData {
            boxes: sh.boxes.0,
            features: sh.features,
            battery: BatteryData {
                state: self.power.battery.state as u8,
                ..Default::default()
            },
            ..Default::default()
        };
        let state = BeeperState {
            usb_active: self.hw.usb_connected(),
            configurator_active: self.hw.configurator_active(),
            motors_running: self.flight.mixer.motors_running(sh),
            failsafe_monitoring: self.flight.failsafe.is_monitoring(),
            failsafe_receiving: self.flight.failsafe.is_receiving(),
            trying_to_arm: self.flight.arm.trying_to_arm(),
            last_disarm_us: self.flight.arm.last_disarm_us,
        };
        (data, state)
    }

    /// Töne des letzten Schritts an den Summer geben. C ruft `beeper()` mitten im Schritt; hörbar wird es auch dort erst
    /// mit dem nächsten `beeperUpdate`.
    fn play_sounds(&mut self) {
        let queue = self.wish.sounds.take();
        // C: failsafe.c:581 und core.c:1054
        let steady = core::mem::take(&mut self.flight.sh.beeper);
        let mode = self.flight.sh.flight_mode;
        let changed = core::mem::replace(&mut self.seen_flight_mode, mode) != mode;
        if queue.iter().all(Option::is_none) && steady == 0 && !changed {
            return;
        }
        let (data, state) = self.beeper_state();
        let cfg = self.cfg.get::<BeeperConfig>();
        for sound in queue.into_iter().flatten() {
            match sound {
                Sound::Silence => self.beeper.silence(),
                Sound::Mode(mode) => self.beeper.play(mode, cfg, &data, &state),
                Sound::Confirmation(count) => {
                    self.beeper.confirmation(count, cfg, &data, &state);
                }
                Sound::Warning(count) => self.beeper.warning(count, cfg, &data, &state),
            }
        }
        if steady != 0 {
            self.beeper.play(steady, cfg, &data, &state);
        }
        if changed {
            // C: runtime_config.c:115 und 129
            self.beeper.confirmation(1, cfg, &data, &state);
        }
        self.write_beeper();
    }

    fn write_beeper(&mut self) {
        let on = self.beeper.is_on();
        if on != self.beeper_on {
            self.beeper_on = on;
            self.hw.beep(on);
        }
    }

    /// C: src/main/io/beeper.c:425 (`beeperUpdate`)
    fn task_beeper(&mut self, now_us: u32) {
        // C: gyro.c:261, dort im Takt des Gyros statt hier mit 100 Hz
        let ready = self.gyro.is_calibrated();
        if ready && !core::mem::replace(&mut self.seen_gyro_ready, ready) {
            let blocked = self.flight.sh.arming_disabled & !disable::CALIBRATING;
            if !self.wish.first_arm_calibration || blocked == 0 {
                self.wish.sounds.push(Sound::Mode(BEEPER_GYRO_CALIBRATED));
            }
        }
        self.seen_gyro_ready = ready;
        self.play_sounds();
        let (data, state) = self.beeper_state();
        let cfg = self.cfg.get::<BeeperConfig>();
        let out = self.beeper.update(now_us, cfg, &data, &state);
        if let Some(osd) = &mut self.osd {
            osd.visual_beeper |= out.visual_beep;
            if out.dshot_beacon {
                osd.beacon_us = now_us;
            }
        }
        if out.dshot_beacon {
            self.hw.order(&Order::DshotBeacon {
                tone: cfg.dshotBeaconTone,
            });
        }
        self.write_beeper();
    }

    /// C: src/main/io/piniobox.c:58 (`pinioBoxUpdate`)
    fn task_pinio(&mut self, _now_us: u32) {
        let states = pinio_states(&self.pinio_boxes, &self.flight.sh);
        for (index, state) in states.into_iter().enumerate() {
            if let Some(on) = state {
                self.hw.pinio(index, on);
            }
        }
    }

    /// Ob der Task PINIOBOX gebraucht wird. C: src/main/io/piniobox.c:69 (`pinioBoxTaskControl`)
    pub fn pinio_used(&self) -> bool {
        pinio_used(&self.cfg)
    }

    /// C: src/main/fc/tasks.c:187 (`taskBatteryAlerts`)
    fn task_battery_alerts(&mut self, now_us: u32) {
        let now_ms = self.hw.millis();
        let armed = self.flight.sh.armed();
        let (sound, connected) = self.power.alerts(&self.cfg, armed, now_us, now_ms);
        if connected {
            // C: `mixerResetRpmLimiter` in `batteryUpdatePresence`
            let kv = self.cfg.get::<MotorConfig>().kv;
            let voltage = self.power.voltage.display;
            let cells = self.power.battery.cell_count;
            let Self {
                flight,
                cfg,
                gyro,
                hw,
                wish,
                ..
            } = &mut *self;
            let mut emit = |order: Order| route_order(gyro, hw, wish, order);
            if flight.pid_profile_for_cells(cfg, cells, &mut emit) {
                self.timing.ignore_exec_time |= core::mem::take(&mut self.flight.slow_step);
                self.pilot_changed(&PilotChange::default());
                self.play_sounds();
            }
            self.flight.mixer.rt.reset_rpm_limiter(kv, voltage);
        }
        self.share_power();
        if let Some(sound) = sound {
            self.wish.sounds.push(sound);
            self.play_sounds();
        }
    }

    /// C: src/main/sensors/battery.c:148 (`batteryUpdateVoltage`)
    fn task_battery_voltage(&mut self, _now_us: u32) {
        let now_ms = self.hw.millis();
        self.power
            .update_voltage(&self.cfg, self.hw.analog(), now_ms);
        self.share_power();
    }

    /// C: src/main/sensors/battery.c:511 (`batteryUpdateCurrentMeter`)
    fn task_battery_current(&mut self, now_us: u32) {
        let sh = &self.flight.sh;
        let low = throttle_low(
            sh,
            self.cfg.get::<RxConfig>(),
            self.cfg.get::<Flight3DConfig>(),
        );
        let load = Load {
            armed: sh.armed(),
            low_and_stop: low && sh.has_feature(feature::MOTOR_STOP),
            throttle: self.flight.mixer.throttle_out,
        };
        self.power
            .update_current(&self.cfg, self.hw.analog(), load, now_us);
    }

    /// C: src/main/fc/tasks.c:370 (`taskTelemetry`)
    fn task_telemetry(&mut self, now_us: u32) {
        if self.hw.arming_locks().cli {
            return;
        }
        if let Some(frame) = self.telemetry.take_waiting() {
            self.hw.send_telemetry(frame.as_slice());
        }
        let data = self.telemetry_data();
        self.telemetry
            .prepare(now_us, &self.cfg, &mut self.flight.receiver, &data);
    }

    /// Flugzustand für die Telemetrie. Barometer, Magnetometer und GPS sind noch nicht angeschlossen und fehlen in `sensors`.
    fn telemetry_data(&self) -> FlightData {
        let sh = &self.flight.sh;
        FlightData {
            boxes: sh.boxes.0,
            features: sh.features,
            sensors: sh.sensors,
            arming_disable_flags: sh.arming_disabled,
            battery: self.power.data(&self.cfg),
            attitude: sh.attitude,
            flight_mode_flags: sh.flight_mode,
            arming_flags: sh.arming_flags,
            failsafe_active: u8::from(sh.failsafe_active),
            airmode: u8::from(sh.airmode),
            ..Default::default()
        }
    }

    /// Das OSD hat einen Bildschirm, der Task muss laufen.
    pub fn osd_used(&self) -> bool {
        self.osd.is_some()
    }

    /// Die App oder der Pilot hat Einstellungen geändert. C: `osdAnalyzeActiveElements` nach `MSP_SET_OSD_CONFIG`
    fn osd_changed(&mut self) {
        if let Some(osd) = &mut self.osd {
            osd.changed = true;
        }
    }

    /// C: src/main/osd/osd.c:1403 (`osdUpdateCheck`)
    fn check_osd(&mut self, now_us: u32, _delta_us: i32) -> bool {
        match (&mut self.osd, self.hw.screen()) {
            (Some(osd), Some((screen, _))) => osd.due(screen, &self.cfg, now_us),
            _ => false,
        }
    }

    /// C: src/main/osd/osd.c:1435 (`osdUpdate`)
    fn task_osd(&mut self, now_us: u32) {
        if self.hw.screen().is_some() && self.osd.as_ref().is_some_and(|osd| osd.starts_frame()) {
            self.fill_osd();
        }
        let (Some(osd), Some((screen, micros))) = (&mut self.osd, self.hw.screen()) else {
            return;
        };
        let plan = osd.step(screen, &self.cfg, now_us, micros);
        self.timing.ignore_exec_rate |= plan.ignore_rate;
        self.timing.ignore_exec_time |= plan.ignore_time;
        if plan.next_us.is_some() {
            self.timing.next_state_time = plan.next_us;
        }
    }

    /// Sammelt die Werte für das nächste Bild.
    #[inline(never)]
    fn fill_osd(&mut self) {
        let data = self.telemetry_data();
        let mut views = [EscView::default(); 8];
        self.hw.esc_views(&mut views);
        let core_temperature = self.hw.core_temperature();
        let Self {
            osd: Some(osd),
            flight,
            cfg,
            power,
            acc,
            ..
        } = self
        else {
            return;
        };
        let (sh, link, rx) = (&flight.sh, &flight.link, cfg.get::<RxConfig>());
        let system = cfg.get::<SystemConfig>();
        let f3d = cfg.get::<Flight3DConfig>();
        let motor_cfg = cfg.get::<MotorConfig>();
        let pid = cfg.get_at::<PidProfiles>(usize::from(system.pidProfileIndex));
        let rates = cfg.get_at::<ControlRateProfiles>(usize::from(system.activeRateProfile));
        let battery = cfg.get_at::<BatteryProfiles>(usize::from(system.activeBatteryProfile));
        let stats = cfg.get::<StatsConfig>();
        let motor_count = flight.mixer.rt.motor_count as u8;
        osd.data = FlightData {
            rc_data: sh.rc_data,
            rc_command: sh.rc_command,
            acc_adc: [acc.adc.x, acc.adc.y, acc.adc.z],
            acc_1g_rec: acc.acc_1g_rec,
            rssi: link.rssi(rx),
            throttle_low: u8::from(throttle_low(sh, rx, f3d)),
            motor_count,
            channel_count: flight.receiver.channel_count() as u8,
            ..data
        };
        let mut adjustment_name = [0; 28];
        if let Some(name) = flight.adjustments.osd_name() {
            // Die letzte Null bleibt stehen.
            for (to, from) in adjustment_name.iter_mut().take(27).zip(name.bytes()) {
                *to = from;
            }
        }
        let poles = f32::from(motor_cfg.motorPoleCount);
        let bat = cfg.get::<BatteryConfig>();
        osd.values = Values {
            total_flights: stats.stats_total_flights,
            adjustment_value: flight.adjustments.osd_value(),
            log_number: -1,
            beacon_time_us: osd.beacon_us,
            wh_drawn: power.battery.watt_hours,
            earth_up: flight.attitude.imu.r_mat.m[2],
            motor: flight.mixer.motor,
            motor_low: flight.mixer.rt.ends.low,
            motor_high: flight.mixer.rt.ends.high,
            motor_disarmed: flight.mixer.rt.ends.disarm,
            dshot: views.map(|esc| DshotValues {
                rpm: esc.rpm as f32,
                current: i32::from(esc.current),
                erpm: (esc.rpm as f32 * poles / 200.0) as i16,
                temperature: esc.temperature,
                active: u8::from(esc.invalid_percent < 10_000),
                has_temperature: u8::from(esc.temperature != 0),
                ..Default::default()
            }),
            rssi_dbm: link.rssi_dbm(),
            rsnr: link.rsnr(),
            core_temperature,
            pitch_trim: cfg
                .get::<PgAccelerometerConfig>()
                .accelerometerTrims_values_pitch,
            link_quality: link.link_quality(),
            link_quality_percent: link.link_quality_percent(),
            uplink_mw: link.uplink_mw,
            vbat_full_cell: battery.vbatfullcellvoltage,
            antenna: link.antenna as i8,
            throttle_percent: throttle_percent(sh, rx, f3d),
            link_source: link.lq_source as u8,
            rf_mode: link.rf_mode,
            osd_profile: cfg.get::<OsdConfig>().osdProfileIndex,
            pid_profile: system.pidProfileIndex,
            rate_profile: system.activeRateProfile,
            battery_profile: system.activeBatteryProfile,
            dshot_enabled: u8::from(
                motor_cfg.dev_useDshotTelemetry != 0 && is_dshot(motor_cfg.dev_motorProtocol),
            ),
            motors_running: u8::from(flight.mixer.motors_running(sh)),
            anti_gravity: u8::from(
                flight.pid.rt.anti_gravity_throttle_d > flight.pid.rt.anti_gravity_osd_cutoff,
            ),
            crash_flip: u8::from(sh.crash_flip),
            upright: u8::from(flight.attitude.is_upright(sh)),
            small_angle: cfg.get::<ImuConfig>().small_angle,
            launch_control: u8::from(sh.launch_control),
            launch_throttle: pid.launchControlThrottlePercent,
            trying_to_arm: u8::from(flight.arm.trying_to_arm()),
            // C: src/main/sensors/battery.c:659 (`hasUsedMAh`)
            used_mah: u8::from(
                bat.isBatteryContinueEnabled != 0
                    && sh.arming_flags == 0
                    && data.battery.state == 0
                    && data.battery.average_cell_voltage() < battery.vbatfullcellvoltage
                    && stats.stats_mah_used > 0,
            ),
            pid_name: pid.profileName,
            rate_name: rates.profileName,
            battery_name: battery.profileName,
            adjustment_name,
            ..Default::default()
        };
        osd.vtx = self
            .vtx
            .as_ref()
            .map_or_else(Default::default, |vtx| vtx.shown(cfg));
        osd.totals = Totals {
            time_s: stats.stats_total_time_s,
            distance_m: stats.stats_total_dist_m,
            dshot_rpm: sh.motor_rpm_average,
            acc_magnitude: acc.magnitude,
            esc_max_temp: views.map(|esc| esc.temperature),
            ..Default::default()
        };
    }

    /// Die Telemetrie ist eingerichtet, der Task muss laufen.
    pub fn telemetry_used(&self) -> bool {
        self.telemetry.used()
    }

    /// Werte, die C im Regler direkt liest: `getBatteryVoltage`, `getBatterySagCellVoltage`, `getLowVoltageCutoff`.
    fn share_power(&mut self) {
        let Power {
            voltage, battery, ..
        } = &self.power;
        self.flight.battery_voltage = voltage.display;
        self.flight.sh.sag_cell_voltage = battery.sag_cell(voltage);
        self.flight.sh.low_voltage_cutoff = battery.cutoff;
    }

    /// Welche Akku-Tasks laufen. C: `tasksInit` (tasks.c:582)
    pub fn power_tasks(&self) -> PowerTasks {
        self.power.tasks(&self.cfg, self.flight.sh.features)
    }

    /// C: src/main/fc/tasks.c:219 (`taskUpdateRxMain`): genau ein Zustand
    /// je Aufruf, dazu die Laufzeitschätzung je Zustand. Was der Kontext am
    /// Scheduler nicht selbst setzen kann, merkt er als Wunsch für
    /// [`Fc::apply`].
    fn task_rx(&mut self, now_us: u32) {
        let old = self.rx_mirror;
        if old != RxState::Update {
            // C: tasks.c:229 `schedulerIgnoreTaskExecRate()` für alle
            // Zustände ausser UPDATE.
            self.timing.ignore_exec_rate = true;
        }
        let env = self.env(now_us);
        // Spiegel-Update (s. `RxState`): CHECK wechselt zu MODES genau dann,
        // wenn `processing_required` beim Schritt stand.
        let processing = self.flight.signal.processing_required;
        let cfg = &mut self.cfg;
        let flight = &mut self.flight;
        let gyro = &mut self.gyro;
        let hw = &mut self.hw;
        let wish = &mut self.wish;
        let mut emit = |order: Order| route_order(&mut *gyro, &mut *hw, &mut *wish, order);
        flight.rx_step(cfg, &env, &mut emit);
        let modes_ran = flight.modes_done;
        let change = flight.pilot_changes(cfg, env.now_ms, &mut emit);
        if let Some(change) = change {
            self.pilot_changed(&change);
        }
        self.vtx_inputs(modes_ran);
        self.play_sounds();
        self.rx_mirror = match old {
            RxState::Check => {
                if processing {
                    RxState::Modes
                } else {
                    RxState::Check
                }
            }
            RxState::Modes => RxState::Update,
            RxState::Update => RxState::Check,
        };
        // C: tasks.c:252-278. Hat der Scheduler die erwartete Zeit wegen des Alters gesenkt, steht sie in `anticipated_us`.
        if core::mem::take(&mut self.flight.slow_step) {
            self.timing.ignore_exec_time = true;
        } else {
            let execute_time_us =
                (self.hw.micros().wrapping_sub(now_us) as i32).wrapping_add(RX_TASK_MARGIN);
            let anticipated = self.anticipated_us;
            let slot = match old {
                RxState::Check => &mut self.rx_state_fraction_us[0],
                RxState::Modes => &mut self.rx_state_fraction_us[1],
                RxState::Update => &mut self.rx_state_fraction_us[2],
            };
            if anticipated != (*slot >> RX_TASK_DECAY_SHIFT) {
                *slot = anticipated.wrapping_shl(RX_TASK_DECAY_SHIFT);
            }
            if execute_time_us > (*slot >> RX_TASK_DECAY_SHIFT) {
                *slot = execute_time_us.wrapping_shl(RX_TASK_DECAY_SHIFT);
            } else {
                *slot = slot.wrapping_sub(1);
            }
        }
        let next = match self.rx_mirror {
            RxState::Check => self.rx_state_fraction_us[0],
            RxState::Modes => self.rx_state_fraction_us[1],
            RxState::Update => self.rx_state_fraction_us[2],
        } >> RX_TASK_DECAY_SHIFT;
        // C: tasks.c:278 `schedulerSetNextStateTime(...)`. Das DEBUG_SET (DEBUG_RX_STATE_TIME) entfällt, der
        // Kontext hat keinen Debug-Zugang.
        self.timing.next_state_time = Some(next);
    }

    /// C: src/main/rx/rx.c:558 (`rxUpdateCheck`): die Prüffunktion des
    /// RX-Tasks. Sie füttert zuerst die Empfängerbytes (Aufgabe) und meldet
    /// dann wie C `taskUpdateRxMainInProgress() ||
    /// rxDataProcessingRequired || auxiliaryProcessingRequired` — ohne die
    /// Seiteneffekte des Rahmen-Checks, die bei C nur `rxFrameCheck` hat.
    fn check_rx(&mut self, _now_us: u32, _delta_us: i32) -> bool {
        self.feed_rx_bytes();
        self.rx_mirror != RxState::Check
            || self.flight.signal.processing_required
            || self.flight.signal.aux_required
    }
}

impl<H: FcHw> SchedHooks for Fc<H> {
    /// C: src/main/fc/core.c:1570 (`gyroFilterReady`).
    fn filter_ready(&mut self) -> bool {
        self.pid_update_counter.is_multiple_of(self.pid_denom)
    }

    /// C: src/main/fc/core.c:1579 (`pidLoopReady`).
    fn pid_ready(&mut self) -> bool {
        (self.pid_update_counter % self.pid_denom) == (self.pid_denom / 2)
    }
    /// C: `gyroActiveDev()`.
    fn gyro_sync(&self) -> GyroSync {
        self.hw.gyro_sync()
    }

    /// C: src/main/rx/rx.c:566 (`rxFrameCheck`), den der Scheduler bei jedem
    /// Gyrotakt aufruft (scheduler.c:583): zuerst die Empfängerbytes, dann
    /// der Rahmen-Check mit seinen Seiteneffekten (`Flight::rx_pending`).
    fn rx_frame_check(&mut self, now_us: u32, _delta_us: i32) -> bool {
        self.feed_rx_bytes();
        let env = self.env(now_us);
        self.flight.rx_pending(&self.cfg, &env)
    }

    /// C: scheduler.c:588 (`failsafeCheckDataFailurePeriod` +
    /// `failsafeUpdateState`).
    fn failsafe_tick(&mut self) {
        let now_us = self.hw.micros();
        let env = self.env(now_us);
        self.flight.failsafe_step(&self.cfg, &env);
    }

    fn take_system_load_request(&mut self) -> Option<u32> {
        self.load_request.take()
    }

    fn set_cycle_time_multiplier(&mut self, multiplier: f32) {
        self.cycle_time_multiplier = multiplier;
    }

    fn set_anticipated_time(&mut self, anticipated_us: i32) {
        self.anticipated_us = anticipated_us;
    }

    fn take_task_timing(&mut self) -> TaskTiming {
        core::mem::take(&mut self.timing)
    }
}
