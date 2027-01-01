// SPDX-License-Identifier: GPL-3.0-or-later
//! Die Funkstrecke selbst: C verbindet sich, empfängt, antwortet und lässt sich koppeln.
mod common;
use common::*;

#[test]
fn connects_at_every_rate() {
    for v4 in [false, true] {
        for rate in 0..6 {
            let mut w = World::new(v4, rate, 1);
            w.connect();
            let (mut packets, mut lost, mut telemetry, mut requests) = (0, 0, 0, 0);
            w.tx.send_msp(&[0, 0, 0x7A, 0, 0, 0x30, 0, 100, 1, 2, 3, 4, 5]);
            let end = w.now + 5_000_000;
            while w.now < end {
                let step = w.next();
                let out = w.apply(step);
                packets += u32::from(matches!(step, Step::Packet { .. }) && out.flag);
                telemetry += u32::from(step == Step::Telemetry);
                requests += u32::from(out.request.is_some());
                lost += u32::from(w.c.state().connection != 0);
            }
            let s = w.c.state();
            println!("{v4} {rate}: {packets} Pakete, {telemetry} Telemetrie, {requests} MSP, {lost} ohne Verbindung, LQ {}, Offset {}, Timer {}", s.uplink_lq, s.offset_ticks, s.timer_state);
            assert_eq!(lost, 0);
            assert!(s.uplink_lq > 80, "{s:?}");
            assert_eq!(requests, 1);
        }
    }
}

#[test]
fn copy_is_complete() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 2);
        for i in 0..20_000 {
            let step = w.next();
            w.apply(step);
            if i % 97 == 0 {
                same(&w.rust(), &w.c, "Kopie");
            }
        }
    }
}

#[test]
fn binds_and_changes_model_and_rate() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 3);
        w.connect();
        w.tx.set_model(5);
        assert!(w.run(3000, |s| s.config_changed != 0), "Modell");
        assert!(
            w.run(3000, |s| s.connection == 0 && s.model_match != 0),
            "wieder da"
        );
        assert_eq!(w.c.settings().model, 5);
        w.c.bind();
        w.tx.bind = true;
        w.tx.rate = 5;
        w.tx.uid = [0, 0, 77, 66, 55, 40];
        assert!(
            w.run(3000, |s| s.binding == 0 && s.config_changed != 0),
            "gekoppelt"
        );
        assert_eq!(w.c.settings().uid, w.tx.uid);
        w.tx.bind = false;
        w.tx.rate = 3;
        assert!(
            w.run(30_000, |s| s.connection == 0 && s.rate == 3),
            "neue Kennung"
        );
    }
}
