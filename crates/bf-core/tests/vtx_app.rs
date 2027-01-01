// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c und src/main/io/vtx.c
//! Videosender aus Sicht der App und der Befehlszeile: Antworten, Aufträge und geänderte Einstellungen.

use bf_config::gen_pg::VtxSettingsConfig;
use bf_core::app::App;
use bf_core::port::{Port, Serial};
use bf_core::vtx::{Report, STATUS_LEN};
use std::collections::VecDeque;

mod common;

#[derive(Default)]
struct Pipe(VecDeque<u8>, Vec<u8>);

impl Serial for Pipe {
    fn read(&mut self) -> Option<u8> {
        self.0.pop_front()
    }
    fn available(&self) -> usize {
        self.0.len()
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.1.extend_from_slice(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        self.1.extend_from_slice(data);
    }
    fn tx_free(&self) -> usize {
        4096
    }
    fn is_drained(&self) -> bool {
        true
    }
    fn is_connected(&self) -> bool {
        true
    }
}

/// MSP v2, Nutzdaten der Antwort
fn msp(app: &mut App, cmd: u16, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![0];
    body.extend(cmd.to_le_bytes());
    body.extend((payload.len() as u16).to_le_bytes());
    body.extend(payload);
    let crc = body.iter().fold(0u8, |crc, &b| {
        (0..8).fold(
            crc ^ b,
            |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 },
        )
    });
    let (mut io, mut port) = (Pipe::default(), Port::new());
    io.0.extend(b"$X<");
    io.0.extend(body);
    io.0.push_back(crc);
    port.process(&mut io, app, 0);
    assert_eq!(&io.1[..3], b"$X>", "{:02x?}", io.1);
    io.1[8..io.1.len() - 1].to_vec()
}

fn report() -> Report {
    let mut status = [0; STATUS_LEN];
    status[..3].copy_from_slice(&[3, 1, 1]);
    Report {
        kind: 3,
        pit: true,
        ready: true,
        status,
        status_len: 3,
    }
}

#[test]
fn app_sees_the_device_and_asks_for_pit_mode() {
    let mut app = App::new();
    app.live.vtx_type = 0xFF;
    // Ohne Gerät: leere Antwort, kein Pit-Auftrag
    assert!(msp(&mut app, 0x3004, &[]).is_empty());
    msp(&mut app, 89, &[5, 0, 1, 1]);
    assert_eq!(app.vtx_request.pit_mode, None);

    app.vtx_report(&report());
    assert_eq!(msp(&mut app, 0x3004, &[]), [3, 1, 1]);
    let config = msp(&mut app, 88, &[]);
    // Typ, Pit-Modus, bereit
    assert_eq!((config[0], config[4], config[7]), (3, 1, 1));
    msp(&mut app, 89, &[5, 0, 1, 1]);
    assert_eq!(app.vtx_request.pit_mode, Some(1));
    // Ohne Leistung und Pit-Modus kein Auftrag
    app.vtx_request.pit_mode = None;
    msp(&mut app, 89, &[5, 0]);
    assert_eq!(app.vtx_request.pit_mode, None);
}

/// Die Modi sind in der App wählbar (msp_box.c:341).
#[test]
fn vtx_boxes_are_offered() {
    let names = msp(&mut App::new(), 116, &[]);
    let names = String::from_utf8_lossy(&names);
    assert!(names.contains("VTX PIT MODE;"), "{names}");
    assert!(names.contains("VTX CONTROL DISABLE;"), "{names}");
}

#[test]
fn switches_keep_unsaved_entries_and_exit_noreboot_syncs() {
    let mut app = App::new();
    let mut from = *app.cfg.get::<VtxSettingsConfig>();
    (from.band, from.channel, from.power, from.freq) = (5, 4, 2, 5769);
    app.cfg.get_mut::<VtxSettingsConfig>().vtx_uart = 52;
    app.vtx_changed(&from, false);
    let now = *app.cfg.get::<VtxSettingsConfig>();
    assert_eq!(
        (now.band, now.channel, now.power, now.vtx_uart),
        (5, 4, 2, 52)
    );
    assert_eq!((now.freq, app.save_pending), (0, false));
    app.vtx_changed(&from, true);
    assert_eq!(app.cfg.get::<VtxSettingsConfig>().freq, 5769);
    assert!(app.save_pending);

    assert!(app.take_vtx_request().is_none());
    common::cli(&mut app, "exit noreboot");
    let (request, _) = app.take_vtx_request().expect("Auftrag");
    assert!(request.sync_settings);
}
