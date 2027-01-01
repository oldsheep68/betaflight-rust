// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder_upt1.c

//! Abstands- und Flusssensor Upixels UP-T1-001-Plus im Upixels-Protokoll an einer
//! seriellen Schnittstelle.
//!
//! Rahmen auf der Leitung (C: rangefinder_upt1.c:49-60): 14 Bytes — Kopfbyte `0xFE`,
//! Längenkennung `0x0A`, zehn Nutzbytes (Fluss X und Y in radians·10000, Integrationsfenster
//! in µs, Laserabstand in mm, Gültigkeitskennung `0xF5` = verfügbar, Laser-Konfidenz
//! 0–100 %), eine XOR-Prüfsumme über die Nutzbytes und das Endbyte `0x55`.
//!
//! Nach dem Einschalten spricht das Modul noch eine andere Protokollversion: Die ersten
//! 22 empfangenen Bytes (Länge der Versionszeichenkette) gehören zu keinem Rahmen; mit
//! dem 22. Byte geht der Befehl `<set protocol upixels>` hinaus, der das Modul auf
//! dieses Protokoll umstellt (C: rangefinder_upt1.c:159-167).
//!
//! Abstand und Fluss reisen im selben Rahmen; beide Aufgaben lesen darum denselben Port,
//! der Zustand liegt in einem Typ. In C wertet nur die Abstandsaufgabe die Bytes aus
//! (`upt1OpticalflowUpdate` ist leer, rangefinder_upt1.c:364-370); Zeit, Raten und Güte
//! des Flusses werden am Ende von `rangefinderUPT1Update` über das aufsummierte Fenster
//! aller brauchbaren Rahmen eines Aufrufs veröffentlicht, `range_valid`, `flow_valid`
//! und `dt_valid` dagegen mit jedem Rahmen. Der Aufrufer hat den Port mit 115200 Baud
//! geöffnet (senden und empfangen); das Öffnen macht C in `rangefinderUPT1Detect` und
//! `upt1OpticalflowDetect`.

use bf_hal_api::serial::Serial;

use super::{DeviceInfo, FlowData, FlowInfo, Now, NO_NEW_DATA, OUT_OF_RANGE};

