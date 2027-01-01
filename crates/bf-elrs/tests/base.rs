// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs_common.c

use bf_elrs::base::{BINDING_RATE, RATES};
use bf_elrs::{base, Crc, Hopper, Quality, Version};
use bf_oracle::Rng;
use bf_oracle_fc::elrs::{CElrs, Settings};

fn start(v4: bool) -> CElrs {
    let c = CElrs::new(v4, false);
    c.set_time(1_000_000);
    let settings = Settings {
        uid: [0, 0, 1, 2, 3, 4],
        rate: 3,
        model: 0xFF,
        ..Default::default()
    };
    assert!(c.start(settings, false));
    c
}

fn version(v4: bool) -> Version {
    if v4 {
        Version::V4
    } else {
        Version::V3
    }
}

#[test]
fn hopper_matches_c() {
    for v4 in [false, true] {
        let c = start(v4);
        let v = version(v4);
        // SAFETY: Signaturen aus rx/expresslrs_common.h.
        let gen = unsafe { c.c.func::<extern "C" fn(u32, u8)>("fhssGenSequence") };
        let init = unsafe { c.c.func::<extern "C" fn(i32) -> u32>("fhssGetInitialFreq") };
        let next = unsafe { c.c.func::<extern "C" fn(i32) -> u32>("fhssGetNextFreq") };
        let set = unsafe { c.c.func::<extern "C" fn(u8)>("fhssSetCurrIndex") };
        let mut rng = Rng::new(0x1234_5678);
        for _ in 0..1000 {
            let seed = rng.next_u32();
            let mut rust = Hopper::EMPTY;
            rust.generate(v, seed);
            gen(seed, 0);
            let c_seq: [u8; 240] = c.c.read("fhssSequence");
            assert_eq!(rust.sequence, c_seq);
            assert_eq!(Hopper::initial(v), init(0));
            rust.set(0);
            set(0);
            for _ in 0..500 {
                assert_eq!(rust.next(), next(0));
            }
            for value in 0..=255u8 {
                rust.set(value);
                set(value);
                assert_eq!(rust.next(), next(0));
            }
        }
    }
}

#[test]
fn crc_matches_c() {
    for v4 in [false, true] {
        let c = start(v4);
        let rust = Crc::new();
        let mut rng = Rng::new(7);
        for _ in 0..10000 {
            let mut paket = [0u8; 8];
            rng.bytes(&mut paket);
            let init = rng.next_u32() as u16;
            assert_eq!(rust.sum(&paket[..7], init), c.crc(&paket, init));
        }
    }
}

