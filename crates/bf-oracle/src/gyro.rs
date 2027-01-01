// SPDX-License-Identifier: GPL-3.0-or-later
//! Gyro-Kette des C-Originals für Vergleichstests: Lage, SDFT, dynamischer Notch, RPM-Filter, `gyro.c`.
//!
//! Der C-Zustand ist global. Jeder Test hält während seiner Laufzeit ein `Lock`.

/// C: src/main/common/vector.h, `vector3_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// C: src/main/common/vector.h, `vector2_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

/// C: src/main/common/vector.h, `matrix33_t`, `m[Zeile][Spalte]`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Matrix33 {
    pub m: [[f32; 3]; 3],
}

/// C: src/main/common/maths.h, `fp_angles_t`: Rollen, Nicken, Gieren in rad
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angles {
    pub roll: f32,
    pub pitch: f32,
    pub yaw: f32,
}

/// C: src/main/common/sdft.h, `sdft_t`
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Sdft {
    pub idx: i32,
    pub start_bin: i32,
    pub end_bin: i32,
    pub batch_size: i32,
    pub num_batches: i32,
    pub samples: [f32; 72],
    /// Realteil, Imaginärteil
    pub data: [[f32; 2]; 36],
}

/// C: src/main/pg/dyn_notch.h, `dynNotchConfig_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DynNotchConfig {
    pub min_hz: u16,
    pub max_hz: u16,
    pub q: u16,
    pub count: u8,
}

/// C: src/main/pg/rpm_filter.h, `rpmFilterConfig_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RpmFilterConfig {
    pub harmonics: u8,
    pub weights: [u8; 3],
    pub min_hz: u8,
    pub fade_range_hz: u16,
    pub q: u16,
    pub lpf_hz: u16,
}

/// C: src/main/sensors/gyro.h, `gyroConfig_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GyroConfig {
    pub movement_calibration_threshold: u8,
    pub hardware_lpf: u8,
    pub high_fsr: u8,
    pub lpf1_static_hz: u16,
    pub lpf2_static_hz: u16,
    pub soft_notch_hz_1: u16,
    pub soft_notch_cutoff_1: u16,
    pub soft_notch_hz_2: u16,
    pub soft_notch_cutoff_2: u16,
    pub offset_yaw: i16,
    pub check_overflow: u8,
    pub lpf1_type: u8,
    pub lpf2_type: u8,
    pub yaw_spin_recovery: u8,
    pub yaw_spin_threshold: i16,
    pub calibration_duration: u16,
    pub lpf1_dyn_min_hz: u16,
    pub lpf1_dyn_max_hz: u16,
    pub filter_debug_axis: u8,
    pub gyros_detected: u8,
    pub lpf1_dyn_expo: u8,
    pub simplified_gyro_filter: u8,
    pub simplified_gyro_filter_multiplier: u8,
    pub enabled_bitmask: u8,
}

