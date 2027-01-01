// SPDX-License-Identifier: GPL-3.0-or-later

use bf_flight::dyn_notch::{update_rate_supported, DynNotch, DynNotchConfig};
use bf_oracle::gyro::{
    bf_throttle_set, dynNotchFilter, dynNotchInit, dynNotchPush, dynNotchUpdate, getMaxFFT,
    isDynNotchActive, DynNotchConfig as CDynNotchConfig, Lock,
};
use bf_oracle::Rng;

const STEPS: usize = 40_000;
const THROTTLES: [u8; 4] = [0, 19, 20, 60];
const TOLERANCE: f32 = 0.01;

fn make_samples(step: usize, looptime_us: u32, rng: &mut Rng, phases: &mut [f32; 6]) -> [f32; 3] {
    let dt = looptime_us as f32 * 1e-6;
    let mut samples = [0.0f32; 3];
    for axis in 0..3 {
        // Langsam wandernde Frequenzen zwischen 80 und 500 Hz.
        let freq1 = 290.0 + 210.0 * libm::sinf(step as f32 * 0.001 + axis as f32 * 2.1);
        let freq2 = 290.0 + 210.0 * libm::sinf(step as f32 * 0.0007 + axis as f32 * 3.7 + 1.7);
        phases[axis * 2] += 2.0 * std::f32::consts::PI * freq1 * dt;
        phases[axis * 2 + 1] += 2.0 * std::f32::consts::PI * freq2 * dt;
        let noise = rng.f32_range(-5.0, 5.0);
        samples[axis] =
            50.0 * libm::sinf(phases[axis * 2]) + 50.0 * libm::sinf(phases[axis * 2 + 1]) + noise;
    }
    samples
}

fn tone_with_noise_samples(
    steps: usize,
    looptime_us: u32,
    freq_hz: f32,
    amplitude: f32,
    noise_amplitude: f32,
    seed: u32,
) -> Vec<[f32; 3]> {
    let dt = looptime_us as f32 * 1e-6;
    let mut phases = [0.0f32; 3];
    let mut rng = Rng::new(seed);
    let mut samples = Vec::with_capacity(steps);
    for _ in 0..steps {
        let mut row = [0.0f32; 3];
        for axis in 0..3 {
            phases[axis] += 2.0 * std::f32::consts::PI * freq_hz * dt;
            let noise = rng.f32_range(-noise_amplitude, noise_amplitude);
            row[axis] = amplitude * libm::sinf(phases[axis] + axis as f32 * 1.3) + noise;
        }
        samples.push(row);
    }
    samples
}

fn compare_config(
    min_hz: u16,
    max_hz: u16,
    q: u16,
    count: u8,
    looptime_us: u32,
    samples: &[[f32; 3]],
) -> f32 {
    let _lock = Lock::new();
    let c_config = CDynNotchConfig {
        min_hz,
        max_hz,
        q,
        count,
    };
    // SAFETY: `c_config` ist ein gültiges, lesbares Objekt.
    unsafe { dynNotchInit(&c_config, looptime_us) };
    let rust_config = DynNotchConfig {
        min_hz,
        max_hz,
        q,
        count,
    };
    let mut rust = DynNotch::new(&rust_config, looptime_us);
    assert_eq!(
        rust.is_active(),
        // SAFETY: Reiner Wertabruf.
        unsafe { isDynNotchActive() },
        "active state"
    );
    let mut max_deviation = 0.0f32;
    for (step, row) in samples.iter().enumerate() {
        for (axis, sample) in row.iter().enumerate() {
            // SAFETY: Achsen 0..=2, wie in C.
            unsafe { dynNotchPush(axis as i32, *sample) };
            rust.push(axis, *sample);
        }
        for (axis, sample) in row.iter().enumerate() {
            // SAFETY: Achsen 0..=2, wie in C.
            let c_out = unsafe { dynNotchFilter(axis as i32, *sample) };
            let rust_out = rust.filter(axis, *sample);
            max_deviation = max_deviation.max((rust_out - c_out).abs());
        }
        let throttle = THROTTLES[step % THROTTLES.len()];
        // SAFETY: Reiner Wertabruf.
        unsafe { bf_throttle_set(throttle) };
        // SAFETY: Reiner Wertabruf.
        unsafe { dynNotchUpdate() };
        rust.update(throttle);
    }
    assert_eq!(
        rust.max_fft(),
        // SAFETY: Reiner Wertabruf.
        unsafe { getMaxFFT() },
        "max_fft"
    );
    max_deviation
}

