// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Vergleich der Befehle `mmix`, `servo` und `smix` sowie ihrer Abschnitte
//! in `dump` und `diff` zwischen Rust und dem C-Orakel.

use bf_cli::mixers::{cmd_mmix, cmd_servo, cmd_smix, print_mmix, print_servo, print_smix};
use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_cli::shell::{Cmd, Shell};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{CustomMotorMixer, CustomServoMixers, ServoParams, PG_META};
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

struct Capture {
    bytes: Vec<u8>,
}

impl Capture {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.bytes.push(b);
    }

    fn flush(&mut self) {}
}

struct Ctx {
    cfg: Config,
}

fn run_mmix(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mmix(&mut ctx.cfg, out, name, args);
}

fn run_servo(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_servo(&mut ctx.cfg, out, name, args);
}

fn run_smix(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_smix(&mut ctx.cfg, out, name, args);
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "mmix",
            description: "mmix",
            args: "",
            run: run_mmix,
        },
        Cmd {
            name: "servo",
            description: "servo",
            args: "",
            run: run_servo,
        },
        Cmd {
            name: "smix",
            description: "smix",
            args: "",
            run: run_smix,
        },
    ]
}

fn run_rust(lines: &str, ctx: &mut Ctx) -> String {
    let mut shell = Shell::new();
    let table = table();
    let mut out = Capture::new();
    shell.enter(&mut out, true);
    for byte in lines.as_bytes() {
        shell.push(*byte, &table, ctx, &mut out);
    }
    String::from_utf8_lossy(&out.bytes).into_owned()
}

/// Beide Seiten starten von derselben Konfiguration und erhalten dieselben
/// Zeilen. Der Text muss Zeichen für Zeichen übereinstimmen, und die
/// geänderten Gruppen 4 (`customMotorMixer`), 21 (`customServoMixers`)
/// und 42 (`servoParams`) müssen in beiden Konfigurationen dieselben
/// Bytes haben.
fn compare(lines: &str, make_cfg: &dyn Fn() -> Config) {
    let mut ctx = Ctx { cfg: make_cfg() };
    let rust_text = run_rust(lines, &mut ctx);
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&make_cfg());
    let c_text = fc.cli(lines);
    assert_eq!(rust_text, c_text, "Zeilen:\n{lines}");
    for pgn in [4u16, 21, 42] {
        let index = PG_META.iter().position(|m| m.pgn == pgn).expect("PGN");
        assert_eq!(
            ctx.cfg.bytes(index),
            fc.pg(pgn).expect("C-Gruppe"),
            "PGN {pgn} nach:\n{lines}"
        );
    }
}

fn base_cfg() -> Config {
    test_config()
}

#[test]
fn mmix_without_argument() {
    compare("mmix\n", &base_cfg);
}

#[test]
fn mmix_reset_and_load() {
    compare(
        "mmix reset\nmmix load TRI\nmmix load QUADX\nmmix load BI\nmmix load quadx\nmmix load AIRPLANE\nmmix load HELI_120_CCPM\nmmix load GIMBAL\nmmix load FLYING_WING\nmmix load CUSTOM\nmmix load ZZZ\nmmix load\nmmix reset\n",
        &base_cfg,
    );
}

#[test]
fn mmix_set_and_invalid() {
    compare(
        "mmix 0 1 0.5 -0.5 0\nmmix 1 1 1 1 1\nmmix 7 1 1 1 1\nmmix 8 1 1 1 1\nmmix -1 1 1 1 1\nmmix 0 10 10 10 10\nmmix 0 10.5 0 0 0\nmmix 0 -10 0 0 0\nmmix 0 1 2 3\nmmix 0 1 2 3 4 5\nmmix 0 x 0 0 0\nmmix 0 inf 0 0 0\nmmix 0 nan 0 0 0\nmmix 0 1.5 2.25 -3.125 0.001\nmmix reset\nmmix\n",
        &base_cfg,
    );
}

#[test]
fn servo_without_argument() {
    compare("servo\n", &base_cfg);
}

#[test]
fn servo_set_and_invalid() {
    compare(
        "servo 0 1000 2000 1500 50 0\nservo 7 500 2500 1000 -100 17\nservo 8 500 2500 1000 0 0\nservo -1 500 2500 1000 0 0\nservo 0 499 2500 1000 0 0\nservo 0 500 2501 1000 0 0\nservo 0 500 2500 499 0 0\nservo 0 500 2500 2501 0 0\nservo 0 2000 1000 1500 0 0\nservo 0 500 2500 1000 101 0\nservo 0 500 2500 1000 -101 0\nservo 0 500 2500 1000 0 18\nservo 0 500 2500 1000 0 -1\nservo 0 500 2500 1000 0\nservo 0 500 2500 1000 0 0 1\nservo 0 500 2500 1000 0 x\nservo 0 500 2500 1000 0 0x\nservo 0 500 2500 1000 0 - 1\nservo 0 500 2500 1000 0 99999\nservo\n",
        &base_cfg,
    );
}