extern "C" {
    fn bf_lock();
    fn bf_unlock();

    // common/vector.h
    pub fn vector3Norm(v: *const Vector3) -> f32;
    pub fn vector3Normalize(result: *mut Vector3, v: *const Vector3) -> *mut Vector3;
    pub fn vector3Cross(r: *mut Vector3, a: *const Vector3, b: *const Vector3) -> *mut Vector3;
    pub fn vector3Dot(a: *const Vector3, b: *const Vector3) -> f32;
    pub fn vector2Normalize(result: *mut Vector2, v: *const Vector2) -> *mut Vector2;
    pub fn vector2Rotate(result: *mut Vector2, v: *const Vector2, angle: f32) -> *mut Vector2;
    pub fn vector2Angle(a: *const Vector2, b: *const Vector2) -> f32;
    pub fn matrixVectorMul(r: *mut Vector3, m: *const Matrix33, v: *const Vector3) -> *mut Vector3;
    pub fn matrixTrnVectorMul(
        r: *mut Vector3,
        m: *const Matrix33,
        v: *const Vector3,
    ) -> *mut Vector3;
    pub fn buildRotationMatrix(result: *mut Matrix33, rpy: *const Angles) -> *mut Matrix33;
    pub fn applyRotationMatrix(v: *mut Vector3, rot: *const Matrix33) -> *mut Vector3;
    pub fn yawToRotationMatrixZ(result: *mut Matrix33, yaw: f32) -> *mut Matrix33;

    // common/sensor_alignment.h; Winkel als [roll, pitch, yaw] in Zehntelgrad
    pub fn buildRotationMatrixFromAngles(rm: *mut Matrix33, rpy: *const [i16; 3]);
    pub fn buildAlignmentFromStandardAlignment(rpy: *mut [i16; 3], align: u8);

    // sensors/boardalignment.h; vorher bf_board_align aufrufen
    pub fn alignSensorViaMatrix(dest: *mut Vector3, rot: *mut Matrix33);
    pub fn alignSensorViaRotation(dest: *mut Vector3, align: u8);
    /// Setzt die Boardausrichtung [roll, pitch, yaw] in Grad, auch zurück auf 0.
    pub fn bf_board_align(deg: *const [i32; 3]);

    // common/sdft.h
    pub fn sdftInit(sdft: *mut Sdft, start_bin: i32, end_bin: i32, num_batches: i32);
    pub fn sdftPush(sdft: *mut Sdft, sample: f32);
    pub fn sdftPushBatch(sdft: *mut Sdft, sample: f32, batch_idx: i32);
    pub fn sdftMagSq(sdft: *const Sdft, output: *mut f32);
    pub fn sdftMagnitude(sdft: *const Sdft, output: *mut f32);
    pub fn sdftWinSq(sdft: *const Sdft, output: *mut f32);
    pub fn sdftWindow(sdft: *const Sdft, output: *mut f32);
    pub fn bf_sdft_size() -> u32;

    // flight/dyn_notch_filter.h
    pub fn dynNotchInit(config: *const DynNotchConfig, looptime_us: u32);
    pub fn dynNotchPush(axis: i32, sample: f32);
    pub fn dynNotchUpdate();
    pub fn dynNotchFilter(axis: i32, value: f32) -> f32;
    pub fn isDynNotchActive() -> bool;
    pub fn getMaxFFT() -> i32;
    pub fn resetMaxFFT();
    /// Gasstellung in Prozent für `getMaxFFT`
    pub fn bf_throttle_set(percent: u8);

    // flight/rpm_filter.h
    pub fn rpmFilterInit(config: *const RpmFilterConfig, looptime_us: u32);
    pub fn rpmFilterRun(input: *mut [f32; 3]);
    /// `hz` zeigt auf `count` Drehfrequenzen; `cycle_mult` ersetzt `schedulerGetCycleTimeMultiplier`.
    pub fn bf_motors_set(telemetry: bool, count: i32, hz: *const f32, cycle_mult: f32);

    // sensors/gyro.c mit virtuellem Gyro (Skalierung 2000/32768)
    pub fn bf_gyro_defaults(gc: *mut GyroConfig, dn: *mut DynNotchConfig, rc: *mut RpmFilterConfig);
    /// Erkennen, Filter einrichten, Kalibrierung starten.
    pub fn bf_gyro_init(
        gc: *const GyroConfig,
        dn: *const DynNotchConfig,
        rc: *const RpmFilterConfig,
        align: u8,
        custom_align: *const [i16; 3],
        board_align: *const [i32; 3],
        sample_looptime: u32,
        pid_denom: u32,
        overflow_protection: bool,
        max_yaw_rate: i32,
    ) -> bool;
    /// `gyroUpdate` mit Rohwerten; liefert, ob die Kalibrierung fertig ist.
    pub fn bf_gyro_sample(x: i16, y: i16, z: i16) -> bool;
    /// `gyroFiltering`, danach gyroADC, gyroADCf, gyroGetFilteredDownsampled, Überlauf, Gierspin.
    pub fn bf_gyro_filter(
        now_us: u32,
        adc: *mut [f32; 3],
        filtered: *mut [f32; 3],
        downsampled: *mut [f32; 3],
        overflow: *mut bool,
        spin: *mut bool,
    );
    pub fn bf_gyro_zero(zero: *mut [f32; 3]);
    pub fn gyroStartCalibration(first_arming: bool);
    pub fn dynLpfGyroUpdate(throttle: f32);
    /// Aus flight/pid.c
    pub fn dynLpfCutoffFreq(throttle: f32, min: u16, max: u16, expo: u8) -> f32;

    // sensors/acceleration.c mit virtuellem Sensor; benutzt dieselbe Boardausrichtung wie das Gyro
    pub fn bf_acc_init(
        lpf_hz: u16,
        sample_rate_hz: u16,
        acc_1g: u16,
        align: u8,
        custom_align: *const [i16; 3],
        board_align: *const [i32; 3],
        zero: *const [i16; 3],
        trims: *const [i16; 2],
    );
    pub fn bf_acc_update(
        x: i16,
        y: i16,
        z: i16,
        adc: *mut [f32; 3],
        jerk: *mut [f32; 3],
        magnitude: *mut f32,
        jerk_magnitude: *mut f32,
    );
    /// Nullpunkte, Trimmung, `calibrationCompleted`; Rückgabe: Anzahl Speicheraufrufe seit `bf_acc_init`.
    pub fn bf_acc_config(zero: *mut [i16; 3], trims: *mut [i16; 2], calibrated: *mut i16) -> i32;
    /// Kalibrierung im Flug: `enable` = FEATURE_INFLIGHT_ACC_CAL, `cycles` = InflightcalibratingA (50 startet),
    /// `save` = AccInflightCalibrationSavetoEEProm.
    pub fn bf_acc_inflight(enable: bool, cycles: u16, save: bool);
    pub fn accStartCalibration();
    pub fn accIsCalibrationComplete() -> bool;
}

