// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/crsf.c

//! Sendeplan der CRSF-Telemetrie: entscheidet, welcher Rahmen wann gesendet wird.
//! Das Öffnen der Schnittstelle (`checkCrsfTelemetryState`), das eigentliche Senden
//! der Rahmen (`crsfRxSendTelemetryData`), MSP, Displayport und die Baudraten-Verhandlung
//! liegen beim Aufrufer beziehungsweise folgen später. Eingeschaltet sind die C-Zweige
//! GPS, MAG, BARO, ACC, VARIO und `USE_CRSF_V3`; `USE_CRSF_ACCGYRO_TELEMETRY` folgt später,
//! sein Bit bleibt hier ungesetzt.

use super::{crsf, sensor, sensor_enabled, Frame};
use crate::data::{sensors, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::FEATURE_GPS;

/// C: src/main/telemetry/crsf.c:82 (`CRSF_CYCLETIME_US`)
const CRSF_CYCLETIME_US: u32 = 100_000;

/// C: src/main/telemetry/crsf.c:116 (`CRSF_TELEMETRY_FRAME_INTERVAL_MAX_US`)
const CRSF_TELEMETRY_FRAME_INTERVAL_MAX_US: u32 = 20_000;

// Bits im umlaufenden Sendeplan. C: src/main/telemetry/crsf.c:942 (`crsfFrameTypeIndex_e`)
const FRAME_ATTITUDE: u16 = 1 << 0;
const FRAME_BARO_ALTITUDE: u16 = 1 << 1;
const FRAME_BATTERY: u16 = 1 << 2;
const FRAME_FLIGHT_MODE: u16 = 1 << 3;
const FRAME_MAG: u16 = 1 << 4;
const FRAME_GPS: u16 = 1 << 5;
const FRAME_VARIO: u16 = 1 << 6;
const FRAME_HEARTBEAT: u16 = 1 << 7;
/// C: `CRSF_SCHEDULE_COUNT_MAX`. Index 8 (roher Baro-Rahmen) gibt es nur ohne `USE_CRSF_V3`.
const SCHEDULE_COUNT_MAX: usize = 9;

// Bits im zeitgesteuerten Sendeplan. C: src/main/telemetry/crsf.c:956 (`crsfTimedFrameTypeIndex_e`)
const TIMED_GPS: u16 = 1 << 0;
const TIMED_GPS_TIME: u16 = 1 << 1;
const TIMED_GPS_EXTENDED: u16 = 1 << 2;
const TIMED_BARO: u16 = 1 << 3;

/// Zustand der Funkverbindung bei einem Durchgang
#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    /// Der letzte Rahmen ist noch nicht gesendet. C: !crsfRxIsTelemetryBufEmpty()
    pub busy: bool,
    /// Senden nur nach `offer_slot`. C: crsfRxIsEventDrivenTelemetry()
    pub event_driven: bool,
    /// C: isCrsfV3Running
    pub v3: bool,
    /// Mindestzahl Satelliten, wenn GPS-Rettung eingerichtet ist.
    /// C: `gpsRescueIsConfigured()` und `gpsRescueConfig()->minSats`
    pub rescue_min_sats: Option<u8>,
    /// Boardkennung ohne Nullen. C: `SystemConfig::boardIdentifier`
    pub board: &'a [u8],
}

/// Sendeplan und Merker der CRSF-Telemetrie. Die C-`static`-Variablen sind Felder;
/// die Startwerte entsprechen einem frisch geladenen C-Modul.
pub struct CrsfTelemetry {
    /// C: `deviceInfoReplyPending`
    device_info_reply_pending: bool,
    /// C: `telemetryResponsePending`
    response_pending: bool,
    /// C: `crsfLastCycleTime` (static in `handleCrsfTelemetry`)
    last_cycle_time: u32,
    /// C: `lastGpsSolnTime`
    last_gps_soln_time: u32,
    /// C: `lastGpsTimeSolnTime`
    last_gps_time_soln_time: u32,
    /// C: `lastGpsTimeFrameTime`
    last_gps_time_frame_time: u32,
    /// C: `lastBaroTime`
    last_baro_time: u32,
    /// C: `crsfScheduleCount`
    schedule_count: u8,
    /// C: `crsfSchedule`
    schedule: [u16; SCHEDULE_COUNT_MAX],
    /// C: `crsfScheduleIndex`
    schedule_index: u8,
    /// C: `crsfTimedSchedule`
    timed_schedule: u16,
}

