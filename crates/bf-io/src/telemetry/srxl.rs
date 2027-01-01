// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/srxl.c
//
// Telemetrie für Spektrum-Empfänger (SRXL und SRXL2). QOS und RPM sind Pflichtrahmen,
// dazwischen rotieren Strom, GPS-Status, GPS-Position, Videosender und Text.

use crate::data::{state_flag, FlightData};
use crate::date_time::DateTime;
use bf_common::crc::crc16_ccitt_update;
use bf_common::sbuf::Writer;
use bf_config::validate_rx::FEATURE_GPS;

/// C: `SRXL_ADDRESS_FIRST` (src/main/telemetry/srxl.c:75)
const SRXL_ADDRESS_FIRST: u8 = 0xA5;
/// C: `SRXL_ADDRESS_SECOND` (src/main/telemetry/srxl.c:76)
const SRXL_ADDRESS_SECOND: u8 = 0x80;
/// C: `SRXL_PACKET_LENGTH` (src/main/telemetry/srxl.c:77)
const SRXL_PACKET_LENGTH: u8 = 0x15;
/// C: `SRXL2_ID` (src/main/rx/srxl2.c:66)
const SRXL2_ID: u8 = 0xA6;
/// C: `TelemetrySensorData` (src/main/rx/srxl2_types.h:18)
const SRXL2_SENSOR_DATA: u8 = 0x80;
/// C: `ARRAYLEN(telemetryFrame)` (src/main/rx/srxl2.c:111)
const SRXL2_FRAME_LEN: u8 = 22;

/// C: `SRXL_FRAMETYPE_TELE_QOS` (src/main/telemetry/srxl.c:79)
const FRAMETYPE_TELE_QOS: u8 = 0x7F;
/// C: `SRXL_FRAMETYPE_TELE_RPM` (src/main/telemetry/srxl.c:80)
const FRAMETYPE_TELE_RPM: u8 = 0x7E;
/// C: `SRXL_FRAMETYPE_TELE_FP_MAH` (src/main/telemetry/srxl.c:82)
const FRAMETYPE_TELE_FP_MAH: u8 = 0x34;
/// C: `TELE_DEVICE_VTX` (src/main/telemetry/srxl.c:83)
const DEVICE_VTX: u8 = 0x0D;
/// C: `SRXL_FRAMETYPE_SID` (src/main/telemetry/srxl.c:84)
const FRAMETYPE_SID: u8 = 0x00;
/// C: `SRXL_FRAMETYPE_GPS_LOC` (src/main/telemetry/srxl.c:85)
const FRAMETYPE_GPS_LOC: u8 = 0x16;
/// C: `SRXL_FRAMETYPE_GPS_STAT` (src/main/telemetry/srxl.c:86)
const FRAMETYPE_GPS_STAT: u8 = 0x17;
/// C: `SPEKTRUM_SRXL_DEVICE_TEXTGEN` (src/main/telemetry/srxl.c:479)
const DEVICE_TEXTGEN: u8 = 0x0C;

/// C: `SPEKTRUM_TEMP_UNUSED` (src/main/telemetry/srxl.c:172)
const TEMP_UNUSED: u16 = 0x7FFF;
/// C: `SPEKTRUM_AMPS_UNUSED` (src/main/telemetry/srxl.c:431)
const AMPS_UNUSED: u16 = 0x7FFF;
/// C: `SPEKTRUM_AMPH_UNUSED` (src/main/telemetry/srxl.c:432)
const AMPH_UNUSED: u16 = 0x7FFF;
/// C: `SPEKTRUM_TIME_UNKNOWN` (src/main/telemetry/srxl.c:357)
const TIME_UNKNOWN: u32 = 0xFFFF_FFFF;
/// C: `MICROSEC_PER_MINUTE` (src/main/telemetry/srxl.c:173)
const MICROSEC_PER_MINUTE: u32 = 60_000_000;
/// C: `SPEKTRUM_MIN_RPM` (src/main/telemetry/srxl.c:177)
const MIN_RPM: u32 = 999;
/// C: `SPEKTRUM_MAX_RPM` (src/main/telemetry/srxl.c:178)
const MAX_RPM: u32 = 60_000_000;
/// C: `FP_MAH_KEEPALIVE_TIME_OUT` (src/main/telemetry/srxl.c:433)
const FP_MAH_KEEPALIVE_TIME_OUT: u32 = 2_000_000;
/// C: `VTX_KEEPALIVE_TIME_OUT` (src/main/telemetry/srxl.c:642)
const VTX_KEEPALIVE_TIME_OUT: u32 = 2_000_000;
/// C: `GPS_MIN_SAT_COUNT` (src/main/io/gps.h)
const GPS_MIN_SAT_COUNT: u8 = 4;
/// C: `GPS_DEGREES_DIVIDER` (src/main/io/gps.h:34)
const GPS_DEGREES_DIVIDER: i32 = 10_000_000;