#[test]
fn dyn_notch_matches_c() {
    let settings: [(u16, u16, u16, u8, u32); 6] = [
        (100, 600, 300, 3, 125),
        (100, 600, 300, 1, 250),
        (60, 250, 120, 5, 125),
        (150, 1000, 1000, 2, 312),
        (100, 600, 300, 3, 500),
        (250, 200, 300, 3, 125),
    ];
    for (index, &(min_hz, max_hz, q, count, looptime_us)) in settings.iter().enumerate() {
        let _lock = Lock::new();
        let c_config = CDynNotchConfig {
            min_hz,
            max_hz,
            q,
            count,
        };
        // SAFETY: `c_config` ist ein gültiges, lesbares Objekt.
        unsafe { dynNotchInit(&c_config, looptime_us) };
        let rust_config = DynNotchConfig {
            min_hz,
            max_hz,
            q,
            count,
        };
        let mut rust = DynNotch::new(&rust_config, looptime_us);
        assert_eq!(
            rust.is_active(),
            // SAFETY: Reiner Wertabruf.
            unsafe { isDynNotchActive() },
            "setting {index}: active state"
        );
        let mut rng = Rng::new(1000 + index as u32 * 17);
        let mut phases = [0.0f32; 6];
        for step in 0..STEPS {
            let samples = make_samples(step, looptime_us, &mut rng, &mut phases);
            for (axis, sample) in samples.iter().enumerate() {
                // SAFETY: Achsen 0..=2, wie in C.
                unsafe { dynNotchPush(axis as i32, *sample) };
                rust.push(axis, *sample);
            }
            for (axis, sample) in samples.iter().enumerate() {
                // SAFETY: Achsen 0..=2, wie in C.
                let c_out = unsafe { dynNotchFilter(axis as i32, *sample) };
                let rust_out = rust.filter(axis, *sample);
                assert!(
                    (rust_out - c_out).abs() <= TOLERANCE,
                    "setting {index} step {step} axis {axis}: rust={rust_out} c={c_out} in={}",
                    samples[axis]
                );
            }
            let throttle = THROTTLES[step % THROTTLES.len()];
            // SAFETY: Reiner Wertabruf.
            unsafe { bf_throttle_set(throttle) };
            // SAFETY: Reiner Wertabruf.
            unsafe { dynNotchUpdate() };
            rust.update(throttle);
        }
        assert_eq!(
            rust.max_fft(),
            // SAFETY: Reiner Wertabruf.
            unsafe { getMaxFFT() },
            "setting {index}: max_fft"
        );
    }
}

#[test]
fn update_rate_supported_boundaries() {
    assert!(update_rate_supported(499));
    assert!(update_rate_supported(500));
    assert!(!update_rate_supported(501));
    assert!(!update_rate_supported(0));

    let config = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 3,
    };
    assert!(DynNotch::new(&config, 499).is_active());
    assert!(DynNotch::new(&config, 500).is_active());
    assert!(!DynNotch::new(&config, 501).is_active());
    assert!(!DynNotch::new(&config, 0).is_active());

    let inactive = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 0,
    };
    assert!(!DynNotch::new(&inactive, 125).is_active());
}

#[test]
fn count_over_max_does_not_panic() {
    let config = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 200,
    };
    let mut notch = DynNotch::new(&config, 125);
    assert!(notch.is_active());
    for step in 0..100 {
        let value = 50.0 * libm::sinf(step as f32 * 0.1);
        for axis in 0..3 {
            notch.push(axis, value);
            let _ = notch.filter(axis, value);
        }
        notch.update(60);
    }
}

#[test]
fn inactive_filter_returns_input() {
    let config = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 3,
    };
    let mut inactive = DynNotch::new(&config, 501);
    assert!(!inactive.is_active());
    assert_eq!(inactive.filter(0, 42.5), 42.5);
    assert_eq!(inactive.filter(1, -13.25), -13.25);
    assert_eq!(inactive.filter(2, 0.0), 0.0);

    let zero_count = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 0,
    };
    let mut zero = DynNotch::new(&zero_count, 125);
    assert!(!zero.is_active());
    assert_eq!(zero.filter(0, 7.5), 7.5);
}

#[test]
fn reset_max_fft() {
    let config = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 3,
    };
    let mut notch = DynNotch::new(&config, 125);
    let mut phase = 0.0f32;
    for _ in 0..2000 {
        phase += 2.0 * std::f32::consts::PI * 200.0 * 125.0 * 1e-6;
        let value = 50.0 * libm::sinf(phase);
        for axis in 0..3 {
            notch.push(axis, value);
            let _ = notch.filter(axis, value);
        }
        notch.update(60);
    }
    assert!(notch.max_fft() > 0);
    notch.reset_max_fft();
    assert_eq!(notch.max_fft(), 0);
}

