// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c, src/main/io/gps.h
//! Verbindung zum GPS-Empfänger: findet die Baudrate, stellt den Empfänger ein
//! und überwacht die Verbindung. C: `gpsInit`, `gpsUpdate`, `gpsConfigureNmea`,
//! `gpsConfigureUblox`, `gpsSetState`, `gpsSetBaudRate`, `ubloxSendMessage`,
//! `gpsHandleFrameComplete` mit `onGpsNewData`, `updateGpsIndicator` und
//! `GPS_reset_home_position` (src/main/io/gps.c).

use bf_config::gen_pg::GpsConfig;

use super::home::Home;
use super::nmea::Nmea;
use super::ubx::{Ubx, UbxEvent};
use super::ubx_config::{
    assist_now, disable_nmea, flight_model, gnss, message_rate, message_rate_valset, nav_rate,
    poll_gnss, poll_version, power_mode, sat_info_rate, sbas, Message, Module,
    CFG_MSGOUT_UBX_NAV_DOP_UART1, CFG_MSGOUT_UBX_NAV_PVT_UART1, CLASS_NAV, CLASS_NMEA_STD,
    MSG_NAV_DOP, MSG_NAV_POSLLH, MSG_NAV_PVT, MSG_NAV_SOL, MSG_NAV_STATUS, MSG_NAV_VELNED,
    MSG_NMEA_GGA, MSG_NMEA_GLL, MSG_NMEA_GSA, MSG_NMEA_GSV, MSG_NMEA_RMC, MSG_NMEA_VTG, SBAS_NONE,
};
use super::{DateTime, GpsPort, GpsState};

/// C: `GPS_TIMEOUT_MS` (src/main/io/gps.c:90), längste Zeit zwischen zwei Lösungen
const GPS_TIMEOUT_MS: u32 = 2500;
/// C: `UBLOX_ACK_TIMEOUT_MS` (src/main/io/gps.c:92), Wartezeit auf ACK oder NACK
const UBLOX_ACK_TIMEOUT_MS: u32 = 150;
/// C: `GPS_CONFIG_BAUD_CHANGE_INTERVAL` (src/main/io/gps.c:93)
const GPS_CONFIG_BAUD_CHANGE_INTERVAL: u32 = 330;
/// C: `GPS_CONFIG_CHANGE_INTERVAL` (src/main/io/gps.c:94)
const GPS_CONFIG_CHANGE_INTERVAL: u32 = 110;
/// C: `GPS_BAUDRATE_TEST_COUNT` (src/main/io/gps.c:95)
const GPS_BAUDRATE_TEST_COUNT: u8 = 3;
/// C: `GPS_BAUD_SWEEP_CYCLE_LIMIT` (src/main/io/gps.c:97), ganze Suchdurchläufe
const GPS_BAUD_SWEEP_CYCLE_LIMIT: usize = 2;
/// C: `GPS_BAUD_SWEEP_BACKOFF_MS` (src/main/io/gps.c:98)
const GPS_BAUD_SWEEP_BACKOFF_MS: u32 = 30_000;
/// C: `GPS_BAUD_SWEEP_STEP_LIMIT` (src/main/io/gps.c:127)
const GPS_BAUD_SWEEP_STEP_LIMIT: usize = GPS_BAUD_SWEEP_CYCLE_LIMIT * GPS_INIT_DATA.len();

/// C: `gpsState_e` (src/main/io/gps.h:161)
pub const GPS_STATE_UNKNOWN: u8 = 0;
pub const GPS_STATE_DETECT_BAUD: u8 = 1;
pub const GPS_STATE_INITIALIZED: u8 = 2;
pub const GPS_STATE_CHANGE_BAUD: u8 = 3;
pub const GPS_STATE_CONFIGURE: u8 = 4;
pub const GPS_STATE_RECEIVING_DATA: u8 = 5;
pub const GPS_STATE_PROCESS_DATA: u8 = 6;
pub const GPS_STATE_LOST_COMMUNICATION: u8 = 7;

/// C: `ubloxAckState_e` (src/main/io/gps.h:214)
pub const UBLOX_ACK_IDLE: u8 = 0;
pub const UBLOX_ACK_WAITING: u8 = 1;
pub const UBLOX_ACK_GOT_ACK: u8 = 2;
pub const UBLOX_ACK_GOT_NACK: u8 = 3;

/// C: `ubloxVersion_e` (src/main/io/gps.h:43)
pub const UBX_VERSION_UNDEF: u8 = 0;
pub const UBX_VERSION_M5: u8 = 1;
pub const UBX_VERSION_M6: u8 = 2;
pub const UBX_VERSION_M7: u8 = 3;
pub const UBX_VERSION_M8: u8 = 4;
pub const UBX_VERSION_M9: u8 = 5;
pub const UBX_VERSION_M10: u8 = 6;

