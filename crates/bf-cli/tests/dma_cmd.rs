// SPDX-License-Identifier: GPL-3.0-or-later
use bf_cli::dma::print_dma;
use bf_cli::dma_cmd::cmd_dma;
use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::Config;

struct Capture {
    data: Vec<u8>,
}

impl Capture {
    fn new() -> Self {
        Self { data: Vec::new() }
    }
}

impl Out for Capture {
    fn put(&mut self, byte: u8) {
        self.data.push(byte);
    }

    fn flush(&mut self) {}
}

fn text(out: &Capture) -> String {
    let s = String::from_utf8(out.data.clone()).unwrap_or_default();
    norm(&s)
}

fn norm(s: &str) -> String {
    s.replace("\r\n", "\n")
        .trim_start_matches('\n')
        .trim_end()
        .to_string()
}

fn run(cfg: &mut Config, name: &str, args: &str) -> String {
    let mut out = Capture::new();
    cmd_dma(cfg, &mut out, name, args);
    text(&out)
}

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

/// `print_dma` mit `diff` (ohne Standardwerte): nur Eintraege mit
/// Option, wie im Test `print_dma_without_defaults_diff_shows_non_unused`.
fn run_dma_diff(cfg: &Config) -> String {
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: false,
        hide_unused: false,
        with_defaults: false,
    };
    print_dma(&mut d, cfg, Some("dma"));
    text(&out)
}

#[test]
fn show_prints_heading_and_twenty_dashes() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "show"),
        "Currently active DMA:\n--------------------"
    );
    // Praefix wie `strncasecmp`: auch "sho" und "s".
    assert_eq!(
        run(&mut cfg, "dma", "sho"),
        "Currently active DMA:\n--------------------"
    );
    assert_eq!(
        run(&mut cfg, "dma", "s"),
        "Currently active DMA:\n--------------------"
    );
    // "showx" ist kein Praefix: unbekanntes Geraet.
    assert_eq!(
        run(&mut cfg, "dma", "showx"),
        "###ERROR IN dma: BAD DEVICE: showx###"
    );
}

#[test]
fn empty_args_lists_non_unused() {
    let mut cfg = board_cfg();
    let out = run(&mut cfg, "dma", "");
    // Kein Ueberschrift-`#`, alle `NONE`-Zeilen weg (HIDE_UNUSED).
    assert!(!out.starts_with('#'));
    assert!(out.contains("dma ADC 1 0"));
    assert!(out.contains("dma pin B00 0"));
    assert!(!out.contains(" NONE"));
    // Alle Zeilen aus dem `diff`-Test, ohne Ueberschrift.
    assert_eq!(
        out,
        "dma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0\n\
        dma pin B00 0\n# pin B00: DMA1 Stream 7 Channel 5\n\
        dma pin B01 0\n# pin B01: DMA1 Stream 2 Channel 5\n\
        dma pin A03 1\n# pin A03: DMA1 Stream 6 Channel 3\n\
        dma pin A02 0\n# pin A02: DMA1 Stream 1 Channel 3\n\
        dma pin A09 0\n# pin A09: DMA2 Stream 6 Channel 0\n\
        dma pin B05 0\n# pin B05: DMA1 Stream 5 Channel 5\n\
        dma pin B07 0\n# pin B07: DMA1 Stream 3 Channel 2\n\
        dma pin C09 0\n# pin C09: DMA2 Stream 7 Channel 7\n\
        dma pin C08 0\n# pin C08: DMA2 Stream 2 Channel 0"
    );
}

#[test]
fn list_is_not_implemented() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "list"),
        "###ERROR IN dma: NOT IMPLEMENTED YET###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "LIST"),
        "###ERROR IN dma: NOT IMPLEMENTED YET###"
    );
}

#[test]
fn unknown_device_is_bad_device() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "foo"),
        "###ERROR IN dma: BAD DEVICE: foo###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "FOO 1"),
        "###ERROR IN dma: BAD DEVICE: FOO###"
    );
}

