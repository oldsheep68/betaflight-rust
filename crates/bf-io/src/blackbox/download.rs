// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c

//! Aufzeichnung über MSP auslesen: Übersicht und Lesen mit und ohne Kompression.
//!
//! Die Antworten entsprechen `serializeDataflashSummaryReply` und
//! `serializeDataflashReadReply` (src/main/msp/msp.c:550-672), die Anfrage
//! `mspFcDataFlashReadCommand` (msp.c:3034-3055). Der Speicher steht hinter
//! [`LogStore`]; `bf-drivers::flash::flashfs::FlashFs` mit seinem Bus erfüllt
//! das Trait beim Aufrufer. Das Löschen (`MSP_DATAFLASH_ERASE`) löst der
//! Aufrufer über `blackboxEraseAll` aus, hier steht nur die Befehlsnummer.

use bf_common::sbuf::{Reader, Writer};

use crate::huffman::Encoder;

/// C: src/main/msp/msp_protocol.h:141 (`MSP_DATAFLASH_READ`)
pub const MSP_DATAFLASH_READ: u16 = 71;

/// C: src/main/msp/msp_protocol.h:142 (`MSP_DATAFLASH_ERASE`)
pub const MSP_DATAFLASH_ERASE: u16 = 72;

/// C: src/main/msp/msp.c:198 (`MSP_FLASHFS_FLAG_READY`)
const MSP_FLASHFS_FLAG_READY: u8 = 1;

/// C: src/main/msp/msp.c:199 (`MSP_FLASHFS_FLAG_SUPPORTED`)
const MSP_FLASHFS_FLAG_SUPPORTED: u8 = 2;

/// C: src/main/msp/msp_serial.h:109 (`MSP_PORT_DATAFLASH_INFO_SIZE`)
const MSP_PORT_DATAFLASH_INFO_SIZE: usize = 16;

/// C: src/main/msp/msp.c:632 (`READ_BUFFER_SIZE`): Komprimiert wird in Stücken über
/// diesen Stapelpuffer, höchstens 256 Byte je Zugriff.
const READ_BUFFER_SIZE: usize = 256;

/// C: src/main/common/huffman.h:44 (`HUFFMAN_INFO_SIZE`): Grösse von
/// `huffmanInfo_s`, ein `uint16_t`.
const HUFFMAN_INFO_SIZE: usize = 2;

/// C: src/main/msp/msp.c:577 (`NO_COMPRESSION`)
const NO_COMPRESSION: u8 = 0;

/// C: src/main/msp/msp.c:578 (`HUFFMAN`)
const HUFFMAN: u8 = 1;

/// Was diese Schicht vom Flash-Dateisystem braucht.
///
/// C: src/main/io/flashfs.c
pub trait LogStore {
    /// C: `flashfsIsSupported`
    fn supported(&self) -> bool;
    /// C: `flashfsIsReady`
    fn ready(&mut self) -> bool;
    /// C: `FLASH_PARTITION_SECTOR_COUNT`
    fn sectors(&self) -> u32;
    /// C: `flashfsGetSize`
    fn size(&self) -> u32;
    /// C: `flashfsGetOffset`
    fn offset(&self) -> u32;
    /// C: `flashfsReadAbs`; gelesene Bytes, höchstens `buf.len()`
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize;
}

/// C: `flashfsReadLength` (src/main/io/flashfs.h:32)
fn flashfs_read_length(volume_size: u32, address: u32, requested: u32) -> u32 {
    if address >= volume_size {
        return 0;
    }
    let remaining = volume_size - address;
    if requested > remaining {
        remaining
    } else {
        requested
    }
}

/// Übersicht über den Datenspeicher.
///
/// C: `serializeDataflashSummaryReply` (src/main/msp/msp.c:550)
///
/// Reicht der Platz in `w` nicht für die 13 Byte der Antwort, bleibt sie leer;
/// C schreibt dort ungeprüft über das Ende hinaus (streambuf.h: "writers do not
/// check available space").
pub fn summary(store: &mut impl LogStore, w: &mut Writer) {
    const REPLY_LEN: usize = 1 + 3 * 4;
    if w.free() < REPLY_LEN {
        return;
    }
    if store.supported() {
        let mut flags = MSP_FLASHFS_FLAG_SUPPORTED;
        if store.ready() {
            flags |= MSP_FLASHFS_FLAG_READY;
        }
        w.u8(flags);
        w.u32(store.sectors());
        w.u32(store.size());
        // Effektiv die aktuelle Zahl der Bytes auf dem Volume
        w.u32(store.offset());
    } else {
        // FlashFS ist nicht konfiguriert oder das gültige Gerät wird nicht erkannt
        w.u8(0);
        w.u32(0);
        w.u32(0);
        w.u32(0);
    }
}

