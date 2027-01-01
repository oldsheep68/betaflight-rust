// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/rcdevice.c

//! Protokoll zu einer RunCam-Kamera: Fragen senden, Antworten mit Wiederholung
//! und Zeitgrenze auswerten, Lageanfragen der Kamera erkennen.
//! C: src/main/io/rcdevice.c, src/main/io/rcdevice.h

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::RcdeviceConfig;
use bf_hal_api::serial::Serial;

/// Fähigkeiten. C: rcdevice_features_e (src/main/io/rcdevice.h:52)
pub mod feature {
    /// C: RCDEVICE_PROTOCOL_FEATURE_SIMULATE_POWER_BUTTON
    pub const POWER_BUTTON: u16 = 1;
    /// C: RCDEVICE_PROTOCOL_FEATURE_SIMULATE_WIFI_BUTTON
    pub const WIFI_BUTTON: u16 = 2;
    /// C: RCDEVICE_PROTOCOL_FEATURE_CHANGE_MODE
    pub const CHANGE_MODE: u16 = 4;
    /// C: RCDEVICE_PROTOCOL_FEATURE_FC_ATTITUDE
    pub const ATTITUDE: u16 = 1 << 9;
}

/// C: RCDEVICE_PROTOCOL_HEADER (src/main/io/rcdevice.h:29)
pub const RCDEVICE_PROTOCOL_HEADER: u8 = 0xCC;
/// C: RCDEVICE_PROTOCOL_MAX_PACKET_SIZE (src/main/io/rcdevice.h:31)
pub const RCDEVICE_PROTOCOL_MAX_PACKET_SIZE: usize = 64;
/// C: RCDEVICE_PROTOCOL_MAX_DATA_SIZE (src/main/io/rcdevice.h:32)
pub const RCDEVICE_PROTOCOL_MAX_DATA_SIZE: usize = 62;
/// C: RCDEVICE_PROTOCOL_COMMAND_GET_DEVICE_INFO (src/main/io/rcdevice.h:35)
pub const RCDEVICE_PROTOCOL_COMMAND_GET_DEVICE_INFO: u8 = 0x00;
/// C: RCDEVICE_PROTOCOL_COMMAND_CAMERA_CONTROL (src/main/io/rcdevice.h:37)
pub const RCDEVICE_PROTOCOL_COMMAND_CAMERA_CONTROL: u8 = 0x01;
/// C: RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS (src/main/io/rcdevice.h:39)
pub const RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS: u8 = 0x02;
/// C: RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE (src/main/io/rcdevice.h:40)
pub const RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE: u8 = 0x03;
/// C: RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION (src/main/io/rcdevice.h:41)
pub const RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION: u8 = 0x04;
/// C: RCDEVICE_PROTOCOL_COMMAND_REQUEST_FC_ATTITUDE (src/main/io/rcdevice.h:42)
pub const RCDEVICE_PROTOCOL_COMMAND_REQUEST_FC_ATTITUDE: u8 = 0x50;
/// C: RCSPLIT_PACKET_HEADER (src/main/io/rcdevice.h:45)
pub const RCSPLIT_PACKET_HEADER: u8 = 0x55;
/// C: RCSPLIT_PACKET_CMD_CTRL (src/main/io/rcdevice.h:46)
pub const RCSPLIT_PACKET_CMD_CTRL: u8 = 0x01;
/// C: RCSPLIT_PACKET_TAIL (src/main/io/rcdevice.h:47)
pub const RCSPLIT_PACKET_TAIL: u8 = 0xAA;

/// C: RCDEVICE_PROTOCOL_RCSPLIT_VERSION (rcdevice_protocol_version_e, src/main/io/rcdevice.h:84)
pub const RCDEVICE_PROTOCOL_RCSPLIT_VERSION: u8 = 0;
/// C: RCDEVICE_PROTOCOL_VERSION_1_0 (src/main/io/rcdevice.h:87)
pub const RCDEVICE_PROTOCOL_VERSION_1_0: u8 = 1;

/// C: SERIAL_PORT_NONE (src/main/io/serial.h:86)
const SERIAL_PORT_NONE: i8 = -1;

/// C: rcdeviceResponseStatus_e (src/main/io/rcdevice.h:107)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// C: RCDEVICE_RESP_SUCCESS
    Success,
    /// C: RCDEVICE_RESP_INCORRECT_CRC
    WrongCrc,
    /// C: RCDEVICE_RESP_TIMEOUT
    Timeout,
}

