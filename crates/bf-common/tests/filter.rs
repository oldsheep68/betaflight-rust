// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/filter.c

use bf_common::filter::{
    filter_get_notch_q, null_filter_apply, pt1_filter_gain, pt1_filter_gain_from_delay,
    pt2_filter_gain, pt2_filter_gain_from_delay, pt3_filter_gain, pt3_filter_gain_from_delay,
    LaggedMovingAverage, MeanAccumulator, PhaseComp, Pt1Filter, Pt2Filter, Pt3Filter, RpmNotch,
    SimpleLowpass, SlewFilter, SvfLowpass, SvfNotch,
};

#[test]
fn null_filter_apply_matches_c() {
    let mut rng = bf_oracle::Rng::new(1);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        // SAFETY: `nullFilterApply` ignoriert den Filter-Zeiger (UNUSED),
        // ein NULL-Zeiger ist daher zulässig.
        let c = unsafe { bf_oracle::nullFilterApply(std::ptr::null_mut(), x) };
        assert_eq!(null_filter_apply(x).to_bits(), c.to_bits());
    }
}

#[test]
fn pt1_gain_matches_c() {
    let mut rng = bf_oracle::Rng::new(2);
    for _ in 0..100_000 {
        let f_cut = rng.f32_range(0.0, 500.0);
        let dt = rng.f32_range(0.001, 0.01);
        assert_eq!(
            pt1_filter_gain(f_cut, dt).to_bits(),
            unsafe { bf_oracle::pt1FilterGain(f_cut, dt) }.to_bits()
        );
        let delay = rng.f32_range(-1.0, 10.0);
        assert_eq!(
            pt1_filter_gain_from_delay(delay, dt).to_bits(),
            unsafe { bf_oracle::pt1FilterGainFromDelay(delay, dt) }.to_bits()
        );
    }
}

#[test]
fn pt2_pt3_gain_matches_c() {
    let mut rng = bf_oracle::Rng::new(3);
    for _ in 0..100_000 {
        let f_cut = rng.f32_range(0.0, 500.0);
        let dt = rng.f32_range(0.001, 0.01);
        assert_eq!(
            pt2_filter_gain(f_cut, dt).to_bits(),
            unsafe { bf_oracle::pt2FilterGain(f_cut, dt) }.to_bits()
        );
        let delay = rng.f32_range(-1.0, 10.0);
        assert_eq!(
            pt2_filter_gain_from_delay(delay, dt).to_bits(),
            unsafe { bf_oracle::pt2FilterGainFromDelay(delay, dt) }.to_bits()
        );
        assert_eq!(
            pt3_filter_gain(f_cut, dt).to_bits(),
            unsafe { bf_oracle::pt3FilterGain(f_cut, dt) }.to_bits()
        );
        let delay = rng.f32_range(-1.0, 10.0);
        assert_eq!(
            pt3_filter_gain_from_delay(delay, dt).to_bits(),
            unsafe { bf_oracle::pt3FilterGainFromDelay(delay, dt) }.to_bits()
        );
    }
}

#[test]
fn notch_q_matches_c() {
    let mut rng = bf_oracle::Rng::new(4);
    for _ in 0..100_000 {
        let center = rng.f32_range(10.0, 1000.0);
        let cutoff = rng.f32_range(1.0, center * 0.9);
        assert_eq!(
            filter_get_notch_q(center, cutoff).to_bits(),
            unsafe { bf_oracle::filterGetNotchQ(center, cutoff) }.to_bits()
        );
    }
}

#[test]
fn pt1_apply_matches_c() {
    let mut rust = Pt1Filter::new(0.37);
    let mut c = bf_oracle::Pt1Filter { state: 0.0, k: 0.0 };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::pt1FilterInit(&mut c, 0.37) };
    let mut rng = bf_oracle::Rng::new(1);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        let r = rust.apply(input);
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        let got = unsafe { bf_oracle::pt1FilterApply(&mut c, input) };
        assert_eq!(r.to_bits(), got.to_bits());
        assert_eq!(rust.state.to_bits(), c.state.to_bits());
    }
    // set_k / UpdateCutoff mitten im Lauf
    rust.set_k(0.11);
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::pt1FilterUpdateCutoff(&mut c, 0.11) };
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::pt1FilterApply(&mut c, input) }.to_bits()
        );
    }
}

