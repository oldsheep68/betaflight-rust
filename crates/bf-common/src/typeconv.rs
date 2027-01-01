// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/typeconversion.c

/// C: src/main/common/typeconversion.h:23
pub const FTOA_BUFFER_LENGTH: usize = 11;

/// Schreibt die Ziffern von `num` in `base` (2..=16) ab Anfang von `buf`
/// und liefert die Ziffernzahl. `buf` muss die Ziffern aufnehmen; die
/// Aufrufer dieser internen Hilfsfunktion sichern das vorab.
/// C: src/main/common/typeconversion.c:64
fn write_digits(num: u32, base: u32, uppercase: bool, buf: &mut [u8]) -> usize {
    let mut num = num;
    let mut d = 1u32;
    while num / d >= base {
        match d.checked_mul(base) {
            Some(next) => d = next,
            None => break,
        }
    }
    let mut pos = 0usize;
    while d != 0 {
        let dgt = num / d;
        let byte = if dgt < 10 {
            b'0' + dgt as u8
        } else if uppercase {
            b'A' + (dgt - 10) as u8
        } else {
            b'a' + (dgt - 10) as u8
        };
        if let Some(slot) = buf.get_mut(pos) {
            *slot = byte;
            pos += 1;
        } else {
            break;
        }
        num %= d;
        d /= base;
    }
    pos
}

/// Schreibt `num` in `base` (2..=16) ab Anfang von `out`, gefolgt von
/// einem Null-Byte, und liefert die Ziffernzahl. `out` muss 33 Byte
/// haben, `base` muss 2..=16 sein, sonst wird 0 geliefert und
/// `out` bleibt unverändert.
/// C: src/main/common/typeconversion.c:64
pub fn ui2a(num: u32, base: u32, uppercase: bool, out: &mut [u8]) -> usize {
    if out.len() < 33 || !(2..=16).contains(&base) {
        return 0;
    }
    let mut digits = [0u8; 33];
    let len = write_digits(num, base, uppercase, &mut digits);
    if let (Some(src), Some(dst)) = (digits.get(..len), out.get_mut(..len)) {
        dst.copy_from_slice(src);
    }
    if let Some(slot) = out.get_mut(len) {
        *slot = 0;
    }
    len
}

/// Schreibt `num` im Basis 10 ab Anfang von `out`, gefolgt von einem
/// Null-Byte, und liefert die Länge einschliesslich Vorzeichen.
/// `out` muss 16 Byte haben, sonst wird 0 geliefert und `out` bleibt
/// unverändert.
/// C: src/main/common/typeconversion.c:82
pub fn i2a(num: i32, out: &mut [u8]) -> usize {
    if out.len() < 16 {
        return 0;
    }
    let mut digits = [0u8; 11];
    let digit_len = write_digits(num.unsigned_abs(), 10, false, &mut digits);
    let len = digit_len + if num < 0 { 1 } else { 0 };
    let mut pos = 0usize;
    if num < 0 {
        if let Some(slot) = out.get_mut(pos) {
            *slot = b'-';
            pos += 1;
        }
    }
    if let (Some(src), Some(dst)) = (digits.get(..digit_len), out.get_mut(pos..len)) {
        dst.copy_from_slice(src);
    }
    if let Some(slot) = out.get_mut(len) {
        *slot = 0;
    }
    len
}

