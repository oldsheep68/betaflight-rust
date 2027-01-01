// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::dma::{periph_code, print_dma, print_periph, print_pin, timer_code, Spec};
use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{AdcConfig, SerialUartConfig, SpiPinConfig, TimerIOConfig};
use bf_config::gen_tables::DmaoptEntry;
use bf_config::gen_tables::{TimerHw, DMAOPT_ENTRIES};
use bf_config::pg::Config;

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

fn text(out: &Capture) -> String {
    String::from_utf8_lossy(&out.bytes).into_owned()
}

fn norm(s: String) -> String {
    s.replace("\r\n", "\n")
        .trim_start_matches('\n')
        .trim_end()
        .to_owned()
}

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

/// `dma`-Abschnitt der golden Datei (4.5.1), Zeilen mit `\n` verbunden.
fn golden_dma_section() -> String {
    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/contracts/golden/jhef405pro-4.5.1-pins.txt"
    ))
    .expect("golden file");
    let mut section = String::new();
    let mut started = false;
    for line in golden.lines() {
        if line == "# dma" {
            started = true;
        }
        if started {
            if line.is_empty() {
                break;
            }
            section.push_str(line);
            section.push('\n');
        }
    }
    section
}

/// Abweichungen der golden Datei (4.5.1) gegen die 2026.12.2-Tabellen:
/// `UART_TX`/`UART_RX` 7..11 existieren im Protokoll, `max_index` ist
/// in `DMAOPT_ENTRIES` jedoch 6 (F405: UART1..UART6). Zwei Bereiche,
/// ein Grund. Diese Zeilen werden aus der Erwartung herausgenommen.
fn expected_dma_section() -> String {
    golden_dma_section()
        .lines()
        .filter(|line| {
            !matches!(
                *line,
                "dma UART_TX 7 NONE"
                    | "dma UART_TX 8 NONE"
                    | "dma UART_TX 9 NONE"
                    | "dma UART_TX 10 NONE"
                    | "dma UART_TX 11 NONE"
                    | "dma UART_RX 7 NONE"
                    | "dma UART_RX 8 NONE"
                    | "dma UART_RX 9 NONE"
                    | "dma UART_RX 10 NONE"
                    | "dma UART_RX 11 NONE"
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn print_dma_matches_golden() {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: false,
        hide_unused: false,
        with_defaults: true,
    };
    print_dma(&mut d, &board_cfg(), Some("dma"));
    assert_eq!(norm(text(&capture)), expected_dma_section());
}

#[test]
fn spec_display_matches_dmaspec_format() {
    assert_eq!(Spec(0x2000).to_string(), "DMA2 Stream 0 Channel 0");
    assert_eq!(Spec(0x1705).to_string(), "DMA1 Stream 7 Channel 5");
    assert_eq!(Spec(0x2606).to_string(), "DMA2 Stream 6 Channel 6");
}

#[test]
fn periph_code_values() {
    // ADC 1 (device 2, index 0), Option 0 und 1.
    assert_eq!(periph_code(2, 0, 0), Some(0x2000));
    assert_eq!(periph_code(2, 0, 1), Some(0x2400));
    // SPI_SDO 1 (device 0, index 0), Option 1.
    assert_eq!(periph_code(0, 0, 1), Some(0x2503));
    // UART_TX 6 (device 4, index 5), Option 0.
    assert_eq!(periph_code(4, 5, 0), Some(0x2605));
    // Option 1 fehlt (Code 0).
    assert_eq!(periph_code(4, 0, 1), None);
    // Option -1 (UNUSED) und unbekannte Indizes.
    assert_eq!(periph_code(2, 0, -1), None);
    assert_eq!(periph_code(2, 9, 0), None);
    assert_eq!(periph_code(3, 0, 0), None);
}

#[test]
fn timer_code_values() {
    let hw = TimerHw {
        tim: 3,
        tag: 0x20,
        channel: 8,
        output: 0,
        af: 2,
    };
    // B00, Timer 3, Kanal 8, Option 0.
    assert_eq!(timer_code(&hw, 0), Some(0x1705));
    // Option 1 fehlt (Code 0).
    assert_eq!(timer_code(&hw, 1), None);
    assert_eq!(timer_code(&hw, -1), None);
    assert_eq!(timer_code(&hw, 3), None);
    let tim1 = TimerHw {
        tim: 1,
        tag: 0x20,
        channel: 4,
        output: 2,
        af: 1,
    };
    assert_eq!(timer_code(&tim1, 1), Some(0x2206));
}

#[test]
fn print_periph_messages() {
    let adc = DMAOPT_ENTRIES
        .iter()
        .find(|e| e.name == "ADC")
        .expect("ADC entry");
    let mut capture = Capture::new();
    let mut d = Dump::command(&mut capture);
    print_periph(&mut d, adc, 0, 0, false, false);
    assert_eq!(
        norm(text(&capture)),
        "dma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0"
    );

    let mut capture = Capture::new();
    let mut d = Dump::command(&mut capture);
    print_periph(&mut d, adc, 0, -1, false, false);
    assert_eq!(norm(text(&capture)), "dma ADC 1 NONE");

    // `hide_unused` unterdrueckt `NONE`.
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: false,
        hide_unused: true,
        with_defaults: false,
    };
    print_periph(&mut d, adc, 0, -1, false, false);
    assert_eq!(norm(text(&capture)), "");

    // Standardzeile: `#`-Praefix, Erklaerung mit `equal`.
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_periph(&mut d, adc, 0, 0, false, true);
    assert_eq!(
        norm(text(&capture)),
        "#dma ADC 1 0\n## ADC 1: DMA2 Stream 0 Channel 0"
    );
    // Standardzeile mit `equal` wird unterdrueckt.
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_periph(&mut d, adc, 0, 0, true, true);
    assert_eq!(norm(text(&capture)), "");
}

#[test]
fn print_pin_messages() {
    let hw = TimerHw {
        tim: 3,
        tag: 0x20,
        channel: 8,
        output: 0,
        af: 2,
    };
    let mut capture = Capture::new();
    let mut d = Dump::command(&mut capture);
    print_pin(&mut d, 0x20, Some(&hw), 0, false, false);
    assert_eq!(
        norm(text(&capture)),
        "dma pin B00 0\n# pin B00: DMA1 Stream 7 Channel 5"
    );

    let mut capture = Capture::new();
    let mut d = Dump::command(&mut capture);
    print_pin(&mut d, 0x20, Some(&hw), -1, false, false);
    assert_eq!(norm(text(&capture)), "dma pin B00 NONE");

    // `diff` mit `equal`: erste Zeile unterdrueckt, Erklaerung folgt
    // erst, wenn die erste Zeile gedruckt wurde.
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: false,
        hide_unused: false,
        with_defaults: true,
    };
    print_pin(&mut d, 0x20, Some(&hw), 0, true, false);
    assert_eq!(norm(text(&capture)), "");

    // Standardzeile: Erklaerung mit `equal == false`.
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_pin(&mut d, 0x20, Some(&hw), 0, false, true);
    assert_eq!(
        norm(text(&capture)),
        "#dma pin B00 0\n## pin B00: DMA1 Stream 7 Channel 5"
    );
}

/// F-019: Pins B00 und B01 in vertauschter Reihenfolge neu anlegen.
/// Im `diff` darf kein `dma pin … NONE` fuer einen Pin mit Option stehen.
#[test]
fn swapped_b00_b01_produce_no_none_in_diff() {
    let mut cfg = board_cfg();
    let count = cfg.count::<TimerIOConfig>();
    let mut pos = [usize::MAX; 2];
    for i in 0..count {
        let entry = cfg.get_at::<TimerIOConfig>(i);
        if entry.ioTag == 0x20 {
            pos[0] = i;
        }
        if entry.ioTag == 0x21 {
            pos[1] = i;
        }
    }
    assert!(pos[0] != usize::MAX && pos[1] != usize::MAX);
    let a = *cfg.get_at::<TimerIOConfig>(pos[0]);
    let b = *cfg.get_at::<TimerIOConfig>(pos[1]);
    *cfg.get_at_mut::<TimerIOConfig>(pos[0]) = b;
    *cfg.get_at_mut::<TimerIOConfig>(pos[1]) = a;

    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: false,
        hide_unused: false,
        with_defaults: true,
    };
    print_dma(&mut d, &cfg, Some("dma"));
    let out = norm(text(&capture));
    assert!(
        !out.contains("dma pin B00 NONE") && !out.contains("dma pin B01 NONE"),
        "unexpected NONE lines: {out}"
    );
    // Beide Pins sind unveraendert (gleiche Werte je Tag): im diff
    // stehen keine Zeilen zu ihnen.
    assert!(
        !out.contains("dma pin B00") && !out.contains("dma pin B01"),
        "unexpected pin lines: {out}"
    );
    // Kein Pin und keine Peripherie weicht vom Standard ab: exakte Leere.
    assert_eq!(out, "");
}

