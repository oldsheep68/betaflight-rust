// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox_encoding.c

//! Zahlenkodierung für den Flugschreiber: die Formate, die der Blackbox Explorer liest.

/// Nimmt Bytes des Flugschreibers an.
///
/// C: `blackboxWrite` (src/main/blackbox/blackbox_io.c:113)
pub trait Sink {
    fn write(&mut self, byte: u8);
}

impl<F: FnMut(u8)> Sink for F {
    fn write(&mut self, byte: u8) {
        self(byte)
    }
}

/// ZigZag-Kodierung: bildet vorzeichenbehaftete Werte so auf vorzeichenlose ab,
/// dass kleine Beträge kleine Ergebnisse liefern.
///
/// C: `zigzagEncode` (src/main/common/encoding.c:50)
fn zigzag_encode(value: i32) -> u32 {
    (value.wrapping_shl(1) ^ (value >> 31)) as u32
}

/// Schreibt eine vorzeichenlose Ganzzahl mit variabler Byte-Kodierung.
///
/// C: `blackboxWriteUnsignedVB` (src/main/blackbox/blackbox_encoding.c:89)
pub fn unsigned_vb(out: &mut impl Sink, mut value: u32) {
    // Solange dies nicht das letzte Byte ist (es können nur 7 Bit auf einmal geschrieben werden)
    while value > 127 {
        out.write((value | 0x80) as u8); // Hohes Bit bedeutet "weitere Bytes folgen"
        value >>= 7;
    }
    out.write(value as u8);
}

/// Schreibt eine vorzeichenbehaftete Ganzzahl mit ZigZag- und variabler Byte-Kodierung.
///
/// C: `blackboxWriteSignedVB` (src/main/blackbox/blackbox_encoding.c:102)
pub fn signed_vb(out: &mut impl Sink, value: i32) {
    // ZigZag-Kodierung macht den Wert immer positiv
    unsigned_vb(out, zigzag_encode(value));
}

/// Schreibt ein Feld vorzeichenbehafteter Ganzzahlen mit ZigZag- und variabler Byte-Kodierung.
///
/// C: `blackboxWriteSignedVBArray` (src/main/blackbox/blackbox_encoding.c:108)
pub fn signed_vb_array(out: &mut impl Sink, values: &[i32]) {
    for &value in values {
        signed_vb(out, value);
    }
}

/// Wie [`signed_vb_array`], aber für 16-Bit-Werte, die C vorzeichenrichtig erweitert.
///
/// C: `blackboxWriteSigned16VBArray` (src/main/blackbox/blackbox_encoding.c:115)
pub fn signed_16vb_array(out: &mut impl Sink, values: &[i16]) {
    for &value in values {
        signed_vb(out, i32::from(value));
    }
}

/// Schreibt eine 16-Bit-Ganzzahl low-byte zuerst.
///
/// C: `blackboxWriteS16` (src/main/blackbox/blackbox_encoding.c:122)
pub fn s16(out: &mut impl Sink, value: i16) {
    out.write((value & 0xFF) as u8);
    out.write(((value >> 8) & 0xFF) as u8);
}

/// Schreibt den BITS_32-Zweig: ein Kopfbyte mit je 2 Bit Selektor pro Feld
/// (0 - 8 Bit, 1 - 16 Bit, 2 - 24 Bit, 3 - 32 Bit), danach die Felder mit der
/// gewählten Byte-Anzahl, niedrigstes Byte zuerst.
///
/// C: `case BITS_32` in `blackboxWriteTag2_3S32` (src/main/blackbox/blackbox_encoding.c:195)
/// und in `blackboxWriteTag2_3SVariable` (src/main/blackbox/blackbox_encoding.c:317)
// Die Vergleiche bilden die C-Grenzen exakt ab, darum nicht als Range::contains schreiben.
#[allow(clippy::manual_range_contains)]
fn write_tag32(out: &mut impl Sink, selector: u8, values: &[i32; 3]) {
    let mut selector2 = 0u8;
    // Rückwärts kodieren, damit das erste Feld in den niedrigen Bits steht:
    for &value in values.iter().rev() {
        selector2 <<= 2;
        selector2 |= if value < 128 && value >= -128 {
            0 // BYTES_1
        } else if value < 32768 && value >= -32768 {
            1 // BYTES_2
        } else if value < 8388608 && value >= -8388608 {
            2 // BYTES_3
        } else {
            3 // BYTES_4
        };
    }

    // Die Selektoren schreiben
    out.write((selector << 6) | selector2);

    // Und nun die Werte entsprechend der gewählten Selektoren
    for &value in values.iter() {
        let bytes = selector2 & 0x03;
        selector2 >>= 2;
        out.write(value as u8);
        if bytes >= 1 {
            out.write((value >> 8) as u8);
        }
        if bytes >= 2 {
            out.write((value >> 16) as u8);
        }
        if bytes >= 3 {
            out.write((value >> 24) as u8);
        }
    }
}