/// Antwort auf eine Menütaste, geht an `control.rs`. C: Aufruf von `parserFunc`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    /// Befehl der beantworter Anfrage. C: command des Kontexts
    pub command: u8,
    /// gesendeter Parameter, sonst 0. C: paramData[0]
    pub parameter: u8,
    pub outcome: Outcome,
    /// C: recvBuf[1]
    pub data: u8,
}

/// C: rcdeviceRespParseFunc — welches Auswertungsprogramm eine Anfrage hat
/// (src/main/io/rcdevice.h:112). `userInfo` entfällt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// C: runcamDeviceParseV2DeviceInfo — Suche nach einer Kamera mit Protokoll 1
    DeviceInfo,
    /// C: runcamDeviceParseV1DeviceInfo — Suche nach einer alten Kamera (RCSPLIT)
    OldCamera,
    /// C: parseFunc des Aufrufers, etwa rcdeviceSimulationRespHandle; meldet über `on_answer`
    Menu,
}

/// C: rcdeviceResponseParseContext_t (src/main/io/rcdevice.h:113), ohne `userInfo`.
/// Der Empfangspuffer liegt in [`Camera::recv_buf`], wie in C alle Kontexte
/// denselben `recvBuf` benutzen.
struct Waiting {
    /// C: command
    command: u8,
    /// C: expectedRespLen
    expected_resp_len: u8,
    /// C: recvRespLen
    recv_resp_len: u8,
    /// C: timeout
    timeout: u32,
    /// C: timeoutTimestamp; 0 bedeutet ohne Zeitgrenze warten
    timeout_timestamp: u32,
    /// C: paramData
    param_data: [u8; RCDEVICE_PROTOCOL_MAX_DATA_SIZE],
    /// C: paramDataLen
    param_data_len: u8,
    /// C: protocolVersion
    protocol_version: u8,
    /// C: maxRetryTimes
    max_retry_times: i32,
    /// C: parserFunc
    kind: Kind,
    /// C: result; das memset im C-Original setzt RCDEVICE_RESP_SUCCESS (0)
    result: Outcome,
}

/// C: RCDEVICE_PARSER_STATE (src/main/io/rcdevice.c:42). WAITING_DATA_LENGTH und
/// WAITING_DATA sind unerreichbar und entfallen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ParseState {
    /// C: RCDEVICE_STATE_WAITING_HEADER
    Header,
    /// C: RCDEVICE_STATE_WAITING_COMMAND
    Command,
    /// C: RCDEVICE_STATE_WAITING_CRC
    Crc,
}

/// C: runcamDeviceRequestParseContext_t (src/main/io/rcdevice.c:50), ohne die
/// unerreichbaren Datenzustände und ohne `crc` (wird lokal gerechnet).
struct RequestParser {
    /// C: state
    state: ParseState,
    /// C: request.command
    command: u8,
    /// C: lastRecvDataTimestamp (dort timeUs_t, beschrieben mit millis())
    last_recv_ms: u32,
    /// C: isParseDone
    parse_done: bool,
}

impl RequestParser {
    /// C: memset auf 0, danach der Zustand. C-FIX(F-090): an beiden Stellen
    /// wartet der Empfänger wieder auf das Kopfbyte; C springt nach einer Pause
    /// auf WAITING_COMMAND und nach einem unbekannten Befehl auf den Bytewert 0xCC.
    fn reset(&mut self, state: ParseState) {
        *self = Self {
            state,
            command: 0,
            last_recv_ms: 0,
            parse_done: false,
        };
    }
}

