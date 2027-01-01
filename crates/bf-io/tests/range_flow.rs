// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht das Drehen des optischen Flusses und den Abzug der Eigendrehung mit
//! dem C-Original (sensors/opticalflow.c): Drehung und Spiegelung, die verzögerte
//! Gyro-Kompensation über den Ringpuffer, die Gültigkeitsgrenze von 200 °/s,
//! Zeitstempel (gleiche Zeit, Überlauf über u32::MAX, Null) und die
//! Gesundheitsgrenze von 100 ms, dazu 500 zufällige Abläufe.
//!
//! Bitgleich verglichen werden Güte, Rohwerte, Gültigkeit, Zeit und Gesundheit
//! sowie alles ohne Trigonometrie. Die gedrehten Raten tragen die Drehung mit
//! `libm::cosf`/`libm::sinf`; die weichen bis zu 1 ulp vom `sincosf` der
//! C-Bibliothek ab, gegen die das Original hier übersetzt wurde (gcc fasst
//! `cosf`+`sinf` in `opticalflowInit` zu einem `sincosf`-Aufruf zusammen, die
//! Werte sind mit einzelnen Aufrufen identisch). Dafür gilt die relative
//! Abweichung bis 1e-5 aus den Portierungsregeln; `trig_libm_within_c_tolerance`
//! misst sie über alle 65536 Drehungswerte nach und `init_angle_matches_c`
//! sichert den Drehwinkel selbst bitgleich ab.

mod common;

use bf_common::maths::RAD;
use bf_config::gen_pg::OpticalflowConfig;
use bf_io::range::flow::OpticalFlow;
use bf_io::range::{flow_hardware, hardware, FlowData, FLOW_NO_NEW_DATA, FLOW_OUT_OF_RANGE};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use common::range::CSensor;
use common::UART;

/// Messung zur Zeit `time_us` mit Rate `rate` und Güte `quality`.
fn data(time_us: u32, rate: [f32; 2], quality: i16) -> FlowData {
    FlowData {
        time_us,
        quality,
        rate,
        range_valid: true,
        flow_valid: true,
        dt_valid: true,
    }
}

/// Gedrehte Rate gegen C: relative Abweichung bis 1e-5 zuzüglich 1e-5 absolut
/// für Raten nahe null (Portierungsregeln für `libm`; siehe Moduldoc).
/// Rückgabe: die beobachtete absolute Abweichung.
fn assert_rate_eq(rust: f32, c: f32, what: &str) -> f32 {
    let dev = (rust - c).abs();
    let tol = 1e-5 * rust.abs().max(c.abs()) + 1e-5;
    assert!(
        dev <= tol,
        "{what}: Rate {rust:e} gegen C {c:e}, Abweichung {dev:e} über {tol:e}"
    );
    dev
}

/// Beide Seiten mit derselben Einstellung; Rust startet mit der Uhrzeit und den
/// Geräte-Angaben aus C.
struct Both {
    c: CSensor,
    m: OpticalFlow,
}

impl Both {
    fn new(rotation: u16, flip_x: u8) -> Self {
        let c = CSensor::new(hardware::PB04, flow_hardware::PB04, |f| {
            f.rotation = rotation;
            f.flip_x = flip_x;
        });
        // Dieselbe Einstellung wie in `CSensor::new`, aus demselben Ausgangszustand.
        let mut cfg = test_config();
        let optical = cfg.get_mut::<OpticalflowConfig>();
        (optical.opticalflow_hardware, optical.opticalflow_uart) = (flow_hardware::PB04, UART);
        optical.rotation = rotation;
        optical.flip_x = flip_x;
        let info = c.flow_info();
        let start_us = c.flow_state().time_us;
        let m = OpticalFlow::new(optical, &info, start_us);
        Self { c, m }
    }