fn run_dma(
    cfg: &Config,
    diff: bool,
    show_defaults: bool,
    hide_unused: bool,
    with_defaults: bool,
    heading: Option<&'static str>,
) -> String {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff,
        show_defaults,
        hide_unused,
        with_defaults,
    };
    print_dma(&mut d, cfg, heading);
    norm(text(&capture))
}

#[allow(clippy::too_many_arguments)]
fn run_periph(
    entry: &DmaoptEntry,
    index: usize,
    opt: i8,
    equal: bool,
    defaults_line: bool,
    diff: bool,
    show_defaults: bool,
    hide_unused: bool,
) -> String {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff,
        show_defaults,
        hide_unused,
        with_defaults: true,
    };
    print_periph(&mut d, entry, index, opt, equal, defaults_line);
    norm(text(&capture))
}

#[allow(clippy::too_many_arguments)]
fn run_pin(
    tag: u8,
    hw: Option<&TimerHw>,
    opt: i8,
    equal: bool,
    defaults_line: bool,
    diff: bool,
    show_defaults: bool,
    hide_unused: bool,
) -> String {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff,
        show_defaults,
        hide_unused,
        with_defaults: true,
    };
    print_pin(&mut d, tag, hw, opt, equal, defaults_line);
    norm(text(&capture))
}