/// Eine Kamera am RunCam-Device-Protokoll. C: runcamDevice_t zusammen mit den
/// Modulvariablen `waitingResponseQueue`, `recvBuf`, `requestParserContext` und
/// `currentDevice` (src/main/io/rcdevice.c:66-72).
pub struct Camera {
    /// C: device->serialPort != NULL; das Öffnen selbst ist nicht Teil dieser Aufgabe
    open: bool,
    /// C: device->info.protocolVersion
    protocol_version: u8,
    /// C: device->info.features
    features: u16,
    /// C: device->isReady
    ready: bool,
    /// C: waitingResponseQueue mit MAX_WAITING_RESPONSES 1: höchstens eine offene Anfrage
    waiting: Option<Waiting>,
    /// C: recvBuf — von allen Anfragen gemeinsam benutzt und nie gelöscht
    recv_buf: [u8; RCDEVICE_PROTOCOL_MAX_PACKET_SIZE],
    /// C: requestParserContext
    parser: RequestParser,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    /// Nicht bereit, nichts offen. C: statische Initialisierung von `runcamDevice`
    /// und `requestParserContext` (src/main/io/rcdevice_cam.c:44, src/main/io/rcdevice.c:70)
    pub const fn new() -> Self {
        Self {
            open: false,
            protocol_version: 0,
            features: 0,
            ready: false,
            waiting: None,
            recv_buf: [0; RCDEVICE_PROTOCOL_MAX_PACKET_SIZE],
            parser: RequestParser {
                state: ParseState::Header,
                command: 0,
                last_recv_ms: 0,
                parse_done: false,
            },
        }
    }

    /// Nach dem Öffnen mit 115200 Baud. C: runcamDeviceInit (src/main/io/rcdevice.c:292)
    pub fn init(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial) {
        self.ready = false;
        if cfg.rcdevice_uart != SERIAL_PORT_NONE {
            // C: openSerialPort(…, 115200, …); das Öffnen liegt beim Aufrufer
            self.open = true;
            self.protocol_version = cfg.protocolVersion;
            self.get_device_info(cfg, now_ms, port);
        }
    }

    /// C: runcamDeviceGetDeviceInfo (src/main/io/rcdevice.c:285)
    fn get_device_info(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial) {
        self.send_request_and_wait(
            now_ms,
            port,
            RCDEVICE_PROTOCOL_COMMAND_GET_DEVICE_INFO,
            &[],
            cfg.initDeviceAttemptInterval,
            i32::from(cfg.initDeviceAttempts),
            Kind::DeviceInfo,
        );
    }

    /// C: rcdeviceReceive (src/main/io/rcdevice.c:394). `on_answer` wird für jede
    /// Antwort auf eine Menütaste gerufen, auch bei Fehlern.
    pub fn receive(
        &mut self,
        cfg: &RcdeviceConfig,
        now_ms: u32,
        port: &mut dyn Serial,
        on_answer: &mut dyn FnMut(Answer),
    ) {
        // C: erste Schleife — die Anfragen des FC
        loop {
            enum Act {
                Read,
                Retry,
                Expired,
            }
            let act = {
                let Some(w) = &self.waiting else {
                    break;
                };
                // C: getWaitingResponse (src/main/io/rcdevice.c:352)
                if w.timeout_timestamp != 0 && now_ms.wrapping_sub(w.timeout_timestamp) as i32 > 0 {
                    if w.max_retry_times > 0 {
                        Act::Retry
                    } else {
                        Act::Expired
                    }
                } else {
                    Act::Read
                }
            };
            match act {
                Act::Read => {
                    if port.available() == 0 {
                        break;
                    }
                    let Some(c) = port.read() else {
                        break;
                    };
                    self.receive_response_byte(c, on_answer);
                }
                Act::Retry => {
                    let (command, protocol_version, param_len, param_data) = {
                        let Some(w) = &self.waiting else {
                            break;
                        };
                        (
                            w.command,
                            w.protocol_version,
                            usize::from(w.param_data_len),
                            w.param_data,
                        )
                    };
                    match protocol_version {
                        RCDEVICE_PROTOCOL_VERSION_1_0 => {
                            self.send_packet(port, command, &param_data[..param_len])
                        }
                        RCDEVICE_PROTOCOL_RCSPLIT_VERSION => {
                            rcsplit_send_command(self.open, port, command)
                        }
                        _ => {}
                    }
                    if let Some(w) = &mut self.waiting {
                        w.recv_resp_len = 0;
                        w.timeout_timestamp = now_ms.wrapping_add(w.timeout);
                        w.max_retry_times -= 1;
                    }
                    // C: nach einer Wiederholung liefert getWaitingResponse nichts,
                    // die erste Schleife endet; die zweite läuft im selben Aufruf weiter.
                    break;
                }
                Act::Expired => {
                    // C-FIX(F-088): die abgelaufene Anfrage wird vor der Auswertung
                    // entfernt, danach folgt gegebenenfalls die Suche nach der alten Kamera.
                    if let Some(finished) = self.waiting.take() {
                        self.eval_expired(finished, cfg, now_ms, port, on_answer);
                    }
                }
            }
        }
        // C: zweite Schleife — die Anfragen der Kamera
        self.receive_device_requests(now_ms, port);
    }

