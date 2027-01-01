// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder_pb04.c

//! Abstands- und Flusssensor Bamu PB04 in seinem eigenen Protokoll.
//!
//! Rahmen auf der Leitung (C: rangefinder_pb04.c:93-121): Kopfbyte `0xFE`,
//! feste Nutzbytezahl `0x0E`, dann little-endian die Flussanteile als `f32`
//! (Radiant), das Integrationsfenster in Mikrosekunden (`u16`), der Abstand in
//! Millimetern (`u16`), die Kennung `valid` und die Abstandsgüte, eine
//! XOR-Prüfsumme über die Nutzbytes und das Endbyte `0x55`.
//!
//! Beide Hälften des Moduls (Abstand und Fluss) kommen im selben Rahmen auf
//! derselben UART an; welche Aufgabe zuerst läuft, liest für beide. Der
//! Zustand liegt darum in einem Typ, den der Aufrufer besitzt (C: die Statics
//! in rangefinder_pb04.c:138-171 und :461).

use bf_hal_api::serial::Serial;

use super::{DeviceInfo, FlowData, FlowInfo, Now, FLOW_OUT_OF_RANGE, NO_NEW_DATA, OUT_OF_RANGE};

/// C: `PB04_PROTOCOL_COMMAND` (src/main/drivers/rangefinder/rangefinder_pb04.c:76)
const PB04_PROTOCOL_COMMAND: &[u8] = b"<Agreement:0>";
/// C: `PB04_COMMAND_DELAY_MS` (src/main/drivers/rangefinder/rangefinder_pb04.c:81)
const PB04_COMMAND_DELAY_MS: u32 = 3500;
/// C: `PB04_RANGE_MIN_MM` (src/main/drivers/rangefinder/rangefinder_pb04.c:85)
const PB04_RANGE_MIN_MM: u16 = 20;
/// C: `PB04_RANGE_MAX_MM` (src/main/drivers/rangefinder/rangefinder_pb04.c:86)
const PB04_RANGE_MAX_MM: u16 = 6000;
/// C: `PB04_DETECTION_CONE_DECIDEGREES` (src/main/drivers/rangefinder/rangefinder_pb04.c:91)
const PB04_DETECTION_CONE_DECIDEGREES: i16 = 900;
/// C: `PB04_FRAME_HEADER` (src/main/drivers/rangefinder/rangefinder_pb04.c:123)
const PB04_FRAME_HEADER: u8 = 0xFE;
/// C: `PB04_FRAME_PAYLOAD_LEN` (src/main/drivers/rangefinder/rangefinder_pb04.c:124)
const PB04_FRAME_PAYLOAD_LEN: u8 = 0x0E;
/// C: `PB04_FRAME_TAIL` (src/main/drivers/rangefinder/rangefinder_pb04.c:125)
const PB04_FRAME_TAIL: u8 = 0x55;
/// C: `PB04_FRAME_SIZE` (src/main/drivers/rangefinder/rangefinder_pb04.c:126)
const PB04_FRAME_SIZE: usize = 18;
/// C: `PB04_FRAME_PAYLOAD_POS` (src/main/drivers/rangefinder/rangefinder_pb04.c:127)
const PB04_FRAME_PAYLOAD_POS: usize = 2;
/// C: `PB04_FRAME_CHECKSUM_POS` (src/main/drivers/rangefinder/rangefinder_pb04.c:128)
const PB04_FRAME_CHECKSUM_POS: usize = 16;
/// C: `PB04_FLOW_VALID` (src/main/drivers/rangefinder/rangefinder_pb04.c:131)
const PB04_FLOW_VALID: u8 = 0xF5;
/// C: `PB04_BANNER_MARKER` (src/main/drivers/rangefinder/rangefinder_pb04.c:156)
const PB04_BANNER_MARKER: &[u8; 6] = b"<Ready";
/// C: `RANGEFINDER_PB04_TASK_PERIOD_MS` (src/main/drivers/rangefinder/rangefinder_pb04.h:32)
const RANGEFINDER_PB04_TASK_PERIOD_MS: u32 = 10;
/// C: `PB04_OPTICALFLOW_MIN_RANGE_MM` (src/main/drivers/rangefinder/rangefinder_pb04.c:443)
const PB04_OPTICALFLOW_MIN_RANGE_MM: i32 = 80;
/// C: `PB04_OPFLOW_MIN_QUALITY_THRESHOLD` (src/main/drivers/rangefinder/rangefinder_pb04.c:444)
const PB04_OPFLOW_MIN_QUALITY_THRESHOLD: u8 = 30;
/// C: `PB04_OPFLOW_GYRO_DELAY_US` (src/main/drivers/rangefinder/rangefinder_pb04.c:459)
const PB04_OPFLOW_GYRO_DELAY_US: u32 = 30000;

