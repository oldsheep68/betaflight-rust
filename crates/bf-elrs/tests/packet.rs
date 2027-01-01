// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c
//! Pakete prüfen, Kanäle lesen, Telemetrie bilden gegen das C-Original.
mod common;
use common::*;

/// Ein Schritt, der zu dieser Aufgabe gehört: in C und Rust ausführen und vergleichen.
fn step(w: &mut World, channels: &mut [u16; CHANNELS]) {
    let step = w.next();
    // Nur für die Schritte dieser Aufgabe einen Rust-Empfänger bilden.
    let needs_rust = matches!(
        step,
        Step::Packet { .. } | Step::Hop | Step::TelemetryDue | Step::Telemetry
    );
    let r = if needs_rust { Some(w.rust()) } else { None };
    // Vor dem Schritt in C: Paket prüfen, falls es eines ist und die Verbindung steht.
    let valid_before = match (&step, &r) {
        (Step::Packet { data, .. }, Some(r)) if w.c.state().connection == 0 => Some(r.valid(data)),
        _ => None,
    };
    let out = w.apply(step);
    let Some(mut r) = r else { return };
    match step {
        Step::Packet { data, .. } => {
            if let Some(valid) = valid_before {
                // Jedes gültige Paket meldet C mit `true`, ausser Paketart 3.
                if data[0] & 3 != 3 {
                    assert_eq!(valid, out.flag, "valid bei {step:?}");
                } else {
                    assert!(!out.flag, "Paketart 3 muss in C false melden");
                }
            }
            // Nach einem Kanalpaket die Kanäle vergleichen.
            if out.flag && data[0] & 3 == 0 && w.c.state().connection == 0 {
                let mut r2 = w.rust();
                r2.channels(channels);
                assert_eq!(*channels, w.c.channels(), "Kanäle bei {step:?}");
                assert_eq!(
                    r2.tx_power,
                    w.c.state().tx_power as u8,
                    "tx_power bei {step:?}"
                );
            }
        }
        Step::Hop => {
            let due = r.hop_due();
            assert_eq!(due, out.flag, "hop_due bei {step:?}");
            assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
            same(&r, &w.c, "Hop");
        }
        Step::TelemetryDue => {
            let due = r.telemetry_due();
            assert_eq!(due, out.flag, "telemetry_due bei {step:?}");
            same(&r, &w.c, "TelemetryDue");
        }
        Step::Telemetry => {
            let packet = r.telemetry();
            assert_eq!(packet, out.telemetry, "Telemetriepaket");
            assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
            same(&r, &w.c, "Telemetry");
        }
        _ => {}
    }
}

#[test]
fn hop_and_telemetry_match_c() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            for seed in 1..=2u32 {
                for ratio in 1..=7u8 {
                    for hybrid in [false, true] {
                        let mut w = World::new(v4, rate, seed);
                        w.tx.ratio = ratio;
                        w.tx.hybrid = hybrid;
                        if !w.run(20_000, |s| s.connection == 0) {
                            // Manche Kombinationen verbinden nicht innerhalb der Frist.
                            continue;
                        }
                        let mut channels = [0u16; CHANNELS];
                        for _ in 0..20_000 {
                            step(&mut w, &mut channels);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn quick_match_c() {
    // Kurzer Lauf über beide Versionen und Schaltermodi bei 1000 Hz und 1:2;
    // schnelle Rückmeldung für die Fehlerprobe der Gegenprüfung T-5666.
    for v4 in [false, true] {
        for hybrid in [false, true] {
            let mut w = World::new(v4, 0, 1);
            w.tx.ratio = 7; // 1:2
            w.tx.hybrid = hybrid;
            if !w.run(20_000, |s| s.connection == 0) {
                continue;
            }
            let mut channels = [0u16; CHANNELS];
            for _ in 0..8000 {
                step(&mut w, &mut channels);
            }
        }
    }
}

#[test]
fn burst_max_at_1000hz_1to2() {
    // Betriebsart 0 (1000 Hz) mit Verhältnis 1:2: `burst_max` ist 255 (C-FIX(F-118)).
    for v4 in [false, true] {
        let mut w = World::new(v4, 0, 1);
        w.tx.ratio = 7; // 1:2
        w.connect();
        let mut channels = [0u16; CHANNELS];
        for _ in 0..2000 {
            step(&mut w, &mut channels);
            if w.c.state().burst_valid != 0 {
                break;
            }
        }
        assert_eq!(w.c.state().burst_max, 255, "burst_max bei v4={v4}");
        let r = w.rust();
        assert_eq!(r.burst_max, 255, "Rust burst_max bei v4={v4}");
    }
}

#[test]
fn random_packets_match_c() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 1);
        w.connect();
        // SAFETY: Signaturen aus rx/expresslrs.c und rx/expresslrs.h.
        let validate = unsafe {
            w.c.c
                .func::<extern "C" fn(*mut u8) -> bool>("expresslrs.c:validatePacketCrcStd")
        };
        let set_rc = unsafe {
            w.c.c
                .func::<extern "C" fn(*mut u16, *const u8)>("expressLrsSetRcDataFromPayload")
        };
        let mut rng = Rng::new(if v4 { 0x7777 } else { 0x5555 });
        for _ in 0..100_000 {
            let mut packet = [0u8; 8];
            rng.bytes(&mut packet);
            // Prüfsumme: C arbeitet auf `dmaBuffer` und verändert es dabei.
            w.c.c.write("expresslrs.c:dmaBuffer", packet);
            let c_valid = validate(w.c.c.addr("expresslrs.c:dmaBuffer").cast());
            let r = w.rust();
            assert_eq!(r.valid(&packet), c_valid, "valid bei {packet:?}");
            // Kanäle aus demselben Paket, in beiden Implementierungen.
            let mut r = w.rust();
            r.payload = packet;
            let mut rust_channels = [0u16; CHANNELS];
            r.channels(&mut rust_channels);
            let mut c_channels = [0u16; CHANNELS];
            set_rc(c_channels.as_mut_ptr(), packet.as_ptr());
            assert_eq!(rust_channels, c_channels, "Kanäle bei {packet:?}");
            assert_eq!(r.tx_power, w.c.state().tx_power as u8, "tx_power");
        }
    }
}
