// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/vtx_smartaudio.c

//! Videosender mit SmartAudio 1, 2 und 2.1.
//!
//! Entfallene Zweige (Vorgabe): `USE_SMARTAUDIO_DPRINTF`, `!USE_VTX_TABLE`,
//! `USE_AKK_SMARTAUDIO` und CMS. `saSetPitFreq`
//! (src/main/io/vtx_smartaudio.c:668) wird nur aus CMS aufgerufen und entfällt damit.

use bf_common::sbuf::Writer;
use bf_hal_api::serial::Serial;

use super::table::VtxTable;
use super::{VtxDevice, VtxInput};

// Timing parameters (C: src/main/io/vtx_smartaudio.c:57-59)
// Note that vtxSAProcess() is normally called at 200ms interval
const SMARTAUDIO_CMD_TIMEOUT: u32 = 120; // Time until the command is considered lost
const SMARTAUDIO_POLLING_INTERVAL: u32 = 150; // Minimum time between state polling
const SMARTAUDIO_POLLING_WINDOW: u32 = 1000; // Time window after command polling for state change

// SmartAudio command and response codes (C: src/main/io/vtx_smartaudio.c:77-85)
const SA_CMD_NONE: u8 = 0x00;
const SA_CMD_GET_SETTINGS: u8 = 0x01;
const SA_CMD_SET_POWER: u8 = 0x02;
const SA_CMD_SET_CHAN: u8 = 0x03;
const SA_CMD_SET_FREQ: u8 = 0x04;
const SA_CMD_SET_MODE: u8 = 0x05;
const SA_CMD_GET_SETTINGS_V2: u8 = 0x09; // Response only
const SA_CMD_GET_SETTINGS_V21: u8 = 0x11;

/// C: `SACMD(cmd)` (src/main/io/vtx_smartaudio.c:89)
const fn sacmd(cmd: u8) -> u8 {
    (cmd << 1) | 1
}

// opmode flags, GET side (C: src/main/io/vtx_smartaudio.h:38-43)
const SA_MODE_GET_FREQ_BY_FREQ: u8 = 1;
const SA_MODE_GET_PITMODE: u8 = 2;
const SA_MODE_GET_IN_RANGE_PITMODE: u8 = 4;
const SA_MODE_GET_OUT_RANGE_PITMODE: u8 = 8;

// opmode flags, SET side (C: src/main/io/vtx_smartaudio.h:46-51)
const SA_MODE_SET_IN_RANGE_PITMODE: u8 = 1; // Immediate
const SA_MODE_SET_OUT_RANGE_PITMODE: u8 = 2; // Immediate
const SA_MODE_CLR_PITMODE: u8 = 4; // Immediate
const SA_MODE_SET_UNLOCK: u8 = 8;

// SetFrequency flags, for pit mode frequency manipulation (C: src/main/io/vtx_smartaudio.h:54-56)
const SA_FREQ_GETPIT: u16 = 1 << 14;
const SA_FREQ_SETPIT: u16 = 1 << 15;
const SA_FREQ_MASK: u16 = !(SA_FREQ_GETPIT | SA_FREQ_SETPIT);

// C: src/main/io/vtx_smartaudio.h:33-36
const VTX_SMARTAUDIO_MIN_BAND: u8 = 1;
const VTX_SMARTAUDIO_MIN_CHANNEL: u8 = 1;
const VTX_SMARTAUDIO_MIN_FREQUENCY_MHZ: u16 = 5000;
const VTX_SMARTAUDIO_MAX_FREQUENCY_MHZ: u16 = 5999;

/// C: `VTXDEV_SMARTAUDIO` (src/main/drivers/vtx_common.h:54)
const VTXDEV_SMARTAUDIO: u8 = 3;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const VTX_STATUS_PIT_MODE: u32 = 1 << 0;

// Autobauding (C: src/main/io/vtx_smartaudio.c:199-200)
const SMARTBAUD_MIN: u16 = 4800;
const SMARTBAUD_MAX: u16 = 4950;

/// C: `SA_MAX_RCVLEN` (src/main/io/vtx_smartaudio.c:145)
const SA_MAX_RCVLEN: u8 = 21;
/// C: `sa_rbuf[SA_MAX_RCVLEN + 4]` (src/main/io/vtx_smartaudio.c:146)
const SA_RBUF_LEN: usize = SA_MAX_RCVLEN as usize + 4;

/// C: `SA_QSIZE` (src/main/io/vtx_smartaudio.c:594): 1 heartbeat (GetSettings) + 2 commands + 1 slack.
/// Nutzbar sind `SA_QSIZE - 1` Einträge.
const SA_QSIZE: u8 = 6;

/// C: `VTX_TABLE_MAX_POWER_LEVELS` (src/main/drivers/vtx_table.h:35)
const VTX_TABLE_MAX_POWER_LEVELS: u8 = 8;

/// C: `POLYGEN` (src/main/io/vtx_smartaudio.c:152)
const POLYGEN: u8 = 0xd5;

// Init-Phasen (C: src/main/io/vtx_smartaudio.c:738-741)
const SA_INITPHASE_START: u8 = 0;
const SA_INITPHASE_WAIT_SETTINGS: u8 = 1; // SA_CMD_GET_SETTINGS was sent and waiting for reply.
const SA_INITPHASE_WAIT_PITFREQ: u8 = 2; // SA_FREQ_GETPIT sent and waiting for reply.
const SA_INITPHASE_DONE: u8 = 3;