    /// Ein Byte der Antwort auf die offene Anfrage. C: Inneres der ersten Schleife
    /// in rcdeviceReceive (src/main/io/rcdevice.c:403-492)
    fn receive_response_byte(&mut self, c: u8, on_answer: &mut dyn FnMut(Answer)) {
        {
            let Some(w) = &mut self.waiting else {
                return;
            };
            if w.recv_resp_len == 0 {
                // Nur ein Kopfbyte beginnt ein Paket
                let header = match w.protocol_version {
                    RCDEVICE_PROTOCOL_VERSION_1_0 => c == RCDEVICE_PROTOCOL_HEADER,
                    RCDEVICE_PROTOCOL_RCSPLIT_VERSION => c == RCSPLIT_PACKET_HEADER,
                    _ => false,
                };
                if !header {
                    return;
                }
            }
            let idx = usize::from(w.recv_resp_len);
            match self.recv_buf.get_mut(idx) {
                Some(slot) => *slot = c,
                None => {
                    // C schriebe hinter recvBuf[64] hinaus (F-089); hier beginnt der
                    // Empfang neu. Bei den erreichbaren Anfragen ist expectedRespLen
                    // höchstens 5, der Zweig ist also unerreichbar.
                    w.recv_resp_len = 0;
                    return;
                }
            }
            w.recv_resp_len += 1;
            if w.recv_resp_len != w.expected_resp_len {
                return;
            }
        }
        // Paket vollständig: Prüfsumme prüfen. C: rcdeviceReceive (src/main/io/rcdevice.c:463)
        let (protocol_version, len) = {
            let Some(w) = &self.waiting else {
                return;
            };
            (w.protocol_version, usize::from(w.recv_resp_len))
        };
        let result = match protocol_version {
            RCDEVICE_PROTOCOL_VERSION_1_0 => {
                if crc8_dvb_s2_update(0, &self.recv_buf[..len]) == 0 {
                    Outcome::Success
                } else {
                    Outcome::WrongCrc
                }
            }
            RCDEVICE_PROTOCOL_RCSPLIT_VERSION => {
                let b = &self.recv_buf;
                if b[0] == RCSPLIT_PACKET_HEADER
                    && b[1] == RCSPLIT_PACKET_CMD_CTRL
                    && b[2] == 0xFF
                    && b[4] == RCSPLIT_PACKET_TAIL
                {
                    let crc_from_packet = b[3];
                    // C: recvBuf[3] = recvBuf[4], dann crc8HighFirst über die ersten vier Byte
                    self.recv_buf[3] = self.recv_buf[4];
                    if crc8_high_first(&self.recv_buf[..4]) == crc_from_packet {
                        Outcome::Success
                    } else {
                        Outcome::WrongCrc
                    }
                } else {
                    Outcome::WrongCrc
                }
            }
            // C lässt das Ergebnis bei einem anderen Protokollwert unverändert
            _ => {
                let Some(w) = &self.waiting else {
                    return;
                };
                w.result
            }
        };
        let (kind, command, parameter) = {
            let Some(w) = &mut self.waiting else {
                return;
            };
            w.result = result;
            (w.kind, w.command, w.param_data[0])
        };
        // C: parserFunc aufrufen
        match kind {
            Kind::DeviceInfo => self.parse_v2_device_info(result),
            Kind::OldCamera => self.parse_v1_device_info(result),
            Kind::Menu => on_answer(Answer {
                command,
                parameter,
                outcome: result,
                data: self.recv_buf[1],
            }),
        }
        // C: nur bei Erfolg aus der Warteschlange entfernen. C-FIX(F-089): nach einer
        // falschen Prüfsumme beginnt der Empfang derselben Anfrage neu (Zähler 0),
        // die Zeitgrenze bleibt.
        if result == Outcome::Success {
            self.waiting = None;
        } else if let Some(w) = &mut self.waiting {
            w.recv_resp_len = 0;
        }
    }

