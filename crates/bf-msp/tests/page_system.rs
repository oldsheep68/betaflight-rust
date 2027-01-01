// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Name, Anschlüsse, Aufzeichnung, Akkuprofile, Texte» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn system_page_matches_c() {
    check(
        &Page {
            read: &[54, 4105, 12302],
            query: &[(
                12302,
                Small {
                    first: 4,
                    max: 3,
                    len: 1,
                },
            )],
            set: &[
                (
                    11,
                    Random {
                        first: 128,
                        len: 18,
                    },
                ),
                (81, Like(80)),
                (12303, Like(12302)),
                (
                    12295,
                    Small {
                        first: 12,
                        max: 20,
                        len: 20,
                    },
                ),
            ],
            scramble: &[(561, 255)],
            prepare: |_| {},
        },
        300,
    );
}

/// Grenzen der Akkuprofile genau auf und neben der Grenze, Textarten bis über die letzte hinaus.
#[test]
fn limits_match_c() {
    let profile = |v: [u16; 5], cells: u8, warning: u8| {
        let mut d = vec![1];
        d.extend(v.iter().flat_map(|v| v.to_le_bytes()));
        d.extend([cells, warning]);
        (0x300F, d)
    };
    // Minimum, Maximum, Warnung, voll, Kapazität
    let mut cases = vec![
        profile([100, 500, 350, 410, 1300], 24, 100),
        profile([99, 500, 350, 410, 1301], 24, 100),
        profile([100, 501, 350, 410, 1302], 24, 100),
        profile([350, 430, 350, 410, 1303], 4, 10),
        profile([351, 430, 350, 410, 1304], 4, 10),
        profile([330, 430, 410, 410, 1305], 4, 10),
        profile([330, 430, 411, 410, 1306], 4, 10),
        profile([330, 430, 350, 430, 1307], 4, 10),
        profile([330, 430, 350, 431, 1308], 4, 10),
        profile([330, 430, 350, 410, 1309], 25, 10),
        profile([330, 430, 350, 410, 1310], 4, 101),
    ];
    for kind in 0..=13 {
        cases.push((0x3007, [&[kind, 5][..], b"Hallo"].concat()));
        cases.push((0x3007, [&[kind, 30][..], &[b'x'; 30]].concat()));
    }
    page::check_exact(&cases);
}

/// Baudraten der Anschlüsse, die GPS, Aufzeichnung oder Telemetrie belegen.
#[test]
fn port_users_match_c() {
    use bf_config::gen_pg::{BlackboxConfig, GpsConfig, MspConfig, OsdConfig, TelemetryConfig};
    for prepare in [
        |cfg: &mut bf_config::pg::Config| {
            let gps = cfg.get_mut::<GpsConfig>();
            (gps.gps_uart, gps.gps_baud) = (52, 7);
            let msp = cfg.get_mut::<MspConfig>();
            (msp.msp_uart[2], msp.msp_baud[2]) = (51, 9);
        },
        |cfg: &mut bf_config::pg::Config| {
            let t = cfg.get_mut::<TelemetryConfig>();
            (t.providers_2_uart, t.providers_2_baud) = (51, 3);
            let b = cfg.get_mut::<BlackboxConfig>();
            (b.blackbox_uart, b.blackbox_baud) = (52, 11);
        },
        |cfg: &mut bf_config::pg::Config| {
            let o = cfg.get_mut::<OsdConfig>();
            (o.osd_custom_text_uart, o.osd_custom_text_baud) = (52, 4);
        },
    ] {
        check(
            &Page {
                read: &[54, 0x1009],
                query: &[],
                set: &[],
                scramble: &[],
                prepare,
            },
            1,
        );
    }
}