// Nummern der sieben Befehlspuffer. C: funktionlokale `static uint8_t buf[…]` in
// `saGetSettings` (619), `saSetFreq` (632, zwei Puffer), `saSetMode` (673),
// `vtxSASetBandAndChannel` (885), `vtxSASetPowerByIndex` (900) und `vtxSASetPitMode` (924).
const BUF_SETTINGS: usize = 0;
const BUF_FREQ: usize = 1;
const BUF_SWITCH_FREQ: usize = 2;
const BUF_MODE: usize = 3;
const BUF_CHAN: usize = 4;
const BUF_POWER: usize = 5;
const BUF_PIT_POWER: usize = 6;
const BUF_COUNT: usize = 7;

/// Zuletzt empfangener Gerätezustand ('hard' states).
/// C: `smartAudioDevice_t` (src/main/io/vtx_smartaudio.h:72-80)
#[derive(Clone, Copy, PartialEq, Eq)]
struct Device {
    version: i8,
    channel: i8,
    power: i8,
    mode: i8,
    freq: u16,
    orfreq: u16,
    will_boot_into_pit_mode: bool,
}

/// Statistische Zähler, für user side trouble shooting.
/// C: `smartAudioStat_t` (src/main/io/vtx_smartaudio.h:82-90)
#[derive(Default)]
struct Stat {
    pktsent: u16,
    pktrcvd: u16,
    badpre: u16,
    badlen: u16,
    crc: u16,
    ooopresp: u16,
    badcode: u16,
}

/// C: `saFramerState_e` in `saReceiveFrame` (src/main/io/vtx_smartaudio.c:420-427)
#[derive(Clone, Copy, PartialEq, Eq)]
enum FramerState {
    /// Waiting for preamble 1 (0xAA)
    WaitPre1,
    /// Waiting for preamble 2 (0x55)
    WaitPre2,
    /// Waiting for response code
    WaitResp,
    /// Waiting for length
    WaitLen,
    /// Receiving data
    Data,
    /// Waiting for CRC
    WaitCrc,
}

/// Steuert einen Videosender mit SmartAudio 1, 2 und 2.1.
///
/// Alle C-`static`-Variablen des Moduls sind Felder; der Aufrufer besitzt die Struktur.
/// `process` stellt eine geänderte Baudrate über [`Serial::set_baud`] ein, vor dem Senden
/// (C ruft in `saAutobaud` `serialSetBaudRate` auf).
pub struct SmartAudio {
    /// C: `sa_smartbaud` (src/main/io/vtx_smartaudio.c:201)
    smart_baud: u16,
    /// C: `sa_adjdir` (src/main/io/vtx_smartaudio.c:202): -1=going down, 1=going up
    adj_dir: i32,
    /// C: `sa_baudstep` (src/main/io/vtx_smartaudio.c:203)
    baud_step: i32,

    /// C: `saStat` (src/main/io/vtx_smartaudio.c:102)
    stat: Stat,
    /// C: `saDevice` (src/main/io/vtx_smartaudio.c:114)
    device: Device,
    /// C: `saDevicePrev` (src/main/io/vtx_smartaudio.c:124)
    device_prev: Device,
    /// C: `saLockMode` (src/main/io/vtx_smartaudio.c:129)
    lock_mode: u8,
    /// C: `saSupportedNumPowerLevels` (src/main/io/vtx_smartaudio.c:138)
    supported_num_power_levels: u8,
    /// C: `saSupportedPowerValues` (src/main/io/vtx_smartaudio.c:139)
    supported_power_values: [u16; VTX_TABLE_MAX_POWER_LEVELS as usize],

    /// C: `sa_rbuf` (src/main/io/vtx_smartaudio.c:146)
    rbuf: [u8; SA_RBUF_LEN],
    /// C: `state`, `len`, `dlen` in `saReceiveFrame` (src/main/io/vtx_smartaudio.c:429-434)
    rx_state: FramerState,
    rx_len: u8,
    rx_dlen: u8,

    /// C: `sa_lastTransmissionMs` (src/main/io/vtx_smartaudio.c:246)
    last_transmission_ms: u32,
    /// C: `sa_outstanding` (src/main/io/vtx_smartaudio.c:247)
    outstanding: u8,
    /// C: `sa_osbuf[32]`, `sa_oslen` (src/main/io/vtx_smartaudio.c:248-249)
    osbuf: [u8; 32],
    oslen: usize,

    /// Die sieben Befehlspuffer. Die Schlange speichert die Nummer, nicht den Inhalt:
    /// C merkt sich Zeiger auf die festen Puffer, ein später geänderter Puffer ändert
    /// also auch den wartenden Befehl.
    bufs: [[u8; 7]; BUF_COUNT],
    /// C: `sa_queue[SA_QSIZE]`, `sa_qhead`, `sa_qtail` (src/main/io/vtx_smartaudio.c:597-599);
    /// Einträge sind (Puffer-Nummer, Länge).
    queue: [(u8, u8); SA_QSIZE as usize],
    qhead: u8,
    qtail: u8,