/// C: `ubloxStatePosition_e` (src/main/io/gps.c:324)
pub const UBLOX_DETECT_UNIT: u32 = 0;
pub const UBLOX_SLOW_NAV_RATE: u32 = 1;
pub const UBLOX_MSG_DISABLE_NMEA: u32 = 2;
pub const UBLOX_MSG_VGS: u32 = 3;
pub const UBLOX_MSG_GSV: u32 = 4;
pub const UBLOX_MSG_GLL: u32 = 5;
pub const UBLOX_MSG_GGA: u32 = 6;
pub const UBLOX_MSG_GSA: u32 = 7;
pub const UBLOX_MSG_RMC: u32 = 8;
pub const UBLOX_ACQUIRE_MODEL: u32 = 9;
pub const UBLOX_CFG_ANA: u32 = 10;
pub const UBLOX_SET_SBAS: u32 = 11;
pub const UBLOX_SET_PMS: u32 = 12;
pub const UBLOX_MSG_NAV_PVT: u32 = 13;
pub const UBLOX_MSG_SOL: u32 = 14;
pub const UBLOX_MSG_POSLLH: u32 = 15;
pub const UBLOX_MSG_STATUS: u32 = 16;
pub const UBLOX_MSG_VELNED: u32 = 17;
pub const UBLOX_MSG_DOP: u32 = 18;
pub const UBLOX_SAT_INFO: u32 = 19;
pub const UBLOX_SET_NAV_RATE: u32 = 20;
pub const UBLOX_MSG_CFG_GNSS: u32 = 21;
pub const UBLOX_CONFIG_COMPLETE: u32 = 22;

/// C: `gpsProvider_e` (src/main/io/gps.h:179)
pub const GPS_NMEA: u8 = 0;
pub const GPS_UBLOX: u8 = 1;
/// C: `gpsAutoConfig_e` (src/main/io/gps.h:204)
pub const GPS_AUTOCONFIG_OFF: u8 = 0;
pub const GPS_AUTOCONFIG_ON: u8 = 1;

/// Ein Eintrag der Baudratentabelle. C: `gpsInitData_t` (src/main/io/gps.c:111)
struct InitData {
    /// C: `baudrateIndex`, ein `baudRate_e` (src/main/io/serial.h:62)
    baud_rate: u8,
    /// C: `baudRates[baudrateIndex]` (src/main/io/serial.c:258)
    baud: u32,
    /// C: `ubx`, meldet dem Empfänger die Baudrate des Flugcontrollers
    ubx: &'static [u8],
}

/// C: `gpsInitData[]` (src/main/io/gps.c:115); UBX probiert diese der Reihe nach durch.
/// In `gps_baud` stehen die `baudRate_e`-Werte 6 bis 1 dafür, jeder andere Wert
/// bedeutet 230400 (src/main/io/gps.c:457).
const GPS_INIT_DATA: [InitData; 6] = [
    InitData {
        baud_rate: 6, // BAUD_230400
        baud: 230_400,
        ubx: b"$PUBX,41,1,0003,0001,230400,0*1C\r\n",
    },
    InitData {
        baud_rate: 5, // BAUD_115200
        baud: 115_200,
        ubx: b"$PUBX,41,1,0003,0001,115200,0*1E\r\n",
    },
    InitData {
        baud_rate: 4, // BAUD_57600
        baud: 57_600,
        ubx: b"$PUBX,41,1,0003,0001,57600,0*2D\r\n",
    },
    InitData {
        baud_rate: 3, // BAUD_38400
        baud: 38_400,
        ubx: b"$PUBX,41,1,0003,0001,38400,0*26\r\n",
    },
    InitData {
        baud_rate: 2, // BAUD_19200
        baud: 19_200,
        ubx: b"$PUBX,41,1,0003,0001,19200,0*23\r\n",
    },
    InitData {
        baud_rate: 1, // BAUD_9600
        baud: 9_600,
        ubx: b"$PUBX,41,1,0003,0001,9600,0*16\r\n",
    },
];

/// C: `cmp32(a, b)` (src/main/common/time.h): Differenz mit Vorzeichen, überlaufest
fn cmp32(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `ubloxParseVersion` (src/main/io/gps.c:1712): Hardware-Kennung auf den Index in
/// `ubloxVersionMap` (src/main/io/gps.c:501) abbilden. Unbekannte Kennungen und `~0`
/// (der Eintrag für UNDEF) gelten als undefiniert.
fn platform_version(hw: u32) -> u8 {
    match hw {
        0x0004_0005 => UBX_VERSION_M5,
        0x0004_0007 => UBX_VERSION_M6,
        0x0007_0000 => UBX_VERSION_M7,
        0x0008_0000 => UBX_VERSION_M8,
        0x0019_0000 => UBX_VERSION_M9,
        0x000A_0000 => UBX_VERSION_M10,
        _ => UBX_VERSION_UNDEF,
    }
}

/// C: `gpsSetBaudRate` (src/main/io/gps.c:404): nur wechseln, wenn die Rate eine andere ist
fn gps_set_baud(port: &mut dyn GpsPort, baud: u32) {
    if port.baud() != baud {
        port.set_baud(baud);
    }
}

/// Was der Aufrufer nach [`Link::update`] tut.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Events {
    /// Eine Meldung ist vollendet; C toggelt `GPS_update` (src/main/io/gps.c:1696)
    pub solution: bool,
    /// Bereit-Ton, genau einmal je Start; C: `beeper(BEEPER_READY_BEEP)` (src/main/io/gps.c:1666)
    pub beep: bool,
    /// LED umschalten, höchstens alle 150 ms; C: `LED1_TOGGLE` (src/main/io/gps.c:1333)
    pub led_toggle: bool,
    /// Uhrzeit aus der letzten Meldung mit gültigem Datum; ob die Uhr schon steht,
    /// weiss der Aufrufer. C: `rtcSetDateTime` (src/main/io/gps.c:2035, 2567)
    pub time: Option<DateTime>,
}

