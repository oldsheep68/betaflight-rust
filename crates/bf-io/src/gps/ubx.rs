// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c
//! Protokoll UBX: liest die binären Meldungen der u-blox-Empfänger.

use bf_config::gen_pg::GpsConfig;

use super::{time, DateTime, GpsState, Satellite, SATS_LEGACY, SATS_MAX};

/// C: `PREAMBLE1`, `PREAMBLE2` (src/main/io/gps.c:133)
const PREAMBLE1: u8 = 0xB5;
const PREAMBLE2: u8 = 0x62;
/// C: `CLASS_NAV`, `CLASS_ACK`, `CLASS_CFG`, `CLASS_MON` (src/main/io/gps.c:135)
const CLASS_NAV: u8 = 0x01;
const CLASS_ACK: u8 = 0x05;
const CLASS_CFG: u8 = 0x06;
const CLASS_MON: u8 = 0x0A;
/// C: `MSG_ACK_NACK` bis `MSG_MON_VER` (src/main/io/gps.c:140)
const MSG_ACK_NACK: u8 = 0x00;
const MSG_ACK_ACK: u8 = 0x01;
const MSG_NAV_POSLLH: u8 = 0x02;
const MSG_NAV_STATUS: u8 = 0x03;
const MSG_NAV_DOP: u8 = 0x04;
const MSG_NAV_SOL: u8 = 0x06;
const MSG_NAV_PVT: u8 = 0x07;
const MSG_NAV_VELNED: u8 = 0x12;
const MSG_NAV_SVINFO: u8 = 0x30;
const MSG_NAV_SAT: u8 = 0x35;
const MSG_CFG_GNSS: u8 = 0x3E;
const MSG_MON_VER: u8 = 0x04;

/// C: `UBLOX_PAYLOAD_SIZE` (src/main/io/gps.c:2350), die grösste Meldung ist NAV-SAT
const PAYLOAD_SIZE: usize = 8 + 12 * SATS_MAX;
/// C: `UBLOX_MAX_PAYLOAD_SANITY_SIZE` (src/main/io/gps.c:2351)
const MAX_PAYLOAD_SANITY: u16 = 776;

/// C: `FIX_3D` (src/main/io/gps.c:2321)
const FIX_3D: u8 = 3;
/// C: `NAV_STATUS_FIX_VALID`, `NAV_STATUS_TIME_WEEK_VALID`, `NAV_STATUS_TIME_SECOND_VALID`
/// (src/main/io/gps.c:2327)
const FIX_VALID: u8 = 1;
const TIME_WEEK_VALID: u8 = 4;
const TIME_SECOND_VALID: u8 = 8;
/// C: `NAV_VALID_DATE`, `NAV_VALID_TIME` (src/main/io/gps.c:2333)
const VALID_DATE: u8 = 1;
const VALID_TIME: u8 = 2;

/// C: `UBLOX_GNSS_ENABLE`, `UBLOX_GNSS_SBAS`, `UBLOX_GNSS_GALILEO` (src/main/io/gps.c:183)
const GNSS_ENABLE: u32 = 0x1;
const GNSS_SBAS: u8 = 0x01;
const GNSS_GALILEO: u8 = 0x02;
/// C: `SBAS_NONE` (src/main/io/gps.h:198)
const SBAS_NONE: u8 = 5;
/// C-FIX(F-065): höchstens 16 Konfigurationsblöcke, 4 + 8 * 16 = 132 Bytes Antwort
const GNSS_BLOCKS_MAX: usize = 16;

/// C: `weekDurationMs` in `calculateNavInterval` (src/main/io/gps.c:1341)
const WEEK_MS: u32 = 7 * 24 * 3600 * 1000;

/// Byte an `at`; hinter dem Pufferende 0. Innerhalb des Puffers stehen bei kurzen
/// Meldungen noch die Bytes der vorigen, der Puffer wird nie gelöscht (C-COMPAT).
fn u8_at(buf: &[u8], at: usize) -> u8 {
    buf.get(at).copied().unwrap_or(0)
}