/// Leseanfrage auswerten und beantworten; die Nutzdaten der Anfrage stehen in `r`.
///
/// C: `mspFcDataFlashReadCommand` (src/main/msp/msp.c:3034)
pub fn read(store: &mut impl LogStore, r: &mut Reader, w: &mut Writer) {
    let data_size = r.remaining();
    let address = r.u32();
    let (read_length, allow_compression, legacy) = if data_size >= 4 + 2 {
        let length = r.u16();
        // C liest die Kompressionserlaubnis nur, wenn noch Bytes übrig sind
        let allow = r.remaining() > 0 && r.u8() != 0;
        (length, allow, false)
    } else {
        (128, false, true)
    };
    read_reply(store, address, read_length, legacy, allow_compression, w);
}

/// C: `serializeDataflashReadReply` (src/main/msp/msp.c:581)
fn read_reply(
    store: &mut impl LogStore,
    address: u32,
    size: u16,
    legacy: bool,
    allow_compression: bool,
    w: &mut Writer,
) {
    // C: (!allowCompression || useLegacyFormat) ? NO_COMPRESSION : HUFFMAN;
    // das alte Format kennt keine Kompression
    let compression = if !allow_compression || legacy {
        NO_COMPRESSION
    } else {
        HUFFMAN
    };
    // Kopf: Adresse, bei neuem Format noch Länge und Kompressionsart, bei
    // Kompression ausserdem die Zahl der unkomprimierten Bytes
    let header = if legacy {
        4
    } else if compression == NO_COMPRESSION {
        4 + 2 + 1
    } else {
        4 + 2 + 1 + HUFFMAN_INFO_SIZE
    };
    if w.free() < header {
        // Vorgabe: reicht der Platz nicht einmal für den Kopf, bleibt die Antwort leer
        return;
    }
    let free = w.free();
    let flash_size = store.size();

    // C: readLen = size; bytesRemainingInBuf = sbufBytesRemaining(dst) - 16;
    //    if (readLen > bytesRemainingInBuf) readLen = bytesRemainingInBuf;
    // (msp.c:585-589). Ist weniger als 16 Byte frei, ist bytesRemainingInBuf
    // negativ, der Vergleich darum wahr, und readLen übernimmt den negativen
    // Wert; als uint16_t läuft er über (C-Fund, siehe Bericht). C liest dann
    // bis zum Volumenende, auch über die angefragte Länge hinaus.
    let remaining = free as i64 - MSP_PORT_DATAFLASH_INFO_SIZE as i64;
    let mut read_len = u32::from(size);
    if i64::from(read_len) > remaining {
        // Wie C: int nach uint16_t, also modulo 65536.
        read_len = u32::from(remaining as i32 as u16);
    }
    // C: readLen = flashfsReadLength(flashfsSize, address, readLen); die Länge
    // wird niedriger als angefragt, wenn das Ende des Volumes erreicht ist
    read_len = flashfs_read_length(flash_size, address, read_len);
    // Sicherheitsklammer: nie mehr lesen, als hinter den Kopf passt. Reicht
    // der Platz in C dafür nicht, schreibt C über den Puffer hinaus (C-Fund);
    // hier endet die Antwort am freien Platz.
    read_len = read_len.min(u32::try_from(free - header).unwrap_or(u32::MAX));

    if legacy {
        read_legacy(store, address, size, read_len, free, w);
    } else if compression == NO_COMPRESSION {
        read_uncompressed(store, address, read_len, w);
    } else {
        read_compressed(store, address, read_len, flash_size, w);
    }
}

/// Liest bis zu `read_len` Bytes ohne Umweg an die Stelle `at` hinter dem
/// Schreibzeiger. C: `flashfsReadAbs(address, sbufPtr(dst), readLen)` (msp.c:613)
fn read_into(
    store: &mut impl LogStore,
    address: u32,
    read_len: u32,
    at: usize,
    w: &mut Writer,
) -> usize {
    match w.spare().get_mut(at..at + read_len as usize) {
        Some(buf) if !buf.is_empty() => store.read(address, buf).min(read_len as usize),
        _ => 0,
    }
}