    /// Eine abgelaufene Anfrage auswerten. C: getWaitingResponse (src/main/io/rcdevice.c:352)
    /// mit parserFunc, danach rcdeviceRespCtxQueueShift. C-FIX(F-088): die Anfrage
    /// ist hier schon entfernt.
    fn eval_expired(
        &mut self,
        finished: Waiting,
        cfg: &RcdeviceConfig,
        now_ms: u32,
        port: &mut dyn Serial,
        on_answer: &mut dyn FnMut(Answer),
    ) {
        match finished.kind {
            Kind::DeviceInfo => {
                // C: runcamDeviceParseV2DeviceInfo (src/main/io/rcdevice.c:253) im
                // Fehlerfall: Eingang leeren, die Suche nach der alten Kamera
                // einreihen und die Frage senden.
                while port.available() > 0 {
                    port.read();
                }
                let waiting = Waiting {
                    command: 0xFF,
                    expected_resp_len: 5,
                    recv_resp_len: 0,
                    timeout: cfg.initDeviceAttemptInterval,
                    timeout_timestamp: now_ms.wrapping_add(cfg.initDeviceAttemptInterval),
                    param_data: [0; RCDEVICE_PROTOCOL_MAX_DATA_SIZE],
                    param_data_len: 0,
                    protocol_version: RCDEVICE_PROTOCOL_RCSPLIT_VERSION,
                    max_retry_times: i32::from(cfg.initDeviceAttempts),
                    kind: Kind::OldCamera,
                    result: Outcome::Success,
                };
                // C: rcdeviceRespCtxQueuePush; nach dem Entfernen ist Platz. C sends
                // die Frage auch dann, wenn das Einreihen misslingt.
                if self.waiting.is_none() {
                    self.waiting = Some(waiting);
                }
                rcsplit_send_command(self.open, port, 0xFF);
            }
            Kind::OldCamera => {
                // C: runcamDeviceParseV1DeviceInfo (src/main/io/rcdevice.c:202)
                // tut im Fehlerfall nichts.
            }
            Kind::Menu => {
                on_answer(Answer {
                    command: finished.command,
                    parameter: finished.param_data[0],
                    outcome: Outcome::Timeout,
                    data: self.recv_buf[1],
                });
            }
        }
    }

    /// C: runcamDeviceParseV2DeviceInfo (src/main/io/rcdevice.c:253) im Erfolgsfall.
    /// C-FIX(F-089): bei falscher Prüfsumme folgt hier nichts; C schickt dort
    /// zusätzlich einmal die Frage für alte Kameras. Der Timeout-Fall läuft über
    /// [`Camera::eval_expired`] (C-FIX(F-088)).
    fn parse_v2_device_info(&mut self, result: Outcome) {
        if result != Outcome::Success {
            return;
        }
        self.protocol_version = self.recv_buf[1];
        let low = u16::from(self.recv_buf[2]);
        let high = u16::from(self.recv_buf[3]);
        self.features = (high << 8) | low;
        self.ready = true;
    }

    /// C: runcamDeviceParseV1DeviceInfo (src/main/io/rcdevice.c:202)
    fn parse_v1_device_info(&mut self, result: Outcome) {
        if result != Outcome::Success {
            return;
        }
        self.protocol_version = RCDEVICE_PROTOCOL_RCSPLIT_VERSION;
        self.features = feature::POWER_BUTTON | feature::WIFI_BUTTON | feature::CHANGE_MODE;
        self.ready = true;
    }

    /// C: zweite Schleife in rcdeviceReceive (src/main/io/rcdevice.c:494) —
    /// die Anfragen der Kamera.
    fn receive_device_requests(&mut self, now_ms: u32, port: &mut dyn Serial) {
        // C: while (currentDevice != NULL); currentDevice steht seit dem Init
        while self.open {
            if port.available() == 0 {
                break;
            }
            if self.parser.parse_done {
                break;
            }
            // C: nach 200 ms Pause zurück auf den Anfang. C-FIX(F-090): auf das
            // Kopfbyte warten; C springt auf WAITING_COMMAND.
            if self.parser.state != ParseState::Header
                && now_ms.wrapping_sub(self.parser.last_recv_ms) > 200
            {
                self.parser.reset(ParseState::Header);
            }
            let Some(c) = port.read() else {
                break;
            };
            match self.parser.state {
                ParseState::Header => {
                    if c == RCDEVICE_PROTOCOL_HEADER {
                        // C: memset, dann WAITING_COMMAND
                        self.parser.reset(ParseState::Command);
                    }
                }
                ParseState::Command => {
                    self.parser.command = c;
                    if c == RCDEVICE_PROTOCOL_COMMAND_REQUEST_FC_ATTITUDE {
                        // Ohne Nutzdaten weiter zur Prüfsumme
                        self.parser.state = ParseState::Crc;
                    } else {
                        // C-FIX(F-090): C setzt den Bytewert 0xCC als Zustand,
                        // den niemand behandelt.
                        self.parser.state = ParseState::Header;
                    }
                }
                ParseState::Crc => {
                    // C: Prüfsumme über Kopfbyte, Befehl und Daten; die Datenlänge
                    // ist hier immer 0, weil nur 0x50 unterstützt wird.
                    let crc =
                        crc8_dvb_s2_update(0, &[RCDEVICE_PROTOCOL_HEADER, self.parser.command]);
                    if crc == c {
                        self.parser.parse_done = true;
                    }
                    self.parser.state = ParseState::Header;
                }
            }
            self.parser.last_recv_ms = now_ms;
        }
    }

