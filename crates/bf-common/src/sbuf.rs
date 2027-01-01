// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/streambuf.c

use crate::crc::{crc8_update, crc8_xor_update};

/// C: src/main/common/streambuf.c:29
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    overrun: bool,
}

impl<'a> Reader<'a> {
    /// C: src/main/common/streambuf.c:29
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            overrun: false,
        }
    }

    /// C: src/main/common/streambuf.c:140
    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    /// C: src/main/common/streambuf.c:101
    pub fn u8(&mut self) -> u8 {
        match self.buf.get(self.pos) {
            Some(byte) => {
                self.pos += 1;
                *byte
            }
            None => {
                self.overrun = true;
                0
            }
        }
    }

    /// C: src/main/common/streambuf.c:109
    pub fn u16(&mut self) -> u16 {
        let lo = self.u8();
        let hi = self.u8();
        (hi as u16) << 8 | lo as u16
    }

    /// C: src/main/common/streambuf.c:117
    pub fn u32(&mut self) -> u32 {
        let b0 = self.u8();
        let b1 = self.u8();
        let b2 = self.u8();
        let b3 = self.u8();
        (b3 as u32) << 24 | (b2 as u32) << 16 | (b1 as u32) << 8 | b0 as u32
    }

    /// C: src/main/common/streambuf.c:127
    pub fn data(&mut self, out: &mut [u8]) {
        let to_copy = out.len().min(self.remaining());
        if to_copy < out.len() {
            self.overrun = true;
        }
        if let (Some(src), Some(dst)) = (
            self.buf.get(self.pos..self.pos + to_copy),
            out.get_mut(..to_copy),
        ) {
            dst.copy_from_slice(src);
        }
        if let Some(rest) = out.get_mut(to_copy..) {
            rest.fill(0);
        }
        self.pos += to_copy;
    }

    /// C: src/main/common/streambuf.c:101
    pub fn overrun(&self) -> bool {
        self.overrun
    }
}

/// C: src/main/common/streambuf.c:29
pub struct Writer<'a> {
    buf: &'a mut [u8],
    pos: usize,
    overflow: bool,
}

impl<'a> Writer<'a> {
    /// C: src/main/common/streambuf.c:29
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            overflow: false,
        }
    }

    /// C: src/main/common/streambuf.c:140
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.pos
    }

    /// C: src/main/common/streambuf.c:140
    pub fn free(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    /// Freier Rest, um Daten ohne Umweg abzulegen; danach [`Self::advance`]. C: `sbufPtr`
    pub fn spare(&mut self) -> &mut [u8] {
        self.buf.get_mut(self.pos..).unwrap_or_default()
    }

    /// `n` schon über [`Self::spare`] abgelegte Bytes übernehmen. C: `sbufAdvance`
    pub fn advance(&mut self, n: usize) {
        if n > self.free() {
            self.overflow = true;
        }
        self.pos += n.min(self.free());
    }

    /// C: src/main/common/streambuf.c:36
    pub fn u8(&mut self, v: u8) {
        match self.buf.get_mut(self.pos) {
            Some(slot) => {
                *slot = v;
                self.pos += 1;
            }
            None => {
                self.overflow = true;
            }
        }
    }

    /// C: src/main/common/streambuf.c:41
    pub fn u16(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    /// C: src/main/common/streambuf.c:47
    pub fn u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    /// C: src/main/common/streambuf.c:55
    pub fn u16_be(&mut self, v: u16) {
        self.write_bytes(&v.to_be_bytes());
    }

    /// C: src/main/common/streambuf.c:61
    pub fn u32_be(&mut self, v: u32) {
        self.write_bytes(&v.to_be_bytes());
    }

    /// C: src/main/common/streambuf.c:75
    pub fn data(&mut self, d: &[u8]) {
        self.write_bytes(d);
    }

    /// C: src/main/common/streambuf.c:86
    pub fn pstring(&mut self, s: &[u8]) {
        let length = s.len().min(255);
        if self.free() < length + 1 {
            self.overflow = true;
            return;
        }
        if let Some(slot) = self.buf.get_mut(self.pos) {
            *slot = length as u8;
            self.pos += 1;
        }
        if let (Some(src), Some(dst)) = (
            s.get(..length),
            self.buf.get_mut(self.pos..self.pos + length),
        ) {
            dst.copy_from_slice(src);
            self.pos += length;
        }
    }

    /// C: src/main/common/streambuf.c:36
    pub fn overflow(&self) -> bool {
        self.overflow
    }

    /// C: src/main/common/streambuf.c:145
    pub fn as_slice(&self) -> &[u8] {
        self.buf.get(..self.pos).unwrap_or(&[])
    }

    /// C: src/main/common/streambuf.c:75
    fn write_bytes(&mut self, bytes: &[u8]) {
        if bytes.len() > self.free() {
            self.overflow = true;
            return;
        }
        if let Some(dst) = self.buf.get_mut(self.pos..self.pos + bytes.len()) {
            dst.copy_from_slice(bytes);
            self.pos += bytes.len();
        }
    }

    /// C: src/main/common/crc.c:87 (Makro `crc8_dvb_s2_sbuf_append`, crc.h:35)
    pub fn append_crc8_dvb_s2(&mut self, start: usize) {
        let range = start.min(self.pos);
        let written = self.buf.get(range..self.pos).unwrap_or(&[]);
        let crc = crc8_update(0, written, 0xD5);
        self.u8(crc);
    }

    /// C: src/main/common/crc.c:108 (`crc8_xor_sbuf_append`, crc.h:40)
    pub fn append_crc8_xor(&mut self, start: usize) {
        let range = start.min(self.pos);
        let written = self.buf.get(range..self.pos).unwrap_or(&[]);
        let crc = crc8_xor_update(0, written);
        self.u8(crc);
    }
}
