// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für Funkverbindung und Videosender (`bf_io::osd::link`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::gen_pg::VtxSettingsConfig;
use bf_config::pg::Config;
use bf_io::data::{mode_box, FlightData};
use bf_io::osd::{item, link::Link, Element, Input, Text, Values, VtxText};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data, vtx_device};
use std::ffi::{c_char, c_void, CStr};

/// C: `PG_VTX_SETTINGS_CONFIG` (src/main/pg/pg_ids.h:97)
const PG_VTX_SETTINGS: u16 = 259;

/// Die Elemente der Gruppe ohne `VTX_CHANNEL`, dessen Anzeigewerte der Test selbst aus C liest.
const GROUP: [u8; 5] = [
    item::LINK_QUALITY,
    item::TX_UPLINK_POWER,
    item::RSSI_VALUE,
    item::RSSI_DBM_VALUE,
    item::RSNR_VALUE,
];

/// Zeichnet `it` mit `kind` in C und in Rust und vergleicht beide Ergebnisse.
fn compare(fc: &Fc, link: &mut Link, input: &Input, it: u8, kind: u8, what: &str) {
    let c = c_element(fc, it, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(it, kind, 20, 10);
    link.draw(&mut e, input);
    assert_eq!(e, c, "{what}: Element {it} Kind {kind}");
}

/// Funkwerte, die der Test in C setzt.
#[derive(Clone, Copy)]
struct LinkState {
    source: u8,
    quality: u16,
    rf_mode: u8,
    mw: u16,
    antenna: i8,
    dbm: i16,
    rsnr: i16,
}

impl LinkState {
    /// Übliche Werte: RF-Modus 4, 500 mW, erste Antenne, -90 dBm, RSNR 5.
    fn new(source: u8, quality: u16) -> Self {
        Self {
            source,
            quality,
            rf_mode: 4,
            mw: 500,
            antenna: 0,
            dbm: -90,
            rsnr: 5,
        }
    }
}

/// Setzt die Funkwerte in C und liest sie so zurück, wie die Elemente sie sehen.
fn set_link(fc: &Fc, s: LinkState) -> Values {
    // `bf_osd_apply` übernimmt die Quelle, die übrigen Werte schreibt der Test wie `random_values`.
    let v = Values {
        link_source: s.source,
        ..Values::default()
    };
    // SAFETY: Signatur und Aufbau aus shim/osd.c.
    unsafe { fc.func::<extern "C" fn(*const Values)>("bf_osd_apply")(&v) };
    fc.write("rx.c:linkQuality", s.quality);
    fc.write("rx.c:rfMode", s.rf_mode);
    fc.write("rx.c:uplinkTxPwrMw", s.mw);
    fc.write("rx.c:activeAntenna", s.antenna);
    fc.write("rx.c:rssiDbm", s.dbm);
    fc.write("rx.c:rsnr", s.rsnr);
    values(fc)
}

/// 3000 zufällige Zustände, jedes Element der Gruppe mit jeder Darstellung 0 bis 3.
/// Der Antennen-Merker (`static bool diversity` in C, Feld in `Link`) läuft auf beiden Seiten
/// bei gleichen Aufrufen gleich; beide starten frisch.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1342);
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut link = Link::default();
    for round in 0..3000u32 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let (d, v) = random_scene(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Runde {round}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, &mut link, &input, it, kind, &what);
            }
        }
    }
}

/// Gezielte Grenzfälle, jeweils gegen C.
#[test]
fn edge_cases() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut link = Link::default();
    let mut rng = Rng::new(1343);
    let d = random_data(&mut rng);
    set_osd(&fc, &mut cfg, |c| {
        (c.rssi_alarm, c.link_quality_alarm, c.rssi_dbm_alarm) = (50, 50, -80);
    });
    apply(&fc, &d);

    // Jede Quelle mit Güte 0, 9, 10, 99, 100, 300; ohne Quelle 0, 102, 103, 1023.
    for source in 0..4u8 {
        let qualities: &[u16] = if source == 0 {
            &[0, 102, 103, 1023]
        } else {
            &[0, 9, 10, 99, 100, 300]
        };
        for &quality in qualities {
            let v = set_link(&fc, LinkState::new(source, quality));
            let input = osd_input(&cfg, &d, &v);
            let what = format!("Quelle {source} Güte {quality}");
            for kind in 0..4u8 {
                for it in GROUP {
                    compare(&fc, &mut link, &input, it, kind, &what);
                }
            }
        }
    }

    // Sendeleistung an der Grenze zwischen MW und W.
    for mw in [999u16, 1000, 1550] {
        let v = set_link(
            &fc,
            LinkState {
                mw,
                ..LinkState::new(1, 100)
            },
        );
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Leistung {mw}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, &mut link, &input, it, kind, &what);
            }
        }
    }
}