/// Schreibt ein 2-Bit-Tag gefolgt von drei vorzeichenbehafteten Feldern von 2, 4, 6 oder 32 Bit.
///
/// C: `blackboxWriteTag2_3S32` (src/main/blackbox/blackbox_encoding.c:131)
// Die Vergleiche bilden die C-Grenzen exakt ab, darum nicht als Range::contains schreiben.
#[allow(clippy::manual_range_contains)]
pub fn tag2_3s32(out: &mut impl Sink, values: &[i32; 3]) {
    const BITS_2: u8 = 0;
    const BITS_4: u8 = 1;
    const BITS_6: u8 = 2;
    const BITS_32: u8 = 3;

    let [v0, v1, v2] = *values;
    let mut selector = BITS_2;

    /*
     * Wie viele Bits das grösste Feld braucht, bestimmt eines der Packschemata:
     *
     * 2 Bit pro Feld   ss11 2233,
     * 4 Bit pro Feld   ss00 1111 2222 3333
     * 6 Bit pro Feld   ss11 1111 0022 2222 0033 3333
     * 32 Bit pro Feld  sstt tttt gefolgt von Feldern verschiedener Byte-Anzahl
     */
    for &value in values.iter() {
        // Mehr als 6 Bit nötig?
        if value >= 32 || value < -32 {
            selector = BITS_32;
            break;
        }

        // Mehr als 4 Bit nötig?
        if value >= 8 || value < -8 {
            if selector < BITS_6 {
                selector = BITS_6;
            }
        } else if value >= 2 || value < -2 {
            // Mehr als 2 Bit nötig?
            if selector < BITS_4 {
                selector = BITS_4;
            }
        }
    }

    if selector == BITS_2 {
        out.write(
            ((i32::from(selector) << 6) | ((v0 & 0x03) << 4) | ((v1 & 0x03) << 2) | (v2 & 0x03))
                as u8,
        );
    } else if selector == BITS_4 {
        out.write(((i32::from(selector) << 6) | (v0 & 0x0F)) as u8);
        out.write(((v1 << 4) | (v2 & 0x0F)) as u8);
    } else if selector == BITS_6 {
        out.write(((i32::from(selector) << 6) | (v0 & 0x3F)) as u8);
        out.write(v1 as u8);
        out.write(v2 as u8);
    } else {
        write_tag32(out, selector, values);
    }
}

/// Schreibt ein 2-Bit-Tag gefolgt von drei vorzeichenbehafteten Feldern von 2, 5+5+4,
/// 8+7+7 oder 32 Bit und liefert den Selektor.
///
/// C: `blackboxWriteTag2_3SVariable` (src/main/blackbox/blackbox_encoding.c:255)
// Die Vergleiche bilden die C-Grenzen exakt ab, darum nicht als Range::contains schreiben.
#[allow(clippy::manual_range_contains)]
pub fn tag2_3s_variable(out: &mut impl Sink, values: &[i32; 3]) -> u8 {
    const BITS_2: u8 = 0;
    const BITS_554: u8 = 1;
    const BITS_877: u8 = 2;
    const BITS_32: u8 = 3;

    let [v0, v1, v2] = *values;

    /*
     * Wie viele Bits das grösste Feld braucht, bestimmt eines der Packschemata:
     *
     * 2 Bit pro Feld    ss11 2233,
     * 554 Bit pro Feld  ss11 1112 2222 3333
     * 877 Bit pro Feld  ss11 1111 1122 2222 2333 3333
     * 32 Bit pro Feld   sstt tttt gefolgt von Feldern verschiedener Byte-Anzahl
     */
    let selector = if v0 >= 256 || v0 < -256 || v1 >= 128 || v1 < -128 || v2 >= 128 || v2 < -128 {
        // Mehr als 877 Bit nötig?
        BITS_32
    } else if v0 >= 16 || v0 < -16 || v1 >= 16 || v1 < -16 || v2 >= 8 || v2 < -8 {
        // Mehr als 554 Bit nötig?
        BITS_877
    } else if v0 >= 2 || v0 < -2 || v1 >= 2 || v1 < -2 || v2 >= 2 || v2 < -2 {
        // Mehr als 2 Bit nötig?
        BITS_554
    } else {
        BITS_2
    };

    if selector == BITS_2 {
        out.write(
            ((i32::from(selector) << 6) | ((v0 & 0x03) << 4) | ((v1 & 0x03) << 2) | (v2 & 0x03))
                as u8,
        );
    } else if selector == BITS_554 {
        // 554 Bit pro Feld: ss11 1112 2222 3333
        out.write(((i32::from(selector) << 6) | ((v0 & 0x1F) << 1) | ((v1 & 0x1F) >> 4)) as u8);
        out.write((((v1 & 0x0F) << 4) | (v2 & 0x0F)) as u8);
    } else if selector == BITS_877 {
        // 877 Bit pro Feld: ss11 1111 1122 2222 2333 3333
        out.write(((i32::from(selector) << 6) | ((v0 & 0xFF) >> 2)) as u8);
        out.write((((v0 & 0x03) << 6) | ((v1 & 0x7F) >> 1)) as u8);
        out.write((((v1 & 0x01) << 7) | (v2 & 0x7F)) as u8);
    } else {
        write_tag32(out, selector, values);
    }
    selector
}

