// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c
//! Empfangene Pakete verarbeiten gegen das C-Original: jedes Paket in
//! simulierten Funkstrecken samt Abgleich, MSP, Modellwechsel und Koppeln.
mod common;
use common::*;

/// Ein Schritt der Funkstrecke: erst in C, bei `Step::Packet` derselbe in Rust.
/// Vergleicht Rückgabe, Merker, Payload, MSP-Teilrahmen, Befehle und den ganzen
/// Zustand; nach jedem Schritt auch Kennung und Modell der Einstellungen.
fn step(w: &mut World) -> Outcome {
    let step = w.next();
    let mut r = w.rust();
    let out = w.apply(step);
    if let Step::Packet { data, time_us, .. } = step {
        let flag = r.packet(&data, time_us);
        assert_eq!(flag, out.flag, "Rückgabe bei {step:?}");
        assert_eq!(r.received, flag, "received bei {step:?}");
        assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
        assert_eq!(r.request, out.request, "MSP-Teilrahmen bei {step:?}");
        if flag {
            assert_eq!(r.payload, w.c.payload(), "Payload bei {step:?}");
        }
        same(&r, &w.c, "Packet");
    }
    // Kennung und Modell ändern sich nur in Paket-Schritten, der Vergleich
    // gilt deshalb für jeden Schritt.
    let settings = w.c.settings();
    assert_eq!(r.cfg.UID, settings.uid, "Kennung bei {step:?}");
    assert_eq!(r.cfg.modelId, settings.model, "Modell bei {step:?}");
    out
}

/// Wie [`step`], läuft aber, bis `done` zutrifft, höchstens `ms` Millisekunden.
fn run_until(w: &mut World, ms: u64, done: impl Fn(&State) -> bool) -> bool {
    let end = w.now + ms * 1000;
    while w.now < end {
        step(w);
        if done(&w.c.state()) {
            return true;
        }
    }
    false
}

#[test]
fn packet_matches_c() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            for seed in 1..=2u32 {
                let mut w = World::new(v4, rate, seed);
                w.damage = 100;
                for _ in 0..20_000 {
                    step(&mut w);
                }
            }
        }
    }
}

#[test]
fn wrong_model_keeps_payload() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 1);
        w.connect();
        // Modellnummer am Sender ohne MSP-Nachricht an den Empfänger ändern.
        w.tx.model = 9;
        // Warten, bis der Empfänger die Abweichung bemerkt hat; von da an
        // darf die Verbindung stehen, aber das Payload sich nicht mehr ändern.
        assert!(
            run_until(&mut w, 3000, |s| s.model_match == 0),
            "Abweichung bemerkt bei v4={v4}"
        );
        let payload = w.c.payload();
        let end = w.now + 5_000_000;
        while w.now < end {
            step(&mut w);
            assert_ne!(w.c.state().connection, 2, "Verbindung verloren bei v4={v4}");
            assert_eq!(w.c.payload(), payload, "Payload geändert bei v4={v4}");
        }
        assert_eq!(w.c.state().connection, 0, "keine Verbindung bei v4={v4}");
    }
}

#[test]
fn msp_request_matches_c() {
    for v4 in [false, true] {
        for frame_type in [0x7Au8, 0x7C] {
            let mut w = World::new(v4, 2, 1);
            w.connect();
            let message = [0, 0, frame_type, 0, 0, 0x30, 0, 100, 1, 2, 3, 4, 5];
            let mut next_send = w.now;
            let mut requests = 0;
            let end = w.now + 10_000_000;
            while w.now < end {
                if w.now >= next_send {
                    w.tx.send_msp(&message);
                    next_send = w.now + 200_000;
                }
                let out = step(&mut w);
                requests += usize::from(out.request.is_some());
            }
            assert!(
                requests > 0,
                "kein MSP-Teilrahmen bei {frame_type:#04x} v4={v4}"
            );
        }
    }
}

