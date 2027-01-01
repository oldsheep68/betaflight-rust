// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Aktive Profile wählen und die Schieberegler auf alle Profile anwenden.

use crate::print::{print_line, Out};
use crate::section::{atoi, errorf_line, parse_error, printf_line};
use bf_config::gen_pg::{
    BatteryProfiles, ControlRateProfiles, GyroConfig, PidProfiles, SystemConfig,
};
use bf_config::pg::Config;
use bf_config::simplified;

/// `true`, wenn ein Profil gewählt wurde; auch dasselbe noch einmal, denn C richtet dann ebenfalls alles neu ein.
fn select(
    active: &mut u8,
    count: usize,
    title: &str,
    out: &mut dyn Out,
    name: &str,
    args: &str,
) -> bool {
    let selected = !args.is_empty();
    if selected {
        match u8::try_from(atoi(args)) {
            Ok(index) if usize::from(index) < count => *active = index,
            _ => {
                let max = count.saturating_sub(1);
                errorf_line(out, name, format_args!("{title} OUTSIDE OF [0..{max}]"));
                return false;
            }
        }
    }
    printf_line(out, format_args!("{name} {active}"));
    selected
}

/// C: src/main/cli/cli.c:5018 (`cliProfile`)
#[inline(never)]
pub fn cmd_profile(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) -> bool {
    let count = cfg.count::<PidProfiles>();
    let active = &mut cfg.get_mut::<SystemConfig>().pidProfileIndex;
    select(active, count, "PROFILE", out, name, args)
}

/// C: src/main/cli/cli.c:5034 (`cliRateProfile`)
#[inline(never)]
pub fn cmd_rateprofile(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) -> bool {
    let count = cfg.count::<ControlRateProfiles>();
    let active = &mut cfg.get_mut::<SystemConfig>().activeRateProfile;
    select(active, count, "RATE PROFILE", out, name, args)
}

/// C: src/main/cli/cli.c:5089 (`cliBatteryProfile`)
#[inline(never)]
pub fn cmd_battery_profile(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) -> bool {
    let count = cfg.count::<BatteryProfiles>();
    let active = &mut cfg.get_mut::<SystemConfig>().activeBatteryProfile;
    select(active, count, "BATTERY PROFILE", out, name, args)
}

/// C: src/main/cli/cli.c:3982 (`cliSimplifiedTuning`)
#[inline(never)]
pub fn cmd_simplified_tuning(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.eq_ignore_ascii_case("apply") {
        simplified::apply_all(cfg);
        print_line(out, "Applied simplified tuning.");
    } else if args.eq_ignore_ascii_case("disable") {
        for index in 0..cfg.count::<PidProfiles>() {
            let mut gyro = *cfg.get::<GyroConfig>();
            simplified::disable(cfg.get_at_mut::<PidProfiles>(index), &mut gyro);
            *cfg.get_mut::<GyroConfig>() = gyro;
        }
        print_line(out, "Disabled simplified tuning.");
    } else {
        parse_error(out, name);
    }
}