#[test]
fn bad_index_variants() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC"),
        "###ERROR IN dma: BAD INDEX: ''###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 0"),
        "###ERROR IN dma: BAD INDEX: '0'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 4"),
        "###ERROR IN dma: BAD INDEX: '4'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC x"),
        "###ERROR IN dma: BAD INDEX: 'x'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC -1"),
        "###ERROR IN dma: BAD INDEX: '-1'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "UART_TX 7"),
        "###ERROR IN dma: BAD INDEX: '7'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "SPI_SDO 4"),
        "###ERROR IN dma: BAD INDEX: '4'###"
    );
}

#[test]
fn display_peripheral() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1"),
        "dma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0"
    );
    assert_eq!(run(&mut cfg, "dma", "ADC 2"), "dma ADC 2 NONE");
    assert_eq!(run(&mut cfg, "dma", "ADC 3"), "dma ADC 3 NONE");
    assert_eq!(run(&mut cfg, "dma", "SPI_SDO 1"), "dma SPI_SDO 1 NONE");
    assert_eq!(run(&mut cfg, "dma", "SPI_SDI 1"), "dma SPI_SDI 1 NONE");
    assert_eq!(run(&mut cfg, "dma", "SPI_TX 3"), "dma SPI_TX 3 NONE");
    assert_eq!(run(&mut cfg, "dma", "SPI_RX 3"), "dma SPI_RX 3 NONE");
    assert_eq!(run(&mut cfg, "dma", "UART_TX 6"), "dma UART_TX 6 NONE");
    assert_eq!(run(&mut cfg, "dma", "UART_RX 6"), "dma UART_RX 6 NONE");
    // Grosse Schreibweise.
    assert_eq!(
        run(&mut cfg, "dma", "adc 1"),
        "dma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0"
    );
}

#[test]
fn display_pin() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "pin B00"),
        "dma pin B00 0\n# pin B00: DMA1 Stream 7 Channel 5"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin A03"),
        "dma pin A03 1\n# pin A03: DMA1 Stream 6 Channel 3"
    );
    assert_eq!(
        run(&mut cfg, "dma", "PIN b00"),
        "dma pin B00 0\n# pin B00: DMA1 Stream 7 Channel 5"
    );
}

#[test]
fn invalid_pin_variants() {
    let mut cfg = board_cfg();
    // C-FIX(F-020): Pin ohne eingerichteten Timer.
    assert_eq!(
        run(&mut cfg, "dma", "pin D12"),
        "###ERROR IN dma: INVALID PIN: 'D12'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin"),
        "###ERROR IN dma: INVALID PIN: ''###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin X00"),
        "###ERROR IN dma: INVALID PIN: 'X00'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin G00"),
        "###ERROR IN dma: INVALID PIN: 'G00'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin A99"),
        "###ERROR IN dma: INVALID PIN: 'A99'###"
    );
}

#[test]
fn list_peripheral_options() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 list"),
        "# 0: DMA2 Stream 0 Channel 0\n# 1: DMA2 Stream 4 Channel 0"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 2 list"),
        "# 0: DMA2 Stream 2 Channel 1\n# 1: DMA2 Stream 3 Channel 1"
    );
    assert_eq!(
        run(&mut cfg, "dma", "UART_TX 1 list"),
        "# 0: DMA2 Stream 7 Channel 4"
    );
    assert_eq!(
        run(&mut cfg, "dma", "UART_TX 6 list"),
        "# 0: DMA2 Stream 6 Channel 5\n# 1: DMA2 Stream 7 Channel 5"
    );
    assert_eq!(
        run(&mut cfg, "dma", "SPI_SDO 1 list"),
        "# 0: DMA2 Stream 3 Channel 3\n# 1: DMA2 Stream 5 Channel 3"
    );
    assert_eq!(
        run(&mut cfg, "dma", "SPI_SDO 2 list"),
        "# 0: DMA1 Stream 4 Channel 0"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 LIST"),
        "# 0: DMA2 Stream 0 Channel 0\n# 1: DMA2 Stream 4 Channel 0"
    );
}