    /// C: `initPhase` in `vtxSAProcess` (src/main/io/vtx_smartaudio.c:750)
    init_phase: u8,
    /// C: `lastCommandSentMs` in `vtxSAProcess` (src/main/io/vtx_smartaudio.c:803)
    last_command_sent_ms: u32,
    /// C: `prepend00` in `saSendFrame`
    leading_zero: bool,
}

impl SmartAudio {
    /// Startwerte wie in C nach `vtxSmartAudioInit` (src/main/io/vtx_smartaudio.c:691):
    /// die Leistungswerte stehen auf 1, die Baudrate auf `SMARTBAUD_MIN`.
    pub fn new() -> Self {
        Self {
            smart_baud: SMARTBAUD_MIN,
            adj_dir: 1,
            baud_step: 50,
            stat: Stat::default(),
            device: Device {
                version: 0,
                channel: -1,
                power: 0,
                mode: 0,
                freq: 0,
                orfreq: 0,
                will_boot_into_pit_mode: false,
            },
            device_prev: Device {
                version: 0,
                channel: 0,
                power: 0,
                mode: 0,
                freq: 0,
                orfreq: 0,
                will_boot_into_pit_mode: false,
            },
            lock_mode: SA_MODE_SET_UNLOCK,
            supported_num_power_levels: VTX_TABLE_MAX_POWER_LEVELS,
            supported_power_values: [1; VTX_TABLE_MAX_POWER_LEVELS as usize],
            rbuf: [0; SA_RBUF_LEN],
            rx_state: FramerState::WaitPre1,
            rx_len: 0,
            rx_dlen: 0,
            last_transmission_ms: 0,
            outstanding: SA_CMD_NONE,
            osbuf: [0; 32],
            oslen: 0,
            bufs: [
                // saGetSettings (C: src/main/io/vtx_smartaudio.c:621)
                [0xAA, 0x55, sacmd(SA_CMD_GET_SETTINGS), 0x00, 0x9F, 0, 0],
                // saSetFreq (C: src/main/io/vtx_smartaudio.c:634)
                [0xAA, 0x55, sacmd(SA_CMD_SET_FREQ), 2, 0, 0, 0],
                // switchBuf (C: src/main/io/vtx_smartaudio.c:635)
                [0; 7],
                // saSetMode (C: src/main/io/vtx_smartaudio.c:675)
                [0xAA, 0x55, sacmd(SA_CMD_SET_MODE), 1, 0, 0, 0],
                // vtxSASetBandAndChannel (C: src/main/io/vtx_smartaudio.c:887)
                [0xAA, 0x55, sacmd(SA_CMD_SET_CHAN), 1, 0, 0, 0],
                // vtxSASetPowerByIndex (C: src/main/io/vtx_smartaudio.c:902)
                [0xAA, 0x55, sacmd(SA_CMD_SET_POWER), 1, 0, 0, 0],
                // vtxSASetPitMode (C: src/main/io/vtx_smartaudio.c:938)
                [0xAA, 0x55, sacmd(SA_CMD_SET_POWER), 1, 0, 0, 0],
            ],
            queue: [(0, 0); SA_QSIZE as usize],
            qhead: 0,
            qtail: 0,
            init_phase: SA_INITPHASE_START,
            last_command_sent_ms: 0,
            leading_zero: false,
        }
    }

    /// Stellt jedem Rahmen ein Null-Byte voran. Nötig an jedem UART eines STM32 (beim AT32 setzt C es nicht): Im Ruhezustand liegt die
    /// Leitung auf 0, das erste Startbit ist für den Videosender unsichtbar und das erste Byte verloren.
    ///
    /// C: `UART_TRAIT_BIDIR_PP_PREPEND` (src/platform/STM32/include/platform/platform.h:692, vtx_smartaudio.c:507)
    pub fn with_leading_zero(mut self) -> Self {
        self.leading_zero = true;
        self
    }

    /// Aktuelle Baudrate. C: `sa_smartbaud`
    pub fn baud(&self) -> u32 {
        u32::from(self.smart_baud)
    }

    /// C: `saStat`: pktsent, pktrcvd, badpre, badlen, crc, ooopresp, badcode
    pub fn stats(&self) -> [u16; 7] {
        [
            self.stat.pktsent,
            self.stat.pktrcvd,
            self.stat.badpre,
            self.stat.badlen,
            self.stat.crc,
            self.stat.ooopresp,
            self.stat.badcode,
        ]
    }

    /// C: src/main/io/vtx_smartaudio.c:205 (`saAutobaud`)
    fn autobaud(&mut self) {
        if self.stat.pktsent < 10 {
            // Not enough samples collected
            return;
        }

        if u32::from(self.stat.pktrcvd) * 100 / u32::from(self.stat.pktsent) >= 70 {
            // This is okay
            self.stat.pktsent = 0; // Should be more moderate?
            self.stat.pktrcvd = 0;
            return;
        }

        if self.adj_dir == 1 && self.smart_baud == SMARTBAUD_MAX {
            self.adj_dir = -1;
        } else if self.adj_dir == -1 && self.smart_baud == SMARTBAUD_MIN {
            self.adj_dir = 1;
        }

        self.smart_baud = (i32::from(self.smart_baud) + self.baud_step * self.adj_dir) as u16;

        // C ruft hier `serialSetBaudRate` auf; das macht `process` gleich nach dem Aufruf.

        self.stat.pktsent = 0;
        self.stat.pktrcvd = 0;
    }