#[test]
fn msp_ping_matches_c() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 1);
        w.connect();
        let message = [0, 0, 0x28, 0, 0, 0x30, 0, 100, 1, 2, 3, 4, 5];
        let mut next_send = w.now;
        let mut pings = 0;
        let end = w.now + 10_000_000;
        while w.now < end {
            if w.now >= next_send {
                w.tx.send_msp(&message);
                next_send = w.now + 200_000;
            }
            // Damit jeder abgeschlossene Ping als Wechsel 0 -> 1 sichtbar wird.
            // Das Flag steuert in C nur den Inhalt von Telemetrierahmen.
            w.c.c.write("deviceInfoReplyPending", 0u8);
            let step = w.next();
            let mut r = w.rust();
            let out = w.apply(step);
            if let Step::Packet { data, time_us, .. } = step {
                let flag = r.packet(&data, time_us);
                assert_eq!(flag, out.flag, "Rückgabe bei {step:?}");
                let c_ping = w.c.c.read::<u8>("deviceInfoReplyPending") != 0;
                assert_eq!(r.ping, c_ping, "Ping bei {step:?}");
                pings += usize::from(c_ping);
                assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
                assert_eq!(r.request, out.request, "MSP-Teilrahmen bei {step:?}");
                same(&r, &w.c, "Packet");
            }
        }
        assert!(pings > 0, "kein Ping bei v4={v4}");
    }
}

#[test]
fn model_change_and_bind_match_c() {
    for v4 in [false, true] {
        let mut w = World::new(v4, 2, 3);
        w.connect();
        // Modellwechsel wie in tests/world.rs
        w.tx.set_model(5);
        assert!(
            run_until(&mut w, 3000, |s| s.config_changed != 0),
            "Modell bei v4={v4}"
        );
        assert!(
            run_until(&mut w, 3000, |s| s.connection == 0 && s.model_match != 0),
            "wieder da bei v4={v4}"
        );
        assert_eq!(w.c.settings().model, 5, "Modell gespeichert bei v4={v4}");
        // Koppeln wie in tests/world.rs
        w.c.bind();
        w.tx.bind = true;
        w.tx.rate = 5;
        w.tx.uid = [0, 0, 77, 66, 55, 40];
        assert!(
            run_until(&mut w, 3000, |s| s.binding == 0 && s.config_changed != 0),
            "gekoppelt bei v4={v4}"
        );
        assert_eq!(w.c.settings().uid, w.tx.uid, "Kennung bei v4={v4}");
        w.tx.bind = false;
        w.tx.rate = 3;
        assert!(
            run_until(&mut w, 30_000, |s| s.connection == 0 && s.rate == 3),
            "neue Kennung bei v4={v4}"
        );
    }
}

#[test]
fn ratio_and_hybrid_change_match_c() {
    for v4 in [false, true] {
        for rate in [0u8, 2, 5] {
            let mut w = World::new(v4, rate, 1);
            w.connect();
            // Verhältnis und Schaltermodus im Flug wechseln
            w.tx.ratio = 7; // 1:2
            w.tx.hybrid = true;
            for _ in 0..5000 {
                step(&mut w);
            }
            w.tx.ratio = 1; // 1:128
            w.tx.hybrid = false;
            for _ in 0..5000 {
                step(&mut w);
            }
        }
    }
}

/// Ein Empfänger nach `init`, die Uhr steht auf 1 s.
fn initialized(v4: bool) -> Link<Sim> {
    let cfg = Config {
        resetIoTag: 1,
        busyIoTag: 2,
        UID,
        domain: 0,
        rateIndex: 2,
        modelId: 0xFF,
    };
    let version = if v4 { Version::V4 } else { Version::V3 };
    let mut l = Link::new(
        Sim {
            us: 1_000_000,
            ms: 1000,
            ..Default::default()
        },
        version,
        cfg,
    );
    l.init();
    l.hw.events.clear();
    l
}

/// Ein Paket der Art 3 mit gültiger Prüfsumme, wie `validatePacketCrcStd` es prüft.
fn type_three(l: &Link<Sim>) -> [u8; PACKET] {
    let mut p = [3u8, 1, 2, 3, 4, 5, 6, 0];
    let nonce_validator = match l.version {
        Version::V3 => 0,
        Version::V4 => u16::from(l.nonce),
    };
    let crc = l.crc.sum(&p[..7], l.crc_init ^ nonce_validator);
    p[0] = 3 | (((crc >> 8) as u8) << 2);
    p[7] = crc as u8;
    p
}

