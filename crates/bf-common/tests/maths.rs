// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für die Portierung von src/main/common/maths.c (T-530).

use bf_common::maths::{
    acos_approx, apply_deadband, asin_approx, atan2_approx, cos_approx, degrees_to_radians,
    fapply_deadband, scale_range, scale_rangef, sin_approx, sincosf_approx,
    smooth_step_up_transition, Stdev,
};
use bf_oracle::{Rng, Stdev as CStdev};

fn bits_eq(rust: f32, c: f32) {
    if rust.is_nan() && c.is_nan() {
        return;
    }
    assert_eq!(rust.to_bits(), c.to_bits(), "rust={rust} c={c}");
}

const PI: f32 = std::f32::consts::PI;

fn trig_edges() -> [f32; 11] {
    [
        0.0,
        -0.0,
        PI,
        -PI,
        PI / 2.0,
        -PI / 2.0,
        1e6,
        -1e6,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ]
}

fn check_trig_edge(x: f32) {
    let finite = x.is_finite();
    let r = sin_approx(x);
    let c = unsafe { bf_oracle::sin_approx(x) };
    if finite {
        bits_eq(r, c);
    }
    let r = cos_approx(x);
    let c = unsafe { bf_oracle::cos_approx(x) };
    if finite {
        bits_eq(r, c);
    }
    let (rs, rc) = sincosf_approx(x);
    let (mut cs, mut cc) = (0.0f32, 0.0f32);
    unsafe { bf_oracle::sincosf_approx(x, &mut cs, &mut cc) };
    if finite {
        bits_eq(rs, cs);
        bits_eq(rc, cc);
    }
    // NaN / ±∞: nur kein Panic (oben bereits aufgerufen).
    let _ = (r, rs, rc);
}

#[test]
fn sin_cos_sincos_edges() {
    for x in trig_edges() {
        check_trig_edge(x);
    }
}

#[test]
fn sin_cos_sincos_random() {
    let mut rng = Rng::new(5301);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        bits_eq(sin_approx(x), unsafe { bf_oracle::sin_approx(x) });
        bits_eq(cos_approx(x), unsafe { bf_oracle::cos_approx(x) });
        let (rs, rc) = sincosf_approx(x);
        let (mut cs, mut cc) = (0.0f32, 0.0f32);
        unsafe { bf_oracle::sincosf_approx(x, &mut cs, &mut cc) };
        bits_eq(rs, cs);
        bits_eq(rc, cc);
    }
}

#[test]
fn atan2_edges_and_random() {
    bits_eq(atan2_approx(0.0, 0.0), unsafe {
        bf_oracle::atan2_approx(0.0, 0.0)
    });
    for (y, x) in [
        (0.0, 0.0),
        (1.0, 0.0),
        (0.0, 1.0),
        (-1.0, 0.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (-1.0, -1.0),
        (1e6, -1e6),
        (f32::NAN, 1.0),
        (1.0, f32::NAN),
        (f32::INFINITY, 1.0),
        (1.0, f32::INFINITY),
    ] {
        let r = atan2_approx(y, x);
        let c = unsafe { bf_oracle::atan2_approx(y, x) };
        if y.is_finite() && x.is_finite() {
            bits_eq(r, c);
        } else {
            let _ = (r, c);
        }
    }
    let mut rng = Rng::new(5302);
    for _ in 0..100_000 {
        let y = rng.f32_range(-2000.0, 2000.0);
        let x = rng.f32_range(-2000.0, 2000.0);
        bits_eq(atan2_approx(y, x), unsafe { bf_oracle::atan2_approx(y, x) });
    }
}

#[test]
fn acos_asin_edges_and_random() {
    for x in [-1.0, 0.0, 1.0, -0.0, -1.5, 1.5, -2.0, 2.0, 0.5, -0.5] {
        bits_eq(acos_approx(x), unsafe { bf_oracle::acos_approx(x) });
        bits_eq(asin_approx(x), unsafe { bf_oracle::asin_approx(x) });
    }
    let _ = (acos_approx(f32::NAN), asin_approx(f32::NAN));
    let _ = (acos_approx(f32::INFINITY), asin_approx(f32::INFINITY));
    let mut rng = Rng::new(5303);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2.0, 2.0);
        bits_eq(acos_approx(x), unsafe { bf_oracle::acos_approx(x) });
        bits_eq(asin_approx(x), unsafe { bf_oracle::asin_approx(x) });
    }
}

#[test]
fn degrees_to_radians_random() {
    for d in [-180i16, 0, 180, -90, 90, i16::MIN, i16::MAX] {
        bits_eq(degrees_to_radians(d), unsafe {
            bf_oracle::degreesToRadians(d)
        });
    }
    let mut rng = Rng::new(5304);
    for _ in 0..100_000 {
        let d = rng.next_u32() as i16;
        bits_eq(degrees_to_radians(d), unsafe {
            bf_oracle::degreesToRadians(d)
        });
    }
}

