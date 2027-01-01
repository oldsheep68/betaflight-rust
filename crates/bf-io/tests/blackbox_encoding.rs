// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::BlackboxConfig;
use bf_io::blackbox::encoding::{
    float, s16, signed_16vb_array, signed_vb, signed_vb_array, tag2_3s32, tag2_3s_variable,
    tag8_4s16, tag8_8svb, u32_le, unsigned_vb, Sink,
};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{assert_bytes, PORT, UART};

/// Sammelt die Ausgabe der Rust-Seite.
#[derive(Default)]
struct Buf(Vec<u8>);

impl Sink for Buf {
    fn write(&mut self, byte: u8) {
        self.0.push(byte);
    }
}

/// Lässt C und Rust dieselben Eingaben kodieren und vergleicht die Ausgabe byteweise.
/// Startet C wie der Test `blackbox_encoding` in `c_side.rs`: Blackbox an UART3.
struct Run {
    fc: Fc,
    c_bytes: Vec<u8>,
    rust: Buf,
    /// Beschreibung und Ausgabelänge jedes Aufrufs seit dem letzten Abholen
    steps: Vec<(String, usize)>,
}

impl Run {
    fn new() -> Self {
        let mut cfg = test_config();
        let b = cfg.get_mut::<BlackboxConfig>();
        (b.device, b.blackbox_uart) = (3, UART);
        let fc = Fc::full();
        fc.boot(&cfg);
        // SAFETY: Signatur aus blackbox_io.h.
        assert!(unsafe { fc.func::<unsafe extern "C" fn() -> bool>("blackboxDeviceOpen")() });
        fc.serial_tx(PORT);
        Self {
            fc,
            c_bytes: Vec::new(),
            rust: Buf::default(),
            steps: Vec::new(),
        }
    }

    /// Ein Aufruf auf beiden Seiten; nach höchstens 200 Aufrufen wird die
    /// C-Ausgabe mit `fc.serial_tx(PORT)` abgeholt und verglichen.
    fn step(&mut self, what: &str, both: impl FnOnce(&mut Buf)) {
        let before = self.rust.0.len();
        both(&mut self.rust);
        self.steps
            .push((what.to_string(), self.rust.0.len() - before));
        if self.steps.len() >= 200 {
            self.flush();
        }
    }

    /// Holt die C-Ausgabe ab und vergleicht sie mit der Rust-Ausgabe.
    fn flush(&mut self) {
        self.c_bytes.extend(self.fc.serial_tx(PORT));
        let n = self
            .rust
            .0
            .iter()
            .zip(&self.c_bytes)
            .take_while(|(a, b)| a == b)
            .count();
        if n != self.rust.0.len() || n != self.c_bytes.len() {
            // Den Aufruf suchen, der das erste abweichende Byte geschrieben hat
            let mut acc = 0;
            let mut what = self.steps.last().map(|s| s.0.as_str()).unwrap_or("?");
            for (desc, len) in &self.steps {
                if n < acc + *len {
                    what = desc.as_str();
                    break;
                }
                acc += len;
            }
            assert_bytes(
                &self.rust.0,
                &self.c_bytes,
                &format!("Abweichung bei {what}"),
            );
        }
        self.c_bytes.clear();
        self.rust.0.clear();
        self.steps.clear();
    }

    /// Holt die letzte Charge ab und vergleicht sie.
    fn finish(mut self) {
        self.flush();
    }
}

/// Zufälliger vorzeichenbehafteter Wert mit zufällig gewählter Bitbreite
/// (1 bis `max_bits`), damit kleine und grosse Werte gleich oft vorkommen.
fn random_signed(rng: &mut Rng, max_bits: u32) -> i32 {
    let bits = 1 + rng.next_u32() % max_bits;
    let span = 1u64 << bits;
    let offset = (u64::from(rng.next_u32()) * span) >> 32;
    (offset as i64 - (span >> 1) as i64) as i32
}

