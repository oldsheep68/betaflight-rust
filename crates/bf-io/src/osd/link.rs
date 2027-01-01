// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Funkverbindung und Videosender: Empfangsstärke, Verbindungsgüte, Sendeleistung und der Kanal
//! des Videosenders. Wie in C hängt jede Funktion ihren Text an [`Element::text`] an, ohne ihn
//! vorher zu leeren.

use super::{format, item, severity, symbol, Element, Input};
use crate::data::mode_box;
use bf_common::printf::Arg;

/// C: src/main/rx/rx.h:245 (`LINK_QUALITY_MAX_VALUE`)
const LINK_QUALITY_MAX_VALUE: u16 = 1023;

/// C: src/main/rx/rx.h:210 (`linkQualitySource_e`), `LQ_SOURCE_NONE` ist 0 und fällt in den else-Zweig
const LQ_SOURCE_RX_PROTOCOL_CRSF: u8 = 1;
const LQ_SOURCE_RX_PROTOCOL_GHST: u8 = 2;
const LQ_SOURCE_RX_PROTOCOL_MAVLINK: u8 = 3;

/// Merkt sich, dass der Empfänger schon einmal die zweite Antenne gemeldet hat. C: `static bool diversity`
#[derive(Default)]
pub struct Link {
    /// C: `static bool diversity` in `osdElementRssiDbm` (src/main/osd/osd_elements.c:1887)
    diversity: bool,
}

impl Link {
    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    /// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
    pub fn draw(&mut self, e: &mut Element, input: &Input) {
        match e.item {
            item::LINK_QUALITY => link_quality(e, input),
            item::TX_UPLINK_POWER => tx_uplink_power(e, input),
            item::RSSI_VALUE => rssi(e, input),
            item::RSSI_DBM_VALUE => rssi_dbm(e, input, &mut self.diversity),
            item::RSNR_VALUE => rsnr(e, input),
            item::VTX_CHANNEL => vtx_channel(e, input),
            _ => {}
        }
    }
}

/// C: src/main/osd/osd_elements.c:1536 (`osdElementLinkQuality`)
fn link_quality(e: &mut Element, input: &Input) {
    let v = input.values;
    if v.link_quality_percent < input.cfg.link_quality_alarm {
        e.attr = severity::CRITICAL;
    }
    match v.link_source {
        LQ_SOURCE_RX_PROTOCOL_CRSF => {
            // 0-100
            let quality = v.link_quality;
            if e.kind == 1 {
                // OSD_ELEMENT_TYPE_2
                e.text.print(
                    "%c%2d",
                    &[Arg::C(symbol::LINK_QUALITY), Arg::I(i32::from(quality))],
                );
            } else {
                e.text.print(
                    "%c%1d:%2d",
                    &[
                        Arg::C(symbol::LINK_QUALITY),
                        Arg::I(i32::from(v.rf_mode)),
                        Arg::I(i32::from(quality)),
                    ],
                );
            }
        }
        LQ_SOURCE_RX_PROTOCOL_GHST | LQ_SOURCE_RX_PROTOCOL_MAVLINK => {
            // 0-100
            e.text.print(
                "%c%2d",
                &[
                    Arg::C(symbol::LINK_QUALITY),
                    Arg::I(i32::from(v.link_quality)),
                ],
            );
        }
        // 0-9, C: `rxGetLinkQuality() * 10 / LINK_QUALITY_MAX_VALUE` in int, Zuweisung an uint16_t
        _ => {
            let mut quality =
                (u32::from(v.link_quality) * 10 / u32::from(LINK_QUALITY_MAX_VALUE)) as u16;
            if quality >= 10 {
                quality = 9;
            }
            e.text.print(
                "%c%1d",
                &[Arg::C(symbol::LINK_QUALITY), Arg::I(i32::from(quality))],
            );
        }
    }
}

/// C: src/main/osd/osd_elements.c:1569 (`osdElementTxUplinkPower`)
fn tx_uplink_power(e: &mut Element, input: &Input) {
    let mw = input.values.uplink_mw;
    if mw < 1000 {
        e.text
            .print("%c%3dMW", &[Arg::C(symbol::RSSI), Arg::I(i32::from(mw))]);
    } else {
        // C: osdPrintFloat(element->buff, SYM_RSSI, osdUplinkTxPowerMw / 1000.0f, "", 1, false, 'W')
        format::float(
            &mut e.text,
            symbol::RSSI,
            f32::from(mw) / 1000.0,
            "",
            1,
            false,
            b'W',
        );
    }
}

/// C: src/main/osd/osd_elements.c:1859 (`osdElementRssi`), `OSD_RSSI_WITH_SYMBOL` ist aus
fn rssi(e: &mut Element, input: &Input) {
    let percent = input.rssi_percent();
    if percent < input.cfg.rssi_alarm {
        e.attr = severity::CRITICAL;
    }
    let display = percent.min(99);
    e.text
        .print("%c%2d", &[Arg::C(symbol::RSSI), Arg::I(i32::from(display))]);
}

/// C: src/main/osd/osd_elements.c:1884 (`osdElementRssiDbm`)
/// `diversity`: C: `static bool diversity`, wird hier vom Aufrufer gehalten.
fn rssi_dbm(e: &mut Element, input: &Input, diversity: &mut bool) {
    let antenna = input.values.antenna;
    let dbm = input.values.rssi_dbm;
    if dbm < input.cfg.rssi_dbm_alarm {
        e.attr = severity::CRITICAL;
    }
    if antenna != 0 || *diversity {
        *diversity = true;
        e.text.print(
            "%c%3d:%d",
            &[
                Arg::C(symbol::RSSI),
                Arg::I(i32::from(dbm)),
                Arg::I(i32::from(antenna) + 1),
            ],
        );
    } else {
        e.text
            .print("%c%3d", &[Arg::C(symbol::RSSI), Arg::I(i32::from(dbm))]);
    }
}

/// C: src/main/osd/osd_elements.c:1904 (`osdElementRsnr`)
fn rsnr(e: &mut Element, input: &Input) {
    e.text.print(
        "%c%3d",
        &[Arg::C(symbol::RSSI), Arg::I(i32::from(input.values.rsnr))],
    );
}

/// C: src/main/osd/osd_elements.c:1996 (`osdElementVtxChannel`); Band, Kanal und Leistung stehen
/// schon als Text in `input.vtx`, die Suche in der Tabelle gehört nicht hierher.
/// `%s` aus C ist hier `push_bytes`, ein einzelnes Zeichen `push`.
fn vtx_channel(e: &mut Element, input: &Input) {
    let vtx = &input.vtx;
    // C: `vtxStatusIndicator`
    let indicator = if input.data.active(mode_box::VTX_CONTROL_DISABLE) {
        b'D'
    } else if vtx.pit_mode {
        b'P'
    } else {
        0
    };
    if e.kind == 1 {
        // OSD_ELEMENT_TYPE_2: nur die Leistung
        e.text.push_bytes(vtx.power);
    } else if vtx.locked {
        e.text.push_bytes(b"-:-:-:L");
    } else {
        e.text.push(vtx.band_letter);
        e.text.push(b':');
        e.text.push_bytes(vtx.channel);
        e.text.push(b':');
        e.text.push_bytes(vtx.power);
        if indicator != 0 {
            e.text.push(b':');
            e.text.push(indicator);
        }
    }
}