    /// C: src/main/io/vtx_smartaudio.c:251 (`saProcessResponse`).
    ///
    /// `buf` ist der ganze Empfangspuffer mit 25 Byte; bei kurzen Antworten der
    /// Version 3 gelten die alten Bytes dahinter. `len` ist die Rahmenlänge plus 2.
    fn process_response(&mut self, input: &VtxInput, len: usize) {
        let buf = self.rbuf;
        let resp = buf[0];

        if input.control_disabled {
            self.outstanding = SA_CMD_NONE;
            return;
        }

        // C prüft hier zwei Fälle mit gleicher Wirkung (dazwischen nur entfallenes dprintf).
        if resp == self.outstanding
            || ((resp == SA_CMD_GET_SETTINGS_V2 || resp == SA_CMD_GET_SETTINGS_V21)
                && self.outstanding == SA_CMD_GET_SETTINGS)
        {
            self.outstanding = SA_CMD_NONE;
        } else {
            self.stat.ooopresp = self.stat.ooopresp.wrapping_add(1);
        }

        match resp {
            SA_CMD_GET_SETTINGS_V21 | SA_CMD_GET_SETTINGS_V2 | SA_CMD_GET_SETTINGS => {
                'settings: {
                    if len < 7 {
                        break 'settings;
                    }

                    // From spec: "Bit 7-3 is holding the Smart audio version where 0 is V1, 1 is V2, 2 is V2.1"
                    // saDevice.version = 0 means unknown, 1 means Smart audio V1, 2 means Smart audio V2 and 3 means Smart audio V2.1
                    self.device.version = if resp == SA_CMD_GET_SETTINGS {
                        1
                    } else if resp == SA_CMD_GET_SETTINGS_V2 {
                        2
                    } else {
                        3
                    };
                    self.device.channel = buf[2] as i8;
                    let mut raw_power_value = buf[3];
                    self.device.mode = buf[4] as i8;
                    self.device.freq = u16::from(buf[5]) << 8 | u16::from(buf[6]);

                    // read pir and por flags to detect if the device will boot into pitmode.
                    // note that "quit pitmode without unsetting the pitmode flag" clears pir and por flags but the device will still boot into pitmode.
                    // therefore we ignore the pir and por flags while the device is not in pitmode
                    // actually, this is the whole reason the variable saDevice.willBootIntoPitMode exists.
                    // otherwise we could use saDevice.mode directly
                    if (self.device.mode as u8 & SA_MODE_GET_PITMODE) != 0 {
                        let new_boot_mode = (self.device.mode as u8 & SA_MODE_GET_IN_RANGE_PITMODE)
                            != 0
                            || (self.device.mode as u8 & SA_MODE_GET_OUT_RANGE_PITMODE) != 0;
                        self.device.will_boot_into_pit_mode = new_boot_mode;
                    }

                    if self.device.version == 3 {
                        // read dbm based power levels
                        // aaaaaand promptly forget them. todo: write them into vtxtable pg and load it
                        if len < 10 {
                            // current power level in dbm field missing or power level length field missing or zero power levels reported
                            break 'settings;
                        }
                        self.supported_num_power_levels =
                            (buf[8] as i8).clamp(0, VTX_TABLE_MAX_POWER_LEVELS as i8) as u8;
                        // SmartAudio seems to report buf[8] + 1 power levels, but one of them is zero.
                        // zero is indeed a valid power level to set the vtx to, but it activates pit mode.
                        // crucially, after sending 0 dbm, the vtx does NOT report its power level to be 0 dbm.
                        // instead, it reports whatever value was set previously and it reports to be in pit mode.
                        // for this reason, zero shouldn't be used as a normal power level in betaflight.
                        for i in 0..usize::from(self.supported_num_power_levels) {
                            // + 1 to skip the first power level, as mentioned above; bei kurzen
                            // Antworten stehen dahinter die alten Bytes (Vorgabe). Der Puffer hat
                            // 25 Byte, der Zugriff bleibt darunter (i < 8).
                            let value = buf.get(9 + i + 1).copied().unwrap_or(0);
                            if let Some(slot) = self.supported_power_values.get_mut(i) {
                                *slot = u16::from(value);
                            }
                        }
                        raw_power_value = buf[7];
                    }
                    self.device.power = 0; // set to unknown power level if the reported one doesnt match any of the known ones
                    for (i, &value) in input.table.power_values().iter().enumerate() {
                        if u16::from(raw_power_value) == value {
                            self.device.power = (i + 1) as i8;
                        }
                    }
                }
            }

            SA_CMD_SET_POWER => {} // Set Power

            SA_CMD_SET_CHAN => {} // Set Channel

            SA_CMD_SET_FREQ => {
                // Set Frequency
                if len >= 5 {
                    let freq = u16::from(buf[2]) << 8 | u16::from(buf[3]);

                    // C unterscheidet GETPIT und SETPIT nur in entfallenem dprintf.
                    if (freq & (SA_FREQ_GETPIT | SA_FREQ_SETPIT)) != 0 {
                        self.device.orfreq = freq & SA_FREQ_MASK;
                    } else {
                        self.device.freq = freq;
                    }
                }
            }

            SA_CMD_SET_MODE => {} // Set Mode

            _ => {
                self.stat.badcode = self.stat.badcode.wrapping_add(1);
                return;
            }
        }