    /// Ein Schritt zur Zeit `us`: Uhr stellen, die Messung auf beiden Seiten
    /// verarbeiten und alle Felder sowie die Gesundheit vergleichen.
    /// Rückgabe: größte absolute Abweichung der gedrehten Raten.
    fn step(&mut self, us: u64, data: FlowData, gyro_dps: [f32; 2], what: &str) -> f32 {
        let now = self.c.feed(us, &[]);
        self.c.process_flow(data, gyro_dps);
        let previous_us = self.m.time_us;
        let new_data = self.m.process(&data, gyro_dps);
        assert_eq!(
            new_data,
            data.time_us.wrapping_sub(previous_us) != 0,
            "{what}: neue Messung"
        );
        let f = self.c.flow_state();
        assert_eq!(self.m.quality, f.quality, "{what}: Güte");
        assert_eq!(
            self.m.raw[0].to_bits(),
            f.raw[0].to_bits(),
            "{what}: Rohwert x"
        );
        assert_eq!(
            self.m.raw[1].to_bits(),
            f.raw[1].to_bits(),
            "{what}: Rohwert y"
        );
        let dev_x = assert_rate_eq(self.m.rates[0], f.rates[0], &format!("{what}: Rate x"));
        let dev_y = assert_rate_eq(self.m.rates[1], f.rates[1], &format!("{what}: Rate y"));
        assert_eq!(self.m.valid, f.valid, "{what}: Gültigkeit");
        assert_eq!(self.m.time_us, f.time_us, "{what}: Zeit");
        assert_eq!(
            self.m.is_healthy(now.us),
            self.c.flow_healthy(),
            "{what}: Gesundheit"
        );
        dev_x.max(dev_y)
    }

    /// Uhr stellen und nur die Gesundheit vergleichen.
    fn health_at(&mut self, us: u64, what: &str) -> bool {
        let now = self.c.feed(us, &[]);
        let healthy = self.m.is_healthy(now.us);
        assert_eq!(healthy, self.c.flow_healthy(), "{what}: Gesundheit");
        healthy
    }
}

/// `sincosf` der C-Bibliothek, gegen die das Original übersetzt wurde.
fn c_sincosf(fc: &Fc) -> extern "C" fn(f32, *mut f32, *mut f32) {
    // SAFETY: Signatur aus math.h: `void sincosf(float x, float *sin, float *cos)`.
    unsafe { fc.func::<extern "C" fn(f32, *mut f32, *mut f32)>("sincosf") }
}

/// Die Drehung rechnet mit `libm::cosf`/`libm::sinf`. Gegen das `sincosf` der
/// C-Bibliothek weichen sie an etwa 1,3 % der Winkel um 1 ulp ab; die
/// Portierungsregeln lassen dafür eine relative Abweichung bis 1e-5 zu. Der
/// Test prüft das über alle 65536 Werte der Einstellung `rotation` und meldet
/// die größte beobachtete Abweichung.
#[test]
fn trig_libm_within_c_tolerance() {
    let fc = Fc::full();
    let sincosf = c_sincosf(&fc);
    let mut max_rel = 0.0f32;
    let mut differing = 0u32;
    for rotation in 0..=u16::MAX {
        let x = f32::from(rotation) * RAD;
        let (mut c_cos, mut c_sin) = (0.0f32, 0.0f32);
        sincosf(x, &mut c_sin, &mut c_cos);
        for (rust, c) in [(libm::cosf(x), c_cos), (libm::sinf(x), c_sin)] {
            if rust.to_bits() != c.to_bits() {
                differing += 1;
            }
            let rel = (rust - c).abs() / rust.abs().max(c.abs()).max(1e-3);
            max_rel = max_rel.max(rel);
            assert!(
                rel <= 1e-5,
                "Drehung {rotation}: libm {rust:e} gegen C {c:e}, relativ {rel:e}"
            );
        }
    }
    println!("libm gegen C-sincosf: {differing} von 131072 Werten unterschiedlich, max relativ {max_rel:e}");
}

