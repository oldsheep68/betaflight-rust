// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder_lidartf.c

//! Abstandssensoren Benewake TFmini, TF02 und TFnova an einer seriellen Schnittstelle.
//!
//! Rahmen auf der Leitung (C: rangefinder_lidartf.c:58-112): zwei Sync-Bytes `0x59`,
//! sechs Nutzbytes — Abstand LSB/MSB, Signalstärke LSB/MSB, zwei sensorabhängige
//! Bytes — und eine Prüfsumme, die Summe aller bisherigen Bytes inklusive der Sync-Bytes.

use bf_hal_api::serial::Serial;

use super::{hardware, DeviceInfo, HARDWARE_FAILURE, OUT_OF_RANGE};

/// C: `lidarTFInfo_t` (src/main/drivers/rangefinder/rangefinder_lidartf.c:39)
#[derive(Clone, Copy)]
struct LidarTfInfo {
    /// C: `rfType`
    rf_type: u8,
    /// C: `rangeMin`
    range_min: u16,
    /// C: `rangeMax`
    range_max: u16,
}

/// C: `devInfos` (src/main/drivers/rangefinder/rangefinder_lidartf.c:47)
#[allow(non_upper_case_globals)]
const devInfos: [LidarTfInfo; 3] = [
    LidarTfInfo {
        rf_type: hardware::TFMINI,
        range_min: 40,
        range_max: 1200,
    },
    LidarTfInfo {
        rf_type: hardware::TF02,
        range_min: 40,
        range_max: 2200,
    },
    LidarTfInfo {
        rf_type: hardware::TFNOVA,
        range_min: 10,
        range_max: 1400,
    },
];

/// Excluding sync bytes (0x59) x 2 and checksum
/// C: `TF_FRAME_LENGTH` (src/main/drivers/rangefinder/rangefinder_lidartf.c:53)
const TF_FRAME_LENGTH: usize = 6;
/// C: `TF_FRAME_SYNC_BYTE` (src/main/drivers/rangefinder/rangefinder_lidartf.c:54)
const TF_FRAME_SYNC_BYTE: u8 = 0x59;
/// C: `TF_TIMEOUT_MS` (src/main/drivers/rangefinder/rangefinder_lidartf.c:55)
const TF_TIMEOUT_MS: i32 = 100 * 2;
/// C: `TF_TASK_PERIOD_MS` (src/main/drivers/rangefinder/rangefinder_lidartf.c:56)
const TF_TASK_PERIOD_MS: u32 = 10;
/// C: `TF_MINI_FRAME_INTEGRAL_TIME` (src/main/drivers/rangefinder/rangefinder_lidartf.c:74)
const TF_MINI_FRAME_INTEGRAL_TIME: usize = 4;
/// C: `TF_02_FRAME_SIG` (src/main/drivers/rangefinder/rangefinder_lidartf.c:93)
const TF_02_FRAME_SIG: usize = 4;
/// C: `TF_NOVA_FRAME_CONFIDENCE` (src/main/drivers/rangefinder/rangefinder_lidartf.c:112)
const TF_NOVA_FRAME_CONFIDENCE: usize = 5;
/// C: `TF_DETECTION_CONE_DECIDEGREES` (src/main/drivers/rangefinder/rangefinder_lidartf.c:114)
const TF_DETECTION_CONE_DECIDEGREES: i16 = 900;

/// TFmini and TF02
/// Command for 100Hz sampling (10msec interval)
/// At 100Hz scheduling, skew will cause 10msec delay at the most.
/// C: `tfConfigCmd` (src/main/drivers/rangefinder/rangefinder_lidartf.c:133)
#[allow(non_upper_case_globals)]
const tfConfigCmd: [u8; 8] = [0x42, 0x57, 0x02, 0x00, 0x00, 0x00, 0x01, 0x06];