#[test]
fn type_three_is_rejected_after_time_marks() {
    for v4 in [false, true] {
        let mut l = initialized(v4);
        let p = type_three(&l);
        assert!(l.valid(&p), "Prüfsumme bei v4={v4}");
        l.received = true;
        l.last_valid_ms = 7;
        assert!(!l.packet(&p, 500_000), "Art 3 angenommen bei v4={v4}");
        assert!(!l.received, "received bei v4={v4}");
        // `last_valid_ms` und `phase.external` sind schon gesetzt …
        assert_eq!(l.last_valid_ms, 1000, "last_valid_ms bei v4={v4}");
        assert_eq!(
            l.phase.external,
            Some(500_250),
            "phase.external bei v4={v4}"
        );
        // … aber Messwerte, Güte und Zyklus bleiben unangetastet.
        assert_eq!(l.rssi, 0, "rssi bei v4={v4}");
        assert_eq!(l.snr, 0, "snr bei v4={v4}");
        assert_eq!(l.quality.value, 0, "Güte bei v4={v4}");
        assert_eq!(l.cycle_multiplier, 5, "cycle_multiplier bei v4={v4}");
        assert!(l.hw.events.is_empty(), "Befehle bei v4={v4}");
    }
}

#[test]
fn invalid_crc_clears_received_only() {
    for v4 in [false, true] {
        let mut l = initialized(v4);
        let mut p = type_three(&l);
        p[3] ^= 0x01; // Ein Bit kippt, die Prüfsumme stimmt nicht mehr.
        assert!(!l.valid(&p), "Prüfsumme bei v4={v4}");
        l.received = true;
        l.last_valid_ms = 7;
        l.phase.external = Some(42);
        assert!(!l.packet(&p, 500_000), "Paket angenommen bei v4={v4}");
        assert!(!l.received, "received bei v4={v4}");
        assert_eq!(l.last_valid_ms, 7, "last_valid_ms bei v4={v4}");
        assert_eq!(l.phase.external, Some(42), "phase.external bei v4={v4}");
        assert!(l.hw.events.is_empty(), "Befehle bei v4={v4}");
    }
}

/// Ein empfangbereiter Empfänger nach `start`, die Uhr steht auf 1 s.
/// C: `expressLrsSpiInit`, das Funkprotokoll ohne Baustein. Der Payload-Zeiger
/// von C ist noch nicht gesetzt; die Pakete hier lösen das Kopieren nicht aus.
fn fresh(v4: bool) -> CElrs {
    let c = CElrs::new(v4, false);
    c.set_time(1_000_000);
    let settings = Settings {
        reset_pin: 1,
        busy_pin: 2,
        uid: UID,
        domain: 0,
        rate: 2,
        model: 0xFF,
    };
    assert!(c.start(settings, true));
    c.take_log();
    c
}

/// Ein Paket mit gültiger Prüfsumme, wie der Sender es für den Empfänger
/// in seinem jetzigen Zustand bauen würde. `kind` ist die Paketart in den
/// unteren zwei Bits von Byte 0, `body` die Bytes 1 bis 6.
fn craft(r: &Link<Sim>, c: &CElrs, kind: u8, body: [u8; 6]) -> [u8; PACKET] {
    let mut p = [0u8; PACKET];
    p[1..7].copy_from_slice(&body);
    // Byte 0 für die Prüfsumme: bei Version 3, Kanalpaket und Wide-Modus
    // mit dem FHSS-Slot, sonst nur die Paketart (C: `validatePacketCrcStd`).
    let slot = if r.version == Version::V3 && kind == 0 && !r.hybrid {
        let hop = base::RATES.get(r.rate).map_or(1, |rate| rate.hop);
        (r.nonce % hop).wrapping_add(1)
    } else {
        0
    };
    p[0] = kind | (slot << 2);
    let init = match r.version {
        Version::V3 => r.crc_init,
        Version::V4 if kind == 2 => r.crc_init,
        Version::V4 => r.crc_init ^ u16::from(r.nonce),
    };
    let crc = c.crc(&p, init);
    p[0] = kind | (((crc >> 8) as u8) << 2);
    p[7] = crc as u8;
    p
}