/// Der Drehwinkel selbst ist bitgleich: C speichert nach dem Start genau das
/// `sincosf` der C-Bibliothek am Winkel `rotation * RAD` aus Rust. Das sichert
/// `RAD` und die Winkelberechnung von `OpticalFlow::new` bitgleich ab —
/// abweichend ist nur der Trigonometrie-Kernel selbst (voriger Test).
#[test]
fn init_angle_matches_c() {
    let fc = Fc::full();
    let sincosf = c_sincosf(&fc);
    for rotation in 0..360u16 {
        let c = CSensor::new(hardware::PB04, flow_hardware::PB04, |f| {
            f.rotation = rotation
        });
        let cos_c: f32 = c.fc.read("opticalflow.c:cosRotAngle");
        let sin_c: f32 = c.fc.read("opticalflow.c:sinRotAngle");
        let x = f32::from(rotation) * RAD;
        let (mut c_cos, mut c_sin) = (0.0f32, 0.0f32);
        sincosf(x, &mut c_sin, &mut c_cos);
        assert_eq!(
            cos_c.to_bits(),
            c_cos.to_bits(),
            "Drehung {rotation}: cos-Winkel"
        );
        assert_eq!(
            sin_c.to_bits(),
            c_sin.to_bits(),
            "Drehung {rotation}: sin-Winkel"
        );
    }
}

/// Drehung 0 bis 359 in Schritten von 1, mit und ohne Spiegelung, je eine Messung.
#[test]
fn rotation_and_flip() {
    for flip_x in [0u8, 1] {
        for rotation in 0..360u16 {
            let mut b = Both::new(rotation, flip_x);
            let us = u64::from(b.c.flow_state().time_us) + 20_000;
            let what = format!("Drehung {rotation}, flip_x {flip_x}");
            b.step(us, data(us as u32, [1.5, -0.75], 80), [10.0, -20.0], &what);
        }
    }
}

/// Verzögerung: 40 Messungen im Abstand von 5, 10, 20 und 100 ms mit Drehraten,
/// die mit jeder Messung wachsen. Die Suche im Ringpuffer nimmt den Gyro-Wert,
/// dessen Alter `gyroDelayUs` (30 ms beim PB04) am nächsten kommt; bei 20 ms
/// Abstand ist das ein Gleichstand (der kleinere Platz gewinnt), bei 100 ms
/// gewinnt die aktuelle Messung.
#[test]
fn gyro_delay() {
    for interval_ms in [5u64, 10, 20, 100] {
        let mut b = Both::new(30, 0);
        let mut us = u64::from(b.c.flow_state().time_us);
        for i in 0..40u32 {
            us += interval_ms * 1_000;
            let gyro = [i as f32 * 7.0 - 140.0, 140.0 - i as f32 * 7.0];
            let rate = [0.5 + i as f32 * 0.01, -0.25 - i as f32 * 0.01];
            let what = format!("Abstand {interval_ms} ms, Messung {i}");
            b.step(us, data(us as u32, rate, 50 + (i % 51) as i16), gyro, &what);
        }
    }
}

/// Drehraten genau ±200, knapp darüber, 0 und −0: Bis 200 °/s gilt eine Achse,
/// darüber hält sie ihren letzten Wert und gilt als ungültig. Je Fall ein
/// frischer Start mit einer Basis-Messung bei stillstehendem Gyro; 100 ms
/// Abstand sorgen dafür, dass die Suche den aktuellen Gyro-Wert nimmt.
#[test]
fn rotation_limit() {
    // Erster f32 über 200.0 beziehungsweise unter -200.0.
    let over = f32::from_bits(200.0f32.to_bits() + 1);
    let under = f32::from_bits((-200.0f32).to_bits() + 1);
    for gyro in [
        [200.0, 0.0],
        [-200.0, 0.0],
        [0.0, 200.0],
        [0.0, -200.0],
        [over, 0.0],
        [under, 0.0],
        [0.0, over],
        [0.0, under],
        [-0.0, -0.0],
        [0.0, 0.0],
    ] {
        let mut b = Both::new(0, 0);
        let t0 = u64::from(b.c.flow_state().time_us);
        let t_base = t0 + 20_000;
        b.step(
            t_base,
            data(t_base as u32, [1.0, 0.5], 60),
            [0.0, 0.0],
            "Basis-Messung",
        );
        let base_rates = b.m.rates;
        let t1 = t0 + 120_000;
        let what = format!("Gyro [{:.6}, {:.6}]", gyro[0], gyro[1]);
        b.step(t1, data(t1 as u32, [2.0, -1.0], 70), gyro, &what);
        // X geht nach `rollRate` = gyro_x, Y nach `pitchRate` = -gyro_y.
        let expected = [gyro[0].abs() <= 200.0, (-gyro[1]).abs() <= 200.0];
        assert_eq!(b.m.valid, expected, "{what}: Gültigkeit");
        if !expected[0] {
            assert_eq!(
                b.m.rates[0].to_bits(),
                base_rates[0].to_bits(),
                "{what}: x hält den letzten Wert"
            );
        }
        if !expected[1] {
            assert_eq!(
                b.m.rates[1].to_bits(),
                base_rates[1].to_bits(),
                "{what}: y hält den letzten Wert"
            );
        }
    }
}