        // C vergleicht hier `saDevice` mit `saDevicePrev` (memcmp); der Vergleich steuert
        // nur entfallene CMS- und Debug-Zweige. Die Zuweisung darunter bleibt.
        let _changed = self.device != self.device_prev;
        self.device_prev = self.device;
    }

    /// C: src/main/io/vtx_smartaudio.c:418 (`saReceiveFrame`)
    fn receive_frame(&mut self, c: u8, input: &VtxInput) {
        match self.rx_state {
            FramerState::WaitPre1 => {
                if c == 0xAA {
                    self.rx_state = FramerState::WaitPre2;
                }
            }
            FramerState::WaitPre2 => {
                if c == 0x55 {
                    self.rx_state = FramerState::WaitResp;
                } else {
                    self.stat.badpre = self.stat.badpre.wrapping_add(1);
                    self.rx_state = FramerState::WaitPre1;
                }
            }
            FramerState::WaitResp => {
                self.rbuf[0] = c;
                self.rx_state = FramerState::WaitLen;
            }
            FramerState::WaitLen => {
                self.rbuf[1] = c;
                self.rx_len = c;

                if c > SA_MAX_RCVLEN - 2 {
                    self.stat.badlen = self.stat.badlen.wrapping_add(1);
                    self.rx_state = FramerState::WaitPre1;
                } else if c == 0 {
                    self.rx_state = FramerState::WaitCrc;
                } else {
                    self.rx_dlen = 0;
                    self.rx_state = FramerState::Data;
                }
            }
            FramerState::Data => {
                // XXX Should check buffer overflow (-> saerr_overflow)
                // `rx_dlen` bleibt unter `rx_len` <= 19, der Zugriff unter 25 Byte.
                if let Some(slot) = self.rbuf.get_mut(2 + usize::from(self.rx_dlen)) {
                    *slot = c;
                }
                self.rx_dlen += 1;
                if self.rx_dlen == self.rx_len {
                    self.rx_state = FramerState::WaitCrc;
                }
            }
            FramerState::WaitCrc => {
                let len = usize::from(self.rx_len);
                let frame = self.rbuf.get(..2 + len).unwrap_or(&[]);
                if crc8(frame) == c {
                    // Got a response
                    self.process_response(input, len + 2);
                    self.stat.pktrcvd = self.stat.pktrcvd.wrapping_add(1);
                } else if (self.rbuf[0] & 1) != 0 {
                    // Command echo
                    // XXX There is an exceptional case (V2 response)
                    // XXX Should check crc in the command format?
                } else {
                    self.stat.crc = self.stat.crc.wrapping_add(1);
                }
                self.rx_state = FramerState::WaitPre1;
            }
        }
    }

    /// C: src/main/io/vtx_smartaudio.c:496 (`saSendFrame`); das AKK-Zusatzbyte
    /// entfällt (Vorgabe). Gesendet wird immer `sa_osbuf`.
    fn send_frame(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        if !input.control_disabled {
            // In einem Stück, damit zwischen der 0 und dem Rahmen keine Lücke entsteht.
            let mut out = [0; 33];
            out[1..].copy_from_slice(&self.osbuf);
            port.write_all(&out[usize::from(!self.leading_zero)..=self.oslen]);
            self.stat.pktsent = self.stat.pktsent.wrapping_add(1);
        } else {
            self.outstanding = SA_CMD_NONE;
        }

        self.last_transmission_ms = input.now_ms;
    }

    /// C: src/main/io/vtx_smartaudio.c:557 (`saResendCmd`)
    fn resend_cmd(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        self.send_frame(input, port);
    }

    /// C: src/main/io/vtx_smartaudio.c:562 (`saSendCmd`)
    fn send_cmd(&mut self, input: &VtxInput, port: &mut dyn Serial, buf: &[u8]) {
        // Alle Befehlslängen (5..=7) passen in `sa_osbuf[32]`.
        self.osbuf[..buf.len()].copy_from_slice(buf);
        self.oslen = buf.len();
        self.outstanding = buf[2] >> 1;

        self.send_frame(input, port);
    }

    /// C: src/main/io/vtx_smartaudio.c:586 (`saQueueEmpty`)
    fn queue_empty(&self) -> bool {
        self.qhead == self.qtail
    }

    /// C: src/main/io/vtx_smartaudio.c:591 (`saQueueFull`)
    fn queue_full(&self) -> bool {
        (self.qhead + 1) % SA_QSIZE == self.qtail
    }

    /// C: src/main/io/vtx_smartaudio.c:596 (`saQueueCmd`); volle Schlange verwirft.
    /// Gemerkt wird die Puffer-Nummer, nicht der Inhalt (siehe `bufs`).
    fn queue_cmd(&mut self, buf: usize, len: u8) {
        if self.queue_full() {
            return;
        }

        self.queue[usize::from(self.qhead)] = (buf as u8, len);
        self.qhead = (self.qhead + 1) % SA_QSIZE;
    }

    /// C: src/main/io/vtx_smartaudio.c:607 (`saSendQueue`)
    fn send_queue(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        if self.queue_empty() {
            return;
        }

        let (buf, len) = self.queue[usize::from(self.qtail)];
        // C schickt den aktuellen Inhalt des Puffers; die Kopie löst die Ausleihe.
        let mut frame = [0u8; 7];
        let n = usize::from(len).min(frame.len());
        if let Some(src) = self.bufs.get(usize::from(buf)) {
            frame[..n].copy_from_slice(&src[..n]);
        }
        self.send_cmd(input, port, &frame[..n]);
        self.qtail = (self.qtail + 1) % SA_QSIZE;
    }

    /// C: src/main/io/vtx_smartaudio.c:619 (`saGetSettings`)
    fn get_settings(&mut self) {
        self.queue_cmd(BUF_SETTINGS, 5);
    }

    /// C: src/main/io/vtx_smartaudio.c:627 (`saValidateFreq`)
    fn validate_freq(freq: u16) -> bool {
        (VTX_SMARTAUDIO_MIN_FREQUENCY_MHZ..=VTX_SMARTAUDIO_MAX_FREQUENCY_MHZ).contains(&freq)
    }

    /// C: src/main/io/vtx_smartaudio.c:632 (`saSetFreq`)
    fn set_freq(&mut self, freq: u16) {
        {
            let buf = &mut self.bufs[BUF_FREQ];
            buf[4] = (freq >> 8) as u8;
            buf[5] = freq as u8;
            buf[6] = crc8(&buf[..6]);
        }

        // Need to work around apparent SmartAudio bug when going from 'channel'
        // to 'user-freq' mode, where the set-freq command will fail if the freq
        // value is unchanged from the previous 'user-freq' mode
        if (self.device.mode as u8 & SA_MODE_GET_FREQ_BY_FREQ) == 0 && freq == self.device.freq {
            self.bufs[BUF_SWITCH_FREQ] = self.bufs[BUF_FREQ];
            let switch_freq = if freq == VTX_SMARTAUDIO_MAX_FREQUENCY_MHZ {
                freq.wrapping_sub(1)
            } else {
                freq.wrapping_add(1)
            };
            {
                let switch_buf = &mut self.bufs[BUF_SWITCH_FREQ];
                switch_buf[4] = (switch_freq >> 8) as u8;
                switch_buf[5] = switch_freq as u8;
                switch_buf[6] = crc8(&switch_buf[..6]);
            }

            self.queue_cmd(BUF_SWITCH_FREQ, 7);

            // need to do a 'get' between the 'set' commands to keep tracking vars in sync
            self.get_settings();
        }

        self.queue_cmd(BUF_FREQ, 7);
    }

    /// C: src/main/io/vtx_smartaudio.c:673 (`saSetMode`)
    fn set_mode(&mut self, mode: u8) {
        {
            let buf = &mut self.bufs[BUF_MODE];
            buf[4] = (mode & 0x3f) | self.lock_mode;
        }
        if self.device.version >= 3
            && (mode & SA_MODE_CLR_PITMODE) != 0
            && ((mode & SA_MODE_SET_IN_RANGE_PITMODE) != 0
                || (mode & SA_MODE_SET_OUT_RANGE_PITMODE) != 0)
        {
            // quit pitmode without unsetting flag.
            // the response will just say pit=off but the device will still go into pitmode on reboot.
            // therefore we have to memorize this change here.
            self.device.will_boot_into_pit_mode = true;
        }
        {
            let buf = &mut self.bufs[BUF_MODE];
            buf[5] = crc8(&buf[..5]);
        }

        self.queue_cmd(BUF_MODE, 6);
    }

    /// C: src/main/io/vtx_smartaudio.c:879 (`saValidateBandAndChannel`)
    fn validate_band_and_channel(table: &VtxTable, band: u8, channel: u8) -> bool {
        band >= VTX_SMARTAUDIO_MIN_BAND
            && band <= table.band_count()
            && channel >= VTX_SMARTAUDIO_MIN_CHANNEL
            && channel <= table.channel_count()
    }

    /// Band und Kanal aus dem Geräte-Kanalwert.
    ///
    /// C: `SA_DEVICE_CHVAL_TO_BAND`/`SA_DEVICE_CHVAL_TO_CHANNEL`
    /// (src/main/io/vtx_smartaudio.c:96-97). Sind in der Tabelle 0 Kanäle, wird nicht
    /// geteilt (in C undefiniert): Band und Kanal 1 (Vorgabe).
    fn device_band_channel(&self, table: &VtxTable) -> (u8, u8) {
        let channels = table.channel_count();
        if channels == 0 {
            return (1, 1);
        }
        let channel = i32::from(self.device.channel);
        let channels = i32::from(channels);
        (
            (channel / channels + 1) as u8,
            (channel % channels + 1) as u8,
        )
    }
}