/// C: `GPS_FLAGS_IS_NORTH_BIT` (src/main/telemetry/srxl.c:283)
const GPS_FLAG_NORTH: u8 = 0x01;
/// C: `GPS_FLAGS_IS_EAST_BIT` (src/main/telemetry/srxl.c:284)
const GPS_FLAG_EAST: u8 = 0x02;
/// C: `GPS_FLAGS_LONGITUDE_GREATER_99_BIT` (src/main/telemetry/srxl.c:285)
const GPS_FLAG_LONGITUDE_GREATER_99: u8 = 0x04;
/// C: `GPS_FLAGS_GPS_FIX_VALID_BIT` (src/main/telemetry/srxl.c:286)
const GPS_FLAG_FIX_VALID: u8 = 0x08;
/// C: `GPS_FLAGS_GPS_DATA_RECEIVED_BIT` (src/main/telemetry/srxl.c:287)
const GPS_FLAG_DATA_RECEIVED: u8 = 0x10;
/// C: `GPS_FLAGS_3D_FIX_BIT` (src/main/telemetry/srxl.c:288)
const GPS_FLAG_3D_FIX: u8 = 0x20;
/// C: `GPS_FLAGS_NEGATIVE_ALT_BIT` (src/main/telemetry/srxl.c:289)
const GPS_FLAG_NEGATIVE_ALT: u8 = 0x80;

/// C: `SPEKTRUM_SRXL_TEXTGEN_BUFFER_ROWS` (src/main/telemetry/srxl.h:25)
const TEXTGEN_BUFFER_ROWS: usize = 9;
/// C: `SPEKTRUM_SRXL_TEXTGEN_BUFFER_COLS` (src/main/telemetry/srxl.h:26)
const TEXTGEN_BUFFER_COLS: usize = 12;
/// C: `SPEKTRUM_SRXL_DEVICE_TEXTGEN_COLS` (src/main/telemetry/srxl.c:481)
const TEXTGEN_DEVICE_COLS: usize = 13;

/// C: `VTXDEV_RTC6705` (src/main/drivers/vtx_common.h:52)
const VTXDEV_RTC6705: u8 = 1;
/// C: `VTXDEV_SMARTAUDIO` (src/main/drivers/vtx_common.h:54)
const VTXDEV_SMARTAUDIO: u8 = 3;
/// C: `VTXDEV_TRAMP` (src/main/drivers/vtx_common.h:55)
const VTXDEV_TRAMP: u8 = 4;
/// C: `SPEKTRUM_VTX_REGION_NONE` (src/main/io/spektrum_vtx_control.h:78)
const VTX_REGION_NONE: u8 = 0xFF;
/// C: `spek2commonBand` (src/main/io/spektrum_vtx_control.c:49), Spektrum-Index auf gemeines Band
const SPEK2COMMON_BAND: [u8; 5] = [4, 5, 3, 2, 1];
/// C: `vtxRTC6705Pi` (src/main/io/spektrum_vtx_control.c:77)
const VTX_RTC6705_PI: [u8; 8] = [1, 1, 1, 1, 2, 2, 2, 2];
/// C: `vtxSaPi` (src/main/io/spektrum_vtx_control.c:91)
const VTX_SA_PI: [u8; 8] = [1, 1, 1, 1, 2, 3, 4, 2];
/// C: `vtxTrampPi` (src/main/io/spektrum_vtx_control.c:62)
const VTX_TRAMP_PI: [u8; 8] = [1, 1, 1, 2, 3, 4, 5, 3];

