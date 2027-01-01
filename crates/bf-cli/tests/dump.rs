// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::dump::{
    cmd_bl, cmd_diff, cmd_dump, cmd_exit, cmd_save, cmd_version, Request, VersionInfo,
};
use bf_cli::print::Out;
use bf_cli::sections::Board;
use bf_cli::value::Profiles;
use bf_config::gen_cli::{CliValue, Section, VarType, CLI_VALUES};
use bf_config::gen_pg::{ResetKind, PG_META};
use bf_config::pg::Config;

struct Capture {
    buf: Vec<u8>,
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.buf.push(b);
    }
    fn flush(&mut self) {}
}

fn capture() -> Capture {
    Capture { buf: Vec::new() }
}

fn as_str(c: &Capture) -> &str {
    std::str::from_utf8(&c.buf).unwrap()
}

fn profiles() -> Profiles {
    Profiles {
        pid: 0,
        rate: 0,
        battery: 0,
    }
}

fn version_info() -> VersionInfo<'static> {
    VersionInfo {
        target: "F405",
        board_id: "test",
        date: "2026-12-02",
        time: "12:34:56",
        revision: "abc1234",
    }
}

fn board() -> Board<'static> {
    Board {
        name: "TESTBOARD",
        manufacturer: "TEST",
        signature: None,
        uid: [0x11111111, 0x22222222, 0x33333333],
    }
}

fn set_lines(text: &str) -> Vec<&str> {
    text.split("\r\n")
        .filter(|line| line.starts_with("set "))
        .collect()
}

fn set_names(text: &str) -> Vec<&str> {
    set_lines(text)
        .iter()
        .map(|line| {
            let rest = line.strip_prefix("set ").unwrap_or(line);
            rest.split(" = ").next().unwrap_or("")
        })
        .collect()
}

fn load_group(cfg: &mut Config, idx: usize) {
    let meta = &PG_META[idx];
    let data = vec![1u8; (meta.count as usize) * (meta.elem_size as usize)];
    assert!(cfg.load(idx, &data, meta.version), "load group {idx}");
}

fn load_all_groups(cfg: &mut Config) {
    for idx in 0..PG_META.len() {
        load_group(cfg, idx);
    }
}

fn load_function_groups(cfg: &mut Config) {
    for (idx, meta) in PG_META.iter().enumerate() {
        if matches!(meta.reset, ResetKind::Function) {
            load_group(cfg, idx);
        }
    }
}

fn names_for_section(section: Section) -> Vec<String> {
    CLI_VALUES
        .iter()
        .filter(|v| v.section == section)
        .map(|v| v.name.to_string())
        .collect()
}

/// Reihenfolge von `dump`: master samt Hardware, dann die Profile.
fn in_dump_order(filter: impl Fn(&CliValue) -> bool) -> Vec<String> {
    let mut values: Vec<&CliValue> = CLI_VALUES.iter().filter(|v| filter(v)).collect();
    values.sort_by_key(|v| match v.section {
        Section::Master | Section::Hardware => 0,
        Section::Profile => 1,
        Section::RateProfile => 2,
        Section::BatteryProfile => 3,
    });
    values.iter().map(|v| v.name.to_string()).collect()
}

fn text_of(cfg: &Config, prof: &Profiles, args: &str, diff: bool) -> String {
    let mut out = capture();
    let cmd = if diff { cmd_diff } else { cmd_dump };
    cmd(cfg, prof, &version_info(), &board(), &mut out, args);
    as_str(&out).to_owned()
}

fn dump_set_names(cfg: &Config, args: &str) -> Vec<String> {
    let mut out = capture();
    cmd_dump(cfg, &profiles(), &version_info(), &board(), &mut out, args);
    set_names(as_str(&out))
        .into_iter()
        .map(|s| s.to_string())
        .collect()
}

fn diff_set_names(cfg: &Config, args: &str) -> Vec<String> {
    let mut out = capture();
    cmd_diff(cfg, &profiles(), &version_info(), &board(), &mut out, args);
    set_names(as_str(&out))
        .into_iter()
        .map(|s| s.to_string())
        .collect()
}

#[test]
fn version_line() {
    let mut out = capture();
    cmd_version(&version_info(), &mut out);
    assert_eq!(
        as_str(&out),
        "# Betaflight / F405 (test) 2026.12.2 2026-12-02 / 12:34:56 (abc1234) MSP API: 1.49\r\n"
    );
}

