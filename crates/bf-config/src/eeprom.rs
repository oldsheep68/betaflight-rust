// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/config_eeprom.c

use bf_common::crc::crc16_ccitt_update;
use bf_hal_api::storage::Storage;

use crate::gen_pg::PG_META;
use crate::pg::{Config, PgState};

/// C: src/main/config/config_eeprom.h:28
const EEPROM_CONF_VERSION: u8 = 178;

/// C: src/main/config/config_eeprom.c:60
const MAGIC_BE: u8 = 0xBE;

/// C: src/main/config/config_eeprom.c:51
const CRC_START_VALUE: u16 = 0xFFFF;

/// C: src/main/config/config_eeprom.c:52
const CRC_CHECK_VALUE: u16 = 0x1D0F;

/// C: src/main/config/config_eeprom.c:63
/// Kopfgrösse eines Datensatzes: `size`, `pgn`, `version`, `flags`.
const RECORD_HEADER_SIZE: usize = 6;

/// C: src/main/config/config_eeprom.c:46
/// Klassifikation im Flags-Byte; nur System-Datensätze werden geladen.
const CR_CLASSIFICATION_MASK: u8 = 0x3;

/// C: src/main/config/config_eeprom.c:326
/// Fehler beim Lesen eines Abbildes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Invalid {
    Version(u8),
    Magic,
    Structure,
    Crc,
}

/// C: src/main/config/config_eeprom.c:491
/// Fehler beim Schreiben eines Abbildes.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveError<E> {
    Storage(E),
    Verify,
}

/// C: src/main/config/config_eeprom.c:51
/// `u16` little-endian an `pos`, oder `None`, wenn die Bytes fehlen.
fn read_u16(img: &[u8], pos: usize) -> Option<u16> {
    let end = pos.checked_add(2)?;
    let bytes = img.get(pos..end)?;
    if bytes.len() == 2 {
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    } else {
        None
    }
}

/// C: src/main/config/config_eeprom.c:326
/// Version und Magic prüfen und die Struktur sowie die CRC über das
/// Abbild laufen lassen. Gibt bei Erfolg die Nutzdatenlänge
/// (Kopf, Datensätze, Abschluss und CRC) zurück.
///
/// F-011: Jede Leseposition wird mit `get(..)` geprüft; ein Abbild,
/// das knapp hinter dem Bereich endet, ist ungültig statt ein Panic.
pub fn check(img: &[u8]) -> Result<usize, Invalid> {
    let Some(version) = img.first().copied() else {
        return Err(Invalid::Structure);
    };
    if version != EEPROM_CONF_VERSION {
        return Err(Invalid::Version(version));
    }
    let Some(magic) = img.get(1).copied() else {
        return Err(Invalid::Structure);
    };
    if magic != MAGIC_BE {
        return Err(Invalid::Magic);
    }

    let mut pos = 2usize;
    let mut crc = CRC_START_VALUE;
    if let Some(header) = img.get(0..2) {
        crc = crc16_ccitt_update(crc, header);
    } else {
        return Err(Invalid::Structure);
    }

    loop {
        let Some(size) = read_u16(img, pos) else {
            return Err(Invalid::Structure);
        };
        if size == 0 {
            break;
        }
        let size_usize = size as usize;
        if size_usize < RECORD_HEADER_SIZE {
            return Err(Invalid::Structure);
        }
        let Some(end) = pos.checked_add(size_usize) else {
            return Err(Invalid::Structure);
        };
        let Some(record) = img.get(pos..end) else {
            return Err(Invalid::Structure);
        };
        crc = crc16_ccitt_update(crc, record);
        pos = end;
    }

    // Abschluss: die 2 Null-Bytes, die die Schleife gefunden hat.
    let Some(footer_end) = pos.checked_add(2) else {
        return Err(Invalid::Structure);
    };
    let Some(footer) = img.get(pos..footer_end) else {
        return Err(Invalid::Structure);
    };
    crc = crc16_ccitt_update(crc, footer);
    pos = footer_end;

    // Gespeicherte CRC als Bytes lesen (kann ungerade adressiert sein).
    let Some(crc_end) = pos.checked_add(2) else {
        return Err(Invalid::Structure);
    };
    let Some(stored_crc) = img.get(pos..crc_end) else {
        return Err(Invalid::Structure);
    };
    crc = crc16_ccitt_update(crc, stored_crc);
    pos = crc_end;

    if crc != CRC_CHECK_VALUE {
        return Err(Invalid::Crc);
    }
    Ok(pos)
}