#[test]
fn smix_without_argument_and_reset() {
    compare("smix\nsmix reset\nsmix\n", &base_cfg);
}

#[test]
fn smix_load() {
    compare(
        "smix load TRI\nsmix load BI\nsmix load GIMBAL\nsmix load FLYING_WING\nsmix load AIRPLANE\nsmix load HELI_120_CCPM\nsmix load DUALCOPTER\nsmix load SINGLECOPTER\nsmix load QUADX\nsmix load CUSTOM\nsmix load ZZZ\nsmix load\nsmix reset\n",
        &base_cfg,
    );
}

#[test]
fn smix_reverse() {
    compare(
        "smix reverse\nsmix reverse 0 0 r\nsmix reverse 0 0 n\nsmix reverse 3 12 r\nsmix reverse 7 12 n\nsmix reverse 8 0 r\nsmix reverse 0 13 r\nsmix reverse 0 -1 r\nsmix reverse 0 0 x\nsmix reverse 0 0\nsmix reverse 0\nsmix reverse 0 0 r extra\nsmix reverse 0 0 r\nsmix\n",
        &base_cfg,
    );
}

#[test]
fn smix_set_and_invalid() {
    compare(
        "smix 0 3 0 100 0 0 100 0\nsmix 15 7 12 -100 255 0 100 3\nsmix 16 0 0 100 0 0 100 0\nsmix -1 0 0 100 0 0 100 0\nsmix 0 8 0 100 0 0 100 0\nsmix 0 0 13 100 0 0 100 0\nsmix 0 0 0 101 0 0 100 0\nsmix 0 0 0 -101 0 0 100 0\nsmix 0 0 0 100 256 0 100 0\nsmix 0 0 0 100 0 -1 100 0\nsmix 0 0 0 100 0 0 101 0\nsmix 0 0 0 100 0 100 100 0\nsmix 0 0 0 100 0 50 50 0\nsmix 0 0 0 100 0 0 100 4\nsmix 0 0 0 100 0 0 100\nsmix 0 0 0 100 0 0 100 0 1\nsmix 0 0 0 100 0 0 100 x\nsmix 0 0 0 100 0 0 100 0\nsmix\n",
        &base_cfg,
    );
}

/// Alle 27 Mixer-Namen auf der mmix-Seite, inklusive der Einträge, bei
/// denen C `motor == NULL` hat trotz `motorCount > 0` (SINGLECOPTER,
/// CUSTOMAIRPLANE, CUSTOMTRI): dort kopiert C nichts.
#[test]
fn mmix_load_all_names() {
    compare(
        "mmix load TRI\nmmix load QUADP\nmmix load QUADX\nmmix load BI\nmmix load GIMBAL\nmmix load Y6\nmmix load HEX6\nmmix load FLYING_WING\nmmix load Y4\nmmix load HEX6X\nmmix load OCTOX8\nmmix load OCTOFLATP\nmmix load OCTOFLATX\nmmix load AIRPLANE\nmmix load HELI_120_CCPM\nmmix load HELI_90_DEG\nmmix load VTAIL4\nmmix load HEX6H\nmmix load PPM_TO_SERVO\nmmix load DUALCOPTER\nmmix load SINGLECOPTER\nmmix load ATAIL4\nmmix load CUSTOM\nmmix load CUSTOMAIRPLANE\nmmix load CUSTOMTRI\nmmix load QUADX1234\nmmix load OCTOX8P\nmmix reset\nmmix\n",
        &base_cfg,
    );
}

/// Alle 27 Mixer-Namen auf der smix-Seite. OCTOX8P ist dabei der Fall,
/// bei dem C ausserhalb der Tabelle `servoMixers` liest (dort nur 27
/// Eintraege fuer 27 Modi, servos.c:190-218); im Orakel-Build ist das
/// folgende Byte 0, darum verhaltensgleich.
#[test]
fn smix_load_all_names() {
    compare(
        "smix load TRI\nsmix load QUADP\nsmix load QUADX\nsmix load BI\nsmix load GIMBAL\nsmix load Y6\nsmix load HEX6\nsmix load FLYING_WING\nsmix load Y4\nsmix load HEX6X\nsmix load OCTOX8\nsmix load OCTOFLATP\nsmix load OCTOFLATX\nsmix load AIRPLANE\nsmix load HELI_120_CCPM\nsmix load HELI_90_DEG\nsmix load VTAIL4\nsmix load HEX6H\nsmix load PPM_TO_SERVO\nsmix load DUALCOPTER\nsmix load SINGLECOPTER\nsmix load ATAIL4\nsmix load CUSTOM\nsmix load CUSTOMAIRPLANE\nsmix load CUSTOMTRI\nsmix load QUADX1234\nsmix load OCTOX8P\nsmix reset\nsmix\n",
        &base_cfg,
    );
}