/// Antenne erst 0, dann 1, dann wieder 0: Die Nummer bleibt danach sichtbar.
/// C merkt es sich in `static bool diversity`, Rust im Feld von `Link`.
#[test]
fn antenna_latches() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut link = Link::default();
    let mut rng = Rng::new(1344);
    let d = random_data(&mut rng);
    apply(&fc, &d);
    for (antenna, with_number) in [(0i8, false), (1, true), (0, true)] {
        let v = set_link(
            &fc,
            LinkState {
                antenna,
                ..LinkState::new(1, 100)
            },
        );
        let input = osd_input(&cfg, &d, &v);
        let c = c_element(&fc, item::RSSI_DBM_VALUE, false, 0, 20, 10).expect("RSSI_DBM");
        let mut e = Element::new(item::RSSI_DBM_VALUE, 0, 20, 10);
        link.draw(&mut e, &input);
        assert_eq!(e, c, "Antenne {antenna}");
        assert_eq!(
            e.text.as_bytes().contains(&b':'),
            with_number,
            "Antenne {antenna}: {:?}",
            e.text.as_bytes()
        );
    }
}

/// Anzeigewerte des Videosenders, wie der Kopf von `osdElementVtxChannel` sie in C bestimmt.
struct VtxNames {
    band_letter: u8,
    channel: Vec<u8>,
    power: Vec<u8>,
    pit_mode: bool,
    locked: bool,
}

/// Liest Band, Kanal, Leistung und Status des Videosenders so aus C, wie der Kopf von
/// `osdElementVtxChannel` (src/main/osd/osd_elements.c:1996) sie bestimmt: aus den Einstellungen,
/// bei Band 0 aus der Frequenz, bei `lowPowerDisarm` aus dem Gerät.
fn vtx_names(fc: &Fc, cfg: &Config) -> VtxNames {
    let s = cfg.get::<VtxSettingsConfig>();
    let dev = vtx_device(fc);
    let (mut band, mut channel, mut power) = (s.band, s.channel, s.power);
    let mut status = 0u32;
    type Text = extern "C" fn(*mut c_void, i32) -> *const c_char;
    // SAFETY: Signaturen aus drivers/vtx_common.h; die Texte zeigt C auf statischen Speicher,
    // der Test kopiert sie sofort.
    unsafe {
        if band == 0 {
            // Direkte Frequenzeingabe
            fc.func::<extern "C" fn(*mut c_void, u16, *mut u8, *mut u8)>("vtxCommonLookupBandChan")(
                dev,
                s.freq,
                &mut band,
                &mut channel,
            );
        }
        let band_letter = fc
            .func::<extern "C" fn(*mut c_void, i32) -> u8>("vtxCommonLookupBandLetter")(
            dev,
            i32::from(band),
        );
        let channel_name = CStr::from_ptr(fc.func::<Text>("vtxCommonLookupChannelName")(
            dev,
            i32::from(channel),
        ))
        .to_bytes()
        .to_vec();
        if !dev.is_null() {
            fc.func::<extern "C" fn(*mut c_void, *mut u32) -> bool>("vtxCommonGetStatus")(
                dev,
                &mut status,
            );
            if s.lowPowerDisarm != 0 {
                fc.func::<extern "C" fn(*mut c_void, *mut u8) -> bool>("vtxCommonGetPowerIndex")(
                    dev, &mut power,
                );
            }
        }
        let power_name = CStr::from_ptr(fc.func::<Text>("vtxCommonLookupPowerName")(
            dev,
            i32::from(power),
        ))
        .to_bytes()
        .to_vec();
        VtxNames {
            band_letter,
            channel: channel_name,
            power: power_name,
            // C: VTX_STATUS_PIT_MODE = 1 << 0, VTX_STATUS_LOCKED = 1 << 1 (drivers/vtx_common.h:89)
            pit_mode: status & 1 != 0,
            locked: status & 2 != 0,
        }
    }
}

/// Neue Videosender-Einstellungen in beide Seiten.
fn set_vtx(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut VtxSettingsConfig)) {
    change(cfg.get_mut::<VtxSettingsConfig>());
    let i = bf_config::pg::find(PG_VTX_SETTINGS).expect("PG VTX_SETTINGS");
    assert!(fc.set_pg(PG_VTX_SETTINGS, cfg.bytes(i)));
}