/// C: `UPT1_FRAME_HEADER` (src/main/drivers/rangefinder/rangefinder_upt1.c:62)
const UPT1_FRAME_HEADER: u8 = 0xFE;
/// C: `UPT1_FRAME_LENGTH` (src/main/drivers/rangefinder/rangefinder_upt1.c:63)
const UPT1_FRAME_LENGTH: u8 = 0x0A;
/// C: `UPT1_FRAME_FOOTER` (src/main/drivers/rangefinder/rangefinder_upt1.c:64)
const UPT1_FRAME_FOOTER: u8 = 0x55;
/// C: `UPT1_DATA_LENGTH` (src/main/drivers/rangefinder/rangefinder_upt1.c:65)
const UPT1_DATA_LENGTH: usize = 10;
/// C: `UPT1_RANGE_MIN` (src/main/drivers/rangefinder/rangefinder_upt1.c:70)
const UPT1_RANGE_MIN: u16 = 25;
/// C: `UPT1_RANGE_MAX` (src/main/drivers/rangefinder/rangefinder_upt1.c:72)
const UPT1_RANGE_MAX: u16 = 12000;
/// C: `UPT1_DETECTION_CONE_DECIDEGREES`
/// (src/main/drivers/rangefinder/rangefinder_upt1.c:73)
const UPT1_DETECTION_CONE_DECIDEGREES: i16 = 900;
/// C: `UPT1_OPTICAL_FLOW_SCALE` (src/main/drivers/rangefinder/rangefinder_upt1.c:75)
const UPT1_OPTICAL_FLOW_SCALE: f32 = 10000.0;
/// C: `UPT1_MAX_INVALID_FRAMES` (src/main/drivers/rangefinder/rangefinder_upt1.c:77)
const UPT1_MAX_INVALID_FRAMES: u8 = 5;
/// C: `UPT1_STARTUP_BYTE_COUNT` (src/main/drivers/rangefinder/rangefinder_upt1.c:92)
const UPT1_STARTUP_BYTE_COUNT: u32 = 22;
/// C: `UPT1_OPTICALFLOW_MIN_RANGE` (src/main/drivers/rangefinder/rangefinder_upt1.c:104)
const UPT1_OPTICALFLOW_MIN_RANGE: u16 = 80;
/// C: `UPT1_OPFLOW_MIN_QUALITY_THRESHOLD`
/// (src/main/drivers/rangefinder/rangefinder_upt1.c:105)
const UPT1_OPFLOW_MIN_QUALITY_THRESHOLD: u8 = 30;
/// C: `UPT1_OPFLOW_GYRO_DELAY_US` (src/main/drivers/rangefinder/rangefinder_upt1.c:110)
const UPT1_OPFLOW_GYRO_DELAY_US: u32 = 60000;
/// C: `UPT1_OPFLOW_MAX_INTEGRATION_US`
/// (src/main/drivers/rangefinder/rangefinder_upt1.c:113)
const UPT1_OPFLOW_MAX_INTEGRATION_US: u32 = 1_000_000;
/// C: `UPT1_FRAME_PERIOD_MS` (src/main/drivers/rangefinder/rangefinder_upt1.h:26)
const UPT1_FRAME_PERIOD_MS: u32 = 20;
/// Umstellbefehl auf das Upixels-Protokoll. C: `initCmd` in `rangefinderUPT1Update`
/// (src/main/drivers/rangefinder/rangefinder_upt1.c:163)
const INIT_COMMAND: &[u8] = b"<set protocol upixels>";

/// C: `upt1FrameState_e` (src/main/drivers/rangefinder/rangefinder_upt1.c:81)
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameState {
    /// C: `UPT1_FRAME_WAIT_RESET`
    WaitReset,
    /// C: `UPT1_FRAME_STATE_WAIT_HEADER`
    WaitHeader,
    /// C: `UPT1_FRAME_STATE_WAIT_LENGTH`
    WaitLength,
    /// C: `UPT1_FRAME_STATE_READING_DATA`
    ReadingData,
    /// C: `UPT1_FRAME_STATE_WAIT_CKSUM`
    WaitCksum,
    /// C: `UPT1_FRAME_STATE_WAIT_FOOTER`
    WaitFooter,
}

/// Summen über alle Rahmen eines Aufrufs. C: die lokalen Variablen am Anfang von
/// `rangefinderUPT1Update` (src/main/drivers/rangefinder/rangefinder_upt1.c:145-149)
#[derive(Default)]
struct Drain {
    /// C: `flowSumX` (src/main/drivers/rangefinder/rangefinder_upt1.c:145)
    flow_sum_x: i32,
    /// C: `flowSumY` (src/main/drivers/rangefinder/rangefinder_upt1.c:146)
    flow_sum_y: i32,
    /// C: `integrationSumUs` (src/main/drivers/rangefinder/rangefinder_upt1.c:147)
    integration_sum_us: u32,
    /// C: `flowFrames` (src/main/drivers/rangefinder/rangefinder_upt1.c:148)
    flow_frames: u32,
    /// C: `invalidFlowFrames` (src/main/drivers/rangefinder/rangefinder_upt1.c:149)
    invalid_flow_frames: u32,
}