/// C: little-endian `uint16_t` aus den Rohbytes, ohne Struktur über die Bytes zu legen
fn u16_at(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([u8_at(buf, at), u8_at(buf, at + 1)])
}

/// C: little-endian `uint32_t` aus den Rohbytes
fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([
        u8_at(buf, at),
        u8_at(buf, at + 1),
        u8_at(buf, at + 2),
        u8_at(buf, at + 3),
    ])
}

/// C: little-endian `int32_t` aus den Rohbytes
fn i32_at(buf: &[u8], at: usize) -> i32 {
    u32_at(buf, at) as i32
}

/// C: `strtoul(hwVersion, NULL, 16)` in `UBLOX_parse_gps` (src/main/io/gps.c:2665).
/// Liest ab `start` bis zum ersten Nicht-Hex-Zeichen, höchstens bis zum Pufferende;
/// C liest bei durchgehend hexadezimalen Bytes über den Union-Puffer hinaus (siehe
/// Bericht). Wie glibc sättigt der Wert bei Überlauf auf `ULONG_MAX`; dabei wendet
/// glibc das Vorzeichen nicht an (der ERANGE-Zweig in `strtoul_l.c` kommt vor der
/// Negation), ohne Überlauf negiert er mit Überlauf im unsigned-Bereich. Die
/// Rückgabe kürzt auf 32 Bit, wie der Parameter `uint32_t version` von
/// `ubloxParseVersion`.
fn strtoul_hex(buf: &[u8], start: usize) -> u32 {
    let byte = |i: usize| buf.get(i).copied().unwrap_or(0);
    let mut i = start;
    // Führende Leerzeichen überspringen
    while matches!(byte(i), b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
        i += 1;
    }
    // Vorzeichen
    let negative = match byte(i) {
        b'+' => {
            i += 1;
            false
        }
        b'-' => {
            i += 1;
            true
        }
        _ => false,
    };
    // 0x-Präfix nur, wenn eine Hexziffer folgt; sonst zählt die 0 als Ziffer
    if byte(i) == b'0' && (byte(i + 1) | 0x20) == b'x' && byte(i + 2).is_ascii_hexdigit() {
        i += 2;
    }
    let mut value = 0u64;
    let mut overflow = false;
    loop {
        let digit = match byte(i) {
            c @ b'0'..=b'9' => u64::from(c - b'0'),
            c @ b'a'..=b'f' => u64::from(c - b'a') + 10,
            c @ b'A'..=b'F' => u64::from(c - b'A') + 10,
            _ => break,
        };
        // glibc erkennt den Überlauf je Ziffer; ab dann gilt ULONG_MAX, weitere
        // Ziffern ändern den Wert nicht mehr.
        if !overflow {
            match value.checked_mul(16).and_then(|v| v.checked_add(digit)) {
                Some(v) => value = v,
                None => overflow = true,
            }
        }
        i += 1;
    }
    if overflow {
        // glibc liefert bei Überlauf ULONG_MAX, ohne das Vorzeichen anzuwenden.
        return u64::MAX as u32;
    }
    if negative {
        value = value.wrapping_neg();
    }
    value as u32
}

/// Was eine fertig geprüfte Meldung meldet. C: Rückgabewert von `UBLOX_parse_gps`
/// und die Seiteneffekte, die der Aufrufer braucht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UbxEvent {
    /// Position und Geschwindigkeit sind neu. C: Rückgabewert true
    Solution,
    /// MON-VER: `hwVersion` als Hexzahl gelesen (strtoul)
    Version(u32),
    /// CFG-GNSS: Antwort mit [`Ubx::gnss_reply`] bilden
    Gnss,
    /// ACK-ACK und ACK-NACK mit `ubxAck.msgId`
    Ack { msg_id: u8, accepted: bool },
}

