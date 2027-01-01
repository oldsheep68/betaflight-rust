// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder_lidarmt.c

//! Abstands- und Flusssensoren MicoAir MTF-01, MTF-02, MTF-01P und MTF-02P im
//! Micolink-Protokoll an einer seriellen Schnittstelle.
//!
//! Rahmen auf der Leitung (C: rangefinder_lidarmt.c:64-69): Kopfbyte `0xEF`,
//! Geräte-Kennung, System-Kennung, Nachrichtennummer, Laufnummer, Nutzlastlänge,
//! Nutzlast und eine Prüfsumme, die die 8-Bit-Summe aller bisherigen Bytes ist.
//! Abstand und Fluss reisen im selben Rahmen (Nachricht 81, 20 Nutzbytes); beide
//! Aufgaben lesen darum denselben Port, der Zustand liegt in einem Typ.
//! Das Modul wählt sein Ausgabeprotokoll nach dem Verkehr, den es beim Start
//! sieht: Solange es schweigt, geht je Aufgabenaufruf ein Lebenszeichen hinaus,
//! das es auf Micolink umstimmt (C: rangefinder_lidarmt.c:95-101).

use bf_hal_api::serial::Serial;

use super::{
    hardware, DeviceInfo, FlowData, FlowInfo, Now, FLOW_OUT_OF_RANGE, NO_NEW_DATA, OUT_OF_RANGE,
};

/// C: `MICOLINK_HEAD` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:66)
const MICOLINK_HEAD: u8 = 0xEF;
/// C: `MICOLINK_MAX_PAYLOAD` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:67)
const MICOLINK_MAX_PAYLOAD: u8 = 64;
/// C: `MICOLINK_HEADER_SIZE` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:68)
const MICOLINK_HEADER_SIZE: usize = 6;
/// C: `MICOLINK_MAX_FRAME` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:69)
const MICOLINK_MAX_FRAME: usize = MICOLINK_HEADER_SIZE + MICOLINK_MAX_PAYLOAD as usize + 1;
/// C: `MICOLINK_DEV_PC_GCS` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:71)
const MICOLINK_DEV_PC_GCS: u8 = 1;
/// C: `MICOLINK_MSG_HEARTBEAT` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:72)
const MICOLINK_MSG_HEARTBEAT: u8 = 1;
/// C: `MICOLINK_MSG_RANGE_SENSOR` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:73)
const MICOLINK_MSG_RANGE_SENSOR: u8 = 81;
/// C: `MICOLINK_RANGE_SENSOR_LEN` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:87)
const MICOLINK_RANGE_SENSOR_LEN: usize = 20;
/// C: `MICOLINK_STATUS_OK` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:88)
const MICOLINK_STATUS_OK: u8 = 1;
/// C: `MT_FLOW_CM_S_PER_RAD_S` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:93)
const MT_FLOW_CM_S_PER_RAD_S: f32 = 100.0;
/// C: `MT_HEARTBEAT_SILENCE_MS` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:102)
const MT_HEARTBEAT_SILENCE_MS: u32 = 1000;
/// C: `MT_HEARTBEAT_PAYLOAD_LEN` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:103)
const MT_HEARTBEAT_PAYLOAD_LEN: u8 = 13;
/// C: `MT_HEARTBEAT_MODEL_HINT` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:106)
const MT_HEARTBEAT_MODEL_HINT: u8 = 30;
/// C: `MT_OPTICALFLOW_MIN_RANGE` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:108)
const MT_OPTICALFLOW_MIN_RANGE: i32 = 80;
/// C: `MT_OPFLOW_MIN_QUALITY_THRESHOLD` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:109)
const MT_OPFLOW_MIN_QUALITY_THRESHOLD: u8 = 30;
/// C: `MT_OPFLOW_GYRO_DELAY_US` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:127)
const MT_OPFLOW_GYRO_DELAY_US: u32 = 30000;
/// C: `RANGEFINDER_MT_DETECTION_CONE_DECIDEGREES`
/// (src/main/drivers/rangefinder/rangefinder_lidarmt.h:27)
const RANGEFINDER_MT_DETECTION_CONE_DECIDEGREES: i16 = 900;