/// `servoMixerLoadMix` loescht nur targetChannel/inputSource/rate/box;
/// speed/min/max bleiben erhalten (C servos.c:318). Der Vergleich der
/// Gruppenbytes nach `smix load QUADX` diskriminiert das: Regel 1 behaelt
/// speed 7, min 10, max 90. `smix load TRI` ueberschreibt Regel 0 dann
/// vollstaendig mit den Tabellenwerten.
#[test]
fn smix_load_keeps_speed_min_max() {
    compare(
        "smix 0 3 0 100 5 50 80 2\nsmix 1 4 1 -100 7 10 90 3\nsmix load QUADX\nsmix load TRI\n",
        &base_cfg,
    );
}

/// Namenspräfixe und Gross-/Kleinschreibung bei `load`.
#[test]
fn load_prefix_and_case() {
    compare(
        "mmix load TR\nmmix load Q\nmmix load customairplane\nmmix load CUSTOMA\nmmix load OCTOX8p\nmmix load X\nsmix load TR\nsmix load Q\nsmix load customtri\nsmix load X\n",
        &base_cfg,
    );
}

/// Zahlenformen bei den mmix-Gewichten: Exponent, führender/nachgestellter
/// Punkt, Vorzeichen, mehrere Punkte, Unendlich/NaN über den Exponenten,
/// negative Null, Rundungsgrenzen von ftoa.
#[test]
fn mmix_weight_forms() {
    compare(
        "mmix 0 1e1 0 0 0\nmmix 0 1e2 0 0 0\nmmix 0 -1e1 0 0 0\nmmix 0 .5 0 0 0\nmmix 0 5. 0 0 0\nmmix 0 +1 0 0 0\nmmix 0 1.5.2 0 0 0\nmmix 0 1e39 0 0 0\nmmix 0 0e999 0 0 0\nmmix 0 -0 0 0 0\nmmix 0 1 -0 0 0\nmmix 0 1.2345 2.6755 -9.9995 9.9995\nmmix 0 10.0001 0 0 0\nmmix 0 -10.0001 0 0 0\nmmix 0 0.0005 0 0 0\nmmix reset\nmmix\n",
        &base_cfg,
    );
}

/// Sonderformen in der servo-Zahlenliste: alleinstehendes Minus, doppeltes
/// Minus, Buchstabensuffix, Plus, Grenzwerte.
#[test]
fn servo_edge_forms() {
    compare(
        "servo 0 500 2500 1000 0 -\nservo 0 500 2500 1000 0 --1\nservo 0 500 2500 1000 0 -1x\nservo 0 500 2500 1000 0 +1\nservo 1 500 2500 1500 100 17\nservo 1 500 2500 1500 -100 0\nservo 2 500 2500 500 -100 17\nservo 2 2500 500 1500 0 0\nservo\n",
        &base_cfg,
    );
}

/// Sonderformen bei `smix reverse`: grosses R, mehrbuchstabiges drittes
/// Wort, Befehlspräfix, doppelte Leerzeichen, Grenzwerte, Extra-Argumente.
#[test]
fn smix_reverse_edges() {
    compare(
        "smix reverse 0 0 R\nsmix reverse 0 0 rr\nsmix reversed 0 0 r\nsmix reverse  0  0  r\nsmix reverse 7 13 r\nsmix reverse 8 0 r\nsmix reverse 0 14 r\nsmix reverse -1 0 r\nsmix reverse 0 -1 r\nsmix reverse 0 0 n extra\nsmix reverse 0 0\nsmix reverse\nsmix\n",
        &base_cfg,
    );
}

/// Grenzwerte und Sonderfälle bei den smix-Regeln: Rate 0 (Regel wird
/// beim Drucken übersprungen), min == max, Box-Grenze, Regel 15/16.
#[test]
fn smix_rule_edges() {
    compare(
        "smix 0 0 0 0 0 0 100 0\nsmix 1 7 13 100 255 99 100 3\nsmix 2 0 0 -100 0 0 1 0\nsmix 3 0 0 100 0 100 100 0\nsmix 4 0 0 100 0 0 100 3\nsmix 5 0 0 100 0 0 100 4\nsmix 15 7 13 -100 255 0 100 3\nsmix 16 0 0 100 0 0 100 0\nsmix\nsmix reset\nsmix\n",
        &base_cfg,
    );
}