/// C: `SRXL_SCHEDULE_MANDATORY_COUNT` (src/main/telemetry/srxl.c:679)
const SCHEDULE_MANDATORY_COUNT: u8 = 2;
/// C: `SRXL_SCHEDULE_USER_COUNT` (src/main/telemetry/srxl.c:695)
const SCHEDULE_USER_COUNT: u8 = 5;
/// C: `SRXL_SCHEDULE_COUNT_MAX` (src/main/telemetry/srxl.c:696)
const SCHEDULE_COUNT_MAX: u8 = 3;

/// Was der Videosender meldet. C: collectVtxTmData
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SrxlVtx {
    /// C: vtxDevType_e: 1 RTC6705, 3 SmartAudio, 4 Tramp, 5 MSP; 0 oder 0xFF: keiner
    pub kind: u8,
    /// Band und Kanal ab 1, Leistungsstufe, Pit-Modus. `None`: mindestens einer der drei Werte fehlt
    pub state: Option<(u8, u8, u8, bool)>,
    /// C: vtxCommonLookupPowerValue, 0 wenn unbekannt
    pub power_value: u16,
}

/// Eingangswerte für einen Durchgang. C: die globalen Variablen, die `processSrxl` liest.
pub struct SrxlInput<'a> {
    pub now_us: u32,
    pub data: &'a FlightData,
    /// C: telemetryConfig()->report_cell_voltage
    pub report_cell_voltage: bool,
    /// °C, `None` ohne Messung (C ohne USE_ADC_INTERNAL)
    pub core_temperature: Option<i16>,
    /// `None`: DShot-Telemetrie aus. C: getDshotRpmAverage
    pub dshot_rpm: Option<f32>,
    /// `None`: Uhrzeit unbekannt. C: rtcGetDateTime
    pub clock: Option<DateTime>,
    pub vtx: SrxlVtx,
    /// Ein Menü ist auf dem Sender offen. C: cmsInMenu und pCurrentDisplay
    pub menu: bool,
}

/// Zuletzt gesendeter Videosender-Zustand, nach C: `vtxSent` (Umrechnung schon angewandt).
///
/// C-FUND: Das `memcmp` in C vergleicht auch das ungeinitialisierte Padding-Byte von
/// `spektrumVtx_t` und löst so sporadisch inhaltsleere Rahmen aus; Rust vergleicht nur
/// die benannten Felder.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct VtxSent {
    band: u8,
    channel: u8,
    power: u8,
    region: u8,
    pit_mode: u8,
    power_value: u16,
}

/// Zustand der Spektrum-Telemetrie. C: die statischen Variablen in srxl.c.
#[derive(Default)]
pub struct Srxl {
    /// C: `srxlScheduleIndex`
    schedule_index: u8,
    /// C: `srxlScheduleUserIndex`
    user_index: u8,
    /// C: `sentAmps`
    sent_amps: u16,
    /// C: `sentMah`
    sent_mah: u16,
    /// C: `lastTimeSentFPmAh`
    last_time_sent_fp_mah: u32,
    /// C: `lastTimeSentVtx`
    last_time_sent_vtx: u32,
    /// C: `vtxSent`
    vtx_sent: VtxSent,
    /// C: `srxlTextBuff` (9 Zeilen, übertragen werden 13 Spalten)
    text: [[u8; TEXTGEN_DEVICE_COLS]; TEXTGEN_BUFFER_ROWS],
    /// C: `lineSent`
    line_sent: [bool; TEXTGEN_BUFFER_ROWS],
    /// C: `lineNo` in srxlFrameText
    line_no: u8,
}

impl Srxl {
    /// C: spektrumTmTextGenPutChar (src/main/telemetry/srxl.c:495)
    ///
    /// Nur Zeilen unter 9 und Spalten unter 12 werden angenommen; bei einer
    /// Änderung wird die Zeile als ungesendet markiert.
    pub fn put(&mut self, col: u8, row: u8, c: u8) {
        if let (Some(buf), Some(sent)) = (
            self.text.get_mut(usize::from(row)),
            self.line_sent.get_mut(usize::from(row)),
        ) {
            if usize::from(col) < TEXTGEN_BUFFER_COLS {
                if let Some(slot) = buf.get_mut(usize::from(col)) {
                    // Only update and force a tm transmission if something has actually changed.
                    if *slot != c {
                        *slot = c;
                        *sent = false;
                    }
                }
            }
        }
    }