/// Eingaben eines Aufrufs. C: die globals, die `gpsUpdate` liest.
pub struct Input<'a> {
    /// C: `millis()` zu Beginn von `gpsUpdate` (`gpsData.now`)
    pub now_ms: u32,
    /// C: `currentTimeUs`, das Argument von `gpsUpdate`
    pub now_us: u32,
    /// C: `ARMING_FLAG(ARMED)`
    pub armed: bool,
    /// C: `gnssGetMinSats()`
    pub min_sats: u8,
    /// Alle seit dem letzten Aufruf empfangenen Bytes
    pub rx: &'a [u8],
}

/// Verbindungszustand: `gpsData`, die Protokollleser `Nmea` und `Ubx`, der
/// Startpunkt `Home` und alle `static`-Variablen aus den C-Funktionen.
pub struct Link {
    /// C: `gpsData.state`
    state: u8,
    /// C: `gpsData.state_position`
    state_position: u32,
    /// C: `gpsData.state_ts`
    state_ts: u32,
    /// C: `gpsData.lastNavMessage`
    last_nav_message: u32,
    /// C: `gpsData.lastMessageSent`
    last_message_sent: u32,
    /// C: `gpsData.ackWaitingMsgId`
    ack_waiting_msg_id: u8,
    /// C: `gpsData.ackState`
    ack_state: u8,
    /// C: `gpsData.updateRateHz`, Anfang 10
    update_rate_hz: u8,
    /// C: `gpsData.timeouts`
    timeouts: u32,
    /// C: `gpsData.userBaudRateIndex`
    user_baud_rate_index: usize,
    /// C: `gpsData.tempBaudRateIndex`
    temp_baud_rate_index: usize,
    /// C: `gpsData.platformVersion`
    version: u8,
    /// C: `gpsData.ubloxM7orAbove`, `ubloxM8orAbove`, `ubloxM9orAbove`
    module: Module,
    /// C: `gpsData.ubloxUsingFlightModel`
    ublox_using_flight_model: bool,
    /// C: `initBaudRateCycleCount` (src/main/io/gps.c:356)
    init_baud_rate_cycle_count: usize,
    /// C: `lastBaudStepMs` (src/main/io/gps.c:357)
    last_baud_step_ms: u32,
    /// C: `messageSent` in `gpsConfigureUblox` (src/main/io/gps.c:1052)
    message_sent: bool,
    /// C: `messageCounter` in `gpsConfigureUblox` (src/main/io/gps.c:1053)
    message_counter: u8,
    /// C: `last_state_position_time` in `gpsConfigureUblox` (src/main/io/gps.c:1123)
    last_state_position_time: u32,
    /// C: `commandOffset` in `gpsConfigureNmea` (src/main/io/gps.c:987)
    command_offset: usize,
    /// C: `hasBeeped` in `gpsUpdate` (src/main/io/gps.c:1657)
    has_beeped: bool,
    /// C: `GPSLEDTime` in `updateGpsIndicator` (src/main/io/gps.c:1331)
    led_time: u32,
    /// C: `sensors(SENSOR_GPS)`
    sensor_present: bool,
    /// C: `gpsData.now`, Stand des letzten Aufrufs; `gpsInit` lässt es auf 0
    now: u32,
    /// Startpunkt, Entfernung und Richtung
    home: Home,
    /// C: die `static`-Variablen von `gpsNewFrameNMEA`
    nmea: Nmea,
    /// C: die `static`-Variablen von `gpsNewFrameUBLOX`
    ubx: Ubx,
}

