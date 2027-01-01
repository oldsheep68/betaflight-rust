// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Prüfstand für SRXL und MAVLink, nicht den Port.
mod common;

use bf_io::data::FlightData;
use bf_oracle_fc::mavlink::{pack, CParser};
use common::srxl::{CSrxl, SRXL, SRXL2};
use common::{apply, boot_telemetry, PORT};

#[test]
fn srxl_schedule() {
    let c = CSrxl::new(SRXL, 0, |_| {});
    apply(
        &c.fc,
        &FlightData {
            motor_count: 4,
            throttle_low: 1,
            rc_data: [-1.0; 18],
            ..Default::default()
        },
    );
    c.clear(false);
    let kinds: Vec<_> = (0..30)
        .map(|i| c.next(1_000_000 + i * 11_000).map(|p| p[0]))
        .collect();
    println!("{kinds:x?}");
    assert_eq!(&kinds[..2], &[Some(0x7f), Some(0x7e)]);
    assert!(kinds.contains(&Some(0x0c)));
    c.menu(true);
    c.clear(true);
    let text: Vec<_> = (0..27)
        .filter_map(|i| c.next(2_000_000 + i * 11_000))
        .filter(|p| p[0] == 0x0c)
        .collect();
    assert_eq!(
        &text.iter().find(|p| p[2] == 0).unwrap()[3..15],
        b" BETAFLIGHT "
    );
}

#[test]
fn srxl_vtx() {
    for kind in [3u8, 4, 5] {
        let c = CSrxl::new(SRXL, kind, |_| {});
        c.vtx(5, 3, 2, true);
        apply(
            &c.fc,
            &FlightData {
                motor_count: 4,
                throttle_low: 1,
                rc_data: [-1.0; 18],
                ..Default::default()
            },
        );
        let vtx: Vec<_> = (0..150)
            .map(|i| (i, c.next(5_000_000 + i * 11_000)))
            .filter(|(_, p)| p.is_some_and(|p| p[0] == 0x0d))
            .collect();
        let p = vtx[0].1.unwrap();
        // Raceband ist bei Spektrum 1, Kanäle zählen ab 0, dazu Pit und 100 mW
        assert_eq!(
            (vtx.len(), &p[2..5], &p[6..8]),
            (1, &[1, 2, 1][..], &[100, 0][..]),
            "{kind}: {vtx:x?}"
        );
    }
}

#[test]
fn srxl2_frame() {
    let c = CSrxl::new(SRXL2, 0, |_| {});
    let f = c.frame2(1_000_000).unwrap();
    println!("{f:x?}");
    assert_eq!((f.len(), &f[..3], f[4]), (22, &[0xa6, 0x80, 22][..], 0x7f));
}

#[test]
fn mavlink_loop() {
    let (fc, _) = boot_telemetry(5, |_| {});
    // PING von System 7, Gerät 9: die Antwort trägt Ziel 7, 9
    let mut request = [0u8; 14];
    request[8] = 5;
    let mut p = CParser::new(&fc, 1);
    let bytes = pack(&fc, 1, 4, 237, 0, &request);
    let m = bytes.iter().filter_map(|b| p.push(*b)).last().unwrap();
    assert_eq!((m.id, m.sysid, m.compid, m.payload[8]), (4, 1, 1, 5));
    fc.serial_rx(PORT, &bytes);
    fc.set_time(2_000_000);
    fc.call("handleMAVLinkTelemetry");
    let sent = fc.serial_tx(PORT);
    println!("{sent:x?}");
    let got: Vec<_> = sent.iter().filter_map(|b| p.push(*b)).collect();
    println!("{:?}", got.iter().map(|m| m.id).collect::<Vec<_>>());
    assert!(got.iter().any(|m| m.id == 4 && m.payload[12..14] == [1, 1]));
    assert!(got.iter().any(|m| m.id == 0));
}
