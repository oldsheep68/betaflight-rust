// SPDX-License-Identifier: GPL-3.0-or-later
//! `profile`, `rateprofile`, `battery_profile` und `simplified_tuning` gegen das C-Original: Ausgabe und Einstellungen.

use bf_cli::print::Out;
use bf_cli::profiles::{cmd_battery_profile, cmd_profile, cmd_rateprofile, cmd_simplified_tuning};
use bf_cli::shell::{Cmd, Shell};
use bf_config::gen_pg::{GyroConfig, PidProfiles};
use bf_config::pg::{find, Config};
use bf_oracle_fc::{flight::test_config, Fc};

struct Capture(Vec<u8>);

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.0.push(b);
    }
    fn flush(&mut self) {}
}

fn compare(lines: &str) -> Config {
    let mut cfg = test_config();
    for i in 0..4 {
        let p = cfg.get_at_mut::<PidProfiles>(i);
        p.simplified_master_multiplier = 110 + 10 * i as u8;
        p.simplified_dterm_filter_multiplier = 90;
        p.pid_0_P = 11;
    }
    cfg.get_mut::<GyroConfig>()
        .simplified_gyro_filter_multiplier = 120;
    let fc = Fc::new();
    fc.boot(&cfg);
    for pgn in [10, 14, 18] {
        let i = find(pgn).unwrap();
        cfg.bytes_mut(i).copy_from_slice(&fc.pg(pgn).unwrap());
    }
    let table = [
        (
            "battery_profile",
            (|c, o, n, a| {
                cmd_battery_profile(c, o, n, a);
            }) as fn(&mut Config, &mut dyn Out, &str, &str),
        ),
        ("profile", |c, o, n, a| {
            cmd_profile(c, o, n, a);
        }),
        ("rateprofile", |c, o, n, a| {
            cmd_rateprofile(c, o, n, a);
        }),
        ("simplified_tuning", cmd_simplified_tuning),
    ]
    .map(|(name, run)| Cmd {
        name,
        description: "",
        args: "",
        run,
    });
    let mut out = Capture(Vec::new());
    let mut shell = Shell::new();
    shell.enter(&mut out, true);
    for b in lines.bytes() {
        shell.push(b, &table, &mut cfg, &mut out);
    }
    assert_eq!(String::from_utf8(out.0).unwrap(), fc.cli(lines), "{lines}");
    for pgn in [10, 14, 18] {
        assert_eq!(cfg.bytes(find(pgn).unwrap()), fc.pg(pgn).unwrap(), "{pgn}");
    }
    cfg
}

#[test]
fn profile_commands_match_c() {
    for name in ["profile", "rateprofile", "battery_profile"] {
        let mut lines = format!("{name}\n");
        for arg in [
            "2",
            "3",
            "",
            "4",
            "-1",
            "1",
            "260",
            "x",
            "1 2",
            "+2",
            "99999999999",
        ] {
            lines += &format!("{name} {arg}\n{name}\n");
        }
        compare(&lines);
    }
}

#[test]
fn simplified_tuning_matches_c() {
    let cfg = compare("simplified_tuning\nsimplified_tuning foo\nsimplified_tuning apply\n");
    assert_ne!(cfg.get_at::<PidProfiles>(3).pid_0_P, 11);
    let cfg = compare("simplified_tuning DISABLE\nsimplified_tuning apply\n");
    assert_eq!(cfg.get_at::<PidProfiles>(3).pid_0_P, 11);
    assert_eq!(cfg.get::<GyroConfig>().simplified_gyro_filter, 0);
}
