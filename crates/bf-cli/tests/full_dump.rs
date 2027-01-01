// SPDX-License-Identifier: GPL-3.0-or-later
//! `dump` und `diff` gegen das C-Original, Zeile für Zeile, und Zurückspielen einer Sicherung.

use bf_cli::dump::{cmd_diff, cmd_dump, VersionInfo};
use bf_cli::print::Out;
use bf_cli::section::atoi;
use bf_cli::sections::{self, Board};
use bf_cli::set::cmd_set;
use bf_cli::shell::{Cmd, Shell};
use bf_cli::value::Profiles;
use bf_cli::{beeper, led, mixers, ranges, vtx};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{SystemConfig, PG_META};
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const BOARD: Board = Board {
    name: "JHEF405PRO",
    manufacturer: "JHEF",
    signature: None,
    uid: [0, 1, 2],
};

const VERSION: VersionInfo = VersionInfo {
    target: "JHEF405PRO",
    board_id: "S405",
    date: "Dec 27 2026",
    time: "16:45:00",
    revision: "f2dcc029b",
};

#[derive(Default)]
struct Capture(Vec<u8>);

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.0.push(b);
    }
    fn flush(&mut self) {}
}

fn text(cfg: &Config, command: &str) -> String {
    let sys = cfg.get::<SystemConfig>();
    let prof = Profiles {
        pid: sys.pidProfileIndex,
        rate: sys.activeRateProfile,
        battery: sys.activeBatteryProfile,
    };
    let mut out = Capture::default();
    let (name, args) = command.split_once(' ').unwrap_or((command, ""));
    let run = if name == "diff" { cmd_diff } else { cmd_dump };
    run(cfg, &prof, &VERSION, &BOARD, &mut out, args);
    String::from_utf8(out.0).expect("ASCII")
}

/// Befehlstabelle für das Zurückspielen
struct Ctx {
    cfg: Config,
    prof: Profiles,
}

type Run = fn(&mut Ctx, &mut dyn Out, &str, &str);