/// Ein Paket in C und in einem frisch aus C kopierten Rust-Empfänger
/// ausführen und Rückgabe, Merker, Befehle, Teilrahmen, Payload und den
/// ganzen Zustand vergleichen. Liefert die Rückgabe.
#[track_caller]
fn run_packet(c: &CElrs, v4: bool, p: &[u8; PACKET], time_us: u32, rssi: i8, snr: i8) -> bool {
    c.c.write("bf_rssi", rssi);
    c.c.write("bf_snr", snr);
    let mut r = copy(c, v4);
    let out = c.packet(p, time_us, rssi, snr);
    let flag = r.packet(p, time_us);
    assert_eq!(flag, out, "Rückgabe");
    assert_eq!(r.received, flag, "received");
    let log = c.take_log();
    assert_eq!(r.hw.events, log.radio(), "Befehle");
    let request = log.events.iter().find_map(|e| match e {
        Event::Msp(m) => m.as_slice().try_into().ok(),
        _ => None,
    });
    assert_eq!(r.request, request, "MSP-Teilrahmen");
    assert_eq!(r.payload, c.payload(), "Payload");
    same(&r, c, "Paket");
    flag
}

#[test]
fn sync_with_wrong_uid_matches_c() {
    for v4 in [false, true] {
        for wrong in [4usize, 5] {
            // Abgleichpaket mit falscher Kennung: C bricht in
            // `processRFSyncPacket` vor allen Änderungen ab, aber
            // `processRFPacket` zählt das Paket trotzdem als empfangen.
            let c = fresh(v4);
            let r = copy(&c, v4);
            let before = c.state();
            // Bytes 1 bis 6: Sprungziel, Paketzähler, Betriebsart und
            // Schaltermodus, Kennung 3 (nur Version 3), 4 und 5.
            let mut body = [3, r.nonce, 0, 0, r.uid[4], r.uid[5]];
            if v4 {
                body[2] = 29; // RATE_LORA_2G4_500HZ
            } else {
                body[2] = 4 << 4; // rateIndex 4
                body[3] = r.uid[3];
            }
            // wrong = 4: UID4 kippt ganz; wrong = 5: oberes Bit von UID5 kippt.
            body[wrong] ^= if wrong == 4 { 0xFF } else { 0x80 };
            let p = craft(&r, &c, 2, body);
            assert!(
                run_packet(&c, v4, &p, 1_000_000, -50, 10),
                "Paket gültig bei v4={v4} wrong={wrong}"
            );
            let s = c.state();
            assert_eq!(
                s.connection, before.connection,
                "Verbindung v4={v4} wrong={wrong}"
            );
            assert_eq!(
                s.last_sync_ms, before.last_sync_ms,
                "last_sync_ms v4={v4} wrong={wrong}"
            );
            assert_eq!(
                s.next_rate, before.next_rate,
                "next_rate v4={v4} wrong={wrong}"
            );
            assert_eq!(
                s.model_match, before.model_match,
                "model_match v4={v4} wrong={wrong}"
            );
            assert_eq!(s.nonce, before.nonce, "nonce v4={v4} wrong={wrong}");
            assert_eq!(
                s.fhss_index, before.fhss_index,
                "fhss_index v4={v4} wrong={wrong}"
            );
            // Empfangene Pakete zählen auch ohne Abgleich.
            assert_eq!(s.rssi, -50, "rssi v4={v4} wrong={wrong}");
            assert_eq!(s.snr, 10, "snr v4={v4} wrong={wrong}");
            assert_eq!(s.lq, before.lq + 1, "Güte v4={v4} wrong={wrong}");
            assert_eq!(
                s.cycle_multiplier, 10,
                "cycle_multiplier v4={v4} wrong={wrong}"
            );
        }
    }
}