/// Wie [`random_signed`], aber vorzeichenlos.
fn random_unsigned(rng: &mut Rng, max_bits: u32) -> u32 {
    let bits = 1 + rng.next_u32() % max_bits;
    let span = 1u64 << bits;
    ((u64::from(rng.next_u32()) * span) >> 32) as u32
}

/// Alle Grenzen einzeln: um jede Zweierpotenz je drei Werte auf beiden Seiten
/// (um 128 also -129 bis -127 und 127 bis 129), dazu 0, `i32::MIN` und `i32::MAX`.
fn boundaries() -> Vec<i32> {
    let mut values = vec![0, i32::MIN, i32::MAX];
    for b in [2, 4, 8, 16, 32, 64, 128, 256, 32768, 8388608] {
        values.extend([b - 1, b, b + 1, -b - 1, -b, -b + 1]);
    }
    values
}

#[test]
fn unsigned_vb_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(u32)>("blackboxWriteUnsignedVB")
    };
    let mut rng = Rng::new(101);
    for _ in 0..20_000 {
        let v = random_unsigned(&mut rng, 32);
        run.step(&format!("unsigned_vb({v})"), |buf| {
            // SAFETY: `c_fn` wurde oben mit der Signatur aus dem Header geladen.
            unsafe { c_fn(v) };
            unsigned_vb(buf, v);
        });
    }
    for &v in &boundaries() {
        let u = v as u32;
        run.step(&format!("unsigned_vb({u})"), |buf| {
            // SAFETY: wie oben.
            unsafe { c_fn(u) };
            unsigned_vb(buf, u);
        });
    }
    run.finish();
}

#[test]
fn signed_vb_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signaturen aus blackbox_encoding.h.
    let c_vb = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(i32)>("blackboxWriteSignedVB")
    };
    let c_arr = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32, i32)>("blackboxWriteSignedVBArray")
    };
    let c_arr16 = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i16, i32)>("blackboxWriteSigned16VBArray")
    };
    let mut rng = Rng::new(102);
    for _ in 0..20_000 {
        let v = random_signed(&mut rng, 32);
        run.step(&format!("signed_vb({v})"), |buf| {
            // SAFETY: `c_vb` wurde oben mit der Signatur aus dem Header geladen.
            unsafe { c_vb(v) };
            signed_vb(buf, v);
        });
    }
    for _ in 0..20_000 {
        let len = (rng.next_u32() % 9) as usize;
        let mut values: Vec<i32> = (0..len).map(|_| random_signed(&mut rng, 32)).collect();
        let count = values.len() as i32;
        run.step(&format!("signed_vb_array({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_arr(values.as_mut_ptr(), count) };
            signed_vb_array(buf, &values);
        });
        let mut values16: Vec<i16> = (0..len)
            .map(|_| random_signed(&mut rng, 16) as i16)
            .collect();
        let count16 = values16.len() as i32;
        run.step(&format!("signed_16vb_array({values16:?})"), |buf| {
            // SAFETY: `values16` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_arr16(values16.as_mut_ptr(), count16) };
            signed_16vb_array(buf, &values16);
        });
    }
    for &v in &boundaries() {
        run.step(&format!("signed_vb({v})"), |buf| {
            // SAFETY: wie oben.
            unsafe { c_vb(v) };
            signed_vb(buf, v);
        });
        let mut values = [v, 0, v.wrapping_neg()];
        run.step(&format!("signed_vb_array({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_arr(values.as_mut_ptr(), 3) };
            signed_vb_array(buf, &values);
        });
        let v16 = v as i16;
        let mut values16 = [v16, 0, v16.wrapping_neg()];
        run.step(&format!("signed_16vb_array({values16:?})"), |buf| {
            // SAFETY: `values16` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_arr16(values16.as_mut_ptr(), 3) };
            signed_16vb_array(buf, &values16);
        });
    }
    run.finish();
}

