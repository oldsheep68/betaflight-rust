// SPDX-License-Identifier: GPL-3.0-or-later
//! T-890: Kanalbereiche, Reihenfolge, Startwerte gegen den C-Code, bitgleich.

use bf_config::gen_pg::{FeatureConfig, ModeActivationConditions, RxChannelRangeConfigs, RxConfig};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::Fc;
use bf_rx::channels::{initial_rc_data, parse_map, pulse_valid, Channels};
use std::ffi::CString;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() as f32 / 18446744073709551616.0) * (hi - lo)
    }
}

fn zero_rx() -> RxConfig {
    RxConfig {
        rcmap: [0; 8],
        serialrx_provider: 0,
        serialrx_inverted: 0,
        halfDuplex: 0,
        spektrum_bind_pin_override_ioTag: 0,
        spektrum_bind_plug_ioTag: 0,
        spektrum_sat_bind: 0,
        spektrum_sat_bind_autoreset: 0,
        rssi_channel: 0,
        rssi_scale: 0,
        rssi_invert: 0,
        midrc: 0,
        mincheck: 0,
        maxcheck: 0,
        fpvCamAngleDegrees: 0,
        airModeActivateThreshold: 0,
        rx_min_usec: 0,
        rx_max_usec: 0,
        max_aux_channel: 0,
        rssi_src_frame_errors: 0,
        rssi_offset: 0,
        rc_smoothing: 0,
        rc_smoothing_setpoint_cutoff: 0,
        rc_smoothing_throttle_cutoff: 0,
        rc_smoothing_debug_axis: 0,
        rc_smoothing_auto_factor_rpy: 0,
        rc_smoothing_auto_factor_throttle: 0,
        rssi_src_frame_lpf_period: 0,
        rssi_smoothing: 0,
        srxl2_unit_id: 0,
        srxl2_baud_fast: 0,
        sbus_baud_fast: 0,
        msp_override_channels_mask: 0,
        msp_override_failsafe: 0,
        crsf_use_negotiated_baud: 0,
        rx_uart: 0,
        _pad51: [0; 1],
    }
}

fn zero_mode() -> ModeActivationConditions {
    ModeActivationConditions {
        modeId: 0,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 0,
        modeLogic: 0,
        linkedTo: 0,
    }
}

fn ranges_from(rng: &mut Rng) -> [RxChannelRangeConfigs; 4] {
    std::array::from_fn(|_| {
        let min = rng.range(500, 1500) as u16;
        let max = (min as u32 + rng.range(100, 1500)) as u16;
        RxChannelRangeConfigs { min, max }
    })
}

fn make_rx(rng: &mut Rng) -> RxConfig {
    let mut rx = zero_rx();
    rx.rcmap = std::array::from_fn(|_| rng.range(0, 17) as u8);
    rx.midrc = rng.range(1000, 1600) as u16;
    rx.rx_min_usec = rng.range(900, 1200) as u16;
    rx.rx_max_usec = rng.range(1800, 2200) as u16;
    rx.max_aux_channel = rng.range(0, 14) as u8;
    rx
}

fn make_modes(rng: &mut Rng) -> [ModeActivationConditions; 20] {
    std::array::from_fn(|_| {
        let mut m = zero_mode();
        m.modeId = rng.range(0, 31) as u8;
        m.auxChannelIndex = rng.range(0, 13) as u8;
        let start = rng.range(0, 47) as u8;
        let end = if rng.byte().is_multiple_of(3) || start >= 47 {
            start
        } else {
            (start as u32 + rng.range(1, 47 - start as u32)) as u8
        };
        m.range_startStep = start;
        m.range_endStep = end;
        m
    })
}

fn apply_cfg(
    cfg: &mut bf_config::pg::Config,
    rx: &RxConfig,
    ranges: &[RxChannelRangeConfigs; 4],
    modes: &[ModeActivationConditions; 20],
    feature_3d: bool,
) {
    *cfg.get_mut::<RxConfig>() = *rx;
    for (i, r) in ranges.iter().enumerate() {
        *cfg.get_at_mut::<RxChannelRangeConfigs>(i) = *r;
    }
    for (i, m) in modes.iter().enumerate() {
        *cfg.get_at_mut::<ModeActivationConditions>(i) = *m;
    }
    if feature_3d {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 12; // FEATURE_3D
    }
}