fn hw(tim: u8, channel: u8) -> TimerHw {
    TimerHw {
        tim,
        tag: 0x20,
        channel,
        output: 0,
        af: 0,
    }
}

fn entry(name: &str) -> &DmaoptEntry {
    DMAOPT_ENTRIES
        .iter()
        .find(|e| e.name == name)
        .expect("entry")
}

fn find_timer_pos(cfg: &Config, tag: u8) -> usize {
    (0..cfg.count::<TimerIOConfig>())
        .find(|&i| cfg.get_at::<TimerIOConfig>(i).ioTag == tag)
        .expect("timer entry")
}

#[test]
fn spec_display_boundaries() {
    // Controller = code >> 12, Stream = (code >> 8) & 15, Kanal = code & 255.
    assert_eq!(Spec(0x0000).to_string(), "DMA0 Stream 0 Channel 0");
    assert_eq!(Spec(0xFFFF).to_string(), "DMA15 Stream 15 Channel 255");
    assert_eq!(Spec(0x1000).to_string(), "DMA1 Stream 0 Channel 0");
    assert_eq!(Spec(0x2707).to_string(), "DMA2 Stream 7 Channel 7");
    assert_eq!(Spec(0x8F0A).to_string(), "DMA8 Stream 15 Channel 10");
    assert_eq!(Spec(0x1503).to_string(), "DMA1 Stream 5 Channel 3");
}