/// Eingaben für Rust mit den Videosender-Texten aus C.
fn input_with_vtx<'a>(
    cfg: &'a Config,
    d: &'a FlightData,
    v: &'a Values,
    names: &'a VtxNames,
) -> Input<'a> {
    Input {
        vtx: VtxText {
            band_letter: names.band_letter,
            channel: &names.channel,
            power: &names.power,
            pit_mode: names.pit_mode,
            locked: names.locked,
        },
        ..osd_input(cfg, d, v)
    }
}

/// `VTX_CHANNEL` gegen C, mit und ohne Schalter `BOXVTXCONTROLDISABLE`.
#[test]
fn vtx_channel_matches_c() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut link = Link::default();
    let mut rng = Rng::new(1345);
    let d = random_data(&mut rng);
    // Damit der Vergleich nicht leer läuft: Die Tabelle aus `boot_osd` (Buchstaben "ABEFR",
    // Kanäle "1".."8", Leistungen "25 ", "200", "500", "MAX") muss in C echte Texte liefern.
    set_vtx(&fc, &mut cfg, |v| (v.band, v.channel, v.power) = (5, 8, 2));
    let names = vtx_names(&fc, &cfg);
    assert_eq!(names.band_letter, b'R');
    assert_eq!(names.channel.as_slice(), b"8");
    assert_eq!(names.power.as_slice(), b"200");
    // Band, Kanal, Leistung, Frequenz (für Band 0), lowPowerDisarm
    for (band, channel, power, freq, low_power_disarm) in [
        (1u8, 1u8, 1u8, 0u16, 0u8),
        (5, 8, 2, 0, 0),
        (4, 3, 4, 0, 0),
        (0, 0, 1, 5740, 0), // direkte Frequenz, liegt in Band 4 Kanal 1
        (0, 0, 2, 5000, 0), // direkte Frequenz ausserhalb der Tabelle
        (9, 9, 9, 0, 0),    // Band, Kanal und Leistung ausserhalb der Tabelle
        (1, 1, 0, 0, 0),    // Leistung 0
        (2, 2, 3, 0, 1),    // lowPowerDisarm fragt das Gerät nach der Leistung
    ] {
        set_vtx(&fc, &mut cfg, |v| {
            (v.band, v.channel, v.power, v.freq, v.lowPowerDisarm) =
                (band, channel, power, freq, low_power_disarm);
        });
        let names = vtx_names(&fc, &cfg);
        for switch in [false, true] {
            let mut d = d;
            d.boxes = u64::from(switch) << mode_box::VTX_CONTROL_DISABLE;
            apply(&fc, &d);
            let v = values(&fc);
            let input = input_with_vtx(&cfg, &d, &v, &names);
            let what = format!("Band {band} Kanal {channel} Leistung {power} Schalter {switch}");
            for kind in 0..4u8 {
                compare(&fc, &mut link, &input, item::VTX_CHANNEL, kind, &what);
            }
        }
    }
}

