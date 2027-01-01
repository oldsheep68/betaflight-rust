// SPDX-License-Identifier: GPL-3.0-or-later

use bf_elrs::{Receiver, Sender, SenderState, Version, MSP};
use bf_oracle::Rng;
use bf_oracle_fc::elrs::{CElrs, Settings};

fn start(v4: bool) -> CElrs {
    let c = CElrs::new(v4, false);
    let settings = Settings {
        uid: [0, 0, 1, 2, 3, 4],
        ..Default::default()
    };
    assert!(c.start(settings, true));
    c
}

fn version(v4: bool) -> Version {
    if v4 {
        Version::V4
    } else {
        Version::V3
    }
}

fn check_sender(rust: &Sender, c: &CElrs) {
    let s = c.state();
    assert_eq!(rust.state as i32, s.sender);
    assert_eq!(rust.offset as i32, s.sender_offset);
    assert_eq!(rust.package as i32, s.sender_package);
    assert_eq!(rust.confirm as i32, s.sender_confirm);
    assert_eq!(rust.waits as i32, s.sender_waits);
    assert_eq!(rust.max_waits as i32, s.sender_max_waits);
    assert_eq!(rust.last, c.c.read::<u8>("bytesLastPayload"));
    let (data, len) = c.sender_data();
    assert_eq!(rust.len, len);
    assert_eq!(&rust.data[..len as usize], &data[..len as usize]);
}

fn check_receiver(rust: &Receiver, c: &CElrs) {
    let s = c.state();
    assert_eq!(rust.offset as i32, s.msp_offset);
    assert_eq!(rust.package as i32, s.msp_package);
    assert_eq!(rust.confirm as i32, s.msp_confirm);
    assert_eq!(rust.finished as i32, s.msp_finished);
    assert_eq!(rust.data, c.c.read::<[u8; MSP]>("mspBuffer"));
}

#[test]
fn sender_matches_c() {
    for v4 in [false, true] {
        let c = start(v4);
        let v = version(v4);
        // SAFETY: Signaturen aus rx/expresslrs_telemetry.h.
        let set = unsafe {
            c.c.func::<extern "C" fn(u8, *const u8)>("setTelemetryDataToTransmit")
        };
        let next = unsafe {
            c.c.func::<extern "C" fn(*mut u8, u8) -> u8>("getCurrentTelemetryPayload")
        };
        let confirm = unsafe {
            c.c.func::<extern "C" fn(bool)>("confirmCurrentTelemetryPayload")
        };
        let rate = unsafe {
            c.c.func::<extern "C" fn(u16, u8, u8)>("updateTelemetryRate")
        };
        let mut rust = Sender::EMPTY;
        let mut rng = Rng::new(if v4 { 0x2222 } else { 0x1111 });
        // Der Puffer bleibt für die ganze Schleife bestehen, C zeigt darauf.
        let mut buf = [0u8; 64];
        for _ in 0..100_000 {
            match rng.next_u32() % 100 {
                0..=1 => {
                    let len = 1 + (rng.next_u32() % 64) as usize;
                    rng.bytes(&mut buf);
                    set(len as u8, buf.as_ptr());
                    rust.set(&buf[..len]);
                }
                2..=49 => {
                    let max = if rng.next_u32().is_multiple_of(2) {
                        5
                    } else {
                        1
                    };
                    let mut out_c = [0xEEu8; 5];
                    let mut out_r = [0xEEu8; 5];
                    let pc = next(out_c.as_mut_ptr(), max as u8);
                    let pr = rust.next(v, &mut out_r[..max]);
                    assert_eq!(pr, pc);
                    assert_eq!(out_r, out_c);
                }
                50..=89 => {
                    let expected = rust.confirm;
                    let value = if rng.next_u32() % 100 < 80 {
                        expected
                    } else {
                        !expected
                    };
                    confirm(value);
                    rust.confirm(value);
                }
                _ => {
                    let denominator = rng.next_u32() as u8;
                    let burst = rng.next_u32() as u8;
                    // C teilt durch tlmBurst; bei 0 bricht es ab (SIGFPE).
                    // Rust lässt bei 0 alles unverändert.
                    if burst != 0 {
                        rate(1000, denominator, burst);
                    }
                    rust.set_rate(denominator, burst);
                }
            }
            check_sender(&rust, &c);
        }
    }
}

#[test]
fn receiver_matches_c() {
    for v4 in [false, true] {
        let c = start(v4);
        // SAFETY: Signaturen aus rx/expresslrs_telemetry.h.
        let receive = unsafe { c.c.func::<extern "C" fn(u8, *const u8)>("receiveMspData") };
        let unlock = unsafe { c.c.func::<extern "C" fn()>("mspReceiverUnlock") };
        let mut rust = Receiver::EMPTY;
        let mut rng = Rng::new(if v4 { 0x4444 } else { 0x3333 });
        for _ in 0..100_000 {
            let mut data = [0u8; 5];
            rng.bytes(&mut data);
            let package = match rng.next_u32() % 100 {
                0..=59 => rust.package,
                60..=69 => 0,
                70..=79 => 1,
                80..=89 => 14,
                _ => rng.next_u32() as u8,
            };
            receive(package, data.as_ptr());
            rust.receive(package, &data);
            if rust.finished && rng.next_u32() % 100 < 80 {
                unlock();
                rust.unlock();
            }
            check_receiver(&rust, &c);
        }
    }
}

