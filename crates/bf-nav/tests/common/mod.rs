// SPDX-License-Identifier: GPL-3.0-or-later
//! Eine Lage mit allen Messwerten, für C und Rust gleich.
#![allow(dead_code)]

use bf_common::vector::{Matrix33, Vector3};
use bf_config::pg::Config;
use bf_flight::shared::Shared;
use bf_io::data::{sensors, state_flag, GpsData};
use bf_nav::input::{
    linear_accel_enu, BaroInput, Estimate, FlowInput, GpsInput, NavInputs, RangeInput, Sample,
};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// Ganzzahl von `lo` bis `hi`, beide eingeschlossen.
pub fn pick(rng: &mut Rng, lo: i32, hi: i32) -> i32 {
    lo.wrapping_add((rng.next_u32() % (hi.wrapping_sub(lo) as u32 + 1)) as i32)
}

/// Aufbau wie `bfNav_t` in bf-oracle-fc/shim/nav.c.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Raw {
    pub acc: [f32; 3],
    pub acc_1g_rec: f32,
    pub r_mat: [f32; 9],
    pub lat: i32,
    pub lon: i32,
    pub alt_cm: i32,
    pub h_acc: u32,
    pub v_acc: u32,
    pub s_acc: u32,
    pub baro_cm: f32,
    pub baro_time: u32,
    pub baro_interval: i32,
    pub range_cm: i32,
    pub range_time: u32,
    pub range_interval: i32,
    /// Letzte gültige Antwort in ms; ab 500 ms gilt der Sensor als ausgefallen
    pub range_valid_ms: u32,
    /// Ab 100 ms gilt der Sensor als ausgefallen
    pub flow_time: u32,
    pub flow_delay_ms: u32,
    pub flow_gyro_delay: u32,
    pub flow_rates: [f32; 2],
    /// Maske aus `bf_io::data::sensors`
    pub sensors: u32,
    /// cm/s nach Norden, Osten, unten
    pub velocity: [i16; 3],
    pub attitude: [i16; 3],
    pub flow_quality: i16,
    pub flow_valid: [u8; 2],
    /// `state_flag::GPS_FIX | …`
    pub state_flags: u8,
    pub arming_flags: u8,
    pub num_sat: u8,
    pub _pad: u8,
    pub flight_mode: u16,
    pub _pad2: u16,
}

/// `raw` nach Belieben ändern, dann [`Scene::write_c`] und die Rust-Seite aus [`Scene::inputs`] und [`Scene::shared`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene {
    pub now_us: u32,
    pub raw: Raw,
    pub gps_stamp: u16,
    pub gps_hz: f32,
    pub cos_lat: f32,
    pub gps: GpsData,
}

impl Scene {
    /// Waagrecht, ruhig, 1 g, alle Sensoren da und gesund, GPS mit Fix, entschärft.
    pub fn new(now_us: u32) -> Self {
        Self {
            now_us,
            raw: Raw {
                acc: [0.0, 0.0, 2048.0],
                acc_1g_rec: 1.0 / 2048.0,
                r_mat: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                lat: 473_000_000,
                lon: 85_000_000,
                alt_cm: 45_000,
                h_acc: 800,
                v_acc: 1200,
                s_acc: 200,
                baro_time: now_us,
                baro_interval: 40_000,
                range_cm: 12,
                range_time: now_us,
                range_interval: 20_000,
                range_valid_ms: now_us / 1000,
                flow_time: now_us,
                flow_delay_ms: 20,
                flow_gyro_delay: 30_000,
                flow_quality: 90,
                flow_valid: [1, 1],
                sensors: sensors::GYRO
                    | sensors::ACC
                    | sensors::BARO
                    | sensors::GPS
                    | sensors::RANGEFINDER
                    | sensors::OPTICALFLOW,
                state_flags: state_flag::GPS_FIX | state_flag::GPS_FIX_EVER,
                num_sat: 14,
                ..Raw::default()
            },
            gps_stamp: 1,
            gps_hz: 10.0,
            cos_lat: 0.678,
            gps: GpsData::default(),
        }
    }

