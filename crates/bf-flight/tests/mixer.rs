// SPDX-License-Identifier: GPL-3.0-or-later
//! `mixTable` gegen C: je Konfiguration 40000 Takte mit gleichen Eingaben auf beiden Seiten. Der Zustand läuft auf
//! beiden Seiten vom Start an mit, es wird nichts zwischendurch angeglichen.

use bf_config::gen_pg::PG_META;
use bf_config::gen_pg::{
    BatteryProfiles, ControlRateProfiles, CustomMotorMixer, Flight3DConfig, MixerConfig,
    MotorConfig, PidProfiles, RxConfig,
};
use bf_config::pg::Config;
use bf_flight::mixer::{MixInput, Mixer};
use bf_flight::mixer_init::{MixerRuntime, MixerSetup};
use bf_flight::pid::Pid;
use bf_flight::shared::{
    arming, feature, mode, rc_us_to_norm, BoxId, Shared, PITCH, ROLL, THROTTLE, YAW,
};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const TICKS: u32 = 40_000;
const DSHOT600: u8 = 6;

struct Rig {
    fc: Fc,
    cfg: Config,
    mixer: Mixer,
    pid: Pid,
    sh: Shared,
    now_us: u32,
    battery: u16,
    cos_tilt: f32,
    dshot: bool,
    /// Zahl der Nachstellungen der dynamischen Filter
    filter_updates: u32,
}

/// Alle vier Profile gleich, damit das aktive in jedem Fall stimmt.
fn profiles(cfg: &mut Config, edit: impl Fn(&mut PidProfiles)) {
    (0..4).for_each(|i| edit(cfg.get_at_mut::<PidProfiles>(i)));
}

fn rates(cfg: &mut Config, edit: impl Fn(&mut ControlRateProfiles)) {
    (0..4).for_each(|i| edit(cfg.get_at_mut::<ControlRateProfiles>(i)));
}