/// C: src/main/config/config_eeprom.c:404
/// Datensatz für `pgn` mit Klassifikation `SYSTEM` suchen, erster
/// Treffer. Gibt (Position, Grösse, Version, Daten) zurück.
/// Das Abbild muss vorher mit `check` geprüft sein.
fn find_record(img: &[u8], pgn: u16) -> Option<(usize, u16, u8, &[u8])> {
    let mut pos = 2usize;
    loop {
        let size = read_u16(img, pos)?;
        if size == 0 {
            return None;
        }
        let size_usize = size as usize;
        if size_usize < RECORD_HEADER_SIZE {
            return None;
        }
        let end = pos.checked_add(size_usize)?;
        let _record = img.get(pos..end)?;
        let pgn_pos = pos.checked_add(2)?;
        let version_pos = pos.checked_add(4)?;
        let flags_pos = pos.checked_add(5)?;
        let data_start = pos.checked_add(RECORD_HEADER_SIZE)?;
        let record_pgn = read_u16(img, pgn_pos)?;
        let version = img.get(version_pos).copied()?;
        let flags = img.get(flags_pos).copied()?;
        if record_pgn == pgn && (flags & CR_CLASSIFICATION_MASK) == 0 {
            let data = img.get(data_start..end)?;
            return Some((pos, size, version, data));
        }
        pos = end;
    }
}

/// C: src/main/config/config_eeprom.c:417
/// Alle Gruppen nacheinander aus dem Abbild laden. Fehlt ein
/// Datensatz oder schlägt das Laden fehl, bleibt die Gruppe
/// zurückgesetzt und das Ergebnis ist `Ok(false)`. Der Basis-Hash
/// je Gruppe entspricht nach dem Laden den aktuellen Bytes.
/// Das Abbild muss vorher mit `check` geprüft sein.
pub fn load(img: &[u8], cfg: &mut Config) -> Result<bool, Invalid> {
    check(img)?;
    let mut success = true;
    for idx in 0..PG_META.len() {
        let Some(meta) = PG_META.get(idx) else {
            continue;
        };
        if let Some((_, _, version, data)) = find_record(img, meta.pgn) {
            if !cfg.load(idx, data, version) {
                success = false;
            }
        } else {
            cfg.reset(idx);
            success = false;
        }
    }
    cfg.mark_clean();
    Ok(success)
}

/// C: src/main/config/config_streamer.c:48
/// Wortweiser Streamer über den `Storage`: sammelt Bytes in einem
/// 4-Byte-Puffer und schreibt ihn als Wort. Das letzte Wort wird
/// mit Nullen aufgefüllt wie `config_streamer_flush`.
struct WordStreamer<'a, S: Storage> {
    st: &'a mut S,
    buf: [u8; 4],
    at: usize,
    offset: usize,
}

/// C: src/main/config/config_streamer.c:48
/// Streamer erzeugen, noch ohne `begin`.
fn streamer_new<S: Storage>(st: &mut S) -> WordStreamer<'_, S> {
    WordStreamer {
        st,
        buf: [0; 4],
        at: 0,
        offset: 0,
    }
}

/// C: src/main/config/config_streamer.c:48
/// Ein Byte in den Puffer legen, bei vollem Puffer als Wort schreiben.
fn streamer_write_byte<S: Storage>(s: &mut WordStreamer<'_, S>, byte: u8) -> Result<(), S::Error> {
    if let Some(slot) = s.buf.get_mut(s.at) {
        *slot = byte;
    }
    s.at += 1;
    if s.at == 4 {
        let word = u32::from_le_bytes(s.buf);
        s.st.write_word(s.offset, word)?;
        s.offset += 4;
        s.at = 0;
    }
    Ok(())
}