/// 2000 Konfigurationen: Startwerte direkt nach `fc.boot` (`rcData`).
#[test]
fn initial_rc_data_matches_c() {
    let mut rng = Rng(0xC0FFEE);
    for trial in 0..2000 {
        let (rx, ranges, modes, feature_3d) = (
            make_rx(&mut rng),
            ranges_from(&mut rng),
            make_modes(&mut rng),
            rng.byte().is_multiple_of(2),
        );
        let mut cfg = test_config();
        apply_cfg(&mut cfg, &rx, &ranges, &modes, feature_3d);
        let fc = Fc::new();
        fc.boot(&cfg);
        let c_data: [f32; 18] = fc.read("rcData");
        let rust = initial_rc_data(&rx, &modes, feature_3d);
        for (i, (c, r)) in c_data.iter().zip(rust.iter()).enumerate() {
            assert_eq!(
                c.to_bits(),
                r.to_bits(),
                "Trial {trial}: Kanal {i} Startwert"
            );
        }
    }
}

/// Skalierung der ersten vier Kanäle und `count` gegen `scaleRangefInit`/`Apply`.
#[test]
fn range_scaling_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    // SAFETY: Signaturen aus common/maths.c; Puffer hält offset, scale.
    let init = unsafe { fc.func::<extern "C" fn(*mut f32, f32, f32, f32, f32)>("scaleRangefInit") };
    let apply = unsafe { fc.func::<extern "C" fn(*mut f32, f32) -> f32>("scaleRangefApply") };
    let mut rng = Rng(12345);
    for trial in 0..2000 {
        let rx = make_rx(&mut rng);
        let ranges = ranges_from(&mut rng);
        let mut channels = Channels::new(&rx, &ranges, 16);
        assert_eq!(
            channels.count,
            (usize::from(rx.max_aux_channel) + 4).min(16),
            "Trial {trial}: count"
        );
        let mut samples = [0.0f32; 18];
        for s in samples.iter_mut() {
            *s = rng.f32_range(0.0, 3000.0);
        }
        // Auch genau 0.0 (PPM_RCVR_TIMEOUT) unter den Proben.
        samples[0] = 0.0;
        channels.read(&rx, |ch| samples[ch]);
        let raw_channel = |ch: usize| -> usize {
            if ch < 8 {
                usize::from(rx.rcmap[ch])
            } else {
                ch
            }
        };
        let mut expected = channels.raw;
        for ch in 0..4 {
            let range = &ranges[ch];
            let mut scaler = [0.0f32; 2];
            init(
                scaler.as_mut_ptr(),
                f32::from(range.min),
                f32::from(range.max),
                1000.0,
                2000.0,
            );
            let sample = samples[raw_channel(ch)];
            let expected_value = if sample == 0.0 {
                0.0
            } else {
                apply(scaler.as_mut_ptr(), sample)
            };
            expected[ch] = expected_value;
        }
        // Kanäle ab 4 unverändert; `count` begrenzt.
        for ch in 4..16 {
            expected[ch] = if ch < channels.count {
                samples[raw_channel(ch)]
            } else {
                0.0
            };
        }
        for (i, (expected_value, rust_value)) in expected
            .iter()
            .zip(channels.raw.iter())
            .enumerate()
            .take(channels.count)
        {
            assert_eq!(
                expected_value.to_bits(),
                rust_value.to_bits(),
                "Trial {trial}: Kanal {i} Bereich"
            );
        }
    }
}

/// `read` gegen `readRxChannelsApplyRanges` über einen CRSF-Rahmen.
#[test]
fn read_matches_c_rcraw() {
    let mut rng = Rng(777);
    let rx = make_rx(&mut rng);
    let ranges = ranges_from(&mut rng);
    let modes = make_modes(&mut rng);
    let mut cfg = test_config();
    apply_cfg(&mut cfg, &rx, &ranges, &modes, false);
    let fc = Fc::new();
    fc.boot(&cfg);
    fc.set_time(600_000);
    let mut frame_values = IDLE;
    for v in frame_values.iter_mut() {
        *v = rng.range(900, 2100) as u16;
    }
    fc.serial_rx(0, &crsf_rc_frame(&frame_values));
    assert!(fc.rx_cycle(), "RX-Takt soll auswerten");
    let c_raw: [f32; 18] = fc.read("rcRaw");
    let raw_fn = unsafe { fc.func::<extern "C" fn(u8) -> f32>("bf_rx_raw") };
    let mut rust = Channels::new(&rx, &ranges, 16);
    rust.read(&rx, |ch| if ch < 18 { raw_fn(ch as u8) } else { 0.0 });
    assert_eq!(rust.count, (usize::from(rx.max_aux_channel) + 4).min(16));
    for (i, (c_value, rust_value)) in c_raw
        .iter()
        .zip(rust.raw.iter())
        .enumerate()
        .take(rust.count)
    {
        assert_eq!(c_value.to_bits(), rust_value.to_bits(), "Kanal {i}: rcRaw");
    }
}

