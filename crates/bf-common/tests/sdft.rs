// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/sdft.c

use bf_common::sdft::{Sdft, SDFT_BIN_COUNT, SDFT_SAMPLE_SIZE};
use bf_oracle::gyro::{Lock, Sdft as CSdft};
use bf_oracle::Rng;

/// `data` und die Ausgaben: relative Toleranz 1e-5 (Vorgabe zu `powf`);
/// `-0.0` gilt als gleich `0.0` (GCC kanonisiert Vorzeichen-Null bei
/// komplexer Skalarmultiplikation, Bin 18).
fn close(a: f32, b: f32) -> bool {
    a == b || (a - b).abs() <= 1e-5 * a.abs().max(b.abs())
}

fn assert_close_array(rust: &[f32; SDFT_BIN_COUNT], c: &[f32; SDFT_BIN_COUNT], what: &str) {
    for i in 0..SDFT_BIN_COUNT {
        assert!(
            close(rust[i], c[i]),
            "{what}[{i}]: rust={} c={}",
            rust[i],
            c[i]
        );
    }
}

fn check_state(rust: &Sdft, c: &CSdft) {
    assert_eq!(rust.idx, c.idx as usize);
    assert_eq!(rust.start_bin, c.start_bin as usize);
    assert_eq!(rust.end_bin, c.end_bin as usize);
    assert_eq!(rust.batch_size, c.batch_size as usize);
    assert_eq!(rust.num_batches, c.num_batches as usize);
    assert_eq!(rust.samples.map(f32::to_bits), c.samples.map(f32::to_bits));
    for i in 0..SDFT_BIN_COUNT {
        assert!(
            close(rust.data[i][0], c.data[i][0]),
            "data[{i}] re: rust={} c={}",
            rust.data[i][0],
            c.data[i][0]
        );
        assert!(
            close(rust.data[i][1], c.data[i][1]),
            "data[{i}] im: rust={} c={}",
            rust.data[i][1],
            c.data[i][1]
        );
    }
}

fn check_outputs(rust: &Sdft, c: &CSdft) {
    let sentinel = [-42.0; SDFT_BIN_COUNT];
    let (mut r_mag_sq, mut r_mag, mut r_win_sq, mut r_win) =
        (sentinel, sentinel, sentinel, sentinel);
    let (mut c_mag_sq, mut c_mag, mut c_win_sq, mut c_win) =
        (sentinel, sentinel, sentinel, sentinel);
    rust.mag_sq(&mut r_mag_sq);
    rust.magnitude(&mut r_mag);
    rust.win_sq(&mut r_win_sq);
    rust.window(&mut r_win);
    // SAFETY: `c` ist ein gültiges Objekt, die Ausgaben sind lebende Arrays.
    unsafe {
        bf_oracle::gyro::sdftMagSq(c, c_mag_sq.as_mut_ptr());
        bf_oracle::gyro::sdftMagnitude(c, c_mag.as_mut_ptr());
        bf_oracle::gyro::sdftWinSq(c, c_win_sq.as_mut_ptr());
        bf_oracle::gyro::sdftWindow(c, c_win.as_mut_ptr());
    }
    assert_close_array(&r_mag_sq, &c_mag_sq, "mag_sq");
    assert_close_array(&r_mag, &c_mag, "magnitude");
    assert_close_array(&r_win_sq, &c_win_sq, "win_sq");
    assert_close_array(&r_win, &c_win, "window");
}

#[test]
fn sdft_matches_c() {
    let _lock = Lock::new();
    let settings = [(1, 35, 1), (5, 32, 6), (3, 20, 2), (1, 35, 13), (10, 10, 1)];
    for (seed, (start, end, batches)) in settings.iter().enumerate() {
        let mut rust = Sdft::new(*start, *end, *batches);
        let mut c = CSdft {
            idx: 0,
            start_bin: 0,
            end_bin: 0,
            batch_size: 0,
            num_batches: 0,
            samples: [0.0; SDFT_SAMPLE_SIZE],
            data: [[0.0; 2]; SDFT_BIN_COUNT],
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::gyro::sdftInit(&mut c, *start, *end, *batches) };
        check_state(&rust, &c);
        check_outputs(&rust, &c);

        let mut rng = Rng::new(100 + seed as u32);
        for n in 0..5000 {
            let sample = rng.f32_range(-100.0, 100.0)
                + 100.0 * (2.0 * std::f32::consts::PI * n as f32 / 8.0).sin();
            if *batches == 1 {
                rust.push(sample);
                // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
                unsafe { bf_oracle::gyro::sdftPush(&mut c, sample) };
            } else {
                for b in 0..*batches {
                    rust.push_batch(sample, b as usize);
                    // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
                    unsafe { bf_oracle::gyro::sdftPushBatch(&mut c, sample, b) };
                    check_state(&rust, &c);
                    check_outputs(&rust, &c);
                }
                continue;
            }
            check_state(&rust, &c);
            check_outputs(&rust, &c);
        }
    }
}

#[test]
fn sdft_init_clamps() {
    let _lock = Lock::new();
    for (start, end, batches) in [(-5, 100, 0), (35, 0, -3), (40, 40, 2), (-1, -1, 1)] {
        let rust = Sdft::new(start, end, batches);
        let mut c = CSdft {
            idx: 0,
            start_bin: 0,
            end_bin: 0,
            batch_size: 0,
            num_batches: 0,
            samples: [0.0; SDFT_SAMPLE_SIZE],
            data: [[0.0; 2]; SDFT_BIN_COUNT],
        };
        // SAFETY: `c` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::gyro::sdftInit(&mut c, start, end, batches) };
        check_state(&rust, &c);
    }
}

#[test]
fn sdft_window_peak_at_sine_bin() {
    let mut sdft = Sdft::new(1, 35, 1);
    for n in 0..5000 {
        let sample = 100.0 * (2.0 * std::f32::consts::PI * n as f32 / 8.0).sin();
        sdft.push(sample);
    }
    let mut out = [0.0; SDFT_BIN_COUNT];
    sdft.window(&mut out);
    // Sinus mit 1/8 der Abtastrate: Bin 72 / 8 = 9.
    let peak = (1..=35)
        .max_by(|&a, &b| {
            out[a]
                .partial_cmp(&out[b])
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(0);
    assert_eq!(peak, 9);
}