#[test]
fn msp_without_connection_matches_c() {
    for v4 in [false, true] {
        // MSP-Paket ohne Verbindung: `processRFMspPacket` kehrt vor
        // `receiveMspData` zurück, `processRFPacket` meldet das Paket
        // trotzdem als empfangen.
        let c = fresh(v4);
        let r = copy(&c, v4);
        let before = c.state();
        // Byte 1: Stücknummer 1, Bytes 2 bis 6: Nutzdaten ohne Koppeln (0x09).
        let p = craft(&r, &c, 1, [1, 0x7A, 0, 0, 0, 0]);
        assert!(
            run_packet(&c, v4, &p, 1_000_000, -50, 10),
            "Paket gültig bei v4={v4}"
        );
        let s = c.state();
        assert_eq!(s.msp_package, before.msp_package, "msp_package bei v4={v4}");
        assert_eq!(s.msp_offset, before.msp_offset, "msp_offset bei v4={v4}");
        assert_eq!(s.msp_confirm, before.msp_confirm, "msp_confirm bei v4={v4}");
        assert_eq!(
            s.msp_finished, before.msp_finished,
            "msp_finished bei v4={v4}"
        );
        assert_eq!(s.rssi, -50, "rssi bei v4={v4}");
    }
}

#[test]
fn rc_without_connection_matches_c() {
    for v4 in [false, true] {
        // Kanalpaket ohne Verbindung: weder Bestätigung noch Payload noch
        // Wide-Index ändern sich, das Paket gilt trotzdem als empfangen.
        let c = fresh(v4);
        let r = copy(&c, v4);
        let before = c.state();
        let payload = c.payload();
        // Bytes 1 bis 5: Kanaldaten, Byte 6: Schalter mit Bestätigungsbit.
        let p = craft(&r, &c, 0, [1, 2, 3, 4, 5, 0x40]);
        assert!(
            run_packet(&c, v4, &p, 1_000_000, -50, 10),
            "Paket gültig bei v4={v4}"
        );
        let s = c.state();
        assert_eq!(c.payload(), payload, "Payload bei v4={v4}");
        assert_eq!(s.wide_index, before.wide_index, "wide_index bei v4={v4}");
        assert_eq!(s.sender, before.sender, "Sender bei v4={v4}");
        assert_eq!(
            s.sender_confirm, before.sender_confirm,
            "Bestätigung bei v4={v4}"
        );
        assert_eq!(s.rssi, -50, "rssi bei v4={v4}");
    }
}

#[test]
fn msp_package_index_masking_matches_c() {
    for v4 in [false, true] {
        // Byte 1 eines MSP-Pakets: Bei Version 4 sind die unteren 7 Bits die
        // Stücknummer und Bit 7 die Bestätigung des Senders (C: Bitfeld
        // `packageIndex:7`), bei Version 3 ist das ganze Byte die Stücknummer.
        let mut w = World::new(v4, 2, 1);
        w.connect();
        w.c.c.write("bf_rssi", -50);
        w.c.c.write("bf_snr", 10);
        let r = w.rust();
        let before = w.c.state();
        // Stücknummer 1 mit gesetztem Bestätigungsbit.
        let p = craft(&r, &w.c, 1, [0x81, 0x7A, 0, 0, 0, 0]);
        assert!(
            run_packet(&w.c, v4, &p, w.now as u32, -50, 10),
            "Paket gültig bei v4={v4}"
        );
        let s = w.c.state();
        if v4 {
            // C maskt das Bit weg, Stück 1 wird angenommen.
            assert_eq!(s.msp_package, 2, "msp_package bei v4");
            assert_eq!(s.msp_offset, 5, "msp_offset bei v4");
            assert_ne!(s.msp_confirm, before.msp_confirm, "msp_confirm bei v4");
        } else {
            // Version 3 kennt das Bit nicht: 0x81 ist keine passende Stücknummer.
            assert_eq!(s.msp_package, before.msp_package, "msp_package bei v3");
            assert_eq!(s.msp_offset, before.msp_offset, "msp_offset bei v3");
            assert_eq!(s.msp_confirm, before.msp_confirm, "msp_confirm bei v3");
        }
    }
}
