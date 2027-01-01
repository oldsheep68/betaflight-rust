// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/ghst.c

//! Telemetrie für ImmersionRC Ghost: Messwerte gehen an den Empfänger, verteilt auf
//! einen umlaufenden Sendeplan, insgesamt 10x je Sekunde.
//! Das Aktivieren (`setGhstTelemetryState`/`checkGhstTelemetryState`), MSP über
//! Telemetrie und das Senden aus dem Empfänger-Treiber (`ghstProcessFrame`) liegen
//! beim Aufrufer beziehungsweise folgen später. Eingeschaltet sind die C-Zweige
//! GPS, MAG, BARO, VARIO und BATTERY_CONTINUE.

use super::{sensor, sensor_enabled, Frame};
use crate::data::{sensors, state_flag, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::FEATURE_GPS;

/// C: src/main/telemetry/ghst.c:69 (`GHST_CYCLETIME_US`)
const GHST_CYCLETIME_US: u32 = 100_000;

// Adressen, Rahmenarten und Kennungen, C: src/main/rx/ghst_protocol.h:36-125
pub(crate) const GHST_ADDR_RX: u8 = 0x89;
pub(crate) const GHST_DL_PACK_STAT: u8 = 0x23;
pub(crate) const GHST_DL_GPS_PRIMARY: u8 = 0x25;
pub(crate) const GHST_DL_GPS_SECONDARY: u8 = 0x26;
pub(crate) const GHST_DL_MAGBARO: u8 = 0x27;
pub(crate) const GHST_DL_MSP_RESP: u8 = 0x28;
pub(crate) const GHST_PAYLOAD_SIZE: usize = 10;
/// C: `GHST_DL_MSP_FRAME_SIZE` in `src/main/telemetry/ghst.c:76`
pub(crate) const GHST_DL_MSP_FRAME_SIZE: u8 = 6;
const PACK_FLAGS_DISARMED: u8 = 1 << 0;
const GPS_FLAGS_FIX: u8 = 0x01;
const GPS_FLAGS_FIX_HOME: u8 = 0x02;
const MISC_FLAGS_MAGHEAD: u8 = 0x01;
const MISC_FLAGS_BAROALT: u8 = 0x02;
const MISC_FLAGS_VARIO: u8 = 0x04;

// Bits im umlaufenden Sendeplan. C: src/main/telemetry/ghst.c:212-219
// (`ghstFrameTypeIndex_e`), dort als `BIT(GHST_FRAME_…_INDEX)` benutzt.
const GHST_FRAME_PACK: u8 = 1 << 0;
const GHST_FRAME_GPS_PRIMARY: u8 = 1 << 1;
const GHST_FRAME_GPS_SECONDARY: u8 = 1 << 2;
const GHST_FRAME_MAGBARO: u8 = 1 << 3;
/// C: `GHST_SCHEDULE_COUNT_MAX`
const GHST_SCHEDULE_COUNT_MAX: usize = 4;

/// C-COMPAT(F-044): `SENSOR_VARIO` aus telemetry.h ist `1 << 11`. C übergibt diese
/// Konstante fälschlich an `sensors()`, dessen Maske (`sensors_e`) dort kein Bit hat;
/// mit echten Sensor-Masken ist die Bedingung nie wahr und die Steigrate bleibt 0.
const SENSOR_VARIO_IN_SENSOR_MASK: u32 = 1 << 11;

/// Sendeplan und Merker der Ghost-Telemetrie. Die C-`static`-Variablen sind Felder;
/// die Startwerte entsprechen einem frisch geladenen C-Modul.
pub struct Ghst {
    /// C: `ghstSchedule` und `ghstScheduleCount`
    schedule: [u8; GHST_SCHEDULE_COUNT_MAX],
    schedule_count: u8,
    /// C: `ghstScheduleIndex` (static in `processGhst`)
    schedule_index: u8,
    /// C: `ghstLastCycleTime` (static in `handleGhstTelemetry`)
    last_cycle: u32,
}

impl Ghst {
    /// C: src/main/telemetry/ghst.c:289 (`initGhstTelemetry`)
    ///
    /// Der Aufrufer hat geprüft, dass der Ghost-Empfänger aktiv ist (`ghstRxIsActive`)
    /// und schaltet die Telemetrie mit `setGhstTelemetryState` scharf.
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self {
        let mut g = Self {
            schedule: [0; GHST_SCHEDULE_COUNT_MAX],
            schedule_count: 0,
            schedule_index: 0,
            last_cycle: 0,
        };
        let mut index = 0usize;
        if (d.battery.voltage_configured != 0 && sensor_enabled(cfg, sensor::VOLTAGE))
            || (d.battery.amperage_configured != 0
                && sensor_enabled(cfg, sensor::CURRENT | sensor::FUEL))
        {
            g.schedule_push(index, GHST_FRAME_PACK);
            index += 1;
        }
        if d.feature(FEATURE_GPS) && sensor_enabled(cfg, sensor::ALTITUDE | sensor::LAT_LONG) {
            g.schedule_push(index, GHST_FRAME_GPS_PRIMARY);
            index += 1;
        }
        if d.feature(FEATURE_GPS) && sensor_enabled(cfg, sensor::GROUND_SPEED | sensor::HEADING) {
            g.schedule_push(index, GHST_FRAME_GPS_SECONDARY);
            index += 1;
        }
        // C-COMPAT(F-044): der Vario-Zweig zählt nie, siehe `SENSOR_VARIO_IN_SENSOR_MASK`.
        if (d.has(sensors::BARO) && sensor_enabled(cfg, sensor::ALTITUDE))
            || (d.has(sensors::MAG) && sensor_enabled(cfg, sensor::HEADING))
            || (d.has(SENSOR_VARIO_IN_SENSOR_MASK) && sensor_enabled(cfg, sensor::VARIO))
        {
            g.schedule_push(index, GHST_FRAME_MAGBARO);
            index += 1;
        }
        g.schedule_count = index as u8;
        g
    }

    /// C: `ghstSchedule[index++] = BIT(…)` in `initGhstTelemetry`. Höchstens vier
    /// Einträge, deshalb bleibt `index` immer im Bereich des Plans.
    fn schedule_push(&mut self, index: usize, bit: u8) {
        if let Some(slot) = self.schedule.get_mut(index) {
            *slot = bit;
        }
    }

    /// Höchstens ein Rahmen je Aufruf, weil jeder Planeintrag aus [`Ghst::new`] genau
    /// ein Bit trägt.
    ///
    /// C: src/main/telemetry/ghst.c:342 (`handleGhstTelemetry`)
    ///
    /// Der Aufrufer hat die Telemetrie aktiviert; MSP-Antworten folgen später.
    pub fn process(&mut self, now_us: u32, d: &FlightData, cfg: &TelemetryConfig) -> Option<Frame> {
        // C-FIX(F-043): C rechnet `GHST_CYCLETIME_US / ghstScheduleCount` und
        // `% ghstScheduleCount` ohne Prüfung; ohne Einträge ist der Teiler 0.
        // Leerer Sendeplan: nichts senden.
        if self.schedule_count == 0 {
            return None;
        }
        // Vergleich ohne Vorzeichen: C `currentTimeUs >= ghstLastCycleTime + (GHST_CYCLETIME_US / ghstScheduleCount)`
        if now_us
            < self
                .last_cycle
                .wrapping_add(GHST_CYCLETIME_US / u32::from(self.schedule_count))
        {
            return None;
        }
        self.last_cycle = now_us;
        self.process_scheduled(d, cfg)
    }

    /// C: `ghstLastCycleTime = currentTimeUs`, solange eine Antwort offen ist
    /// (`src/main/telemetry/ghst.c:352`)
    pub fn hold(&mut self, now_us: u32) {
        self.last_cycle = now_us;
    }

    /// C: src/main/telemetry/ghst.c:251 (`processGhst`)
    fn process_scheduled(&mut self, d: &FlightData, cfg: &TelemetryConfig) -> Option<Frame> {
        let current = self
            .schedule
            .get(self.schedule_index as usize)
            .copied()
            .unwrap_or(0);
        // Wie in C unabhängige Zweige: bei mehreren Bits gewinnt der letzte Rahmen,
        // weil `ghstInitializeFrame` den Puffer jeweils von vorn beschreibt und
        // `ghstFinalize` ihn im Empfänger-Treiber überschreibt.
        let mut frame = None;
        if current & GHST_FRAME_PACK != 0 {
            frame = Some(pack_frame(d, cfg));
        }
        if current & GHST_FRAME_GPS_PRIMARY != 0 {
            frame = Some(gps_primary_frame(d));
        }
        if current & GHST_FRAME_GPS_SECONDARY != 0 {
            frame = Some(gps_secondary_frame(d));
        }
        if current & GHST_FRAME_MAGBARO != 0 {
            frame = Some(mag_baro_frame(d, cfg));
        }
        self.schedule_index = self.schedule_index.wrapping_add(1) % self.schedule_count;
        frame
    }
}

/// Akku-Status (Pack).
/// C: src/main/telemetry/ghst.c:99 (`ghstFramePackTelemetry`)
fn pack_frame(d: &FlightData, cfg: &TelemetryConfig) -> Frame {
    Frame::new(GHST_ADDR_RX, GHST_DL_PACK_STAT, |w| {
        if cfg.report_cell_voltage != 0 {
            w.u16(d.battery.average_cell_voltage()); // Einheiten von 10 mV
        } else {
            w.u16(d.battery.voltage);
        }
        w.u16(d.battery.amperage as u16); // Einheiten von 10 mA
                                          // Einheiten von 10 mAh (Bereich 0-655,36 Ah)
        w.u16((d.battery.mah_drawn / 10) as u16);
        // Rx-Spannung in 100 mV, kommt nicht aus Betaflight, ergänzt der Ghost-Empfänger
        w.u8(0x00);
        let mut flags = 0;
        if !d.armed() {
            // invertiert, damit es abwärtskompatibel bleibt
            flags |= PACK_FLAGS_DISARMED;
        }
        w.u8(flags);
        w.u8(0x00); // tbd2
        w.u8(0x00); // tbd3
    })
}

/// GPS, primär (Position).
/// C: src/main/telemetry/ghst.c:126 (`ghstFrameGpsPrimaryTelemetry`)
fn gps_primary_frame(d: &FlightData) -> Frame {
    Frame::new(GHST_ADDR_RX, GHST_DL_GPS_PRIMARY, |w| {
        w.u32(d.gps.lat as u32);
        w.u32(d.gps.lon as u32);
        // GPS-Höhe (absolut); ohne Fix sendet C 0
        let altitude_cm = if d.state(state_flag::GPS_FIX) {
            d.gps.alt_cm
        } else {
            0
        };
        // C: `int32_t / 100`, auf `int16_t` abgeschnitten, dann als `uint16_t`
        let altitude = (altitude_cm / 100) as i16;
        w.u16(altitude as u16);
    })
}

/// GPS, sekundär.
/// C: src/main/telemetry/ghst.c:145 (`ghstFrameGpsSecondaryTelemetry`)
fn gps_secondary_frame(d: &FlightData) -> Frame {
    Frame::new(GHST_ADDR_RX, GHST_DL_GPS_SECONDARY, |w| {
        w.u16(d.gps.ground_speed); // Geschwindigkeit in 0,01 m/s
        w.u16(d.gps.ground_course); // Grad * 10
        w.u8(d.gps.num_sat);
        // Einheiten von 10 m, damit der u16-Bereich bis 655,36 km reicht
        w.u16(d.gps.distance_to_home / 10);
        w.u16((d.gps.direction_to_home / 10) as u16);
        let mut flags = 0;
        if d.state(state_flag::GPS_FIX) {
            flags |= GPS_FLAGS_FIX;
        }
        if d.state(state_flag::GPS_FIX_HOME) {
            flags |= GPS_FLAGS_FIX_HOME;
        }
        w.u8(flags);
    })
}

/// Mag, Baro (und Vario).
/// C: src/main/telemetry/ghst.c:169 (`ghstFrameMagBaro`)
fn mag_baro_frame(d: &FlightData, cfg: &TelemetryConfig) -> Frame {
    let mut vario: i16 = 0;
    let mut altitude: i16 = 0;
    let mut yaw: i16 = 0;
    let mut flags: u8 = 0;

    // C-COMPAT(F-044): wie im Sendeplan fragt C hier `sensors(SENSOR_VARIO)` mit
    // `1 << 11` ab; mit echten Sensor-Masken ist der Zweig nie wahr, vario bleibt 0.
    if d.has(SENSOR_VARIO_IN_SENSOR_MASK) && sensor_enabled(cfg, sensor::VARIO) {
        vario = d.vario; // cm/s, C: `getEstimatedVario`
        flags |= MISC_FLAGS_VARIO;
    }
    if d.has(sensors::BARO) && sensor_enabled(cfg, sensor::ALTITUDE) {
        flags |= MISC_FLAGS_BAROALT;
        // C: `constrain(getEstimatedAltitudeCm(), -32000 * 100, 32000 * 100) / 100`
        altitude = (d.altitude_cm.clamp(-32_000 * 100, 32_000 * 100) / 100) as i16;
    }
    if d.has(sensors::MAG) && sensor_enabled(cfg, sensor::HEADING) {
        flags |= MISC_FLAGS_MAGHEAD;
        let [_, _, y] = d.attitude; // C: `attitude.values.yaw`
        yaw = y;
    }

    Frame::new(GHST_ADDR_RX, GHST_DL_MAGBARO, |w| {
        w.u16(yaw as u16); // magHeading, Dezigrad
        w.u16(altitude as u16); // baroAltitude, m
        w.u8(vario as u8); // cm/s
        w.u16(0);
        w.u16(0);
        w.u8(flags);
    })
}
