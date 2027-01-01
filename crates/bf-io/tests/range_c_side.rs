// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Prüfstand für Abstands- und Flusssensoren: Rahmen kommen in C an und ergeben die erwarteten Werte.

mod common;

use bf_io::range::{flow_hardware, hardware, FlowData, FLOW_OUT_OF_RANGE, NO_NEW_DATA};
use common::range::CSensor;

/// Beide Aufgaben mit demselben Rahmen: Abstand in cm und Fluss.
fn one_frame(c: &CSensor, frame: &[u8]) -> (i32, FlowData) {
    c.feed(800_000, frame);
    c.update_range();
    let cm = c.read_range();
    assert_eq!(c.read_range(), NO_NEW_DATA);
    c.update_flow();
    (cm, c.read_flow())
}

/// Rahmen des PB04, siehe rangefinder_pb04.c
fn pb04_frame(flow: [f32; 2], window_us: u16, mm: u16) -> Vec<u8> {
    let mut f = vec![0xFE, 0x0E];
    f.extend(flow[0].to_le_bytes());
    f.extend(flow[1].to_le_bytes());
    f.extend(window_us.to_le_bytes());
    f.extend(mm.to_le_bytes());
    f.extend([0xF5, 100]);
    f.push(f[2..].iter().fold(0, |a, b| a ^ b));
    f.push(0x55);
    f
}

#[test]
fn micolink_answers() {
    let c = CSensor::new(hardware::MTF01, flow_hardware::MT, |_| {});
    let mut f = vec![0xEF, 1, 0, 81, 0, 20];
    f.extend([
        0, 0, 0, 0, 0xD0, 7, 0, 0, 200, 1, 1, 0, 50, 0, 0x9C, 0xFF, 255, 1, 0, 0,
    ]);
    f.push(f.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
    let (cm, flow) = one_frame(&c, &f);
    assert_eq!(cm, 200);
    assert_eq!((flow.rate, flow.quality), ([0.5, -1.0], 100));
    assert!(flow.range_valid && flow.flow_valid && flow.dt_valid);
    assert!(c.sent().is_empty(), "Rahmen angekommen: kein Lebenszeichen");
    c.feed(1_900_000, &[]);
    c.update_range();
    assert_eq!(c.sent().len(), 20, "Lebenszeichen nach 1 s Stille");
}

#[test]
fn pb04_answers() {
    let c = CSensor::new(hardware::PB04, flow_hardware::PB04, |_| {});
    let (cm, flow) = one_frame(&c, &pb04_frame([0.5, -0.25], 20_000, 1500));
    assert_eq!(cm, 150);
    assert_eq!((flow.rate, flow.quality), ([25.0, -12.5], 100));
    c.feed(820_000, &pb04_frame([0.5, 0.0], 20_000, 40));
    c.update_flow();
    assert_eq!(c.read_flow().quality, FLOW_OUT_OF_RANGE);
}

#[test]
fn upt1_answers() {
    let c = CSensor::new(hardware::UPT1, flow_hardware::UPT1, |_| {});
    c.feed(700_000, &[b'x'; 22]);
    c.update_range();
    assert_eq!(c.sent(), b"<set protocol upixels>");
    let data = [0x88, 0x13, 0x18, 0xFC, 0x20, 0x4E, 0xDC, 5, 0xF5, 80];
    let mut f = vec![0xFE, 0x0A];
    f.extend(data);
    f.extend([data.iter().fold(0, |a, b| a ^ b), 0x55]);
    let (cm, flow) = one_frame(&c, &f);
    assert_eq!(cm, 150);
    assert_eq!((flow.rate, flow.quality), ([25.0, -5.0], 80));
}

#[test]
fn filter_and_flow_state_are_visible() {
    let c = CSensor::new(hardware::PB04, flow_hardware::PB04, |f| f.rotation = 90);
    for n in 0..6u64 {
        c.feed(1_000_000 + n * 20_000, &[]);
        assert!(c.process_range(100 + n as i32, 0.9));
    }
    let r = c.range_state();
    assert_eq!((r.raw_cm, r.altitude_cm, r.interval_us), (103, 92, 20_000));
    assert!(c.range_healthy());
    let now = c.feed(3_000_000, &[]);
    assert!(!c.range_healthy());
    let data = FlowData {
        time_us: now.us,
        quality: 70,
        rate: [1.0, 0.0],
        ..FlowData::default()
    };
    c.process_flow(data, [0.0, 300.0]);
    let f = c.flow_state();
    assert_eq!((f.quality, f.raw, f.valid), (70, [1.0, 0.0], [true, false]));
    assert!(f.rates[0].abs() < 1e-6 && c.flow_healthy());
}