/// `parse_map` gegen `parseRcChannels`: 2000 Texte.
#[test]
fn parse_map_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    // SAFETY: Signaturen aus rx/rx.c und pg; `rxConfig()` gibt die Konfiguration.
    let parse = unsafe {
        fc.func::<extern "C" fn(*const std::ffi::c_char, *mut std::ffi::c_void)>("parseRcChannels")
    };
    // `rxConfig` ist in mehreren Einheiten definiert; Datei voranstellen.
    let rx_get: extern "C" fn() -> *mut std::ffi::c_void =
        unsafe { std::mem::transmute_copy(&fc.addr("rx.c:rxConfig")) };
    let rx_ptr = rx_get();
    let letters = b"AERT12345678abcdefgh";
    let mut rng = Rng(42);
    for trial in 0..2000 {
        let len = rng.range(0, 12) as usize;
        let mut text = String::new();
        for _ in 0..len {
            let mut b = if rng.byte().is_multiple_of(5) {
                rng.byte()
            } else {
                letters[rng.range(0, 17) as usize]
            };
            // NUL würde den C-String abbrechen; 1 ist ebenfalls kein Buchstabe.
            if b == 0 {
                b = 1;
            }
            text.push(b as char);
        }
        // C-Map vorher auf 0 setzen.
        let mut pg = fc.pg(24).unwrap();
        pg[..8].fill(0);
        assert!(fc.set_pg(24, &pg), "RxConfig setzen");
        let text_c = CString::new(text.clone()).unwrap();
        parse(text_c.as_ptr(), rx_ptr);
        let c_pg = fc.pg(24).unwrap();
        let mut rust_map = [0u8; 8];
        parse_map(&text, &mut rust_map);
        assert_eq!(&c_pg[..8], &rust_map[..], "Trial {trial}: Text {text:?}");
    }
    // Bekannte Beispiele: Reihenfolge und Duplikate.
    let mut map = [0u8; 8];
    parse_map("TAER1234", &mut map);
    // Index -> Position: T=3->0, A=0->1, E=1->2, R=2->3.
    assert_eq!(map, [1, 2, 3, 0, 4, 5, 6, 7]);
    parse_map("AETR", &mut map);
    // A=0->0, E=1->1, T=3->2, R=2->3.
    assert_eq!(map, [0, 1, 3, 2, 4, 5, 6, 7]);
    // Unbekannte Zeichen verändern die Map nicht (kein Zurücksetzen).
    parse_map("XYZ", &mut map);
    assert_eq!(map, [0, 1, 3, 2, 4, 5, 6, 7]);
    // Duplikat: A an Position 1 überschreibt rcmap[0].
    parse_map("AA", &mut map);
    assert_eq!(map, [1, 1, 3, 2, 4, 5, 6, 7]);
}

/// `pulse_valid`: Bruch und negative Werte, Grenzen.
#[test]
fn pulse_valid_bounds() {
    let mut rx = zero_rx();
    rx.rx_min_usec = 1000;
    rx.rx_max_usec = 2000;
    assert!(pulse_valid(&rx, 1000.0));
    assert!(pulse_valid(&rx, 2000.0));
    assert!(pulse_valid(&rx, 1500.9));
    assert!(!pulse_valid(&rx, 999.9));
    // 2000.9 wird vor dem Vergleich nach u16 gewandelt und ist damit gültig.
    assert!(pulse_valid(&rx, 2000.9));
    assert!(!pulse_valid(&rx, -1.0));
    assert!(!pulse_valid(&rx, -0.5));
    assert!(!pulse_valid(&rx, 0.0));
}