/// Gleiche Zeit zweimal mit anderer Güte: Die zweite Messung gilt nicht als neu,
/// die Güte schon; Raten, Gültigkeit und Zeit bleiben.
#[test]
fn same_time_twice() {
    let mut b = Both::new(45, 1);
    let t0 = u64::from(b.c.flow_state().time_us) + 20_000;
    b.step(
        t0,
        data(t0 as u32, [1.0, 2.0], 50),
        [5.0, 6.0],
        "erste Messung",
    );
    let rates = b.m.rates;
    let valid = b.m.valid;
    b.step(
        t0,
        data(t0 as u32, [9.0, 9.0], 90),
        [50.0, 60.0],
        "gleiche Zeit",
    );
    assert_eq!(b.m.quality, 90, "Güte gilt trotzdem");
    assert_eq!(b.m.rates[0].to_bits(), rates[0].to_bits(), "Rate x bleibt");
    assert_eq!(b.m.rates[1].to_bits(), rates[1].to_bits(), "Rate y bleibt");
    assert_eq!(b.m.valid, valid, "Gültigkeit bleibt");
    assert_eq!(b.m.time_us, t0 as u32, "Zeit bleibt");
    let t1 = t0 + 20_000;
    b.step(t1, data(t1 as u32, [3.0, 4.0], 70), [5.0, 6.0], "neue Zeit");
}

/// Zeit über u32::MAX hinweg: Die Zeitdifferenz rechnet mit Überlauf wie in C,
/// `micros()` beginnt nach dem Überlauf wieder bei kleinen Werten.
#[test]
fn time_wraps() {
    let mut b = Both::new(10, 0);
    let wrap = 1u64 << 32;
    // Knapp vor dem Überlauf.
    let t1 = u32::MAX as u64 - 1_000;
    b.step(
        t1,
        data(t1 as u32, [1.0, 1.0], 60),
        [10.0, 10.0],
        "vor dem Überlauf",
    );
    // Danach: die Uhr ist übergelaufen, micros() steht bei 500.
    b.step(
        wrap + 500,
        data(500, [2.0, 2.0], 70),
        [20.0, 20.0],
        "nach dem Überlauf",
    );
    assert_eq!(b.m.time_us, 500, "Zeit nach dem Überlauf");
    assert!(b.health_at(wrap + 100_499, "99 999 µs nach der Messung"));
    assert!(!b.health_at(wrap + 100_500, "100 000 µs nach der Messung"));
    assert!(!b.health_at(wrap + 100_501, "100 001 µs nach der Messung"));
}

/// Zeit 0: Eine Messung mit Zeit 0 wird verarbeitet (die Initialisierungszeit
/// ist ungleich 0); ihr Ringpuffer-Platz gilt danach wie in C als leer und wird
/// bei der Gyro-Suche übersprungen (C-COMPAT).
#[test]
fn time_zero() {
    let mut b = Both::new(0, 0);
    let t0 = u64::from(b.c.flow_state().time_us);
    b.step(
        t0 + 20_000,
        data(0, [1.0, 2.0], 60),
        [10.0, 10.0],
        "Messung mit Zeit 0",
    );
    assert_eq!(b.m.time_us, 0, "Zeit ist 0");
    assert!(b.health_at(50_000, "50 ms nach Zeit 0"));
    assert!(b.health_at(99_999, "99 999 µs nach Zeit 0"));
    assert!(!b.health_at(100_000, "100 000 µs nach Zeit 0"));
    // Neue Messung mit Zeit 30 000: Ohne das Überspringen hätte der Platz mit
    // Zeit 0 (Alter genau 30 000 = gyroDelayUs) gewonnen; so gewinnt die
    // aktuelle Messung mit ihrem eigenen Gyro-Wert.
    let t1 = t0 + 40_000;
    b.step(
        t1,
        data(30_000, [3.0, 4.0], 70),
        [20.0, 20.0],
        "Messung nach Zeit 0",
    );
    assert_eq!(b.m.time_us, 30_000, "Zeit der neuen Messung");
}

