// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/battery.c, src/main/fc/tasks.c und src/main/config/config.c

//! Akkuüberwachung: liest Spannung und Strom nach der eingestellten Quelle und führt Zellenzahl, Warnungen und
//! Gasbegrenzung. Rechenwege stehen in `bf_sensors`, hier nur der Ablauf der drei Tasks.
//!
//! Noch ohne Quelle im Port: Messwerte der Regler (`VOLTAGE_METER_ESC`, `CURRENT_METER_ESC`) und über MSP; sie bleiben
//! 0 wie in C ohne Daten. Die Wahl des PID-Profils nach Zellenzahl (`auto_profile_cell_count`) fehlt noch.

use bf_config::gen_pg::{
    BatteryConfig, BatteryProfiles, CurrentSensorADCConfig, CurrentSensorVirtualConfig,
    MixerConfig, PidProfiles, SystemConfig, VoltageSensorADCConfig,
};
use bf_config::pg::Config;
use bf_flight::shared::feature;
use bf_sensors::battery::{Battery, BatteryState};
use bf_sensors::current::{CurrentMeter, CurrentSensor};
use bf_sensors::voltage::{
    VoltageAdc, VoltageMeter, FAST_VOLTAGE_TASK_FREQ_HZ, SLOW_VOLTAGE_TASK_FREQ_HZ,
};

use bf_io::data::BatteryData;

use crate::signals::Sound;

/// C: `voltageMeterSource_e` (voltage.h:39)
const VOLTAGE_METER_NONE: u8 = 0;
const VOLTAGE_METER_ADC: u8 = 1;
/// C: `currentMeterSource_e` (current.h:26)
const CURRENT_METER_NONE: u8 = 0;
const CURRENT_METER_ADC: u8 = 1;
const CURRENT_METER_VIRTUAL: u8 = 2;
/// C: `BEEPER_BAT_CRIT_LOW`, `BEEPER_BAT_LOW` (beeper.h:46)
const BEEPER_BAT_CRIT_LOW: u8 = 7;
const BEEPER_BAT_LOW: u8 = 8;

/// Rohwerte des Analogwandlers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Analog {
    /// 0..4095
    pub battery: u16,
    pub current: u16,
    /// Versorgungsspannung in mV. C: `getVrefMv()`
    pub vref_mv: u16,
}

/// Was der virtuelle Stromzähler vom Flugregler braucht.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub armed: bool,
    /// C: `throttleStatus == THROTTLE_LOW && featureIsEnabled(FEATURE_MOTOR_STOP)`
    pub low_and_stop: bool,
    /// C: `mixerGetThrottle()`
    pub throttle: f32,
}

/// Welche Tasks laufen. C: `tasksInit` (tasks.c:582-595)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerTasks {
    pub voltage: bool,
    pub voltage_hz: u32,
    pub current: bool,
    pub alerts: bool,
}

pub struct Power {
    /// C: `voltageMeter`
    pub voltage: VoltageMeter,
    /// C: `currentMeter`
    pub current: CurrentMeter,
    pub battery: Battery,
    voltage_adc: VoltageAdc,
    current_sensor: CurrentSensor,
    sag: bool,
    /// C: `ibatLastServiced` in `batteryUpdateCurrentMeter`
    last_current_us: u32,
}

/// C: src/main/sensors/voltage.c:237 (`voltageMeterGenericInit`)
fn sag_configured(cfg: &Config) -> bool {
    cfg.get::<MixerConfig>().rpm_limit == 0
        && (0..cfg.count::<PidProfiles>())
            .any(|i| cfg.get_at::<PidProfiles>(i).vbat_sag_compensation > 0)
}

/// C: `loadBatteryProfile` (config.c)
fn profile(cfg: &Config) -> &BatteryProfiles {
    cfg.get_at::<BatteryProfiles>(usize::from(cfg.get::<SystemConfig>().activeBatteryProfile))
}

impl Power {
    /// C: src/main/sensors/battery.c:434 (`batteryInit`)
    pub fn new(cfg: &Config) -> Self {
        let bat = cfg.get::<BatteryConfig>();
        let sag = sag_configured(cfg);
        Self {
            voltage: VoltageMeter::default(),
            current: CurrentMeter::default(),
            battery: Battery::new(),
            voltage_adc: VoltageAdc::new(bat, sag),
            current_sensor: CurrentSensor::new(bat),
            sag,
            last_current_us: 0,
        }
    }

    /// `cfg` nennt schon das neue Akkuprofil. C: src/main/sensors/battery.c:407 (`changeBatteryProfile`)
    pub fn profile_changed(&mut self, cfg: &Config, old: u8) {
        self.battery.change_profile(
            &self.voltage,
            cfg.get::<BatteryConfig>(),
            cfg.get_at::<BatteryProfiles>(usize::from(old)),
            profile(cfg),
        );
    }

