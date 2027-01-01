// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/{crc,streambuf,filter,maths,typeconversion}.c

//! C-Original für Vergleichstests. Nur als dev-dependency verwenden.
//!
//! Die Deklarationen bilden die öffentlichen Funktionen der Header
//! `crc.h`, `streambuf.h`, `typeconversion.h`, `filter.h` und
//! `maths.h` ab. `maths.c` wird nur als Abhängigkeit der Filter
//! und des Streambuf mitkompiliert; `exp_approx`, `log_approx`
//! und `pow_approx` stehen in `explog_approx.c` und sind daher
//! hier nicht deklariert.

// Feldnamen der #[repr(C)]-Strukturen behalten die C-Namen.
#![allow(non_snake_case)]

pub mod gyro;
pub mod mock_bus;

use core::ffi::{c_char, c_long, c_ulong, c_void};

/// C: src/main/common/crc.h:42
pub const FNV_PRIME: u32 = 16777619;
/// C: src/main/common/crc.h:43
pub const FNV_OFFSET_BASIS: u32 = 2166136261;
/// C: src/main/common/typeconversion.h:23
pub const FTOA_BUFFER_LENGTH: usize = 11;

/// C: src/main/common/streambuf.h:30
#[repr(C)]
pub struct Sbuf {
    pub ptr: *mut u8,
    pub end: *mut u8,
}

/// C: src/main/common/filter.h:27
/// Opaques `struct filter_s`; nur als Zeiger übergeben.
#[repr(C)]
pub struct Filter {
    _private: [u8; 0],
}

/// C: src/main/common/filter.h:28
pub type FilterApplyFnPtr = unsafe extern "C" fn(*mut Filter, f32) -> f32;

/// C: src/main/common/filter.h:30
#[repr(C)]
pub enum LowpassFilterType {
    Pt1 = 0,
    Svf,
    Pt2,
    Pt3,
}

/// C: src/main/common/filter.h:37
#[repr(C)]
pub struct Pt1Filter {
    pub state: f32,
    pub k: f32,
}

/// C: src/main/common/filter.h:42
#[repr(C)]
pub struct Pt2Filter {
    pub state: f32,
    pub state1: f32,
    pub k: f32,
}

/// C: src/main/common/filter.h:48
#[repr(C)]
pub struct Pt3Filter {
    pub state: f32,
    pub state1: f32,
    pub state2: f32,
    pub k: f32,
}

/// C: src/main/common/filter.h:58
#[repr(C)]
pub struct SvfLowpassFilter {
    pub f: f32,
    pub a1: f32,
    pub a2: f32,
    pub ic1: f32,
    pub ic2: f32,
}

/// C: src/main/common/filter.h:70
#[repr(C)]
pub struct SvfNotchFilter {
    pub a1: f32,
    pub a2q: f32,
    pub fq: f32,
    pub ic1q: f32,
    pub ic2: f32,
}

/// C: src/main/common/filter.h:80
#[repr(C)]
pub struct RpmNotch {
    pub f: f32,
    pub a1: f32,
    pub a2: f32,
    pub wq: f32,
    pub ic1: [f32; 3],
    pub ic2: [f32; 3],
}

/// C: src/main/common/filter.h:89
#[repr(C)]
pub struct PhaseComp {
    pub b0: f32,
    pub b1: f32,
    pub a1: f32,
    pub x1: f32,
    pub y1: f32,
}

/// C: src/main/common/filter.h:94
#[repr(C)]
pub struct SlewFilter {
    pub state: f32,
    pub slewLimit: f32,
    pub threshold: f32,
}

/// C: src/main/common/filter.h:100
#[repr(C)]
pub struct LaggedMovingAverage {
    pub movingWindowIndex: u16,
    pub windowSize: u16,
    pub movingSum: f32,
    pub buf: *mut f32,
    pub primed: bool,
}

/// C: src/main/common/filter.h:108
#[repr(C)]
pub struct SimpleLowpassFilter {
    pub fp: i32,
    pub beta: i32,
    pub fpShift: i32,
}

/// C: src/main/common/filter.h:114
#[repr(C)]
pub struct MeanAccumulator {
    pub accumulator: i32,
    pub count: i32,
}

/// C: src/main/common/maths.h:89
#[repr(C)]
pub struct ScaleRangef {
    pub offset: f32,
    pub scale: f32,
}