/// Ecken ausserhalb der bisherigen Bereiche, jeweils gegen C: Quellen über 3,
/// Güten über 1023, RF-Modus 0 und 255, Leistungen bis 65535, negative Antennen
/// und Extrema von dBm und RSNR. Die Reihenfolge der Antennen ist fest: erst 0,
/// dann negative und positive Werte; danach bleibt die Nummer sichtbar.
#[test]
fn uncovered_corners() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut link = Link::default();
    let mut rng = Rng::new(1346);
    let d = random_data(&mut rng);
    set_osd(&fc, &mut cfg, |c| {
        (c.rssi_alarm, c.link_quality_alarm, c.rssi_dbm_alarm) = (50, 50, -80);
    });
    apply(&fc, &d);

    // Quellen über 3 fallen in den else-Zweig, Güten über 1023 werden gekappt.
    for source in [4u8, 5, 255] {
        for quality in [0u16, 1023, 1024, 2048, 65535] {
            let v = set_link(&fc, LinkState::new(source, quality));
            let input = osd_input(&cfg, &d, &v);
            let what = format!("Quelle {source} Güte {quality}");
            for kind in 0..4u8 {
                for it in GROUP {
                    compare(&fc, &mut link, &input, it, kind, &what);
                }
            }
        }
    }
    // Güten über 100 und RF-Modus 0 und 255 bei jeder bekannten Quelle.
    for source in 1..4u8 {
        for (quality, rf_mode) in [(1000u16, 0u8), (65535, 255), (101, 9)] {
            let v = set_link(
                &fc,
                LinkState {
                    rf_mode,
                    ..LinkState::new(source, quality)
                },
            );
            let input = osd_input(&cfg, &d, &v);
            let what = format!("Quelle {source} Güte {quality} RF {rf_mode}");
            for kind in 0..4u8 {
                for it in GROUP {
                    compare(&fc, &mut link, &input, it, kind, &what);
                }
            }
        }
    }
    // Leistungen weit über der Grenze zwischen MW und W.
    for mw in [0u16, 1001, 1999, 2000, 9999, 65535] {
        let v = set_link(
            &fc,
            LinkState {
                mw,
                ..LinkState::new(1, 100)
            },
        );
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Leistung {mw}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, &mut link, &input, it, kind, &what);
            }
        }
    }
    // Antenne 0 zuerst, dann negative und positive Werte.
    for antenna in [0i8, -1, -128, 127, 2] {
        let v = set_link(
            &fc,
            LinkState {
                antenna,
                ..LinkState::new(1, 100)
            },
        );
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Antenne {antenna}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, &mut link, &input, it, kind, &what);
            }
        }
    }
    // Extrema von dBm und RSNR.
    for (dbm, rsnr) in [(-32768i16, -32768i16), (32767, 32767), (-80, 0), (-81, -1)] {
        let v = set_link(
            &fc,
            LinkState {
                dbm,
                rsnr,
                ..LinkState::new(1, 100)
            },
        );
        let input = osd_input(&cfg, &d, &v);
        let what = format!("dBm {dbm} RSNR {rsnr}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, &mut link, &input, it, kind, &what);
            }
        }
    }
    // Jeder RSSI-Wert 0..=1023, nur RSSI_VALUE.
    for rssi in 0u16..=1023 {
        let mut d = d;
        d.rssi = rssi;
        apply(&fc, &d);
        let v = set_link(&fc, LinkState::new(1, 100));
        let input = osd_input(&cfg, &d, &v);
        let what = format!("RSSI {rssi}");
        for kind in 0..4u8 {
            compare(&fc, &mut link, &input, item::RSSI_VALUE, kind, &what);
        }
    }
}

/// `locked` und `pit_mode` mit festen Texten; den Gerätestatus kann der Test in C nicht setzen.
#[test]
fn vtx_locked_and_pit_mode() {
    let cfg = test_config();
    let v = Values::default();
    let d = FlightData::default();
    let mut link = Link::default();
    let mut names = VtxNames {
        band_letter: b'R',
        channel: b"8".to_vec(),
        power: b"200".to_vec(),
        pit_mode: false,
        locked: false,
    };
    let mut draw = |d: &FlightData, names: &VtxNames, kind: u8| -> Text {
        let input = input_with_vtx(&cfg, d, &v, names);
        let mut e = Element::new(item::VTX_CHANNEL, kind, 0, 0);
        link.draw(&mut e, &input);
        e.text
    };

    // Ohne Besonderheit: Band, Kanal und Leistung; Kind 1 zeigt nur die Leistung.
    assert_eq!(draw(&d, &names, 0).as_bytes(), b"R:8:200");
    assert_eq!(draw(&d, &names, 1).as_bytes(), b"200");
    assert_eq!(draw(&d, &names, 2).as_bytes(), b"R:8:200");
    assert_eq!(draw(&d, &names, 3).as_bytes(), b"R:8:200");

    // Gesperrt: "-:-:-:L", ausser Kind 1 zeigt weiter die Leistung.
    names.locked = true;
    assert_eq!(draw(&d, &names, 0).as_bytes(), b"-:-:-:L");
    assert_eq!(draw(&d, &names, 1).as_bytes(), b"200");
    names.locked = false;

    // Pit-Mode: Anhängsel P.
    names.pit_mode = true;
    assert_eq!(draw(&d, &names, 0).as_bytes(), b"R:8:200:P");

    // Der Schalter hat Vorrang vor Pit-Mode: Anhängsel D.
    let mut d_switch = d;
    d_switch.boxes = 1u64 << mode_box::VTX_CONTROL_DISABLE;
    assert_eq!(draw(&d_switch, &names, 0).as_bytes(), b"R:8:200:D");
    names.pit_mode = false;
    assert_eq!(draw(&d_switch, &names, 0).as_bytes(), b"R:8:200:D");
    assert_eq!(draw(&d, &names, 0).as_bytes(), b"R:8:200");
}