/// Vorzeichen und führende Nullen in Indizes, doppelte Leerzeichen.
#[test]
fn index_forms_and_spaces() {
    compare(
        "mmix +1 1 1 1 1\nmmix 07 1 1 1 1\nmmix  load  TRI\nsmix +0 0 0 100 0 0 100 0\nsmix 00 0 0 100 0 0 100 0\nservo 0 500 2500 1000 0 0\nmmix reset\nsmix reset\n",
        &base_cfg,
    );
}

/// Drucken bricht am ersten leeren Eintrag ab: Motor 1 und 2 sind gesetzt,
/// Motor 0 bleibt leer, darum druckt `mmix` nichts.
#[test]
fn mmix_motor_after_empty_motor() {
    compare(
        "mmix 1 1 1 1 1\nmmix 2 0.5 0.5 0.5 0.5\nmmix\nmmix reset\n",
        &base_cfg,
    );
}

/// Wie bei mmix: Regel 1 und 2 gesetzt, Regel 0 leer (Rate 0), darum
/// druckt `smix` nichts.
#[test]
fn smix_rule_after_empty_rule() {
    compare(
        "smix 1 3 0 100 0 0 100 0\nsmix 2 4 1 100 0 0 100 0\nsmix\nsmix reset\n",
        &base_cfg,
    );
}

/// Zeilen ueber der Puffergrenze (255 Byte): beide Seiten kuerzen gleich,
/// danach gelten dieselben Regeln (Namensvergleich, Leerzeichen am Ende).
#[test]
fn long_lines() {
    let long_name = format!("mmix load {}\n", "T".repeat(291));
    let long_spaces = format!("mmix 0 1 1 1 1{}\nmmix\n", " ".repeat(300));
    compare(&(long_name + &long_spaces), &base_cfg);
}

/// Deterministischer Zufallsgenerator (xorshift32).
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

const TOKENS: &[&str] = &[
    "mmix",
    "servo",
    "smix",
    "reset",
    "load",
    "reverse",
    "TRI",
    "QUADX",
    "BI",
    "AIRPLANE",
    "FLYING_WING",
    "GIMBAL",
    "HELI_120_CCPM",
    "DUALCOPTER",
    "SINGLECOPTER",
    "CUSTOM",
    "ZZZ",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "7",
    "8",
    "9",
    "16",
    "17",
    "18",
    "-1",
    "-100",
    "100",
    "101",
    "500",
    "2500",
    "9999",
    "r",
    "n",
    "x",
    "1.5",
    "-0.5",
    "10",
    "10.5",
    "0.0",
    "-10",
];

#[test]
fn random_lines() {
    let mut rng = Rng(0x1234_5678);
    let mut lines = String::new();
    for _ in 0..500 {
        let count = 1 + (rng.next() % 7) as usize;
        for i in 0..count {
            if i > 0 {
                lines.push(' ');
                if rng.next().is_multiple_of(8) {
                    lines.push(' ');
                }
            }
            lines.push_str(TOKENS[(rng.next() as usize) % TOKENS.len()]);
        }
        lines.push('\n');
    }
    compare(&lines, &base_cfg);
}

/// Abschnitt eines `diff`-Ausgangs: von der Überschrift bis zur nächsten.
fn section_of(text: &str, heading: &str) -> String {
    let start = text.find(&format!("\r\n# {heading}")).expect("Überschrift");
    let rest = &text[start + 2..];
    let end = rest[1..].find("\r\n# ").map_or(rest.len(), |at| at + 1);
    rest[..end].to_owned()
}

fn dump_section(cfg: &Config, _heading: &str, print: &dyn Fn(&mut Dump, &Config)) -> String {
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print(&mut d, cfg);
    let mut text = String::from_utf8_lossy(&out.bytes).into_owned();
    // Wie `section_of`: das führende `\r\n` der Überschrift wird entfernt.
    if text.starts_with("\r\n") {
        text.drain(0..2);
    }
    text
}

fn c_diff_section(cfg: &Config, heading: &str) -> String {
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(cfg);
    section_of(&fc.cli("diff master defaults"), heading)
}

