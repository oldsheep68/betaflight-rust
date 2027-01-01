// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use crate::beeper::{print_aux, print_beacon, print_beeper};
use crate::dma::print_dma;
use crate::led::{print_color, print_led, print_mode_color};
use crate::mixers::{print_mmix, print_servo, print_smix};
use crate::print::{print, print_error_line, print_line, print_linefeed, Out};
use crate::ranges::{print_adjrange, print_rxfail, print_rxrange};
use crate::resource::print_resource;
use crate::section::{hash_line, Dump};
use crate::sections::{
    cmd_mcu_id, cmd_signature, print_board_name, print_craft_name, print_feature,
    print_manufacturer, print_map, print_mixer, Board,
};
use crate::shell::check_command;
use crate::timer::print_timer;
use crate::value::{
    default_group_buffer, equals_default, put_decimal, value_offset, write_value, Profiles,
};
use crate::vtx::{print_vtx, print_vtxtable};
use bf_config::gen_cli::{CliValue, Section, CLI_VALUES};
use bf_config::gen_pg::{CustomMotorMixer, CustomServoMixers, MixerConfig, PG_META};
use bf_config::pg::{Config, PgState};
use bf_config::version::{
    API_VERSION_MAJOR, API_VERSION_MINOR, FC_FIRMWARE_NAME, FC_VERSION_STRING,
};

/// C: `targetName`, `systemConfig()->boardIdentifier`, `buildDate`,
/// `buildTime` und `shortGitRevision` aus `printVersion`
/// (`src/main/cli/cli.c:6811`). Die Firmware- und API-Version
/// kommen aus `bf-config::version`.
pub struct VersionInfo<'a> {
    pub target: &'a str,
    pub board_id: &'a str,
    pub date: &'a str,
    pub time: &'a str,
    pub revision: &'a str,
}

/// Wunsch, den `save`, `exit` und `bl` an `bf-core` zurueckgeben.
/// Ausgeführt wird er dort; diese Funktionen drucken nur die
/// Meldung des C-Originals.
#[derive(PartialEq, Debug)]
pub enum Request {
    None,
    Save { reboot: bool },
    Exit { reboot: bool },
    BootloaderRom,
}

/// C: src/main/cli/cli.c:6811 (`printVersion`) mit
/// `printBoardInfo == false`: nur die Versionszeile, ohne
/// Board-Information, Config-Reset und Config-Revision.
#[inline(never)]
pub fn cmd_version(version: &VersionInfo, out: &mut dyn Out) {
    print(out, "# ");
    print(out, FC_FIRMWARE_NAME);
    print(out, " / ");
    print(out, version.target);
    print(out, " (");
    print(out, version.board_id);
    print(out, ") ");
    print(out, FC_VERSION_STRING);
    print(out, " ");
    print(out, version.date);
    print(out, " / ");
    print(out, version.time);
    print(out, " (");
    print(out, version.revision);
    print(out, ") MSP API: ");
    put_decimal(out, API_VERSION_MAJOR as i64);
    print(out, ".");
    put_decimal(out, API_VERSION_MINOR as i64);
    print_linefeed(out);
}

/// C: src/main/cli/cli.c:8475 (`printConfig`) mit `doDiff == false`.
#[inline(never)]
pub fn cmd_dump(
    cfg: &Config,
    prof: &Profiles,
    version: &VersionInfo,
    board: &Board,
    out: &mut dyn Out,
    args: &str,
) {
    print_config(cfg, prof, version, board, out, args, false);
}

/// C: src/main/cli/cli.c:8475 (`printConfig`) mit `doDiff == true`,
/// also `cliDiff`.
#[inline(never)]
pub fn cmd_diff(
    cfg: &Config,
    prof: &Profiles,
    version: &VersionInfo,
    board: &Board,
    out: &mut dyn Out,
    args: &str,
) {
    print_config(cfg, prof, version, board, out, args, true);
}