    /// `true`: Die Kamera fragt nach der Lage; quittiert die Anfrage.
    /// C: rcdeviceGetRequest (src/main/io/rcdevice.c:383). Nur der Befehl 0x50
    /// kann `isParseDone` setzen, darum genügt ein bool.
    pub fn take_attitude_request(&mut self) -> bool {
        if self.parser.parse_done {
            self.parser.parse_done = false;
            true
        } else {
            false
        }
    }

    /// C: device->isReady
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// C: device->info.features
    pub fn features(&self) -> u16 {
        self.features
    }

    /// C: runcamDeviceSimulateCameraButton (src/main/io/rcdevice.c:307)
    pub fn button(&mut self, operation: u8, port: &mut dyn Serial) -> bool {
        match self.protocol_version {
            RCDEVICE_PROTOCOL_VERSION_1_0 => {
                self.send_packet(port, RCDEVICE_PROTOCOL_COMMAND_CAMERA_CONTROL, &[operation]);
                true
            }
            RCDEVICE_PROTOCOL_RCSPLIT_VERSION => {
                rcsplit_send_command(self.open, port, operation.wrapping_add(1));
                true
            }
            _ => false,
        }
    }

    /// C: runcamDeviceOpen5KeyOSDCableConnection und runcamDeviceClose5KeyOSDCableConnection
    /// (src/main/io/rcdevice.c:322, 330)
    pub fn connect_menu(&mut self, open: bool, now_ms: u32, port: &mut dyn Serial) {
        // C: RCDEVICE_PROTOCOL_5KEY_CONNECTION_OPEN 0x01, …_CLOSE 0x02
        let operation = if open { 0x01 } else { 0x02 };
        self.send_request_and_wait(
            now_ms,
            port,
            RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION,
            &[operation],
            400,
            2,
            Kind::Menu,
        );
    }

    /// C: runcamDeviceSimulate5KeyOSDCableButtonPress (src/main/io/rcdevice.c:337);
    /// 0 sendet nichts (C: RCDEVICE_PROTOCOL_5KEY_SIMULATION_NONE)
    pub fn press(&mut self, operation: u8, now_ms: u32, port: &mut dyn Serial) {
        if operation == 0 {
            return;
        }
        self.send_request_and_wait(
            now_ms,
            port,
            RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS,
            &[operation],
            400,
            2,
            Kind::Menu,
        );
    }

    /// C: runcamDeviceSimulate5KeyOSDCableButtonRelease (src/main/io/rcdevice.c:347)
    pub fn release(&mut self, now_ms: u32, port: &mut dyn Serial) {
        self.send_request_and_wait(
            now_ms,
            port,
            RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE,
            &[],
            400,
            2,
            Kind::Menu,
        );
    }

    /// Lage in Zehntelgrad. C: runcamDeviceSendAttitude (src/main/io/rcdevice.c:519)
    pub fn send_attitude(&self, roll: i16, pitch: i16, yaw: i16, port: &mut dyn Serial) {
        // C: uint16_t buf[3] little-endian; roll und pitch roh, yaw in Grad
        // (DECIDEGREES_TO_DEGREES, src/main/common/maths.h:42)
        let mut param = [0u8; 6];
        param[0..2].copy_from_slice(&(roll as u16).to_le_bytes());
        param[2..4].copy_from_slice(&(pitch as u16).to_le_bytes());
        param[4..6].copy_from_slice(&((yaw / 10) as u16).to_le_bytes());
        self.send_packet(port, RCDEVICE_PROTOCOL_COMMAND_REQUEST_FC_ATTITUDE, &param);
    }