    /// C: srxlClearScreen (src/main/io/displayport_srxl.c:68)
    ///
    /// `grabbed`: grabCount != 0; dann fehlen die Hilfstexte.
    pub fn clear(&mut self, grabbed: bool) {
        for row in 0..TEXTGEN_BUFFER_ROWS {
            for col in 0..TEXTGEN_BUFFER_COLS {
                self.put(col as u8, row as u8, b' ');
            }
        }
        self.write_str(1, 0, b"BETAFLIGHT");
        if !grabbed {
            // C: CMS_STARTUP_HELP_TEXT1..3 (src/main/cms/cms.h:59-61)
            self.write_str(0, 2, b"MENU:THR MID");
            self.write_str(2, 3, b"+ YAW LEFT");
            self.write_str(2, 4, b"+ PITCH UP");
        }
    }

    /// C: srxlWriteString (src/main/io/displayport_srxl.c:60)
    fn write_str(&mut self, mut col: u8, row: u8, s: &[u8]) {
        for &c in s {
            self.put(col, row, c);
            col = col.wrapping_add(1);
        }
    }

    /// Nächster Rahmen; `None`: in diesem Durchgang nichts. C: processSrxl
    /// (src/main/telemetry/srxl.c:730)
    pub fn next(&mut self, input: &SrxlInput) -> Option<[u8; 16]> {
        let mut payload = [0u8; 16];
        let send = {
            let mut w = Writer::new(&mut payload);
            if self.schedule_index < SCHEDULE_MANDATORY_COUNT {
                if self.schedule_index == 0 {
                    frame_qos(&mut w)
                } else {
                    frame_rpm(&mut w, input)
                }
            } else {
                let user = self.user_index;
                self.user_index = (self.user_index + 1) % SCHEDULE_USER_COUNT;
                // Boost CMS performance by sending nothing else but CMS Text frames when in a CMS menu.
                if input.menu {
                    self.frame_text(&mut w)
                } else {
                    match user {
                        0 => self.frame_flight_pack_current(&mut w, input),
                        1 => frame_gps_stat(&mut w, input),
                        2 => frame_gps_loc(&mut w, input),
                        3 => self.frame_vtx(&mut w, input),
                        _ => self.frame_text(&mut w),
                    }
                }
            }
        };
        self.schedule_index = (self.schedule_index + 1) % SCHEDULE_COUNT_MAX;
        send.then_some(payload)
    }

    /// C: srxlFrameFlightPackCurrent (src/main/telemetry/srxl.c:434)
    fn frame_flight_pack_current(&mut self, w: &mut Writer, input: &SrxlInput) -> bool {
        let amps = (input.data.battery.amperage / 10) as u16;
        let mah = input.data.battery.mah_drawn as u16;
        let keep_alive = input.now_us.wrapping_sub(self.last_time_sent_fp_mah);
        if amps != self.sent_amps || mah != self.sent_mah || keep_alive > FP_MAH_KEEPALIVE_TIME_OUT
        {
            w.u8(FRAMETYPE_TELE_FP_MAH);
            w.u8(FRAMETYPE_SID);
            w.u16(amps);
            w.u16(mah);
            w.u16(TEMP_UNUSED); // temp A
            w.u16(AMPS_UNUSED); // Amps B
            w.u16(AMPH_UNUSED); // mAH B
            w.u16(TEMP_UNUSED); // temp B
            w.data(&[0xFF; 2]);
            self.sent_amps = amps;
            self.sent_mah = mah;
            self.last_time_sent_fp_mah = input.now_us;
            return true;
        }
        false
    }