impl Link {
    /// Baudrate aus `cfg.gps_baud`; stellt sie am Port ein.
    /// C: `gpsInit` (src/main/io/gps.c:420) für die seriellen Provider NMEA und UBLOX.
    /// `now_ms` ist `millis()` zum Zeitpunkt des Starts; `gpsData.now` selbst bleibt
    /// wie in C auf 0, bis der erste Aufruf kommt.
    pub fn new(cfg: &GpsConfig, now_ms: u32, port: &mut dyn GpsPort) -> Self {
        // Die Baudrate des Piloten; `DEFAULT_BAUD_RATE_INDEX` ist 0 (src/main/io/gps.c:126)
        let mut user_baud_rate_index = 0;
        for (i, data) in GPS_INIT_DATA.iter().enumerate() {
            if data.baud_rate == cfg.gps_baud {
                user_baud_rate_index = i;
                break;
            }
        }
        // C eröffnet den Port mit dieser Rate (src/main/io/gps.c:482)
        port.set_baud(GPS_INIT_DATA[user_baud_rate_index].baud);
        Self {
            state: GPS_STATE_DETECT_BAUD,
            state_position: 0,
            state_ts: 0,
            last_nav_message: 0,
            last_message_sent: 0,
            ack_waiting_msg_id: 0,
            ack_state: UBLOX_ACK_IDLE,
            update_rate_hz: 10,
            timeouts: 0,
            user_baud_rate_index,
            temp_baud_rate_index: user_baud_rate_index,
            version: UBX_VERSION_UNDEF,
            module: Module::default(),
            ublox_using_flight_model: false,
            init_baud_rate_cycle_count: 0,
            last_baud_step_ms: now_ms,
            message_sent: false,
            message_counter: 0,
            last_state_position_time: 0,
            command_offset: 0,
            has_beeped: false,
            led_time: 0,
            sensor_present: false,
            now: 0,
            home: Home::new(),
            nmea: Nmea::new(),
            ubx: Ubx::new(),
        }
    }

    /// C: `gpsUpdate` (src/main/io/gps.c:1510) für GPS_NMEA und GPS_UBLOX.
    /// Reihenfolge je Aufruf: Bytes lesen, Zustand bearbeiten, LED, Startpunkt und Ton.
    /// Alle Bytes aus `input.rx` werden gelesen; das Zeitlimit und der Wechsel der
    /// Taskrate sind Sache der Firmware. Provider ohne serielle Schnittstelle
    /// (MSP, virtuell, DroneCAN) sind nicht Teil dieser Aufgabe.
    pub fn update(
        &mut self,
        input: &Input,
        cfg: &GpsConfig,
        gps: &mut GpsState,
        port: &mut dyn GpsPort,
    ) -> Events {
        let now = input.now_ms;
        self.now = now;
        let mut events = Events::default();

        // Bytes lesen; C: der Provider-Zweig in `gpsUpdate` (src/main/io/gps.c:1516)
        match cfg.provider {
            GPS_UBLOX => {
                for &byte in input.rx {
                    if let Some(event) = self.ubx.push(byte, gps) {
                        match event {
                            UbxEvent::Solution => {
                                self.frame_complete(input, cfg, gps, &mut events);
                            }
                            UbxEvent::Version(hw) => {
                                // C: Fall CLSMSG(CLASS_MON, MSG_MON_VER) (src/main/io/gps.c:2662)
                                self.version = platform_version(hw);
                                self.module.m7 = self.version >= UBX_VERSION_M7;
                                self.module.m8 = self.version >= UBX_VERSION_M8;
                                self.module.m9 = self.version >= UBX_VERSION_M9;
                            }
                            UbxEvent::Gnss => {
                                // Antwort sofort senden; C: src/main/io/gps.c:2761
                                let mut reply = [0u8; 132];
                                let len = self.ubx.gnss_reply(cfg, &mut reply);
                                let msg = gnss(&reply[..len]);
                                self.send(&msg, now, port);
                            }
                            UbxEvent::Ack { msg_id, accepted } => {
                                // Zählt nur, wenn gewartet wird und die Kennung passt;
                                // C: src/main/io/gps.c:2787
                                if self.ack_state == UBLOX_ACK_WAITING
                                    && msg_id == self.ack_waiting_msg_id
                                {
                                    self.ack_state = if accepted {
                                        UBLOX_ACK_GOT_ACK
                                    } else {
                                        UBLOX_ACK_GOT_NACK
                                    };
                                }
                            }
                        }
                    }
                }
                events.time = self.ubx.take_time();
            }
            GPS_NMEA => {
                for &byte in input.rx {
                    if self.nmea.push(byte, now, gps) {
                        self.frame_complete(input, cfg, gps, &mut events);
                    }
                }
                events.time = self.nmea.take_time();
            }
            _ => {}
        }

        // Zustand bearbeiten; C: der Zustandswechsel in `gpsUpdate` (src/main/io/gps.c:1609)
        match self.state {
            GPS_STATE_DETECT_BAUD | GPS_STATE_CHANGE_BAUD | GPS_STATE_CONFIGURE => {
                self.configure_hardware(cfg, now, port);
            }
            GPS_STATE_LOST_COMMUNICATION => {
                self.timeouts = self.timeouts.wrapping_add(1);
                gps.data.num_sat = 0;
                gps.set_fix(false);
                // C-FIX(F-070): Version und Flugmodell zurücksetzen, damit nach einem
                // Neustart des Moduls die Baudrate wieder gesucht wird. C stellt beides
                // nicht zurück und sucht die Baudrate nie wieder (src/main/io/gps.c:1623).
                self.version = UBX_VERSION_UNDEF;
                self.ublox_using_flight_model = false;
                self.set_state(GPS_STATE_DETECT_BAUD, now);
            }
            GPS_STATE_RECEIVING_DATA => {
                // C-COMPAT: die Meldung geht bei autoConfig und Fix einmal auch an einen
                // NMEA-Empfänger (src/main/io/gps.c:1629, dort "TODO")
                if (cfg.provider == GPS_UBLOX || cfg.provider == GPS_NMEA)
                    && cfg.autoConfig == GPS_AUTOCONFIG_ON
                    && !self.ublox_using_flight_model
                    && gps.fix
                {
                    self.ublox_using_flight_model = true;
                    let msg = flight_model(self.module, cfg.gps_ublox_flight_model, cfg);
                    self.send(&msg, now, port);
                }
                // Verbindung verloren? C: src/main/io/gps.c:1645
                if cmp32(now, self.last_nav_message) > GPS_TIMEOUT_MS as i32 {
                    self.set_state(GPS_STATE_LOST_COMMUNICATION, now);
                }
            }
            _ => {}
        }

        // LED; C: `updateGpsIndicator` (src/main/io/gps.c:1329)
        if self.sensor_present
            && cmp32(input.now_us, self.led_time) >= 0
            && gps.fix
            && gps.data.num_sat >= input.min_sats
        {
            self.led_time = input.now_us.wrapping_add(150_000);
            events.led_toggle = true;
        }

        // Startpunkt und Ton; C: der unscharfe Zweig in `gpsUpdate` (src/main/io/gps.c:1655)
        if !input.armed && cfg.gps_set_home_point_once == 0 {
            self.home.clear();
        }
        if !input.armed && !self.has_beeped && gps.fix && gps.data.num_sat >= input.min_sats {
            events.beep = true;
            self.has_beeped = true;
        }

        events
    }