#[test]
fn list_pin_options() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 list"),
        "# 0: DMA1 Stream 7 Channel 5"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin A03 list"),
        "# 0: DMA1 Stream 7 Channel 3\n# 1: DMA1 Stream 6 Channel 3"
    );
}

#[test]
fn set_peripheral_changes_and_no_change() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 1"),
        "# dma ADC 1: changed from 0 to 1"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1"),
        "dma ADC 1 1\n# ADC 1: DMA2 Stream 4 Channel 0"
    );
    assert_eq!(run(&mut cfg, "dma", "ADC 1 1"), "# dma ADC 1: no change: 1");
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 none"),
        "# dma ADC 1: changed from 1 to NONE"
    );
    assert_eq!(run(&mut cfg, "dma", "ADC 1"), "dma ADC 1 NONE");
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 NONE"),
        "# dma ADC 1: no change: NONE"
    );
}

#[test]
fn invalid_peripheral_options() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 2"),
        "###ERROR IN dma: INVALID DMA OPTION FOR ADC 1: '2'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 300"),
        "###ERROR IN dma: INVALID DMA OPTION FOR ADC 1: '300'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "ADC 1 -1"),
        "###ERROR IN dma: INVALID DMA OPTION FOR ADC 1: '-1'###"
    );
    // `atoi("x")` ist 0: gueltige Option.
    assert_eq!(
        run(&mut cfg, "dma", "ADC 2 x"),
        "# dma ADC 2: changed from NONE to 0"
    );
}

#[test]
fn set_pin_changes_and_no_change() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "pin A03 0"),
        "# dma pin A03: changed from 1 to 0"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin A03"),
        "dma pin A03 0\n# pin A03: DMA1 Stream 7 Channel 3"
    );
    // Ohne das Wort `pin`.
    assert_eq!(run(&mut cfg, "dma", "pin A03 0"), "# dma A03: no change: 0");
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 none"),
        "# dma pin B00: changed from 0 to NONE"
    );
    assert_eq!(run(&mut cfg, "dma", "pin B00"), "dma pin B00 NONE");
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 0"),
        "# dma pin B00: changed from NONE to 0"
    );
    assert_eq!(run(&mut cfg, "dma", "pin B00 0"), "# dma B00: no change: 0");
}

#[test]
fn invalid_pin_options() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 1"),
        "###ERROR IN dma: INVALID DMA OPTION FOR PIN B00: '1'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin A03 2"),
        "###ERROR IN dma: INVALID DMA OPTION FOR PIN A03: '2'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 300"),
        "###ERROR IN dma: INVALID DMA OPTION FOR PIN B00: '300'###"
    );
    assert_eq!(
        run(&mut cfg, "dma", "pin B00 -1"),
        "###ERROR IN dma: INVALID DMA OPTION FOR PIN B00: '-1'###"
    );
}

#[test]
fn diff_round_trip_is_byte_equal() {
    // Zeilen aus `print_dma` mit `diff` als Befehle in eine frische
    // Konfiguration: danach muss der `diff` byte-gleich sein.
    let first = run_dma_diff(&board_cfg());
    let mut cfg = board_cfg();
    for line in first.lines() {
        if let Some(args) = line.strip_prefix("dma ") {
            let out = run(&mut cfg, "dma", args);
            // Die frische Konfiguration hat dieselben Standardwerte:
            // jede Zeile ist ein "no change".
            assert!(
                out.starts_with("# dma "),
                "unexpected output for {args}: {out}"
            );
        }
    }
    assert_eq!(run_dma_diff(&cfg), first);
}

#[test]
fn set_then_diff_shows_new_value() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "dma", "ADC 2 1"),
        "# dma ADC 2: changed from NONE to 1"
    );
    let diff = run_dma_diff(&cfg);
    assert!(diff.contains("dma ADC 2 1\n# ADC 2: DMA2 Stream 3 Channel 1"));
}
