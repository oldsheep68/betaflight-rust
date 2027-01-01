// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_quick.c
//! Das Schnellmenü `-- QUICK --`: ganze Kopien des Raten- und des Akkuprofils, die
//! beim Verlassen zurückgeschrieben werden (src/main/cms/cms_menu_quick.c:44-126).

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{BatteryProfiles, ControlRateProfiles, PidProfiles, SystemConfig};

use crate::menu::{Ctx, Entry, Exit, Flow, Kind, Menu};
use crate::menus::{main, rpm_limit, vtx};

/// Zahl der Gasgrenz-Arten. C: `THROTTLE_LIMIT_TYPE_COUNT`
/// (src/main/fc/controlrate_profile.h:46), die Namen stehen in `LOOKUP[42]`
/// (`lookupTableThrottleLimitType`, src/main/cli/settings.c:408).
const THROTTLE_LIMIT_TYPE_COUNT: u8 = 3;
/// C: `MOTOR_OUTPUT_LIMIT_PERCENT_MIN` und `MOTOR_OUTPUT_LIMIT_PERCENT_MAX`
/// (src/main/drivers/motor_types.h:28-29)
const MOTOR_OUTPUT_LIMIT_MIN: u8 = 1;
const MOTOR_OUTPUT_LIMIT_MAX: u8 = 100;

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen in
/// src/main/cms/cms_menu_quick.c:52-58. Wie die `memcpy` in C sind Raten- und
/// Akkuprofil ganze Kopien inklusive der Füllbytes; das PID-Profil wird nicht kopiert,
/// nur sein `motor_output_limit`.
#[derive(Clone, Copy)]
pub struct Copies {
    /// C: `rateProfile`, ganze Kopie von `controlRateProfiles(rateProfileIndex)`
    pub rate_profile: ControlRateProfiles,
    /// C: `rateProfileIndex`
    pub rate_index: u8,
    /// C: `cmsx_batteryProfile`, ganze Kopie von
    /// `batteryProfilesMutable(batteryProfileIndex)`
    pub battery_profile: BatteryProfiles,
    /// C: `batteryProfileIndex`
    pub battery_index: u8,
    /// C: `cmsx_motorOutputLimit`
    pub motor_output_limit: u8,
    /// C: `pidProfileIndex`
    pub pid_index: u8,
}

impl Default for Copies {
    /// Nullbelegung wie die statischen Variablen in C; `on_enter` überschreibt alles
    /// vor jeder Benutzung.
    fn default() -> Self {
        Self {
            rate_profile: ControlRateProfiles {
                thrMid8: 0,
                thrExpo8: 0,
                rates_type: 0,
                rcRates: [0; 3],
                rcExpo: [0; 3],
                rates: [0; 3],
                throttle_limit_type: 0,
                throttle_limit_percent: 0,
                rate_limit: [0; 3],
                profileName: [0; 9],
                quickRatesRcExpo: 0,
                thrHover8: 0,
                _pad31: [0; 1],
            },
            rate_index: 0,
            battery_profile: BatteryProfiles {
                vbatmaxcellvoltage: 0,
                vbatmincellvoltage: 0,
                vbatwarningcellvoltage: 0,
                vbatfullcellvoltage: 0,
                batteryCapacity: 0,
                forceBatteryCellCount: 0,
                consumptionWarningPercentage: 0,
                profileName: [0; 9],
                _pad21: [0; 1],
            },
            battery_index: 0,
            motor_output_limit: 0,
            pid_index: 0,
        }
    }
}

impl core::fmt::Debug for Copies {
    /// Die Profilkopien haben kein `Debug`; die Nummern und der Limitwert genügen.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Copies")
            .field("rate_index", &self.rate_index)
            .field("battery_index", &self.battery_index)
            .field("motor_output_limit", &self.motor_output_limit)
            .field("pid_index", &self.pid_index)
            .finish()
    }
}

