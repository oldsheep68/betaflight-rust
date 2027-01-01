// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/pwm_output_dshot_shared.c
// und src/platform/common/stm32/dshot_dpwm.c

//! DShot mit Timer-DMA: die Antwort des Reglers aus den Zeitpunkten der Flanken
//! dekodieren und die Zeichen für Proshot in den DMA-Puffer schreiben.
//!
//! Die Flanken stammen aus dem Capture-DMA des Timers (16 Takte je Bit), die
//! Dekodierung entspricht `decodeTelemetryPacket`, die Proshot-Zeichen
//! `loadDmaBufferProshot`. Registerzugriffe sind nicht Teil dieses Moduls.

/// Meldung ungültig (C: `DSHOT_TELEMETRY_INVALID`).
///
/// C: src/main/drivers/dshot.h:40
pub const DSHOT_TELEMETRY_INVALID: u32 = 0xffff;

/// Grundwert eines Zeichens in Takten (C: `PROSHOT_BASE_SYMBOL`, 1 µs).
///
/// C: src/platform/common/stm32/dshot_dpwm.h:39
pub const PROSHOT_BASE_SYMBOL: u32 = 24;

/// Takte je Bit innerhalb eines Zeichens (C: `PROSHOT_BIT_WIDTH`).
///
/// C: src/platform/common/stm32/dshot_dpwm.h:40
pub const PROSHOT_BIT_WIDTH: u32 = 3;

/// Wörter im DMA-Puffer für Proshot: vier Zeichen und zwei Pausen
/// (C: `PROSHOT_DMA_BUFFER_SIZE`).
///
/// C: src/platform/common/stm32/dshot_dpwm.h:57
pub const PROSHOT_DMA_BUFFER_SIZE: usize = 6;

/// GCR-Tabelle: 5-Bit-Code auf Nibble; ungültige Codes ergeben hier 0, die
/// Prüfsumme verwirft das Paket danach (anders als im Bitbang-Decoder, dort
/// gilt für ungültige Codes 0xffffffff).
///
/// C: src/platform/common/stm32/pwm_output_dshot_shared.c:239 (decode)
#[rustfmt::skip]
const DECODE: [u32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 10, 11, 0, 13, 14, 15,
    0, 0, 2, 3, 0, 5, 6, 7, 0, 0, 8, 1, 0, 4, 12, 0,
];

/// Ein GCR-Code (5 Bit) auf sein Nibble; der Index ist durch `& 0x1f` auf
/// 0..31 begrenzt.
///
/// C: src/platform/common/stm32/pwm_output_dshot_shared.c:239 (decode)
fn decode_nibble(code: u32) -> u32 {
    DECODE.get((code & 0x1f) as usize).copied().unwrap_or(0)
}

/// Dekodiert die Meldung aus den Zeitpunkten der Flanken (16 Takte je Bit);
/// 0xFFFF bedeutet ungültig. Weniger als zwei Flanken ergeben 0xFFFF (C liest
/// bei `count == 0` sogar `buffer[0]` ausserhalb, das ist dort undefiniert).
///
/// C: src/platform/common/stm32/pwm_output_dshot_shared.c:198 (decodeTelemetryPacket)
pub fn decode_edges(edges: &[u32]) -> u32 {
    let count = edges.len();
    let Some((&first, rest)) = edges.split_first() else {
        return DSHOT_TELEMETRY_INVALID;
    };
    if rest.is_empty() {
        return DSHOT_TELEMETRY_INVALID;
    }
    let mut value = 0u32;
    let mut old_value = first;
    let mut bits = 0i32;
    // Level after the first (always falling) edge is 0; toggled on each edge.
    let mut level = 0i32;
    let mut i = 1usize;
    while i <= count {
        let len: i32;
        // Flanke i; in der letzten Runde (i == count) gibt es keine mehr.
        let mut new_old = None;
        if i < count {
            let Some(&edge) = edges.get(i) else {
                break; // i < count, daher unerreichbar
            };
            let diff = edge.wrapping_sub(old_value) as i32;
            if bits >= 21 {
                break; // all bits consumed
            }
            len = diff.wrapping_add(8) / 16;
            if len <= 0 {
                break; // guard UB: 1 << (len-1) undefined when len <= 0
            }
            if len > 31 {
                // C: `value <<= len` und `1 << (len - 1)` schieben hier über die
                // Wortbreite hinaus, das ist undefiniert; als 0xFFFF melden.
                return DSHOT_TELEMETRY_INVALID;
            }
            level ^= 1;
            new_old = Some(edge);
        } else {
            // Only pad trailing 1s when the final run is high (level==1).
            // level==0 means the pullup return-to-idle may have been captured
            // as a spurious extra edge; skip padding so the bits != 21 check
            // below rejects the packet (returns 0xffff / DSHOT_TELEMETRY_INVALID).
            len = 21 - bits;
            if len <= 0 || level == 0 {
                break; // done or spurious pullup edge
            }
        }
        value <<= len as u32;
        value |= 1u32 << (len - 1) as u32;
        if let Some(edge) = new_old {
            old_value = edge;
        }
        bits += len;
        i += 1;
    }
    if bits != 21 {
        return DSHOT_TELEMETRY_INVALID;
    }

    let mut decoded = decode_nibble(value);
    decoded |= decode_nibble(value >> 5) << 4;
    decoded |= decode_nibble(value >> 10) << 8;
    decoded |= decode_nibble(value >> 15) << 12;

    let mut csum = decoded;
    csum ^= csum >> 8; // xor bytes
    csum ^= csum >> 4; // xor nibbles

    if (csum & 0xf) != 0xf {
        return DSHOT_TELEMETRY_INVALID;
    }

    decoded >> 4
}

/// Schreibt `word` an die Stelle `offset + i * stride` des Puffers; liegt die
/// Stelle ausserhalb, geschieht nichts (in C undefiniert).
fn put(out: &mut [u32], offset: usize, i: usize, stride: usize, word: u32) {
    if let Some(slot) = i
        .checked_mul(stride)
        .and_then(|step| offset.checked_add(step))
        .and_then(|index| out.get_mut(index))
    {
        *slot = word;
    }
}

/// Schreibt vier Zeichen und zwei Pausen für Proshot in den DMA-Puffer:
/// höchstwertiges Nibble zuerst, je Zeichen `PROSHOT_BASE_SYMBOL + nibble *
/// PROSHOT_BIT_WIDTH`, danach zwei Nullen, die den letzten Puls beenden.
/// `stride` ist der Abstand der Wörter (1 oder 4 bei Burst über vier Kanäle),
/// `offset` der Versatz im Puffer; alle anderen Plätze bleiben unverändert.
///
/// C: src/platform/common/stm32/dshot_dpwm.c:70 (loadDmaBufferProshot)
pub fn load_proshot(packet: u16, stride: usize, offset: usize, out: &mut [u32]) {
    let mut packet = packet;
    for i in 0..4usize {
        // Most significant nibble first
        let word = PROSHOT_BASE_SYMBOL + u32::from((packet & 0xF000) >> 12) * PROSHOT_BIT_WIDTH;
        put(out, offset, i, stride, word);
        packet <<= 4; // Shift 4 bits
    }
    for i in 4..PROSHOT_DMA_BUFFER_SIZE {
        put(out, offset, i, stride, 0);
    }
}