/// C: `tfFrameState_e` (src/main/drivers/rangefinder/rangefinder_lidartf.c:118)
#[derive(Clone, Copy, PartialEq, Eq)]
enum TfFrameState {
    /// C: `TF_FRAME_STATE_WAIT_START1`
    WaitStart1,
    /// C: `TF_FRAME_STATE_WAIT_START2`
    WaitStart2,
    /// C: `TF_FRAME_STATE_READING_PAYLOAD`
    ReadingPayload,
    /// C: `TF_FRAME_STATE_WAIT_CKSUM`
    WaitCksum,
}

/// Ein TF-Sensor. C: die Statics in rangefinder_lidartf.c
pub struct LidarTf {
    /// C: `devInfo` (src/main/drivers/rangefinder/rangefinder_lidartf.c:46)
    info: LidarTfInfo,
    /// C: `tfFrameState` (src/main/drivers/rangefinder/rangefinder_lidartf.c:125)
    frame_state: TfFrameState,
    /// C: `tfFrame` (src/main/drivers/rangefinder/rangefinder_lidartf.c:126)
    frame: [u8; TF_FRAME_LENGTH],
    /// C: `tfReceivePosition` (src/main/drivers/rangefinder/rangefinder_lidartf.c:127)
    receive_position: usize,
    // C-COMPAT: Der letzte Messwert bleibt ohne neue Rahmen stehen (C: TODO in
    // `lidarTFGetDistance`, rangefinder_lidartf.c:276-277); vor dem ersten Rahmen ist er 0.
    /// C: `lidarTFValue` (src/main/drivers/rangefinder/rangefinder_lidartf.c:135)
    value: i32,
    /// C: `lidarTFerrors` (src/main/drivers/rangefinder/rangefinder_lidartf.c:136)
    errors: u32,
    /// C: `lastFrameReceivedMs` in `lidarTFUpdate`
    /// (src/main/drivers/rangefinder/rangefinder_lidartf.c:215)
    last_frame_received_ms: u32,
    /// C: `lastReconfMs` in `lidarTFUpdate`
    /// (src/main/drivers/rangefinder/rangefinder_lidartf.c:216)
    last_reconf_ms: u32,
}

impl LidarTf {
    /// `None`: `hardware` ist kein TF-Sensor. Schickt sonst die Einstellung und stellt
    /// den Empfänger auf Anfang. Der Aufrufer hat den Port mit 115200 Baud geöffnet.
    /// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:285 (`lidarTFDetect`)
    /// und :164 (`lidarTFInit`)
    pub fn new(hardware: u8, port: &mut dyn Serial) -> Option<Self> {
        let info = find_info(hardware)?;
        let sensor = Self {
            info,
            frame_state: TfFrameState::WaitStart1,
            frame: [0; TF_FRAME_LENGTH],
            receive_position: 0,
            value: 0,
            errors: 0,
            // Wie in C beginnen beide Zeitpunkte bei 0, nicht bei der Startzeit.
            last_frame_received_ms: 0,
            last_reconf_ms: 0,
        };
        // configure device
        sensor.config(port);
        Some(sensor)
    }

