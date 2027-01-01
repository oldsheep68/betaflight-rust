// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! `serial`: Belegung der Schnittstellen anzeigen und alte `serial`-Zeilen übernehmen.

use crate::print::{print, print_line, print_linefeed, Out};
use crate::section::{atoi, count_error, parse_error, printf, printf_line};
use crate::value::{
    default_group_buffer, equals_default, serial_port_from_name, write_value, SERIAL_PORTS,
};
use bf_config::gen_cli::{CliValue, CLI_VALUES};
use bf_config::pg::Config;
use bf_config::serial_assign::{apply, set_baud};
use bf_config::serial_functions::{from_legacy, BaudClass, BAUD_RATES, NONE};

/// Einstellungen je Funktion: Schnittstelle, Auswahl des Protokolls, Baudrate (leer: keine).
/// C: src/main/io/serial_feature_map.c:227 (`serialGetPortClaims`), gleiche Reihenfolge
const CLAIMS: [(&str, &str, &str); 17] = [
    ("msp_1_uart", "", "msp_1_baud"),
    ("msp_2_uart", "", "msp_2_baud"),
    ("msp_3_uart", "", "msp_3_baud"),
    ("gps_uart", "", "gps_baud"),
    ("rx_uart", "", ""),
    ("blackbox_uart", "", "blackbox_baud"),
    ("esc_sensor_uart", "", ""),
    ("rcdevice_uart", "", ""),
    ("gimbal_uart", "", ""),
    ("vtx_uart", "vtx_type", ""),
    ("rangefinder_uart", "rangefinder_hardware", ""),
    ("opticalflow_uart", "opticalflow_hardware", ""),
    ("osd_uart", "osd_displayport_device", ""),
    ("osd_custom_text_uart", "", "osd_custom_text_baud"),
    (
        "telemetry_1_uart",
        "telemetry_1_protocol",
        "telemetry_1_baud",
    ),
    (
        "telemetry_2_uart",
        "telemetry_2_protocol",
        "telemetry_2_baud",
    ),
    (
        "telemetry_3_uart",
        "telemetry_3_protocol",
        "telemetry_3_baud",
    ),
];

/// Einstellung und ihre Bytes. Alle hier liegen ausserhalb der Profile.
fn setting<'c>(cfg: &'c Config, name: &str) -> Option<(&'static CliValue, &'c [u8])> {
    let v = CLI_VALUES.iter().find(|v| v.name == name)?;
    Some((v, cfg.bytes(v.pg as usize).get(v.offset as usize..)?))
}

/// C: src/main/cli/cli.c:1448 (`printSettingIfChanged`)
fn print_if_changed(cfg: &Config, out: &mut dyn Out, cmd: &str, name: &str) {
    let Some((v, bytes)) = setting(cfg, name) else {
        return;
    };
    let default = default_group_buffer(cfg, v.pg as usize);
    if default
        .as_ref()
        .and_then(|d| d.get(v.offset as usize..))
        .is_some_and(|d| equals_default(v, bytes, d))
    {
        return;
    }
    printf(out, format_args!("set {name} = "));
    write_value(out, cmd, v, bytes, false);
    print_linefeed(out);
}

/// C: src/main/cli/cli.c:1484 (`printPortClaimSettings`)
fn print_claims(cfg: &Config, out: &mut dyn Out, cmd: &str, port: i8, port_name: &str) {
    for (uart, selector, baud) in CLAIMS {
        let claimed = setting(cfg, uart).and_then(|(_, bytes)| bytes.first());
        if claimed != Some(&(port as u8)) {
            continue;
        }
        printf_line(out, format_args!("set {uart} = {port_name}"));
        print_if_changed(cfg, out, cmd, selector);
        print_if_changed(cfg, out, cmd, baud);
    }
}

/// C: `strtoul(text, …, 10)`: Wert und ob der ganze Text eine Zahl war. `-1` ergibt alle Bits.
fn number(text: &str) -> (u32, bool) {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let count = digits.bytes().take_while(u8::is_ascii_digit).count();
    let value = digits.bytes().take(count).fold(0u32, |n, b| {
        n.saturating_mul(10).saturating_add(u32::from(b - b'0'))
    });
    let value = if text.starts_with('-') {
        value.wrapping_neg()
    } else {
        value
    };
    (value, count > 0 && count == digits.len())
}

/// Name, Kennung oder alte Nummer (0 ist UART1).
fn parse_port(text: &str) -> Option<(i8, &'static str)> {
    let port = match serial_port_from_name(text) {
        Some(port) => port,
        None => match number(text) {
            (_, false) => return None,
            // C: SERIAL_PORT_LEGACY_START_IDENTIFIER bis SERIAL_PORT_START_IDENTIFIER
            (old @ 0..=19, true) => old as i8 + 51,
            (id, true) => i8::try_from(id).ok()?,
        },
    };
    SERIAL_PORTS
        .into_iter()
        .find(|(id, _)| *id == port && port != NONE)
}

/// C: src/main/cli/cli.c:1500 (`cliSerial`)
#[inline(never)]
pub fn cmd_serial(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        for (port, port_name) in SERIAL_PORTS {
            if port != NONE {
                print_claims(cfg, out, name, port, port_name);
            }
        }
        return;
    }

    // C: `strsep`, zwei Leerzeichen ergeben ein leeres Argument
    let mut words = args.split(' ');
    let Some((port, port_name)) = words.next().and_then(parse_port) else {
        parse_error(out, name);
        return;
    };
    let functions = words.next().map(|word| from_legacy(number(word).0));
    // Reihenfolge der alten Zeile, erlaubter Bereich als Index in BAUD_RATES
    let mut rates = [
        (BaudClass::Msp, 1, 12),
        (BaudClass::Gps, 1, 6),
        (BaudClass::Telemetry, 0, 9),
        (BaudClass::Blackbox, 2, 15),
    ]
    .map(|(class, min, max)| {
        let rate = words.next().map(atoi);
        let index = BAUD_RATES
            .iter()
            .position(|r| i64::from(*r) == rate.map_or(-1, i64::from));
        (class, index.filter(|i| (min..=max).contains(i)))
    });
    let (Some(functions), true) = (functions, rates.iter().all(|(_, i)| i.is_some())) else {
        count_error(out, name);
        return;
    };
    if !apply(cfg, port, functions) {
        parse_error(out, name);
        return;
    }
    for (class, index) in &mut rates {
        set_baud(cfg, port, *class, index.take().unwrap_or(0) as u8);
    }
    print(out, "# WARNING: 'serial' is deprecated, ");
    print_line(out, "assign ports with the <feature>_uart settings");
    print_claims(cfg, out, name, port, port_name);
}