    /// C: srxlFrameText (src/main/telemetry/srxl.c:508)
    fn frame_text(&mut self, w: &mut Writer) -> bool {
        let mut line_count = 0;
        // Skip already sent lines...
        while self
            .line_sent
            .get(usize::from(self.line_no))
            .copied()
            .unwrap_or(false)
            && line_count < TEXTGEN_BUFFER_ROWS
        {
            self.line_no = (self.line_no + 1) % TEXTGEN_BUFFER_ROWS as u8;
            line_count += 1;
        }
        let line_no = self.line_no;
        w.u8(DEVICE_TEXTGEN);
        w.u8(FRAMETYPE_SID);
        w.u8(line_no);
        if let Some(row) = self.text.get(usize::from(line_no)) {
            w.data(row);
        }
        if let Some(sent) = self.line_sent.get_mut(usize::from(line_no)) {
            *sent = true;
        }
        self.line_no = (line_no + 1) % TEXTGEN_BUFFER_ROWS as u8;
        // Always send something, always one user frame after the two mandatory frames.
        true
    }

    /// C: srxlFrameVTX (src/main/telemetry/srxl.c:644)
    fn frame_vtx(&mut self, w: &mut Writer, input: &SrxlInput) -> bool {
        let vtx = input.vtx;
        // C: VTXDEV_UNSUPPORTED = 0 und VTXDEV_UNKNOWN = 0xFF senden nichts
        if vtx.kind == 0 || vtx.kind == 0xFF {
            return false;
        }
        let (band, channel, power, pit) = vtx.state.unwrap_or((0, 0, 0, false));
        let sent = VtxSent {
            band: spek_band(band),
            channel: channel.wrapping_sub(1),
            power: spek_power(vtx.kind, power),
            region: VTX_REGION_NONE,
            pit_mode: u8::from(pit),
            power_value: vtx.power_value,
        };
        if sent != self.vtx_sent
            || input.now_us.wrapping_sub(self.last_time_sent_vtx) > VTX_KEEPALIVE_TIME_OUT
        {
            w.u8(DEVICE_VTX);
            w.u8(FRAMETYPE_SID);
            w.u8(sent.band);
            w.u8(sent.channel);
            w.u8(sent.pit_mode);
            w.u8(sent.power);
            w.u16(sent.power_value);
            w.u8(sent.region);
            w.data(&[0xFF; 7]);
            self.vtx_sent = sent;
            self.last_time_sent_vtx = input.now_us;
            return true;
        }
        false
    }
}

/// C: srxlFrameQos (src/main/telemetry/srxl.c:144)
fn frame_qos(w: &mut Writer) -> bool {
    w.u8(FRAMETYPE_TELE_QOS);
    w.u8(FRAMETYPE_SID);
    w.data(&[0xFF; 14]);
    // Mandatory frame, send it unconditionally.
    true
}

/// C: srxlFrameRpm (src/main/telemetry/srxl.c:217)
fn frame_rpm(w: &mut Writer, input: &SrxlInput) -> bool {
    let core_temp = input.core_temperature.map_or(TEMP_UNUSED, |t| {
        // C: coreTemp * 9 / 5 + 32 in int, dann als int16_t (C -> F)
        (i32::from(t) * 9 / 5 + 32) as i16 as u16
    });
    w.u8(FRAMETYPE_TELE_RPM);
    w.u8(FRAMETYPE_SID);
    w.u16_be(motor_average_period(input)); // pulse leading edges
    let voltage = if input.report_cell_voltage {
        input.data.battery.average_cell_voltage() // Cell voltage is in units of 0.01V
    } else {
        input.data.battery.voltage // vbat is in units of 0.01V
    };
    w.u16_be(voltage);
    w.u16_be(core_temp); // temperature
    w.data(&[0x00; 8]);
    // Mandatory frame, send it unconditionally.
    true
}

/// C: getMotorAveragePeriod (src/main/telemetry/srxl.c:184)
fn motor_average_period(input: &SrxlInput) -> u16 {
    let mut rpm: u32 = 0;
    if input.data.esc.enabled != 0 {
        // C wandelt int16_t in uint32_t: negative Werte werden riesig
        rpm = i32::from(input.data.esc.combined.rpm) as u32;
    }
    // Calculate this way when no rpm from esc data
    if rpm == 0 {
        if let Some(dshot) = input.dshot_rpm {
            rpm = libm::rintf(dshot) as i32 as u32;
        }
    }
    if rpm > MIN_RPM && rpm < MAX_RPM {
        (MICROSEC_PER_MINUTE / rpm) as u16 // revs/minute -> microSeconds
    } else {
        (MICROSEC_PER_MINUTE / MIN_RPM) as u16
    }
}