/// Exklusiver Zugriff auf den globalen C-Zustand.
pub struct Lock(());

impl Lock {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        // SAFETY: einfacher Mutex im Bindeglied; freigegeben in `drop`.
        unsafe { bf_lock() };
        Lock(())
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: gesperrt in `new` durch denselben Thread.
        unsafe { bf_unlock() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdft_layout_matches() {
        // SAFETY: liest nur eine Grösse.
        assert_eq!(
            unsafe { bf_sdft_size() } as usize,
            core::mem::size_of::<Sdft>()
        );
    }

    #[test]
    fn gyro_chain_runs() {
        let _lock = Lock::new();
        let (mut gc, mut dn, mut rc) = Default::default();
        let (mut adc, mut out, mut down) = ([0.0; 3], [0.0; 3], [0.0; 3]);
        let (mut overflow, mut spin) = (false, false);
        let hz = [200.0, 210.0, 220.0, 230.0];
        // SAFETY: alle Zeiger zeigen auf lebende Werte; `Lock` verhindert gleichzeitige Nutzung.
        unsafe {
            bf_gyro_defaults(&mut gc, &mut dn, &mut rc);
            assert_eq!(
                (gc.lpf1_dyn_max_hz, gc.yaw_spin_threshold, dn.count, rc.q),
                (500, 1950, 3, 500)
            );
            bf_motors_set(true, 4, hz.as_ptr(), 1.0);
            assert!(bf_gyro_init(
                &gc, &dn, &rc, 2, &[0; 3], &[0; 3], 125, 2, true, 1998
            ));
            let mut n = 1;
            while !bf_gyro_sample(5, 6, 7) {
                n += 1;
            }
            assert_eq!(n, 10000); // 1,25 s bei 125 us
            for i in 0..4000u32 {
                bf_gyro_sample(1005, 6, 7);
                bf_gyro_sample(1005, 6, 7);
                bf_gyro_filter(
                    i * 250,
                    &mut adc,
                    &mut out,
                    &mut down,
                    &mut overflow,
                    &mut spin,
                );
            }
        }
        // CW90: x' = y, y' = -x
        let rate = 1000.0 * 2000.0 / 32768.0;
        assert_eq!(adc[0], 0.0);
        assert!(
            (adc[1] + rate).abs() < 1e-3
                && (out[1] + rate).abs() < 0.1
                && (down[1] + rate).abs() < 0.1
        );
        assert!(!overflow && !spin);
    }

    #[test]
    fn acc_chain_runs() {
        let _lock = Lock::new();
        let (mut adc, mut jerk) = ([0.0; 3], [0.0; 3]);
        let (mut mag, mut jerk_mag) = (0.0, 0.0);
        let (mut zero, mut trims, mut done) = ([0i16; 3], [0i16; 2], 0i16);
        // SAFETY: alle Zeiger zeigen auf lebende Werte; `Lock` verhindert gleichzeitige Nutzung.
        unsafe {
            bf_acc_init(0, 1000, 2048, 1, &[0; 3], &[0; 3], &[0; 3], &[7, 8]);
            bf_acc_update(10, 20, 2048, &mut adc, &mut jerk, &mut mag, &mut jerk_mag);
            assert_eq!((adc, jerk), ([10.0, 20.0, 2048.0], [1e4, 2e4, 2.048e6]));
            assert!((mag - 1.0).abs() < 1e-3);
            accStartCalibration();
            let mut n = 0;
            while !accIsCalibrationComplete() {
                bf_acc_update(10, 20, 2058, &mut adc, &mut jerk, &mut mag, &mut jerk_mag);
                n += 1;
            }
            let saves = bf_acc_config(&mut zero, &mut trims, &mut done);
            assert_eq!(
                (n, saves, zero, trims, done),
                (400, 1, [10, 20, 10], [0, 0], 1)
            );
        }
    }

    /// Bindet jede deklarierte C-Funktion ein; fehlt eine, scheitert schon das Linken.
    #[test]
    fn every_symbol_links() {
        let all = [
            vector3Norm as *const () as usize,
            vector3Normalize as *const () as usize,
            vector3Cross as *const () as usize,
            vector3Dot as *const () as usize,
            vector2Normalize as *const () as usize,
            vector2Rotate as *const () as usize,
            vector2Angle as *const () as usize,
            matrixVectorMul as *const () as usize,
            matrixTrnVectorMul as *const () as usize,
            buildRotationMatrix as *const () as usize,
            applyRotationMatrix as *const () as usize,
            yawToRotationMatrixZ as *const () as usize,
            buildRotationMatrixFromAngles as *const () as usize,
            buildAlignmentFromStandardAlignment as *const () as usize,
            alignSensorViaMatrix as *const () as usize,
            alignSensorViaRotation as *const () as usize,
            bf_board_align as *const () as usize,
            sdftInit as *const () as usize,
            sdftPush as *const () as usize,
            sdftPushBatch as *const () as usize,
            sdftMagSq as *const () as usize,
            sdftMagnitude as *const () as usize,
            sdftWinSq as *const () as usize,
            sdftWindow as *const () as usize,
            bf_sdft_size as *const () as usize,
            dynNotchInit as *const () as usize,
            dynNotchPush as *const () as usize,
            dynNotchUpdate as *const () as usize,
            dynNotchFilter as *const () as usize,
            isDynNotchActive as *const () as usize,
            getMaxFFT as *const () as usize,
            resetMaxFFT as *const () as usize,
            bf_throttle_set as *const () as usize,
            rpmFilterInit as *const () as usize,
            rpmFilterRun as *const () as usize,
            bf_motors_set as *const () as usize,
            bf_gyro_defaults as *const () as usize,
            bf_gyro_init as *const () as usize,
            bf_gyro_sample as *const () as usize,
            bf_gyro_filter as *const () as usize,
            bf_gyro_zero as *const () as usize,
            gyroStartCalibration as *const () as usize,
            dynLpfGyroUpdate as *const () as usize,
            dynLpfCutoffFreq as *const () as usize,
            bf_acc_init as *const () as usize,
            bf_acc_update as *const () as usize,
            bf_acc_config as *const () as usize,
            bf_acc_inflight as *const () as usize,
            accStartCalibration as *const () as usize,
            accIsCalibrationComplete as *const () as usize,
        ];
        assert!(all.iter().all(|&f| f != 0));
    }
}