/// C: src/main/config/config_streamer.c:48
/// Bytes nacheinander schreiben.
fn streamer_write<S: Storage>(s: &mut WordStreamer<'_, S>, data: &[u8]) -> Result<(), S::Error> {
    for &byte in data {
        streamer_write_byte(s, byte)?;
    }
    Ok(())
}

/// C: src/main/config/config_streamer.c:48
/// Restpuffer mit Nullen auffüllen und als Wort schreiben.
fn streamer_flush<S: Storage>(s: &mut WordStreamer<'_, S>) -> Result<(), S::Error> {
    if s.at != 0 {
        for i in s.at..4 {
            if let Some(slot) = s.buf.get_mut(i) {
                *slot = 0;
            }
        }
        let word = u32::from_le_bytes(s.buf);
        s.st.write_word(s.offset, word)?;
        s.offset += 4;
        s.at = 0;
    }
    Ok(())
}

/// C: src/main/config/config_eeprom.c:491
/// Ein Schreibversuch: Kopf, je Gruppe ein Datensatz (Gruppen im
/// Zustand `Unported` weglassen, nie Nullen schreiben), Abschluss
/// und invertierte, hochbyte-zuerst geschriebene CRC. Gibt einen
/// Speicherfehler zurück, sonst nichts. Sperrt den Speicher auch nach
/// einem Fehler, wie `config_streamer_finish`.
fn write_once<S: Storage>(st: &mut S, cfg: &Config) -> Result<(), S::Error> {
    let written = st.begin().and_then(|()| write_image(st, cfg));
    let locked = st.finish();
    written.and(locked)
}

/// C: src/main/config/config_eeprom.c:491
/// Inhalt des Abbilds schreiben, ohne Entsperren und Sperren.
fn write_image<S: Storage>(st: &mut S, cfg: &Config) -> Result<(), S::Error> {
    let mut s = streamer_new(st);
    let header = [EEPROM_CONF_VERSION, MAGIC_BE];
    streamer_write(&mut s, &header)?;
    let mut crc = crc16_ccitt_update(CRC_START_VALUE, &header);

    for idx in 0..PG_META.len() {
        if cfg.state(idx) == PgState::Unported {
            continue;
        }
        let Some(meta) = PG_META.get(idx) else {
            continue;
        };
        let data = cfg.bytes(idx);
        let size = u16::try_from(RECORD_HEADER_SIZE + data.len()).unwrap_or(u16::MAX);
        let record_header = [
            size.to_le_bytes(),
            meta.pgn.to_le_bytes(),
            [meta.version, 0],
        ];
        for part in &record_header {
            streamer_write(&mut s, part)?;
            crc = crc16_ccitt_update(crc, part);
        }
        streamer_write(&mut s, data)?;
        crc = crc16_ccitt_update(crc, data);
    }

    let footer = [0u8, 0];
    streamer_write(&mut s, &footer)?;
    crc = crc16_ccitt_update(crc, &footer);

    // Invertierte CRC, Bytes in der Reihenfolge wie im C-Original:
    // das als `uint16_t` gelesene Wort wird little-endian geschrieben.
    let inverted = !(((crc & 0xFF) << 8) | (crc >> 8));
    streamer_write(&mut s, &inverted.to_le_bytes())?;
    streamer_flush(&mut s)
}

/// C: src/main/config/config_eeprom.c:491
/// Nur bei Änderung oder ungültigem Abbild schreiben, höchstens
/// 3 Versuche, danach mit `check` prüfen. `Ok(true)`: geschrieben und wieder unverändert,
/// `Ok(false)`: nichts geschrieben. Bei Fehler entscheidet der
/// Aufrufer; hier kein Panic.
pub fn save<S: Storage>(st: &mut S, cfg: &mut Config) -> Result<bool, SaveError<S::Error>> {
    if check(st.image()).is_ok() && !cfg.is_dirty() {
        return Ok(false);
    }
    let mut last: Option<SaveError<S::Error>> = None;
    for _ in 0..3 {
        if let Err(e) = write_once(st, cfg) {
            last = Some(SaveError::Storage(e));
            continue;
        }
        if check(st.image()).is_ok() {
            cfg.mark_clean();
            return Ok(true);
        }
        last = Some(SaveError::Verify);
    }
    match last {
        Some(e) => Err(e),
        None => Err(SaveError::Verify),
    }
}