#[test]
fn config_from_bytes() {
    // PGN 554 reset bytes: 100, 600, 300, 3.
    let config = DynNotchConfig::from_bytes(&[0x64, 0x00, 0x58, 0x02, 0x2c, 0x01, 0x03, 0x00])
        .expect("8 bytes are enough");
    assert_eq!(config.min_hz, 100);
    assert_eq!(config.max_hz, 600);
    assert_eq!(config.q, 300);
    assert_eq!(config.count, 3);
    assert_eq!(DynNotchConfig::from_bytes(&[1, 2, 3]), None);
    assert_eq!(DynNotchConfig::from_bytes(&[]), None);
}

#[test]
fn dyn_notch_floor_boundary_matches_c() {
    // (10, 66, 300, 3, 400): SDFT-Auflösung ~1.93 Hz, Start-Bin 5,
    // End-Bin 34, Floor-Bin 31 == End-Bin - 3. Die `>`-Grenze für den
    // Floor darf bei Gleichheit nicht zurücksetzen.
    let samples = tone_with_noise_samples(20_000, 400, 64.0, 50.0, 100.0, 0x9e37);
    let deviation = compare_config(10, 66, 300, 3, 400, &samples);
    assert!(
        deviation <= TOLERANCE,
        "floor boundary deviation {deviation}"
    );
}

#[test]
fn max_fft_without_peak_matches_c() {
    // Stilles Signal: kein Bin ist ein Peak, die Rauschschwelle bleibt 0.
    // C aktualisiert maxCenterFreq in STEP_CALC_FREQUENCIES bei Gas > 20 %
    // trotzdem aus den centerFreq-Werten (hier den Initialwerten, max 516 Hz),
    // unabhängig davon, ob ein Peak die Schwelle überschreitet.
    let _lock = Lock::new();
    let c_config = CDynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 3,
    };
    // SAFETY: `c_config` ist ein gültiges, lesbares Objekt.
    unsafe { dynNotchInit(&c_config, 125) };
    let rust_config = DynNotchConfig {
        min_hz: 100,
        max_hz: 600,
        q: 300,
        count: 3,
    };
    let mut rust = DynNotch::new(&rust_config, 125);

    for (phase, throttle) in [(1, 20u8), (2, 60u8)] {
        // SAFETY: Reiner Wertabruf.
        unsafe { bf_throttle_set(throttle) };
        for _ in 0..200 {
            for axis in 0..3 {
                // SAFETY: Achsen 0..=2, wie in C.
                unsafe { dynNotchPush(axis as i32, 0.0) };
                rust.push(axis, 0.0);
                // SAFETY: Achsen 0..=2, wie in C.
                let c_out = unsafe { dynNotchFilter(axis as i32, 0.0) };
                assert!(
                    (rust.filter(axis, 0.0) - c_out).abs() <= TOLERANCE,
                    "phase {phase} axis {axis}: filter deviates"
                );
            }
            // SAFETY: Reiner Wertabruf.
            unsafe { dynNotchUpdate() };
            rust.update(throttle);
            assert_eq!(
                rust.max_fft(),
                // SAFETY: Reiner Wertabruf.
                unsafe { getMaxFFT() },
                "phase {phase} throttle {throttle}: max_fft"
            );
        }
    }
    // Phase 1 (Gas 20 %, nicht über der Grenze): beide bleiben bei 0.
    // Phase 2 (Gas 60 %): C übernimmt den grösten Initialwert 516,67 Hz
    // abgeschnitten zu 516, auch ohne Peak.
    assert_eq!(rust.max_fft(), 516);
}

#[test]
fn dyn_notch_max_hz_one_matches_c() {
    // (0, 1, 300, 1, 500): `max_hz_config == 1`, also ist die C-
    // `sample_count` 1000 (1_000_000 / (2 * 500 * 1)), nicht 1.
    // Der 0.28-Hz-Ton muss nach der SDFT-Aufspeisung in den Notch
    // wandern; mit `sample_count == 1` bliebe der Notch bei 0.5 Hz.
    let samples = tone_with_noise_samples(80_000, 500, 0.28, 100.0, 5.0, 0x51f0);
    let deviation = compare_config(0, 1, 300, 1, 500, &samples);
    assert!(deviation <= TOLERANCE, "max_hz one deviation {deviation}");
}
