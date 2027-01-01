// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc_controls.c, src/main/fc/rc_adjustments.c, src/main/config/config.c
// und src/main/fc/controlrate_profile.c

//! Einstellungen, die der Pilot mit Knüppeln, Schaltern und Drehreglern ändert.

use bf_config::gen_pg::{
    AccelerometerConfig, AdjustmentRanges, BatteryProfiles, ControlRateProfiles, LedStripConfig,
    OsdConfig, PidProfiles, RxConfig, SystemConfig,
};
use bf_config::pg::Config;
use bf_flight::shared::{disable, sensor, BoxId};

use crate::adjustments::{
    AdjustHost, ADJUSTMENT_LED_DIMMER, ADJUSTMENT_LED_PROFILE, ADJUSTMENT_OSD_PROFILE,
};
use crate::flight::{Flight, Order};
use crate::rc_controls::StickCommand;

/// C: `PID_PROFILE_COUNT`, `CONTROL_RATE_PROFILE_COUNT` (common_pre.h:377)
const PROFILE_COUNT: u8 = 4;
/// C: `BATTERY_PROFILE_COUNT` (common_pre.h:381)
const BATTERY_PROFILE_COUNT: u8 = 3;
/// C: `OSD_PROFILE_COUNT` (osd.h:40)
const OSD_PROFILE_COUNT: u8 = 3;
/// C: `LED_PROFILE_COUNT` (ledstrip.h)
const LED_PROFILE_COUNT: u8 = 3;
/// C: `AUTO_PROFILE_CELL_COUNT_STAY` (battery.h:46)
const AUTO_PROFILE_CELL_COUNT_STAY: i8 = 0;

/// Was der Pilot geändert hat. `cfg` enthält die neuen Werte schon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PilotChange {
    /// Speichern ohne Neustart. C: `saveConfigAndNotify` (config.c:848)
    pub save: bool,
    /// Vorher aktives Akkuprofil, wenn es gewechselt hat
    pub old_battery_profile: Option<u8>,
    /// Trimmung des Beschleunigungssensors
    pub trims: bool,
    /// Inhalt der aktiven Profile, OSD-Profil oder LED-Streifen
    pub values: bool,
}

impl PilotChange {
    /// Überträgt nur das Geänderte; in `to` können noch ungespeicherte Eingaben der Befehlszeile stehen.
    pub fn copy(&self, from: &Config, to: &mut Config) {
        let system = *from.get::<SystemConfig>();
        let s = to.get_mut::<SystemConfig>();
        s.pidProfileIndex = system.pidProfileIndex;
        s.activeRateProfile = system.activeRateProfile;
        s.activeBatteryProfile = system.activeBatteryProfile;
        if self.trims {
            let acc = from.get::<AccelerometerConfig>();
            let t = to.get_mut::<AccelerometerConfig>();
            t.accelerometerTrims_values_roll = acc.accelerometerTrims_values_roll;
            t.accelerometerTrims_values_pitch = acc.accelerometerTrims_values_pitch;
        }
        if self.values {
            for i in 0..usize::from(PROFILE_COUNT) {
                *to.get_at_mut::<ControlRateProfiles>(i) = *from.get_at::<ControlRateProfiles>(i);
                *to.get_at_mut::<PidProfiles>(i) = *from.get_at::<PidProfiles>(i);
            }
            to.get_mut::<OsdConfig>().osdProfileIndex = from.get::<OsdConfig>().osdProfileIndex;
            let led = from.get::<LedStripConfig>();
            let t = to.get_mut::<LedStripConfig>();
            t.ledstrip_profile = led.ledstrip_profile;
            t.ledstrip_brightness = led.ledstrip_brightness;
        }
    }
}

/// Sammelt die Folgen einer Verstellung; [`Flight`] führt sie danach aus.
struct Host<'a> {
    system: SystemConfig,
    osd_profile: u8,
    led_profile: u8,
    led_brightness: u8,
    pid_changed: bool,
    rates_changed: bool,
    changed: bool,
    orders: &'a mut dyn FnMut(Order),
}