impl Rig {
    fn new(edit: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = test_config();
        let m = cfg.get_mut::<MotorConfig>();
        (m.dev_motorProtocol, m.dev_useDshotTelemetry, m.kv) = (DSHOT600, 1, 2800);
        edit(&mut cfg);
        let fc = Fc::new();
        fc.boot(&cfg);
        // Werte übernehmen, wie C sie nach der Prüfung benutzt
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(b) = fc.pg(meta.pgn) {
                let own = cfg.bytes_mut(i);
                if own.len() == b.len() {
                    own.copy_from_slice(&b);
                }
            }
        }
        let battery = 1600;
        fc.write::<u16>("voltageMeter", battery); // displayFiltered
        fc.write::<u8>("battery.c:batteryCellCount", 1); // sagFiltered gilt damit je Zelle
        fc.call("mixerInitProfile"); // Drehzahlgrenze mit dieser Spannung
        let features: u32 = fc.read("runtimeFeatureMask");
        let dt = fc.field("pidRuntime.dT") as f32;
        let custom = std::array::from_fn(|i| *cfg.get_at::<CustomMotorMixer>(i));
        let rt = MixerRuntime::new(&MixerSetup {
            mixer: cfg.get::<MixerConfig>(),
            motor: cfg.get::<MotorConfig>(),
            flight3d: cfg.get::<Flight3DConfig>(),
            profile: cfg.get_at::<PidProfiles>(0),
            custom: &custom,
            features,
            pid_dt: dt,
            vbat_warning: cfg.get_at::<BatteryProfiles>(0).vbatwarningcellvoltage,
            battery_voltage: battery,
        });
        let mut mixer = Mixer::new(rt);
        mixer.maxthrottle = cfg.get::<MotorConfig>().maxthrottle;
        let pid = Pid::new(
            cfg.get_at::<PidProfiles>(0),
            (dt * 1e6).round() as u32,
            true,
            9,
        );
        let mut sh = Shared::new();
        sh.features = features;
        sh.sensors = fc.read("enabledSensors");
        let dshot = fc.read("motor.c:motorProtocolDshot");
        let rig = Self {
            fc,
            cfg,
            mixer,
            pid,
            sh,
            now_us: 1_000_000,
            battery,
            cos_tilt: 1.0,
            dshot,
            filter_updates: 0,
        };
        assert_eq!(
            rig.mixer.rt.motor_count as f64,
            rig.fc.field("mixerRuntime.motorCount")
        );
        assert_eq!(
            rig.mixer.motor_disarmed,
            rig.fc.read::<[f32; 8]>("motor_disarmed")
        );
        rig
    }

    /// Schreibt alle Eingaben nach C.
    fn push(&self) {
        let (fc, sh) = (&self.fc, &self.sh);
        fc.write("pidData", sh.pid.map(|a| [a.p, a.i, a.d, a.f, a.s, a.sum]));
        fc.write("rcCommand", sh.rc_command);
        fc.write("rcData", sh.rc_data);
        fc.write("rcDeflection", sh.rc_deflection);
        fc.write("rcDeflectionSmoothed", sh.rc_deflection); // gilt bei `rc_smoothing`
        fc.write("rcDeflectionAbs", sh.rc_deflection_abs);
        fc.write("rc.c:maxRcDeflectionAbs", sh.max_rc_deflection_abs);
        fc.write("armingFlags", sh.arming_flags);
        fc.write("flightModeFlags", sh.flight_mode);
        fc.write("rcModeActivationMask", sh.boxes.0);
        fc.write("rc_modes.c:airmodeEnabled", sh.airmode);
        fc.write("launchControlState", u8::from(sh.launch_control));
        fc.write("core.c:crashFlipModeActive", sh.crash_flip);
        fc.write("core.c:throttleRaised", sh.throttle_raised);
        fc.write("rc.c:reverseMotors", sh.motors_reversed);
        fc.write("yawSpinDetected", sh.yaw_spin);
        for (i, g) in sh.gyro.iter().enumerate() {
            fc.set_field(&format!("gyro.gyroADCf[{i}]"), f64::from(*g));
        }
        fc.set_field("rMat.m[2][2]", f64::from(self.cos_tilt));
        fc.write(
            "mixer.c:throttleAngleCorrection",
            sh.throttle_angle_correction,
        );
        // SAFETY: `active` ist Byte 3 von `failsafeState`, `sagFiltered` das siebte Wort von `voltageMeter`.
        unsafe {
            *fc.addr("failsafe.c:failsafeState").cast::<u8>().add(3) = sh.failsafe_active.into();
            *fc.addr("voltageMeter").cast::<u16>().add(6) = sh.sag_cell_voltage;
        }
        fc.write("dshot.c:dshotRpmAverage", sh.motor_rpm_average);
        fc.write("dshot.c:minMotorFrequencyHz", sh.min_motor_hz);
        fc.write("useDshotTelemetry", true);
    }

    fn step_rust(&mut self) -> Option<f32> {
        self.mixer.run(
            &mut self.sh,
            &mut self.pid,
            &MixInput {
                mixer: self.cfg.get::<MixerConfig>(),
                flight3d: self.cfg.get::<Flight3DConfig>(),
                rates: self.cfg.get_at::<ControlRateProfiles>(0),
                profile: self.cfg.get_at::<PidProfiles>(0),
                rx: self.cfg.get::<RxConfig>(),
                kv: self.cfg.get::<MotorConfig>().kv,
                dshot: self.dshot,
                dshot_telemetry: true,
                battery_voltage: self.battery,
                cos_tilt: self.cos_tilt,
            },
            self.now_us,
        )
    }

    fn step(&mut self, what: &str) {
        self.push();
        // SAFETY: `void mixTable(timeUs_t)`
        unsafe { self.fc.func::<extern "C" fn(u32)>("mixTable")(self.now_us) };
        let old_quantized = self.mixer.dyn_lpf_prev_quantized;
        let gas = self.step_rust();
        let quantized = self.mixer.dyn_lpf_prev_quantized;
        assert_eq!(gas.is_some(), quantized != old_quantized, "{what}: Filter");
        if let Some(gas) = gas {
            assert_eq!(gas, quantized as f32 / 100.0, "{what}: Gas für Filter");
            self.filter_updates += 1;
        }
        let fc = &self.fc;
        let motor: [f32; 8] = fc.read("motor");
        let n = self.mixer.rt.motor_count;
        let bits = |m: &[f32]| m.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(
            bits(&self.mixer.motor[..n]),
            bits(&motor[..n]),
            "{what}: Motoren {:?}, C {motor:?}",
            self.mixer.motor
        );
        for (name, rust, c) in [
            (
                "motorMixRange",
                self.sh.motor_mix_range,
                fc.read("motorMixRange"),
            ),
            (
                "mixerThrottle",
                self.mixer.throttle_out,
                fc.read("mixer.c:mixerThrottle"),
            ),
            (
                "tpaFactor",
                self.pid.parts.tpa_factor,
                fc.field("pidRuntime.tpaFactor") as f32,
            ),
            (
                "antiGravityThrottleD",
                self.pid.rt.anti_gravity_throttle_d,
                fc.field("pidRuntime.antiGravityThrottleD") as f32,
            ),
        ] {
            assert_eq!(
                rust.to_bits(),
                c.to_bits(),
                "{what}: {name} {rust:?}, C {c:?}"
            );
        }
        for (i, f) in self.pid.rt.dterm_lowpass.iter().enumerate() {
            if let bf_flight::pid_init::AxisFilter::Pt1(p) = f {
                let k = fc.field(&format!("pidRuntime.dtermLowpass[{i}].pt1Filter.k")) as f32;
                assert_eq!(p.k.to_bits(), k.to_bits(), "{what}: D-Filter");
            }
        }
        if !self.sh.armed() && !self.sh.crash_flip && !self.sh.failsafe_active {
            assert_eq!(
                self.mixer.motor[..n],
                self.mixer.motor_disarmed[..n],
                "{what}: entschärft"
            );
        }
    }

    /// Neue zufällige Eingaben. `scene` wechselt alle 500 Takte Schalter und Betriebsarten.
    fn random(&mut self, rng: &mut Rng, tick: u32) {
        let mut chance = |percent: u32| rng.next_u32() % 100 < percent;
        let sh = &mut self.sh;
        if tick.is_multiple_of(500) {
            sh.arming_flags = if chance(80) { arming::ARMED } else { 0 };
            sh.failsafe_active = chance(10);
            sh.crash_flip = chance(10);
            sh.launch_control = chance(15);
            sh.yaw_spin = chance(10);
            sh.throttle_raised = chance(80);
            sh.motors_reversed = chance(20);
            sh.boxes.set(BoxId::Box3d as u8, chance(30));
            // ALT_HOLD und GPS_RESCUE nehmen in C das Gas des Autopiloten (M3), siehe `motor_stop_modes`
            sh.flight_mode = [
                0,
                0,
                0,
                0,
                mode::ANGLE,
                mode::PASSTHRU,
                mode::POS_HOLD,
                mode::LAUNCH,
            ][(rng.next_u32() % 8) as usize];
        }
        // Meist kleine Änderungen, ab und zu ein Sprung
        if tick.is_multiple_of(40) {
            sh.rc_command[THROTTLE] = match rng.next_u32() % 6 {
                0 => 0.0,
                1 => 1.0,
                _ => rng.f32_range(0.0, 1.0),
            };
            sh.rc_data[THROTTLE] = sh.rc_command[THROTTLE] * 2.0 - 1.0;
        } else {
            sh.rc_command[THROTTLE] =
                (sh.rc_command[THROTTLE] + rng.f32_range(-0.003, 0.003)).clamp(0.0, 1.0);
        }
        let limit = if tick % 1000 < 300 { 1500.0 } else { 300.0 };
        for axis in [ROLL, PITCH, YAW] {
            sh.pid[axis].sum = rng.f32_range(-limit, limit);
            sh.rc_deflection[axis] = rng.f32_range(-1.0, 1.0);
            sh.rc_deflection_abs[axis] = sh.rc_deflection[axis].abs();
            sh.gyro[axis] = rng.f32_range(-600.0, 600.0);
        }
        sh.max_rc_deflection_abs = sh.rc_deflection_abs[ROLL].max(sh.rc_deflection_abs[PITCH]);
        sh.min_motor_hz = rng.f32_range(10.0, 120.0);
        sh.motor_rpm_average = rng.f32_range(5_000.0, 40_000.0);
        sh.sag_cell_voltage = 320 + (rng.next_u32() % 110) as u16;
        sh.throttle_angle_correction = (rng.next_u32() % 60) as i32;
        self.cos_tilt = rng.f32_range(-1.0, 1.0);
        self.now_us = self.now_us.wrapping_add(125);
    }

    fn run(&mut self, name: &str, airmode: bool) {
        let mut rng = Rng::new(
            name.bytes()
                .fold(7, |a, b| a.wrapping_mul(31) + u32::from(b)),
        );
        self.sh.airmode = airmode;
        let mut armed = 0;
        for tick in 0..TICKS {
            self.random(&mut rng, tick);
            self.step(&format!("{name}, Airmode {airmode}, Takt {tick}"));
            armed += u32::from(self.sh.armed());
        }
        assert!(armed > TICKS / 2, "{name}: kaum scharf");
        assert!(
            self.filter_updates > 100,
            "{name}: Filter kaum nachgestellt"
        );
    }
}