/// GPS eingeschaltet, Fix gültig und genug Satelliten.
/// C: Bedingung in srxlFrameGpsLoc und srxlFrameGpsStat (src/main/telemetry/srxl.c:301,369)
fn gps_ready(data: &FlightData) -> bool {
    data.feature(FEATURE_GPS)
        && data.state(state_flag::GPS_FIX)
        && data.gps.num_sat >= GPS_MIN_SAT_COUNT
}

/// C: GPStoDDDMM_MMMM (src/main/telemetry/srxl.c:245)
fn gps_to_dddmm_mmmm(mwiigps: i32) -> (i16, i16) {
    let absgps = mwiigps.wrapping_abs();
    let deg = absgps / GPS_DEGREES_DIVIDER;
    let rest = (absgps - deg * GPS_DEGREES_DIVIDER) * 60; // rest = Minutes left * 10^7
    let min = rest / GPS_DEGREES_DIVIDER; // minutes left
    (
        (deg * 100 + min) as i16,
        ((rest - min * GPS_DEGREES_DIVIDER) / 1000) as i16,
    )
}

/// C: dec2bcd (src/main/telemetry/srxl.c:257)
fn dec2bcd(mut dec: u16) -> u32 {
    let mut result = 0u32;
    let mut counter = 0u32;
    while dec != 0 {
        result |= u32::from(dec % 10) << (counter * 4);
        counter += 1;
        dec /= 10;
    }
    result
}

/// C: srxlFrameGpsLoc (src/main/telemetry/srxl.c:293)
fn frame_gps_loc(w: &mut Writer, input: &SrxlInput) -> bool {
    let g = &input.data.gps;
    if !gps_ready(input.data) {
        return false;
    }
    let (lat_dddmm, lat_mmmm) = gps_to_dddmm_mmmm(g.lat);
    let latitude_bcd = (dec2bcd(lat_dddmm as u16) << 16) | dec2bcd(lat_mmmm as u16);
    let (lon_dddmm, lon_mmmm) = gps_to_dddmm_mmmm(g.lon);
    let longitude_bcd = (dec2bcd(lon_dddmm as u16) << 16) | dec2bcd(lon_mmmm as u16);
    // C-FIX(F-105): Höhe aus dem Betrag, vier untere Stellen
    let altitude_lo_bcd = dec2bcd(((g.alt_cm.wrapping_abs() / 10) % 10_000) as u16) as u16;
    let ground_course_bcd = dec2bcd(g.ground_course) as u16;
    let pdop = (g.pdop / 10).min(99);
    let pdop_bcd = dec2bcd(pdop) as u8;
    let mut flags = GPS_FLAG_DATA_RECEIVED | GPS_FLAG_FIX_VALID | GPS_FLAG_3D_FIX;
    if g.lat > 0 {
        flags |= GPS_FLAG_NORTH;
    }
    if g.lon > 0 {
        flags |= GPS_FLAG_EAST;
    }
    if g.alt_cm < 0 {
        flags |= GPS_FLAG_NEGATIVE_ALT;
    }
    // C-FIX(F-105): Kennung für über 99 Grad aus dem Betrag
    if g.lon.wrapping_abs() / GPS_DEGREES_DIVIDER > 99 {
        flags |= GPS_FLAG_LONGITUDE_GREATER_99;
    }
    w.u8(FRAMETYPE_GPS_LOC);
    w.u8(FRAMETYPE_SID);
    w.u16(altitude_lo_bcd);
    w.u32(latitude_bcd);
    w.u32(longitude_bcd);
    w.u16(ground_course_bcd);
    w.u8(pdop_bcd);
    w.u8(flags);
    true
}