/// Formatiert `x` mit festen drei Nachkommastellen, mit führendem
/// Leerzeichen für positive und Vorzeichen für negative Werte.
/// Die Schreibweise entsteht aus `value = (x * 1000.0) as i32` und
/// der Auffüllung der Ziffern auf mindestens vier Stellen.
/// `out` muss für die Ausgabe plus Null-Byte Platz haben, sonst wird
/// 0 geliefert und `out` bleibt unverändert.
/// C: src/main/common/typeconversion.c:157
pub fn ftoa(x: f32, out: &mut [u8]) -> usize {
    let mut x = x;
    if x > 0.0 {
        // Rounding for x.xxx display format
        x += 0.0005;
    } else {
        x -= 0.0005;
    }

    // F-008: `as i32` sättigt; `unsigned_abs` ersetzt `abs(INT32_MIN)`.
    let value = (x * 1000.0) as i32;

    let mut int_string1 = [0u8; 11];
    let digits_len = write_digits(value.unsigned_abs(), 10, false, &mut int_string1);

    let mut int_string2 = [0u8; 16];
    let mut pos = 0usize;
    if let Some(slot) = int_string2.get_mut(pos) {
        *slot = if value >= 0 { b' ' } else { b'-' };
        pos += 1;
    }
    let mut pad = 4usize.saturating_sub(digits_len);
    while pad > 0 {
        if let Some(slot) = int_string2.get_mut(pos) {
            *slot = b'0';
            pos += 1;
        }
        pad -= 1;
    }
    if let (Some(src), Some(dst)) = (
        int_string1.get(..digits_len),
        int_string2.get_mut(pos..pos + digits_len),
    ) {
        dst.copy_from_slice(src);
        pos += digits_len;
    }

    let dp_location = pos - 3;
    let result_len = pos + 1;
    if out.len() < result_len + 1 {
        return 0;
    }
    if let (Some(src), Some(dst)) = (int_string2.get(..dp_location), out.get_mut(..dp_location)) {
        dst.copy_from_slice(src);
    }
    if let Some(slot) = out.get_mut(dp_location) {
        *slot = b'.';
    }
    if let (Some(src), Some(dst)) = (
        int_string2.get(dp_location..pos),
        out.get_mut(dp_location + 1..result_len),
    ) {
        dst.copy_from_slice(src);
    }
    if let Some(slot) = out.get_mut(result_len) {
        *slot = 0;
    }
    result_len
}

/// Byte an Position `pos`, 0 am Ende des Slice.
/// C: src/main/common/typeconversion.c:216
fn byte_at(s: &[u8], pos: usize) -> u8 {
    match s.get(pos) {
        Some(byte) => *byte,
        None => 0,
    }
}

fn is_white_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn is_valid_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

/// Parst eine Zahl (Integer, Bruch oder wissenschaftliche Schreibweise)
/// aus `s` und liefert den Wert. Ende des Slice beendet die Zahl wie
/// ein Null-Byte im C-Original. Die Rechenreihenfolge entspricht dem
/// C-Original, damit das Ergebnis bitgleich ist.
/// C: src/main/common/typeconversion.c:216
pub fn fast_a2f(s: &[u8]) -> f32 {
    let mut pos = 0usize;

    // Skip leading white space, if any.
    while is_white_space(byte_at(s, pos)) {
        pos += 1;
    }

    // Get sign, if any.
    let mut sign = 1.0f32;
    if byte_at(s, pos) == b'-' {
        sign = -1.0;
        pos += 1;
    } else if byte_at(s, pos) == b'+' {
        pos += 1;
    }

    // Get digits before decimal point or exponent, if any.
    let mut value = 0.0f32;
    while is_valid_digit(byte_at(s, pos)) {
        value = value * 10.0 + (byte_at(s, pos) - b'0') as f32;
        pos += 1;
    }

    // Get digits after decimal point, if any.
    if byte_at(s, pos) == b'.' {
        let mut pow10 = 10.0f32;
        pos += 1;
        while is_valid_digit(byte_at(s, pos)) {
            value += (byte_at(s, pos) - b'0') as f32 / pow10;
            pow10 *= 10.0;
            pos += 1;
        }
    }

    // Handle exponent, if any.
    let mut frac = false;
    let mut scale = 1.0f32;
    if byte_at(s, pos) == b'e' || byte_at(s, pos) == b'E' {
        pos += 1;

        // Get sign of exponent, if any.
        frac = false;
        if byte_at(s, pos) == b'-' {
            frac = true;
            pos += 1;
        } else if byte_at(s, pos) == b'+' {
            pos += 1;
        }

        // Get digits of exponent, if any.
        let mut expon = 0u32;
        while is_valid_digit(byte_at(s, pos)) {
            expon = expon
                .wrapping_mul(10)
                .wrapping_add((byte_at(s, pos) - b'0') as u32);
            pos += 1;
        }
        if expon > 308 {
            expon = 308;
        }

        // Calculate scaling factor.
        while expon >= 8 {
            scale *= 1E8;
            expon -= 8;
        }
        while expon > 0 {
            scale *= 10.0;
            expon -= 1;
        }
    }

    // Return signed and scaled floating point result.
    if frac {
        sign * (value / scale)
    } else {
        sign * (value * scale)
    }
}