/// C: `MTRangefinderConfig` (src/main/drivers/rangefinder/rangefinder_lidarmt.h:30)
#[derive(Clone, Copy)]
struct MtRangefinderConfig {
    /// C: `deviceType`
    device_type: u8,
    /// C: `delayMs`
    delay_ms: u8,
    /// C: `maxRangeCm`
    max_range_cm: u16,
}

/// C: `rangefinderConfigs` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:154)
const RANGEFINDER_CONFIGS: [MtRangefinderConfig; 4] = [
    MtRangefinderConfig {
        device_type: hardware::MTF01,
        delay_ms: 10,
        max_range_cm: 800,
    },
    MtRangefinderConfig {
        device_type: hardware::MTF02,
        delay_ms: 20,
        max_range_cm: 250,
    },
    MtRangefinderConfig {
        device_type: hardware::MTF01P,
        delay_ms: 10,
        max_range_cm: 1200,
    },
    MtRangefinderConfig {
        device_type: hardware::MTF02P,
        delay_ms: 20,
        max_range_cm: 600,
    },
];

/// C: `getMTRangefinderDeviceConf` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:161)
fn get_mt_rangefinder_device_conf(
    mt_rangefinder_to_use: u8,
) -> Option<&'static MtRangefinderConfig> {
    RANGEFINDER_CONFIGS
        .iter()
        .find(|cfg| cfg.device_type == mt_rangefinder_to_use)
}

/// C: `mtReadU32` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:170)
fn mt_read_u32(p: &[u8]) -> u32 {
    u32::from(p[0]) | (u32::from(p[1]) << 8) | (u32::from(p[2]) << 16) | (u32::from(p[3]) << 24)
}

/// C: `mtReadS16` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:174)
fn mt_read_s16(p: &[u8]) -> i16 {
    i16::from_le_bytes([p[0], p[1]])
}

/// Ein MicoAir-Modul am Micolink-Protokoll. C: die Statics in
/// rangefinder_lidarmt.c; der Aufrufer hat den Port mit 115200 Baud geöffnet
/// (senden und empfangen), das Öffnen macht C in `mtOpenPort`.
pub struct Micolink {
    /// C: `deviceConf` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:133)
    conf: &'static MtRangefinderConfig,
    /// C: `mtLastFrameMs` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:136)
    last_frame_ms: u32,
    /// C: `mtHeartbeatSeq` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:137)
    heartbeat_seq: u8,
    /// C: `mtFrameBuf` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:139)
    frame_buf: [u8; MICOLINK_MAX_FRAME],
    /// C: `mtFramePos` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:140)
    frame_pos: usize,
    /// C: `mtFrameSize` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:141)
    frame_size: usize,
    /// C: `hasRFNewData` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:131)
    has_new_data: bool,
    /// C: `rfSensorData.distanceMm` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:132);
    /// `timestampUs` desselben Structs wird in C nur geschrieben, nie gelesen.
    distance_mm: i32,
    /// C: `flowSumX` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:146)
    flow_sum_x: i32,
    /// C: `flowSumY` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:147)
    flow_sum_y: i32,
    /// C: `flowQualitySum` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:148)
    flow_quality_sum: u32,
    /// C: `flowFrames` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:149)
    flow_frames: u32,
    /// C: `flowPackets` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:150)
    flow_packets: u32,
    /// C: `flowLatestUs` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:151)
    flow_latest_us: u32,
    /// C: `opticalflowSensorData` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:129)
    sensor_data: FlowData,
}

