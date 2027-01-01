// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c, src/main/common/gps_conversion.c
//! Protokoll NMEA: liest Position, Höhe, Geschwindigkeit, Genauigkeit und Satelliten aus NMEA-Sätzen.

use super::{DateTime, GpsState, SATS_LEGACY};

/// C: `NO_FRAME`, `FRAME_GGA`, `FRAME_RMC`, `FRAME_GSV`, `FRAME_GSA` (src/main/io/gps.c:1767)
const NO_FRAME: u8 = 0;
const FRAME_GGA: u8 = 1;
const FRAME_RMC: u8 = 2;
const FRAME_GSV: u8 = 3;
const FRAME_GSA: u8 = 4;

/// C: `NMEA_FIX_MODE_UNKNOWN`, `NMEA_FIX_MODE_3D` (src/main/io/gps.c:1841)
const FIX_MODE_UNKNOWN: u8 = 0;
const FIX_MODE_3D: u8 = 3;

/// C: `NMEA_FIX_MODE_TIMEOUT_MS` (src/main/io/gps.c:1865)
const FIX_MODE_TIMEOUT_MS: i32 = 2000;

/// Byte des Textpuffers; hinter dem Ende liest C eine Null, weil Index 15 nie ein Datenbyte trägt.
fn byte_at(string: &[u8; 16], i: usize) -> u8 {
    string.get(i).copied().unwrap_or(0)
}

/// 1e-7 Grad. C: src/main/common/gps_conversion.c:33 (`GPS_coord_to_degrees`); `text` endet am ersten Nullbyte oder am Ende
///
/// Alle Lesezugriffe bleiben am ersten Nullbyte stehen: Eine Null ist keine Ziffer und
/// blockiert das Weiterschalten, also lesen Reste hinter dem Feldende nie mit.
pub fn coord_to_degrees(text: &[u8]) -> u32 {
    let byte = |i: usize| text.get(i).copied().unwrap_or(0);
    // Dezimalpunkt oder Feldende suchen
    let mut sep = 0usize;
    while byte(sep).is_ascii_digit() {
        if sep >= 15 {
            return 0; // stop potential fail
        }
        sep += 1;
    }
    let mut rest = 0usize;
    let (mut degrees, mut minutes) = (0u8, 0u8);
    // Grad: alles bis auf die letzten zwei Stellen vor dem Punkt
    while sep > rest + 2 {
        if degrees != 0 {
            degrees = degrees.wrapping_mul(10);
        }
        degrees = degrees.wrapping_add(byte(rest).wrapping_sub(b'0'));
        rest += 1;
    }
    // Minuten: die letzten zwei Stellen
    while sep > rest {
        if minutes != 0 {
            minutes = minutes.wrapping_mul(10);
        }
        minutes = minutes.wrapping_add(byte(rest).wrapping_sub(b'0'));
        rest += 1;
    }
    // Bruchteil der Minuten: bis zu vier Stellen, Ergebnis in Zehntausendsteln einer Minute
    let mut fractional = 0u16;
    if byte(sep) == b'.' {
        let mut p = sep + 1;
        for _ in 0..4 {
            fractional = fractional.wrapping_mul(10);
            if byte(p).is_ascii_digit() {
                fractional = fractional.wrapping_add(u16::from(byte(p).wrapping_sub(b'0')));
                p += 1;
            }
        }
    }
    u32::from(degrees).wrapping_mul(10_000_000).wrapping_add(
        u32::from(minutes)
            .wrapping_mul(1_000_000)
            .wrapping_add(u32::from(fractional).wrapping_mul(100))
            / 6,
    )
}

/// C: src/main/io/gps.c:1812 (`grab_fields`)
///
/// Wandelt das Feld in eine Zahl; `mult` Nachkommastellen bleiben erhalten. Das Kürzen
/// schreibt eine Null in den Puffer, die alten Zeichen dahinter bleiben stehen.
fn grab_fields(src: &mut [u8; 16], mult: u8) -> u32 {
    let mut tmp = 0u32;
    let mut isneg = false;
    let mut i = 0usize;
    while byte_at(src, i) != 0 {
        if i == 0 && byte_at(src, 0) == b'-' {
            // negatives Vorzeichen, etwa bei Höhen unter dem Meeresspiegel
            isneg = true;
            i += 1;
            continue;
        }
        if byte_at(src, i) == b'.' {
            i += 1;
            if mult == 0 {
                break;
            }
            // C-FIX(F-066): `src[i + mult] = 0` nur innerhalb der 16 Bytes; ausserhalb
            // entfällt das Schreiben, das Ende des Puffers gilt als Textende.
            if let Some(slot) = src.get_mut(i + usize::from(mult)) {
                *slot = 0;
            }
        }
        tmp = tmp.wrapping_mul(10);
        let c = byte_at(src, i);
        if c.is_ascii_digit() {
            tmp = tmp.wrapping_add(u32::from(c.wrapping_sub(b'0')));
        }
        if i >= 15 {
            return 0; // out of bounds
        }
        i += 1;
    }
    if isneg {
        tmp.wrapping_neg()
    } else {
        tmp
    }
}