    /// Beim Scharfschalten und Abgleich des Kreisels: Startpunkt neu setzen, bei
    /// UBLOX danach die Satelliteninformation abschalten.
    /// C: `GPS_reset_home_position` (src/main/io/gps.c:3018)
    pub fn reset_home(
        &mut self,
        cfg: &GpsConfig,
        min_sats: u8,
        gps: &mut GpsState,
        port: &mut dyn GpsPort,
    ) {
        self.home.reset(gps, cfg, min_sats);
        if cfg.provider == GPS_UBLOX {
            let msg = sat_info_rate(self.module, 0);
            self.send(&msg, self.now, port);
        }
    }

    /// C: `gpsData.state` (`gpsState_e`)
    pub fn state(&self) -> u8 {
        self.state
    }

    /// C: `gpsData.state_position`
    pub fn position(&self) -> u32 {
        self.state_position
    }

    /// C: `sensors(SENSOR_GPS)`
    pub fn sensor_present(&self) -> bool {
        self.sensor_present
    }

    /// C: `gpsData.platformVersion` (`ubloxVersion_e`)
    pub fn version(&self) -> u8 {
        self.version
    }

    /// C: `gpsData.ackState` (`ubloxAckState_e`)
    pub fn ack_state(&self) -> u8 {
        self.ack_state
    }

    /// C: `gpsData.timeouts`
    pub fn timeouts(&self) -> u32 {
        self.timeouts
    }

    /// Startpunkt mit Entfernung, Richtung und geflogener Strecke
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// C: `gpsSetState` (src/main/io/gps.c:393)
    fn set_state(&mut self, state: u8, now: u32) {
        self.last_nav_message = now;
        self.sensor_present = false;
        self.state = state;
        self.state_position = 0;
        self.state_ts = now;
        self.ack_state = UBLOX_ACK_IDLE;
    }

    /// C: `ubloxSendMessage` (src/main/io/gps.c:580): Bytes schreiben und den
    /// ACK-Zustand für die Antwort vormerken.
    fn send(&mut self, msg: &Message, now: u32, port: &mut dyn GpsPort) {
        port.write(msg.bytes());
        self.ack_waiting_msg_id = msg.id();
        self.ack_state = if msg.skip_ack() {
            UBLOX_ACK_GOT_ACK
        } else {
            UBLOX_ACK_WAITING
        };
        self.last_message_sent = now;
    }

    /// C: `gpsHandleFrameComplete` mit `onGpsNewData` (src/main/io/gps.c:1690, 3100):
    /// eine vollendete Meldung; eine Lösung verrechnet der Startpunkt sofort.
    fn frame_complete(
        &mut self,
        input: &Input,
        cfg: &GpsConfig,
        gps: &mut GpsState,
        events: &mut Events,
    ) {
        if self.state == GPS_STATE_RECEIVING_DATA {
            self.last_nav_message = input.now_ms;
            self.sensor_present = true;
        }
        events.solution = true;
        self.home.update(gps, cfg, input.armed);
    }