    /// Lage in 0,1 Grad mit passender Drehmatrix (Körper nach Nord-West-oben).
    pub fn set_attitude(&mut self, roll: i16, pitch: i16, yaw: i16) {
        self.raw.attitude = [roll, pitch, yaw];
        let rad = |d: i16| f32::from(d) * 0.1 * core::f32::consts::PI / 180.0;
        let m = Matrix33::from_angles(rad(roll), rad(pitch), -rad(yaw));
        for (i, slot) in self.raw.r_mat.iter_mut().enumerate() {
            *slot = m.m[i / 3][i % 3];
        }
    }

    /// Neue GPS-Lösung: Nummer weiterzählen.
    pub fn new_gps(&mut self) {
        self.gps_stamp = self.gps_stamp.wrapping_add(1);
    }

    pub fn has(&self, sensor: u32) -> bool {
        self.raw.sensors & sensor != 0
    }

    pub fn gps_fix(&self) -> bool {
        self.has(sensors::GPS) && self.raw.state_flags & state_flag::GPS_FIX != 0
    }

    /// Setzt Uhr und Messwerte in C.
    pub fn write_c(&self, fc: &Fc) {
        fc.set_time(u64::from(self.now_us));
        fc.write::<u16>("gps.c:currentGpsStamp", self.gps_stamp);
        fc.write::<f32>("gps.c:gpsDataFrequencyHz", self.gps_hz);
        fc.write::<f32>("gps.c:GPS_cosLat", self.cos_lat);
        // SAFETY: Signaturen aus shim/nav.c.
        unsafe {
            assert_eq!(
                fc.func::<extern "C" fn() -> u32>("bf_nav_size")() as usize,
                size_of::<Raw>()
            );
            fc.func::<extern "C" fn(*const Raw)>("bf_nav_apply")(&self.raw);
        }
    }

    /// Überträgt die Felder von `raw` in die GPS-Lösung, vor [`Scene::inputs`] aufrufen.
    pub fn sync(&mut self) {
        let r = &self.raw;
        self.gps.lat = r.lat;
        self.gps.lon = r.lon;
        self.gps.alt_cm = r.alt_cm;
        self.gps.h_acc = r.h_acc;
        self.gps.v_acc = r.v_acc;
        self.gps.s_acc = r.s_acc;
        self.gps.velocity = r.velocity;
        self.gps.num_sat = r.num_sat;
    }

    pub fn accel(&self) -> Vector3 {
        let v = |a: [f32; 3]| Vector3 {
            x: a[0],
            y: a[1],
            z: a[2],
        };
        let r = &self.raw.r_mat;
        let m = Matrix33 {
            m: [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]],
        };
        linear_accel_enu(&v(self.raw.acc), self.raw.acc_1g_rec, &m)
    }

    /// Dieselben Messwerte für Rust. Vorher [`Scene::sync`].
    pub fn inputs(&self) -> NavInputs<'_> {
        let r = &self.raw;
        let range_ok = (self.now_us / 1000).wrapping_sub(r.range_valid_ms) < 500;
        let flow_ok = (self.now_us.wrapping_sub(r.flow_time) as i32) < 100_000;
        NavInputs {
            now_us: self.now_us,
            accel: self.accel(),
            gps: self.gps_fix().then_some(GpsInput {
                data: &self.gps,
                stamp: self.gps_stamp,
                frequency_hz: self.gps_hz,
                cos_lat: self.cos_lat,
            }),
            baro: self.has(sensors::BARO).then_some(BaroInput {
                altitude_cm: r.baro_cm,
                sample: Sample {
                    time_us: r.baro_time,
                    interval_us: r.baro_interval,
                },
            }),
            range: (self.has(sensors::RANGEFINDER) && range_ok).then_some(RangeInput {
                altitude_cm: r.range_cm,
                sample: Sample {
                    time_us: r.range_time,
                    interval_us: r.range_interval,
                },
            }),
            flow: (self.has(sensors::OPTICALFLOW) && flow_ok).then_some(FlowInput {
                quality: r.flow_quality,
                rates: r.flow_rates,
                valid: r.flow_valid.map(|v| v != 0),
                time_us: r.flow_time,
                delay_ms: r.flow_delay_ms,
                gyro_delay_us: r.flow_gyro_delay,
            }),
        }
    }

    /// Flags, Betriebsart, Sensoren und Lage in `Shared`.
    pub fn shared(&self) -> Shared {
        let mut sh = Shared::new();
        self.write_shared(&mut sh);
        sh
    }

    pub fn write_shared(&self, sh: &mut Shared) {
        sh.sensors = self.raw.sensors;
        sh.arming_flags = self.raw.arming_flags;
        sh.flight_mode = self.raw.flight_mode;
        sh.attitude = self.raw.attitude;
    }
}