/// C: `gpsDataNmea_t` (src/main/io/gps.c:1848), gleiche Reihenfolge
#[derive(Clone, Copy, Default)]
struct GpsMsg {
    latitude: i32,
    longitude: i32,
    fix_quality: u8,
    fix_mode: u8,
    num_sat: u8,
    altitude_cm: i32,
    speed: u16,
    pdop: u16,
    hdop: u16,
    vdop: u16,
    ground_course: u16,
    time: u32,
    date: u32,
}

/// Zustand des NMEA-Lesers. C: die `static`-Variablen von `gpsNewFrameNMEA` (src/main/io/gps.c:2054),
/// `parseFieldNmea` (src/main/io/gps.c:1869) und die Modulvariablen `nmeaFixMode`, `nmeaFixModeTimeMs`
/// (src/main/io/gps.c:1866).
pub struct Nmea {
    /// C: `gps_msg`
    msg: GpsMsg,
    /// C: `string[16]`; behält alte Zeichen, Index 15 bleibt Null
    string: [u8; 16],
    /// C: `param`
    param: u8,
    /// C: `offset`
    offset: u8,
    /// C: `parity`
    parity: u8,
    /// C: `checksum_param`
    checksum_param: u8,
    /// C: `gps_frame`
    gps_frame: u8,
    /// C: `svMessageNum` in `parseFieldNmea`
    sv_message_num: u8,
    /// C: `nmeaFixMode`
    fix_mode: u8,
    /// C: `nmeaFixModeTimeMs`
    fix_mode_time_ms: u32,
    /// Letzte gültige Uhrzeit, die [`Nmea::take_time`] abholt. C: `rtcSetDateTime` (src/main/io/gps.c:2044)
    pending_time: Option<DateTime>,
}

impl Default for Nmea {
    fn default() -> Self {
        Self::new()
    }
}

impl Nmea {
    /// C: Anfangswerte der `static`-Variablen (src/main/io/gps.c:1866, 2054)
    pub fn new() -> Self {
        Self {
            msg: GpsMsg::default(),
            string: [0; 16],
            param: 0,
            offset: 0,
            parity: 0,
            checksum_param: 0,
            gps_frame: NO_FRAME,
            sv_message_num: 0,
            fix_mode: FIX_MODE_UNKNOWN,
            fix_mode_time_ms: 0,
            pending_time: None,
        }
    }

    /// Ein Byte vom Empfänger. `true`: neue Lösung. C: src/main/io/gps.c:2054 (`gpsNewFrameNMEA`)
    pub fn push(&mut self, byte: u8, now_ms: u32, gps: &mut GpsState) -> bool {
        let mut received = false;
        match byte {
            b'$' => {
                self.param = 0;
                self.offset = 0;
                self.parity = 0;
            }
            b',' | b'*' => {
                if let Some(slot) = self.string.get_mut(usize::from(self.offset)) {
                    *slot = 0;
                }
                if self.param == 0 {
                    // Rahmenkennung (5 Zeichen, z. B. "GPGGA", "GNGGA", "GLGGA", ...)
                    self.gps_frame = NO_FRAME;
                    if self.frame_is(b"GGA") {
                        self.gps_frame = FRAME_GGA;
                    } else if self.frame_is(b"RMC") {
                        self.gps_frame = FRAME_RMC;
                    } else if self.frame_is(b"GSV") {
                        self.gps_frame = FRAME_GSV;
                    } else if self.frame_is(b"GSA") {
                        self.gps_frame = FRAME_GSA;
                    }
                }
                // Feld auswerten und in gps_msg schreiben
                let param = self.param;
                self.parse_field(gps, param);
                self.param = self.param.wrapping_add(1);
                self.offset = 0;
                if byte == b'*' {
                    self.checksum_param = 1;
                } else {
                    self.parity ^= byte;
                }
            }
            b'\r' | b'\n' => {
                if self.checksum_param != 0 {
                    // Prüfsumme aus den zwei Zeichen nach dem '*'
                    let checksum = (16 * nibble(byte_at(&self.string, 0))
                        + nibble(byte_at(&self.string, 1)))
                        as u8;
                    if checksum == self.parity {
                        received = self.write_solution(now_ms, gps);
                    }
                }
                self.checksum_param = 0;
            }
            _ => {
                if self.offset < 15 {
                    if let Some(slot) = self.string.get_mut(usize::from(self.offset)) {
                        *slot = byte;
                    }
                    self.offset += 1;
                }
                if self.checksum_param == 0 {
                    self.parity ^= byte;
                }
            }
        }
        received
    }