impl CrsfTelemetry {
    /// C: src/main/telemetry/crsf.c:1194 (`initCrsfTelemetry`)
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self {
        let mut t = Self {
            device_info_reply_pending: false,
            response_pending: false,
            last_cycle_time: 0,
            last_gps_soln_time: 0,
            last_gps_time_soln_time: 0,
            // C: (timeUs_t)(-30000000): GPS-Zeit sofort, dann alle 30 s im nicht scharfen Zustand
            last_gps_time_frame_time: 0u32.wrapping_sub(30_000_000),
            last_baro_time: 0,
            schedule_count: 0,
            schedule: [0; SCHEDULE_COUNT_MAX],
            // C überlebt der Index einen Neustart der Telemetrie; hier beginnt er bei 0.
            schedule_index: 0,
            timed_schedule: 0,
        };
        let mut index = 0usize;
        if d.has(sensors::ACC)
            && sensor_enabled(cfg, sensor::PITCH | sensor::ROLL | sensor::HEADING)
        {
            t.schedule_push(index, FRAME_ATTITUDE);
            index += 1;
        }
        // C: USE_BARO && USE_VARIO, Höhe über dem Barometer
        if sensor_enabled(cfg, sensor::ALTITUDE) {
            t.schedule_push(index, FRAME_BARO_ALTITUDE);
            index += 1;
        }
        if (d.battery.voltage_configured != 0 && sensor_enabled(cfg, sensor::VOLTAGE))
            || (d.battery.amperage_configured != 0
                && sensor_enabled(cfg, sensor::CURRENT | sensor::FUEL))
        {
            t.schedule_push(index, FRAME_BATTERY);
            index += 1;
        }
        if sensor_enabled(cfg, sensor::MODE) {
            t.schedule_push(index, FRAME_FLIGHT_MODE);
            index += 1;
        }
        // C: USE_CRSF_V3 legt den rohen Baro-Rahmen in den zeitgesteuerten Plan.
        if d.has(sensors::BARO) {
            t.timed_schedule |= TIMED_BARO;
        }
        if d.has(sensors::MAG) {
            t.schedule_push(index, FRAME_MAG);
            index += 1;
        }
        if d.feature(FEATURE_GPS)
            && sensor_enabled(
                cfg,
                sensor::ALTITUDE | sensor::LAT_LONG | sensor::GROUND_SPEED | sensor::HEADING,
            )
        {
            // C: USE_CRSF_V3 legt GPS in den zeitgesteuerten Plan, nicht in den umlaufenden.
            t.timed_schedule |= TIMED_GPS | TIMED_GPS_TIME | TIMED_GPS_EXTENDED;
        }
        // C: USE_CRSF_ACCGYRO_TELEMETRY folgt später; sein Bit bleibt ungesetzt.
        if (d.has(sensors::BARO) || d.feature(FEATURE_GPS)) && sensor_enabled(cfg, sensor::VARIO) {
            t.schedule_push(index, FRAME_VARIO);
            index += 1;
        }
        // C: USE_CRSF_V3 füllt mit Lebenszeichen auf, damit mindestens 50 Hz gesendet wird.
        while index < (CRSF_CYCLETIME_US / CRSF_TELEMETRY_FRAME_INTERVAL_MAX_US) as usize
            && index < SCHEDULE_COUNT_MAX
        {
            t.schedule_push(index, FRAME_HEARTBEAT);
            index += 1;
        }
        t.schedule_count = index as u8;
        t
    }

    /// C: `crsfSchedule[index++] = BIT(…)`. Höchstens sechs Einträge plus Auffüllung
    /// auf fünf, deshalb bleibt `index` immer im Bereich des Plans.
    fn schedule_push(&mut self, index: usize, bit: u16) {
        if let Some(slot) = self.schedule.get_mut(index) {
            *slot = bit;
        }
    }

    /// C: src/main/telemetry/crsf.c:1128 (`crsfScheduleDeviceInfoResponse`)
    pub fn request_device_info(&mut self) {
        self.device_info_reply_pending = true;
    }

    /// Der Empfänger bietet eine Sendegelegenheit an.
    /// C: src/main/telemetry/crsf.c:1134 (`crsfScheduleTelemetryResponse`)
    pub fn offer_slot(&mut self) {
        self.response_pending = true;
    }

