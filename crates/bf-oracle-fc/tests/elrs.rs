// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüfstand des ExpressLRS-Empfängers: Start, Suche, Verbindung und Telemetrie im C-Original.
use bf_oracle_fc::elrs::*;

const UID: [u8; 6] = [0, 0, 11, 22, 33, 44];

fn settings() -> Settings {
    Settings {
        uid: UID,
        rate: 2,
        model: 0xFF,
        ..Default::default()
    }
}
fn crc(c: &CElrs, p: &mut [u8; 8], init: u16) {
    // SAFETY: Signatur aus rx/expresslrs_common.h.
    let v = unsafe {
        c.c.func::<extern "C" fn(*mut u8, u8, u16) -> u16>("calcCrc14")(p.as_mut_ptr(), 7, init)
    };
    p[0] |= (v >> 8 << 2) as u8;
    p[7] = v as u8;
}

#[test]
fn connects() {
    for v4 in [false, true] {
        let mut c = CElrs::new(v4, false);
        c.set_time(1_000_000);
        assert!(c.start(settings(), true));
        println!("{:?}", c.take_log());
        c.poll();
        println!("{:?}\n{:?}", c.take_log(), c.state());
        let init = c.state().crc_init as u16;
        // D500: alle 2 ms ein Paket, der Timer läuft dazwischen
        let mut t = 1_010_000u32;
        let mut sent = 0;
        for n in 0..2000u32 {
            let s = c.state();
            let nonce = if n == 0 { 7 } else { s.nonce as u8 };
            let fhss = if n == 0 { 3 } else { s.fhss_index as u8 };
            let mut p = if n % 100 == 0 {
                if v4 {
                    [2, fhss, nonce, 29, 5 << 1, UID[4], UID[5], 0]
                } else {
                    [2, fhss, nonce, 5 << 1 | 4 << 4, UID[3], UID[4], UID[5], 0]
                }
            } else {
                [0, 1, 2, 3, 4, 5, 0x40, 0]
            };
            let hop = 4;
            let mut check = init;
            if v4 {
                check ^= if p[0] == 2 { 0 } else { u16::from(nonce) };
            } else if p[0] == 0 {
                p[0] = (nonce % hop + 1) << 2;
            }
            let mut sum = p;
            crc(&c, &mut sum, check);
            if !v4 && p[0] & 3 == 0 {
                // Der Schlitz steht nur in der Prüfsumme, nicht im Paket
                let v = u16::from(sum[7]) | u16::from((sum[0] ^ p[0]) >> 2) << 8;
                let _ = v;
                let mut q = p;
                // SAFETY: wie oben
                let v = unsafe {
                    c.c.func::<extern "C" fn(*mut u8, u8, u16) -> u16>("calcCrc14")(
                        q.as_mut_ptr(),
                        7,
                        check,
                    )
                };
                p = [(v >> 8 << 2) as u8, 1, 2, 3, 4, 5, 0x40, v as u8];
            } else {
                p = sum;
            }
            c.set_time(t);
            assert!(c.packet(&p, t, -60, 20), "Version 4 {v4}, Paket {n}");
            if c.telemetry_due() {
                c.set_frame(&[0xC8, 4, 0, 1, 2, 3]);
                c.telemetry();
                sent += 1;
            }
            c.set_time(t + 300);
            c.timer();
            c.hop_due();
            c.poll();
            c.set_time(t + 1300);
            c.timer();
            c.poll();
            t += 2000;
        }
        let s = c.state();
        println!("{s:?}\n{:?}", c.channels());
        assert_eq!(s.connection, 0, "verbunden");
        assert_eq!(s.timer_state, 2, "eingerastet");
        assert!(sent > 100);
        assert_eq!(c.take_log().mode, None);
    }
}

#[test]
fn chip_chain() {
    let mut c = CElrs::new(false, true);
    c.set_time(1_000_000);
    c.set_pin(BUSY, false);
    assert!(c.start(settings(), true));
    c.poll();
    assert_eq!(c.chip().mode, 0x82);
    c.take_log();
    c.chip().receive(&[0; 8], 16, 2, [100, 20]);
    assert!(c.edge(DIO));
    let mut steps = 0;
    while c.transferring() {
        c.transfer_done();
        steps += 1;
    }
    let log = c.take_log();
    println!("{:?}", log.events);
    assert_eq!(steps, 6);
    assert_eq!(log.events.last(), Some(&Event::Listen));
}