    /// Uhrzeit aus dem letzten gültigen RMC-Satz mit Datum und Zeit ungleich 0; danach `None`.
    /// C: src/main/io/gps.c:2035 (`rtcSetDateTime`)
    pub fn take_time(&mut self) -> Option<DateTime> {
        self.pending_time.take()
    }

    /// C: `strcmp(&string[2], name) == 0` (src/main/io/gps.c:2075)
    fn frame_is(&self, name: &[u8]) -> bool {
        name.iter()
            .enumerate()
            .all(|(k, &b)| self.string.get(2 + k) == Some(&b))
            && self.string.get(2 + name.len()) == Some(&0)
    }

    /// C: src/main/io/gps.c:1869 (`parseFieldNmea`)
    ///
    /// Satelliten trägt es schon beim Lesen ein, vor der Prüfsumme (C-COMPAT).
    fn parse_field(&mut self, gps: &mut GpsState, idx: u8) {
        match self.gps_frame {
            FRAME_GGA => match idx {
                1 => {
                    // Uhrzeit aus den Stellen 5 und 7; bei kurzen Feldern Reste des vorigen Feldes
                    let s5 = byte_at(&self.string, 5).wrapping_sub(b'0');
                    let s7 = byte_at(&self.string, 7).wrapping_sub(b'0');
                    self.msg.time = (u32::from(s5).wrapping_mul(10).wrapping_add(u32::from(s7)))
                        .wrapping_mul(100);
                }
                2 => self.msg.latitude = coord_to_degrees(&self.string) as i32,
                3 => {
                    if byte_at(&self.string, 0) == b'S' {
                        self.msg.latitude = self.msg.latitude.wrapping_neg();
                    }
                }
                4 => self.msg.longitude = coord_to_degrees(&self.string) as i32,
                5 => {
                    if byte_at(&self.string, 0) == b'W' {
                        self.msg.longitude = self.msg.longitude.wrapping_neg();
                    }
                }
                6 => self.msg.fix_quality = grab_fields(&mut self.string, 0) as u8,
                7 => self.msg.num_sat = grab_fields(&mut self.string, 0) as u8,
                9 => {
                    // Höhe in Zentimetern. NMEA liefert die Höhe mit 1 oder 3 Nachkommastellen,
                    // sicherer ist das Abschneiden auf 0,1 m und Malnehmen mit 10.
                    self.msg.altitude_cm = grab_fields(&mut self.string, 1).wrapping_mul(10) as i32;
                }
                _ => {}
            },
            FRAME_RMC => match idx {
                1 => self.msg.time = grab_fields(&mut self.string, 2), // UTC time hhmmss.ss
                7 => {
                    // Geschwindigkeit in cm/s. C rechnet `* 5144L / 1000L` in `long`, das auf
                    // dem PC-Oracle 64 Bit hat (Probe: Feld "900000.0" ergibt 27584, in u32
                    // wäre es 3991); wie `scale_range` in bf-common bleibt es 64 Bit.
                    let knots = grab_fields(&mut self.string, 1);
                    self.msg.speed = (i64::from(knots).wrapping_mul(5144) / 1000) as u16;
                }
                8 => self.msg.ground_course = grab_fields(&mut self.string, 1) as u16, // Grad * 10
                9 => self.msg.date = grab_fields(&mut self.string, 0), // Datum ddmmyy
                _ => {}
            },
            FRAME_GSV => {
                match idx {
                    2 => {
                        // Meldungsnummer
                        self.sv_message_num = grab_fields(&mut self.string, 0) as u8;
                    }
                    3 => {
                        // Gesamtzahl sichtbarer Satelliten
                        let n = grab_fields(&mut self.string, 0);
                        gps.sat_count = n.min(SATS_LEGACY as u32) as u8;
                    }
                    _ => {}
                }
                if idx < 4 {
                    return;
                }
                // Satellitennummer im Paket, 1-4
                let sv_packet_idx = ((idx - 4) / 4).wrapping_add(1);
                // globale Satellitennummer
                let sv_sat_num = sv_packet_idx
                    .wrapping_add(4u8.wrapping_mul(self.sv_message_num.wrapping_sub(1)));
                // Parameternummer für diesen Satelliten
                let sv_sat_param = idx
                    .wrapping_sub(3)
                    .wrapping_sub(4u8.wrapping_mul(sv_packet_idx.wrapping_sub(1)));
                // C-FIX(F-064): Nummer 0 übergehen, C schreibt dort vor das Satellitenfeld.
                if sv_sat_num == 0 || sv_sat_num > SATS_LEGACY as u8 {
                    return;
                }
                let Some(sat) = gps.sats.get_mut(usize::from(sv_sat_num - 1)) else {
                    return;
                };
                match sv_sat_param {
                    1 => {
                        // SV PRN Nummer
                        sat.chn = sv_sat_num;
                        sat.svid = grab_fields(&mut self.string, 0) as u8;
                    }
                    4 => {
                        // SNR, 00 bis 99 dB (null when not tracking)
                        sat.cno = grab_fields(&mut self.string, 0) as u8;
                        sat.quality = 0; // only used by ublox
                    }
                    _ => {}
                }
            }
            FRAME_GSA => match idx {
                2 => self.msg.fix_mode = grab_fields(&mut self.string, 0) as u8,
                15 => self.msg.pdop = grab_fields(&mut self.string, 2) as u16, // pDOP * 100
                16 => self.msg.hdop = grab_fields(&mut self.string, 2) as u16, // hDOP * 100
                17 => self.msg.vdop = grab_fields(&mut self.string, 2) as u16, // vDOP * 100
                _ => {}
            },
            _ => {}
        }
    }