fn table() -> Vec<Cmd<Ctx>> {
    fn ignore(_: &mut Ctx, _: &mut dyn Out, _: &str, _: &str) {}
    macro_rules! on_cfg {
        ($f:path) => {
            |c, o, n, a| $f(&mut c.cfg, o, n, a)
        };
    }
    let list: [(&'static str, Run); 28] = [
        ("adjrange", on_cfg!(ranges::cmd_adjrange)),
        ("aux", on_cfg!(beeper::cmd_aux)),
        ("batch", ignore),
        ("battery_profile", |c, _, _, a| {
            c.prof.battery = atoi(a) as u8;
            c.cfg.get_mut::<SystemConfig>().activeBatteryProfile = c.prof.battery;
        }),
        ("beacon", on_cfg!(beeper::cmd_beacon)),
        ("beeper", on_cfg!(beeper::cmd_beeper)),
        ("board_name", ignore),
        ("color", on_cfg!(led::cmd_color)),
        ("defaults", ignore),
        ("feature", on_cfg!(sections::cmd_feature)),
        ("led", on_cfg!(led::cmd_led)),
        ("manufacturer_id", ignore),
        ("map", on_cfg!(sections::cmd_map)),
        ("mcu_id", ignore),
        ("mixer", on_cfg!(sections::cmd_mixer)),
        ("mmix", on_cfg!(mixers::cmd_mmix)),
        ("mode_color", on_cfg!(led::cmd_mode_color)),
        ("profile", |c, _, _, a| {
            c.prof.pid = atoi(a) as u8;
            c.cfg.get_mut::<SystemConfig>().pidProfileIndex = c.prof.pid;
        }),
        ("rateprofile", |c, _, _, a| {
            c.prof.rate = atoi(a) as u8;
            c.cfg.get_mut::<SystemConfig>().activeRateProfile = c.prof.rate;
        }),
        ("rxfail", on_cfg!(ranges::cmd_rxfail)),
        ("rxrange", on_cfg!(ranges::cmd_rxrange)),
        ("save", ignore),
        ("servo", on_cfg!(mixers::cmd_servo)),
        ("set", |c, o, _, a| cmd_set(&mut c.cfg, &c.prof, o, a)),
        ("signature", ignore),
        ("smix", on_cfg!(mixers::cmd_smix)),
        ("vtx", on_cfg!(vtx::cmd_vtx)),
        ("vtxtable", on_cfg!(vtx::cmd_vtxtable)),
    ];
    list.into_iter()
        .map(|(name, run)| Cmd {
            name,
            description: "",
            args: "",
            run,
        })
        .collect()
}

/// Gibt die Zeilen wie über USB ein; zurück kommt die Ausgabe.
fn enter(ctx: &mut Ctx, lines: &str) -> String {
    let table = table();
    let mut shell = Shell::new();
    let mut out = Capture::default();
    shell.enter(&mut out, true);
    for b in lines.bytes().filter(|b| *b != b'\r') {
        shell.push(b, &table, ctx, &mut out);
    }
    String::from_utf8_lossy(&out.0).into_owned()
}

fn below(rng: &mut Rng, n: u32) -> i64 {
    i64::from(rng.next_u32() % n.max(1))
}

/// Zufällige, zulässige Eingaben. Was der Befehl ablehnt, bleibt ohne Wirkung.
fn random_lines(rng: &mut Rng) -> String {
    let mut text = String::new();
    let mut add = |line: String| {
        text += &line;
        text.push('\n');
    };
    for n in 0..4 {
        add(format!("profile {n}"));
        add(format!("rateprofile {n}"));
        add(format!("battery_profile {}", n % 3));
        for v in CLI_VALUES.iter() {
            if !rng.next_u32().is_multiple_of(12) {
                continue;
            }
            let value = match v.mode {
                Mode::Direct { min, max } => {
                    (min + (i64::from(rng.next_u32()) % (max - min + 1))).to_string()
                }
                Mode::Lookup { table } => {
                    let names = LOOKUP[usize::from(table)];
                    names[below(rng, names.len() as u32) as usize].to_string()
                }
                Mode::Bitset { .. } => ["OFF", "ON"][below(rng, 2) as usize].to_string(),
                Mode::Array { len } => (0..len)
                    .map(|_| below(rng, 100).to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                Mode::String { .. } => format!("N{}", below(rng, 1000)),
                Mode::Identifier { .. } => continue,
            };
            add(format!("set {} = {value}", v.name));
        }
    }
    let mut r = |n: u32| below(rng, n);
    let us = |v: i64| 900 + 25 * v;
    for _ in 0..4 {
        let (a, b) = (r(40), r(8) + 1);
        add(format!(
            "aux {} {} {} {} {} {} 0",
            r(20),
            r(40),
            r(14),
            us(a),
            us(a + b),
            r(2)
        ));
        add(format!(
            "adjrange {} 0 {} {} {} {} {} {} {}",
            r(30),
            r(14),
            us(a),
            us(a + b),
            1 + r(33),
            r(14),
            r(200),
            r(200)
        ));
        add(format!(
            "rxrange {} {} {}",
            r(4),
            900 + r(200),
            1900 + r(200)
        ));
        add(format!(
            "rxfail {} {}",
            r(18),
            ["a", "h", "s 1300"][r(3) as usize]
        ));
        add(format!("led {} {},{}::C:{}", r(32), r(16), r(16), r(16)));
        add(format!("color {} {},{},{}", r(16), r(360), r(256), r(256)));
        add(format!("mode_color {} {} {}", r(6), r(6), r(16)));
        add(format!(
            "servo {} 1000 2000 {} {} {}",
            r(8),
            1400 + r(200),
            r(100),
            r(8) - 1
        ));
        add(format!(
            "{} {}{}",
            ["beeper", "beacon"][r(2) as usize],
            ["", "-"][r(2) as usize],
            ["RX_LOST", "RX_SET", "ARMING", "BAT_LOW", "ON_USB"][r(5) as usize]
        ));
        add(format!(
            "vtx {} {} {} {} {} {} {}",
            r(10),
            r(14),
            r(6),
            r(9),
            r(5),
            us(a),
            us(a + b)
        ));
    }
    if r(2) == 0 {
        add("mmix reset".into());
        for i in 0..1 + r(4) {
            add(format!(
                "mmix {i} 1.0 {}.{:03} -0.5 0.{:03}",
                r(2),
                r(1000),
                r(1000)
            ));
        }
    }
    if r(2) == 0 {
        add("smix reset".into());
        for i in 0..1 + r(5) {
            add(format!(
                "smix {i} {} {} {} {} {} {} {}",
                r(8),
                r(14),
                r(100) + 1,
                r(255),
                r(50),
                51 + r(49),
                r(4)
            ));
        }
    }
    if r(2) == 0 {
        for line in [
            "bands 2",
            "channels 3",
            "band 1 BOSCAM_A A FACTORY 5865 5845 5825",
            "band 2 RACE R CUSTOM 5658 5695 5732",
            "powerlevels 3",
            "powervalues 0 1 2",
            "powerlabels 25 200 MAX",
        ] {
            add(format!("vtxtable {line}"));
        }
    }
    add(format!(
        "map {}",
        ["TAER1234", "AETR1234", "RETA4321"][r(3) as usize]
    ));
    add(format!(
        "feature {}{}",
        ["", "-"][r(2) as usize],
        ["OSD", "GPS", "LED_STRIP", "SERVO_TILT"][r(4) as usize]
    ));
    add(format!("profile {}", r(4)));
    add(format!("rateprofile {}", r(4)));
    add(format!("battery_profile {}", r(3)));
    text
}

/// Gruppen, die C nicht oder in anderer Länge hat: Sie hängen vom Chip oder der Ausstattung ab.
fn foreign_groups(fc: &Fc) -> Vec<usize> {
    let own = Config::with_board(&JHEF405PRO);
    (0..PG_META.len())
        .filter(|i| {
            fc.pg(PG_META[*i].pgn)
                .is_none_or(|b| b.len() != own.bytes(*i).len())
        })
        .collect()
}

/// Startet C mit `lines` als Konfiguration und liefert die Konfiguration nach der Prüfung in C.
fn boot_with(lines: &str) -> (Fc, Config, Vec<usize>) {
    let mut ctx = Ctx {
        cfg: test_config(),
        prof: Profiles {
            pid: 0,
            rate: 0,
            battery: 0,
        },
    };
    enter(&mut ctx, lines);
    let fc = Fc::full();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&ctx.cfg);
    let foreign = foreign_groups(&fc);
    let mut cfg = Config::with_board(&JHEF405PRO);
    for (i, meta) in PG_META.iter().enumerate() {
        if let (false, Some(bytes)) = (foreign.contains(&i), fc.pg(meta.pgn)) {
            assert!(cfg.load(i, &bytes, meta.version), "PG {}", meta.pgn);
        }
    }
    (fc, cfg, foreign)
}

/// Zeilen, die sich unterscheiden dürfen: Version, Boardangaben, Belegung der Anschlüsse
/// und Einstellungen, die nur eine Seite hat. `skipped` zählt sie.
fn comparable<'a>(text: &'a str, own: &[&str], skipped: &mut usize) -> Vec<&'a str> {
    let mut lines: Vec<&str> = Vec::new();
    let mut hardware = false;
    for l in text.split("\r\n") {
        if let Some(heading) = l.strip_prefix("# ") {
            let begins = ["resources", "timer", "dma"].contains(&heading);
            // `# pin B00: TIM3 CH3 (AF2)`, `# ADC 1: DMA2 …` erläutern die Zeile davor
            hardware = begins || (hardware && heading.contains(": "));
            // Die Leerzeile davor gehört zur Überschrift
            if begins && lines.last() == Some(&"") {
                lines.pop();
            }
        }
        let start = |p: &str| l.starts_with(p);
        // Auch `###ERROR IN dump: CORRUPTED CONFIG: name = wert###` gehört zu einer Einstellung
        let setting = l
            .strip_prefix("#set ")
            .or(l.strip_prefix("set "))
            .or(l.split_once("CORRUPTED CONFIG: ").map(|(_, rest)| rest))
            .and_then(|r| r.split_once(" = "));
        let skip = hardware && !l.is_empty()
            || start("# Betaflight / ")
            || start("board_name")
            || start("manufacturer_id")
            || start("mcu_id")
            // Die Zahl der Busse hängt vom Chip ab, der Wert ist nur auf einer Seite gültig
            || start("###ERROR") && ["i2c", "spi"].iter().any(|bus| l.to_lowercase().contains(bus))
            || setting.is_some_and(|(name, _)| !own.contains(&name));
        if skip {
            *skipped += 1;
        } else {
            lines.push(l);
        }
    }
    lines
}

