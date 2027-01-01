// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c
//! Suche, Verbindung und Verlust gegen das C-Original: jeder Durchgang der
//! Hauptschleife in simulierten Funkstrecken, dazu Start und Koppeln.
//!
//! Hinweis: `CElrs::poll()` in bf-oracle-fc maskiert den Rückgabewert von
//! `expressLrsDataReceived` mit `& 1` (RX_SPI_RECEIVED_BIND), obwohl
//! `RX_SPI_RECEIVED_DATA = (1 << 1) = 2` ist. `Outcome::flag` ist daher für
//! `Step::Poll` immer `false`. Der Test vergleicht `Poll::packet` stattdessen
//! mit dem DATA-Bit von `rfPacketStatus`, das `copy()` in `received` übernimmt.
mod common;
use common::*;

/// C: `RX_SPI_RECEIVED_DATA` in rx/rx_spi.h
const RX_SPI_RECEIVED_DATA: u8 = 1 << 1;

/// Ein Schritt der Funkstrecke: erst in C, bei `Step::Poll` derselbe in Rust.
/// Vergleicht Rückgabe, Befehle und den ganzen Zustand.
fn step(w: &mut World) {
    let step = w.next();
    let mut r = w.rust();
    // `rfPacketStatus` vor `apply` lesen; der Poll in C löscht es.
    let rf_packet_status = w.c.c.read::<u8>("rfPacketStatus");
    let out = w.apply(step);
    if step != Step::Poll {
        return;
    }
    let p = r.poll(true);
    // `out.flag` ist durch den Masken-Fehler in `CElrs::poll()` immer false;
    // verglichen wird mit dem DATA-Bit des tatsächlichen `rfPacketStatus`.
    let expected_packet = (rf_packet_status & RX_SPI_RECEIVED_DATA) != 0;
    assert_eq!(p.packet, expected_packet, "packet bei {step:?}");
    assert_eq!(p.save, out.save, "save bei {step:?}");
    assert_eq!(p.report, out.report, "report bei {step:?}");
    if let Some(mode) = out.mode {
        assert_eq!(r.mode(), mode, "mode bei {step:?}");
    }
    assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
    same(&r, &w.c, "Poll");
}

#[test]
fn poll_matches_c() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            for seed in 1..=3u32 {
                let mut w = World::new(v4, rate, seed);
                for _ in 0..20_000 {
                    step(&mut w);
                }
            }
        }
    }
}

#[test]
fn poll_matches_c_with_losses() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            let mut w = World::new(v4, rate, 1);
            w.connect();
            // Sender für 6 s aus, dann wieder ein
            w.tx.on = false;
            let end = w.now + 6_000_000;
            while w.now < end {
                step(&mut w);
            }
            w.tx.on = true;
            for _ in 0..5000 {
                step(&mut w);
            }
        }
    }
}

#[test]
fn poll_matches_c_with_rate_change() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 1);
        w.connect();
        // Betriebsart während der Verbindung wechseln
        w.tx.rate = 4;
        for _ in 0..10_000 {
            step(&mut w);
        }
    }
}

#[test]
fn poll_matches_c_with_high_loss_and_jitter() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            let mut w = World::new(v4, rate, 2);
            w.loss = 600;
            w.jitter = 900;
            for _ in 0..20_000 {
                step(&mut w);
            }
        }
    }
}

#[test]
fn model_change_loses_and_recovers() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 3);
        w.connect();
        w.tx.set_model(7);
        let mut saw_pending = false;
        let mut saw_save = false;
        let end = w.now + 10_000_000;
        while w.now < end {
            let step = w.next();
            let mut r = w.rust();
            let rf_packet_status = w.c.c.read::<u8>("rfPacketStatus");
            let out = w.apply(step);
            if w.c.state().connection == 3 {
                saw_pending = true;
            }
            if out.save {
                saw_save = true;
            }
            if step != Step::Poll {
                continue;
            }
            let p = r.poll(true);
            let expected_packet = (rf_packet_status & RX_SPI_RECEIVED_DATA) != 0;
            assert_eq!(p.packet, expected_packet, "packet bei {step:?}");
            assert_eq!(p.save, out.save, "save bei {step:?}");
            assert_eq!(p.report, out.report, "report bei {step:?}");
            if let Some(mode) = out.mode {
                assert_eq!(r.mode(), mode, "mode bei {step:?}");
            }
            assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
            same(&r, &w.c, "Poll");
            if saw_pending && saw_save && w.c.state().connection == 0 {
                break;
            }
        }
        assert!(saw_pending, "nie Connection::Pending bei v4={v4}");
        assert!(saw_save, "nie save bei v4={v4}");
        assert_eq!(
            w.c.state().connection,
            0,
            "keine Verbindung nach Modellwechsel"
        );
    }
}

#[test]
fn bind_enters_binding_mode() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 1);
        w.connect();
        // Koppeln anfordern; der nächste Rust-Empfänger übernimmt `bind_requested`.
        w.c.bind();
        let mut entered = false;
        for _ in 0..2000 {
            let step = w.next();
            let mut r = w.rust();
            let rf_packet_status = w.c.c.read::<u8>("rfPacketStatus");
            let out = w.apply(step);
            if step != Step::Poll {
                continue;
            }
            let p = r.poll(true);
            let expected_packet = (rf_packet_status & RX_SPI_RECEIVED_DATA) != 0;
            assert_eq!(p.packet, expected_packet, "packet bei {step:?}");
            assert_eq!(p.save, out.save, "save bei {step:?}");
            assert_eq!(p.report, out.report, "report bei {step:?}");
            if let Some(mode) = out.mode {
                assert_eq!(r.mode(), mode, "mode bei {step:?}");
            }
            assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
            same(&r, &w.c, "Poll");
            if w.c.state().binding != 0 {
                entered = true;
                break;
            }
        }
        assert!(entered, "nie in den Koppelmodus gewechselt bei v4={v4}");
        // Der Sender sendet jetzt Kopplungspakete.
        w.tx.bind = true;
        w.tx.rate = 5;
        w.tx.uid = [0, 0, 77, 66, 55, 40];
        for _ in 0..2000 {
            step(&mut w);
        }
    }
}