/// C: `ubxFrameParseState_e` (src/main/io/gps.c:2383)
#[derive(Clone, Copy, PartialEq)]
enum ParseState {
    Sync1,
    Sync2,
    Class,
    Id,
    LenLsb,
    LenMsb,
    Payload,
    ChecksumA,
    ChecksumB,
}

/// Zustand des UBX-Lesers. C: die `static`-Variablen von `gpsNewFrameUBLOX`
/// (src/main/io/gps.c:2354) und die Modulvariablen `ubxHaveNew…` (src/main/io/gps.c:2338).
pub struct Ubx {
    /// C: `ubxFrameParseState`
    state: ParseState,
    /// C: `ubxRcvMsgClass`
    class: u8,
    /// C: `ubxRcvMsgID`
    id: u8,
    /// C: `ubxRcvMsgPayloadLength`
    length: u16,
    /// C: `ubxFrameParsePayloadCounter`
    counter: u16,
    /// C: `ubxRcvMsgPayload`; wird nie gelöscht, kurze Meldungen lassen Reste
    /// der vorigen stehen (C-COMPAT)
    payload: [u8; PAYLOAD_SIZE],
    /// C: `ubxRcvMsgChecksumA`
    checksum_a: u8,
    /// C: `ubxRcvMsgChecksumB`
    checksum_b: u8,
    /// C: `ubloxParsingAlmostDone` (src/main/io/gps.c:1500)
    almost_done: bool,
    /// C: `ubxHaveNewValidFix`
    new_valid_fix: bool,
    /// C: `ubxHaveNewPosition`
    new_position: bool,
    /// C: `ubxHaveNewSpeed`
    new_speed: bool,
    /// Letzte gültige Uhrzeit für [`Ubx::take_time`]. C: `setRtcDateTimeFromGps`
    /// (src/main/io/gps.c:2567); ob die Uhr schon steht, weiss der Aufrufer.
    pending_time: Option<DateTime>,
}

impl Default for Ubx {
    fn default() -> Self {
        Self::new()
    }
}

impl Ubx {
    /// C: Anfangswerte der `static`-Variablen (src/main/io/gps.c:2338, 2394)
    pub const fn new() -> Self {
        Self {
            state: ParseState::Sync1,
            class: 0,
            id: 0,
            length: 0,
            counter: 0,
            payload: [0; PAYLOAD_SIZE],
            checksum_a: 0,
            checksum_b: 0,
            almost_done: false,
            new_valid_fix: false,
            new_position: false,
            new_speed: false,
            pending_time: None,
        }
    }