    /// C: `gpsConfigureHardware` (src/main/io/gps.c:1304)
    fn configure_hardware(&mut self, cfg: &GpsConfig, now: u32, port: &mut dyn GpsPort) {
        match cfg.provider {
            GPS_NMEA => self.configure_nmea(cfg, now, port),
            GPS_UBLOX => self.configure_ublox(cfg, now, port),
            _ => {}
        }
    }

    /// C: `gpsConfigureNmea` (src/main/io/gps.c:951): Baudrate des Piloten einstellen
    /// und die eigenen Befehle an den Empfänger schicken.
    fn configure_nmea(&mut self, cfg: &GpsConfig, now: u32, port: &mut dyn GpsPort) {
        // 500 ms zwischen den Änderungen warten
        if cmp32(now, self.state_ts) < 500 {
            return;
        }
        self.state_ts = now;

        // Prüfen, ob der Sendepuffer leer ist
        if !port.tx_empty() {
            return;
        }

        match self.state {
            GPS_STATE_DETECT_BAUD => {
                // Die Baudrate des Empfängers wird nicht gesucht oder gewechselt
                self.set_state(GPS_STATE_CHANGE_BAUD, now);
            }
            GPS_STATE_CHANGE_BAUD => {
                if self.state_position < 1 {
                    // Baudrate des Flugcontrollers auf die eingestellte Rate setzen
                    gps_set_baud(port, GPS_INIT_DATA[self.user_baud_rate_index].baud);
                    self.state_position = self.state_position.wrapping_add(1);
                } else if self.state_position < 2 {
                    self.nmea_command(cfg, now, port);
                }
            }
            _ => {}
        }
    }

    /// Einen NMEA-Befehl senden. C: Fall `GPS_STATE_CHANGE_BAUD` in `gpsConfigureNmea`
    /// (src/main/io/gps.c:1004). Die Befehle stehen durch Leerzeichen getrennt in
    /// `nmeaCustomCommands`.
    ///
    /// C-FIX(F-069): C sendet nur den ersten Befehl und wechselt sofort nach
    /// `RECEIVING_DATA` (src/main/io/gps.c:1030); hier gehen alle Befehle heraus,
    /// einer je 500 ms (der Takt oben), erst danach folgt `RECEIVING_DATA`.
    fn nmea_command(&mut self, cfg: &GpsConfig, now: u32, port: &mut dyn GpsPort) {
        // C-String: Ende am ersten Nullbyte
        let commands = &cfg.nmeaCustomCommands;
        let end = commands
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(commands.len());
        let commands = &commands[..end];
        let mut at = self.command_offset.min(commands.len());
        // Führende Trennzeichen überspringen und Länge des ersten Befehls bestimmen
        while at < commands.len() && commands[at] == b' ' {
            at += 1;
        }
        let len = commands[at..]
            .iter()
            .position(|&b| b == b' ')
            .unwrap_or(commands.len() - at);
        if at < commands.len() {
            port.write(&commands[at..at + len]);
            port.write(b"\r\n");
            at += len;
        }
        // Nachfolgende Trennzeichen überspringen
        while at < commands.len() && commands[at] == b' ' {
            at += 1;
        }
        if at < commands.len() {
            // weitere Befehle, beim nächsten Mal
            self.command_offset = at;
        } else {
            self.command_offset = 0;
            self.set_state(GPS_STATE_RECEIVING_DATA, now);
        }
    }

