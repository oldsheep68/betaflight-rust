// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder_nooploop.c

//! Abstandssensoren Nooploop TOFSense (F, FP, F2, F2P, F2PH, F2MINI) an einer
//! seriellen Schnittstelle.
//!
//! Rahmen auf der Leitung (C: rangefinder_nooploop.c:45-52): 16 Bytes — Sync-Bytes
//! `0x57` und `0x00`, sechs reservierte Bytes, Abstand in mm als 24-Bit-Zahl mit
//! Vorzeichen little-endian (Bytes 8-10), Status (Byte 11, `0xFF` bedeutet laut
//! Hersteller ungültig), drei Bytes Signalstärke/reserviert und eine Prüfsumme,
//! die Summe der Bytes 0 bis 14. Der Treiber sendet nichts.

use bf_hal_api::serial::Serial;

use super::{hardware, DeviceInfo, HARDWARE_FAILURE, NO_NEW_DATA, OUT_OF_RANGE};

/// C: `nooploopInfo_t` (src/main/drivers/rangefinder/rangefinder_nooploop.c:63)
#[derive(Clone, Copy)]
struct NooploopInfo {
    /// C: `rfType`
    rf_type: u8,
    /// C: `rangeMin`
    range_min: u16,
    /// C: `rangeMax`
    range_max: u16,
}

/// C: `devInfos` (src/main/drivers/rangefinder/rangefinder_nooploop.c:70)
#[allow(non_upper_case_globals)]
const devInfos: [NooploopInfo; 6] = [
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_F,
        range_min: 2,
        range_max: 1000,
    },
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_FP,
        range_min: 2,
        range_max: 1700,
    },
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_F2,
        range_min: 2,
        range_max: 500,
    },
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_F2P,
        range_min: 2,
        range_max: 1700,
    },
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_F2PH,
        range_min: 2,
        range_max: 3300,
    },
    NooploopInfo {
        rf_type: hardware::NOOPLOOP_F2MINI,
        range_min: 2,
        range_max: 500,
    },
];

/// C: `NOOPLOOP_FRAME_SYNC_BYTE_0` (src/main/drivers/rangefinder/rangefinder_nooploop.c:41)
const NOOPLOOP_FRAME_SYNC_BYTE_0: u8 = 0x57;
/// C: `NOOPLOOP_FRAME_SYNC_BYTE_1` (src/main/drivers/rangefinder/rangefinder_nooploop.c:42)
const NOOPLOOP_FRAME_SYNC_BYTE_1: u8 = 0x00;
/// C: `NOOPLOOP_FRAME_LENGTH` (src/main/drivers/rangefinder/rangefinder_nooploop.c:43)
const NOOPLOOP_FRAME_LENGTH: usize = 16;
/// C: `NOOPLOOP_TIMEOUT_MS` (src/main/drivers/rangefinder/rangefinder_nooploop.c:54)
const NOOPLOOP_TIMEOUT_MS: i32 = 100 * 2;
/// C: `NOOPLOOP_TASK_PERIOD_MS` (src/main/drivers/rangefinder/rangefinder_nooploop.c:55)
const NOOPLOOP_TASK_PERIOD_MS: u32 = 10;
/// C: `NOOPLOOP_DETECTION_CONE_DECIDEGREES`
/// (src/main/drivers/rangefinder/rangefinder_nooploop.c:59)
const NOOPLOOP_DETECTION_CONE_DECIDEGREES: i16 = 900;

/// C: `nooploopFrameState_e` (src/main/drivers/rangefinder/rangefinder_nooploop.c:79)
#[derive(Clone, Copy, PartialEq, Eq)]
enum NooploopFrameState {
    /// C: `NOOPLOOP_FRAME_STATE_WAIT_SYNC0`
    WaitSync0,
    /// C: `NOOPLOOP_FRAME_STATE_WAIT_SYNC1`
    WaitSync1,
    /// C: `NOOPLOOP_FRAME_STATE_READING`
    Reading,
}