    /// Ein Byte vom Empfänger. C: `gpsNewFrameUBLOX` (src/main/io/gps.c:2812)
    pub fn push(&mut self, byte: u8, gps: &mut GpsState) -> Option<UbxEvent> {
        self.almost_done = false;

        // Schnellpfad für Nutzdaten, in C vor dem switch (src/main/io/gps.c:2819)
        if self.state == ParseState::Payload {
            self.checksum_a = self.checksum_a.wrapping_add(byte);
            self.checksum_b = self.checksum_b.wrapping_add(self.checksum_a);
            if self.counter < PAYLOAD_SIZE as u16 {
                // Nur bis zur Puffergrösse speichern, geprüft wird jedes Byte
                if let Some(slot) = self.payload.get_mut(usize::from(self.counter)) {
                    *slot = byte;
                }
            }
            self.counter += 1;
            if self.counter >= self.length {
                self.state = ParseState::ChecksumA;
            }
            return None;
        }

        match self.state {
            ParseState::Sync1 => {
                if byte == PREAMBLE1 {
                    self.state = ParseState::Sync2;
                }
            }
            ParseState::Sync2 => {
                if byte == PREAMBLE2 {
                    self.state = ParseState::Class;
                } else if byte != PREAMBLE1 {
                    // Fehlstart; bei PREAMBLE1 bleibt der Zustand, es könnten zwei folgen
                    self.state = ParseState::Sync1;
                }
            }
            ParseState::Class => {
                self.checksum_a = byte;
                self.checksum_b = byte;
                self.class = byte;
                self.state = ParseState::Id;
            }
            ParseState::Id => {
                self.checksum_a = self.checksum_a.wrapping_add(byte);
                self.checksum_b = self.checksum_b.wrapping_add(self.checksum_a);
                self.id = byte;
                self.state = ParseState::LenLsb;
            }
            ParseState::LenLsb => {
                self.checksum_a = self.checksum_a.wrapping_add(byte);
                self.checksum_b = self.checksum_b.wrapping_add(self.checksum_a);
                self.length = u16::from(byte);
                self.state = ParseState::LenMsb;
            }
            ParseState::LenMsb => {
                self.checksum_a = self.checksum_a.wrapping_add(byte);
                self.checksum_b = self.checksum_b.wrapping_add(self.checksum_a);
                self.length += u16::from(byte) << 8;
                if self.length == 0 {
                    // Keine Nutzdaten, direkt zur Prüfsumme
                    self.state = ParseState::ChecksumA;
                } else if self.length > MAX_PAYLOAD_SANITY {
                    // Unplausible Länge: Rest der Meldung nicht lesen, neu suchen
                    self.state = if byte == PREAMBLE1 {
                        ParseState::Sync2
                    } else {
                        ParseState::Sync1
                    };
                } else {
                    self.counter = 0;
                    self.state = ParseState::Payload;
                }
            }
            ParseState::Payload => {}
            ParseState::ChecksumA => {
                if self.checksum_a == byte {
                    self.state = ParseState::ChecksumB;
                    self.almost_done = true;
                } else {
                    self.state = if byte == PREAMBLE1 {
                        ParseState::Sync2
                    } else {
                        ParseState::Sync1
                    };
                }
            }
            ParseState::ChecksumB => {
                if self.checksum_b == byte {
                    // Vollständige Meldung erhalten
                    self.state = ParseState::Sync1;
                    return self.parse_message(gps);
                }
                self.state = if byte == PREAMBLE1 {
                    ParseState::Sync2
                } else {
                    ParseState::Sync1
                };
            }
        }
        None
    }

    /// C: `ubloxParsingAlmostDone` (src/main/io/gps.c:1500): Prüfsumme A stimmte,
    /// es fehlt nur noch Prüfsumme B.
    pub fn almost_done(&self) -> bool {
        self.almost_done
    }

    /// Uhrzeit aus der letzten Meldung mit gültigem Datum; danach `None`, bis die
    /// nächste Meldung `setRtcDateTimeFromGps` erreicht. C: `setRtcDateTimeFromGps`
    /// (src/main/io/gps.c:2567) wird nach NAV-PVT, NAV-SOL und NAV-VELNED aufgerufen
    /// und stellt die Uhr nur, wenn sie noch nicht steht und `date_valid` gesetzt ist;
    /// hier wird jede solche Gelegenheit gemerkt, die Entscheidung bleibt beim Aufrufer.
    pub fn take_time(&mut self) -> Option<DateTime> {
        self.pending_time.take()
    }