#[test]
fn scalar_formats_match_c() {
    let mut run = Run::new();
    // SAFETY: Signaturen aus blackbox_encoding.h.
    let c_s16 = unsafe { run.fc.func::<unsafe extern "C" fn(i16)>("blackboxWriteS16") };
    let c_u32 = unsafe { run.fc.func::<unsafe extern "C" fn(i32)>("blackboxWriteU32") };
    let c_float = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(f32)>("blackboxWriteFloat")
    };
    let mut rng = Rng::new(103);
    for _ in 0..20_000 {
        let v = random_signed(&mut rng, 16) as i16;
        run.step(&format!("s16({v})"), |buf| {
            // SAFETY: `c_s16` wurde oben mit der Signatur aus dem Header geladen.
            unsafe { c_s16(v) };
            s16(buf, v);
        });
        let u = random_unsigned(&mut rng, 32);
        run.step(&format!("u32_le({u})"), |buf| {
            // SAFETY: `c_u32` wurde oben mit der Signatur aus dem Header geladen.
            unsafe { c_u32(u as i32) };
            u32_le(buf, u);
        });
        // Zufällige Bitmuster, auch NaN, Unendlich und denormale Zahlen
        let f = f32::from_bits(rng.next_u32());
        run.step(&format!("float({:08x})", f.to_bits()), |buf| {
            // SAFETY: `c_float` wurde oben mit der Signatur aus dem Header geladen.
            unsafe { c_float(f) };
            float(buf, f);
        });
    }
    for &v in &boundaries() {
        let v16 = v as i16;
        run.step(&format!("s16({v16})"), |buf| {
            // SAFETY: wie oben.
            unsafe { c_s16(v16) };
            s16(buf, v16);
        });
        run.step(&format!("u32_le({v})"), |buf| {
            // SAFETY: wie oben; C nimmt `int32_t`, Rust `u32`, gleiches Bitmuster.
            unsafe { c_u32(v) };
            u32_le(buf, v as u32);
        });
    }
    // Besondere Bitmuster: +/-0, +/-1, +/-Unendlich, NaN, denormale und grösste Werte
    for bits in [
        0x0000_0000,
        0x8000_0000,
        0x3F80_0000,
        0xBF80_0000,
        0x7F80_0000,
        0xFF80_0000,
        0x7FC0_0000,
        0x7F80_0001,
        0x0000_0001,
        0x007F_FFFF,
        0x0080_0000,
        0x7F7F_FFFF,
        0xFF7F_FFFF,
    ] {
        let f = f32::from_bits(bits);
        run.step(&format!("float({bits:08x})"), |buf| {
            // SAFETY: wie oben.
            unsafe { c_float(f) };
            float(buf, f);
        });
    }
    run.finish();
}

#[test]
fn tag2_3s32_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32)>("blackboxWriteTag2_3S32")
    };
    let mut rng = Rng::new(105);
    for _ in 0..20_000 {
        let mut values = [
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
        ];
        run.step(&format!("tag2_3s32({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_fn(values.as_mut_ptr()) };
            tag2_3s32(buf, &values);
        });
    }
    for &v in &boundaries() {
        // Jede Feldposition einzeln und alle drei gleich
        for mut values in [[v, 0, 0], [0, v, 0], [0, 0, v], [v, v, v]] {
            run.step(&format!("tag2_3s32({values:?})"), |buf| {
                // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
                unsafe { c_fn(values.as_mut_ptr()) };
                tag2_3s32(buf, &values);
            });
        }
    }
    run.finish();
}

#[test]
fn tag2_3s_variable_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32) -> i32>("blackboxWriteTag2_3SVariable")
    };
    let mut rng = Rng::new(106);
    for _ in 0..20_000 {
        let mut values = [
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
        ];
        run.step(&format!("tag2_3s_variable({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            let c_ret = unsafe { c_fn(values.as_mut_ptr()) };
            let rust_ret = i32::from(tag2_3s_variable(buf, &values));
            assert_eq!(c_ret, rust_ret, "Selektor bei {values:?}");
        });
    }
    for &v in &boundaries() {
        // Jede Feldposition einzeln, weil die Felder verschiedene Grenzen haben
        for mut values in [[v, 0, 0], [0, v, 0], [0, 0, v], [v, v, v]] {
            run.step(&format!("tag2_3s_variable({values:?})"), |buf| {
                // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
                let c_ret = unsafe { c_fn(values.as_mut_ptr()) };
                let rust_ret = i32::from(tag2_3s_variable(buf, &values));
                assert_eq!(c_ret, rust_ret, "Selektor bei {values:?}");
            });
        }
    }
    run.finish();
}