#[test]
fn deadband_edges_and_random() {
    for deadband in [0i32, 1, 10, 100, -10] {
        for value in [
            -deadband - 1,
            -deadband,
            -deadband + 1,
            0,
            deadband - 1,
            deadband,
            deadband + 1,
        ] {
            assert_eq!(apply_deadband(value, deadband), unsafe {
                bf_oracle::applyDeadband(value, deadband)
            });
        }
    }
    for deadband in [0.0f32, 1.0, 10.0, 100.0, -10.0] {
        for value in [
            -deadband - 1.0,
            -deadband,
            -deadband + 1.0,
            0.0,
            deadband - 1.0,
            deadband,
            deadband + 1.0,
        ] {
            bits_eq(fapply_deadband(value, deadband), unsafe {
                bf_oracle::fapplyDeadband(value, deadband)
            });
        }
    }
    let mut rng = Rng::new(5305);
    for _ in 0..100_000 {
        let value = rng.f32_range(-2000.0, 2000.0) as i32;
        let deadband = rng.f32_range(-1000.0, 1000.0) as i32;
        assert_eq!(apply_deadband(value, deadband), unsafe {
            bf_oracle::applyDeadband(value, deadband)
        });
        let fv = rng.f32_range(-2000.0, 2000.0);
        let fd = rng.f32_range(-1000.0, 1000.0);
        bits_eq(fapply_deadband(fv, fd), unsafe {
            bf_oracle::fapplyDeadband(fv, fd)
        });
    }
}

#[test]
fn scale_range_random_and_zero_src_range() {
    let mut rng = Rng::new(5306);
    for _ in 0..100_000 {
        let x = rng.f32_range(-1000.0, 1000.0) as i32;
        let src_from = rng.f32_range(-1000.0, 1000.0) as i32;
        let src_to = rng.f32_range(-1000.0, 1000.0) as i32;
        let dest_from = rng.f32_range(-1000.0, 1000.0) as i32;
        let dest_to = rng.f32_range(-1000.0, 1000.0) as i32;
        if src_to == src_from {
            continue;
        }
        assert_eq!(
            scale_range(x, src_from, src_to, dest_from, dest_to),
            unsafe { bf_oracle::scaleRange(x, src_from, src_to, dest_from, dest_to) }
        );
    }
    // src_to == src_from: C dividiert durch 0 (SIGFPE); Rust gibt dest_from.
    for (x, src, dest_from, dest_to) in [
        (0, 5, -3, 7),
        (42, -1, 10, 20),
        (i32::MAX, i32::MIN, i32::MIN, i32::MAX),
    ] {
        assert_eq!(scale_range(x, src, src, dest_from, dest_to), dest_from);
    }
}

#[test]
fn scale_rangef_random() {
    let mut rng = Rng::new(5307);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        let src_from = rng.f32_range(-2000.0, 2000.0);
        let src_to = rng.f32_range(-2000.0, 2000.0);
        let dest_from = rng.f32_range(-2000.0, 2000.0);
        let dest_to = rng.f32_range(-2000.0, 2000.0);
        bits_eq(
            scale_rangef(x, src_from, src_to, dest_from, dest_to),
            unsafe { bf_oracle::scaleRangef(x, src_from, src_to, dest_from, dest_to) },
        );
    }
}

#[test]
fn smooth_step_random_and_width_zero() {
    let mut rng = Rng::new(5308);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        let center = rng.f32_range(-2000.0, 2000.0);
        let width = rng.f32_range(-10.0, 10.0);
        bits_eq(smooth_step_up_transition(x, center, width), unsafe {
            bf_oracle::smoothStepUpTransition(x, center, width)
        });
    }
    for x in [-1.0, 0.0, 1.0, 2.0] {
        bits_eq(smooth_step_up_transition(x, 1.0, 0.0), unsafe {
            bf_oracle::smoothStepUpTransition(x, 1.0, 0.0)
        });
    }
}

fn assert_stdev_matches(rust: &Stdev, c: &mut CStdev) {
    assert_eq!(rust.m_n, c.m_n);
    bits_eq(rust.m_oldM, c.m_oldM);
    bits_eq(rust.m_newM, c.m_newM);
    bits_eq(rust.m_oldS, c.m_oldS);
    bits_eq(rust.m_newS, c.m_newS);
    bits_eq(rust.variance(), unsafe { bf_oracle::devVariance(c) });
    bits_eq(rust.standard_deviation(), unsafe {
        bf_oracle::devStandardDeviation(c)
    });
}

#[test]
fn stdev_lengths_0_1_2() {
    for len in [0usize, 1, 2] {
        let mut rust = Stdev::default();
        let mut c = CStdev {
            m_oldM: 0.0,
            m_newM: 0.0,
            m_oldS: 0.0,
            m_newS: 0.0,
            m_n: 0,
        };
        unsafe { bf_oracle::devClear(&mut c) };
        assert_stdev_matches(&rust, &mut c);
        let mut rng = Rng::new(5310 + len as u32);
        for _ in 0..len {
            let x = rng.f32_range(-2000.0, 2000.0);
            rust.push(x);
            unsafe { bf_oracle::devPush(&mut c, x) };
            assert_stdev_matches(&rust, &mut c);
        }
    }
}

#[test]
fn stdev_length_5000() {
    let mut rust = Stdev::default();
    let mut c = CStdev {
        m_oldM: 0.0,
        m_newM: 0.0,
        m_oldS: 0.0,
        m_newS: 0.0,
        m_n: 0,
    };
    unsafe { bf_oracle::devClear(&mut c) };
    let mut rng = Rng::new(5311);
    for _ in 0..5000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        rust.push(x);
        unsafe { bf_oracle::devPush(&mut c, x) };
        assert_stdev_matches(&rust, &mut c);
    }
}