#[test]
fn periph_code_boundaries() {
    // Option 2 ist fuer Peripherie ausser Reichweite (0..2).
    assert_eq!(periph_code(0, 0, 0), Some(0x2303));
    assert_eq!(periph_code(0, 0, 1), Some(0x2503));
    assert_eq!(periph_code(0, 0, 2), None);
    assert_eq!(periph_code(0, 0, 3), None);
    assert_eq!(periph_code(0, 0, -2), None);
    // SPI: Index 1, Option 1 fehlt (Code 0); Index 2, Option 1 vorhanden.
    assert_eq!(periph_code(0, 1, 0), Some(0x1400));
    assert_eq!(periph_code(0, 1, 1), None);
    assert_eq!(periph_code(0, 2, 1), Some(0x1700));
    assert_eq!(periph_code(0, 3, 0), None);
    // SPI_MOSI (Gerat 1) und ADC (Gerat 2).
    assert_eq!(periph_code(1, 2, 0), Some(0x1000));
    assert_eq!(periph_code(1, 2, 1), Some(0x1200));
    assert_eq!(periph_code(2, 0, 1), Some(0x2400));
    assert_eq!(periph_code(2, 0, 2), None);
    assert_eq!(periph_code(2, 1, 1), Some(0x2301));
    assert_eq!(periph_code(2, 2, 0), Some(0x2002));
    // UART: Index 5 (UART6) beide Optionen; Index 6 jenseits von max_index.
    assert_eq!(periph_code(4, 5, 0), Some(0x2605));
    assert_eq!(periph_code(4, 5, 1), Some(0x2705));
    assert_eq!(periph_code(4, 6, 0), None);
    assert_eq!(periph_code(5, 5, 1), Some(0x2205));
    assert_eq!(periph_code(5, 0, 0), Some(0x2504));
    assert_eq!(periph_code(5, 0, 1), Some(0x2204));
    // Gerate ohne PERIPH_DMA-Eintraege.
    assert_eq!(periph_code(3, 0, 0), None);
    assert_eq!(periph_code(6, 0, 0), None);
}

#[test]
fn timer_code_boundaries() {
    // Timer 1, Kanal 0: alle drei Optionen, Option 3 jenseits.
    assert_eq!(timer_code(&hw(1, 0), 0), Some(0x2600));
    assert_eq!(timer_code(&hw(1, 0), 1), Some(0x2106));
    assert_eq!(timer_code(&hw(1, 0), 2), Some(0x2306));
    assert_eq!(timer_code(&hw(1, 0), 3), None);
    assert_eq!(timer_code(&hw(1, 0), -1), None);
    // Timer 1, Kanal 12: nur Option 0.
    assert_eq!(timer_code(&hw(1, 12), 0), Some(0x2406));
    assert_eq!(timer_code(&hw(1, 12), 1), None);
    assert_eq!(timer_code(&hw(1, 12), 2), None);
    // Timer 2, Kanal 12: Optionen 0 und 1, Option 2 fehlt.
    assert_eq!(timer_code(&hw(2, 12), 0), Some(0x1703));
    assert_eq!(timer_code(&hw(2, 12), 1), Some(0x1603));
    assert_eq!(timer_code(&hw(2, 12), 2), None);
    // Timer 3, Kanal 8: nur Option 0; Timer 8, Kanal 12: nur Option 0.
    assert_eq!(timer_code(&hw(3, 8), 0), Some(0x1705));
    assert_eq!(timer_code(&hw(3, 8), 1), None);
    assert_eq!(timer_code(&hw(8, 12), 0), Some(0x2707));
    assert_eq!(timer_code(&hw(8, 12), 1), None);
    // Timer 5, Kanal 12: Option 1 vorhanden, Option 2 fehlt.
    assert_eq!(timer_code(&hw(5, 12), 1), Some(0x1306));
    assert_eq!(timer_code(&hw(5, 12), 2), None);
    // Unbekannte Timer/Kanal-Kombination.
    assert_eq!(timer_code(&hw(9, 0), 0), None);
}