/// Ein UP-T1-001-Plus. C: die Statics in rangefinder_upt1.c; der Aufrufer hat den
/// Port mit 115200 Baud geöffnet (senden und empfangen), das Öffnen macht C in
/// `rangefinderUPT1Detect` (src/main/drivers/rangefinder/rangefinder_upt1.c:326) und
/// `upt1OpticalflowDetect` (:379).
pub struct Upt1 {
    /// C: `upt1FrameState` (src/main/drivers/rangefinder/rangefinder_upt1.c:94)
    frame_state: FrameState,
    /// C: `upt1Frame` (src/main/drivers/rangefinder/rangefinder_upt1.c:95)
    frame: [u8; UPT1_DATA_LENGTH],
    /// C: `upt1ReceivePosition` (src/main/drivers/rangefinder/rangefinder_upt1.c:96)
    receive_position: usize,
    /// C: `upt1_byte_count` in `rangefinderUPT1Update`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:133); läuft mit jedem
    /// gelesenen Byte weiter, auch über die Umstellung hinaus.
    byte_count: u32,
    /// C: `upt1Value` (src/main/drivers/rangefinder/rangefinder_upt1.c:98)
    value: i32,
    /// C: `upt1Errors` (src/main/drivers/rangefinder/rangefinder_upt1.c:99)
    errors: u16,
    /// C: `hasUPT1RFNewData` (src/main/drivers/rangefinder/rangefinder_upt1.c:101)
    has_new_data: bool,
    /// C: `upt1OpticalflowSensorData` (src/main/drivers/rangefinder/rangefinder_upt1.c:115)
    sensor_data: FlowData,
    /// C: `upt1OpticalflowQuality` (src/main/drivers/rangefinder/rangefinder_upt1.c:116)
    flow_quality: u8,
    /// C: `upt1OpticalDataInvalidCount` in `rangefinderUPT1Update`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:290)
    invalid_count: u8,
    // C: `upt1RFDistanceMm` (:117) und `upt1RFTimestampUs` (:118) werden in C nur
    // geschrieben, nie gelesen; sie entfallen darum.
}

impl Upt1 {
    /// Stellt den Empfänger auf Anfang. C: `rangefinderUPT1Init`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:121); die übrigen Statics
    /// beginnen in C mit null und werden von der Initialisierung nicht angerührt.
    pub fn new() -> Self {
        Self {
            frame_state: FrameState::WaitReset,
            frame: [0; UPT1_DATA_LENGTH],
            receive_position: 0,
            byte_count: 0,
            value: OUT_OF_RANGE,
            errors: 0,
            has_new_data: false,
            sensor_data: FlowData::default(),
            flow_quality: 0,
            invalid_count: 0,
        }
    }

    /// Rahmen mit falscher Prüfsumme oder falschem Ende. C: `upt1Errors`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:99)
    pub fn errors(&self) -> u16 {
        self.errors
    }

