// SPDX-License-Identifier: GPL-3.0-or-later
//! Gespeicherte Konfiguration des Originals auf F411-Boards: Dort sind drei Gruppen kürzer. Die Bytes stammen aus der
//! C-Firmware für das JHEF411 (`spec/tools/c_defaults.py`), einzelne Werte sind verändert, damit Verschiebungen auffallen.

use bf_config::gen_pg::{OsdConfig, OsdElementConfig, TelemetryConfig};
use bf_config::pg::{find, Config};

const OSD: &str =
    "980864001401000a010a0000ff0f0e00142800002c3700000000ffffffff46000102000000000000\
         00000000000000000000000000000000000000000000000000000000000000000000000000000000\
         0000000000005000c4ff040000ffffffff0300000005180b0c0000000001c80041351400ffff0500";
const ELEMENTS: &str =
    "550155013801b9003901550155015501550155015501550155015501550155015501550155015501\
         5501b439550155015501550155015501550155015501550155015501550155015501550155015501\
         550155015501550155015501550155015501550155015501550155015501550155018e0055015501\
         38015501550155015501550155015501550155015501550155015501550155015501550155015501\
         55015501550155015501550155015501";
const TELEMETRY: &str =
    "00000000000100010005000001020300000000000000000000000000000000000080170023020102\
         0202010000ff0000ff000000";

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn osd_fields_after_the_gap() {
    let mut data = bytes(OSD);
    assert_eq!(data.len(), 120);
    (data[113], data[114]) = (60, 22);
    (data[115], data[116], data[117], data[118]) = (2, 5, 6, 7);
    let mut cfg = Config::new();
    let before = (
        cfg.get::<OsdConfig>().osd_use_quick_menu,
        cfg.get::<OsdConfig>().osd_show_spec_prearm,
    );
    assert!(cfg.load(find(501).unwrap(), &data, 13));
    let osd = cfg.get::<OsdConfig>();
    assert_eq!((osd.canvas_cols, osd.canvas_rows), (60, 22));
    assert_eq!((osd.osd_use_quick_menu, osd.osd_show_spec_prearm), before);
    assert_eq!(osd.arming_logo, 2);
    assert_eq!((osd.osd_uart, osd.osd_custom_text_uart), (5, 6));
    assert_eq!(osd.osd_custom_text_baud, 7);
}

/// Die volle Fassung bleibt Byte für Byte erhalten.
#[test]
fn full_osd_is_copied_unchanged() {
    let mut cfg = Config::new();
    let idx = find(501).unwrap();
    let data: Vec<u8> = (0..cfg.bytes(idx).len()).map(|i| i as u8).collect();
    assert_eq!(data.len(), 124);
    assert!(cfg.load(idx, &data, 13));
    assert_eq!(cfg.bytes(idx), data);
}

/// Hier fehlt in C nur das Ende: ein OSD-Element und ein Telemetrie-Anbieter.
#[test]
fn shorter_tails_keep_their_defaults() {
    let mut cfg = Config::new();
    let mut data = bytes(ELEMENTS);
    assert_eq!(data.len(), 176);
    data[174] = 0x42;
    let last = cfg.get::<OsdElementConfig>().item_pos[88];
    assert!(cfg.load(find(2045).unwrap(), &data, 4));
    let pos = cfg.get::<OsdElementConfig>().item_pos;
    assert_eq!((pos[60], pos[87], pos[88]), (0x138, 0x142, last));

    let mut data = bytes(TELEMETRY);
    assert_eq!(data.len(), 52);
    data[47] = 0x21;
    let idx = find(31).unwrap();
    let defaults = cfg.bytes(idx).to_vec();
    assert!(cfg.load(idx, &data, 7));
    assert_eq!(cfg.bytes(idx)[..52], data);
    assert_eq!(cfg.bytes(idx)[52..], defaults[52..]);
    assert_eq!(core::mem::size_of::<TelemetryConfig>(), 56);
}