impl Micolink {
    /// `None`: `hardware` ist keines der vier Module. Das erste Lebenszeichen
    /// geht beim ersten Aufruf ohne vorherigen Rahmen hinaus, darum steht die
    /// Uhr hier um die Stille zurück wie in C `mtOpenPort` beim Öffnen.
    /// C: `getMTRangefinderDeviceConf` (rangefinder_lidarmt.c:161) und
    /// `mtOpenPort` (:306, besonders :321)
    pub fn new(hardware: u8, now: Now) -> Option<Self> {
        let conf = get_mt_rangefinder_device_conf(hardware)?;
        Some(Self {
            conf,
            last_frame_ms: now.ms.wrapping_sub(MT_HEARTBEAT_SILENCE_MS),
            heartbeat_seq: 0,
            frame_buf: [0; MICOLINK_MAX_FRAME],
            frame_pos: 0,
            frame_size: 0,
            has_new_data: false,
            distance_mm: 0,
            flow_sum_x: 0,
            flow_sum_y: 0,
            flow_quality_sum: 0,
            flow_frames: 0,
            flow_packets: 0,
            flow_latest_us: 0,
            sensor_data: FlowData::default(),
        })
    }

    /// Angaben für `sensors/rangefinder`. C: die Felder, die `mtRangefinderDetect`
    /// am Gerät setzt (src/main/drivers/rangefinder/rangefinder_lidarmt.c:346-366)
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            delay_ms: u32::from(self.conf.delay_ms),
            max_range_cm: self.conf.max_range_cm as i16,
            cone: RANGEFINDER_MT_DETECTION_CONE_DECIDEGREES,
            cone_extended: RANGEFINDER_MT_DETECTION_CONE_DECIDEGREES,
        }
    }

    /// Angaben für `sensors/opticalflow`. C: die Felder, die `mtOpticalflowDetect`
    /// am Gerät setzt (src/main/drivers/rangefinder/rangefinder_lidarmt.c:395-415)
    pub fn flow_info(&self) -> FlowInfo {
        FlowInfo {
            delay_ms: u32::from(self.conf.delay_ms),
            min_range_cm: (MT_OPTICALFLOW_MIN_RANGE / 10) as i16,
            min_quality: MT_OPFLOW_MIN_QUALITY_THRESHOLD,
            gyro_delay_us: MT_OPFLOW_GYRO_DELAY_US,
        }
    }

    /// Bytes auswerten, nötigenfalls ein Lebenszeichen senden.
    /// C: `mtRangefinderUpdate` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:330)
    pub fn update(&mut self, now: Now, port: &mut dyn Serial) {
        self.poll(now, port);
    }

    /// Neuer Messwert in cm, sonst `NO_NEW_DATA`; jeder Wert kommt nur einmal.
    /// C: `mtRangefinderGetDistance` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:336)
    pub fn take_distance(&mut self) -> i32 {
        if !self.has_new_data {
            return NO_NEW_DATA;
        }
        self.has_new_data = false;
        if self.distance_mm >= 0 {
            self.distance_mm / 10
        } else {
            OUT_OF_RANGE
        }
    }

    /// Fluss von vorn beginnen. C: `mtOpticalflowInit`
    /// (src/main/drivers/rangefinder/rangefinder_lidarmt.c:370); wie dort bleibt
    /// der letzte veröffentlichte Messwert ausser dem Zeitstempel unangetastet.
    pub fn start_flow(&mut self, now: Now) {
        self.flow_sum_x = 0;
        self.flow_sum_y = 0;
        self.flow_quality_sum = 0;
        self.flow_frames = 0;
        self.flow_packets = 0;
        self.flow_latest_us = now.us;
        self.sensor_data.time_us = self.flow_latest_us;
    }

    /// Bytes auswerten, Fluss berechnen und den Messwert liefern.
    /// C: `mtOpticalflowUpdate` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:383)
    /// und `mtOpticalflowGetData` (:390)
    pub fn flow(&mut self, now: Now, port: &mut dyn Serial) -> FlowData {
        self.poll(now, port);
        self.publish();
        self.sensor_data
    }

    /// C: `mtPoll` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:287)
    ///
    /// Die C-Abfrage `mtSerialPort == NULL` (:289) entfällt: Ein `Micolink`
    /// existiert nur mit geöffnetem Port. Solange das Modul schweigt, geht je
    /// Aufruf ein Lebenszeichen hinaus; erst ein gültiger Rahmen stellt es ab.
    fn poll(&mut self, now: Now, port: &mut dyn Serial) {
        while port.available() > 0 {
            let Some(byte) = port.read() else {
                break;
            };
            self.parse_byte(byte, now);
        }

        if now
            .ms
            .wrapping_sub(self.last_frame_ms.wrapping_add(MT_HEARTBEAT_SILENCE_MS))
            as i32
            >= 0
        {
            self.send_heartbeat(now, port);
        }
    }

    /// C: `mtSendHeartbeat` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:184)
    ///
    /// Nothing is written once it is streaming; the heartbeat is only how a module
    /// sitting in AUTO is told what is listening to it.
    fn send_heartbeat(&mut self, now: Now, port: &mut dyn Serial) {
        let mut frame = [0u8; MICOLINK_HEADER_SIZE + MT_HEARTBEAT_PAYLOAD_LEN as usize + 1];
        frame[0] = MICOLINK_HEAD;
        frame[1] = MICOLINK_DEV_PC_GCS;
        frame[2] = 0; // system id
        frame[3] = MICOLINK_MSG_HEARTBEAT;
        frame[4] = self.heartbeat_seq;
        self.heartbeat_seq = self.heartbeat_seq.wrapping_add(1);
        frame[5] = MT_HEARTBEAT_PAYLOAD_LEN;
        frame[6..10].copy_from_slice(&now.ms.to_le_bytes());
        frame[10] = MT_HEARTBEAT_MODEL_HINT;
        frame[11] = 0;
        frame[12] = 1;
        frame[13] = 0;
        frame[14] = 1;
        // frame[15..19]: trailing uint32, always zero
        let checksum = frame[..frame.len() - 1]
            .iter()
            .fold(0u8, |a, b| a.wrapping_add(*b));
        frame[frame.len() - 1] = checksum;
        port.write_all(&frame);
    }

    /// C: `mtHandleRangeSensor` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:219)
    ///
    /// An unusable frame contributes nothing rather than a zero, which would
    /// otherwise be averaged in as though the craft had stopped moving.
    fn handle_range_sensor(&mut self, now: Now) {
        // Der Aufrufer hat Nutzlastlänge >= 20 geprüft; die Felder werden erst
        // gelesen, dann verändert, weil der Puffer zu self gehört.
        let payload =
            &self.frame_buf[MICOLINK_HEADER_SIZE..MICOLINK_HEADER_SIZE + MICOLINK_RANGE_SENSOR_LEN];
        let distance_mm = mt_read_u32(&payload[4..]);
        let dis_status = payload[10];
        let flow_x = mt_read_s16(&payload[12..]);
        let flow_y = mt_read_s16(&payload[14..]);
        let flow_quality = payload[16];
        let flow_status = payload[17];

        let distance_valid = dis_status == MICOLINK_STATUS_OK
            && distance_mm > 0
            && distance_mm <= u32::from(self.conf.max_range_cm) * 10;
        self.distance_mm = if distance_valid {
            distance_mm as i32
        } else {
            -1
        };
        self.has_new_data = true;

        self.flow_latest_us = now.us;
        self.flow_packets = self.flow_packets.wrapping_add(1);

        if flow_status == MICOLINK_STATUS_OK {
            self.flow_sum_x = self.flow_sum_x.wrapping_add(i32::from(flow_x));
            self.flow_sum_y = self.flow_sum_y.wrapping_add(i32::from(flow_y));
            self.flow_quality_sum = self.flow_quality_sum.wrapping_add(u32::from(flow_quality));
            self.flow_frames = self.flow_frames.wrapping_add(1);
        }
    }

    /// C: `mtParseByte` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:244)
    fn parse_byte(&mut self, byte: u8, now: Now) {
        if self.frame_pos == 0 && byte != MICOLINK_HEAD {
            return; // hunting for a frame head
        }

        // frame_pos bleibt kleiner als frame_size <= MICOLINK_MAX_FRAME.
        let Some(slot) = self.frame_buf.get_mut(self.frame_pos) else {
            self.frame_pos = 0;
            return;
        };
        *slot = byte;
        self.frame_pos += 1;

        if self.frame_pos == MICOLINK_HEADER_SIZE {
            let payload_length = self.frame_buf[5];
            if payload_length > MICOLINK_MAX_PAYLOAD {
                self.frame_pos = 0; // longer than the protocol allows, so not a head
                return;
            }
            self.frame_size = MICOLINK_HEADER_SIZE + payload_length as usize + 1;
        }

        if self.frame_pos < MICOLINK_HEADER_SIZE || self.frame_pos < self.frame_size {
            return;
        }
        self.frame_pos = 0;

        let mut checksum = 0u8;
        for i in 0..self.frame_size - 1 {
            checksum = checksum.wrapping_add(self.frame_buf[i]);
        }
        if checksum != self.frame_buf[self.frame_size - 1] {
            return;
        }

        // Auch eine andere Nachrichtennummer mit gültiger Prüfsumme ist ein
        // Lebenszeichen des Moduls.
        self.last_frame_ms = now.ms;

        if self.frame_buf[3] == MICOLINK_MSG_RANGE_SENSOR
            && self.frame_buf[5] >= MICOLINK_RANGE_SENSOR_LEN as u8
        {
            self.handle_range_sensor(now);
        }
    }

    /// C: `mtOpticalflowPublish` (src/main/drivers/rangefinder/rangefinder_lidarmt.c:417)
    fn publish(&mut self) {
        if self.flow_packets == 0 {
            return; // nothing arrived; the previous sample and its timestamp stand
        }

        let window_end_us = self.flow_latest_us;
        // Elapsed time no longer scales the flow - the module has already done that
        // - so it serves only as a staleness guard.
        let dt_s = (window_end_us.wrapping_sub(self.sensor_data.time_us) as i32) as f32 / 1e6f32;

        let dt_valid = dt_s > 0.0 && dt_s < 1.0;
        let flow_valid = self.flow_frames > 0;
        // The range travels in the same frame as the flow, so it always describes
        // the moment the flow was measured; only its value has to be checked.
        let range_valid = self.distance_mm >= MT_OPTICALFLOW_MIN_RANGE;

        self.sensor_data.time_us = window_end_us;
        self.sensor_data.dt_valid = dt_valid;
        self.sensor_data.range_valid = range_valid;
        self.sensor_data.flow_valid = dt_valid && flow_valid;

        if dt_valid && flow_valid {
            self.sensor_data.rate[0] =
                self.flow_sum_x as f32 / self.flow_frames as f32 / MT_FLOW_CM_S_PER_RAD_S;
            self.sensor_data.rate[1] =
                self.flow_sum_y as f32 / self.flow_frames as f32 / MT_FLOW_CM_S_PER_RAD_S;
            self.sensor_data.quality =
                ((self.flow_quality_sum / self.flow_frames).wrapping_mul(100) / 255) as i16;
        } else {
            self.sensor_data.rate = [0.0, 0.0];
            self.sensor_data.quality = 0;
        }

        if !range_valid {
            self.sensor_data.quality = FLOW_OUT_OF_RANGE;
        }

        self.flow_sum_x = 0;
        self.flow_sum_y = 0;
        self.flow_quality_sum = 0;
        self.flow_frames = 0;
        self.flow_packets = 0;
    }
}