/// C: srxlFrameGpsStat (src/main/telemetry/srxl.c:361)
fn frame_gps_stat(w: &mut Writer, input: &SrxlInput) -> bool {
    let g = &input.data.gps;
    if !gps_ready(input.data) {
        return false;
    }
    let num_sat_bcd = dec2bcd(if g.num_sat > 99 {
        99
    } else {
        u16::from(g.num_sat)
    }) as u8;
    // C-FIX(F-105): Höhe aus dem Betrag
    let altitude_high_bcd = dec2bcd((g.alt_cm.wrapping_abs() / 100_000) as u16) as u8;
    // Speed (knots)
    let speed_tmp = (i32::from(g.ground_speed) * 1944 / 1000) as u16;
    let speed_knots_bcd = dec2bcd(if speed_tmp > 9999 { 9999 } else { speed_tmp }) as u16;
    let time_bcd = match input.clock {
        // C: rtcGetDateTime, BCD als HH:MM:SS.S
        Some(dt) => {
            let mut t = dec2bcd(u16::from(dt.hours));
            t <<= 8;
            t |= dec2bcd(u16::from(dt.minutes));
            t <<= 8;
            t |= dec2bcd(u16::from(dt.seconds));
            t <<= 4;
            t | dec2bcd(dt.millis / 100)
        }
        None => TIME_UNKNOWN,
    };
    w.u8(FRAMETYPE_GPS_STAT);
    w.u8(FRAMETYPE_SID);
    w.u16(speed_knots_bcd);
    w.u32(time_bcd);
    w.u8(num_sat_bcd);
    w.u8(altitude_high_bcd);
    w.data(&[0xFF; 6]);
    true
}

/// C: convertVtxTmData, Bandumrechnung (src/main/telemetry/srxl.c:607)
///
/// Umkehrung von `spek2commonBand`: gemeines Band 4 -> 0, 5 -> 1, 3 -> 2, 2 -> 3,
/// 1 -> 4; andere Werte bleiben.
fn spek_band(band: u8) -> u8 {
    for (i, &common) in SPEK2COMMON_BAND.iter().enumerate() {
        if common == band {
            return i as u8;
        }
    }
    band
}

/// C: convertVtxPower (src/main/telemetry/srxl.c:568)
///
/// Erster Index `i` mit `T[i] >= power`; ohne Treffer und ohne Tabelle (MSP)
/// bleibt die Stufe unverändert.
fn spek_power(kind: u8, power: u8) -> u8 {
    let table: Option<&[u8; 8]> = match kind {
        VTXDEV_RTC6705 => Some(&VTX_RTC6705_PI),
        VTXDEV_SMARTAUDIO => Some(&VTX_SA_PI),
        VTXDEV_TRAMP => Some(&VTX_TRAMP_PI),
        _ => None,
    };
    if let Some(t) = table {
        for (i, &v) in t.iter().enumerate() {
            if v >= power {
                return i as u8;
            }
        }
    }
    power
}

/// C: srxlInitializeFrame und srxlFinalize ohne srxl2 (src/main/telemetry/srxl.c:90,111)
///
/// 0xA5, 0x80, 21, Nutzdaten, Prüfsumme ab Byte 3. C schreibt die Prüfsumme mit
/// `sbufWriteU16`, also klein zuerst.
pub fn srxl_frame(payload: &[u8; 16]) -> [u8; 21] {
    let crc = crc16_ccitt_update(0, payload);
    let mut frame = [0u8; 21];
    let mut w = Writer::new(&mut frame);
    w.u8(SRXL_ADDRESS_FIRST);
    w.u8(SRXL_ADDRESS_SECOND);
    w.u8(SRXL_PACKET_LENGTH);
    w.data(payload);
    w.u16(crc);
    frame
}

/// C: srxl2InitializeFrame und srxl2FinalizeFrame (src/main/rx/srxl2.c:536,547)
///
/// 0xA6, 0x80, 22, Gerät, Nutzdaten, Prüfsumme über alle Bytes davor, gross zuerst
/// (C: srxl2RxWriteData, src/main/rx/srxl2.c:467).
pub fn srxl2_frame(device: u8, payload: &[u8; 16]) -> [u8; 22] {
    let head = [SRXL2_ID, SRXL2_SENSOR_DATA, SRXL2_FRAME_LEN, device];
    let crc = crc16_ccitt_update(crc16_ccitt_update(0, &head), payload);
    let mut frame = [0u8; 22];
    let mut w = Writer::new(&mut frame);
    w.data(&head);
    w.data(payload);
    w.u16_be(crc);
    frame
}