/// Einstellungen, die beide Seiten kennen und deren Gruppe gleich aufgebaut ist. Namen von Anschlüssen
/// (`Identifier`) fehlen: Die Vergleichsbibliothek hat kein `VCP`; `get.rs` prüft sie.
/// `scheduler_debug_task` hängt von der Zahl der eingebauten Aufgaben ab.
fn common_settings(fc: &Fc, foreign: &[usize]) -> Vec<&'static str> {
    let c = fc.cli("dump all");
    CLI_VALUES
        .iter()
        .filter(|v| !foreign.contains(&usize::from(v.pg)))
        .filter(|v| !matches!(v.mode, Mode::Identifier { .. }))
        .map(|v| v.name)
        .filter(|name| *name != "scheduler_debug_task")
        .filter(|name| c.contains(&format!("\r\nset {name} = ")))
        .collect()
}

const COMMANDS: [&str; 14] = [
    "dump",
    "dump master",
    "dump profile",
    "dump rates",
    "dump hardware",
    "dump all",
    "dump all bare",
    "diff",
    "diff master bare",
    "diff profile",
    "diff rates defaults",
    "diff hardware",
    "diff all",
    "diff all defaults",
];

/// Text von C ohne Begrüssung und Eingabeaufforderung
fn c_text(fc: &Fc, command: &str) -> String {
    let all = fc.cli(command);
    let start = format!("# {command}\r\n");
    let at = all.find(&start).expect("Echo des Befehls") + start.len();
    let body = &all[at..];
    body.strip_suffix("\r\n# ").unwrap_or(body).to_owned()
}