    /// Angaben für `sensors/rangefinder`. C: die Felder, die `rangefinderUPT1Detect`
    /// am Gerät setzt (src/main/drivers/rangefinder/rangefinder_upt1.c:344-347)
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            delay_ms: 10,
            max_range_cm: (UPT1_RANGE_MAX / 10) as i16,
            cone: UPT1_DETECTION_CONE_DECIDEGREES,
            cone_extended: UPT1_DETECTION_CONE_DECIDEGREES,
        }
    }

    /// Angaben für `sensors/opticalflow`. C: die Felder, die `upt1OpticalflowDetect`
    /// am Gerät setzt (src/main/drivers/rangefinder/rangefinder_upt1.c:394-397)
    pub fn flow_info(&self) -> FlowInfo {
        FlowInfo {
            delay_ms: UPT1_FRAME_PERIOD_MS,
            min_range_cm: (UPT1_OPTICALFLOW_MIN_RANGE / 10) as i16,
            min_quality: UPT1_OPFLOW_MIN_QUALITY_THRESHOLD,
            gyro_delay_us: UPT1_OPFLOW_GYRO_DELAY_US,
        }
    }

    /// Bytes auswerten, nötigenfalls den Umstellbefehl senden. C: `update` von
    /// `rangefinderDev_t`, also `rangefinderUPT1Update`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:130)
    ///
    /// Die C-Abfrage `upt1SerialPort == NULL` (:136) entfällt: Ein `Upt1` existiert
    /// nur mit geöffnetem Port. Wie in C wertet nur dieser Aufruf die Bytes aus; der
    /// Fluss-Task (`upt1OpticalflowUpdate`, :364) tut nichts.
    pub fn update(&mut self, now: Now, port: &mut dyn Serial) {
        let mut drain = Drain::default();

        while port.available() > 0 {
            let Some(c) = port.read() else {
                break;
            };
            self.byte_count = self.byte_count.wrapping_add(1);

            match self.frame_state {
                FrameState::WaitReset => {
                    // Wait until data is flowing
                    if self.byte_count >= UPT1_STARTUP_BYTE_COUNT {
                        // Send initialization command to configure device protocol
                        port.write_all(INIT_COMMAND);
                        self.frame_state = FrameState::WaitHeader;
                    }
                }
                FrameState::WaitHeader => {
                    if c == UPT1_FRAME_HEADER {
                        self.frame_state = FrameState::WaitLength;
                    }
                }
                FrameState::WaitLength => {
                    if c == UPT1_FRAME_LENGTH {
                        self.frame_state = FrameState::ReadingData;
                        self.receive_position = 0;
                    } else {
                        self.frame_state = FrameState::WaitHeader;
                    }
                }
                FrameState::ReadingData => {
                    // Der Zustand wird nur mit receive_position == 0 betreten und
                    // bei == UPT1_DATA_LENGTH verlassen; der Zugriff ist darum
                    // immer im Rahmen (in C ebenso, :186).
                    let Some(slot) = self.frame.get_mut(self.receive_position) else {
                        self.frame_state = FrameState::WaitHeader;
                        self.receive_position = 0;
                        continue;
                    };
                    *slot = c;
                    self.receive_position += 1;
                    if self.receive_position == UPT1_DATA_LENGTH {
                        self.frame_state = FrameState::WaitCksum;
                    }
                }
                FrameState::WaitCksum => {
                    // Calculate XOR checksum of data bytes (bytes 3-12 in the packet,
                    // which are bytes 0-9 in our buffer)
                    let cksum = self.frame.iter().fold(0u8, |a, b| a ^ b);
                    if c == cksum {
                        // Valid checksum - proceed to wait for footer
                        self.frame_state = FrameState::WaitFooter;
                    } else {
                        // Checksum error - discard frame
                        self.errors = self.errors.wrapping_add(1);
                        self.frame_state = FrameState::WaitHeader;
                        self.receive_position = 0;
                    }
                }
                FrameState::WaitFooter => {
                    if c == UPT1_FRAME_FOOTER {
                        // Complete valid frame received - parse data
                        self.parse_frame(&mut drain);
                    } else {
                        // Invalid footer
                        self.errors = self.errors.wrapping_add(1);
                    }
                    self.frame_state = FrameState::WaitHeader;
                    self.receive_position = 0;
                }
            }
        }

        if drain.flow_frames > 0 && drain.integration_sum_us <= UPT1_OPFLOW_MAX_INTEGRATION_US {
            // Rate over the summed integration window, so a slow task rate costs
            // sample rate but not amplitude.
            let dt_s = drain.integration_sum_us as f32 / 1e6f32;
            self.invalid_count = 0;
            self.sensor_data.time_us = now.us;
            self.sensor_data.rate[0] = drain.flow_sum_x as f32 / UPT1_OPTICAL_FLOW_SCALE / dt_s;
            self.sensor_data.rate[1] = drain.flow_sum_y as f32 / UPT1_OPTICAL_FLOW_SCALE / dt_s;
            self.sensor_data.quality = i16::from(self.flow_quality);
        } else if drain.invalid_flow_frames > 0 {
            self.invalid_count = self
                .invalid_count
                .wrapping_add(drain.invalid_flow_frames as u8);
            if self.invalid_count > UPT1_MAX_INVALID_FRAMES {
                self.invalid_count = UPT1_MAX_INVALID_FRAMES;
                self.sensor_data.rate = [0.0, 0.0];
                self.sensor_data.quality = 0;
            }
        }
    }

    /// Neuer Messwert in cm, sonst `NO_NEW_DATA`; jeder Wert kommt nur einmal.
    /// C: `read` von `rangefinderDev_t`, also `rangefinderUPT1GetDistance`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:314)
    pub fn take_distance(&mut self) -> i32 {
        if !self.has_new_data {
            return NO_NEW_DATA;
        }
        self.has_new_data = false;
        self.value
    }

    /// Letzte Flussmessung; gerechnet wird in [`Upt1::update`]. C: `read` von
    /// `opticalflowDev_t`, also `upt1OpticalflowGetData`
    /// (src/main/drivers/rangefinder/rangefinder_upt1.c:372)
    pub fn flow(&self) -> FlowData {
        self.sensor_data
    }

    /// Vollständigen Rahmen auswerten. C: der Block im Fall `UPT1_FRAME_STATE_WAIT_FOOTER`
    /// mit gültigem Ende (src/main/drivers/rangefinder/rangefinder_upt1.c:212-278)
    fn parse_frame(&mut self, drain: &mut Drain) {
        // Byte 0-1: flow_x_integral (LSB, MSB)
        // Byte 2-3: flow_y_integral (LSB, MSB)
        // Byte 4-5: integration_timespan (LSB, MSB)
        // Byte 6-7: Laser distance (LSB, MSB) in mm
        // Byte 8:   valid status (0x00=unavailable, 0xF5=available)
        // Byte 9:   Laser confidence (0-100%)
        let frame = self.frame;
        let flow_x = i16::from_le_bytes([frame[0], frame[1]]);
        let flow_y = i16::from_le_bytes([frame[2], frame[3]]);
        let integration_time = u16::from_le_bytes([frame[4], frame[5]]);
        let distance_mm = u16::from_le_bytes([frame[6], frame[7]]);
        let valid_status = frame[8];
        let confidence = frame[9];

        let laser_valid = valid_status == 0xF5;
        let distance_in_range = (UPT1_RANGE_MIN..=UPT1_RANGE_MAX).contains(&distance_mm);

        // Process rangefinder data — require both a real laser sample and in-range distance
        if laser_valid && distance_in_range {
            self.value = i32::from(distance_mm) / 10; // Convert mm to cm
        } else {
            self.value = OUT_OF_RANGE;
        }
        self.has_new_data = true;

        // Optical flow validity, tracked per frame; the flow itself is
        // accumulated and published once per call, after the drain loop.
        let sensor_flow_valid = laser_valid;
        let sensor_range_valid =
            laser_valid && (UPT1_OPTICALFLOW_MIN_RANGE..=UPT1_RANGE_MAX).contains(&distance_mm);
        // uint16_t microseconds, so any non-zero value is a sane window;
        // the accumulated total is bounded where it is used, below.
        let sensor_dt_valid = integration_time > 0;

        self.sensor_data.range_valid = sensor_range_valid;
        self.sensor_data.flow_valid = sensor_flow_valid;
        self.sensor_data.dt_valid = sensor_dt_valid;

        if sensor_flow_valid && sensor_dt_valid {
            drain.flow_sum_x = drain.flow_sum_x.wrapping_add(i32::from(flow_x));
            drain.flow_sum_y = drain.flow_sum_y.wrapping_add(i32::from(flow_y));
            drain.integration_sum_us = drain
                .integration_sum_us
                .wrapping_add(u32::from(integration_time));
            drain.flow_frames = drain.flow_frames.wrapping_add(1);
            self.flow_quality = if sensor_range_valid { confidence } else { 0 };
        } else {
            drain.invalid_flow_frames = drain.invalid_flow_frames.wrapping_add(1);
        }
    }
}

impl Default for Upt1 {
    fn default() -> Self {
        Self::new()
    }
}