fn compare(name: &str, edit: impl Fn(&mut Config)) {
    for airmode in [false, true] {
        Rig::new(&edit).run(name, airmode);
    }
}

fn mixer(cfg: &mut Config) -> &mut MixerConfig {
    cfg.get_mut::<MixerConfig>()
}

#[test]
fn legacy() {
    compare("Legacy", |c| mixer(c).mixer_type = 0);
}

#[test]
fn linear() {
    compare("Linear", |c| mixer(c).mixer_type = 1);
}

#[test]
fn dynamic() {
    compare("Dynamic", |c| mixer(c).mixer_type = 2);
}

#[test]
fn ez_landing() {
    compare("EzLanding", |c| {
        mixer(c).mixer_type = 3;
        profiles(c, |p| {
            (
                p.ez_landing_threshold,
                p.ez_landing_limit,
                p.ez_landing_speed,
            ) = (25, 15, 50)
        });
    });
}

#[test]
fn motor_stop() {
    compare("MOTOR_STOP", |c| {
        c.get_mut::<bf_config::gen_pg::FeatureConfig>()
            .enabledFeatures |= feature::MOTOR_STOP;
    });
}

#[test]
fn throttle_limit_and_boost() {
    for (kind, reversed) in [(1, 1), (2, 0)] {
        compare(&format!("Gaslimit {kind}"), |c| {
            rates(c, |r| {
                (r.throttle_limit_type, r.throttle_limit_percent) = (kind, 70)
            });
            profiles(c, |p| {
                (p.throttle_boost, p.throttle_boost_cutoff) = (20, 15)
            });
            mixer(c).yaw_motors_reversed = reversed;
        });
    }
}