/// Ein simulierter Flug: Der Kopter bewegt sich ruckfrei, jeder Sensor meldet in seinem Takt mit Rauschen.
/// Nach `step` stimmen `scene`, C und Rust überein, sobald `scene.write_c(&fc)` gerufen wurde.
pub struct Flight {
    pub scene: Scene,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub target_velocity: [f32; 3],
    pub baro_drift: f32,
}

impl Flight {
    pub fn new(now_us: u32) -> Self {
        Self {
            scene: Scene::new(now_us),
            position: [0.0; 3],
            velocity: [0.0; 3],
            target_velocity: [0.0; 3],
            baro_drift: 0.0,
        }
    }

    /// 10 ms weiter. Osten, Norden, oben in cm; unter 0 geht es nicht.
    pub fn step(&mut self, rng: &mut Rng) {
        const DT: f32 = 0.01;
        let s = &mut self.scene;
        s.now_us = s.now_us.wrapping_add(10_000);
        let mut accel = [0.0f32; 3];
        for ((p, v), (t, a)) in self
            .position
            .iter_mut()
            .zip(&mut self.velocity)
            .zip(self.target_velocity.iter().zip(&mut accel))
        {
            *a = (t - *v).clamp(-600.0, 600.0);
            *v += *a * DT;
            *p += *v * DT;
        }
        if self.position[2] < 0.0 {
            self.position[2] = 0.0;
            self.velocity[2] = 0.0;
        }
        self.baro_drift += rng.f32_range(-1.0, 1.1) * 0.2;
        let r = &mut s.raw;
        // Körper waagrecht nach Norden, wenn der Test die Lage nicht setzt: x Nord, y West, z oben
        let g = 2048.0 / 980.665;
        let noise = |rng: &mut Rng, n: f32| rng.f32_range(-n, n);
        r.acc = [
            accel[1] * g + noise(rng, 20.0),
            -accel[0] * g + noise(rng, 20.0),
            2048.0 + accel[2] * g + noise(rng, 20.0),
        ];
        let tick = s.now_us / 10_000;
        if tick.is_multiple_of(10) {
            s.gps_stamp = s.gps_stamp.wrapping_add(1);
            let r = &mut s.raw;
            r.lat = 473_000_000 + (self.position[1] / 1.113_195) as i32;
            r.lon = 85_000_000 + (self.position[0] / 1.113_195 / s.cos_lat) as i32;
            r.alt_cm = 45_000 + (self.position[2] + noise(rng, 80.0)) as i32;
            r.velocity = [
                (self.velocity[1] + noise(rng, 15.0)) as i16,
                (self.velocity[0] + noise(rng, 15.0)) as i16,
                (-self.velocity[2] + noise(rng, 15.0)) as i16,
            ];
        }
        let r = &mut s.raw;
        if tick.is_multiple_of(4) {
            r.baro_cm = self.position[2] + self.baro_drift + noise(rng, 15.0);
            r.baro_time = s.now_us;
        }
        if tick.is_multiple_of(2) {
            let h = self.position[2] + 8.0 + noise(rng, 1.5);
            r.range_cm = if h > 800.0 { -1 } else { h as i32 };
            r.range_time = s.now_us;
            r.range_valid_ms = s.now_us / 1000;
            r.flow_time = s.now_us;
            let d = h.max(10.0);
            r.flow_rates = [
                -self.velocity[0] / d + noise(rng, 0.05),
                self.velocity[1] / d + noise(rng, 0.05),
            ];
        }
        s.sync();
    }
}