#[test]
fn print_periph_diff_and_defaults_boundaries() {
    let adc = entry("ADC");
    // `diff` mit `equal == false`: erste Zeile und Erklaerung stehen.
    assert_eq!(
        run_periph(adc, 0, 0, false, false, true, false, false),
        "dma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0"
    );
    // `diff` mit `equal`: beide Zeilen unterdrueckt.
    assert_eq!(run_periph(adc, 0, 0, true, false, true, false, false), "");
    // Standardzeile in `diff`: `default_line` ignoriert `diff`.
    assert_eq!(
        run_periph(adc, 0, 0, false, true, true, true, false),
        "#dma ADC 1 0\n## ADC 1: DMA2 Stream 0 Channel 0"
    );
    assert_eq!(run_periph(adc, 0, 0, true, true, true, true, false), "");
    // Standardzeile ohne `show_defaults`: nichts.
    assert_eq!(run_periph(adc, 0, 0, false, true, false, false, false), "");
    // Option 1 und Option 2 (kein Code: nur erste Zeile).
    assert_eq!(
        run_periph(adc, 0, 1, false, false, false, false, false),
        "dma ADC 1 1\n# ADC 1: DMA2 Stream 4 Channel 0"
    );
    assert_eq!(
        run_periph(adc, 0, 2, false, false, false, false, false),
        "dma ADC 1 2"
    );
    // `NONE` im `diff`: nur bei `equal == false`.
    assert_eq!(
        run_periph(adc, 0, -1, false, false, true, false, false),
        "dma ADC 1 NONE"
    );
    assert_eq!(run_periph(adc, 0, -1, true, false, true, false, false), "");
    // Anzeige-Index ist `index + 1`: UART_TX 6, SPI_SDO 3.
    assert_eq!(
        run_periph(entry("UART_TX"), 5, 1, false, false, false, false, false),
        "dma UART_TX 6 1\n# UART_TX 6: DMA2 Stream 7 Channel 5"
    );
    assert_eq!(
        run_periph(entry("SPI_SDO"), 2, 0, false, false, false, false, false),
        "dma SPI_SDO 3 0\n# SPI_SDO 3: DMA1 Stream 5 Channel 0"
    );
}

#[test]
fn print_pin_diff_and_defaults_boundaries() {
    let tim3_ch8 = hw(3, 8);
    // Entscheidend: `diff` mit `equal == false` druckt auch die
    // Erklaerung (`d.line(false, ...)`), sonst waere sie weg.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), 0, false, false, true, false, false),
        "dma pin B00 0\n# pin B00: DMA1 Stream 7 Channel 5"
    );
    // Standardzeile in `diff`: Erklaerung mit `false`, auch bei `diff`.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), 0, false, true, true, true, false),
        "#dma pin B00 0\n## pin B00: DMA1 Stream 7 Channel 5"
    );
    // Standardzeile mit `equal`: erste Zeile weg, Erklaerung folgt nicht.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), 0, true, true, true, true, false),
        ""
    );
    // Standardzeile ohne `show_defaults`: nichts.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), 0, false, true, false, false, false),
        ""
    );
    // Kein `hw`: nur die erste Zeile.
    assert_eq!(
        run_pin(0x20, None, 0, false, false, false, false, false),
        "dma pin B00 0"
    );
    // Kein Code fuer die Option: nur die erste Zeile.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), 1, false, false, false, false, false),
        "dma pin B00 1"
    );
    // Option 2 (Timer 1, Kanal 0) und Tag A00 (Timer 2, Kanal 0).
    assert_eq!(
        run_pin(0x20, Some(&hw(1, 0)), 2, false, false, false, false, false),
        "dma pin B00 2\n# pin B00: DMA2 Stream 3 Channel 6"
    );
    assert_eq!(
        run_pin(0x10, Some(&hw(2, 0)), 0, false, false, false, false, false),
        "dma pin A00 0\n# pin A00: DMA1 Stream 5 Channel 3"
    );
    // `NONE` im `diff`: nur bei `equal == false`; `hide_unused` unterdrueckt.
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), -1, false, false, true, false, false),
        "dma pin B00 NONE"
    );
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), -1, true, false, true, false, false),
        ""
    );
    assert_eq!(
        run_pin(0x20, Some(&tim3_ch8), -1, false, false, false, false, true),
        ""
    );
}