#[test]
fn pt2_apply_matches_c() {
    let mut rust = Pt2Filter::new(0.37);
    let mut c = bf_oracle::Pt2Filter {
        state: 0.0,
        state1: 0.0,
        k: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::pt2FilterInit(&mut c, 0.37) };
    let mut rng = bf_oracle::Rng::new(5);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::pt2FilterApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.state.to_bits(), c.state.to_bits());
        assert_eq!(rust.state1.to_bits(), c.state1.to_bits());
    }
}

#[test]
fn pt3_apply_matches_c() {
    let mut rust = Pt3Filter::new(0.37);
    let mut c = bf_oracle::Pt3Filter {
        state: 0.0,
        state1: 0.0,
        state2: 0.0,
        k: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::pt3FilterInit(&mut c, 0.37) };
    let mut rng = bf_oracle::Rng::new(6);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::pt3FilterApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.state.to_bits(), c.state.to_bits());
        assert_eq!(rust.state1.to_bits(), c.state1.to_bits());
        assert_eq!(rust.state2.to_bits(), c.state2.to_bits());
    }
}

#[test]
fn svf_lowpass_apply_matches_c() {
    let (freq, dt) = (150.0, 0.001);
    let mut rust = SvfLowpass::new(freq, dt);
    let mut c = bf_oracle::SvfLowpassFilter {
        f: 0.0,
        a1: 0.0,
        a2: 0.0,
        ic1: 0.0,
        ic2: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::svfLowpassFilterInit(&mut c, freq, dt) };
    // Koeffizienten aus sin/cos-Näherung: hier bitgleich zum C.
    assert_eq!(rust.f.to_bits(), c.f.to_bits());
    assert_eq!(rust.a1.to_bits(), c.a1.to_bits());
    assert_eq!(rust.a2.to_bits(), c.a2.to_bits());
    assert_eq!(rust.ic1.to_bits(), c.ic1.to_bits());
    assert_eq!(rust.ic2.to_bits(), c.ic2.to_bits());
    // Für bitgleiche Apply-Prüfung Koeffizienten aus C übernehmen.
    rust.f = c.f;
    rust.a1 = c.a1;
    rust.a2 = c.a2;
    let mut rng = bf_oracle::Rng::new(7);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::svfLowpassFilterApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.ic1.to_bits(), c.ic1.to_bits());
        assert_eq!(rust.ic2.to_bits(), c.ic2.to_bits());
    }
}

#[test]
fn svf_notch_apply_matches_c() {
    let (freq, dt, q) = (200.0, 0.001, 5.0);
    let mut rust = SvfNotch::new(freq, dt, q);
    let mut c = bf_oracle::SvfNotchFilter {
        a1: 0.0,
        a2q: 0.0,
        fq: 0.0,
        ic1q: 0.0,
        ic2: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::svfNotchInit(&mut c, freq, dt, q) };
    assert_eq!(rust.a1.to_bits(), c.a1.to_bits());
    assert_eq!(rust.a2q.to_bits(), c.a2q.to_bits());
    assert_eq!(rust.fq.to_bits(), c.fq.to_bits());
    assert_eq!(rust.ic1q.to_bits(), c.ic1q.to_bits());
    assert_eq!(rust.ic2.to_bits(), c.ic2.to_bits());
    // Für bitgleiche Apply-Prüfung Koeffizienten aus C übernehmen.
    rust.a1 = c.a1;
    rust.a2q = c.a2q;
    rust.fq = c.fq;
    let mut rng = bf_oracle::Rng::new(8);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::svfNotchApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.ic1q.to_bits(), c.ic1q.to_bits());
        assert_eq!(rust.ic2.to_bits(), c.ic2.to_bits());
    }
}