#[test]
fn init_matches_c() {
    for v4 in [false, true] {
        for has_uid in [false, true] {
            for domain in [0u8, 1] {
                let uid = if has_uid { UID } else { [0; 6] };
                let settings = Settings {
                    reset_pin: 1,
                    busy_pin: 2,
                    uid,
                    domain,
                    rate: 2,
                    model: 0xFF,
                };
                let c = CElrs::new(v4, false);
                c.set_time(1_000_000);
                assert!(c.start(settings, true));
                let log = c.take_log();

                let cfg = Config {
                    resetIoTag: settings.reset_pin,
                    busyIoTag: settings.busy_pin,
                    UID: settings.uid,
                    domain: settings.domain,
                    rateIndex: settings.rate,
                    modelId: settings.model,
                };
                let version = if v4 { Version::V4 } else { Version::V3 };
                let mut r = Link::new(
                    Sim {
                        us: 1_000_000,
                        ms: 1000,
                        ..Default::default()
                    },
                    version,
                    cfg,
                );
                r.init();

                assert_eq!(
                    r.hw.events,
                    log.radio(),
                    "Befehle bei v4={v4} uid={has_uid} domain={domain}"
                );
                same(&r, &c, "init");
            }
        }
    }
}

#[test]
fn poll_not_ready_does_not_start_receiving() {
    for v4 in [false, true] {
        let settings = Settings {
            reset_pin: 1,
            busy_pin: 2,
            uid: UID,
            domain: 0,
            rate: 2,
            model: 0xFF,
        };
        let cfg = Config {
            resetIoTag: settings.reset_pin,
            busyIoTag: settings.busy_pin,
            UID: settings.uid,
            domain: settings.domain,
            rateIndex: settings.rate,
            modelId: settings.model,
        };
        let version = if v4 { Version::V4 } else { Version::V3 };
        let mut r = Link::new(
            Sim {
                us: 1_000_000,
                ms: 1000,
                ..Default::default()
            },
            version,
            cfg,
        );
        r.init();
        r.hw.events.clear();

        // `poll(false)` darf den Empfang nicht einschalten.
        let p = r.poll(false);
        assert!(!p.packet);
        assert!(
            !r.hw.events.contains(&Event::Receive),
            "Empfang eingeschaltet bei poll(false)"
        );
        assert!(!r.started, "started gesetzt bei poll(false)");

        // `poll(true)` schaltet den Empfang ein.
        let _ = r.poll(true);
        assert!(
            r.hw.events.contains(&Event::Receive),
            "Empfang nicht eingeschaltet bei poll(true)"
        );
        assert!(r.started, "started nicht gesetzt bei poll(true)");
    }
}

#[test]
fn stop_matches_c() {
    for v4 in [false, true] {
        // Stop vor dem ersten Poll: C tut nichts, weil `started` nicht gesetzt ist
        // (expresslrs.c:1296, `expressLrsStop`).
        let mut w = World::new(v4, 2, 1);
        let mut r = w.rust();
        w.c.stop();
        let log = w.c.take_log();
        r.stop();
        assert_eq!(
            r.hw.events,
            log.radio(),
            "Befehle bei stop vor Start v4={v4}"
        );
        same(&r, &w.c, "stop vor Start");

        // Stop mit bestehender Verbindung: C verliert die Verbindung.
        w.connect();
        let mut r = w.rust();
        w.c.stop();
        let log = w.c.take_log();
        r.stop();
        assert_eq!(r.hw.events, log.radio(), "Befehle bei stop v4={v4}");
        same(&r, &w.c, "stop");
    }
}

#[test]
fn odd_uid_iq_inverted_matches_c() {
    // uid[5] ungerade: C invertiert das IQ-Signal auch ausserhalb des Koppelns
    // (expresslrs.c:353, `receiver.inBindingMode || (receiver.UID[5] & 0x01)`).
    for v4 in [false, true] {
        let uid = [0, 0, 11, 22, 33, 45];
        let settings = Settings {
            reset_pin: 1,
            busy_pin: 2,
            uid,
            domain: 0,
            rate: 2,
            model: 0xFF,
        };
        // Start wie in init_matches_c: der Configure-Befehl enthält iq_inverted.
        let c = CElrs::new(v4, false);
        c.set_time(1_000_000);
        assert!(c.start(settings, true));
        let log = c.take_log();
        let cfg = Config {
            resetIoTag: settings.reset_pin,
            busyIoTag: settings.busy_pin,
            UID: settings.uid,
            domain: settings.domain,
            rateIndex: settings.rate,
            modelId: settings.model,
        };
        let version = if v4 { Version::V4 } else { Version::V3 };
        let mut r = Link::new(
            Sim {
                us: 1_000_000,
                ms: 1000,
                ..Default::default()
            },
            version,
            cfg,
        );
        r.init();
        assert_eq!(r.hw.events, log.radio(), "Init-Befehle bei v4={v4}");
        same(&r, &c, "Init mit ungerader UID");

        // Laufender Betrieb mit derselben Kennung, inklusive Betriebsartenwechsel.
        let mut w = World::with(v4, settings, 1);
        for _ in 0..20_000 {
            step(&mut w);
        }
    }
}