/// Ausfall nach 99 999, 100 000 und 100 001 µs ohne neue Messung.
#[test]
fn timeout() {
    let mut b = Both::new(0, 0);
    let t0 = u64::from(b.c.flow_state().time_us) + 20_000;
    b.step(t0, data(t0 as u32, [1.0, 1.0], 60), [0.0, 0.0], "Messung");
    assert!(b.health_at(t0 + 99_999, "99 999 µs"));
    assert!(!b.health_at(t0 + 100_000, "100 000 µs"));
    assert!(!b.health_at(t0 + 100_001, "100 001 µs"));
    // Eine neue Messung macht den Sensor wieder gesund.
    let t1 = t0 + 200_000;
    b.step(
        t1,
        data(t1 as u32, [2.0, 2.0], 70),
        [0.0, 0.0],
        "neue Messung",
    );
    assert!(b.health_at(t1 + 99_999, "wieder 99 999 µs"));
}

/// 500 zufällige Abläufe zu 100 Messungen: Abstand 1 bis 60 ms, Raten ±10 rad/s,
/// Drehraten ±400 °/s, Drehung und Spiegelung je Ablauf zufällig.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1);
    let mut invalid_x = 0u32;
    let mut invalid_y = 0u32;
    let mut max_dev = 0.0f32;
    for run in 0..500 {
        let rotation = (rng.next_u32() % 360) as u16;
        let flip_x = (rng.next_u32() % 2) as u8;
        let mut b = Both::new(rotation, flip_x);
        let mut us = u64::from(b.c.flow_state().time_us);
        for step in 0..100 {
            us += 1_000 + u64::from(rng.next_u32() % 60) * 1_000;
            let rate = [rng.f32_range(-10.0, 10.0), rng.f32_range(-10.0, 10.0)];
            let quality = match rng.next_u32() % 8 {
                0 => FLOW_OUT_OF_RANGE,
                1 => FLOW_NO_NEW_DATA,
                _ => (rng.next_u32() % 101) as i16,
            };
            let gyro = [rng.f32_range(-400.0, 400.0), rng.f32_range(-400.0, 400.0)];
            let d = FlowData {
                time_us: us as u32,
                quality,
                rate,
                range_valid: rng.next_u32().is_multiple_of(2),
                flow_valid: rng.next_u32().is_multiple_of(2),
                dt_valid: rng.next_u32().is_multiple_of(2),
            };
            let what = format!("Ablauf {run}, Schritt {step}");
            max_dev = max_dev.max(b.step(us, d, gyro, &what));
            if !b.m.valid[0] {
                invalid_x += 1;
            }
            if !b.m.valid[1] {
                invalid_y += 1;
            }
        }
    }
    assert!(
        invalid_x > 100,
        "ungültige x-Achse nur {invalid_x} mal von 50 000"
    );
    assert!(
        invalid_y > 100,
        "ungültige y-Achse nur {invalid_y} mal von 50 000"
    );
    // Die Toleranz der Raten darf nichts verhehlen: Die beobachtete Abweichung
    // bleibt im Rauschen der Trigonometrie (1 ulp je Winkel).
    assert!(
        max_dev < 1e-5,
        "größte Raten-Abweichung {max_dev:e} über dem Trigonometrie-Rauschen"
    );
    println!("größte Raten-Abweichung über 50 000 Messungen: {max_dev:e}");
}