#[test]
fn rpm_notch_apply_matches_c() {
    let (freq, dt, q, weight) = (250.0, 0.001, 4.0, 0.7);
    let mut rust = RpmNotch::new(freq, dt, q, weight);
    let mut c = bf_oracle::RpmNotch {
        f: 0.0,
        a1: 0.0,
        a2: 0.0,
        wq: 0.0,
        ic1: [0.0; 3],
        ic2: [0.0; 3],
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::rpmNotchInit(&mut c, freq, dt, q, weight) };
    assert_eq!(rust.f.to_bits(), c.f.to_bits());
    assert_eq!(rust.a1.to_bits(), c.a1.to_bits());
    assert_eq!(rust.a2.to_bits(), c.a2.to_bits());
    assert_eq!(rust.wq.to_bits(), c.wq.to_bits());
    // Für bitgleiche Apply-Prüfung Koeffizienten aus C übernehmen.
    rust.f = c.f;
    rust.a1 = c.a1;
    rust.a2 = c.a2;
    rust.wq = c.wq;
    let mut rng = bf_oracle::Rng::new(9);
    for _ in 0..100_000 {
        let mut r_in = [0.0; 3];
        let mut c_in = [0.0; 3];
        for i in 0..3 {
            let v = rng.f32_range(-2000.0, 2000.0);
            r_in[i] = v;
            c_in[i] = v;
        }
        rust.apply(&mut r_in);
        // SAFETY: `c_in` ist ein gültiges Array mit 3 Elementen.
        unsafe { bf_oracle::rpmNotchApply(&mut c, c_in.as_mut_ptr()) };
        assert_eq!(r_in, c_in);
        assert_eq!(rust.ic1, c.ic1);
        assert_eq!(rust.ic2, c.ic2);
    }
}

#[test]
fn phase_comp_apply_matches_c() {
    let (freq, phase, looptime) = (100.0, 20.0, 1000u32);
    let mut rust = PhaseComp::new(freq, phase, looptime);
    let mut c = bf_oracle::PhaseComp {
        b0: 0.0,
        b1: 0.0,
        a1: 0.0,
        x1: 0.0,
        y1: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::phaseCompInit(&mut c, freq, phase, looptime) };
    assert_eq!(rust.b0.to_bits(), c.b0.to_bits());
    assert_eq!(rust.b1.to_bits(), c.b1.to_bits());
    assert_eq!(rust.a1.to_bits(), c.a1.to_bits());
    // Für bitgleiche Apply-Prüfung Koeffizienten aus C übernehmen.
    rust.b0 = c.b0;
    rust.b1 = c.b1;
    rust.a1 = c.a1;
    let mut rng = bf_oracle::Rng::new(10);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::phaseCompApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.x1.to_bits(), c.x1.to_bits());
        assert_eq!(rust.y1.to_bits(), c.y1.to_bits());
    }
    // reset, dann weiter bitgleich
    rust.reset();
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::phaseCompReset(&mut c) };
    assert_eq!(rust.x1.to_bits(), c.x1.to_bits());
    assert_eq!(rust.y1.to_bits(), c.y1.to_bits());
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::phaseCompApply(&mut c, input) }.to_bits()
        );
    }
}

#[test]
fn slew_filter_apply_matches_c() {
    let mut rust = SlewFilter::new(10.0, 5.0);
    let mut c = bf_oracle::SlewFilter {
        state: 0.0,
        slewLimit: 0.0,
        threshold: 0.0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::slewFilterInit(&mut c, 10.0, 5.0) };
    let mut rng = bf_oracle::Rng::new(11);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.apply(input).to_bits(),
            unsafe { bf_oracle::slewFilterApply(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.state.to_bits(), c.state.to_bits());
    }
}

#[test]
fn lagged_moving_average_matches_c() {
    let mut c_buf = [0.0f32; 8];
    let mut c = bf_oracle::LaggedMovingAverage {
        movingWindowIndex: 0,
        windowSize: 0,
        movingSum: 0.0,
        buf: core::ptr::null_mut(),
        primed: false,
    };
    // SAFETY: `c` und `c_buf` sind gültige, veränderbare Objekte.
    unsafe { bf_oracle::laggedMovingAverageInit(&mut c, 8, c_buf.as_mut_ptr()) };
    let mut r_buf = [0.0f32; 8];
    let mut rust = LaggedMovingAverage::new(8, &mut r_buf);
    let mut rng = bf_oracle::Rng::new(12);
    for _ in 0..100_000 {
        let input = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(
            rust.update(input).to_bits(),
            unsafe { bf_oracle::laggedMovingAverageUpdate(&mut c, input) }.to_bits()
        );
        assert_eq!(rust.movingWindowIndex, c.movingWindowIndex);
        assert_eq!(rust.windowSize, c.windowSize);
        assert_eq!(rust.movingSum.to_bits(), c.movingSum.to_bits());
        assert_eq!(rust.primed, c.primed);
        assert_eq!(*rust.buf, c_buf);
    }
}