/// C: `dumpFlags_t` (src/main/cli/cli.c:321), soweit hier gebraucht.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    /// Ohne Angabe: master und die aktiven Profile (`DUMP_MASTER`).
    /// `master` bedeutet in C dasselbe.
    Master,
    Profile,
    Rates,
    Hardware,
    All,
}

struct Flags<'a> {
    cmd: &'a str,
    diff: bool,
    show_defaults: bool,
    bare: bool,
}

/// `checkCommand` auf den Rest der Zeile: Argumente nach `word`.
fn option<'a>(args: &'a str, word: &str) -> Option<&'a str> {
    args.get(check_command(args.as_bytes(), word)?..)
}

/// C: src/main/cli/cli.c:8475 (`printConfig`).
fn print_config(
    cfg: &Config,
    prof: &Profiles,
    version: &VersionInfo,
    board: &Board,
    out: &mut dyn Out,
    args: &str,
    diff: bool,
) {
    let (scope, options) = [
        ("master", Scope::Master),
        ("profile", Scope::Profile),
        ("rates", Scope::Rates),
        ("hardware", Scope::Hardware),
        ("all", Scope::All),
    ]
    .iter()
    .find_map(|(word, scope)| Some((*scope, option(args, word)?)))
    .unwrap_or((Scope::Master, args));
    let show_defaults = option(options, "defaults").is_some();
    let flags = Flags {
        cmd: if diff { "diff" } else { "dump" },
        diff,
        show_defaults,
        bare: !show_defaults && option(options, "bare").is_some(),
    };

    if matches!(scope, Scope::Profile) {
        dump_profile(cfg, prof, out, &flags, Section::Profile, prof.pid);
        return;
    }
    if matches!(scope, Scope::Rates) {
        dump_profile(cfg, prof, out, &flags, Section::RateProfile, prof.rate);
        return;
    }

    let all = scope == Scope::All;
    hash_line(out, "version");
    cmd_version(version, out);
    if !flags.bare {
        hash_line(out, "start the command batch");
        print_line(out, "batch start");
        if all && diff {
            hash_line(out, "reset configuration to default settings");
            print_line(out, "defaults nosave");
        }
    }

    print_linefeed(out);
    let mut d = Dump {
        out: &mut *out,
        diff,
        show_defaults,
        hide_unused: false,
        with_defaults: true,
    };
    print_board_name(&mut d, board);
    print_manufacturer(&mut d, board);
    if all && !flags.bare {
        cmd_mcu_id(board, d.out);
        cmd_signature(&mut { *board }, d.out, "signature", "");
    }

    if scope == Scope::Hardware {
        print_hardware_sections(&mut d, cfg);
        dump_values(cfg, prof, out, &flags, None, |s| s == Section::Hardware);
    } else {
        print_craft_name(&mut d, cfg);
        print_hardware_sections(&mut d, cfg);
        print_master_sections(&mut d, cfg);
        // C: `dumpAllValues(MASTER_VALUE)` nimmt `HARDWARE_VALUE` mit.
        dump_values(cfg, prof, out, &flags, None, |s| {
            matches!(s, Section::Master | Section::Hardware)
        });
        for (section, active) in [
            (Section::Profile, prof.pid),
            (Section::RateProfile, prof.rate),
            (Section::BatteryProfile, prof.battery),
        ] {
            if !all {
                dump_profile(cfg, prof, out, &flags, section, active);
                continue;
            }
            for index in 0..profile_count(section) {
                dump_profile(cfg, prof, out, &flags, section, index);
            }
            if section == Section::Profile && !flags.bare {
                restore_selection(out, section, active);
            }
        }
        if all && !flags.bare {
            restore_selection(out, Section::RateProfile, prof.rate);
            restore_selection(out, Section::BatteryProfile, prof.battery);
            hash_line(out, "save configuration");
            print(out, "save");
        }
    }

    if !flags.bare && !all {
        hash_line(out, "end the command batch");
        print_line(out, "batch end");
    }
}

/// Abschnitte, die auch `hardware` ausgibt.
fn print_hardware_sections(d: &mut Dump, cfg: &Config) {
    print_resource(d, cfg, Some("resources"));
    print_timer(d, cfg, Some("timer"));
    print_dma(d, cfg, Some("dma"));
    print_feature(d, cfg, Some("feature"));
}