#[test]
fn tag8_4s16_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32)>("blackboxWriteTag8_4S16")
    };
    let mut rng = Rng::new(107);
    for _ in 0..20_000 {
        let mut values = [
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
            random_signed(&mut rng, 32),
        ];
        run.step(&format!("tag8_4s16({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_fn(values.as_mut_ptr()) };
            tag8_4s16(buf, &values);
        });
    }
    for &v in &boundaries() {
        // Jede Feldposition einzeln und alle vier gleich
        for mut values in [
            [v, 0, 0, 0],
            [0, v, 0, 0],
            [0, 0, v, 0],
            [0, 0, 0, v],
            [v, v, v, v],
        ] {
            run.step(&format!("tag8_4s16({values:?})"), |buf| {
                // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
                unsafe { c_fn(values.as_mut_ptr()) };
                tag8_4s16(buf, &values);
            });
        }
    }
    run.finish();
}

/// Vertreter je Feldart: null, 4 Bit, 8 Bit, 16 Bit. Die 16-Bit-Vertreter
/// reichen über 16 Bit hinaus, denn `tag8_4s16` schreibt nur die unteren 16 Bit.
const REPS: [&[i32]; 4] = [
    &[0],
    &[1, -1, 7, -8],
    &[8, -9, 127, -128],
    &[128, -129, 32767, -32768, 0x1234_5678, -0x1234_5678],
];

#[test]
fn tag8_4s16_combinations() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32)>("blackboxWriteTag8_4S16")
    };
    // Alle 256 Kombinationen der vier Feldarten (vier Felder mit je vier Arten)
    for combo in 0..256usize {
        let mut values = [0i32; 4];
        for (x, slot) in values.iter_mut().enumerate() {
            let kind = (combo >> (2 * x)) & 0x03;
            let reps = REPS[kind];
            *slot = reps[(combo + x) % reps.len()];
        }
        run.step(&format!("tag8_4s16({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_fn(values.as_mut_ptr()) };
            tag8_4s16(buf, &values);
        });
    }
    run.finish();
}

#[test]
fn tag8_8svb_matches_c() {
    let mut run = Run::new();
    // SAFETY: Signatur aus blackbox_encoding.h.
    let c_fn = unsafe {
        run.fc
            .func::<unsafe extern "C" fn(*mut i32, i32)>("blackboxWriteTag8_8SVB")
    };
    let mut rng = Rng::new(108);
    for _ in 0..20_000 {
        // Höchstens 8 Werte: Länge 0 schreibt nichts, Länge 1 hat keinen Kopf
        let len = (rng.next_u32() % 9) as usize;
        let mut values: Vec<i32> = (0..len).map(|_| random_signed(&mut rng, 32)).collect();
        let count = values.len() as i32;
        run.step(&format!("tag8_8svb({values:?})"), |buf| {
            // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
            unsafe { c_fn(values.as_mut_ptr(), count) };
            tag8_8svb(buf, &values);
        });
    }
    for &v in &boundaries() {
        for mut values in [vec![v], vec![v, 0, v, 0], vec![0; 8], vec![v; 8]] {
            let count = values.len() as i32;
            run.step(&format!("tag8_8svb({values:?})"), |buf| {
                // SAFETY: `values` lebt während des Aufrufs; C liest nur daraus.
                unsafe { c_fn(values.as_mut_ptr(), count) };
                tag8_8svb(buf, &values);
            });
        }
    }
    run.finish();
}
