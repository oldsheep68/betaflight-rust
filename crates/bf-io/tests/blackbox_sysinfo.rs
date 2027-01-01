// SPDX-License-Identifier: GPL-3.0-or-later
mod common;
use bf_config::gen_pg::*;
use bf_config::pg::{find, Config};
use bf_config::view::PgView;
use bf_io::blackbox::sysinfo::{line, System};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{blackbox::*, PORT};

fn below(rng: &mut Rng, n: u32) -> u32 {
    rng.next_u32() % n
}

fn randomize<T: PgView>(cfg: &mut Config, rng: &mut Rng) {
    let idx = find(T::PGN).unwrap();
    for b in cfg.bytes_mut(idx) {
        *b = rng.next_u32() as u8;
    }
}

fn random_config(cfg: &mut Config, rng: &mut Rng) {
    randomize::<PidProfiles>(cfg, rng);
    randomize::<ControlRateProfiles>(cfg, rng);
    randomize::<BatteryProfiles>(cfg, rng);
    randomize::<AltHoldConfig>(cfg, rng);
    randomize::<PosHoldConfig>(cfg, rng);
    randomize::<MotorConfig>(cfg, rng);
    randomize::<GyroConfig>(cfg, rng);
    randomize::<RpmFilterConfig>(cfg, rng);
    randomize::<DynNotchConfig>(cfg, rng);
    randomize::<AccelerometerConfig>(cfg, rng);
    randomize::<BarometerConfig>(cfg, rng);
    randomize::<PositionConfig>(cfg, rng);
    randomize::<AutopilotConfig>(cfg, rng);
    randomize::<CompassConfig>(cfg, rng);
    randomize::<ArmingConfig>(cfg, rng);
    randomize::<FeatureConfig>(cfg, rng);
    randomize::<GpsConfig>(cfg, rng);
    randomize::<GpsRescueConfig>(cfg, rng);
    randomize::<VoltageSensorADCConfig>(cfg, rng);
    randomize::<CurrentSensorADCConfig>(cfg, rng);
    randomize::<RcControlsConfig>(cfg, rng);
    let uart = cfg.get::<RxConfig>().rx_uart;
    randomize::<RxConfig>(cfg, rng);
    cfg.get_mut::<RxConfig>().rx_uart = uart;
    let b = cfg.get_mut::<BlackboxConfig>();
    b.fields_disabled_mask = rng.next_u32();
    b.high_resolution = rng.next_u32() as u8;
    let c = cfg.get_mut::<BatteryConfig>();
    (c.voltageMeterSource, c.currentMeterSource) = (below(rng, 2) as u8, below(rng, 5) as u8);
    cfg.get_mut::<MixerConfig>().mixer_type = below(rng, 4) as u8;
    let name = &mut cfg.get_mut::<PilotConfig>().craftName;
    *name = [0; 17];
    let len = below(rng, 17) as usize;
    name[..len].fill_with(|| 1 + below(rng, 255) as u8);
}

/// Alle Zeilen aus C. `blackboxWriteSysinfo` liefert `true`, wenn nichts mehr kommt.
fn c_lines(fc: &Fc) -> Vec<Vec<u8>> {
    let next = unsafe { fc.func::<extern "C" fn() -> bool>("blackbox.c:blackboxWriteSysinfo") };
    fc.write("blackbox.c:xmitState", 0u32);
    let mut lines = vec![];
    loop {
        fc.write("blackboxHeaderBudget", 256);
        let end = next();
        let text = fc.serial_tx(PORT);
        assert_eq!(
            fc.read::<i32>("blackboxHeaderBudget"),
            256 - text.len() as i32
        );
        if end {
            assert!(text.is_empty());
            return lines;
        }
        lines.push(text);
    }
}

fn lines(cfg: &Config, sys: &System) -> Vec<Vec<u8>> {
    let mut all = vec![];
    let mut index = 0;
    loop {
        let mut text = vec![];
        let next = line(index, &mut |b| text.push(b), cfg, sys);
        match next {
            Some(next) => index = next,
            None => {
                assert!(text.is_empty());
                return all;
            }
        }
        all.push(text);
    }
}

#[test]
fn every_line_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    open(&fc);
    let built = String::from_utf8(c_lines(&fc)[2].clone()).unwrap();
    let mut built = built.trim_end().rsplitn(2, ' ');
    let time = built.next().unwrap().to_owned();
    let date = built.next().unwrap()["H Firmware date:".len()..].to_owned();
    let rng = &mut Rng::new(1523);
    let mut absent = 0;
    for round in 0..400u32 {
        random_config(&mut cfg, rng);
        let mut sys = System {
            version: "2026.12.2",
            revision: "norevision",
            target: "SITL",
            build_date: &date,
            build_time: &time,
            uid: [0, 1, 2],
            start: "0000-01-01T00:00:00.000+00:00",
            i_interval: rng.next_u32() as i16 & 0x7FFF,
            p_interval: [0, 1, 2, 4, 8, 16, 127][below(rng, 7) as usize],
            motor_output: [rng.f32_range(0.0, 2047.0), rng.f32_range(0.0, 2047.0)],
            acc_1g: rng.next_u32() as u16,
            vbat_logged: below(rng, 2) == 0,
            vbat_reference: rng.next_u32() as u16,
            looptime: rng.next_u32(),
            pid_denom: rng.next_u32() as u8,
            dshot_telemetry: below(rng, 2) == 0,
            debug_mode: round as u8,
            smoothing_setting: [rng.next_u32() as u8, rng.next_u32() as u8],
            smoothing_axis: rng.next_u32() as u8,
            smoothing_cutoff: [rng.next_u32() as u16, rng.next_u32() as u16],
            has_mag: true,
            has_optical_flow: true,
            rx_rate_hz: rng.f32_range(0.0, 1000.0),
            pid_profile: below(rng, 4) as u8,
            rate_profile: below(rng, 4) as u8,
            battery_profile: below(rng, 3) as u8,
            ..System::default()
        };
        cfg.get_mut::<SystemConfig>().activeRateProfile = sys.rate_profile;
        fc.set_config(&cfg);
        apply_system(&fc, &sys);
        let c = c_lines(&fc);
        let mut r = lines(&cfg, &sys);
        assert_eq!(r.len(), c.len());
        for (r, c) in r.iter().zip(&c) {
            assert_eq!(
                String::from_utf8_lossy(r),
                String::from_utf8_lossy(c),
                "Runde {round}"
            );
            assert_eq!(r, c);
        }
        absent += usize::from(c.iter().any(Vec::is_empty));
        // Zeilen, die es im Vergleichsbuild nicht gibt
        (sys.build_key, sys.release_name) = (Some("abc"), Some("2026.12"));
        r.insert(3, b"H Build key:abc\n".to_vec());
        r.insert(4, b"H Release name:2026.12\n".to_vec());
        assert_eq!(lines(&cfg, &sys), r);
        sys.build_key = None;
        r.remove(3);
        assert_eq!(lines(&cfg, &sys), r);
        (sys.manufacturer, sys.board) = ("JHEF", "JHEF405PRO");
        assert_eq!(
            lines(&cfg, &sys)[5],
            b"H Board information:JHEF JHEF405PRO\n"
        );
    }
    assert!((100..400).contains(&absent), "{absent}");
}