    /// Angaben für `sensors/rangefinder`. C: die Felder, die `lidarTFDetect` am Gerät
    /// setzt (src/main/drivers/rangefinder/rangefinder_lidartf.c:302-306)
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            delay_ms: TF_TASK_PERIOD_MS,
            max_range_cm: self.info.range_max as i16,
            cone: TF_DETECTION_CONE_DECIDEGREES,
            cone_extended: TF_DETECTION_CONE_DECIDEGREES,
        }
    }

    /// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:213 (`lidarTFUpdate`)
    ///
    /// Die C-Abfrage `tfSerialPort == NULL || devInfo == NULL` (:219) entfällt: Ein
    /// `LidarTf` existiert nur nach erfolgreicher Erkennung.
    pub fn update(&mut self, now_ms: u32, port: &mut dyn Serial) {
        while port.available() > 0 {
            let Some(c) = port.read() else {
                break;
            };
            match self.frame_state {
                TfFrameState::WaitStart1 => {
                    if c == TF_FRAME_SYNC_BYTE {
                        self.frame_state = TfFrameState::WaitStart2;
                    }
                }
                TfFrameState::WaitStart2 => {
                    self.frame_state = if c == TF_FRAME_SYNC_BYTE {
                        TfFrameState::ReadingPayload
                    } else {
                        TfFrameState::WaitStart1
                    };
                }
                TfFrameState::ReadingPayload => {
                    if let Some(slot) = self.frame.get_mut(self.receive_position) {
                        *slot = c;
                    }
                    self.receive_position += 1;
                    if self.receive_position == TF_FRAME_LENGTH {
                        self.frame_state = TfFrameState::WaitCksum;
                    }
                }
                TfFrameState::WaitCksum => {
                    // SYNC bytes are checksummed too, but not stored
                    let cksum = self.frame.iter().fold(
                        TF_FRAME_SYNC_BYTE.wrapping_add(TF_FRAME_SYNC_BYTE),
                        |a, b| a.wrapping_add(*b),
                    );
                    if c == cksum {
                        let value = self.process_frame();
                        self.value = value;
                        self.last_frame_received_ms = now_ms;
                    } else {
                        // Checksum error. Simply ignore the current frame.
                        self.errors = self.errors.wrapping_add(1);
                    }
                    self.frame_state = TfFrameState::WaitStart1;
                    self.receive_position = 0;
                }
            }
        }

        // If valid frame hasn't been received for more than a timeout, try reinit.
        if now_ms.wrapping_sub(self.last_frame_received_ms) as i32 > TF_TIMEOUT_MS
            && now_ms.wrapping_sub(self.last_reconf_ms) as i32 > 500
        {
            self.config(port);
            self.last_reconf_ms = now_ms; // delay sensor reconf
        }
    }

    /// Letzter Messwert in cm oder ein Wert aus `range::`.
    /// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:278 (`lidarTFGetDistance`)
    pub fn distance(&self) -> i32 {
        self.value
    }

    /// Rahmen mit falscher Prüfsumme.
    /// C: `lidarTFerrors` (src/main/drivers/rangefinder/rangefinder_lidartf.c:136)
    pub fn errors(&self) -> u32 {
        self.errors
    }

    /// configure/reconfigure device
    /// may be called multiple times (when frames are missing)
    /// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:151 (`lidarTFConfig`)
    fn config(&self, port: &mut dyn Serial) {
        match self.info.rf_type {
            hardware::TFMINI | hardware::TF02 => port.write_all(&tfConfigCmd),
            _ => {}
        }
    }

    /// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:172 (`tfProcessFrame`)
    ///
    /// Das unbenutzte `len` und die `DEBUG_SET`-Aufrufe (:178-181) entfallen; die
    /// Signalstärke aus Byte 2/3 benutzt C nur dafür.
    fn process_frame(&self) -> i32 {
        let mut distance = u16::from_le_bytes([self.frame[0], self.frame[1]]);

        // common distance check
        if distance < self.info.range_min || distance > self.info.range_max {
            return OUT_OF_RANGE;
        }

        match self.info.rf_type {
            hardware::TFMINI => {
                if self.frame[TF_MINI_FRAME_INTEGRAL_TIME] == 7 {
                    // When integral time is long (7), measured distance tends to be longer by 12~13.
                    distance = distance.wrapping_sub(13);
                }
            }
            hardware::TF02 => {
                // Credibility: If SIG is less than 7, unreliable
                if self.frame[TF_02_FRAME_SIG] < 7 {
                    return OUT_OF_RANGE;
                }
            }
            hardware::TFNOVA => {
                // Credibility: If Confidence level < 90, unreliable
                if self.frame[TF_NOVA_FRAME_CONFIDENCE] < 90 {
                    return OUT_OF_RANGE;
                }
            }
            // internal error
            _ => return HARDWARE_FAILURE,
        }
        // distance is valid
        i32::from(distance)
    }
}

/// C: src/main/drivers/rangefinder/rangefinder_lidartf.c:139 (`findInfo`)
fn find_info(rf_type: u8) -> Option<LidarTfInfo> {
    devInfos.iter().find(|i| i.rf_type == rf_type).copied()
}