    /// C: runcamDeviceSendRequestAndWaitingResp (src/main/io/rcdevice.c:175).
    /// Ist schon eine Anfrage offen, wird die neue verworfen und nicht gesendet;
    /// der Eingang wird trotzdem vorher geleert, wie in C.
    #[allow(clippy::too_many_arguments)] // wie die C-Funktion, siehe oben
    fn send_request_and_wait(
        &mut self,
        now_ms: u32,
        port: &mut dyn Serial,
        command: u8,
        param: &[u8],
        timeout: u32,
        max_retry_times: i32,
        kind: Kind,
    ) {
        // C: runcamDeviceFlushRxBuffer (src/main/io/rcdevice.c:137)
        while port.available() > 0 {
            port.read();
        }
        if self.waiting.is_some() {
            // C: rcdeviceRespCtxQueuePush misslingt bei voller Warteschlange
            return;
        }
        let mut param_data = [0u8; RCDEVICE_PROTOCOL_MAX_DATA_SIZE];
        // C: memcpy ohne Grenze in paramData[62]; alle Aufrufer senden höchstens
        // 6 Byte, der Fall über 62 ist unerreichbar.
        let param_data_len = param.len().min(RCDEVICE_PROTOCOL_MAX_DATA_SIZE);
        param_data[..param_data_len].copy_from_slice(&param[..param_data_len]);
        self.waiting = Some(Waiting {
            command,
            expected_resp_len: expected_resp_len(command),
            recv_resp_len: 0,
            timeout,
            timeout_timestamp: now_ms.wrapping_add(timeout),
            param_data,
            param_data_len: param_data_len as u8,
            protocol_version: RCDEVICE_PROTOCOL_VERSION_1_0,
            max_retry_times,
            kind,
            result: Outcome::Success,
        });
        self.send_packet(port, command, param);
    }

    /// C: runcamDeviceSendPacket (src/main/io/rcdevice.c:145)
    fn send_packet(&self, port: &mut dyn Serial, command: u8, param: &[u8]) {
        if !self.open {
            return;
        }
        // C: device->buffer[64] über sbuf ohne Grenzprüfung; hier ein Byte mehr,
        // damit auch der unerreichbare Fall mit 62 Parameter-Byte nicht überläuft.
        let mut buf = [0u8; RCDEVICE_PROTOCOL_MAX_PACKET_SIZE + 1];
        buf[0] = RCDEVICE_PROTOCOL_HEADER;
        buf[1] = command;
        let param_len = param.len().min(RCDEVICE_PROTOCOL_MAX_DATA_SIZE);
        let n = 2 + param_len;
        buf[2..n].copy_from_slice(&param[..param_len]);
        // C: crc8_dvb_s2_sbuf_append über alles bisher Geschriebene
        buf[n] = crc8_dvb_s2_update(0, &buf[..n]);
        port.write_all(&buf[..=n]);
    }
}

/// C: runcamDeviceGetRespLen (src/main/io/rcdevice.c:77) mit der Tabelle
/// expectedResponsesLength (src/main/io/rcdevice.c:60)
fn expected_resp_len(command: u8) -> u8 {
    match command {
        RCDEVICE_PROTOCOL_COMMAND_GET_DEVICE_INFO => 5,
        RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS => 2,
        RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE => 2,
        RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION => 3,
        _ => 0,
    }
}

/// C: crc8HighFirst (src/main/io/rcdevice.c:214)
fn crc8_high_first(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x31
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// C: runcamSplitSendCommand (src/main/io/rcdevice.c:230)
fn rcsplit_send_command(open: bool, port: &mut dyn Serial, argument: u8) {
    if !open {
        return;
    }
    let mut buf = [0u8; 5];
    buf[0] = RCSPLIT_PACKET_HEADER;
    buf[1] = RCSPLIT_PACKET_CMD_CTRL;
    buf[2] = argument;
    buf[3] = RCSPLIT_PACKET_TAIL;
    // C rechnet die Prüfsumme über die ersten vier Byte, also mit dem Tail an Stelle 3
    let crc = crc8_high_first(&buf[..4]);
    buf[3] = crc;
    buf[4] = RCSPLIT_PACKET_TAIL;
    port.write_all(&buf);
}