    /// Akkudaten für Telemetrie und Anzeige
    pub fn data(&self, cfg: &Config) -> BatteryData {
        let bat = cfg.get::<BatteryConfig>();
        let profile = profile(cfg);
        BatteryData {
            amperage: self.current.amperage,
            mah_drawn: self.current.mah,
            voltage: self.voltage.display,
            voltage_latest: self.voltage.unfiltered,
            capacity: profile.batteryCapacity,
            cell_count: self.battery.cell_count,
            state: self.battery.state as u8,
            voltage_state: self.battery.voltage_state as u8,
            consumption_state: self.battery.consumption_state as u8,
            voltage_configured: u8::from(bat.voltageMeterSource != VOLTAGE_METER_NONE),
            amperage_configured: u8::from(bat.currentMeterSource != CURRENT_METER_NONE),
            vbat_min_cell: profile.vbatmincellvoltage,
            vbat_max_cell: profile.vbatmaxcellvoltage,
        }
    }

    pub fn tasks(&self, cfg: &Config, features: u32) -> PowerTasks {
        let bat = cfg.get::<BatteryConfig>();
        let voltage = bat.voltageMeterSource != VOLTAGE_METER_NONE;
        let current = bat.currentMeterSource != CURRENT_METER_NONE;
        let wanted =
            bat.useVBatAlerts != 0 || bat.useConsumptionAlerts != 0 || features & feature::OSD != 0;
        PowerTasks {
            voltage,
            voltage_hz: if self.sag {
                FAST_VOLTAGE_TASK_FREQ_HZ
            } else {
                SLOW_VOLTAGE_TASK_FREQ_HZ
            },
            current,
            alerts: (voltage || current) && wanted,
        }
    }

    /// C: src/main/sensors/battery.c:148 (`batteryUpdateVoltage`)
    pub fn update_voltage(&mut self, cfg: &Config, analog: Analog, now_ms: u32) {
        if cfg.get::<BatteryConfig>().voltageMeterSource == VOLTAGE_METER_ADC {
            self.voltage_adc.refresh(
                analog.battery,
                cfg.get::<VoltageSensorADCConfig>(),
                analog.vref_mv,
                &mut self.voltage,
            );
        } else {
            self.voltage.reset();
        }
        self.voltage.stable_update(now_ms);
    }

    /// C: src/main/sensors/battery.c:511 (`batteryUpdateCurrentMeter`)
    pub fn update_current(&mut self, cfg: &Config, analog: Analog, load: Load, now_us: u32) {
        if self.battery.cell_count == 0 {
            self.current = CurrentMeter::default();
            return;
        }
        let delta_us = now_us.wrapping_sub(self.last_current_us) as i32;
        self.last_current_us = now_us;
        self.current = match cfg.get::<BatteryConfig>().currentMeterSource {
            CURRENT_METER_ADC => self.current_sensor.adc(
                analog.current,
                cfg.get::<CurrentSensorADCConfig>(),
                analog.vref_mv,
                delta_us,
            ),
            CURRENT_METER_VIRTUAL => self.current_sensor.virtual_meter(
                cfg.get::<CurrentSensorVirtualConfig>(),
                load.armed,
                load.low_and_stop,
                libm::rintf(load.throttle * 1000.0) as i32,
                delta_us,
            ),
            _ => CurrentMeter::default(),
        };
    }

    /// Der Ton für `beeper()` und ob eben ein Akku erkannt wurde.
    ///
    /// C: src/main/fc/tasks.c:187 (`taskBatteryAlerts`)
    pub fn alerts(
        &mut self,
        cfg: &Config,
        armed: bool,
        now_us: u32,
        now_ms: u32,
    ) -> (Option<Sound>, bool) {
        let bat = cfg.get::<BatteryConfig>();
        let profile = profile(cfg);
        let connected = !armed
            && self
                .battery
                .update_presence(&self.voltage, bat, profile)
                .is_some();
        self.battery.update_states(
            now_us,
            now_ms,
            &self.voltage,
            self.current.mah,
            bat,
            profile,
        );
        // C: `batteryUpdateAlarms`
        let sound = match self.battery.state {
            BatteryState::Warning => Some(Sound::Mode(BEEPER_BAT_LOW)),
            BatteryState::Critical => Some(Sound::Mode(BEEPER_BAT_CRIT_LOW)),
            BatteryState::Ok | BatteryState::NotPresent | BatteryState::Init => None,
        };
        (sound.filter(|_| bat.useVBatAlerts != 0), connected)
    }
}