    /// Höchstens ein Rahmen je Durchgang.
    /// C: src/main/telemetry/crsf.c:1337 (`handleCrsfTelemetry`)
    ///
    /// Der Aufrufer hat die Telemetrie aktiviert und eine Baudraten-Verhandlung
    /// abgeschlossen; beides ist hier nicht mehr zu prüfen. Das Senden des wartenden
    /// Rahmens (`crsfRxSendTelemetryData`) liegt beim Aufrufer, `link.busy` meldet,
    /// ob noch einer wartet.
    pub fn process(
        &mut self,
        now_us: u32,
        d: &FlightData,
        cfg: &TelemetryConfig,
        link: &Link,
    ) -> Option<Frame> {
        if self.device_info_reply_pending {
            // Hat Vorrang und geht auch bei `busy` hinaus: C überschreibt den wartenden
            // Rahmen (crsfRxWriteTelemetryData kopiert über den Puffer).
            self.device_info_reply_pending = false;
            self.response_pending = false;
            self.last_cycle_time = now_us; // Reset der Zeitmessung wegen Ad-hoc-Antwort
            return Some(crsf::device_info(link.board));
        }
        // Nur periodische Telemetrie bei Empfang eines vollen Rahmens, damit die
        // Telemetrierate nie schneller als die Rahmenrate ist.
        if link.event_driven && !self.response_pending {
            return None;
        }
        if link.busy {
            // Nichts tun, solange der Sendepuffer noch nicht leer ist.
            return None;
        }
        let frame = self.process_crsf(now_us, d, cfg, link);
        if frame.is_some() {
            self.last_cycle_time = now_us;
        }
        self.response_pending = false;
        frame
    }

    /// C: src/main/telemetry/crsf.c:1006 (`processCrsf`)
    ///
    /// Liefert genau dann einen Rahmen, wenn C `true` zurückgibt: Jeder Planeintrag
    /// aus [`CrsfTelemetry::new`] trifft genau eine Rahmenart, und jeder zeitgesteuerte
    /// Zweig schreibt einen Rahmen.
    fn process_crsf(
        &mut self,
        now_us: u32,
        d: &FlightData,
        cfg: &TelemetryConfig,
        link: &Link,
    ) -> Option<Frame> {
        // Zeitgesteuerte Rahmen nach neuen Daten. C: cmpTimeUs ist die Differenz als i32.
        if self.timed_schedule & TIMED_GPS_TIME != 0
            && !d.armed()
            && d.gps.date_valid != 0
            && d.gps.time != self.last_gps_time_soln_time
            && now_us.wrapping_sub(self.last_gps_time_frame_time) as i32 > 30_000_000
        {
            self.last_gps_time_soln_time = d.gps.time;
            self.last_gps_time_frame_time = now_us;
            return Some(crsf::gps_time(d));
        }
        if link.v3
            && self.timed_schedule & TIMED_GPS_EXTENDED != 0
            && d.gps.time != self.last_gps_soln_time
        {
            // Tick-Tock zwischen den GPS-Rahmen
            self.timed_schedule &= !TIMED_GPS_EXTENDED;
            return Some(crsf::gps_extended(d));
        }
        if self.timed_schedule & TIMED_GPS != 0 && d.gps.time != self.last_gps_soln_time {
            if link.v3 {
                self.timed_schedule |= TIMED_GPS_EXTENDED | TIMED_GPS_TIME;
            }
            self.last_gps_soln_time = d.gps.time;
            return Some(crsf::gps(d));
        }
        // 10-Hz-Update des Barometers
        if self.timed_schedule & TIMED_BARO != 0
            && now_us.wrapping_sub(self.last_baro_time) as i32 > 100_000
        {
            self.last_baro_time = now_us;
            return Some(crsf::baro(d));
        }

        if self.schedule_count == 0 {
            return None;
        }
        // Vergleich ohne Vorzeichen: C `currentTimeUs < crsfLastCycleTime + …`
        if now_us
            < self
                .last_cycle_time
                .wrapping_add(CRSF_CYCLETIME_US / u32::from(self.schedule_count))
        {
            return None;
        }
        let current = self
            .schedule
            .get(self.schedule_index as usize)
            .copied()
            .unwrap_or(0);
        // Wie in C unabhängige Zweige: Bei mehreren Bits gewinnt der letzte Rahmen,
        // weil crsfInitializeFrame den Puffer jeweils von vorn beschreibt.
        let mut frame = None;
        if current & FRAME_ATTITUDE != 0 {
            frame = Some(crsf::attitude(d));
        }
        if current & FRAME_BARO_ALTITUDE != 0 {
            frame = Some(crsf::altitude(d));
        }
        if current & FRAME_BATTERY != 0 {
            frame = Some(crsf::battery(d, cfg));
        }
        if current & FRAME_FLIGHT_MODE != 0 {
            frame = Some(crsf::flight_mode(d, link.rescue_min_sats));
        }
        // Der rohe Baro-Rahmen (Index 8) ist nur ohne USE_CRSF_V3 im Plan.
        if current & FRAME_MAG != 0 {
            frame = Some(crsf::mag(d));
        }
        if current & FRAME_GPS != 0 {
            frame = Some(crsf::gps(d));
        }
        if current & FRAME_VARIO != 0 {
            frame = Some(crsf::vario(d));
        }
        if current & FRAME_HEARTBEAT != 0 {
            frame = Some(crsf::heartbeat());
        }
        self.schedule_index = (self.schedule_index + 1) % self.schedule_count;
        frame
    }
}