/// Ein Nooploop-Sensor. C: die Statics in rangefinder_nooploop.c
pub struct Nooploop {
    /// C: `devInfo` (src/main/drivers/rangefinder/rangefinder_nooploop.c:69)
    info: NooploopInfo,
    /// C: `nooploopFrameState` (src/main/drivers/rangefinder/rangefinder_nooploop.c:85)
    frame_state: NooploopFrameState,
    /// C: `nooploopFrame` (src/main/drivers/rangefinder/rangefinder_nooploop.c:86)
    frame: [u8; NOOPLOOP_FRAME_LENGTH],
    /// C: `nooploopFramePos` (src/main/drivers/rangefinder/rangefinder_nooploop.c:87)
    frame_pos: usize,
    /// C: `nooploopLatestDistance` (src/main/drivers/rangefinder/rangefinder_nooploop.c:89)
    latest_distance: i32,
    /// C: `nooploopHasNewData` (src/main/drivers/rangefinder/rangefinder_nooploop.c:90)
    has_new_data: bool,
    // C-COMPAT: Wie in C beginnen alle drei Zeitpunkte bei 0, und 0 bedeutet dort
    // auch „noch nie" (rangefinder_nooploop.c:156-158, 165-167, 209-210); aus 0 wird
    // kein `Option`.
    /// C: `lastFrameReceivedMs` in `nooploopUpdate`
    /// (src/main/drivers/rangefinder/rangefinder_nooploop.c:156)
    last_frame_received_ms: u32,
    /// C: `firstUpdateMs` in `nooploopUpdate`
    /// (src/main/drivers/rangefinder/rangefinder_nooploop.c:157)
    first_update_ms: u32,
    /// C: `lastFailureReportMs` in `nooploopUpdate`
    /// (src/main/drivers/rangefinder/rangefinder_nooploop.c:158)
    last_failure_report_ms: u32,
}

impl Nooploop {
    /// `None`: `hardware` ist kein Nooploop-Sensor. Der Aufrufer hat den Port mit
    /// 115200 Baud geöffnet; der Treiber sendet nichts und stellt den Empfänger
    /// auf Anfang.
    /// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:233 (`nooploopDetect`)
    /// und :111 (`nooploopInit`)
    pub fn new(hardware: u8) -> Option<Self> {
        let info = find_info(hardware)?;
        Some(Self {
            info,
            frame_state: NooploopFrameState::WaitSync0,
            frame: [0; NOOPLOOP_FRAME_LENGTH],
            frame_pos: 0,
            latest_distance: NO_NEW_DATA,
            has_new_data: false,
            last_frame_received_ms: 0,
            first_update_ms: 0,
            last_failure_report_ms: 0,
        })
    }