    /// Nutzdaten der Antwort auf CFG-GNSS: SBAS nach `sbasMode`, Galileo nach
    /// `gps_ublox_use_galileo`; Länge zurück. C: Fall `CLSMSG(CLASS_CFG, MSG_CFG_GNSS)`
    /// in `UBLOX_parse_gps` (src/main/io/gps.c:2761).
    ///
    /// C-FIX(F-065): `numConfigBlocks` auf 16 begrenzt; C lief die Schleife bis 255
    /// und schrieb über den Stapelpuffer `tx_buffer` (132 Bytes) hinaus.
    pub fn gnss_reply(&self, cfg: &GpsConfig, out: &mut [u8; 132]) -> usize {
        let blocks = usize::from(u8_at(&self.payload, 3)).min(GNSS_BLOCKS_MAX);
        // Durch die Begrenzung passen Kopie und Schleife immer in die 132 Bytes
        let message_size = 4 + 8 * blocks;
        out[..message_size].copy_from_slice(&self.payload[..message_size]);
        for i in 0..blocks {
            let base = 4 + 8 * i;
            let gnss_id = u8_at(&self.payload, base);
            let flags_at = base + 4;
            let mut flags = u32_at(&self.payload, flags_at);
            if gnss_id == GNSS_SBAS && cfg.sbasMode == SBAS_NONE {
                flags &= !GNSS_ENABLE; // SBAS ausschalten
            }
            if gnss_id == GNSS_GALILEO {
                if cfg.gps_ublox_use_galileo != 0 {
                    flags |= GNSS_ENABLE; // Galileo einschalten
                } else {
                    flags &= !GNSS_ENABLE; // Galileo ausschalten
                }
            }
            out[flags_at..flags_at + 4].copy_from_slice(&flags.to_le_bytes());
        }
        message_size
    }

    /// C: `UBLOX_parse_gps` (src/main/io/gps.c:2582)
    fn parse_message(&mut self, gps: &mut GpsState) -> Option<UbxEvent> {
        let mut event = None;
        match (self.class, self.id) {
            (CLASS_NAV, MSG_NAV_PVT) => self.parse_pvt(gps),
            (CLASS_NAV, MSG_NAV_SAT) => self.parse_sat(gps),
            (CLASS_MON, MSG_MON_VER) => {
                // hwVersion steht ab Byte 30 im Payload (src/main/io/gps.h:297)
                event = Some(UbxEvent::Version(strtoul_hex(&self.payload, 30)));
            }
            (CLASS_NAV, MSG_NAV_POSLLH) => self.parse_posllh(gps),
            (CLASS_NAV, MSG_NAV_STATUS) => self.parse_status(gps),
            (CLASS_NAV, MSG_NAV_DOP) => self.parse_dop(gps),
            (CLASS_NAV, MSG_NAV_SOL) => self.parse_sol(gps),
            (CLASS_NAV, MSG_NAV_VELNED) => self.parse_velned(gps),
            (CLASS_NAV, MSG_NAV_SVINFO) => self.parse_svinfo(gps),
            (CLASS_CFG, MSG_CFG_GNSS) => event = Some(UbxEvent::Gnss),
            (CLASS_ACK, MSG_ACK_ACK) => {
                event = Some(UbxEvent::Ack {
                    msg_id: u8_at(&self.payload, 1),
                    accepted: true,
                });
            }
            (CLASS_ACK, MSG_ACK_NACK) => {
                event = Some(UbxEvent::Ack {
                    msg_id: u8_at(&self.payload, 1),
                    accepted: false,
                });
            }
            // Unbekannte Meldung: C bricht hier ab, ohne die Flags zu prüfen
            _ => return None,
        }

        // Nur mit neuer Position und Geschwindigkeit gilt die Lösung als neu,
        // damit keine alten Daten verwendet werden (src/main/io/gps.c:2803).
        // Die Flags werden nur hier gemeinsam zurückgesetzt; darum kann vor einer
        // Meldung höchstens eines der beiden gesetzt sein. NAV-PVT, -POSLLH und
        // -VELNED liefern allein `Solution`, die anderen Meldungen nie.
        if self.new_position && self.new_speed {
            self.new_position = false;
            self.new_speed = false;
            return Some(UbxEvent::Solution);
        }
        event
    }