#[test]
fn quality_matches_c() {
    for v4 in [false, true] {
        let c = start(v4);
        // SAFETY: Signaturen aus rx/expresslrs_common.c.
        let inc = unsafe { c.c.func::<extern "C" fn()>("lqIncrease") };
        let period = unsafe { c.c.func::<extern "C" fn()>("lqNewPeriod") };
        let reset = unsafe { c.c.func::<extern "C" fn()>("lqReset") };
        reset();
        let mut rust = Quality::EMPTY;
        rust.reset();
        let mut rng = Rng::new(99);
        for _ in 0..100000 {
            let step = rng.next_u32() % 100;
            if step < 3 {
                reset();
                rust.reset();
            } else if step.is_multiple_of(2) {
                inc();
                rust.increase();
            } else {
                period();
                rust.new_period();
            }
            let words: [u32; 6] = c.c.read("expresslrs_common.c:lq");
            assert_eq!(rust.array, [words[0], words[1], words[2], words[3]]);
            assert_eq!(rust.value, (words[4] & 0xFF) as u8);
            assert_eq!(rust.index, ((words[4] >> 8) & 0xFF) as u8);
            assert_eq!(rust.mask, words[5]);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AirC {
    index: u8,
    radio_type: u8,
    enum_rate: u8,
    v4_rate: u8,
    bw: u8,
    sf: u8,
    cr: u8,
    interval: u32,
    tlm_interval: u8,
    hop: u8,
    preamble: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PerfC {
    index: i8,
    enum_rate: u8,
    sensitivity: i16,
    toa: u16,
    disconnect: u16,
    lock: u16,
    sync_disc: u16,
    sync_conn: u16,
}

#[test]
fn rates_match_c() {
    assert_eq!(RATES.len(), 6);
    assert_eq!(BINDING_RATE, 5);
    for v4 in [false, true] {
        let c = start(v4);
        let air: [[AirC; 6]; 1] = c.c.read("airRateConfig");
        let perf: [[PerfC; 6]; 1] = c.c.read("rfPerfConfig");
        let toa = [389u16, 389, 1665, 3300, 5871, 10798];
        let tlm = [2u8, 2, 2, 3, 4, 5];
        let sync_disc = [0u16, 0, 3, 6, 10, 0];
        for (i, rate) in RATES.iter().enumerate() {
            let a = air[0][i];
            assert_eq!(a.index, i as u8);
            assert_eq!(a.radio_type, if rate.modulation.flrc { 2 } else { 1 });
            assert_eq!(a.enum_rate, rate.v3);
            assert_eq!(a.v4_rate, rate.v4);
            assert_eq!(a.bw, rate.modulation.bw);
            assert_eq!(a.sf, rate.modulation.sf);
            assert_eq!(a.cr, rate.modulation.cr);
            assert_eq!(a.interval, rate.interval as u32);
            assert_eq!(a.tlm_interval, tlm[i]);
            assert_eq!(a.hop, rate.hop);
            assert_eq!(a.preamble, rate.preamble);
            let p = perf[0][i];
            assert_eq!(p.index, i as i8);
            assert_eq!(p.enum_rate, rate.v3);
            assert_eq!(p.sensitivity, rate.sensitivity);
            assert_eq!(p.toa, toa[i]);
            assert_eq!(p.disconnect, rate.disconnect_ms);
            assert_eq!(p.lock, rate.lock_ms);
            assert_eq!(p.sync_disc, sync_disc[i]);
            assert_eq!(p.sync_conn, 5000);
        }
    }
}

#[test]
fn helpers_match_c() {
    for v4 in [false, true] {
        let c = start(v4);
        let v = version(v4);
        // SAFETY: Signaturen aus rx/expresslrs_common.h.
        let tlm = unsafe { c.c.func::<extern "C" fn(u8) -> u8>("tlmRatioEnumToValue") };
        for ratio in 0..=9u8 {
            assert_eq!(base::telemetry_denominator(ratio), tlm(ratio));
        }
        let power = unsafe { c.c.func::<extern "C" fn(u8) -> u16>("txPowerIndexToValue") };
        for i in 0..=255u8 {
            assert_eq!(base::tx_power_mw(i), power(i));
        }
        let uid_fn = unsafe { c.c.func::<extern "C" fn(*const u8) -> u32>("elrsUidToSeed") };
        let mut rng = Rng::new(42);
        for _ in 0..1000 {
            let mut uid = [0u8; 6];
            rng.bytes(&mut uid);
            assert_eq!(base::seed(&uid, v), uid_fn(uid.as_ptr()));
        }
        let s1 = unsafe { c.c.func::<extern "C" fn(u16) -> u16>("convertSwitch1b") };
        for value in 0..=u16::MAX {
            assert_eq!(base::switch_1b(value), s1(value));
        }
        let s3 = unsafe { c.c.func::<extern "C" fn(u16) -> u16>("convertSwitch3b") };
        for value in 0..=u16::MAX {
            assert_eq!(base::switch_3b(value), s3(value));
        }
        let sn = unsafe {
            c.c.func::<extern "C" fn(u16, u16) -> u16>("convertSwitchNb")
        };
        for max in [15u16, 63, 127] {
            for value in 0..=255u16 {
                assert_eq!(base::switch_nb(value, max), sn(value, max));
            }
        }
        let wide = unsafe {
            c.c.func::<extern "C" fn(u8) -> u8>("hybridWideNonceToSwitchIndex")
        };
        for nonce in 0..=255u8 {
            assert_eq!(base::wide_switch(nonce), wide(nonce));
        }
        let rate = unsafe {
            c.c.func::<extern "C" fn(u8, u8) -> u8>("airRateIndexToIndex24")
        };
        for current in [0u8, 2, 3, 5, 9] {
            for value in 0..=255u8 {
                assert_eq!(
                    base::rate_from_sync(v, value, current),
                    rate(value, current)
                );
            }
        }
    }
}