/// C: src/main/common/maths.h:96
#[repr(C)]
pub struct Stdev {
    pub m_oldM: f32,
    pub m_newM: f32,
    pub m_oldS: f32,
    pub m_newS: f32,
    pub m_n: i32,
}

unsafe extern "C" {
    /// C: src/main/common/crc.h:25
    pub fn crc16_ccitt(crc: u16, a: u8) -> u16;
    /// C: src/main/common/crc.h:26
    pub fn crc16_ccitt_update(crc: u16, data: *const c_void, length: u32) -> u16;
    /// C: src/main/common/crc.h:28
    pub fn crc16_ccitt_sbuf_append(dst: *mut Sbuf, start: *mut u8);
    /// C: src/main/common/crc.h:30
    pub fn crc8_calc(crc: u8, a: u8, poly: u8) -> u8;
    /// C: src/main/common/crc.h:31
    pub fn crc8_update(crc: u8, data: *const c_void, length: u32, poly: u8) -> u8;
    /// C: src/main/common/crc.h:32
    pub fn crc8_sbuf_append(dst: *mut Sbuf, start: *mut u8, poly: u8);
    /// C: src/main/common/crc.h:39
    pub fn crc8_xor_update(crc: u8, data: *const c_void, length: u32) -> u8;
    /// C: src/main/common/crc.h:40
    pub fn crc8_xor_sbuf_append(dst: *mut Sbuf, start: *mut u8);
    /// C: src/main/common/crc.h:45
    pub fn fnv_update(hash: u32, data: *const c_void, length: u32) -> u32;
}

/// C: src/main/common/crc.h:34, Polynom `0xD5` aus dem Makro `crc8_dvb_s2`.
///
/// # Safety
/// Reiner Wertaufruf; keine Zeiger werden dereferenziert.
pub unsafe fn crc8_dvb_s2(crc: u8, a: u8) -> u8 {
    // SAFETY: `crc8_calc` hat die aus crc.h übernommene Signatur.
    unsafe { crc8_calc(crc, a, 0xD5) }
}

/// C: src/main/common/crc.h:34, Polynom `0xD5` aus dem Makro `crc8_dvb_s2_update`.
///
/// # Safety
/// `data` muss `length` Byte lesbar sein.
pub unsafe fn crc8_dvb_s2_update(crc: u8, data: *const c_void, length: u32) -> u8 {
    // SAFETY: `crc8_update` hat die aus crc.h übernommene Signatur.
    unsafe { crc8_update(crc, data, length, 0xD5) }
}

/// C: src/main/common/crc.h:35, Polynom `0xD5` aus dem Makro `crc8_dvb_s2_sbuf_append`.
///
/// # Safety
/// `dst` und `start` müssen gültige, lesbare Zeiger sein.
pub unsafe fn crc8_dvb_s2_sbuf_append(dst: *mut Sbuf, start: *mut u8) {
    // SAFETY: `crc8_sbuf_append` hat die aus crc.h übernommene Signatur.
    unsafe { crc8_sbuf_append(dst, start, 0xD5) }
}

/// C: src/main/common/crc.h:36, Polynom `0xBA` aus dem Makro `crc8_poly_0xba`.
///
/// # Safety
/// Reiner Wertaufruf; keine Zeiger werden dereferenziert.
pub unsafe fn crc8_poly_0xba(crc: u8, a: u8) -> u8 {
    // SAFETY: `crc8_calc` hat die aus crc.h übernommene Signatur.
    unsafe { crc8_calc(crc, a, 0xBA) }
}

/// C: src/main/common/crc.h:37, Polynom `0xBA` aus dem Makro `crc8_poly_0xba_sbuf_append`.
///
/// # Safety
/// `dst` und `start` müssen gültige, lesbare Zeiger sein.
pub unsafe fn crc8_poly_0xba_sbuf_append(dst: *mut Sbuf, start: *mut u8) {
    // SAFETY: `crc8_sbuf_append` hat die aus crc.h übernommene Signatur.
    unsafe { crc8_sbuf_append(dst, start, 0xBA) }
}