#[test]
fn simple_lowpass_matches_c() {
    let mut rust = SimpleLowpass::new(3, 4);
    let mut c = bf_oracle::SimpleLowpassFilter {
        fp: 0,
        beta: 0,
        fpShift: 0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::simpleLPFilterInit(&mut c, 3, 4) };
    let mut rng = bf_oracle::Rng::new(13);
    for _ in 0..100_000 {
        let v = rng.f32_range(-2000.0, 2000.0) as i32;
        assert_eq!(rust.update(v), unsafe {
            bf_oracle::simpleLPFilterUpdate(&mut c, v)
        });
        assert_eq!(rust.fp, c.fp);
        assert_eq!(rust.beta, c.beta);
        assert_eq!(rust.fpShift, c.fpShift);
    }
}

#[test]
fn mean_accumulator_matches_c() {
    let mut rust = MeanAccumulator::new();
    let mut c = bf_oracle::MeanAccumulator {
        accumulator: 0,
        count: 0,
    };
    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
    unsafe { bf_oracle::meanAccumulatorInit(&mut c) };
    let mut rng = bf_oracle::Rng::new(14);
    // leer: default
    assert_eq!(rust.calc(42), unsafe {
        bf_oracle::meanAccumulatorCalc(&mut c, 42)
    });
    for _ in 0..100 {
        let v = rng.f32_range(-100.0, 100.0) as i8;
        rust.add(v);
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::meanAccumulatorAdd(&mut c, v) };
        assert_eq!(rust.accumulator, c.accumulator);
        assert_eq!(rust.count, c.count);
    }
    assert_eq!(rust.calc(-1), unsafe {
        bf_oracle::meanAccumulatorCalc(&mut c, -1)
    });
    assert_eq!(rust.accumulator, c.accumulator);
    assert_eq!(rust.count, c.count);
}

/// Koeffizienten über den ganzen Frequenzbereich, nicht nur für einen Wert.
#[test]
fn coefficients_match_c_over_range() {
    let mut rng = bf_oracle::Rng::new(3);
    for i in 0..100_000 {
        let dt = [0.000125f32, 0.00025, 0.0005, 0.001][i % 4];
        let freq = rng.f32_range(1.0, 0.45 / dt);
        let q = rng.f32_range(0.3, 12.0);
        let weight = rng.f32_range(0.0, 1.0);
        let phase = rng.f32_range(-89.0, 89.0);
        let us = (dt * 1e6) as u32;

        let r = SvfLowpass::new(freq, dt);
        let mut c = bf_oracle::SvfLowpassFilter {
            f: 0.0,
            a1: 0.0,
            a2: 0.0,
            ic1: 0.0,
            ic2: 0.0,
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::svfLowpassFilterInit(&mut c, freq, dt) };
        assert_eq!(
            [r.f, r.a1, r.a2].map(f32::to_bits),
            [c.f, c.a1, c.a2].map(f32::to_bits)
        );

        let r = SvfNotch::new(freq, dt, q);
        let mut c = bf_oracle::SvfNotchFilter {
            a1: 0.0,
            a2q: 0.0,
            fq: 0.0,
            ic1q: 0.0,
            ic2: 0.0,
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::svfNotchInit(&mut c, freq, dt, q) };
        assert_eq!(
            [r.a1, r.a2q, r.fq].map(f32::to_bits),
            [c.a1, c.a2q, c.fq].map(f32::to_bits)
        );

        let r = RpmNotch::new(freq, dt, q, weight);
        let mut c = bf_oracle::RpmNotch {
            f: 0.0,
            a1: 0.0,
            a2: 0.0,
            wq: 0.0,
            ic1: [0.0; 3],
            ic2: [0.0; 3],
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::rpmNotchInit(&mut c, freq, dt, q, weight) };
        assert_eq!(
            [r.f, r.a1, r.a2, r.wq].map(f32::to_bits),
            [c.f, c.a1, c.a2, c.wq].map(f32::to_bits)
        );

        let r = PhaseComp::new(freq, phase, us);
        let mut c = bf_oracle::PhaseComp {
            b0: 0.0,
            b1: 0.0,
            a1: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::phaseCompInit(&mut c, freq, phase, us) };
        assert_eq!(
            [r.b0, r.b1, r.a1].map(f32::to_bits),
            [c.b0, c.b1, c.a1].map(f32::to_bits)
        );
    }
}