impl AdjustHost for Host<'_> {
    fn beep(&mut self, count: u8) {
        (self.orders)(Order::ConfirmationBeeps(count));
    }
    /// Kommt bei jeder Änderung eines Werts; die Aufzeichnung selbst ist noch nicht angeschlossen.
    fn log(&mut self, _function: u8, _value: i32) {
        self.changed = true;
    }
    fn pid_changed(&mut self) {
        self.pid_changed = true;
    }
    fn rates_changed(&mut self) {
        self.rates_changed = true;
    }
    fn config_dirty(&mut self) {
        self.changed = true;
    }
    fn rate_profile(&self) -> u8 {
        self.system.activeRateProfile
    }
    /// C: `changeControlRateProfile` (controlrate_profile.c:83)
    fn select_rate_profile(&mut self, index: u8) {
        if index < PROFILE_COUNT {
            self.system.activeRateProfile = index;
        }
        self.rates_changed = true;
        self.changed = true;
    }
    fn battery_profile(&self) -> u8 {
        self.system.activeBatteryProfile
    }
    /// C: `changeBatteryProfile` (battery.c:407)
    fn select_battery_profile(&mut self, index: u8) {
        if index < BATTERY_PROFILE_COUNT {
            self.system.activeBatteryProfile = index;
        }
        self.changed = true;
    }
    /// C: rc_adjustments.c:640-670; die Tonausgabe der Reglerwerte (`USE_PID_AUDIO`) fehlt.
    fn select_other(&mut self, function: u8, position: u8) {
        match function {
            ADJUSTMENT_OSD_PROFILE if position < OSD_PROFILE_COUNT => {
                self.osd_profile = position + 1;
            }
            ADJUSTMENT_LED_PROFILE if position < LED_PROFILE_COUNT => self.led_profile = position,
            ADJUSTMENT_LED_DIMMER if position <= 100 => self.led_brightness = position,
            _ => return,
        }
        self.changed = true;
    }
}

impl Flight {
    /// Nach jedem Schritt der Empfängeraufgabe aufrufen: führt Knüppelbefehle und Verstellungen im Flug aus.
    /// `None`: nichts geändert.
    ///
    /// C: `processRcStickPositions` (rc_controls.c:149) und `processRcAdjustments` (core.c:1101)
    pub fn pilot_changes(
        &mut self,
        cfg: &mut Config,
        now_ms: u32,
        orders: &mut dyn FnMut(Order),
    ) -> Option<PilotChange> {
        let command = self.stick_command.take();
        let adjust = core::mem::take(&mut self.modes_done)
            // C: `!cliMode`
            && self.sh.arming_disabled & disable::CLI == 0
            && (!self.sh.box_active(BoxId::Paralyze) || self.sh.armed());
        let by_stick = command.and_then(|c| self.stick_change(cfg, c, orders));
        let by_aux = if adjust {
            self.adjust(cfg, now_ms, orders)
        } else {
            None
        };
        match (by_stick, by_aux) {
            (Some(a), Some(b)) => Some(PilotChange {
                save: a.save,
                old_battery_profile: b.old_battery_profile,
                trims: a.trims,
                values: true,
            }),
            (a, b) => a.or(b),
        }
    }

    /// C: `processRcStickPositions` ab „actions during not armed“ (rc_controls.c:262)
    #[inline(never)]
    fn stick_change(
        &mut self,
        cfg: &mut Config,
        command: StickCommand,
        orders: &mut dyn FnMut(Order),
    ) -> Option<PilotChange> {
        let mut change = PilotChange::default();
        match command {
            StickCommand::PidProfile(index) => self.change_pid_profile(cfg, index, orders),
            StickCommand::RateProfile(index) => {
                cfg.get_mut::<SystemConfig>().activeRateProfile = index.min(PROFILE_COUNT - 1);
                self.init_rates(cfg);
            }
            // C: `applyAccelerometerTrimsDelta` (acceleration_init.c:543)
            StickCommand::Trim { roll, pitch } => {
                let acc = cfg.get_mut::<AccelerometerConfig>();
                acc.accelerometerTrims_values_roll = acc
                    .accelerometerTrims_values_roll
                    .wrapping_add(i16::from(roll));
                acc.accelerometerTrims_values_pitch = acc
                    .accelerometerTrims_values_pitch
                    .wrapping_add(i16::from(pitch));
                change.trims = true;
                orders(Order::ConfirmationBeeps(1));
            }
            StickCommand::Save | StickCommand::SaveTrim => {
                change.save = true;
                // C: `saveConfigAndNotify` (config.c:851)
                self.slow_step = true;
                orders(Order::ConfirmationBeeps(1));
            }
            _ => return None,
        }
        Some(change)
    }

