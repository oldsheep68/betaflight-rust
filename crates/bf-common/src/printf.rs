// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/printf.c

use crate::typeconv::{i2a, ui2a};

/// Argument für [`format`].
/// C: src/main/common/printf.h:20
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg<'a> {
    I(i32),
    U(u32),
    C(u8),
    S(&'a str),
}

/// C: src/main/common/typeconversion.c:91
fn a2d(ch: u8) -> i32 {
    if ch.is_ascii_digit() {
        (ch - b'0') as i32
    } else if (b'a'..=b'f').contains(&ch) {
        (ch - b'a') as i32 + 10
    } else if (b'A'..=b'F').contains(&ch) {
        (ch - b'A') as i32 + 10
    } else {
        -1
    }
}

/// Parst die Breite, die mit `first` beginnt; `pos` zeigt auf das Byte
/// nach `first`. Liefert das folgende Byte und die Breite.
/// Die Bedingung `digit > base` lässt `a`/`A` als Ziffer 10 gelten:
/// `"%5aX"` ergibt die Breite 60 und den Spezifikator `X`.
/// C: src/main/common/typeconversion.c:103
fn parse_width(first: u8, bytes: &[u8], pos: &mut usize) -> (u8, i32) {
    let mut ch = first;
    let mut num = 0i32;
    loop {
        let digit = a2d(ch);
        if !(0..=10).contains(&digit) {
            break;
        }
        num = num.wrapping_mul(10).wrapping_add(digit);
        ch = match bytes.get(*pos) {
            Some(byte) => {
                *pos += 1;
                *byte
            }
            None => 0,
        };
    }
    (ch, num)
}

/// Liest das nächste Format-Byte oder 0 am Ende.
/// C: src/main/common/printf.c:87
fn next_byte(bytes: &[u8], pos: &mut usize) -> u8 {
    match bytes.get(*pos) {
        Some(byte) => {
            *pos += 1;
            *byte
        }
        None => 0,
    }
}

/// Schreibt `bf` links aufgefüllt auf mindestens `n` Zeichen.
/// Auffüllung ist `0`, wenn `zero_pad`, sonst ` `.
/// Die Auffüllung steht vor der ganzen Zeichenkette, also auch vor
/// einem Vorzeichen: `"%05d"` mit `-42` ergibt `"00-42"`.
/// C: src/main/common/printf.c:54
fn putchw(put: &mut dyn FnMut(u8), n: i32, zero_pad: bool, bf: &[u8]) {
    let fc = if zero_pad { b'0' } else { b' ' };
    let mut remaining = n;
    for _ in bf {
        if remaining > 0 {
            remaining -= 1;
        }
    }
    while remaining > 0 {
        put(fc);
        remaining -= 1;
    }
    for &byte in bf {
        put(byte);
    }
}

/// Formatiert `fmt` wie `tfp_format` und schreibt jedes Byte über `put`.
///
/// Unterstützt `%d`, `%u`, `%x`, `%X`, `%c`, `%s` und `%%`, Breite
/// und Nullauffüllung. `l` wird wie `REQUIRE_PRINTF_LONG_SUPPORT`
/// verbraucht; auf dem Ziel ist `long` 32 Bit, daher dieselben
/// `Arg`-Typen wie ohne `l`.
///
/// Eigenheiten des C-Originals: `%c` und `%%` ignorieren die Breite;
/// `%s` füllt immer mit Leerzeichen, auch nach `0`. Unbekannte
/// Spezifikatoren geben nichts aus und verbrauchen kein Argument.
/// Bei fehlendem oder falsch typisiertem Argument wird die
/// Formatierung abgebrochen; bereits ausgegebene Zeichen bleiben.
/// C: src/main/common/printf.c:72
pub fn format(put: &mut dyn FnMut(u8), fmt: &str, args: &[Arg]) {
    let bytes = fmt.as_bytes();
    let mut pos = 0usize;
    let mut arg_pos = 0usize;
    while let Some(&ch) = bytes.get(pos) {
        pos += 1;
        if ch != b'%' {
            put(ch);
            continue;
        }
        let mut lz = false;
        let mut w = 0i32;
        let mut ch = next_byte(bytes, &mut pos);
        if ch == b'0' {
            ch = next_byte(bytes, &mut pos);
            lz = true;
        }
        if ch.is_ascii_digit() {
            let (next_ch, width) = parse_width(ch, bytes, &mut pos);
            ch = next_ch;
            w = width;
        }
        if ch == b'l' {
            ch = next_byte(bytes, &mut pos);
        }
        match ch {
            0 => return,
            b'u' => {
                let Some(arg) = args.get(arg_pos) else {
                    return;
                };
                arg_pos += 1;
                let Arg::U(value) = *arg else {
                    return;
                };
                let mut bf = [0u8; 33];
                let len = ui2a(value, 10, false, &mut bf);
                if len == 0 {
                    return;
                }
                putchw(put, w, lz, bf.get(..len).unwrap_or(&[]));
            }
            b'd' => {
                let Some(arg) = args.get(arg_pos) else {
                    return;
                };
                arg_pos += 1;
                let Arg::I(value) = *arg else {
                    return;
                };
                let mut bf = [0u8; 16];
                let len = i2a(value, &mut bf);
                if len == 0 {
                    return;
                }
                putchw(put, w, lz, bf.get(..len).unwrap_or(&[]));
            }
            b'x' | b'X' => {
                let Some(arg) = args.get(arg_pos) else {
                    return;
                };
                arg_pos += 1;
                let Arg::U(value) = *arg else {
                    return;
                };
                let mut bf = [0u8; 33];
                let len = ui2a(value, 16, ch == b'X', &mut bf);
                if len == 0 {
                    return;
                }
                putchw(put, w, lz, bf.get(..len).unwrap_or(&[]));
            }
            b'c' => {
                let Some(arg) = args.get(arg_pos) else {
                    return;
                };
                arg_pos += 1;
                let Arg::C(value) = *arg else {
                    return;
                };
                put(value);
            }
            b's' => {
                let Some(arg) = args.get(arg_pos) else {
                    return;
                };
                arg_pos += 1;
                let Arg::S(value) = *arg else {
                    return;
                };
                let bytes = value.as_bytes();
                let end = bytes
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(bytes.len());
                putchw(put, w, false, bytes.get(..end).unwrap_or(&[]));
            }
            b'%' => {
                put(b'%');
            }
            _ => {}
        }
    }
}

/// `bf_printf!(put, "fmt", I(1), S("x"))` ruft [`format`] mit
/// `&mut put` und den Argumenten auf. Die Varianten `I`, `U`, `C`
/// und `S` werden zu [`Arg`] aufgelöst.
/// C: src/main/common/printf.h:20
#[macro_export]
macro_rules! bf_printf {
    ($put:expr, $fmt:expr) => {
        $crate::printf::format(&mut $put, $fmt, &[])
    };
    ($put:expr, $fmt:expr, $($kind:ident($value:expr)),+) => {
        $crate::printf::format(
            &mut $put,
            $fmt,
            &[$($crate::printf::Arg::$kind($value)),*],
        )
    };
    ($put:expr, $fmt:expr, $($kind:ident($value:expr)),+,) => {
        $crate::printf::format(
            &mut $put,
            $fmt,
            &[$($crate::printf::Arg::$kind($value)),*],
        )
    };
}
