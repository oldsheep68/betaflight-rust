// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::telemetry::ltm::Ltm;
use bf_oracle::Rng;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};
use std::collections::BTreeSet;

#[test]
fn matches_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    let (mut rust, mut port) = (Ltm::default(), Pipe::default());
    let mut rng = Rng::new(1);
    let mut kinds = BTreeSet::new();
    let mut now_ms = 1000;
    for n in 0..20_000 {
        now_ms += rng.next_u32() % 130;
        let d = random_data(&mut rng);
        apply(&fc, &d);
        fc.set_time(u64::from(now_ms) * 1000);
        fc.call("handleLtmTelemetry");
        rust.process(now_ms, &d, &mut port);
        let sent = std::mem::take(&mut port.tx);
        assert_bytes(&sent, &fc.serial_tx(PORT), &format!("Aufruf {n}, {d:?}"));
        kinds.extend(
            sent.windows(3)
                .filter(|w| w.starts_with(b"$T"))
                .map(|w| w[2]),
        );
    }
    assert!([b'A', b'G', b'S', b'O'].iter().all(|k| kinds.contains(k)));
}

#[test]
fn uart_settings() {
    let (fc, _) = boot_telemetry(3, |_| {});
    // Baudrate, Betriebsart, Optionen, die der Aufrufer einstellen muss
    let (baud, mode, _) = fc.uart_settings(PORT).unwrap();
    assert_eq!((baud, mode), (19_200, 2));
}