    /// C: Fall NAV-PVT in `UBLOX_parse_gps` (src/main/io/gps.c:2590)
    fn parse_pvt(&mut self, gps: &mut GpsState) {
        let (
            time_ms,
            year,
            month,
            day,
            hour,
            min,
            sec,
            valid,
            nano,
            fix_type,
            flags,
            num_sv,
            lon,
            lat,
            h_msl,
            h_acc,
            v_acc,
            vel_n,
            vel_e,
            vel_d,
            g_speed,
            head_mot,
            s_acc,
            head_acc,
            p_dop,
        ) = {
            let p = &self.payload;
            (
                u32_at(p, 0),
                u16_at(p, 4),
                u8_at(p, 6),
                u8_at(p, 7),
                u8_at(p, 8),
                u8_at(p, 9),
                u8_at(p, 10),
                u8_at(p, 11),
                i32_at(p, 16),
                u8_at(p, 20),
                u8_at(p, 21),
                u8_at(p, 23),
                i32_at(p, 24),
                i32_at(p, 28),
                i32_at(p, 36),
                u32_at(p, 40),
                u32_at(p, 44),
                i32_at(p, 48),
                i32_at(p, 52),
                i32_at(p, 56),
                i32_at(p, 60),
                i32_at(p, 64),
                u32_at(p, 68),
                u32_at(p, 72),
                u16_at(p, 76),
            )
        };
        self.new_valid_fix = (flags & FIX_VALID) != 0 && fix_type == FIX_3D;
        gps.data.time = time_ms;
        calculate_nav_interval(gps);
        gps.data.lon = lon;
        gps.data.lat = lat;
        gps.data.alt_cm = h_msl / 10; // Höhe in cm
        gps.set_fix(self.new_valid_fix);
        self.new_position = true;
        gps.data.num_sat = num_sv;
        gps.data.h_acc = h_acc;
        gps.data.v_acc = v_acc;
        gps.data.s_acc = s_acc;
        gps.data.head_acc = head_acc;
        // gSpeed & velD sind mm/s (int32_t), speed_3d in cm/s (uint16_t)
        let gs = g_speed as f32;
        let vd = vel_d as f32;
        gps.data.speed_3d = (libm::sqrtf(gs * gs + vd * vd) * 0.1) as u32 as u16; // mm/s -> cm/s
                                                                                  // 2D-Geschwindigkeit für NAV-PVT, wenn NAV-VELNED fehlt (mm/s -> cm/s)
        gps.data.ground_speed = (g_speed / 10) as u16;
        // Kurs 2D: deg * 100000 auf deg * 10 umgerechnet
        gps.data.ground_course = (head_mot / 10000) as u16;
        gps.data.pdop = p_dop;
        // NAV-PVT liefert kein hDOP/vDOP; aus pDOP geschätzt (pDOP >= hDOP/vDOP)
        gps.data.hdop = p_dop;
        gps.data.vdop = p_dop;
        gps.data.velocity = [
            (vel_n / 10) as i16,
            (vel_e / 10) as i16,
            (vel_d / 10) as i16,
        ];
        self.new_speed = true;
        // Datum und Uhrzeit für die Telemetrie, Nanosekunden-Korrektur nach u-blox.
        // Ist das Datum ungültig, ändert sich nur das Kennzeichen, die alten Zahlen
        // bleiben stehen (C: `gpsDateTimeFromNavPvt`, src/main/io/gps.c:2518).
        let date_valid = (valid & VALID_DATE) != 0 && (valid & VALID_TIME) != 0;
        gps.data.date_valid = u8::from(date_valid);
        if date_valid {
            let dt = time::with_nanos(
                DateTime {
                    year,
                    month,
                    day,
                    hour,
                    min,
                    sec,
                    millis: 0,
                },
                nano,
            );
            gps.data.year = dt.year;
            gps.data.month = dt.month;
            gps.data.day = dt.day;
            gps.data.hour = dt.hour;
            gps.data.min = dt.min;
            gps.data.sec = dt.sec;
            gps.data.millis = dt.millis;
        }
        self.arm_time(gps);
    }

