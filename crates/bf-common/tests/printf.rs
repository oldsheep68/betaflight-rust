// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/printf.c

// Die Erwartungswerte der Tabelle wurden mit einem kleinen C-Programm
// erzeugt, das `tfp_sprintf` aus dem Original aufruft und die Bytes
// bis zum Rueckgabewert druckt:
//
//   gcc -I/tmp/t130/inc -Iref/betaflight/src/main \
//       -Iref/betaflight/src/main/common -o /tmp/t130/tfp \
//       /tmp/t130/main.c \
//       ref/betaflight/src/main/common/printf.c \
//       ref/betaflight/src/main/common/typeconversion.c
//
// Stub-Header in /tmp/t130/inc: leeres `platform.h` und
// `build/build_config.h` mit `REQUIRE_CC_ARM_PRINTF_SUPPORT` und
// `REQUIRE_PRINTF_LONG_SUPPORT`. Faelle mit fehlenden oder falsch
// typisierten Argumenten sind in C undefiniert und nur in Rust
// getestet; `%n` ohne Zeiger-Argument ebenfalls.

use bf_common::printf::{format, Arg};

fn collect(fmt: &str, args: &[Arg]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |byte: u8| out.push(byte);
    format(&mut put, fmt, args);
    out
}

#[test]
fn table_matches_c() {
    let cases: &[(&str, &[Arg<'static>], &[u8])] = &[
        ("%d", &[Arg::I(42)], b"42"),
        ("%d", &[Arg::I(-42)], b"-42"),
        ("%d", &[Arg::I(0)], b"0"),
        ("%d", &[Arg::I(i32::MIN)], b"-2147483648"),
        ("%d", &[Arg::I(i32::MAX)], b"2147483647"),
        ("%5d", &[Arg::I(-42)], b"  -42"),
        ("%05d", &[Arg::I(-42)], b"00-42"),
        ("%04d", &[Arg::I(-5)], b"00-5"),
        ("%05d", &[Arg::I(42)], b"00042"),
        ("%5d", &[Arg::I(42)], b"   42"),
        ("%3d", &[Arg::I(-42)], b"-42"),
        ("%010d", &[Arg::I(-42)], b"0000000-42"),
        ("%010d", &[Arg::I(42)], b"0000000042"),
        ("%00d", &[Arg::I(42)], b"42"),
        ("%01d", &[Arg::I(42)], b"42"),
        ("%06d", &[Arg::I(-123)], b"00-123"),
        ("%u", &[Arg::U(u32::MAX)], b"4294967295"),
        ("%u", &[Arg::U(0)], b"0"),
        ("%5u", &[Arg::U(0)], b"    0"),
        ("%05u", &[Arg::U(0)], b"00000"),
        ("%06u", &[Arg::U(123)], b"000123"),
        ("%x", &[Arg::U(0xDEADBEEF)], b"deadbeef"),
        ("%X", &[Arg::U(0xDEADBEEF)], b"DEADBEEF"),
        ("%x", &[Arg::U(0)], b"0"),
        ("%03x", &[Arg::U(5)], b"005"),
        ("%3x", &[Arg::U(5)], b"  5"),
        ("%05X", &[Arg::U(0xAB)], b"000AB"),
        ("%05x", &[Arg::U(0xAB)], b"000ab"),
        ("%c", &[Arg::C(b'A')], b"A"),
        ("%5c", &[Arg::C(b'A')], b"A"),
        ("%05c", &[Arg::C(b'A')], b"A"),
        ("%c%c", &[Arg::C(b'A'), Arg::C(b'B')], b"AB"),
        ("%c", &[Arg::C(0)], &[0]),
        ("%c", &[Arg::C(255)], &[255]),
        ("%s", &[Arg::S("hello")], b"hello"),
        ("%s", &[Arg::S("")], b""),
        ("%5s", &[Arg::S("hi")], b"   hi"),
        ("%05s", &[Arg::S("hi")], b"   hi"),
        ("%8s", &[Arg::S("hi")], b"      hi"),
        ("%08s", &[Arg::S("hi")], b"      hi"),
        ("%2s", &[Arg::S("hello")], b"hello"),
        ("%5s", &[Arg::S("")], b"     "),
        ("%05s", &[Arg::S("")], b"     "),
        ("%6s", &[Arg::S("ab")], b"    ab"),
        ("%s", &[Arg::S("a\u{0}b")], b"a"),
        ("%%", &[], b"%"),
        ("%5%", &[], b"%"),
        ("%05%", &[], b"%"),
        ("%0%", &[], b"%"),
        ("100%%", &[], b"100%"),
        ("%q", &[], b""),
        ("%qX", &[], b"X"),
        ("%f", &[], b""),
        ("%i", &[Arg::I(42)], b""),
        ("%-5d", &[Arg::I(42)], b"5d"),
        ("%+d", &[Arg::I(42)], b"d"),
        ("abc%", &[], b"abc"),
        ("abc%5", &[], b"abc"),
        ("abc%0", &[], b"abc"),
        ("%", &[], b""),
        ("", &[], b""),
        ("plain", &[], b"plain"),
        (
            "%d %u %x %s %c %%",
            &[
                Arg::I(-7),
                Arg::U(9),
                Arg::U(0xABF),
                Arg::S("hi"),
                Arg::C(b'Z'),
            ],
            b"-7 9 abf hi Z %",
        ),
        ("%ld", &[Arg::I(-42)], b"-42"),
        ("%05ld", &[Arg::I(-42)], b"00-42"),
        ("%lu", &[Arg::U(u32::MAX)], b"4294967295"),
        ("%lx", &[Arg::U(0xDEADBEEF)], b"deadbeef"),
        ("%lX", &[Arg::U(0xAB)], b"AB"),
        ("%l", &[], b""),
        ("%ld %d", &[Arg::I(1), Arg::I(2)], b"1 2"),
        ("%2d", &[Arg::I(12345)], b"12345"),
        ("%1d", &[Arg::I(12345)], b"12345"),
        ("%12x", &[Arg::U(0x123)], b"         123"),
        ("%s %s", &[Arg::S("a"), Arg::S("b")], b"a b"),
        ("%4d", &[Arg::I(-42)], b" -42"),
        ("%6u", &[Arg::U(123)], b"   123"),
        ("%5bX", &[], b"X"),
        ("%5fX", &[], b"X"),
        ("%aX", &[], b"X"),
        ("%0aX", &[], b"X"),
        ("%5A", &[], b""),
        ("%5b", &[], b""),
    ];
    for (fmt, args, expected) in cases {
        assert_eq!(
            collect(fmt, args),
            expected.to_vec(),
            "Fall fmt={fmt:?} args={args:?}"
        );
    }
}

#[test]
fn a2i_counts_a_as_digit_ten() {
    // "%5aX": Breite 60, dann Spezifikator `X`.
    let mut expected = vec![b' '; 52];
    expected.extend_from_slice(b"DEADBEEF");
    assert_eq!(collect("%5aX", &[Arg::U(0xDEADBEEF)]), expected);

    // "%5ad": Breite 60, dann Spezifikator `d`.
    let mut expected = vec![b' '; 57];
    expected.extend_from_slice(b"-42");
    assert_eq!(collect("%5ad", &[Arg::I(-42)]), expected);

    // "%12aX": Breite 130, dann Spezifikator `X`.
    let mut expected = vec![b' '; 127];
    expected.extend_from_slice(b"123");
    assert_eq!(collect("%12aX", &[Arg::U(0x123)]), expected);

    // "%5a": Breite 60, dann Ende des Formats, Abbruch ohne Ausgabe.
    assert_eq!(collect("%5a", &[]), Vec::<u8>::new());
}

#[test]
fn missing_or_wrong_type_aborts_without_panic() {
    assert_eq!(collect("%d", &[]), Vec::<u8>::new());
    assert_eq!(collect("%d %d", &[Arg::I(1)]), b"1 ".to_vec());
    assert_eq!(collect("%d", &[Arg::U(1)]), Vec::<u8>::new());
    assert_eq!(collect("%u", &[Arg::I(1)]), Vec::<u8>::new());
    assert_eq!(collect("%x", &[Arg::I(1)]), Vec::<u8>::new());
    assert_eq!(collect("%c", &[Arg::I(65)]), Vec::<u8>::new());
    assert_eq!(collect("%s", &[Arg::I(1)]), Vec::<u8>::new());
    assert_eq!(collect("%d %d", &[Arg::I(1), Arg::U(2)]), b"1 ".to_vec());
    // Ueberzählige Argumente werden ignoriert.
    assert_eq!(collect("%d", &[Arg::I(1), Arg::I(2)]), b"1".to_vec());
    assert_eq!(collect("%s", &[Arg::S("hi"), Arg::I(1)]), b"hi".to_vec());
    // Unbekannte Spezifikatoren, auch `%n`, verbrauchen kein Argument.
    assert_eq!(collect("%n", &[]), Vec::<u8>::new());
    assert_eq!(collect("%n%d", &[Arg::I(7)]), b"7".to_vec());
    assert_eq!(collect("%q%d", &[Arg::I(7)]), b"7".to_vec());
}

#[test]
fn bf_printf_macro_works() {
    let mut buf = [0u8; 64];
    let mut pos = 0usize;
    let mut put = |byte: u8| {
        if let Some(slot) = buf.get_mut(pos) {
            *slot = byte;
            pos += 1;
        }
    };
    bf_common::bf_printf!(put, "%d %s %c %%", I(-7), S("hi"), C(b'Z'));
    assert_eq!(buf.get(..pos).unwrap_or(&[]), b"-7 hi Z %");

    let mut buf2 = [0u8; 64];
    let mut pos2 = 0usize;
    let mut put2 = |byte: u8| {
        if let Some(slot) = buf2.get_mut(pos2) {
            *slot = byte;
            pos2 += 1;
        }
    };
    bf_common::bf_printf!(put2, "%05d", I(-42),);
    assert_eq!(buf2.get(..pos2).unwrap_or(&[]), b"00-42");
}

#[test]
fn width_accepts_upper_case_a_as_ten() {
    // C: a2i prüft `digit > base`, daher gilt auch `A` als Ziffer 10.
    let mut out = Vec::new();
    bf_common::printf::format(
        &mut |c| out.push(c),
        "%1Ad",
        &[bf_common::printf::Arg::I(7)],
    );
    assert_eq!(out.len(), 20);
    assert_eq!(out.last(), Some(&b'7'));
}