/// Ein PB04 an einer seriellen Schnittstelle. C: die Statics in
/// rangefinder_pb04.c:138-171 und :461; der Aufrufer öffnet den Port
/// (115200 Baud, senden und empfangen, C: `PB04_BAUDRATE` :69) und besitzt
/// diesen Wert.
pub struct Pb04 {
    /// C: `rfSensorData.distanceMm` (src/main/drivers/rangefinder/rangefinder_pb04.c:135),
    /// negativ für ausserhalb des Messbereichs
    rf_distance_mm: i32,
    /// C: `rfSensorData.timestampUs` (:136); in C wie hier nur geschrieben,
    /// nie gelesen
    #[allow(dead_code)]
    rf_timestamp_us: u32,
    /// C: `hasRFNewData` (:139)
    has_rf_new_data: bool,
    /// C: `pb04ProtocolSelected` (:142)
    protocol_selected: bool,
    /// C: `pb04CommandSent` (:143)
    command_sent: bool,
    /// C: `pb04PortOpenedMs` (:144)
    port_opened_ms: u32,
    /// C: `pb04FrameBuf` (:146)
    frame_buf: [u8; PB04_FRAME_SIZE],
    /// C: `pb04FramePos` (:147)
    frame_pos: usize,
    /// C: `pb04BannerMatch` (:157)
    banner_match: u8,
    /// C: `pb04CommandDue` (:158)
    command_due: bool,
    /// C: `flowSumX` (:166), Radiant, über die Rahmen aufsummiert
    flow_sum_x: f32,
    /// C: `flowSumY` (:167)
    flow_sum_y: f32,
    /// C: `flowIntegrationUs` (:168), aufsummierte Fenster der Rahmen oben
    flow_integration_us: u32,
    /// C: `flowFrames` (:169), aufsummierte, also brauchbare Rahmen
    flow_frames: u32,
    /// C: `flowPackets` (:170), gesehene Rahmen, brauchbar oder nicht
    flow_packets: u32,
    /// C: `flowLatestUs` (:171), Ankunft des jüngsten Rahmens
    flow_latest_us: u32,
    /// C: `opticalflowSensorData` (:461)
    flow_data: FlowData,
}

impl Pb04 {
    /// Der Aufrufer hat den Port geöffnet; `now` ist der Zeitpunkt des
    /// Öffnens. C: src/main/drivers/rangefinder/rangefinder_pb04.c:374 (`pb04OpenPort`)
    ///
    /// Die C-Abfrage `identifier == SERIAL_PORT_NONE` und das Öffnen selbst
    /// entfallen: Ein `Pb04` existiert nur mit geöffnetem Port. Wie in C
    /// beginnt der Zähler der Initialisierungszeit hier statt beim Boot,
    /// weil das der erste Moment ist, in dem das Modul gehört werden könnte.
    pub fn new(now: Now) -> Self {
        Self {
            // C: `rfSensorData = { RANGEFINDER_NO_NEW_DATA, 0 }` (:138)
            rf_distance_mm: NO_NEW_DATA,
            rf_timestamp_us: 0,
            has_rf_new_data: false,
            protocol_selected: false,
            command_sent: false,
            port_opened_ms: now.ms,
            frame_buf: [0; PB04_FRAME_SIZE],
            frame_pos: 0,
            banner_match: 0,
            command_due: false,
            flow_sum_x: 0.0,
            flow_sum_y: 0.0,
            flow_integration_us: 0,
            flow_frames: 0,
            flow_packets: 0,
            flow_latest_us: 0,
            flow_data: FlowData::default(),
        }
    }