    /// Angaben für `sensors/rangefinder`. C: die Felder, die `nooploopDetect` am
    /// Gerät setzt (src/main/drivers/rangefinder/rangefinder_nooploop.c:250-254)
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            delay_ms: NOOPLOOP_TASK_PERIOD_MS,
            max_range_cm: self.info.range_max as i16,
            cone: NOOPLOOP_DETECTION_CONE_DECIDEGREES,
            cone_extended: NOOPLOOP_DETECTION_CONE_DECIDEGREES,
        }
    }

    /// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:152 (`nooploopUpdate`)
    ///
    /// Die C-Abfrage `nooploopSerialPort == NULL` (:161) entfällt: Ein `Nooploop`
    /// existiert nur nach erfolgreicher Erkennung.
    #[allow(clippy::collapsible_if)] // Verschachtelung wie in C (:209-217)
    pub fn update(&mut self, now_ms: u32, port: &mut dyn Serial) {
        // C-COMPAT: Bleibt der erste Aufruf bei Zeit 0, steht der Zeitpunkt wie in
        // C weiter auf 0 und gilt damit weiterhin als „noch nie" (:165-167).
        if self.first_update_ms == 0 {
            self.first_update_ms = now_ms;
        }

        while port.available() > 0 {
            let Some(c) = port.read() else {
                break;
            };
            match self.frame_state {
                NooploopFrameState::WaitSync0 => {
                    if c == NOOPLOOP_FRAME_SYNC_BYTE_0 {
                        self.frame[0] = c;
                        self.frame_state = NooploopFrameState::WaitSync1;
                    }
                }
                NooploopFrameState::WaitSync1 => {
                    if c == NOOPLOOP_FRAME_SYNC_BYTE_1 {
                        self.frame[1] = c;
                        self.frame_pos = 2;
                        self.frame_state = NooploopFrameState::Reading;
                    } else if c == NOOPLOOP_FRAME_SYNC_BYTE_0 {
                        self.frame[0] = c;
                        // Der Zustand bleibt WAIT_SYNC1 (:186-188).
                    } else {
                        self.frame_state = NooploopFrameState::WaitSync0;
                    }
                }
                NooploopFrameState::Reading => {
                    if let Some(slot) = self.frame.get_mut(self.frame_pos) {
                        *slot = c;
                    }
                    self.frame_pos += 1;
                    if self.frame_pos == NOOPLOOP_FRAME_LENGTH {
                        let distance = self.process_frame();
                        if distance != NO_NEW_DATA {
                            self.latest_distance = distance;
                            self.has_new_data = true;
                            self.last_frame_received_ms = now_ms;
                        }
                        self.frame_state = NooploopFrameState::WaitSync0;
                        self.frame_pos = 0;
                    }
                }
            }
        }

        // C-COMPAT: Solange der Ausfall anhält, wird `HARDWARE_FAILURE` nur beim
        // Übergang gemeldet; danach bleibt `has_new_data` falsch und die Abfrage
        // liefert `NO_NEW_DATA` (:211-216).
        if (self.last_frame_received_ms != 0
            && now_ms.wrapping_sub(self.last_frame_received_ms) as i32 > NOOPLOOP_TIMEOUT_MS)
            || (self.last_frame_received_ms == 0
                && now_ms.wrapping_sub(self.first_update_ms) as i32 > NOOPLOOP_TIMEOUT_MS)
        {
            if now_ms.wrapping_sub(self.last_failure_report_ms) as i32 > NOOPLOOP_TIMEOUT_MS {
                if self.latest_distance != HARDWARE_FAILURE {
                    self.latest_distance = HARDWARE_FAILURE;
                    self.has_new_data = true;
                }
                self.last_failure_report_ms = now_ms;
            }
        }
    }

    /// Neuer Messwert in cm, sonst `NO_NEW_DATA`; jeder Wert kommt nur einmal.
    /// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:221 (`nooploopGetDistance`)
    pub fn take_distance(&mut self) -> i32 {
        if !self.has_new_data {
            return NO_NEW_DATA;
        }
        self.has_new_data = false;
        self.latest_distance
    }

    /// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:120 (`nooploopProcessFrame`)
    ///
    /// Die C-Abfrage `devInfo &&` (:138) entfällt: Ein `Nooploop` existiert nur mit
    /// erkanntem Sensor. Die Reihenfolge der Prüfungen ist die aus C.
    fn process_frame(&self) -> i32 {
        let checksum = self.frame[..NOOPLOOP_FRAME_LENGTH - 1]
            .iter()
            .fold(0u8, |a, b| a.wrapping_add(*b));
        if checksum != self.frame[NOOPLOOP_FRAME_LENGTH - 1] {
            return NO_NEW_DATA;
        }

        let distance_mm = parse_int24(self.frame[8], self.frame[9], self.frame[10]);
        let status = self.frame[11];

        if distance_mm < 0 {
            return OUT_OF_RANGE;
        }

        if distance_mm < i32::from(self.info.range_min) * 10
            || distance_mm > i32::from(self.info.range_max) * 10
        {
            return OUT_OF_RANGE;
        }

        // The status byte is provided by the Nooploop sensor. Based on
        // the vendor examples and ArduPilot backend, 0xFF indicates
        // invalid/out-of-range readings. Other values are treated as valid.
        if status == 0xFF {
            return OUT_OF_RANGE;
        }

        distance_mm / 10 // mm -> cm
    }
}

/// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:102 (`nooploopParseInt24`)
fn parse_int24(b0: u8, b1: u8, b2: u8) -> i32 {
    let mut value = i32::from(b0) | (i32::from(b1) << 8) | (i32::from(b2) << 16);
    if value & 0x80_0000 != 0 {
        // C: `value |= 0xFF000000` — Vorzeichen auf 32 Bit erweitern.
        value |= !0x00FF_FFFF;
    }
    value
}

/// C: src/main/drivers/rangefinder/rangefinder_nooploop.c:92 (`findInfo`)
fn find_info(rf_type: u8) -> Option<NooploopInfo> {
    devInfos.iter().find(|i| i.rf_type == rf_type).copied()
}