    /// C: `changePidProfile` (config.c:893)
    fn change_pid_profile(&mut self, cfg: &mut Config, index: u8, orders: &mut dyn FnMut(Order)) {
        if index < PROFILE_COUNT {
            cfg.get_mut::<SystemConfig>().pidProfileIndex = index;
            self.init_pid_profile(cfg);
            self.slow_step = true;
        }
        orders(Order::ConfirmationBeeps(index.saturating_add(1)));
    }

    /// Nach dem Erkennen eines Akkus das passende PID-Profil wählen. `true`: gewechselt.
    ///
    /// C: `changePidProfileFromCellCount` (config.c:868), aufgerufen aus `batteryUpdatePresence` (battery.c:250)
    pub fn pid_profile_for_cells(
        &mut self,
        cfg: &mut Config,
        cells: u8,
        orders: &mut dyn FnMut(Order),
    ) -> bool {
        let active = cfg.get::<SystemConfig>().pidProfileIndex;
        let forced = cfg
            .get_at::<BatteryProfiles>(usize::from(cfg.get::<SystemConfig>().activeBatteryProfile))
            .forceBatteryCellCount
            != 0;
        let wanted = |i: u8| {
            cfg.get_at::<PidProfiles>(usize::from(i))
                .auto_profile_cell_count
        };
        let matches = |i: u8| i32::from(wanted(i)) == i32::from(cells);
        let stays = |i: u8| wanted(i) == AUTO_PROFILE_CELL_COUNT_STAY;
        if self.sh.armed() || forced || matches(active) || stays(active) {
            return false;
        }
        let others = || (1..PROFILE_COUNT).map(|n| (active + n) % PROFILE_COUNT);
        let Some(index) = others()
            .find(|&i| matches(i))
            .or_else(|| others().find(|&i| stays(i)))
        else {
            return false;
        };
        self.change_pid_profile(cfg, index, orders);
        true
    }

    /// C: `processRcAdjustments` (rc_adjustments.c:869)
    #[inline(never)]
    fn adjust(
        &mut self,
        cfg: &mut Config,
        now_ms: u32,
        orders: &mut dyn FnMut(Order),
    ) -> Option<PilotChange> {
        self.slow_step |= self.adjustments.rebuild_due();
        let system = *cfg.get::<SystemConfig>();
        let led = cfg.get::<LedStripConfig>();
        let mut host = Host {
            system,
            osd_profile: cfg.get::<OsdConfig>().osdProfileIndex,
            led_profile: led.ledstrip_profile,
            led_brightness: led.ledstrip_brightness,
            pid_changed: false,
            rates_changed: false,
            changed: false,
            orders,
        };
        let ranges: [AdjustmentRanges; 30] =
            core::array::from_fn(|i| *cfg.get_at::<AdjustmentRanges>(i));
        let rate_index = usize::from(system.activeRateProfile);
        let pid_index = usize::from(system.pidProfileIndex);
        let mut rates = *cfg.get_at::<ControlRateProfiles>(rate_index);
        let mut pid = *cfg.get_at::<PidProfiles>(pid_index);
        self.adjustments.process(
            now_ms,
            &self.sh,
            cfg.get::<RxConfig>().midrc,
            system.rateProfile6PosSwitch != 0,
            &ranges,
            &mut rates,
            &mut pid,
            &mut host,
        );
        let Host {
            system: new_system,
            osd_profile,
            led_profile,
            led_brightness,
            pid_changed,
            rates_changed,
            changed,
            ..
        } = host;
        if !(changed || pid_changed || rates_changed) {
            return None;
        }
        *cfg.get_at_mut::<ControlRateProfiles>(rate_index) = rates;
        *cfg.get_at_mut::<PidProfiles>(pid_index) = pid;
        *cfg.get_mut::<SystemConfig>() = new_system;
        cfg.get_mut::<OsdConfig>().osdProfileIndex = osd_profile;
        let led = cfg.get_mut::<LedStripConfig>();
        led.ledstrip_profile = led_profile;
        led.ledstrip_brightness = led_brightness;
        if pid_changed {
            // C: `pidInitConfig` (pid_init.c)
            let has_acc = self.sh.sensors & sensor::ACC != 0;
            let provider = cfg.get::<RxConfig>().serialrx_provider;
            self.pid.rt.set_config(&pid, has_acc, provider);
        }
        if rates_changed {
            self.init_rates(cfg);
        }
        Some(PilotChange {
            old_battery_profile: (new_system.activeBatteryProfile != system.activeBatteryProfile)
                .then_some(system.activeBatteryProfile),
            values: true,
            ..PilotChange::default()
        })
    }
}