    /// C: src/main/io/gps.c:1989 (`writeGpsSolutionNmea`)
    fn write_solution(&mut self, now_ms: u32, gps: &mut GpsState) -> bool {
        match self.gps_frame {
            FRAME_GGA => {
                if now_ms.wrapping_sub(self.fix_mode_time_ms) as i32 > FIX_MODE_TIMEOUT_MS {
                    self.fix_mode = FIX_MODE_UNKNOWN;
                }
                // Empfänger, die kein GSA senden, melden nur die GGA-Güte
                gps.set_fix(
                    self.msg.fix_quality > 0
                        && (self.fix_mode == FIX_MODE_UNKNOWN || self.fix_mode == FIX_MODE_3D),
                );
                if gps.fix {
                    gps.data.lat = self.msg.latitude;
                    gps.data.lon = self.msg.longitude;
                    gps.data.num_sat = self.msg.num_sat;
                    gps.data.alt_cm = self.msg.altitude_cm;
                }
                let delta = 10_000u32
                    .wrapping_add(self.msg.time)
                    .wrapping_sub(gps.last_nav_ts)
                    % 10_000;
                gps.last_nav_ts = self.msg.time;
                gps.nav_interval_ms = delta.clamp(50, 2500);
                // nur ein true je GPS-Durchlauf, damit genau ein "newGpsDataReady" entsteht
                true
            }
            FRAME_GSA => {
                self.fix_mode = self.msg.fix_mode;
                self.fix_mode_time_ms = now_ms;
                gps.data.pdop = self.msg.pdop;
                gps.data.hdop = self.msg.hdop;
                gps.data.vdop = self.msg.vdop;
                false
            }
            FRAME_RMC => {
                gps.data.ground_speed = self.msg.speed;
                gps.data.ground_course = self.msg.ground_course;
                // Diese Prüfung verpasst 00:00:00.00, das ist egal - der nächste Satz gilt.
                // Ob die Uhr schon steht, weiss der Aufrufer; hier wird jede gültige Zeit gemerkt.
                if self.msg.date != 0 && self.msg.time != 0 {
                    let (date, time) = (self.msg.date, self.msg.time);
                    self.pending_time = Some(DateTime {
                        year: ((date % 100) + 2000) as u16,
                        month: ((date / 100) % 100) as u8,
                        day: ((date / 10_000) % 100) as u8,
                        hour: ((time / 1_000_000) % 100) as u8,
                        min: ((time / 10_000) % 100) as u8,
                        sec: ((time / 100) % 100) as u8,
                        // C-FIX(F-067): Hundertstel sind `time % 100`, in C steht `time & 100`
                        // (src/main/io/gps.c:2043).
                        millis: ((time % 100).wrapping_mul(10)) as u16,
                    });
                }
                false
            }
            _ => false,
        }
    }
}

/// Hexziffer des Prüfsummenbytes; `char` hat auf dem ARM kein Vorzeichen.
/// C: src/main/io/gps.c:2103, `string[0] >= 'A' ? string[0] - 'A' + 10 : string[0] - '0'`
fn nibble(c: u8) -> i32 {
    if c >= b'A' {
        i32::from(c) - i32::from(b'A') + 10
    } else {
        i32::from(c) - i32::from(b'0')
    }
}