fn compare(seed: u32) {
    let mut rng = Rng::new(seed);
    let lines = if seed == 0 {
        String::new()
    } else {
        random_lines(&mut rng)
    };
    let (fc, cfg, foreign) = boot_with(&lines);
    let own = common_settings(&fc, &foreign);
    assert!(
        own.len() > 500,
        "nur {} gemeinsame Einstellungen",
        own.len()
    );
    for command in COMMANDS {
        let (mut skip_c, mut skip_rust) = (0, 0);
        let (c, rust) = (c_text(&fc, command), text(&cfg, command));
        let c = comparable(&c, &own, &mut skip_c);
        let rust = comparable(&rust, &own, &mut skip_rust);
        for (i, (c, rust)) in c.iter().zip(&rust).enumerate() {
            assert_eq!(rust, c, "Start {seed}, `{command}`, Zeile {i}");
        }
        assert_eq!(rust.len(), c.len(), "Start {seed}, `{command}`");
        // Die Ausnahmen dürfen nicht alles verdecken
        assert!(skip_c < 120, "{command}: {skip_c} Zeilen in C übergangen");
        assert!(c.len() > 2, "{command}: nichts verglichen");
        assert!(
            skip_rust < 420,
            "{command}: {skip_rust} Zeilen in Rust übergangen"
        );
    }
}

#[test]
fn texts_match_c() {
    for seed in 0..40 {
        compare(seed);
    }
}

#[test]
fn backup_restores_every_group() {
    for seed in 1..40 {
        let mut rng = Rng::new(seed);
        let (_, cfg, _) = boot_with(&random_lines(&mut rng));
        let backup = text(&cfg, "diff all");
        let mut ctx = Ctx {
            cfg: Config::with_board(&JHEF405PRO),
            prof: Profiles {
                pid: 0,
                rate: 0,
                battery: 0,
            },
        };
        let log = enter(&mut ctx, &format!("{backup}\n"));
        assert!(!log.contains("###ERROR"), "Start {seed}: {log}");
        for (i, meta) in PG_META.iter().enumerate() {
            let (mut got, mut want) = (ctx.cfg.bytes(i).to_vec(), cfg.bytes(i).to_vec());
            for bytes in [&mut got, &mut want] {
                match meta.name {
                    // C trägt beim Start ein, was gefunden wurde
                    "gyroConfig" => bytes[31] = 0,
                    // `configurationState`: gehört nicht zur Sicherung
                    "systemConfig" => bytes[14] = 0,
                    // Der Wert gilt nur für die Art `s` (2) und steht sonst nicht im Text
                    "rxFailsafeChannelConfigs" => {
                        for channel in bytes.chunks_mut(2).filter(|c| c[0] != 2) {
                            channel[1] = 0;
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(got, want, "Start {seed}, {}", meta.name);
        }
    }
}