/// Beschädigte `rcmap`: Rohkanal > 17 -> 0.0.
#[test]
fn damaged_rcmap_reads_zero() {
    let mut rx = zero_rx();
    rx.rcmap = [18, 19, 255, 4, 5, 6, 7, 8];
    rx.max_aux_channel = 4;
    let ranges = [RxChannelRangeConfigs {
        min: 1000,
        max: 2000,
    }; 4];
    let mut channels = Channels::new(&rx, &ranges, 8);
    channels.read(&rx, |ch| if ch < 18 { 1500.0 } else { 999.0 });
    assert_eq!(channels.raw[0], 0.0);
    assert_eq!(channels.raw[1], 0.0);
    assert_eq!(channels.raw[2], 0.0);
    assert_eq!(channels.raw[3], 1500.0);
    assert_eq!(channels.raw[4], 1500.0);
}

/// `parse_map` gegen `parseRcChannels` mit eingebettetem NUL: C stoppt am
/// NUL (`*c` Prüfung), Rust darf danach nichts mehr setzen.
#[test]
fn parse_map_stops_at_nul() {
    let fc = Fc::new();
    fc.boot(&test_config());
    // SAFETY: Signaturen aus rx/rx.c und pg; `rxConfig()` gibt die Konfiguration.
    let parse = unsafe {
        fc.func::<extern "C" fn(*const std::ffi::c_char, *mut std::ffi::c_void)>("parseRcChannels")
    };
    let rx_get: extern "C" fn() -> *mut std::ffi::c_void =
        unsafe { std::mem::transmute_copy(&fc.addr("rx.c:rxConfig")) };
    let rx_ptr = rx_get();
    let mut pg = fc.pg(24).unwrap();
    pg[..8].fill(0);
    assert!(fc.set_pg(24, &pg), "RxConfig setzen");
    // Rohpuffer mit NUL nach `A`: C sieht nur `A` an Position 0.
    let bytes: [u8; 5] = [b'A', 0, b'E', b'R', 0];
    parse(bytes.as_ptr() as *const std::ffi::c_char, rx_ptr);
    let c_pg = fc.pg(24).unwrap();
    let mut rust_map = [0u8; 8];
    parse_map("A\u{0}ER", &mut rust_map);
    assert_eq!(&c_pg[..8], &rust_map[..], "C stoppt am NUL, Rust muss auch");
    assert_eq!(rust_map, [0, 0, 0, 0, 0, 0, 0, 0]);
}

/// `-0.0` in den ersten vier Kanälen: C gibt `PPM_RCVR_TIMEOUT` (+0.0)
/// zurück (`sample == 0.0` ist für `-0.0` wahr); Kanäle ab 4 bleiben unverändert.
#[test]
fn read_negative_zero_first_channels_become_positive_zero() {
    let mut rx = zero_rx();
    rx.rcmap = [0, 1, 2, 3, 4, 5, 6, 7];
    rx.max_aux_channel = 4;
    let ranges = [RxChannelRangeConfigs {
        min: 1000,
        max: 2000,
    }; 4];
    let mut channels = Channels::new(&rx, &ranges, 8);
    channels.read(&rx, |_| -0.0);
    assert_eq!(channels.raw[0].to_bits(), 0.0f32.to_bits());
    assert_eq!(channels.raw[1].to_bits(), 0.0f32.to_bits());
    assert_eq!(channels.raw[2].to_bits(), 0.0f32.to_bits());
    assert_eq!(channels.raw[3].to_bits(), 0.0f32.to_bits());
    // Kanäle ab 4: Probe unverändert, `-0.0` bleibt `-0.0`.
    assert_eq!(channels.raw[4].to_bits(), (-0.0f32).to_bits());
}

#[test]
fn arm_start_value_outside_range() {
    let mut rx = zero_rx();
    rx.midrc = 1500;
    rx.rx_min_usec = 1000;
    let mut modes = [zero_mode(); 20];
    modes[0].modeId = 0; // BOXARM
    modes[0].auxChannelIndex = 2;
    modes[0].range_startStep = 32; // 1700
    modes[0].range_endStep = 48; // 2100
    let data = initial_rc_data(&rx, &modes, false);
    // C-Makro (ohne Klammern): 900 + 25 * 32 - 1 = 1699 µs, Normierung.
    assert_eq!(
        data[6].to_bits(),
        bf_flight::shared::rc_us_to_norm(1699.0).to_bits()
    );
    // Startschritt 0 -> Makro: 900 + 25 * 20 + 1 = 1401 µs.
    modes[0].range_startStep = 0;
    modes[0].range_endStep = 20;
    let data = initial_rc_data(&rx, &modes, false);
    assert_eq!(
        data[6].to_bits(),
        bf_flight::shared::rc_us_to_norm(1401.0).to_bits()
    );
}