#[test]
fn thrust_linear_and_dynamic_idle() {
    compare("Leerlauf", |c| {
        profiles(c, |p| {
            (p.thrustLinearization, p.dyn_idle_min_rpm, p.throttle_boost) = (40, 30, 0);
            (p.vbat_sag_compensation, p.motor_output_limit) = (80, 90);
            (p.pidSumLimit, p.pidSumLimitYaw) = (300, 200);
        });
    });
}

#[test]
fn rpm_limit() {
    compare("Drehzahlgrenze", |c| {
        let m = mixer(c);
        (m.rpm_limit, m.rpm_limit_value) = (1, 18_000);
        (m.rpm_limit_p, m.rpm_limit_i, m.rpm_limit_d) = (25, 10, 8);
    });
}

#[test]
fn launch_control_pitch_only() {
    compare("Startkontrolle", |c| {
        profiles(c, |p| p.launchControlMode = 1)
    });
}

#[test]
fn hexa_and_3d() {
    compare("Hexa", |c| mixer(c).mixerMode = 10); // MIXER_HEX6X
    compare("3D", |c| {
        c.get_mut::<bf_config::gen_pg::FeatureConfig>()
            .enabledFeatures |= feature::F3D;
    });
}

#[test]
fn filters_update_at_most_every_5_ms() {
    let mut rig = Rig::new(|_| {});
    rig.sh.arming_flags = arming::ARMED;
    let mut last = None;
    for tick in 0..2000u32 {
        rig.now_us = rig.now_us.wrapping_add(125);
        rig.sh.rc_command[THROTTLE] = (tick % 100) as f32 / 100.0;
        let before = rig.filter_updates;
        rig.step("5 ms");
        if rig.filter_updates != before {
            assert!(last.is_none_or(|t: u32| rig.now_us - t >= 5000));
            last = Some(rig.now_us);
        }
    }
    assert!(rig.filter_updates > 40);
}