/// `estimate` aus position_estimator.c.
pub fn c_estimate(fc: &Fc) -> Estimate {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct C {
        position: [f32; 3],
        velocity: [f32; 3],
        acceleration: [f32; 3],
        trust_xy: f32,
        trust_z: f32,
        valid_xy: u8,
        valid_z: u8,
    }
    let c = fc.read::<C>("position_estimator.c:estimate");
    Estimate {
        position: c.position,
        velocity: c.velocity,
        acceleration: c.acceleration,
        trust_xy: c.trust_xy,
        trust_z: c.trust_z,
        valid_xy: c.valid_xy != 0,
        valid_z: c.valid_z != 0,
    }
}

/// Gleich bis aufs Bit (auch −0,0 und 0,0 werden unterschieden).
pub fn assert_bits(c: &[f32], rust: &[f32], what: &str) {
    assert_eq!(c.len(), rust.len(), "{what}");
    for (i, (a, b)) in c.iter().zip(rust).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "{what}[{i}]: C {a}, Rust {b}");
    }
}

pub fn assert_estimate(c: &Estimate, rust: &Estimate, what: &str) {
    assert_bits(&c.position, &rust.position, &format!("{what}: Position"));
    assert_bits(&c.velocity, &rust.velocity, &format!("{what}: Geschw."));
    assert_bits(
        &c.acceleration,
        &rust.acceleration,
        &format!("{what}: Beschl."),
    );
    assert_bits(
        &[c.trust_xy, c.trust_z],
        &[rust.trust_xy, rust.trust_z],
        &format!("{what}: Vertrauen"),
    );
    assert_eq!(
        (c.valid_xy, c.valid_z),
        (rust.valid_xy, rust.valid_z),
        "{what}: gültig"
    );
}

/// C mit allen Funktionen, gestartet mit `cfg`, danach `positionInit`, `autopilotInit`, `altHoldInit`,
/// `posHoldInit` und `gpsRescueInit` mit dieser Konfiguration.
pub fn boot(cfg: &Config) -> Fc {
    let fc = Fc::full();
    fc.boot(cfg);
    for init in [
        "positionInit",
        "autopilotInit",
        "altHoldInit",
        "posHoldInit",
        "gpsRescueInit",
    ] {
        fc.call(init);
    }
    fc
}

/// Abstand der Aufrufe des laufenden Tasks, den `autopilotTaskIntervalUs` misst.
pub fn set_interval(fc: &Fc, us: i32) {
    // SAFETY: Signatur aus shim/nav.c.
    unsafe { fc.func::<extern "C" fn(i32)>("bf_nav_interval")(us) }
}

/// Setzt `estimate` in position_estimator.c und die Höhe für den Regler in position.c wie `positionUpdate`.
pub fn set_c_estimate(fc: &Fc, e: &Estimate) {
    let mut f = [0.0f32; 11];
    f[0..3].copy_from_slice(&e.position);
    f[3..6].copy_from_slice(&e.velocity);
    f[6..9].copy_from_slice(&e.acceleration);
    f[9] = e.trust_xy;
    f[10] = e.trust_z;
    fc.write(
        "position_estimator.c:estimate",
        (f, [e.valid_xy, e.valid_z]),
    );
    fc.write("position.c:controlAltitudeCm", e.position[2]);
    fc.write("position.c:controlAltitudeDerivative", e.velocity[2]);
    fc.write("position.c:controlAltitudeAcceleration", e.acceleration[2]);
}