/// Schreibt ein 8-Bit-Tag gefolgt von vier vorzeichenbehafteten Feldern von 0, 4, 8 oder 16 Bit.
/// Nur die unteren 16 Bit grossen Werte werden geschrieben.
///
/// C: `blackboxWriteTag8_4S16` (src/main/blackbox/blackbox_encoding.c:377)
// Die Vergleiche bilden die C-Grenzen exakt ab, darum nicht als Range::contains schreiben.
#[allow(clippy::manual_range_contains)]
pub fn tag8_4s16(out: &mut impl Sink, values: &[i32; 4]) {
    const FIELD_ZERO: u8 = 0;
    const FIELD_4BIT: u8 = 1;
    const FIELD_8BIT: u8 = 2;
    // FIELD_16BIT = 3, der Restwert

    let mut selector = 0u8;
    // Rückwärts kodieren, damit das erste Feld in den niedrigen Bits steht:
    for &value in values.iter().rev() {
        selector <<= 2;
        selector |= if value == 0 {
            FIELD_ZERO
        } else if value < 8 && value >= -8 {
            FIELD_4BIT
        } else if value < 128 && value >= -128 {
            FIELD_8BIT
        } else {
            3 // FIELD_16BIT
        };
    }

    out.write(selector);

    let mut nibble_index = 0;
    let mut buffer = 0u8;
    for &value in values.iter() {
        let field = selector & 0x03;
        selector >>= 2;
        if field == FIELD_ZERO {
            // Nichts zu schreiben
            continue;
        }
        if field == FIELD_4BIT {
            if nibble_index == 0 {
                // Wir füllen die hohen Bits zuerst
                buffer = value.wrapping_shl(4) as u8;
                nibble_index = 1;
            } else {
                out.write(buffer | ((value & 0x0F) as u8));
                nibble_index = 0;
            }
        } else if field == FIELD_8BIT {
            if nibble_index == 0 {
                out.write(value as u8);
            } else {
                // Zuerst die hohen Bits des Wertes schreiben (Maskierung gegen Vorzeichenerweiterung)
                out.write(buffer | (((value >> 4) & 0x0F) as u8));
                // Die übrigen niedrigen Bits kommen oben in den nächsten Puffer
                buffer = value.wrapping_shl(4) as u8;
            }
        } else {
            // FIELD_16BIT
            if nibble_index == 0 {
                // Hochwertiges Byte zuerst
                out.write((value >> 8) as u8);
                out.write(value as u8);
            } else {
                // Zuerst die höchsten 4 Bits
                out.write(buffer | (((value >> 12) & 0x0F) as u8));
                // Dann die mittleren 8
                out.write((value >> 4) as u8);
                // Nur die niedrigsten 4 Bits bleiben noch übrig
                buffer = value.wrapping_shl(4) as u8;
            }
        }
    }
    // Noch etwas übrig?
    if nibble_index == 1 {
        out.write(buffer);
    }
}

/// Schreibt bis zu 8 Felder mit vorzeichenbehafteter variabler Byte-Kodierung.
/// Zuerst kommt ein 1-Byte-Kopf, der angibt, welche Felder nicht null sind (darum ist
/// die Kodierung kompakt, wenn die meisten Felder null sind). Ein einzelnes Feld hat
/// keinen Kopf, kein Feld schreibt nichts.
///
/// C: `blackboxWriteTag8_8SVB` (src/main/blackbox/blackbox_encoding.c:461)
pub fn tag8_8svb(out: &mut impl Sink, values: &[i32]) {
    let Some(&first) = values.first() else {
        return;
    };
    if values.len() == 1 {
        // Bei nur einem Feld entfällt der Kopf
        signed_vb(out, first);
        return;
    }

    // Zuerst ein Ein-Byte-Kopf, der markiert, welche Felder nicht null sind
    let mut header = 0u8;
    // Das erste Feld soll in den niedrigen Bits des Kopfs stehen
    for &value in values.iter().rev() {
        header = header.wrapping_shl(1);
        if value != 0 {
            header |= 0x01;
        }
    }
    out.write(header);

    for &value in values {
        if value != 0 {
            signed_vb(out, value);
        }
    }
}

/// Schreibt eine 32-Bit-Ganzzahl low-byte zuerst.
///
/// C: `blackboxWriteU32` (src/main/blackbox/blackbox_encoding.c:494)
pub fn u32_le(out: &mut impl Sink, value: u32) {
    out.write((value & 0xFF) as u8);
    out.write(((value >> 8) & 0xFF) as u8);
    out.write(((value >> 16) & 0xFF) as u8);
    out.write(((value >> 24) & 0xFF) as u8);
}

/// Schreibt eine Gleitkommazahl in ihrer Ganzzahlform (die Bitmuster, wie `castFloatBytesToInt`).
///
/// C: `blackboxWriteFloat` (src/main/blackbox/blackbox_encoding.c:503),
/// `castFloatBytesToInt` (src/main/common/encoding.c:31)
pub fn float(out: &mut impl Sink, value: f32) {
    u32_le(out, value.to_bits());
}
