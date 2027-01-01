// SPDX-License-Identifier: GPL-3.0-or-later
//! Die CLI des C-Originals läuft am PC und nennt nur Abweichungen vom Board-Standard.
use bf_config::{boards::jhef405pro::JHEF405PRO, pg::Config};
use bf_oracle_fc::{flight::*, Fc};

fn cli(lines: &str) -> String {
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&test_config());
    fc.cli(lines)
}

#[test]
fn diff_lists_only_changes() {
    let out = cli("diff all");
    assert!(out.contains("aux 0 0 0 "), "{out}");
    assert!(!out.contains("\nresource "), "{out}");
}

#[test]
fn dump_has_every_section() {
    let out = cli("dump all");
    for s in [
        "feature ",
        "mixer ",
        "servo ",
        "beeper ",
        "beacon ",
        "map ",
        "led ",
        "color ",
        "mode_color ",
        "aux ",
        "adjrange ",
        "rxrange ",
        "rxfail ",
        "set ",
        "profile 0",
        "rateprofile 0",
    ] {
        assert!(out.lines().any(|l| l.starts_with(s)), "{s} fehlt");
    }
}