    /// C: Fall NAV-SAT in `UBLOX_parse_gps` (src/main/io/gps.c:2626)
    fn parse_sat(&mut self, gps: &mut GpsState) {
        let num_ch = usize::from(u8_at(&self.payload, 5).min(SATS_MAX as u8));
        for (i, slot) in gps.sats.iter_mut().enumerate() {
            if i < num_ch {
                // Ab Byte 8 folgen die Satelliten zu je 12 Bytes (src/main/io/gps.c:2306)
                let base = 8 + 12 * i;
                let (gnss_id, sv_id, cno, flags) = {
                    let p = &self.payload;
                    (
                        u8_at(p, base),
                        u8_at(p, base + 1),
                        u8_at(p, base + 2),
                        u32_at(p, base + 8),
                    )
                };
                *slot = Satellite {
                    chn: gnss_id,
                    svid: sv_id,
                    quality: flags as u8,
                    cno,
                };
            } else {
                *slot = Satellite {
                    chn: 255,
                    ..Satellite::default()
                };
            }
        }
        // Die Kanalzahl über 16 zeigt dem Configurator die erweiterte Liste; es wird
        // jede Meldung die volle Liste gesendet (src/main/io/gps.c:2651)
        gps.sat_count = SATS_MAX as u8;
    }

    /// C: Fall NAV-POSLLH in `UBLOX_parse_gps` (src/main/io/gps.c:2673)
    fn parse_posllh(&mut self, gps: &mut GpsState) {
        let (time_ms, lon, lat, alt_msl) = {
            let p = &self.payload;
            (u32_at(p, 0), i32_at(p, 4), i32_at(p, 8), i32_at(p, 16))
        };
        gps.data.lon = lon;
        gps.data.lat = lat;
        gps.data.alt_cm = alt_msl / 10; // Höhe in cm
        gps.data.time = time_ms;
        calculate_nav_interval(gps);
        gps.set_fix(self.new_valid_fix);
        self.new_position = true;
    }

    /// C: Fall NAV-STATUS in `UBLOX_parse_gps` (src/main/io/gps.c:2687)
    fn parse_status(&mut self, gps: &mut GpsState) {
        let (fix_type, fix_status) = {
            let p = &self.payload;
            (u8_at(p, 4), u8_at(p, 5))
        };
        self.new_valid_fix = (fix_status & FIX_VALID) != 0 && fix_type == FIX_3D;
        // NAV-STATUS löscht nur den Fix, es setzt ihn nie
        if !self.new_valid_fix {
            gps.fix = false;
        }
    }

    /// C: Fall NAV-DOP in `UBLOX_parse_gps` (src/main/io/gps.c:2697)
    fn parse_dop(&mut self, gps: &mut GpsState) {
        let (pdop, hdop, vdop) = {
            let p = &self.payload;
            (u16_at(p, 6), u16_at(p, 12), u16_at(p, 10))
        };
        gps.data.pdop = pdop;
        gps.data.hdop = hdop;
        gps.data.vdop = vdop;
    }

    /// C: Fall NAV-SOL in `UBLOX_parse_gps` (src/main/io/gps.c:2705)
    fn parse_sol(&mut self, gps: &mut GpsState) {
        let (time_ms, time_nsec, week, fix_type, fix_status, satellites) = {
            let p = &self.payload;
            (
                u32_at(p, 0),
                i32_at(p, 4),
                u16_at(p, 8) as i16,
                u8_at(p, 10),
                u8_at(p, 11),
                u8_at(p, 47),
            )
        };
        self.new_valid_fix = (fix_status & FIX_VALID) != 0 && fix_type == FIX_3D;
        // NAV-SOL löscht nur den Fix, es setzt ihn nie
        if !self.new_valid_fix {
            gps.fix = false;
        }
        gps.data.num_sat = satellites;
        // NAV-SOL hat nur Woche und Tageszeit, kein direktes Datum. Ist es ungültig,
        // ändert sich nur das Kennzeichen, die alten Zahlen bleiben stehen.
        let date_valid =
            (fix_status & TIME_SECOND_VALID) != 0 && (fix_status & TIME_WEEK_VALID) != 0;
        gps.data.date_valid = u8::from(date_valid);
        if date_valid {
            let dt = time::from_week(week, time_ms, time_nsec);
            gps.data.year = dt.year;
            gps.data.month = dt.month;
            gps.data.day = dt.day;
            gps.data.hour = dt.hour;
            gps.data.min = dt.min;
            gps.data.sec = dt.sec;
            gps.data.millis = dt.millis;
        }
        self.arm_time(gps);
    }