#[test]
fn print_dma_diff_unchanged_is_empty() {
    // Alle Werte gleich den Standardwerten: `diff` ist leer, auch mit
    // `show_defaults` (Standardzeilen sind bei `equal` unterdrueckt).
    assert_eq!(
        run_dma(&board_cfg(), true, false, false, true, Some("dma")),
        ""
    );
    assert_eq!(
        run_dma(&board_cfg(), false, true, false, true, Some("dma")),
        expected_dma_section()
    );
}

#[test]
fn print_dma_without_defaults_diff_shows_non_unused() {
    // Ohne `with_defaults` ist der Standardwert `DMA_OPT_UNUSED`: im
    // `diff` stehen genau die Eintraege mit Option (ADC 1 und alle Pins).
    // Ein `||` statt `&&` bei `default_ok` waere leer (alle gleich).
    assert_eq!(
        run_dma(&board_cfg(), true, false, false, false, Some("dma")),
        "# dma\ndma ADC 1 0\n# ADC 1: DMA2 Stream 0 Channel 0\n\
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
fn print_dma_command_without_heading() {
    // Einzelbefehl (`Dump::command`, `h = None`): alle aktuellen Zeilen,
    // keine Ueberschrift, keine Standardzeilen.
    let mut expected = expected_dma_section();
    assert!(expected.starts_with("# dma\n"));
    expected = expected.strip_prefix("# dma\n").unwrap().to_owned();
    assert_eq!(
        run_dma(&board_cfg(), false, false, false, false, None),
        expected
    );
}

#[test]
fn print_dma_hide_unused_hides_none() {
    // `hide_unused`: alle `NONE`-Zeilen weg, Erklaerungen bleiben.
    let expected = expected_dma_section()
        .lines()
        .filter(|line| !line.ends_with(" NONE"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        run_dma(&board_cfg(), false, false, true, true, Some("dma")),
        expected
    );
}

#[test]
fn changed_peripheral_shows_default_and_current() {
    // SPI_SDO und SPI_TX lesen denselben Byte (`txDmaopt`): beide weichen ab.
    let mut cfg = board_cfg();
    cfg.get_at_mut::<SpiPinConfig>(0).txDmaopt = 0;
    assert_eq!(
        run_dma(&cfg, true, true, false, true, Some("dma")),
        "# dma\n#dma SPI_SDO 1 NONE\ndma SPI_SDO 1 0\n# SPI_SDO 1: DMA2 Stream 3 Channel 3\n\
        #dma SPI_TX 1 NONE\ndma SPI_TX 1 0\n# SPI_TX 1: DMA2 Stream 3 Channel 3"
    );
    assert_eq!(
        run_dma(&cfg, true, false, false, true, Some("dma")),
        "# dma\ndma SPI_SDO 1 0\n# SPI_SDO 1: DMA2 Stream 3 Channel 3\n\
        dma SPI_TX 1 0\n# SPI_TX 1: DMA2 Stream 3 Channel 3"
    );
    // UART_RX 1 (Gerat 5, Index 0, Option 1).
    let mut cfg = board_cfg();
    cfg.get_at_mut::<SerialUartConfig>(0).rxDmaopt = 1;
    assert_eq!(
        run_dma(&cfg, true, true, false, true, Some("dma")),
        "# dma\n#dma UART_RX 1 NONE\ndma UART_RX 1 1\n# UART_RX 1: DMA2 Stream 2 Channel 4"
    );
    // ADC 2 (Gerat 2, Index 1, Option 1).
    let mut cfg = board_cfg();
    cfg.get_at_mut::<AdcConfig>(0).dmaopt[1] = 1;
    assert_eq!(
        run_dma(&cfg, true, true, false, true, Some("dma")),
        "# dma\n#dma ADC 2 NONE\ndma ADC 2 1\n# ADC 2: DMA2 Stream 3 Channel 1"
    );
}

#[test]
fn changed_timer_index_with_same_dmaopt_is_not_equal() {
    // Gleiche `dmaopt`, anderer Timer-Index: `equals_default` ist falsch
    // (`default.index == current.index` fehlschlaegt). Die Erklaerung
    // nutzt den aktuellen Timer (Timer 1, Kanal 4).
    let mut cfg = board_cfg();
    let pos = find_timer_pos(&cfg, 0x20);
    let default = cfg.default_at::<TimerIOConfig>(pos).expect("default B00");
    assert_eq!(default.dmaopt, 0);
    assert_ne!(default.index, 1);
    cfg.get_at_mut::<TimerIOConfig>(pos).index = 1;
    assert_eq!(
        run_dma(&cfg, true, false, false, true, Some("dma")),
        "# dma\ndma pin B00 0\n# pin B00: DMA2 Stream 6 Channel 0"
    );
    // Dump mit Standardwerten: Standardzeile und aktuelle Zeile, beide
    // mit Erklaerung fuer den aktuellen Timer.
    let out = run_dma(&cfg, false, true, false, true, Some("dma"));
    let b00: Vec<_> = out.lines().filter(|line| line.contains("B00")).collect();
    assert_eq!(
        b00,
        [
            "#dma pin B00 0",
            "## pin B00: DMA2 Stream 6 Channel 0",
            "dma pin B00 0",
            "# pin B00: DMA2 Stream 6 Channel 0",
        ]
    );
    // Nur `dmaopt` geaendert (Index bleibt): keine Erklaerung (Option 1
    // fuer Timer 3, Kanal 8 fehlt).
    let mut cfg = board_cfg();
    let pos = find_timer_pos(&cfg, 0x20);
    cfg.get_at_mut::<TimerIOConfig>(pos).dmaopt = 1;
    assert_eq!(
        run_dma(&cfg, true, false, false, true, Some("dma")),
        "# dma\ndma pin B00 1"
    );
}

#[test]
fn removed_default_pin_reports_default_then_none() {
    // B00 aus der aktuellen Konfiguration entfernt (`ioTag == 0`), der
    // Standardwert bleibt: `print_dma` meldet Standardzeile und `NONE`.
    let mut cfg = board_cfg();
    let pos = find_timer_pos(&cfg, 0x20);
    cfg.get_at_mut::<TimerIOConfig>(pos).ioTag = 0;
    // `diff`: Ueberschrift und `NONE` (Standardzeile ist ohne
    // `show_defaults` unterdrueckt).
    assert_eq!(
        run_dma(&cfg, true, false, false, true, Some("dma")),
        "# dma\ndma pin B00 NONE"
    );
    // Dump mit Standardwerten: genau drei B00-Zeilen, in dieser Reihenfolge.
    let out = run_dma(&cfg, false, true, false, true, Some("dma"));
    let b00: Vec<_> = out.lines().filter(|line| line.contains("B00")).collect();
    assert_eq!(
        b00,
        [
            "#dma pin B00 0",
            "## pin B00: DMA1 Stream 7 Channel 5",
            "dma pin B00 NONE",
        ]
    );
    assert!(
        !out.contains("#dma pin B00 NONE"),
        "current line must not be a default line: {out}"
    );
    assert!(
        !out.contains("\ndma pin B00 0\n"),
        "default line must be a default line: {out}"
    );
    // `hide_unused` im `diff`: `NONE` unterdrueckt, Ueberschrift bleibt.
    assert_eq!(run_dma(&cfg, true, false, true, true, Some("dma")), "# dma");
}