fn deliver(v4: bool, drop: bool) {
    let c = start(v4);
    let v = version(v4);
    // SAFETY: Signaturen aus rx/expresslrs_telemetry.h.
    let set = unsafe {
        c.c.func::<extern "C" fn(u8, *const u8)>("setTelemetryDataToTransmit")
    };
    let next = unsafe {
        c.c.func::<extern "C" fn(*mut u8, u8) -> u8>("getCurrentTelemetryPayload")
    };
    let confirm = unsafe {
        c.c.func::<extern "C" fn(bool)>("confirmCurrentTelemetryPayload")
    };
    let frame: [u8; 23] = std::array::from_fn(|i| i as u8 * 7 + 1);
    let mut buf = [0u8; 64];
    buf[..23].copy_from_slice(&frame);
    let mut rust = Sender::EMPTY;
    set(23, buf.as_ptr());
    rust.set(&frame);
    let mut got: Vec<u8> = Vec::new();
    for (chunks, _) in (0..1000).enumerate() {
        if !rust.active() {
            break;
        }
        let mut out_c = [0u8; 5];
        let mut out_r = [0u8; 5];
        let pc = next(out_c.as_mut_ptr(), 5);
        let pr = rust.next(v, &mut out_r);
        assert_eq!(pr, pc);
        assert_eq!(out_r, out_c);
        let last = rust.last;
        let expected = rust.confirm;
        let lost = drop && chunks.is_multiple_of(3) && chunks != 0;
        if !lost {
            got.extend_from_slice(&out_r[..last as usize]);
        }
        let value = if lost { !expected } else { expected };
        confirm(value);
        rust.confirm(value);
        check_sender(&rust, &c);
    }
    assert!(!rust.active());
    assert_eq!(got.as_slice(), &frame);
}

#[test]
fn frame_arrives() {
    for v4 in [false, true] {
        for drop in [false, true] {
            deliver(v4, drop);
        }
    }
}

#[test]
fn resync_after_81_wrong_confirms() {
    for v4 in [false, true] {
        let c = start(v4);
        // SAFETY: Signaturen aus rx/expresslrs_telemetry.h.
        let set = unsafe {
            c.c.func::<extern "C" fn(u8, *const u8)>("setTelemetryDataToTransmit")
        };
        let next = unsafe {
            c.c.func::<extern "C" fn(*mut u8, u8) -> u8>("getCurrentTelemetryPayload")
        };
        let confirm = unsafe {
            c.c.func::<extern "C" fn(bool)>("confirmCurrentTelemetryPayload")
        };
        let frame: [u8; 23] = std::array::from_fn(|i| i as u8 * 7 + 1);
        let mut buf = [0u8; 64];
        buf[..23].copy_from_slice(&frame);
        let mut rust = Sender::EMPTY;
        set(23, buf.as_ptr());
        rust.set(&frame);
        let mut out_c = [0u8; 5];
        let mut out_r = [0u8; 5];
        assert_eq!(
            next(out_c.as_mut_ptr(), 5),
            rust.next(version(v4), &mut out_r)
        );
        assert_eq!(out_c, out_r);
        assert_eq!(rust.state, SenderState::Sending);
        for _ in 0..81 {
            let wrong = !rust.confirm;
            confirm(wrong);
            rust.confirm(wrong);
            check_sender(&rust, &c);
        }
        assert_eq!(rust.state, SenderState::Resync);
        let pc = next(out_c.as_mut_ptr(), 5);
        let pr = rust.next(version(v4), &mut out_r);
        assert_eq!(pr, pc);
        assert_eq!(pr, if v4 { 127 } else { 63 });
        check_sender(&rust, &c);
        let expected = rust.confirm;
        confirm(expected);
        rust.confirm(expected);
        assert_eq!(rust.state, SenderState::Idle);
        check_sender(&rust, &c);
        // Weiterbetrieb: neuer Rahmen wird wieder gesendet.
        let frame2: [u8; 23] = std::array::from_fn(|i| i as u8 * 3 + 2);
        buf[..23].copy_from_slice(&frame2);
        set(23, buf.as_ptr());
        rust.set(&frame2);
        assert_eq!(rust.state, SenderState::Pending);
        check_sender(&rust, &c);
        assert_eq!(
            next(out_c.as_mut_ptr(), 5),
            rust.next(version(v4), &mut out_r)
        );
        assert_eq!(out_c, out_r);
        assert_eq!(rust.state, SenderState::Sending);
        let expected = rust.confirm;
        confirm(expected);
        rust.confirm(expected);
        check_sender(&rust, &c);
    }
}