/// Abschnitte zwischen `feature` und den `set`-Zeilen.
fn print_master_sections(d: &mut Dump, cfg: &Config) {
    print_mixer(d, cfg, Some("mixer"));
    // C-COMPAT(F-063): C fragt hier die Standardwerte ab, nicht die eigenen Regeln.
    // `diff` enthält `mmix reset` und `smix reset` deshalb nie.
    let own_mix = cfg
        .default_at::<CustomMotorMixer>(0)
        .is_some_and(|m| m.throttle != 0.0);
    d.line(!own_mix, format_args!("\r\nmmix reset\r\n"));
    // Die Überschrift `mixer` steht nur einmal: vor der ersten Zeile, die gedruckt wird.
    let mixer_default = d.default_of::<MixerConfig>(cfg, 0).map(|m| m.mixerMode);
    let mixer_equal = mixer_default == Some(cfg.get::<MixerConfig>().mixerMode);
    print_mmix(d, cfg, (d.diff && mixer_equal).then_some("mixer"));

    print_servo(d, cfg, Some("servo"));
    let mut heading = Some("servo mixer");
    let own_rules = cfg
        .default_at::<CustomServoMixers>(0)
        .is_some_and(|m| m.rate != 0);
    if !d.diff || own_rules {
        hash_line(d.out, "servo mixer");
        print_line(d.out, "smix reset\r\n");
        heading = None;
    }
    print_smix(d, cfg, heading);

    print_beeper(d, cfg, Some("beeper"));
    print_beacon(d, cfg, Some("beacon"));
    print_map(d, cfg, Some("map"));
    print_led(d, cfg, Some("led"));
    print_color(d, cfg, Some("color"));
    print_mode_color(d, cfg, Some("mode_color"));
    print_aux(d, cfg, Some("aux"));
    print_adjrange(d, cfg, Some("adjrange"));
    print_rxrange(d, cfg, Some("rxrange"));
    print_vtxtable(d, cfg, Some("vtxtable"));
    print_vtx(d, cfg, Some("vtx"));
    print_rxfail(d, cfg, Some("rxfail"));
}

/// Befehl, der ein Profil dieser Art auswählt.
fn profile_command(section: Section) -> &'static str {
    match section {
        Section::RateProfile => "rateprofile",
        Section::BatteryProfile => "battery_profile",
        _ => "profile",
    }
}

/// C: `PID_PROFILE_COUNT`, `CONTROL_RATE_PROFILE_COUNT`,
/// `BATTERY_PROFILE_COUNT`: Anzahl Elemente der Gruppe.
fn profile_count(section: Section) -> u8 {
    CLI_VALUES
        .iter()
        .find(|v| v.section == section)
        .and_then(|v| PG_META.get(v.pg as usize))
        .map_or(0, |meta| meta.count)
}

/// C: `cliProfile`, `cliRateProfile`, `cliBatteryProfile` ohne Argument.
fn print_selection(out: &mut dyn Out, section: Section, index: u8) {
    print(out, profile_command(section));
    print(out, " ");
    put_decimal(out, index as i64);
}

fn restore_selection(out: &mut dyn Out, section: Section, index: u8) {
    print(out, "\r\n# restore original ");
    print(out, profile_command(section));
    print_line(out, " selection");
    print_selection(out, section, index);
    print_linefeed(out);
}

/// C: src/main/cli/cli.c:5050 (`cliDumpPidProfile`), 5069
/// (`cliDumpRateProfile`), 5106 (`cliDumpBatteryProfile`).
fn dump_profile(
    cfg: &Config,
    prof: &Profiles,
    out: &mut dyn Out,
    flags: &Flags,
    section: Section,
    index: u8,
) {
    if index >= profile_count(section) {
        return; // Faulty values
    }
    let mut selected = Profiles { ..*prof };
    match section {
        Section::RateProfile => selected.rate = index,
        Section::BatteryProfile => selected.battery = index,
        _ => selected.pid = index,
    }
    print_linefeed(out);
    print_selection(out, section, index);
    print_linefeed(out);
    dump_values(cfg, &selected, out, flags, Some((section, index)), |s| {
        s == section
    });
}