/// C: Zweig `useLegacyFormat` in `serializeDataflashReadReply` (msp.c:596-621):
/// Adresse, Nutzdaten, dann Nullen bis zur angefragten Länge.
///
/// C füllt bis `size` auf, auch wenn weniger als 4 + `size` Byte frei sind,
/// und schreibt dabei über den Antwortpuffer hinaus (C-Fund, siehe Bericht);
/// hier endet die Auffüllung am freien Platz.
fn read_legacy(
    store: &mut impl LogStore,
    address: u32,
    size: u16,
    read_len: u32,
    free: usize,
    w: &mut Writer,
) {
    w.u32(address);
    let total = read_into(store, address, read_len, 0, w) as u32;
    w.advance(total as usize);
    // C: for (int i = bytesRead; i < size; i++) sbufWriteU8(dst, 0);
    let fill = u32::from(size).min(free.saturating_sub(4) as u32);
    for _ in 0..fill.saturating_sub(total) {
        w.u8(0);
    }
}

/// C: Zweig `!useLegacyFormat` ohne Kompression in `serializeDataflashReadReply`
/// (msp.c:596-615): Adresse, Zahl der tatsächlich gelesenen Bytes,
/// Kompressionsart 0, Nutzdaten.
fn read_uncompressed(store: &mut impl LogStore, address: u32, read_len: u32, w: &mut Writer) {
    // Kopf: Adresse, Zahl, Kompressionsart
    let total = read_into(store, address, read_len, 4 + 2 + 1, w);
    w.u32(address);
    // C trägt hier die tatsächlich gelesene Zahl nach (msp.c:609-612)
    w.u16(total as u16);
    w.u8(NO_COMPRESSION);
    w.advance(total);
}

/// C: Zweig `HUFFMAN` in `serializeDataflashReadReply` (msp.c:622-670):
/// in 256-Byte-Stücken lesen und stromartig komprimieren, bis die Ausgabe
/// voll ist oder der Speicher erschöpft.
fn read_compressed(
    store: &mut impl LogStore,
    address: u32,
    read_len: u32,
    flash_size: u32,
    w: &mut Writer,
) {
    let mut read_buf = [0u8; READ_BUFFER_SIZE];
    let head = 4 + 2 + 1 + HUFFMAN_INFO_SIZE;
    let Some(out) = w.spare().get_mut(head..head + read_len as usize) else {
        return;
    };
    // C: huffmanState_t state = { .outByte = sbufPtr(dst) + 5, .outBufLen = readLen,
    // .outBit = 0x80 }; *state.outByte = 0;  (msp.c:636-642)
    let mut encoder = Encoder::new(out);
    // C: uint16_t bytesReadTotal (läuft bei 65536 über)
    let mut total_read = 0u16;
    // C: while (state.bytesWritten < state.outBufLen && address + bytesReadTotal < flashfsSize)
    while (encoder.bytes_written() as u32) < read_len
        && address.wrapping_add(u32::from(total_read)) < flash_size
    {
        // C: MIN(sizeof(readBuffer), flashfsSize - address - bytesReadTotal)
        let remaining = flash_size
            .wrapping_sub(address)
            .wrapping_sub(u32::from(total_read));
        let want = remaining.min(READ_BUFFER_SIZE as u32) as usize;
        let Some(buf) = read_buf.get_mut(..want) else {
            break;
        };
        let n = store
            .read(address.wrapping_add(u32::from(total_read)), buf)
            .min(want);
        if n == 0 {
            // C liefe hier endlos, weil bytesReadTotal nicht voranschreitet
            //
            // C-FIX(F-135)
            break;
        }
        let Some(chunk) = read_buf.get(..n) else {
            break;
        };
        // C: status == -1 (Überlauf) → Abbruch
        if encoder.encode(chunk).is_err() {
            break;
        }
        total_read = total_read.wrapping_add(n as u16);
    }
    // C: if (state.outBit != 0x80) ++state.bytesWritten;
    let mut written = encoder.bytes_written();
    if encoder.out_bit() != 0x80 {
        written += 1;
    }
    // Kopf (msp.c:663-667), danach die Nutzdaten
    w.u32(address);
    w.u16((HUFFMAN_INFO_SIZE as u16).wrapping_add(written as u16));
    w.u8(HUFFMAN);
    w.u16(total_read);
    w.advance(written);
}