impl Default for SmartAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl VtxDevice for SmartAudio {
    /// C: src/main/io/vtx_smartaudio.c:856 (`vtxSAGetDeviceType`)
    fn kind(&self) -> u8 {
        VTXDEV_SMARTAUDIO
    }

    /// C: src/main/io/vtx_smartaudio.c:862 (`vtxSAIsReady`); die Prüfung des Power-Index
    /// ohne `USE_VTX_TABLE` entfällt (Vorgabe).
    fn is_ready(&self) -> bool {
        self.device.version != 0
    }

    /// C: src/main/io/vtx_smartaudio.c:744 (`vtxSAProcess`); der Fall ohne geöffnete
    /// Schnittstelle entfällt, der Aufrufer übergibt sie immer.
    fn process(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        while let Some(c) = port.read() {
            self.receive_frame(c, input);
        }

        // Re-evaluate baudrate after each frame reception
        let baud = self.smart_baud;
        self.autobaud();
        // C stellt die Baudrate in `saAutobaud` sofort um, also vor dem Senden unten.
        if baud != self.smart_baud {
            port.set_baud(self.baud());
        }

        match self.init_phase {
            SA_INITPHASE_START => {
                self.get_settings();
                self.init_phase = SA_INITPHASE_WAIT_SETTINGS;
            }
            SA_INITPHASE_WAIT_SETTINGS => {
                // Don't send SA_FREQ_GETPIT to V1 device; it act as plain SA_CMD_SET_FREQ,
                // and put the device into user frequency mode with uninitialized freq.
                // Also don't send it to V2.1 for the same reason.
                if self.device.version != 0 {
                    if self.device.version == 2 {
                        self.set_freq(SA_FREQ_GETPIT);
                        self.init_phase = SA_INITPHASE_WAIT_PITFREQ;
                    } else {
                        self.init_phase = SA_INITPHASE_DONE;
                    }

                    if self.device.version >= 2 {
                        // did the device boot up in pit mode on its own?
                        self.device.will_boot_into_pit_mode =
                            (self.device.mode as u8 & SA_MODE_GET_PITMODE) != 0;
                    }
                }
            }
            SA_INITPHASE_WAIT_PITFREQ if self.device.orfreq != 0 => {
                self.init_phase = SA_INITPHASE_DONE;
            }
            _ => {} // SA_INITPHASE_DONE
        }

        // Command queue control

        let now_ms = input.now_ms; // Don't substitute with "currentTimeUs / 1000"; sa_lastTransmissionMs is based on millis().

        if self.outstanding != SA_CMD_NONE
            && now_ms.wrapping_sub(self.last_transmission_ms) > SMARTAUDIO_CMD_TIMEOUT
        {
            // Last command timed out
            // XXX Todo: Resend termination and possible offline transition
            self.resend_cmd(input, port);
            self.last_command_sent_ms = now_ms;
        } else if !self.queue_empty() {
            // Command pending. Send it.
            self.send_queue(input, port);
            self.last_command_sent_ms = now_ms;
        } else if now_ms.wrapping_sub(self.last_command_sent_ms) < SMARTAUDIO_POLLING_WINDOW
            && now_ms.wrapping_sub(self.last_transmission_ms) >= SMARTAUDIO_POLLING_INTERVAL
        {
            self.get_settings();
            self.send_queue(input, port);
        }
    }