/// C: src/main/cli/cli.c:968 (`dumpAllValues`) und 942 (`dumpPgValue`).
/// Überschrift ist die Profilauswahl `profile`, sonst `master`. Bei `diff` steht die
/// Überschrift erst vor dem ersten abweichenden Wert.
fn dump_values(
    cfg: &Config,
    prof: &Profiles,
    out: &mut dyn Out,
    flags: &Flags,
    profile: Option<(Section, u8)>,
    wanted: impl Fn(Section) -> bool,
) {
    let mut heading_pending = true;
    if !flags.diff {
        print_heading(out, profile);
        heading_pending = false;
    }
    for v in CLI_VALUES.iter().filter(|v| wanted(v.section)) {
        let pg = v.pg as usize;
        if cfg.state(pg) == PgState::Unported {
            continue;
        }
        let offset = value_offset(v, prof);
        let current = cfg.bytes(pg).get(offset..).unwrap_or_default();
        // `None`: Standardwert unbekannt, der Wert gilt als abweichend.
        let default_buf = default_group_buffer(cfg, pg);
        let default = default_buf.as_ref().and_then(|buf| buf.get(offset..));
        let equals = default.is_some_and(|def| equals_default(v, current, def));
        if flags.diff && equals {
            continue;
        }
        if heading_pending {
            print_heading(out, profile);
            heading_pending = false;
        }
        if let (true, false, Some(def)) = (flags.show_defaults, equals, default) {
            print_set(out, "#set ", flags.cmd, v, def);
        }
        print_set(out, "set ", flags.cmd, v, current);
    }
}

/// C: src/main/cli/cli.c:834 (`cliPrintSectionHeading`).
fn print_heading(out: &mut dyn Out, profile: Option<(Section, u8)>) {
    print(out, "\r\n# ");
    match profile {
        Some((section, index)) => print_selection(out, section, index),
        None => print(out, "master"),
    }
    print_linefeed(out);
}

fn print_set(out: &mut dyn Out, prefix: &str, cmd: &str, v: &CliValue, bytes: &[u8]) {
    print(out, prefix);
    print(out, v.name);
    print(out, " = ");
    write_value(out, cmd, v, bytes, false);
    print_linefeed(out);
}

/// C: src/main/cli/cli.c:5201 (`cliSave`): Meldung drucken, danach in
/// `bf-core` speichern; ohne `noreboot` folgt der Neustart.
#[inline(never)]
pub fn cmd_save(out: &mut dyn Out, args: &str) -> Request {
    hash_line(out, "saving");
    Request::Save {
        reboot: !args.eq_ignore_ascii_case("noreboot"),
    }
}

/// C: src/main/cli/cli.c:4497 (`cliExitCmd`).
#[inline(never)]
pub fn cmd_exit(out: &mut dyn Out, args: &str) -> Request {
    let reboot = !args.eq_ignore_ascii_case("noreboot");
    hash_line(
        out,
        if reboot {
            "leaving CLI mode, unsaved changes lost"
        } else {
            "leaving CLI mode, no reboot"
        },
    );
    Request::Exit { reboot }
}

/// C: src/main/cli/cli.c:4466 (`cliBootloader`): leeres
/// Argument oder `rom` (erste drei Zeichen,
/// gross-/kleinschreibungsunabhaengig) startet den ROM-
/// Bootloader; der Flash-Zweig des C-Originals hat hier
/// keinen `Request` und wird nicht portiert. Sonst
/// `Invalid option`.
#[inline(never)]
pub fn cmd_bl(out: &mut dyn Out, args: &str) -> Request {
    if args.is_empty()
        || args
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("rom"))
    {
        hash_line(out, "restarting in ROM bootloader mode");
        Request::BootloaderRom
    } else {
        print_error_line(out, "bl", "Invalid option");
        Request::None
    }
}
