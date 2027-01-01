// SPDX-License-Identifier: GPL-3.0-or-later
//! `serial` gegen das C-Original: Ausgabe und alle Einstellungen. Der Vergleichsbuild hat UART1 bis UART8 ohne VCP,
//! das Board VCP und UART1 bis UART6; verglichen werden die gemeinsamen Schnittstellen.

use bf_cli::print::Out;
use bf_cli::serial::cmd_serial;
use bf_cli::shell::{Cmd, Shell};
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{MspConfig, PG_META};
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

struct Capture(Vec<u8>);

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.0.push(b);
    }
    fn flush(&mut self) {}
}

struct Rng(u32);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % n
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len() as u32) as usize]
    }
}

/// Alle Gruppen, in denen eine der Einstellungen von `serial` liegt.
fn groups() -> Vec<usize> {
    let mut all: Vec<usize> = CLI_VALUES
        .iter()
        .filter(|v| v.name.ends_with("_uart"))
        .map(|v| v.pg as usize)
        .collect();
    all.sort();
    all.dedup();
    all
}

fn compare(cfg: &mut Config, lines: &str) -> String {
    let fc = Fc::full();
    // VCP gibt es im Vergleichsbuild nicht
    for uart in &mut cfg.get_mut::<MspConfig>().msp_uart {
        *uart = if *uart == 20 { -1 } else { *uart };
    }
    fc.boot(cfg);
    let mut missing = Vec::new();
    for &i in &groups() {
        match fc.pg(PG_META[i].pgn) {
            Some(c) => cfg.bytes_mut(i).copy_from_slice(&c),
            None => missing.push(i),
        }
    }
    let table = [Cmd {
        name: "serial",
        description: "",
        args: "",
        run: cmd_serial as fn(&mut Config, &mut dyn Out, &str, &str),
    }];
    let mut out = Capture(Vec::new());
    let mut shell = Shell::new();
    shell.enter(&mut out, true);
    for b in lines.bytes() {
        shell.push(b, &table, cfg, &mut out);
    }
    // `settings.c` des Vergleichsbuilds kennt diese Einstellung nicht
    let text: String = String::from_utf8(out.0)
        .unwrap()
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("set osd_custom_text_baud"))
        .collect();
    let c_text = fc.cli(lines);
    for (at, (rust, c)) in text.lines().zip(c_text.lines()).enumerate() {
        let before: Vec<_> = text.lines().take(at).collect();
        assert_eq!(rust, c, "nach {:?}", &before[at.saturating_sub(30)..]);
    }
    assert_eq!(text.len(), c_text.len());
    println!(
        "nicht im Vergleichsbuild: {:?}",
        missing.iter().map(|i| PG_META[*i].name).collect::<Vec<_>>()
    );
    for i in groups().into_iter().filter(|i| !missing.contains(i)) {
        let c = fc.pg(PG_META[i].pgn).unwrap();
        assert_eq!(cfg.bytes(i), c, "{}: {lines}", PG_META[i].name);
    }
    text
}

/// Setzt alle Schnittstellen, Protokolle und Baudraten zufällig auf erlaubte Werte.
fn scramble(cfg: &mut Config, rng: &mut Rng) {
    for v in CLI_VALUES.iter() {
        let value = match v.mode {
            Mode::Identifier { .. } if rng.below(3) == 0 => 255,
            Mode::Identifier { .. } => 51 + rng.below(6) as u8,
            Mode::Lookup { table }
                if [
                    "_baud",
                    "_protocol",
                    "vtx_type",
                    "displayport_device",
                    "_hardware",
                ]
                .iter()
                .any(|end| v.name.ends_with(end))
                    && groups().contains(&(v.pg as usize)) =>
            {
                rng.below(LOOKUP[table as usize].len() as u32) as u8
            }
            _ => continue,
        };
        cfg.bytes_mut(v.pg as usize)[v.offset as usize] = value;
    }
}

#[test]
fn shows_the_same_claims_as_c() {
    let mut rng = Rng(77);
    let mut settings = std::collections::BTreeSet::new();
    for _ in 0..60 {
        let mut cfg = test_config();
        scramble(&mut cfg, &mut rng);
        let text = compare(&mut cfg, "serial\n");
        for line in text.lines().filter(|l| l.starts_with("set ")) {
            settings.insert(line.split(' ').nth(1).unwrap().to_string());
        }
    }
    println!("{settings:?}");
    assert!(settings.len() > 25, "{settings:?}");
}

#[test]
fn takes_old_lines_like_c() {
    let mut rng = Rng(5);
    let ports = ["UART1", "uart2", "53", "0", "3", "UART6", "55", "UART4"];
    let masks = [
        "0",
        "1",
        "2",
        "4",
        "8",
        "16",
        "32",
        "64",
        "128",
        "129",
        "512",
        "1024",
        "2048",
        "4096",
        "8192",
        "16384",
        "32768",
        "65536",
        "131072",
        "131073",
        "262144",
        "33",
        "x",
        "-1",
        "+64",
        "4294967295",
    ];
    let rates = [
        "115200", "115200", "115200", "57600", "0", "9600", "230400", "1000000", "460800",
        "250000", "77",
    ];
    let (mut ok, mut count, mut parse) = (0, 0, 0);
    for _ in 0..40 {
        let mut cfg = test_config();
        if rng.below(2) == 0 {
            scramble(&mut cfg, &mut rng);
        }
        let mut lines = String::new();
        for _ in 0..12 {
            lines += &format!("serial {} {}", rng.pick(&ports), rng.pick(&masks));
            for _ in 0..[4, 4, 4, 4, 5, 3][rng.below(6) as usize] {
                lines += &format!(" {}", rng.pick(&rates));
            }
            lines += "\nserial\n";
        }
        let text = compare(&mut cfg, &lines);
        ok += text.matches("deprecated").count();
        count += text.matches("COUNT").count();
        parse += text.matches("PARSING").count();
    }
    println!("{ok} {count} {parse}");
    assert!(ok > 50 && count > 50 && parse > 5, "{ok} {count} {parse}");
}

#[test]
fn refuses_the_same_lines_as_c() {
    let mut lines = String::new();
    for args in [
        "NONE",
        "-1",
        "foo",
        "UART1",
        "UART1 64",
        "99 1 115200 57600 0 115200",
        "UART1x 1",
        "1x 1",
        "19 0",
        "30 1 115200 57600 0 115200",
        "52 64 115200 57600 0 115200",
        "1  64 115200 57600 0 115200",
        "UART3  115200 57600 0 115200",
        "UART3 64 115200 57600 0 115200 ",
        "4294967295 1",
        "+1 64 115200 57600 0 115200",
        "UART2 64 9600 9600 0 19200",
        "UART2 64 1000000 230400 460800 2470000",
        "UART2 64 1500000 57600 0 115200",
        "UART2 64 115200 250000 0 115200",
        "UART2 64 115200 57600 500000 115200",
        "UART2 64 115200 57600 0 9600",
        "UART2 64 0 57600 0 115200",
        "UART2 64 115200x 57600 0 115200",
        "VTX",
    ] {
        lines += &format!("serial {args}\n");
    }
    compare(&mut test_config(), &lines);
}