/// `printConfig` druckt vor `printMotorMix`/`printServoMix` die Zeilen
/// `mmix reset` / `smix reset` selbst; sie gehoeren nicht zu den
/// Abschnittsfunktionen und werden aus dem C-Ausschnitt entfernt.
fn without_reset_line(section: String, reset: &str) -> String {
    section.replace(&format!("\r\n{reset}\r\n"), "")
}

fn mmix_cfg() -> Config {
    let mut cfg = base_cfg();
    let mix = cfg.get_at_mut::<CustomMotorMixer>(0);
    mix.throttle = 1.0;
    mix.roll = 0.5;
    mix.pitch = -0.5;
    mix.yaw = 0.0;
    cfg
}

fn servo_cfg() -> Config {
    let mut cfg = base_cfg();
    let servo = cfg.get_at_mut::<ServoParams>(0);
    servo.min = 1000;
    servo.max = 2000;
    servo.middle = 1500;
    servo.rate = 50;
    servo.forwardFromChannel = 0;
    cfg.get_at_mut::<ServoParams>(1).reversedSources = 0b101;
    cfg
}

fn smix_cfg() -> Config {
    let mut cfg = base_cfg();
    let rule = cfg.get_at_mut::<CustomServoMixers>(0);
    rule.targetChannel = 3;
    rule.inputSource = 0;
    rule.rate = 100;
    rule.speed = 0;
    rule.min = 0;
    rule.max = 100;
    rule.r#box = 0;
    cfg
}

#[test]
fn print_mmix_diff() {
    let cfg = mmix_cfg();
    // C: `printConfig` uebergibt `mixerHeadingStr` ("mixer") an
    // `printMotorMix`.
    let rust = dump_section(&cfg, "mixer", &|d, c| print_mmix(d, c, Some("mixer")));
    assert_eq!(
        rust,
        without_reset_line(c_diff_section(&cfg, "mixer"), "mmix reset")
    );
}

#[test]
fn print_servo_diff() {
    let cfg = servo_cfg();
    let rust = dump_section(&cfg, "servo", &|d, c| print_servo(d, c, Some("servo")));
    assert_eq!(rust, c_diff_section(&cfg, "servo"));
}

#[test]
fn print_smix_diff() {
    let cfg = smix_cfg();
    // C: `printConfig` uebergibt `servoMixHeadingStr` ("servo mixer") an
    // `printServoMix`.
    let rust = dump_section(&cfg, "servo mixer", &|d, c| {
        print_smix(d, c, Some("servo mixer"))
    });
    assert_eq!(
        rust,
        without_reset_line(c_diff_section(&cfg, "servo mixer"), "smix reset")
    );
}

/// Mehrere Motoren gesetzt: Schleife laeuft ueber den ersten Eintrag
/// hinaus, Ueberschrift genau einmal.
#[test]
fn print_mmix_diff_multi() {
    let mut cfg = base_cfg();
    for (i, (t, r, p, y)) in [
        (1.0f32, 0.5f32, -0.5f32, 0.25f32),
        (0.5, -1.0, 1.0, -0.25),
        (0.25, 0.0, 0.0, 1.0),
    ]
    .iter()
    .enumerate()
    {
        let mix = cfg.get_at_mut::<CustomMotorMixer>(i);
        mix.throttle = *t;
        mix.roll = *r;
        mix.pitch = *p;
        mix.yaw = *y;
    }
    let rust = dump_section(&cfg, "mixer", &|d, c| print_mmix(d, c, Some("mixer")));
    assert_eq!(
        rust,
        without_reset_line(c_diff_section(&cfg, "mixer"), "mmix reset")
    );
}

/// Mehrere Servoregeln gesetzt, mit Werten ungleich den Null-Standardwerten
/// in allen Feldern (speed, min, max, box).
#[test]
fn print_smix_diff_multi() {
    let mut cfg = base_cfg();
    for (i, rule) in [
        (3u8, 0u8, 100i8, 7u8, 10i8, 90i8, 1u8),
        (4, 1, -100, 0, 0, 100, 0),
        (5, 2, 50, 255, 20, 80, 3),
    ]
    .iter()
    .enumerate()
    {
        let r = cfg.get_at_mut::<CustomServoMixers>(i);
        r.targetChannel = rule.0;
        r.inputSource = rule.1;
        r.rate = rule.2;
        r.speed = rule.3;
        r.min = rule.4;
        r.max = rule.5;
        r.r#box = rule.6;
    }
    let rust = dump_section(&cfg, "servo mixer", &|d, c| {
        print_smix(d, c, Some("servo mixer"))
    });
    assert_eq!(
        rust,
        without_reset_line(c_diff_section(&cfg, "servo mixer"), "smix reset")
    );
}