    /// C: src/main/io/vtx_smartaudio.c:885 (`vtxSASetBandAndChannel`)
    fn set_band_and_channel(&mut self, table: &VtxTable, band: u8, channel: u8) {
        if Self::validate_band_and_channel(table, band, channel) {
            // C: `SA_BANDCHAN_TO_DEVICE_CHVAL` (src/main/io/vtx_smartaudio.c:98)
            let chval =
                (i32::from(band) - 1) * i32::from(table.channel_count()) + i32::from(channel) - 1;
            {
                let buf = &mut self.bufs[BUF_CHAN];
                buf[4] = chval as u8;
                buf[5] = crc8(&buf[..5]);
            }

            // this will clear saDevice.mode & SA_MODE_GET_FREQ_BY_FREQ
            self.queue_cmd(BUF_CHAN, 6);
        }
    }

    /// C: src/main/io/vtx_smartaudio.c:900 (`vtxSASetPowerByIndex`)
    fn set_power_by_index(&mut self, table: &VtxTable, index: u8) {
        if !self.is_ready() {
            return;
        }

        let Some(power_value) = table.power_value(index) else {
            return;
        };

        {
            let buf = &mut self.bufs[BUF_POWER];
            buf[4] = power_value as u8; // C: uint16_t auf uint8_t gekürzt
            if self.device.version == 3 {
                buf[4] |= 128; // set MSB to indicate set power by dbm
            }
            buf[5] = crc8(&buf[..5]);
        }
        self.queue_cmd(BUF_POWER, 6);
    }