#[test]
fn dump_contains_version_batch_and_board_info() {
    let mut cfg = Config::new();
    cfg.reset_all();
    let mut out = capture();
    cmd_dump(&cfg, &profiles(), &version_info(), &board(), &mut out, "");
    let text = as_str(&out);
    assert!(text.contains("# version\r\n"));
    assert!(text.contains(
        "# Betaflight / F405 (test) 2026.12.2 2026-12-02 / 12:34:56 (abc1234) MSP API: 1.49\r\n"
    ));
    assert!(text.contains("# start the command batch\r\nbatch start\r\n"));
    assert!(text.contains("board_name TESTBOARD\r\n"));
    assert!(text.contains("manufacturer_id TEST\r\n"));
    assert!(text.contains("# end the command batch\r\nbatch end\r\n"));
    // Die Zeile `# rust port:` entfällt.
    assert!(!text.contains("# rust port:"));
}

#[test]
fn dump_all_contains_mcu_id_signature_and_save() {
    let mut cfg = Config::new();
    cfg.reset_all();
    let mut out = capture();
    cmd_dump(
        &cfg,
        &profiles(),
        &version_info(),
        &board(),
        &mut out,
        "all",
    );
    let text = as_str(&out);
    assert!(text.contains("mcu_id 111111112222222233333333\r\n"));
    assert!(text.contains("signature \r\n"));
    assert!(text.contains("# save configuration\r\nsave"));
    // `save` ohne Zeilenende, danach kein `batch end`.
    assert!(!text.contains("batch end"));
}

#[test]
fn dump_all_bare_has_no_batch_and_no_save() {
    let mut cfg = Config::new();
    cfg.reset_all();
    let mut out = capture();
    cmd_dump(
        &cfg,
        &profiles(),
        &version_info(),
        &board(),
        &mut out,
        "all bare",
    );
    let text = as_str(&out);
    assert!(!text.contains("batch start"));
    assert!(!text.contains("batch end"));
    assert!(!text.contains("save configuration"));
    assert!(!text.contains("mcu_id"));
    assert!(!text.contains("signature"));
    assert!(!text.contains("restore original"));
}

#[test]
fn diff_all_contains_defaults_nosave() {
    let mut cfg = Config::new();
    cfg.reset_all();
    let mut out = capture();
    cmd_diff(
        &cfg,
        &profiles(),
        &version_info(),
        &board(),
        &mut out,
        "all",
    );
    let text = as_str(&out);
    assert!(text.contains("# reset configuration to default settings\r\ndefaults nosave\r\n"));
}

#[test]
fn dump_master_only_and_profile_after_reset_all() {
    let mut cfg = Config::new();
    cfg.reset_all();
    let mut out = capture();
    cmd_dump(
        &cfg,
        &profiles(),
        &version_info(),
        &board(),
        &mut out,
        "master",
    );
    let master_names: Vec<&str> = CLI_VALUES
        .iter()
        .filter(|v| matches!(v.section, Section::Master | Section::Hardware))
        .filter(|v| {
            matches!(
                PG_META[v.pg as usize].reset,
                ResetKind::Template(_) | ResetKind::Zero
            )
        })
        .map(|v| v.name)
        .collect();
    assert_eq!(set_names(as_str(&out)), master_names);

    let mut out = capture();
    cmd_dump(
        &cfg,
        &profiles(),
        &version_info(),
        &board(),
        &mut out,
        "profile",
    );
    // Profile-Gruppen haben Reset-Funktion und sind nach
    // reset_all Unported: keine set-Zeilen.
    assert!(set_lines(as_str(&out)).is_empty());
}

#[test]
fn diff_after_one_change_contains_only_the_change() {
    let mut cfg = Config::new();
    cfg.reset_all();
    cfg.set_u16(75, 0, 42); // dyn_notch_min_hz, Standard 100
    let mut out = capture();
    cmd_diff(&cfg, &profiles(), &version_info(), &board(), &mut out, "");
    assert_eq!(set_lines(as_str(&out)), vec!["set dyn_notch_min_hz = 42"]);
}

#[test]
fn diff_loaded_function_group_always_prints() {
    let v = CLI_VALUES
        .iter()
        .find(|v| {
            v.section != Section::Hardware
                && matches!(v.mode, bf_config::gen_cli::Mode::Direct { min: 0, .. })
                && matches!(PG_META[v.pg as usize].reset, ResetKind::Function)
        })
        .unwrap();
    let meta = &PG_META[v.pg as usize];
    let mut cfg = Config::new();
    let data = vec![1u8; meta.count as usize * meta.elem_size as usize];
    assert!(cfg.load(v.pg as usize, &data, meta.version));
    let mut out = capture();
    cmd_diff(&cfg, &profiles(), &version_info(), &board(), &mut out, "");
    assert!(set_names(as_str(&out)).contains(&v.name));
}