unsafe extern "C" {
    /// C: src/main/common/streambuf.h:34
    pub fn sbufInit(sbuf: *mut Sbuf, ptr: *mut u8, end: *mut u8) -> *mut Sbuf;
    /// C: src/main/common/streambuf.h:36
    pub fn sbufWriteU8(dst: *mut Sbuf, val: u8);
    /// C: src/main/common/streambuf.h:37
    pub fn sbufWriteU16(dst: *mut Sbuf, val: u16);
    /// C: src/main/common/streambuf.h:38
    pub fn sbufWriteU32(dst: *mut Sbuf, val: u32);
    /// C: src/main/common/streambuf.h:39
    pub fn sbufWriteU16BigEndian(dst: *mut Sbuf, val: u16);
    /// C: src/main/common/streambuf.h:40
    pub fn sbufWriteU32BigEndian(dst: *mut Sbuf, val: u32);
    /// C: src/main/common/streambuf.h:41
    pub fn sbufFill(dst: *mut Sbuf, data: u8, len: i32);
    /// C: src/main/common/streambuf.h:42
    pub fn sbufWriteData(dst: *mut Sbuf, data: *const c_void, len: i32);
    /// C: src/main/common/streambuf.h:43
    pub fn sbufWriteString(dst: *mut Sbuf, string: *const c_char);
    /// C: src/main/common/streambuf.h:44
    pub fn sbufWritePString(dst: *mut Sbuf, string: *const c_char);
    /// C: src/main/common/streambuf.h:45
    pub fn sbufWriteStringWithZeroTerminator(dst: *mut Sbuf, string: *const c_char);
    /// C: src/main/common/streambuf.h:47
    pub fn sbufReadU8(src: *mut Sbuf) -> u8;
    /// C: src/main/common/streambuf.h:48
    pub fn sbufReadU16(src: *mut Sbuf) -> u16;
    /// C: src/main/common/streambuf.h:49
    pub fn sbufReadU32(src: *mut Sbuf) -> u32;
    /// C: src/main/common/streambuf.h:50
    pub fn sbufReadData(dst: *mut Sbuf, data: *mut c_void, len: i32);
    /// C: src/main/common/streambuf.h:52
    pub fn sbufBytesRemaining(buf: *mut Sbuf) -> i32;
    /// C: src/main/common/streambuf.h:53
    pub fn sbufPtr(buf: *mut Sbuf) -> *mut u8;
    /// C: src/main/common/streambuf.h:54
    pub fn sbufConstPtr(buf: *const Sbuf) -> *const u8;
    /// C: src/main/common/streambuf.h:55
    pub fn sbufAdvance(buf: *mut Sbuf, size: i32);
    /// C: src/main/common/streambuf.h:57
    pub fn sbufSwitchToReader(buf: *mut Sbuf, base: *mut u8);
}

unsafe extern "C" {
    /// C: src/main/common/typeconversion.h:25
    pub fn uli2a(num: c_ulong, base: u32, uc: i32, bf: *mut c_char);
    /// C: src/main/common/typeconversion.h:26
    pub fn li2a(num: c_long, bf: *mut c_char);
    /// C: src/main/common/typeconversion.h:27
    pub fn ui2a(num: u32, base: u32, uc: i32, bf: *mut c_char);
    /// C: src/main/common/typeconversion.h:28
    pub fn i2a(num: i32, bf: *mut c_char);
    /// C: src/main/common/typeconversion.h:29
    pub fn a2i(ch: c_char, src: *const *const c_char, base: i32, nump: *mut i32) -> c_char;
    /// C: src/main/common/typeconversion.h:30
    pub fn ftoa(x: f32, floatString: *mut c_char) -> *mut c_char;
    /// C: src/main/common/typeconversion.h:31
    pub fn fastA2F(p: *const c_char) -> f32;
    /// C: src/main/common/typeconversion.h:34
    /// Nur deklariert, weil `HAVE_ITOA_FUNCTION` im `UNIT_TEST`-Build
    /// nicht definiert ist.
    pub fn itoa(i: i32, a: *mut c_char, r: i32) -> *mut c_char;
}