    /// C: `gpsConfigureUblox` (src/main/io/gps.c:1024): Baudrate finden, wechseln und
    /// den Empfänger einstellen.
    fn configure_ublox(&mut self, cfg: &GpsConfig, now: u32, port: &mut dyn GpsPort) {
        // Warten, bis der Sendepuffer leer ist
        if !port.tx_empty() {
            return;
        }

        match self.state {
            GPS_STATE_DETECT_BAUD => {
                // Auf die Antwort der Versionsabfrage warten; zunächst steht der
                // Flugcontroller auf der eingestellten Baudrate
                if self.version > UBX_VERSION_UNDEF {
                    // Baudrate des Empfängers auf die des Piloten stellen
                    port.write(GPS_INIT_DATA[self.user_baud_rate_index].ubx);
                    // Diese Baudrate für Wiederverbindungen merken
                    self.temp_baud_rate_index = self.user_baud_rate_index;
                    // Die Verbindung steht, ein späterer Abbruch beginnt wieder vorn
                    self.init_baud_rate_cycle_count = 0;
                    self.set_state(GPS_STATE_CHANGE_BAUD, now);
                    return;
                }

                // MON-VER je GPS_CONFIG_BAUD_CHANGE_INTERVAL GPS_BAUDRATE_TEST_COUNT mal senden
                if self.message_counter < GPS_BAUDRATE_TEST_COUNT {
                    if !self.message_sent {
                        self.version = UBX_VERSION_UNDEF;
                        self.send(&poll_version(), now, port);
                        self.ack_state = UBLOX_ACK_IDLE; // ACK dieser Meldung ignorieren
                        self.message_sent = true;
                    }
                    if cmp32(now, self.state_ts) > GPS_CONFIG_BAUD_CHANGE_INTERVAL as i32 {
                        self.state_ts = now;
                        self.message_sent = false;
                        self.message_counter = self.message_counter.wrapping_add(1);
                    }
                    return;
                }
                self.message_counter = 0;
                self.state_ts = now;

                // Die ersten Durchläufe ungebremst, dann das UART nicht bei jedem
                // Schritt neu initialisieren (src/main/io/gps.c:1074)
                if self.init_baud_rate_cycle_count >= GPS_BAUD_SWEEP_STEP_LIMIT
                    && cmp32(now, self.last_baud_step_ms) < GPS_BAUD_SWEEP_BACKOFF_MS as i32
                {
                    return;
                }
                self.last_baud_step_ms = now;

                // Bei dieser Rate nach drei Versuchen nicht connected: andere
                // Baudraten versuchen, bei 9600 beginnend und aufsteigend
                if self.temp_baud_rate_index == 0 {
                    self.temp_baud_rate_index = GPS_INIT_DATA.len() - 1; // 9600
                } else {
                    self.temp_baud_rate_index -= 1;
                }
                gps_set_baud(port, GPS_INIT_DATA[self.temp_baud_rate_index].baud);
                // Einmal gebremst zählen aufhören, damit der Zähler nicht überläuft
                self.init_baud_rate_cycle_count =
                    (self.init_baud_rate_cycle_count + 1).min(GPS_BAUD_SWEEP_STEP_LIMIT);
            }

            GPS_STATE_CHANGE_BAUD => {
                // Dem Empfänger Zeit lassen, sehr wichtig für M8 (src/main/io/gps.c:1097)
                if cmp32(now, self.state_ts) < 3 * GPS_CONFIG_BAUD_CHANGE_INTERVAL as i32 {
                    return;
                }
                // Baudrate des Flugcontrollers auf die eingestellte Rate setzen
                gps_set_baud(port, GPS_INIT_DATA[self.user_baud_rate_index].baud);
                // Dann mit den Einstellungen beginnen
                self.set_state(GPS_STATE_CONFIGURE, now);
            }

            GPS_STATE_CONFIGURE => {
                // Entweder feste Konfiguration oder dynamisch hochladen
                if cfg.autoConfig == GPS_AUTOCONFIG_OFF {
                    self.set_state(GPS_STATE_RECEIVING_DATA, now);
                    return;
                }

                // Verzögerung, damit sich die Verbindung stabilisiert
                if cmp32(now, self.state_ts) < 1000 {
                    return;
                }

                if self.ack_state == UBLOX_ACK_IDLE {
                    // Kurze Pause zwischen den Befehlen, auch vor dem ersten
                    if self.last_state_position_time == 0 {
                        self.last_state_position_time = now;
                    }
                    if cmp32(now, self.last_state_position_time) < GPS_CONFIG_CHANGE_INTERVAL as i32
                    {
                        return;
                    }
                    self.last_state_position_time = now;

                    self.config_step(cfg, now, port);
                }

                // ACK-Zustand nach dem Konfigurationsschritt prüfen, solange gewartet wird
                match self.ack_state {
                    UBLOX_ACK_IDLE => {}
                    UBLOX_ACK_WAITING => {
                        if cmp32(now, self.last_message_sent) > UBLOX_ACK_TIMEOUT_MS as i32 {
                            // Aufgeben, wie eine ACK behandeln
                            self.ack_state = UBLOX_ACK_GOT_ACK;
                        }
                    }
                    UBLOX_ACK_GOT_ACK => {
                        // Eine Position weiter, ACK-Zustand löschen
                        self.state_position = self.state_position.wrapping_add(1);
                        self.ack_state = UBLOX_ACK_IDLE;
                    }
                    UBLOX_ACK_GOT_NACK => {
                        if self.state_position == UBLOX_DETECT_UNIT {
                            // Der Einheitentyp muss unbedingt stimmen
                            self.set_state(GPS_STATE_CONFIGURE, now);
                            self.ack_state = UBLOX_ACK_IDLE;
                        } else {
                            // Sonst zum Testen: NACKs einfach ignorieren
                            self.state_position = self.state_position.wrapping_add(1);
                            self.ack_state = UBLOX_ACK_IDLE;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Ein Konfigurationsschritt. C: der Switch über `gpsData.state_position` in
    /// `gpsConfigureUblox` (src/main/io/gps.c:1133); auf eine UBX-Meldung folgt die
    /// Position erst mit ihrer Antwort.
    fn config_step(&mut self, cfg: &GpsConfig, now: u32, port: &mut dyn GpsPort) {
        match self.state_position {
            UBLOX_DETECT_UNIT => {
                if self.version == UBX_VERSION_UNDEF {
                    self.send(&poll_version(), now, port);
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_SLOW_NAV_RATE => {
                // Navigationsrate bis zur Konfiguration auf eine pro Sekunde drosseln
                self.send(&nav_rate(self.module, 1), now, port);
            }
            UBLOX_MSG_DISABLE_NMEA => {
                if self.module.m9 {
                    self.send(&disable_nmea(), now, port);
                    // NMEA-Einträge überspringen; das ACK zählt auf ACQUIRE_MODEL weiter
                    self.state_position = UBLOX_MSG_RMC;
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_MSG_VGS => {
                // VGS: Kurs über Grund und Geschwindigkeit
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_VTG, 0), now, port);
            }
            UBLOX_MSG_GSV => {
                // GSV: GNSS-Satelliten in Sicht
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_GSV, 0), now, port);
            }
            UBLOX_MSG_GLL => {
                // GLL: Breite und Länge mit Zeit und Status
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_GLL, 0), now, port);
            }
            UBLOX_MSG_GGA => {
                // GGA: Global positioning system fix data
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_GGA, 0), now, port);
            }
            UBLOX_MSG_GSA => {
                // GSA: GNSS DOP and Active Satellites
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_GSA, 0), now, port);
            }
            UBLOX_MSG_RMC => {
                // RMC: Recommended Minimum data
                self.send(&message_rate(CLASS_NMEA_STD, MSG_NMEA_RMC, 0), now, port);
            }
            UBLOX_ACQUIRE_MODEL => {
                let msg = flight_model(self.module, cfg.gps_ublox_acquire_model, cfg);
                self.send(&msg, now, port);
            }
            UBLOX_CFG_ANA => {
                if self.module.m7 && cfg.gps_ublox_enable_ana != 0 {
                    self.send(&assist_now(self.module), now, port);
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_SET_SBAS => {
                let msg = sbas(self.module, cfg);
                self.send(&msg, now, port);
            }
            UBLOX_SET_PMS => {
                if self.module.m8 {
                    if let Some(msg) = power_mode(self.module) {
                        self.send(&msg, now, port);
                    }
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_MSG_NAV_PVT => {
                // NAV-PVT einschalten
                if self.module.m9 {
                    self.send(
                        &message_rate_valset(CFG_MSGOUT_UBX_NAV_PVT_UART1, 1),
                        now,
                        port,
                    );
                } else if self.module.m7 {
                    self.send(&message_rate(CLASS_NAV, MSG_NAV_PVT, 1), now, port);
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_MSG_SOL => {
                if self.module.m9 {
                    // SOL ist ab M9 abgeschafft
                    self.state_position = self.state_position.wrapping_add(1);
                } else if self.module.m7 {
                    // NAV-PVT stattdessen, also NAV-SOL nicht verwenden
                    self.send(&message_rate(CLASS_NAV, MSG_NAV_SOL, 0), now, port);
                } else {
                    // Nur unter M7 NAV-SOL verwenden
                    self.send(&message_rate(CLASS_NAV, MSG_NAV_SOL, 1), now, port);
                }
            }
            UBLOX_MSG_POSLLH => {
                let rate = if self.module.m7 { 0 } else { 1 };
                self.send(&message_rate(CLASS_NAV, MSG_NAV_POSLLH, rate), now, port);
            }
            UBLOX_MSG_STATUS => {
                let rate = if self.module.m7 { 0 } else { 1 };
                self.send(&message_rate(CLASS_NAV, MSG_NAV_STATUS, rate), now, port);
            }
            UBLOX_MSG_VELNED => {
                let rate = if self.module.m7 { 0 } else { 1 };
                self.send(&message_rate(CLASS_NAV, MSG_NAV_VELNED, rate), now, port);
            }
            UBLOX_MSG_DOP => {
                // NAV-PVT hat nur pDOP (hDOP/vDOP werden aus pDOP geschätzt)
                if self.module.m9 {
                    self.send(
                        &message_rate_valset(CFG_MSGOUT_UBX_NAV_DOP_UART1, 0),
                        now,
                        port,
                    );
                } else {
                    let rate = if self.module.m7 { 0 } else { 1 };
                    self.send(&message_rate(CLASS_NAV, MSG_NAV_DOP, rate), now, port);
                }
            }
            UBLOX_SAT_INFO => {
                // Standardmäßig an, im scharfen Zustand wieder aus (src/main/io/gps.c:3034)
                self.send(&sat_info_rate(self.module, 5), now, port);
            }
            UBLOX_SET_NAV_RATE => {
                // Navigationsrate auf die eingestellte Aktualisierungsrate setzen
                self.update_rate_hz = cfg.gps_update_rate_hz;
                self.send(
                    &nav_rate(self.module, u16::from(self.update_rate_hz)),
                    now,
                    port,
                );
            }
            UBLOX_MSG_CFG_GNSS => {
                if cfg.sbasMode == SBAS_NONE || cfg.gps_ublox_use_galileo != 0 {
                    self.send(&poll_gnss(), now, port);
                } else {
                    self.state_position = self.state_position.wrapping_add(1);
                }
            }
            UBLOX_CONFIG_COMPLETE => {
                self.set_state(GPS_STATE_RECEIVING_DATA, now);
            }
            _ => {}
        }
    }
}