    /// C: Fall NAV-VELNED in `UBLOX_parse_gps` (src/main/io/gps.c:2731)
    fn parse_velned(&mut self, gps: &mut GpsState) {
        let (north, east, down, speed_3d, speed_2d, heading) = {
            let p = &self.payload;
            (
                i32_at(p, 4),
                i32_at(p, 8),
                i32_at(p, 12),
                u32_at(p, 16),
                u32_at(p, 20),
                i32_at(p, 24),
            )
        };
        gps.data.speed_3d = speed_3d as u16; // cm/s
        gps.data.ground_speed = speed_2d as u16; // cm/s
                                                 // Kurs 2D: deg * 100000 auf deg * 10 umgerechnet
        gps.data.ground_course = (heading / 10000) as u16;
        gps.data.velocity = [north as i16, east as i16, down as i16]; // cm/s
        self.new_speed = true;
        self.arm_time(gps);
    }

    /// C: Fall NAV-SVINFO in `UBLOX_parse_gps` (src/main/io/gps.c:2747)
    fn parse_svinfo(&mut self, gps: &mut GpsState) {
        let num_ch = usize::from(u8_at(&self.payload, 4).min(SATS_LEGACY as u8));
        for (i, slot) in gps.sats.iter_mut().enumerate() {
            if i < num_ch {
                // Ab Byte 8 folgen die Kanäle zu je 12 Bytes (src/main/io/gps.c:2293)
                let base = 8 + 12 * i;
                let (chn, svid, quality, cno) = {
                    let p = &self.payload;
                    (
                        u8_at(p, base),
                        u8_at(p, base + 1),
                        u8_at(p, base + 3),
                        u8_at(p, base + 4),
                    )
                };
                *slot = Satellite {
                    chn,
                    svid,
                    quality,
                    cno,
                };
            } else {
                *slot = Satellite::default();
            }
        }
        // Höchstens 16 Kanäle: daran erkennt der Configurator ein M7 oder älter
        gps.sat_count = num_ch as u8;
    }

    /// C: `setRtcDateTimeFromGps` (src/main/io/gps.c:2567): merkt die Uhrzeit, wenn
    /// `date_valid` gesetzt ist. Aufgerufen nach NAV-PVT, NAV-SOL und NAV-VELNED.
    fn arm_time(&mut self, gps: &GpsState) {
        if gps.data.date_valid != 0 {
            self.pending_time = Some(DateTime {
                year: gps.data.year,
                month: gps.data.month,
                day: gps.data.day,
                hour: gps.data.hour,
                min: gps.data.min,
                sec: gps.data.sec,
                millis: gps.data.millis,
            });
        }
    }
}

/// C: `calculateNavInterval` (src/main/io/gps.c:1338): Abstand der Navigationsmeldungen,
/// mit Überlauf der Wochenzeit am Wochenende. Der Abstand bleibt zwischen 50 ms und
/// 2,5 s, sonst gilt die Verbindung ohnehin als verloren.
fn calculate_nav_interval(gps: &mut GpsState) {
    let delta = WEEK_MS
        .wrapping_add(gps.data.time)
        .wrapping_sub(gps.last_nav_ts)
        % WEEK_MS;
    gps.last_nav_ts = gps.data.time;
    gps.nav_interval_ms = delta.clamp(50, 2500);
}