    /// Angaben für `sensors/rangefinder`. C: die Felder, die
    /// `pb04RangefinderDetect` am Gerät setzt
    /// (src/main/drivers/rangefinder/rangefinder_pb04.c:422-433)
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            delay_ms: RANGEFINDER_PB04_TASK_PERIOD_MS,
            max_range_cm: (PB04_RANGE_MAX_MM / 10) as i16,
            cone: PB04_DETECTION_CONE_DECIDEGREES,
            cone_extended: PB04_DETECTION_CONE_DECIDEGREES,
        }
    }

    /// Angaben für `sensors/opticalflow`. C: die Felder, die
    /// `pb04OpticalflowDetect` am Gerät setzt
    /// (src/main/drivers/rangefinder/rangefinder_pb04.c:496-512)
    pub fn flow_info(&self) -> FlowInfo {
        FlowInfo {
            delay_ms: RANGEFINDER_PB04_TASK_PERIOD_MS,
            min_range_cm: (PB04_OPTICALFLOW_MIN_RANGE_MM / 10) as i16,
            min_quality: PB04_OPFLOW_MIN_QUALITY_THRESHOLD,
            gyro_delay_us: PB04_OPFLOW_GYRO_DELAY_US,
        }
    }

    /// Bytes auswerten, nötigenfalls den Protokollbefehl senden.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:402 (`pb04RangefinderUpdate`,
    /// dort nur `pb04Poll`)
    pub fn update(&mut self, now: Now, port: &mut dyn Serial) {
        self.poll(now, port);
    }

    /// Neuer Messwert in cm, sonst [`NO_NEW_DATA`]; jeder Wert kommt nur
    /// einmal. C: src/main/drivers/rangefinder/rangefinder_pb04.c:410
    /// (`pb04RangefinderGetDistance`)
    pub fn take_distance(&mut self) -> i32 {
        if self.has_rf_new_data {
            self.has_rf_new_data = false;
            return if self.rf_distance_mm >= 0 {
                self.rf_distance_mm / 10
            } else {
                OUT_OF_RANGE
            };
        }
        NO_NEW_DATA
    }

    /// Fluss von vorn beginnen. C: src/main/drivers/rangefinder/rangefinder_pb04.c:465
    /// (`pb04OpticalflowInit`)
    pub fn start_flow(&mut self, now: Now) {
        self.flow_sum_x = 0.0;
        self.flow_sum_y = 0.0;
        self.flow_integration_us = 0;
        self.flow_frames = 0;
        self.flow_packets = 0;
        self.flow_latest_us = now.us;
        // Without this the first publish measures its elapsed time from zero and
        // discards a sample for being impossibly stale.
        self.flow_data.time_us = self.flow_latest_us;
    }

    /// Bytes auswerten, Fluss berechnen und die Messdaten liefern.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:481 (`pb04OpticalflowUpdate`)
    /// und :489 (`pb04OpticalflowGetData`)
    pub fn flow(&mut self, now: Now, port: &mut dyn Serial) -> FlowData {
        self.poll(now, port);
        self.publish();
        self.flow_data
    }

    /// Alles Abgepufferte auswerten, danach nötigenfalls den Befehl senden.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:348 (`pb04Poll`)
    ///
    /// Die C-Abfrage `pb04SerialPort == NULL` (:351) entfällt: Der Port ist
    /// immer geöffnet. Gesendet wird nach dem Leeren statt davor, damit ein
    /// in diesem Durchlauf gesehenes `<Ready` noch in diesem Durchlauf
    /// beantwortet wird.
    fn poll(&mut self, now: Now, port: &mut dyn Serial) {
        while port.available() > 0 {
            let Some(c) = port.read() else {
                break;
            };
            if !self.protocol_selected {
                self.watch_for_banner(c);
            }
            self.parse_byte(c, now.us);
        }
        self.select_protocol(now.ms, port);
    }

    /// Den Befehl zur Protokollauswahl hinaussschicken, wenn er fällig ist.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:199 (`pb04SelectProtocol`)
    ///
    /// Einmal pro Boot und nur, solange das Modul noch nicht verstanden wird:
    /// Ein Modul, das schon in diesem Protokoll antwortet - der übliche Fall,
    /// die Wahl ist in seinem nichtflüchtigen Speicher gespeichert - bleibt in
    /// Ruhe. Bevorzugt geht der Befehl auf den Rücken der Bereitschaftszeile,
    /// die das Modul in jedem Protokoll sendet; ansonsten, sobald es Zeit zur
    /// Initialisierung hatte. Das C-Abprüfen `!pb04SerialPort` (:203) entfällt
    /// mit dem immer geöffneten Port.
    fn select_protocol(&mut self, now_ms: u32, port: &mut dyn Serial) {
        if self.command_sent || self.protocol_selected {
            return;
        }
        if !self.command_due
            && (now_ms.wrapping_sub(self.port_opened_ms.wrapping_add(PB04_COMMAND_DELAY_MS)) as i32)
                < 0
        {
            return;
        }
        port.write_all(PB04_PROTOCOL_COMMAND);
        self.command_sent = true;
    }

    /// Auf die Bereitschaftszeile des Moduls im eingehenden ASCII achten.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:230 (`pb04WatchForBanner`)
    ///
    /// Gesehen wird sie nur, solange noch kein gültiger Rahmen kam (Aufrufer);
    /// sie markiert den einen Moment, in dem das Modul bekanntlich zuhört
    /// statt zu senden. Die Suche ist eine rollierende über die Markierung
    /// statt über einen Puffer, denn die Zeile muss nur erkannt, nicht
    /// gelesen werden.
    fn watch_for_banner(&mut self, c: u8) {
        if Some(&c) == PB04_BANNER_MARKER.get(self.banner_match as usize) {
            self.banner_match += 1;
            if self.banner_match as usize == PB04_BANNER_MARKER.len() {
                self.banner_match = 0;
                self.command_due = true;
            }
        } else {
            // A mismatch can still be the start of the marker.
            self.banner_match = u8::from(c == PB04_BANNER_MARKER[0]);
        }
    }

    /// Ein Byte in den Rahmenparser geben. C:
    /// src/main/drivers/rangefinder/rangefinder_pb04.c:292 (`pb04ParseByte`)
    fn parse_byte(&mut self, c: u8, now_us: u32) {
        match self.frame_pos {
            // Hunting for a header; anything else is the tail of a frame that was
            // already rejected, or the module's reply to the protocol command.
            0 if c != PB04_FRAME_HEADER => return,
            1 if c != PB04_FRAME_PAYLOAD_LEN => {
                // Not a frame after all.  This byte can still be the header of the
                // next one, so it is offered to the hunt rather than dropped.
                self.frame_pos = 0;
                if c == PB04_FRAME_HEADER {
                    self.frame_buf[0] = c;
                    self.frame_pos = 1;
                }
                return;
            }
            _ => {}
        }

        if let Some(slot) = self.frame_buf.get_mut(self.frame_pos) {
            *slot = c;
        }
        self.frame_pos += 1;

        if self.frame_pos < PB04_FRAME_SIZE {
            return;
        }
        self.frame_pos = 0;

        if self.frame_buf[PB04_FRAME_SIZE - 1] != PB04_FRAME_TAIL {
            return;
        }

        let mut checksum = 0u8;
        for byte in &self.frame_buf[PB04_FRAME_PAYLOAD_POS..PB04_FRAME_CHECKSUM_POS] {
            checksum ^= byte;
        }
        if checksum != self.frame_buf[PB04_FRAME_CHECKSUM_POS] {
            return;
        }

        self.handle_frame(now_us);
    }

    /// Einen vollständigen, geprüften Rahmen auswerten. C:
    /// src/main/drivers/rangefinder/rangefinder_pb04.c:246 (`pb04HandleFrame`)
    ///
    /// Die `DEBUG_SET`-Aufrufe entfallen. Ein wohlgeformter Rahmen ist die
    /// einzige Bestätigung, dass das Modul in diesem Protokoll antwortet; die
    /// Antwort auf den Befehl selbst ist nicht unterscheidbar.
    fn handle_frame(&mut self, now_us: u32) {
        // Offsets within the payload, i.e. the frame layout above less its two
        // header bytes. Gelesen wird erst, dann verändert, weil die Nutzbytes
        // im eigenen Puffer liegen.
        let payload = &self.frame_buf[PB04_FRAME_PAYLOAD_POS..PB04_FRAME_CHECKSUM_POS];
        let flow_x = f32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        let flow_y = f32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
        let window_us = u16::from_le_bytes([payload[8], payload[9]]);
        let distance_mm = u16::from_le_bytes([payload[10], payload[11]]);
        let flow_valid = payload[12];

        self.protocol_selected = true;

        // Beyond its range the module substitutes a fixed 8m reading rather than
        // flagging it (datasheet section 5.1.1), so the module's own limits are the
        // only test available.
        let distance_in_range = (PB04_RANGE_MIN_MM..=PB04_RANGE_MAX_MM).contains(&distance_mm);

        self.rf_distance_mm = if distance_in_range {
            i32::from(distance_mm)
        } else {
            -1
        };
        self.rf_timestamp_us = now_us;
        self.has_rf_new_data = true;

        self.flow_latest_us = now_us;
        self.flow_packets = self.flow_packets.wrapping_add(1);

        // An unusable frame contributes neither its motion nor its window, which is
        // what keeps it from biasing the rate: the divisor sums only the windows of
        // the frames actually added, so dropping one costs a sample, not accuracy.
        if flow_valid == PB04_FLOW_VALID {
            self.flow_sum_x += flow_x;
            self.flow_sum_y += flow_y;
            self.flow_integration_us = self.flow_integration_us.wrapping_add(u32::from(window_us));
            self.flow_frames = self.flow_frames.wrapping_add(1);
        }
    }

    /// Die aufsummierte Bewegung einmal pro Taskdurchlauf zur Rate machen.
    /// C: src/main/drivers/rangefinder/rangefinder_pb04.c:514 (`pb04OpticalflowPublish`)
    fn publish(&mut self) {
        if self.flow_packets == 0 {
            return; // nothing arrived; the previous sample and its timestamp stand
        }

        let window_end_us = self.flow_latest_us;
        // The span the summed motion covers is the sum of the windows the module
        // reported for those frames - not the wall clock since the last publish,
        // which would also count any gap between them.
        //
        // The flow is radians and the window microseconds, so their quotient is
        // radians per microsecond; the 1e6 below is the whole of the scaling the
        // module leaves to apply.
        // Elapsed time is still worth knowing, as a staleness guard and to show in
        // the debug how far apart the publishes are falling.
        let dt_s = (window_end_us.wrapping_sub(self.flow_data.time_us) as i32) as f32 / 1e6f32;

        let dt_valid = dt_s > 0.0 && dt_s < 1.0;
        let flow_valid = self.flow_frames > 0 && self.flow_integration_us > 0;
        // The range travels in the same frame as the flow, so it always describes
        // the moment the flow was measured; only its value has to be checked.
        let range_valid = self.rf_distance_mm >= PB04_OPTICALFLOW_MIN_RANGE_MM;

        self.flow_data.time_us = window_end_us;
        self.flow_data.dt_valid = dt_valid;
        self.flow_data.range_valid = range_valid;
        self.flow_data.flow_valid = dt_valid && flow_valid;

        if dt_valid && flow_valid {
            self.flow_data.rate[0] = self.flow_sum_x * 1e6f32 / self.flow_integration_us as f32;
            self.flow_data.rate[1] = self.flow_sum_y * 1e6f32 / self.flow_integration_us as f32;
            // The frame reports only whether the flow is usable, not how good it
            // is, so a usable frame is published at full quality.
            self.flow_data.quality = 100;
        } else {
            self.flow_data.rate = [0.0, 0.0];
            self.flow_data.quality = 0;
        }

        if !range_valid {
            self.flow_data.quality = FLOW_OUT_OF_RANGE;
        }

        self.flow_sum_x = 0.0;
        self.flow_sum_y = 0.0;
        self.flow_integration_us = 0;
        self.flow_frames = 0;
        self.flow_packets = 0;
    }
}