#[test]
fn save_exit_bl_requests() {
    let mut out = capture();
    assert_eq!(cmd_save(&mut out, ""), Request::Save { reboot: true });
    assert_eq!(as_str(&out), "\r\n# saving\r\n");

    let mut out = capture();
    assert_eq!(
        cmd_save(&mut out, "NoReboot"),
        Request::Save { reboot: false }
    );

    let mut out = capture();
    assert_eq!(cmd_exit(&mut out, ""), Request::Exit { reboot: true });
    assert_eq!(
        as_str(&out),
        "\r\n# leaving CLI mode, unsaved changes lost\r\n"
    );

    let mut out = capture();
    assert_eq!(
        cmd_exit(&mut out, "noreboot"),
        Request::Exit { reboot: false }
    );
    assert_eq!(as_str(&out), "\r\n# leaving CLI mode, no reboot\r\n");

    let mut out = capture();
    assert_eq!(
        cmd_exit(&mut out, "NOREBOOT"),
        Request::Exit { reboot: false }
    );
    assert_eq!(as_str(&out), "\r\n# leaving CLI mode, no reboot\r\n");

    let mut out = capture();
    assert_eq!(cmd_bl(&mut out, "rom"), Request::BootloaderRom);
    assert_eq!(as_str(&out), "\r\n# restarting in ROM bootloader mode\r\n");

    let mut out = capture();
    assert_eq!(cmd_bl(&mut out, ""), Request::BootloaderRom);
    assert_eq!(as_str(&out), "\r\n# restarting in ROM bootloader mode\r\n");

    let mut out = capture();
    assert_eq!(cmd_bl(&mut out, "flash"), Request::None);
    assert_eq!(as_str(&out), "###ERROR IN bl: Invalid option###\r\n");
}

#[test]
fn dump_sections_after_loading_all_groups() {
    let mut cfg = Config::new();
    load_all_groups(&mut cfg);
    for (args, section) in [
        ("profile", Section::Profile),
        ("rates", Section::RateProfile),
        ("hardware", Section::Hardware),
        ("HARDWARE bare", Section::Hardware),
    ] {
        assert_eq!(
            dump_set_names(&cfg, args),
            names_for_section(section),
            "args={args}"
        );
    }
    // `master` ist wie ohne Angabe: master samt Hardware, aktive Profile.
    for args in ["", "unknown", "master", "MASTER\textra", "masterfoo"] {
        assert_eq!(
            dump_set_names(&cfg, args),
            in_dump_order(|_| true),
            "{args}"
        );
    }
}

/// `dump all` hat dieselben Überschriften, Leerzeilen und Profilwechsel wie
/// das C-Original (Aufzeichnung aus dem C-SITL), ab `# master`.
#[test]
fn dump_all_has_the_structure_of_the_original() {
    let golden = include_str!("../../../spec/contracts/golden/sitl-dump-all.txt");
    let golden: Vec<&str> = golden
        .lines()
        .skip_while(|l| *l != "# master")
        .take_while(|l| *l != "# save configuration")
        .filter(|l| !l.starts_with("set "))
        .collect();
    let mut cfg = Config::new();
    load_all_groups(&mut cfg);
    let text = text_of(&cfg, &profiles(), "all", false);
    let ours: Vec<&str> = text
        .split("\r\n")
        .skip_while(|l| *l != "# master")
        .take_while(|l| *l != "# save configuration")
        // `load_all_groups` füllt mit Einsen, das meldet manche Werte als ungültig.
        .filter(|l| !l.starts_with("set ") && !l.starts_with("###ERROR"))
        .collect();
    assert_eq!(ours, golden);
}