/// C: `quickMenuOnEnter` (src/main/cms/cms_menu_quick.c:60-73). Liest die aktiven
/// Profile aus `systemConfig()` (`getCurrentPidProfileIndex` ist `pidProfileIndex`,
/// `getCurrentControlRateProfileIndex` ist `activeRateProfile`) und kopiert Raten- und
/// Akkuprofil ganz, dazu `motor_output_limit` des PID-Profils.
fn enter(ctx: &mut Ctx) -> Flow {
    let (pid_index, rate_index, battery_index) = {
        let s = ctx.config.get::<SystemConfig>();
        (
            s.pidProfileIndex,
            s.activeRateProfile,
            s.activeBatteryProfile,
        )
    };
    let motor_output_limit = ctx
        .config
        .get_at::<PidProfiles>(pid_index.into())
        .motor_output_limit;
    let rate_profile = *ctx.config.get_at::<ControlRateProfiles>(rate_index.into());
    let battery_profile = *ctx.config.get_at::<BatteryProfiles>(battery_index.into());
    let c = &mut ctx.state.quick;
    c.pid_index = pid_index;
    c.rate_index = rate_index;
    c.rate_profile = rate_profile;
    c.battery_index = battery_index;
    c.battery_profile = battery_profile;
    c.motor_output_limit = motor_output_limit;
    Flow::Stay
}

/// C: `cmsx_RateProfileWriteback` (src/main/cms/cms_menu_quick.c:76-89). Schreibt die
/// ganzen Kopien in die beim Öffnen gemerkten Profile zurück und fordert mit
/// `pidInitConfig(currentPidProfile)` das Neueinrichten der Regler an.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let (rate_index, battery_index, pid_index, motor_output_limit, rate_profile, battery_profile) = {
        let c = &ctx.state.quick;
        (
            c.rate_index,
            c.battery_index,
            c.pid_index,
            c.motor_output_limit,
            c.rate_profile,
            c.battery_profile,
        )
    };
    *ctx.config
        .get_at_mut::<ControlRateProfiles>(rate_index.into()) = rate_profile;
    *ctx.config
        .get_at_mut::<BatteryProfiles>(battery_index.into()) = battery_profile;
    ctx.config
        .get_at_mut::<PidProfiles>(pid_index.into())
        .motor_output_limit = motor_output_limit;
    ctx.ask.pid_init = true;
    Flow::Stay
}

/// C: `cmsx_menuQuick` mit `menuMainEntries` (src/main/cms/cms_menu_quick.c:92-126).
/// `USE_RPM_LIMIT` und `USE_VTX_CONTROL` mit Sendern ausser MSP sind im Vergleichsbau
/// gesetzt, darum stehen die Zeilen RPM LIM und VTX immer. Eine Zeile je Zeile in C,
/// `OME_END` entfällt; wie in C gibt es keine BACK-Zeile.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- QUICK --"),
        Entry::submenu("RPM LIM", &rpm_limit::MENU),
        Entry::tab("THR LIM TYPE", |c| &mut c.state.quick.rate_profile.throttle_limit_type, THROTTLE_LIMIT_TYPE_COUNT - 1, LOOKUP[42]),
        Entry::u8("THR LIM %", |c| &mut c.state.quick.rate_profile.throttle_limit_percent, 25, 100, 1),
        Entry::u8("MTR OUT LIM %", |c| &mut c.state.quick.motor_output_limit, MOTOR_OUTPUT_LIMIT_MIN, MOTOR_OUTPUT_LIMIT_MAX, 1),
        Entry::u8("FORCE CELLS", |c| &mut c.state.quick.battery_profile.forceBatteryCellCount, 0, 24, 1),
        Entry::call("VTX", vtx::select),
        Entry::submenu("MAIN", &main::MENU),
        Entry::new("EXIT", Kind::Exit(Exit::Leave)),
        Entry::new("SAVE&REBOOT", Kind::Exit(Exit::PopupSaveReboot)),
    ],
};