#[test]
fn running_saturated_and_stop() {
    let mut rig = Rig::new(|_| {});
    assert!(!rig.mixer.motors_running(&rig.sh));
    rig.sh.arming_flags = arming::ARMED;
    assert!(rig.mixer.motors_running(&rig.sh));
    rig.sh.arming_flags = 0;
    let disarm = rig.mixer.rt.ends.disarm;
    let last = rig.mixer.rt.motor_count - 1;
    rig.mixer.motor_disarmed[last + 1] = 0.5; // gehört zu keinem Motor
    assert!(!rig.mixer.motors_running(&rig.sh));
    rig.mixer.motor_disarmed[last] = 0.5;
    assert!(rig.mixer.motors_running(&rig.sh));

    // SAFETY: `bool areMotorsSaturated(void)`
    let c = unsafe { rig.fc.func::<extern "C" fn() -> bool>("areMotorsSaturated") };
    for (motor, value) in [(0, 1999.9), (0, 2000.0), (last, 2047.0), (last + 1, 2047.0)] {
        rig.mixer.motor = [48.0; 8];
        rig.mixer.motor[motor] = value;
        rig.fc.write("motor", rig.mixer.motor);
        let expected = value >= 2000.0 && motor <= last;
        assert_eq!(c(), expected);
        assert_eq!(rig.mixer.motors_saturated(rig.mixer.maxthrottle), expected);
    }

    rig.mixer.stop();
    assert_eq!(rig.mixer.motor[..=last], vec![disarm; last + 1]);
}

/// MOTOR_STOP hält die Motoren unter `mincheck` an, ausser der Flugregler gibt selbst Gas.
#[test]
fn motor_stop_modes() {
    let mut rig = Rig::new(|c| {
        c.get_mut::<bf_config::gen_pg::FeatureConfig>()
            .enabledFeatures |= feature::MOTOR_STOP;
    });
    rig.sh.arming_flags = arming::ARMED;
    rig.sh.rc_data[THROTTLE] = -1.0;
    let ends = rig.mixer.rt.ends;
    for (flight_mode, stopped) in [
        (0, true),
        (mode::ANGLE, true),
        (mode::GPS_RESCUE, false),
        (mode::ALT_HOLD, false),
        (mode::POS_HOLD, false),
        (mode::LAUNCH, false),
    ] {
        rig.sh.flight_mode = flight_mode;
        rig.now_us += 125;
        rig.step_rust();
        assert_eq!(
            rig.mixer.motor[0],
            if stopped { ends.disarm } else { ends.low },
            "Modus {flight_mode:#x}"
        );
    }
    // Schwelle: genau `mincheck` läuft, knapp darunter steht
    rig.sh.flight_mode = 0;
    let mincheck = rc_us_to_norm(f32::from(rig.cfg.get::<RxConfig>().mincheck));
    for (stick, stopped) in [(mincheck, false), (mincheck - 0.001, true)] {
        rig.sh.rc_data[THROTTLE] = stick;
        rig.now_us += 125;
        rig.step("mincheck");
        assert_eq!(rig.mixer.motor[0] == ends.disarm, stopped, "Gas {stick}");
    }
}