/// Knüppel und ihre Auswertung: `rcData`, `rcCommand`, `getSetpointRate`, `getRcDeflectionAbs`, `getMaxRcRate`,
/// dazu Lage, Flags, Betriebsart, Schalter, Sensoren und `failsafeIsActive` aus `sh` nach C.
/// Nach [`Scene::write_c`] rufen, sonst überschreibt dieses Lage und Flags.
pub fn shared_to_c(fc: &Fc, sh: &Shared) {
    fc.write("rcData", sh.rc_data);
    fc.write("rcCommand", sh.rc_command);
    fc.write("rc.c:setpointRate", sh.setpoint);
    fc.write("rawSetpoint", sh.setpoint);
    fc.write("rc.c:rcDeflectionAbs", sh.rc_deflection_abs);
    fc.write("rc.c:maxRcRate", sh.max_rc_rate);
    fc.write("attitude", sh.attitude);
    fc.write("armingFlags", sh.arming_flags);
    fc.write("runtime_config.c:armingDisableFlags", sh.arming_disabled);
    fc.write("flightModeFlags", sh.flight_mode);
    fc.write("rcModeActivationMask", sh.boxes.0);
    fc.write("rx.c:rxSignalReceived", sh.rx_receiving);
    fc.write("feature.c:runtimeFeatureMask", sh.features);
    set_failsafe(fc, sh.failsafe_active, 0);
}

/// `phase`: `failsafePhase_e`, 2 = Landung.
pub fn set_failsafe(fc: &Fc, active: bool, phase: u8) {
    let base = fc.addr("failsafe.c:failsafeState").cast::<u8>();
    // SAFETY: Aufbau aus flight/failsafe.h: `active` an 3, `phase` nach acht `uint32_t` an 36.
    unsafe {
        *base.add(3) = u8::from(active);
        *base.add(36) = phase;
    }
}

/// `imuIsHeadingValid()`
pub fn set_heading_valid(fc: &Fc, ok: bool) {
    fc.write("compassHasBeenCalibrated", false);
    fc.write("canUseGPSHeading", ok);
}

/// `rescueState` aus gps_rescue_multirotor.c, Aufbau wie `rescueState_s`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CRescue {
    pub phase: u8,
    pub failure: u8,
    pub sensor: CRescueSensor,
    pub intent: CRescueIntent,
    pub is_available: u8,
    pub is_ok: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CRescueSensor {
    pub gps_healthy: u8,
    pub heading_ok: u8,
    pub new_gps_data: u8,
    pub xy_available: u8,
    pub heading_deg: f32,
    pub error_angle_deg: f32,
    pub distance_cm: f32,
    pub speed_cm_s: f32,
    pub velocity: [f32; 2],
    pub position: [f32; 2],
    pub altitude_cm: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CRescueIntent {
    pub max_altitude_cm: f32,
    pub return_altitude_cm: f32,
    pub target_altitude_cm: f32,
    pub target_altitude_vel: f32,
    pub descent_distance_cm: f32,
    pub seconds_failing: i8,
    pub landing_altitude_cm: f32,
    pub yaw_attenuator: f32,
    pub target_heading_deg: f32,
    pub xy_start_ramp_gain: f32,
    pub xy_start_ramp: f32,
    pub target_speed: f32,
    pub target_velocity: [f32; 2],
    pub initial_climb_cm: f32,
}

pub fn c_rescue(fc: &Fc) -> CRescue {
    fc.read("rescueState")
}

/// Setzt, was GPS Rescue zusätzlich liest. `gps_healthy`: gpsIsHealthy(), `crash`: crashRecoveryModeActive().
pub fn set_rescue_inputs(fc: &Fc, gps_healthy: bool, crash: bool) {
    // SAFETY: Aufbau aus shim/nav.c.
    unsafe {
        fc.func::<extern "C" fn(bool, bool)>("bf_nav_rescue")(gps_healthy, crash);
    }
}
