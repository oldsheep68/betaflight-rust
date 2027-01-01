// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/huffman.c

pub use crate::huffman_table::TABLE;

/// Die Ausgabe ist voll; der letzte Aufruf zählt nicht.
///
/// C: `huffmanEncodeBufStreaming` liefert -1 (src/main/common/huffman.c:92)
pub struct Full;

/// Streaming-Zustand des Huffman-Encoders, entspricht `huffmanState_t`.
///
/// C: src/main/common/huffman.h:31 (`huffmanState_t`)
pub struct Encoder<'a> {
    out: &'a mut [u8],
    /// Index des Bytes, in das das nächste Bit kommt (`state.outByte`).
    byte: usize,
    bytes_written: u16,
    out_buf_len: u16,
    out_bit: u8,
}

impl<'a> Encoder<'a> {
    /// Startwerte wie der Aufrufer in `msp.c`: erstes Byte auf 0, `outBit = 0x80`.
    ///
    /// C: src/main/msp/msp.c:636 (`huffmanState_t state = { … }; *state.outByte = 0;`)
    pub fn new(out: &'a mut [u8]) -> Self {
        if let Some(first) = out.get_mut(0) {
            *first = 0;
        }
        Self {
            out_buf_len: out.len() as u16,
            out,
            byte: 0,
            bytes_written: 0,
            out_bit: 0x80,
        }
    }

    /// C: src/main/common/huffman.c:67 (`huffmanEncodeBufStreaming`)
    pub fn encode(&mut self, data: &[u8]) -> Result<(), Full> {
        // C sichert das Byte, in dem der Aufruf begann, und stellt es bei Überlauf wieder her.
        let saved_index = self.byte;
        let saved_byte = self.out.get(saved_index).copied();

        for (pos, &b) in data.iter().enumerate() {
            let Some(&(code_len, huff_code)) = TABLE.get(usize::from(b)) else {
                continue;
            };
            let mut test_bit = 0x8000u16;

            for jj in 0..code_len {
                if (huff_code & test_bit) != 0 {
                    if let Some(byte) = self.out.get_mut(self.byte) {
                        *byte |= self.out_bit;
                    }
                }

                test_bit >>= 1;
                self.out_bit >>= 1;
                if self.out_bit == 0 {
                    self.out_bit = 0x80;
                    self.byte += 1;
                    // C setzt auch das erste Byte hinter dem Ende auf 0; hier nur innerhalb von `out`.
                    if let Some(byte) = self.out.get_mut(self.byte) {
                        *byte = 0;
                    }
                    self.bytes_written = self.bytes_written.wrapping_add(1);
                }

                // if buffer is filled and we haven't finished compressing
                if self.bytes_written >= self.out_buf_len
                    && (pos + 1 < data.len() || jj + 1 < code_len)
                {
                    // restore savedOutByte
                    if let Some(saved) = saved_byte {
                        if let Some(byte) = self.out.get_mut(saved_index) {
                            *byte = saved;
                        }
                    }
                    return Err(Full);
                }
            }
        }

        Ok(())
    }

    /// C: state.bytesWritten, das angefangene Byte zählt nicht
    /// (src/main/common/huffman.h:33)
    pub fn bytes_written(&self) -> usize {
        self.bytes_written as usize
    }

    /// C: state.outBit (src/main/common/huffman.h:35)
    pub fn out_bit(&self) -> u8 {
        self.out_bit
    }
}