unsafe extern "C" {
    /// C: src/main/common/filter.h:119
    pub fn nullFilterApply(filter: *mut Filter, input: f32) -> f32;
    /// C: src/main/common/filter.h:121
    pub fn pt1FilterGain(f_cut: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:122
    pub fn pt1FilterGainFromDelay(delay: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:123
    pub fn pt1FilterInit(filter: *mut Pt1Filter, k: f32);
    /// C: src/main/common/filter.h:124
    pub fn pt1FilterUpdateCutoff(filter: *mut Pt1Filter, k: f32);
    /// C: src/main/common/filter.h:125
    pub fn pt1FilterApply(filter: *mut Pt1Filter, input: f32) -> f32;
    /// C: src/main/common/filter.h:127
    pub fn pt2FilterGain(f_cut: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:128
    pub fn pt2FilterGainFromDelay(delay: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:129
    pub fn pt2FilterInit(filter: *mut Pt2Filter, k: f32);
    /// C: src/main/common/filter.h:130
    pub fn pt2FilterUpdateCutoff(filter: *mut Pt2Filter, k: f32);
    /// C: src/main/common/filter.h:131
    pub fn pt2FilterApply(filter: *mut Pt2Filter, input: f32) -> f32;
    /// C: src/main/common/filter.h:133
    pub fn pt3FilterGain(f_cut: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:134
    pub fn pt3FilterGainFromDelay(delay: f32, dT: f32) -> f32;
    /// C: src/main/common/filter.h:135
    pub fn pt3FilterInit(filter: *mut Pt3Filter, k: f32);
    /// C: src/main/common/filter.h:136
    pub fn pt3FilterUpdateCutoff(filter: *mut Pt3Filter, k: f32);
    /// C: src/main/common/filter.h:137
    pub fn pt3FilterApply(filter: *mut Pt3Filter, input: f32) -> f32;
    /// C: src/main/common/filter.h:139
    pub fn filterGetNotchQ(centerFreq: f32, cutoffFreq: f32) -> f32;
    /// C: src/main/common/filter.h:141
    pub fn svfLowpassFilterInit(filter: *mut SvfLowpassFilter, filterFreq: f32, dt: f32);
    /// C: src/main/common/filter.h:142
    pub fn svfLowpassFilterUpdate(filter: *mut SvfLowpassFilter, filterFreq: f32, dt: f32);
    /// C: src/main/common/filter.h:143
    pub fn svfLowpassFilterApply(filter: *mut SvfLowpassFilter, input: f32) -> f32;
    /// C: src/main/common/filter.h:145
    pub fn svfNotchInit(filter: *mut SvfNotchFilter, filterFreq: f32, dt: f32, q: f32);
    /// C: src/main/common/filter.h:146
    pub fn svfNotchUpdate(filter: *mut SvfNotchFilter, filterFreq: f32, dt: f32, q: f32);
    /// C: src/main/common/filter.h:147
    pub fn svfNotchApply(filter: *mut SvfNotchFilter, input: f32) -> f32;
    /// C: src/main/common/filter.h:149
    pub fn rpmNotchInit(filter: *mut RpmNotch, filterFreq: f32, dt: f32, q: f32, weight: f32);
    /// C: src/main/common/filter.h:150
    pub fn rpmNotchUpdate(filter: *mut RpmNotch, filterFreq: f32, dt: f32, q: f32, weight: f32);
    /// C: src/main/common/filter.h:151
    pub fn rpmNotchApply(filter: *mut RpmNotch, input: *mut f32);
    /// C: src/main/common/filter.h:153
    pub fn phaseCompInit(
        filter: *mut PhaseComp,
        centerFreq: f32,
        centerPhase: f32,
        looptimeUs: u32,
    );
    /// C: src/main/common/filter.h:154
    pub fn phaseCompUpdate(
        filter: *mut PhaseComp,
        centerFreq: f32,
        centerPhase: f32,
        looptimeUs: u32,
    );
    /// C: src/main/common/filter.h:155
    pub fn phaseCompApply(filter: *mut PhaseComp, input: f32) -> f32;
    /// C: src/main/common/filter.h:156
    pub fn phaseCompReset(filter: *mut PhaseComp);
    /// C: src/main/common/filter.h:158
    pub fn slewFilterInit(filter: *mut SlewFilter, slewLimit: f32, threshold: f32);
    /// C: src/main/common/filter.h:159
    pub fn slewFilterApply(filter: *mut SlewFilter, input: f32) -> f32;
    /// C: src/main/common/filter.h:161
    pub fn laggedMovingAverageInit(
        filter: *mut LaggedMovingAverage,
        windowSize: u16,
        buf: *mut f32,
    );
    /// C: src/main/common/filter.h:162
    pub fn laggedMovingAverageUpdate(filter: *mut LaggedMovingAverage, input: f32) -> f32;
    /// C: src/main/common/filter.h:164
    pub fn simpleLPFilterInit(filter: *mut SimpleLowpassFilter, beta: i32, fpShift: i32);
    /// C: src/main/common/filter.h:165
    pub fn simpleLPFilterUpdate(filter: *mut SimpleLowpassFilter, newVal: i32) -> i32;
    /// C: src/main/common/filter.h:167
    pub fn meanAccumulatorInit(filter: *mut MeanAccumulator);
    /// C: src/main/common/filter.h:168
    pub fn meanAccumulatorAdd(filter: *mut MeanAccumulator, newVal: i8);
    /// C: src/main/common/filter.h:169
    pub fn meanAccumulatorCalc(filter: *mut MeanAccumulator, defaultValue: i8) -> i8;
}

unsafe extern "C" {
    /// C: src/main/common/maths.h:114
    pub fn gcd(num: i32, denom: i32) -> i32;
    /// C: src/main/common/maths.h:115
    pub fn applyDeadband(value: i32, deadband: i32) -> i32;
    /// C: src/main/common/maths.h:116
    pub fn fapplyDeadband(value: f32, deadband: f32) -> f32;
    /// C: src/main/common/maths.h:118
    pub fn devClear(dev: *mut Stdev);
    /// C: src/main/common/maths.h:119
    pub fn devPush(dev: *mut Stdev, x: f32);
    /// C: src/main/common/maths.h:120
    pub fn devVariance(dev: *mut Stdev) -> f32;
    /// C: src/main/common/maths.h:121
    pub fn devStandardDeviation(dev: *mut Stdev) -> f32;
    /// C: src/main/common/maths.h:122
    pub fn degreesToRadians(degrees: i16) -> f32;
    /// C: src/main/common/maths.h:124
    pub fn scaleRange(x: i32, srcFrom: i32, srcTo: i32, destFrom: i32, destTo: i32) -> i32;
    /// C: src/main/common/maths.h:125
    pub fn scaleRangef(x: f32, srcFrom: f32, srcTo: f32, destFrom: f32, destTo: f32) -> f32;
    /// C: src/main/common/maths.h:126
    pub fn scaleRangefInit(
        scale: *mut ScaleRangef,
        srcFrom: f32,
        srcTo: f32,
        destFrom: f32,
        destTo: f32,
    );
    /// C: src/main/common/maths.h:127
    pub fn scaleRangefApply(scale: *mut ScaleRangef, x: f32) -> f32;
    /// C: src/main/common/maths.h:129
    pub fn quickMedianFilter3(v: *const i32) -> i32;
    /// C: src/main/common/maths.h:130
    pub fn quickMedianFilter5(v: *const i32) -> i32;
    /// C: src/main/common/maths.h:131
    pub fn quickMedianFilter7(v: *const i32) -> i32;
    /// C: src/main/common/maths.h:132
    pub fn quickMedianFilter9(v: *const i32) -> i32;
    /// C: src/main/common/maths.h:134
    pub fn quickMedianFilter3f(v: *const f32) -> f32;
    /// C: src/main/common/maths.h:135
    pub fn quickMedianFilter5f(v: *const f32) -> f32;
    /// C: src/main/common/maths.h:136
    pub fn quickMedianFilter7f(v: *const f32) -> f32;
    /// C: src/main/common/maths.h:137
    pub fn quickMedianFilter9f(v: *const f32) -> f32;
    /// C: src/main/common/maths.h:140
    pub fn sin_approx(x: f32) -> f32;
    /// C: src/main/common/maths.h:141
    pub fn cos_approx(x: f32) -> f32;
    /// C: src/main/common/maths.h:142
    pub fn sincosf_approx(x: f32, out_s: *mut f32, out_c: *mut f32);
    /// C: src/main/common/maths.h:143
    pub fn atan2_approx(y: f32, x: f32) -> f32;
    /// C: src/main/common/maths.h:144
    pub fn acos_approx(x: f32) -> f32;
    /// C: src/main/common/maths.h:145
    pub fn asin_approx(x: f32) -> f32;
    /// C: src/main/common/maths.h:167
    pub fn arraySubInt32(dest: *mut i32, array1: *const i32, array2: *const i32, count: i32);
    /// C: src/main/common/maths.h:169
    pub fn qPercent(q: i32) -> i16;
    /// C: src/main/common/maths.h:170
    pub fn qMultiply(q: i32, input: i16) -> i16;
    /// C: src/main/common/maths.h:171
    pub fn qConstruct(num: i16, den: i16) -> i32;
    /// C: src/main/common/maths.h:173
    pub fn smoothStepUpTransition(x: f32, center: f32, width: f32) -> f32;
}

/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
pub struct Rng(u32);

impl Rng {
    /// Startwert `0` wird zu `1` (xorshift32 mit Zustand `0` bleibt `0`).
    pub fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    /// Nächster Wert der Folge; der interne Zustand wird durch
    /// `x ^= x << 13; x ^= x >> 17; x ^= x << 5` ersetzt.
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Wert im Intervall `[lo, hi)`, aus einem `next_u32()` skaliert.
    pub fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        let frac = self.next_u32() as f32 / 4294967296.0;
        lo + frac * (hi - lo)
    }

    /// Füllt `buf` mit den Little-Endian-Bytes der `next_u32()`-Werte.
    pub fn bytes(&mut self, buf: &mut [u8]) {
        let mut word = 0u32;
        let mut remaining = 0u32;
        for byte in buf.iter_mut() {
            if remaining == 0 {
                word = self.next_u32();
                remaining = 4;
            }
            *byte = (word & 0xFF) as u8;
            word >>= 8;
            remaining -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_ccitt_123456789() {
        let data = b"123456789";
        // SAFETY: `data` ist ein gültiger, lesbarer Zeiger auf 9 Byte.
        let crc = unsafe { crc16_ccitt_update(0, data.as_ptr() as *const c_void, 9) };
        assert_eq!(crc, 0x31C3);
    }

    #[test]
    fn pt1_filter_apply_matches_formula() {
        let mut filter = Pt1Filter {
            state: 0.0,
            k: 0.37,
        };
        // SAFETY: `filter` ist ein gültiges, veränderbares Objekt.
        unsafe { pt1FilterInit(&mut filter, 0.37) };
        let mut rng = Rng::new(1);
        let mut expected = 0.0f32;
        for _ in 0..1000 {
            let input = rng.f32_range(-2000.0, 2000.0);
            // SAFETY: `filter` ist ein gültiges, veränderbares Objekt.
            let got = unsafe { pt1FilterApply(&mut filter, input) };
            // Formel aus filter.c: `state = state + k * (input - state)`.
            expected = expected + 0.37 * (input - expected);
            assert_eq!(got.to_bits(), expected.to_bits());
            assert_eq!(filter.state.to_bits(), expected.to_bits());
        }
    }

    #[test]
    fn rng_is_deterministic_and_seed_zero_is_one() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..10 {
            assert_eq!(a.next_u32(), b.next_u32());
        }
        assert_eq!(Rng::new(0).next_u32(), Rng::new(1).next_u32());
    }

    #[test]
    fn rng_f32_range_stays_in_range() {
        let mut rng = Rng::new(7);
        for _ in 0..1000 {
            let x = rng.f32_range(-2000.0, 2000.0);
            assert!((-2000.0..2000.0).contains(&x));
        }
        let mut buf = [0u8; 9];
        rng.bytes(&mut buf);
        assert!(buf.iter().any(|b| *b != 0));
    }

    #[test]
    fn sbuf_roundtrip_u16() {
        let mut buffer = [0u8; 16];
        let mut sbuf = Sbuf {
            ptr: buffer.as_mut_ptr(),
            end: buffer.as_mut_ptr(),
        };
        // SAFETY: `sbuf` zeigt in `buffer`, das 16 Byte umfasst.
        // SAFETY: `add(16)` bleibt innerhalb von `buffer`.
        unsafe {
            let end = buffer.as_mut_ptr().add(16);
            sbufInit(&mut sbuf, buffer.as_mut_ptr(), end);
            sbufWriteU16(&mut sbuf, 0x1234);
            sbufSwitchToReader(&mut sbuf, buffer.as_mut_ptr());
        }
        // SAFETY: `sbuf` zeigt lesend in `buffer`.
        let value = unsafe { sbufReadU16(&mut sbuf) };
        assert_eq!(value, 0x1234);
    }
}