    /// C: src/main/io/vtx_smartaudio.c:924 (`vtxSASetPitMode`)
    fn set_pit_mode(&mut self, onoff: u8) {
        if !self.is_ready() || self.device.version < 2 {
            return;
        }

        if onoff != 0 && self.device.version < 3 {
            // Smart Audio prior to V2.1 can not turn pit mode on by software.
            return;
        }

        if self.device.version >= 3 && !self.device.will_boot_into_pit_mode {
            if onoff != 0 {
                // enable pitmode using SET_POWER command with 0 dbm.
                // This enables pitmode without causing the device to boot into pitmode next power-up
                let buf = &mut self.bufs[BUF_PIT_POWER];
                buf[4] = 128; // C: `0 | 128`, 0 dBm mit gesetztem MSB
                buf[5] = crc8(&buf[..5]);
                self.queue_cmd(BUF_PIT_POWER, 6);
            } else {
                self.set_mode(SA_MODE_CLR_PITMODE);
            }
            return;
        }

        let mut new_mode: u8 = if onoff != 0 { 0 } else { SA_MODE_CLR_PITMODE };

        if (self.device.mode as u8 & SA_MODE_GET_OUT_RANGE_PITMODE) != 0 {
            new_mode |= SA_MODE_SET_OUT_RANGE_PITMODE;
        }

        if (self.device.mode as u8 & SA_MODE_GET_IN_RANGE_PITMODE) != 0
            || (onoff != 0 && new_mode == 0)
        {
            // ensure when turning on pit mode that pit mode gets actually enabled
            new_mode |= SA_MODE_SET_IN_RANGE_PITMODE;
        }

        self.set_mode(new_mode);
    }

    /// C: src/main/io/vtx_smartaudio.c:970 (`vtxSASetFreq`)
    fn set_frequency(&mut self, freq: u16) {
        if !self.is_ready() {
            return;
        }

        if Self::validate_freq(freq) {
            self.set_freq(freq);
        }
    }

    /// C: src/main/io/vtx_smartaudio.c:981 (`vtxSAGetBandAndChannel`)
    fn band_and_channel(&self, table: &VtxTable) -> Option<(u8, u8)> {
        if !self.is_ready() {
            return None;
        }

        if (self.device.mode as u8 & SA_MODE_GET_FREQ_BY_FREQ) != 0 {
            Some((0, 0))
        } else {
            Some(self.device_band_channel(table))
        }
    }

    /// C: src/main/io/vtx_smartaudio.c:998 (`vtxSAGetPowerIndex`)
    fn power_index(&self, _table: &VtxTable) -> Option<u8> {
        if !self.is_ready() {
            return None;
        }

        // power levels are 1-based to match vtxtables with one more label than value
        Some(self.device.power as u8)
    }

    /// C: src/main/io/vtx_smartaudio.c:1008 (`vtxSAGetFreq`)
    fn frequency(&self, table: &VtxTable) -> Option<u16> {
        if !self.is_ready() {
            return None;
        }

        // if not in user-freq mode then convert band/chan to frequency
        Some(
            if (self.device.mode as u8 & SA_MODE_GET_FREQ_BY_FREQ) != 0 {
                self.device.freq
            } else {
                let (band, channel) = self.device_band_channel(table);
                table.frequency(band, channel)
            },
        )
    }

    /// C: src/main/io/vtx_smartaudio.c:1022 (`vtxSAGetStatus`)
    fn status(&self) -> Option<u32> {
        if !self.is_ready() || self.device.version < 2 {
            return None;
        }

        Some(if (self.device.mode as u8 & SA_MODE_GET_PITMODE) != 0 {
            VTX_STATUS_PIT_MODE
        } else {
            0
        })
    }

    /// C: src/main/io/vtx_smartaudio.c:1033 (`vtxSAGetPowerLevels`)
    fn power_levels(&self, levels: &mut [u16; 8], powers: &mut [u16; 8]) -> u8 {
        if !self.is_ready() || self.device.version < 2 {
            return 0;
        }

        for i in 0..usize::from(self.supported_num_power_levels) {
            let (Some(&level), Some(level_out), Some(power_out)) = (
                self.supported_power_values.get(i),
                levels.get_mut(i),
                powers.get_mut(i),
            ) else {
                break;
            };
            *level_out = level;
            // C: `(uint16_t)powf(10.0f, levels[i] / 10.0f)`; zu grosse Werte begrenzt
            // Rust mit `as u16` (in C undefiniert, Vorgabe).
            let mut power = libm::powf(10.0, f32::from(level) / 10.0) as u16;

            if level > 14 {
                // For powers greater than 25mW round up to a multiple of 50 to match expectations
                power = (50 * ((u32::from(power) + 25) / 50)) as u16;
            }

            *power_out = power;
        }

        self.supported_num_power_levels
    }

    /// C: src/main/io/vtx_smartaudio.c:1056 (`vtxSASerializeCustomDeviceStatus`)
    fn custom_status(&self, out: &mut Writer) {
        // C: `VTX_CUSTOM_DEVICE_STATUS_SIZE` (src/main/io/vtx_smartaudio.c:1054)
        out.u8(5);
        out.u8(self.device.version as u8);
        out.u8(self.device.mode as u8);
        out.u16(self.device.orfreq); // pit frequency
        out.u8(u8::from(self.device.will_boot_into_pit_mode));
    }
}

/// C: src/main/io/vtx_smartaudio.c:154 (`CRC8`)
fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8; // start with 0 so first byte can be 'xored' in
    for &curr_byte in data {
        crc ^= curr_byte; // XOR-in the next input byte
        for _ in 0..8 {
            crc = if (crc & 0x80) != 0 {
                (crc << 1) ^ POLYGEN
            } else {
                crc << 1
            };
        }
    }
    crc
}