/// Jedes Profil erscheint mit seinen eigenen Werten.
#[test]
fn dump_all_prints_every_profile() {
    let mut cfg = Config::new();
    load_all_groups(&mut cfg);
    for (section, command) in [
        (Section::Profile, "profile"),
        (Section::RateProfile, "rateprofile"),
        (Section::BatteryProfile, "battery_profile"),
    ] {
        let v = CLI_VALUES
            .iter()
            .find(|v| {
                v.section == section
                    && v.ty == VarType::U8
                    && matches!(v.mode, bf_config::gen_cli::Mode::Direct { min: 0, max } if max >= 13)
            })
            .unwrap();
        let meta = &PG_META[v.pg as usize];
        for i in 0..meta.count {
            let at = v.offset as usize + i as usize * meta.elem_size as usize;
            cfg.set_u8(v.pg as usize, at, 10 + i);
        }
        let active = Profiles {
            pid: 1,
            rate: 1,
            battery: 1,
        };
        for diff in [false, true] {
            let text = text_of(&cfg, &active, "all", diff);
            for i in 0..meta.count {
                let start = text
                    .find(&format!("\r\n{command} {i}\r\n\r\n# {command} {i}\r\n"))
                    .unwrap();
                let line = format!("set {} = {}\r\n", v.name, 10 + i);
                let next = text[start..].find(&format!("set {} = ", v.name)).unwrap();
                assert!(text[start + next..].starts_with(&line), "{line}");
            }
            assert!(text.contains(&format!(
                "# restore original {command} selection\r\n{command} 1\r\n"
            )));
            // Ohne `all` nur das aktive Profil.
            let text = text_of(&cfg, &active, "", diff);
            assert_eq!(text.matches(&format!("set {} = ", v.name)).count(), 1);
            assert!(text.contains(&format!("set {} = 11\r\n", v.name)));
            assert!(!text.contains("restore original"));
        }
        assert!(!text_of(&cfg, &active, "all bare", false).contains("restore original"));
    }
}

#[test]
fn profile_out_of_range_is_skipped() {
    let mut cfg = Config::new();
    load_all_groups(&mut cfg);
    let count = |s| PG_META[CLI_VALUES.iter().find(|v| v.section == s).unwrap().pg as usize].count;
    let prof = Profiles {
        pid: count(Section::Profile),
        rate: count(Section::RateProfile),
        battery: count(Section::BatteryProfile),
    };
    for args in ["profile", "rates"] {
        assert!(set_lines(&text_of(&cfg, &prof, args, false)).is_empty());
    }
}

#[test]
fn diff_contains_batch_start_and_end() {
    let mut cfg = Config::new();
    cfg.reset_all();
    cfg.set_u16(75, 0, 42); // dyn_notch_min_hz, Standard 100
    let text = text_of(&cfg, &profiles(), "", true);
    assert!(text.contains("# start the command batch\r\nbatch start\r\n"));
    assert!(text.contains("# end the command batch\r\nbatch end\r\n"));
    assert!(text.contains("set dyn_notch_min_hz = 42\r\n"));
}

#[test]
fn diff_defaults_option_shows_default_as_comment() {
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 42);
    let text = text_of(&cfg, &profiles(), "defaults", true);
    assert!(text.contains("#set dyn_notch_min_hz = 100\r\n"));
    assert!(text.contains("set dyn_notch_min_hz = 42\r\n"));
    // `dump` zeigt den Standard ebenfalls nur bei Abweichung.
    let dump = text_of(&cfg, &profiles(), "defaults", false);
    assert_eq!(dump.matches("#set ").count(), 1);
}

#[test]
fn profile_selection_has_no_version_line() {
    let mut cfg = Config::new();
    cfg.reset_all();
    for args in ["profile", "rates"] {
        let text = text_of(&cfg, &profiles(), args, false);
        assert!(!text.contains("# version"));
        assert!(!text.contains("batch start"));
    }
}

#[test]
fn diff_after_loading_all_function_groups_prints_all_their_values() {
    let mut cfg = Config::new();
    cfg.reset_all();
    load_function_groups(&mut cfg);
    // Function-Gruppen haben keinen bekannten Standardwert: alle
    // ihre Werte werden gedruckt. Template/Zero-
    // Gruppen sind unveraendert und bleiben im diff aus.
    let expected = in_dump_order(|v| matches!(PG_META[v.pg as usize].reset, ResetKind::Function));
    assert!(!expected.is_empty());
    assert_eq!(diff_set_names(&cfg, ""), expected);
    // Die Überschrift steht nur einmal, vor dem ersten Wert.
    let text = text_of(&cfg, &profiles(), "", true);
    assert_eq!(text.matches("\r\n# master\r\n").count(), 1);
    assert_eq!(text.matches("\r\n# profile 0\r\n").count(), 1);
}

#[test]
fn diff_back_to_default_prints_nothing() {
    let mut cfg = Config::new();
    cfg.reset_all();
    cfg.set_u16(75, 0, 42); // dyn_notch_min_hz, Standard 100
    assert_eq!(
        diff_set_names(&cfg, ""),
        vec!["dyn_notch_min_hz".to_string()]
    );
    cfg.set_u16(75, 0, 100); // wieder der Standardwert
    assert!(diff_set_names(&cfg, "").is_empty());
}
