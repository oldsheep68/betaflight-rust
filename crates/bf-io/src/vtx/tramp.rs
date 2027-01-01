// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/vtx_tramp.c

//! Videosender mit dem Protokoll IRC Tramp.
//!
//! Entfallene Zweige (Vorgabe): `DEBUG_SET` und CMS. Die serielle Schnittstelle
//! stellt der Aufrufer; `trampSerialPort` und der Zweig ohne geöffnete
//! Schnittstelle entfallen damit.

use bf_hal_api::serial::Serial;

use super::table::VtxTable;
use super::{VtxDevice, VtxInput};

/// C: `TRAMP_MAX_RETRIES` (src/main/io/vtx_tramp.c:50)
const TRAMP_MAX_RETRIES: u8 = 20;
/// C: `TRAMP_CONTROL_RACE_LOCK` (src/main/io/vtx_tramp.c:53)
const TRAMP_CONTROL_RACE_LOCK: u8 = 0x01;
/// C: `TRAMP_MIN_REQUEST_PERIOD_US` (src/main/io/vtx_tramp.c:56)
const TRAMP_MIN_REQUEST_PERIOD_US: i32 = 200 * 1000; // 200ms
/// C: `TRAMP_STATUS_REQUEST_PERIOD_US` (src/main/io/vtx_tramp.c:57)
const TRAMP_STATUS_REQUEST_PERIOD_US: i32 = 1000 * 1000; // 1s

/// C: `VTX_TRAMP_MIN_FREQUENCY_MHZ` (src/main/io/vtx_tramp.h:27)
const VTX_TRAMP_MIN_FREQUENCY_MHZ: u16 = 5000;
/// C: `VTX_TRAMP_MAX_FREQUENCY_MHZ` (src/main/io/vtx_tramp.h:28)
const VTX_TRAMP_MAX_FREQUENCY_MHZ: u16 = 5999;

/// C: `VTXDEV_TRAMP` (src/main/drivers/vtx_common.h:55)
const VTXDEV_TRAMP: u8 = 4;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const VTX_STATUS_PIT_MODE: u32 = 1 << 0;
/// C: `VTX_STATUS_LOCKED` (src/main/drivers/vtx_common.h:90)
const VTX_STATUS_LOCKED: u32 = 1 << 1;

/// C: `cmp32` (src/main/common/utils.h:128)
fn cmp32(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `trampStatus_e` (src/main/io/vtx_tramp.c:84-95)
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TrampStatus {
    /// Offline - device hasn't responded yet
    Offline = 0,
    /// Init - fetching current settings from device
    Init,
    /// Online - device is ready and being monitored - freq/power/pitmode
    OnlineMonitorFreqPwrPit,
    /// Online - device is ready and being monitored - temperature
    OnlineMonitorTemp,
    /// Online - device is ready and config has just been updated
    OnlineConfig,
}

/// C: `trampReceiveState_e` (src/main/io/vtx_tramp.c:128-132)
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiveState {
    /// Waiting for a packet len
    WaitLen,
    /// Waiting for a response code
    WaitCode,
    /// Waiting for rest of the packet
    Data,
}

/// Steuert einen Videosender mit dem Protokoll IRC Tramp.
///
/// Alle C-`static`-Variablen des Moduls sind Felder; der Aufrufer besitzt die Struktur.
pub struct Tramp {
    /// C: `trampStatus` (src/main/io/vtx_tramp.c:98)
    status: TrampStatus,
    /// C: `trampRFFreqMin` (src/main/io/vtx_tramp.c:101)
    rf_freq_min: u32,
    /// C: `trampRFFreqMax` (src/main/io/vtx_tramp.c:102)
    rf_freq_max: u32,
    /// C: `trampRFPowerMax` (src/main/io/vtx_tramp.c:103)
    rf_power_max: u32,

    /// C: `trampCurFreq` (src/main/io/vtx_tramp.c:106)
    cur_freq: u32,
    /// C: `trampCurConfPower` (src/main/io/vtx_tramp.c:107)
    cur_conf_power: u16,
    /// C: `trampCurActPower` (src/main/io/vtx_tramp.c:108)
    cur_act_power: u16,
    /// C: `trampCurPitMode` (src/main/io/vtx_tramp.c:109)
    cur_pit_mode: u8,
    /// C: `trampCurTemp` (src/main/io/vtx_tramp.c:110)
    cur_temp: i16,
    /// C: `trampCurControlMode` (src/main/io/vtx_tramp.c:111)
    cur_control_mode: u8,

    /// C: `trampConfFreq` (src/main/io/vtx_tramp.c:114)
    conf_freq: u32,
    /// C: `trampConfPower` (src/main/io/vtx_tramp.c:115)
    conf_power: u16,
    /// C: `trampConfPitMode` (src/main/io/vtx_tramp.c:116)
    conf_pit_mode: u8,

    /// C: `trampLastConfFreq` (src/main/io/vtx_tramp.c:120)
    last_conf_freq: u32,
    /// C: `trampLastConfPower` (src/main/io/vtx_tramp.c:121)
    last_conf_power: u16,
    /// C: `trampLastConfPitMode` (src/main/io/vtx_tramp.c:122)
    last_conf_pit_mode: u8,

    /// C: `trampRetryCount` (src/main/io/vtx_tramp.c:125)
    retry_count: u8,

    /// C: `trampRespBuffer` (src/main/io/vtx_tramp.c:81)
    resp_buf: [u8; 16],
    /// C: `trampReceiveState` (src/main/io/vtx_tramp.c:134)
    receive_state: ReceiveState,
    /// C: `trampReceivePos` (src/main/io/vtx_tramp.c:137)
    receive_pos: usize,

    /// C: `trampLastTimeUs` (src/main/io/vtx_tramp.c:140)
    last_time_us: u32,
}

impl Tramp {
    /// Startwerte wie in C (src/main/io/vtx_tramp.c:98-140).
    pub fn new() -> Self {
        Self {
            status: TrampStatus::Offline,
            rf_freq_min: 0,
            rf_freq_max: 0,
            rf_power_max: 0,
            cur_freq: 0,
            cur_conf_power: 0,
            cur_act_power: 0,
            cur_pit_mode: 0,
            cur_temp: 0,
            cur_control_mode: 0,
            conf_freq: 0,
            conf_power: 0,
            conf_pit_mode: 0,
            last_conf_freq: 0,
            last_conf_power: 0,
            last_conf_pit_mode: 0,
            retry_count: TRAMP_MAX_RETRIES,
            resp_buf: [0; 16],
            receive_state: ReceiveState::WaitLen,
            receive_pos: 0,
            last_time_us: 0,
        }
    }

    /// °C. C: `trampCurTemp` (src/main/io/vtx_tramp.c:110), `vtxTrampGetCurrentTemp` (696)
    pub fn temperature(&self) -> i16 {
        self.cur_temp
    }

    /// mW. C: `trampCurActPower` (src/main/io/vtx_tramp.c:108), `vtxTrampGetCurrentActualPower` (691)
    pub fn actual_power(&self) -> u16 {
        self.cur_act_power
    }

    /// C: `trampStatus` (src/main/io/vtx_tramp.c:98)
    pub fn state(&self) -> u8 {
        self.status as u8
    }

    /// C: `trampRetryCount` (src/main/io/vtx_tramp.c:125)
    pub fn retry_count(&self) -> u8 {
        self.retry_count
    }

    /// C: src/main/io/vtx_tramp.c:143 (`trampChecksum`)
    fn checksum(buf: &[u8; 16]) -> u8 {
        buf[1..14]
            .iter()
            .fold(0u8, |cksum, &b| cksum.wrapping_add(b))
    }

    /// C: src/main/io/vtx_tramp.c:155 (`trampVtxRaceLockEnabled`)
    fn race_lock_enabled(&self) -> bool {
        self.cur_control_mode & TRAMP_CONTROL_RACE_LOCK != 0
    }

    /// C: src/main/io/vtx_tramp.c:161 (`trampSendU16`); der Zweig ohne geöffnete
    /// Schnittstelle entfällt, der Aufrufer übergibt sie immer.
    fn send_u16(&mut self, cmd: u8, param: u16, port: &mut dyn Serial) {
        // C: `memset(trampReqBuffer, 0, ARRAYLEN(trampReqBuffer))` (167)
        let mut req = [0u8; 16];
        req[0] = 0x0F;
        req[1] = cmd;
        req[2] = param as u8;
        req[3] = (param >> 8) as u8;
        let cksum = Self::checksum(&req);
        req[14] = cksum;
        port.write_all(&req);
    }

    /// C: src/main/io/vtx_tramp.c:177 (`trampSendCommand`)
    fn send_command(&mut self, input: &VtxInput, cmd: u8, param: u16, port: &mut dyn Serial) {
        // Is VTX control enabled?
        if !input.control_disabled {
            // Yes, send command
            self.send_u16(cmd, param, port);
        }
    }

    /// C: src/main/io/vtx_tramp.c:187 (`trampHandleResponse`); Code der Antwort oder 0.
    fn handle_response(&mut self) -> u8 {
        let resp = self.resp_buf;
        let resp_code = resp[1];

        match resp_code {
            b'r' => {
                let min_freq = u16::from_le_bytes([resp[2], resp[3]]);
                // Check we're not reading the request (indicated by freq zero)
                if min_freq != 0 {
                    // Got response, update device limits
                    self.rf_freq_min = u32::from(min_freq);
                    self.rf_freq_max = u32::from(u16::from_le_bytes([resp[4], resp[5]]));
                    self.rf_power_max = u32::from(u16::from_le_bytes([resp[6], resp[7]]));
                    return b'r';
                }
            }
            b'v' => {
                let freq = u16::from_le_bytes([resp[2], resp[3]]);
                // Check we're not reading the request (indicated by freq zero)
                if freq != 0 {
                    // Got response, update device status
                    self.cur_freq = u32::from(freq);
                    self.cur_conf_power = u16::from_le_bytes([resp[4], resp[5]]);
                    self.cur_control_mode = resp[6]; // Currently only used for race lock
                    self.cur_pit_mode = resp[7];
                    self.cur_act_power = u16::from_le_bytes([resp[8], resp[9]]);

                    // Init config with current status if not set
                    if self.conf_freq == 0 {
                        self.conf_freq = self.cur_freq;
                    }
                    if self.conf_power == 0 {
                        self.conf_power = self.cur_conf_power;
                    }
                    return b'v';
                }
            }
            b's' => {
                // C: `uint16_t temp = (int16_t)(…)`; auf Zweierkomplement-Rechnern
                // ist das dasselbe Bitmuster wie hier.
                let temp = i16::from_le_bytes([resp[6], resp[7]]);
                // Check we're not reading the request (indicated by temp zero)
                if temp != 0 {
                    // Got response, update device status
                    self.cur_temp = temp;
                    return b's';
                }
            }
            _ => {}
        }

        // Likely reading a request, return zero to indicate not accepted
        0
    }

    /// C: src/main/io/vtx_tramp.c:246 (`trampResetReceiver`)
    fn reset_receiver(&mut self) {
        self.receive_state = ReceiveState::WaitLen;
        self.receive_pos = 0;
    }

    /// C: src/main/io/vtx_tramp.c:253 (`trampReceive`); completed response code or 0.
    ///
    /// Nach einer gültigen Antwort bleibt der Rest der Bytes im Puffer der
    /// Schnittstelle stehen (Vorgabe); C kehrt ebenfalls sofort zurück.
    fn receive(&mut self, port: &mut dyn Serial) -> u8 {
        while let Some(c) = port.read() {
            // C schreibt ohne Grenzenprüfung (`trampRespBuffer[trampReceivePos++] = c`);
            // `receive_pos` bleibt nachweislich unter 16, weil jeder Zustandswechsel
            // über `reset_receiver` ihn zurücksetzt und `Data` bei 16 abschliesst.
            if let Some(slot) = self.resp_buf.get_mut(self.receive_pos) {
                *slot = c;
            }
            self.receive_pos += 1;

            match self.receive_state {
                ReceiveState::WaitLen => {
                    if c == 0x0F {
                        // Found header byte, advance to wait for code
                        self.receive_state = ReceiveState::WaitCode;
                    } else {
                        // Unexpected header, reset state machine
                        self.reset_receiver();
                    }
                }
                ReceiveState::WaitCode => {
                    if c == b'r' || c == b'v' || c == b's' {
                        // Code is for response is one we're interested in, advance to data
                        self.receive_state = ReceiveState::Data;
                    } else {
                        // Unexpected code, reset state machine
                        self.reset_receiver();
                    }
                }
                ReceiveState::Data => {
                    if self.receive_pos == 16 {
                        // Buffer is full, calculate checksum
                        let cksum = Self::checksum(&self.resp_buf);

                        // Reset state machine ready for next response
                        self.reset_receiver();

                        if self.resp_buf[14] == cksum && self.resp_buf[15] == 0 {
                            // Checksum is correct, process response
                            let r = self.handle_response();

                            // Check response valid else keep on reading
                            if r != 0 {
                                return r;
                            }
                        }
                    }
                }
            }
        }

        0
    }

    /// C: src/main/io/vtx_tramp.c:319 (`trampQuery`); prüft im Gegensatz zu
    /// `send_command` nicht BOXVTXCONTROLDISABLE (Vorgabe).
    fn query(&mut self, cmd: u8, port: &mut dyn Serial) {
        // Reset receive buffer and issue command
        self.reset_receiver();
        self.send_u16(cmd, 0, port);
    }
}

impl Default for Tramp {
    fn default() -> Self {
        Self::new()
    }
}

impl VtxDevice for Tramp {
    /// C: src/main/io/vtx_tramp.c:487 (`vtxTrampGetDeviceType`)
    fn kind(&self) -> u8 {
        VTXDEV_TRAMP
    }

    /// C: src/main/io/vtx_tramp.c:493 (`vtxTrampIsReady`); der NULL-Zweig entfällt.
    fn is_ready(&self) -> bool {
        self.status >= TrampStatus::OnlineMonitorFreqPwrPit
    }

    /// C: src/main/io/vtx_tramp.c:326 (`vtxTrampProcess`); DEBUG_SET und CMS entfallen (Vorgabe).
    fn process(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        let now = input.now_us;
        let mut config_update_required = false;

        // Read response from device
        let reply_code = self.receive(port);

        // Act on state; C liest `trampStatus` einmal am Anfang des switch.
        match self.status {
            TrampStatus::Offline => {
                // Offline, check for response
                if reply_code == b'r' {
                    // Device replied to reset? request, enter init
                    self.status = TrampStatus::Init;
                } else if cmp32(now, self.last_time_us) >= TRAMP_MIN_REQUEST_PERIOD_US {
                    // Min request period exceeded, issue another reset?
                    self.query(b'r', port);

                    // Update last time
                    self.last_time_us = now;
                }
            }
            TrampStatus::Init => {
                // Initializing, check for response
                if reply_code == b'v' {
                    // Device replied to freq / power / pit query, enter online
                    self.status = TrampStatus::OnlineMonitorFreqPwrPit;
                } else if cmp32(now, self.last_time_us) >= TRAMP_MIN_REQUEST_PERIOD_US {
                    // Min request period exceeded, issue another query
                    self.query(b'v', port);

                    // Update last time
                    self.last_time_us = now;
                }
            }
            TrampStatus::OnlineMonitorFreqPwrPit => {
                // Note after config a status update request is made, a new status
                // request is made, this request is handled above and should prevent
                // subsiquent config updates if the config is now correct
                if self.retry_count > 0
                    && cmp32(now, self.last_time_us) >= TRAMP_MIN_REQUEST_PERIOD_US
                {
                    // Config retries remain and min request period exceeded, check freq
                    if !self.race_lock_enabled() && self.conf_freq != self.cur_freq {
                        // Freq can be and needs to be updated, issue request
                        // C: `trampConfFreq` (uint32_t) auf `uint16_t param` gekürzt
                        self.send_command(input, b'F', self.conf_freq as u16, port);

                        // Set flag
                        config_update_required = true;
                    } else if !self.race_lock_enabled() && self.conf_power != self.cur_conf_power {
                        // Power can be and needs to be updated, issue request
                        self.send_command(input, b'P', self.conf_power, port);

                        // Set flag
                        config_update_required = true;
                    } else if self.conf_pit_mode != self.cur_pit_mode {
                        // Pit mode needs to be updated, issue request
                        self.send_command(
                            input,
                            b'I',
                            if self.conf_pit_mode != 0 { 0 } else { 1 },
                            port,
                        );

                        // Set flag
                        config_update_required = true;
                    }

                    if config_update_required {
                        // Update required, decrement retry count
                        self.retry_count = self.retry_count.wrapping_sub(1);

                        // Update last time
                        self.last_time_us = now;

                        // Advance state
                        self.status = TrampStatus::OnlineConfig;
                    } else {
                        // No update required, reset retry count
                        self.retry_count = TRAMP_MAX_RETRIES;
                    }
                }

                /* Was a config update made? */
                if !config_update_required {
                    /* No, look to continue monitoring */
                    if cmp32(now, self.last_time_us) >= TRAMP_STATUS_REQUEST_PERIOD_US {
                        // Request period exceeded, issue freq/power/pit query
                        self.query(b'v', port);

                        // Update last time
                        self.last_time_us = now;
                    } else if reply_code == b'v' {
                        // Got reply, issue temp query
                        self.query(b's', port);

                        // Wait for reply
                        self.status = TrampStatus::OnlineMonitorTemp;

                        // Update last time
                        self.last_time_us = now;
                    }
                }
            }
            TrampStatus::OnlineMonitorTemp => {
                // Check request time
                if reply_code == b's' {
                    // Got reply, return to request freq/power/pit
                    // C-Fund: Entgegen dem Kommentar weist C hier den eigenen
                    // Zustand zu (src/main/io/vtx_tramp.c:436), nicht
                    // TRAMP_STATUS_ONLINE_MONITOR_FREQPWRPIT; exakt nachgebildet.
                    self.status = TrampStatus::OnlineMonitorTemp;
                } else if cmp32(now, self.last_time_us) >= TRAMP_MIN_REQUEST_PERIOD_US {
                    // Timed out after min request period, return to request freq/power/pit query
                    self.status = TrampStatus::OnlineMonitorFreqPwrPit;
                }
            }
            TrampStatus::OnlineConfig => {
                // Param should now be set, check time
                if cmp32(now, self.last_time_us) >= TRAMP_MIN_REQUEST_PERIOD_US {
                    // Min request period exceeded, re-query
                    self.query(b'v', port);

                    // Advance state
                    self.status = TrampStatus::OnlineMonitorFreqPwrPit;

                    // Update last time
                    self.last_time_us = now;
                }
            }
        }
    }

    /// C: src/main/io/vtx_tramp.c:498 (`vtxTrampSetBandAndChannel`)
    fn set_band_and_channel(&mut self, _table: &VtxTable, _band: u8, _channel: u8) {
        // tramp does not support band/channel mode, only frequency
    }

    /// C: src/main/io/vtx_tramp.c:506 (`vtxTrampSetPowerByIndex`)
    fn set_power_by_index(&mut self, table: &VtxTable, index: u8) {
        // Lookup power level value (C: `vtxCommonLookupPowerValue`)
        if let Some(power_value) = table.power_value(index) {
            // Value found, apply
            self.conf_power = power_value;
            if self.conf_power != self.last_conf_power {
                // Requested power changed, reset retry count
                self.retry_count = TRAMP_MAX_RETRIES;
                self.last_conf_power = self.conf_power;
            }
        }
    }

    /// C: src/main/io/vtx_tramp.c:522 (`vtxTrampSetPitMode`)
    fn set_pit_mode(&mut self, onoff: u8) {
        self.conf_pit_mode = onoff;
        if self.conf_pit_mode != self.last_conf_pit_mode {
            // Requested pitmode changed, reset retry count
            self.retry_count = TRAMP_MAX_RETRIES;
            self.last_conf_pit_mode = self.conf_pit_mode;
        }
    }

    /// C: src/main/io/vtx_tramp.c:534 (`vtxTrampSetFreq`)
    fn set_frequency(&mut self, freq: u16) {
        // Check frequency valid
        let freq_valid = if self.rf_freq_min != 0 && self.rf_freq_max != 0 {
            u32::from(freq) >= self.rf_freq_min && u32::from(freq) <= self.rf_freq_max
        } else {
            (VTX_TRAMP_MIN_FREQUENCY_MHZ..=VTX_TRAMP_MAX_FREQUENCY_MHZ).contains(&freq)
        };

        // Is frequency valid?
        if freq_valid {
            // Yes, set freq
            self.conf_freq = u32::from(freq);
            if self.conf_freq != self.last_conf_freq {
                // Requested freq changed, reset retry count
                self.retry_count = TRAMP_MAX_RETRIES;
                self.last_conf_freq = self.conf_freq;
            }
        }
    }

    /// C: src/main/io/vtx_tramp.c:559 (`vtxTrampGetBandAndChannel`)
    fn band_and_channel(&self, _table: &VtxTable) -> Option<(u8, u8)> {
        if !self.is_ready() {
            return None;
        }

        // tramp does not support band and channel
        Some((0, 0))
    }

    /// C: src/main/io/vtx_tramp.c:571 (`vtxTrampGetPowerIndex`)
    fn power_index(&self, table: &VtxTable) -> Option<u8> {
        if !self.is_ready() {
            return None;
        }

        // Special case, power not set
        if self.conf_power == 0 {
            return Some(0);
        }

        // Lookup value in table
        for (i, &value) in table.power_values().iter().enumerate() {
            // Find value that matches current configured power level
            if self.conf_power == value {
                // Value found, return index
                return Some((i + 1) as u8);
            }
        }

        // Value not found in table
        None
    }

    /// C: src/main/io/vtx_tramp.c:597 (`vtxTrampGetFreq`); C kürzt `trampCurFreq`
    /// (uint32_t) auf `uint16_t`.
    fn frequency(&self, _table: &VtxTable) -> Option<u16> {
        if !self.is_ready() {
            return None;
        }

        Some(self.cur_freq as u16)
    }

    /// C: src/main/io/vtx_tramp.c:607 (`vtxTrampGetStatus`)
    fn status(&self) -> Option<u32> {
        if !self.is_ready() {
            return None;
        }

        // Mirror configued pit mode state rather than use current pitmode as we
        // should, otherwise the logic in vtxProcessPitMode may not get us to the
        // correct state if pitmode is toggled quickly
        let mut status = if self.conf_pit_mode != 0 {
            VTX_STATUS_PIT_MODE
        } else {
            0
        };

        // Check VTX is not locked
        if self.cur_control_mode & TRAMP_CONTROL_RACE_LOCK != 0 {
            status |= VTX_STATUS_LOCKED;
        }

        Some(status)
    }

    /// C: src/main/io/vtx_tramp.c:624 (`vtxTrampGetPowerLevels`)
    fn power_levels(&self, _levels: &mut [u16; 8], _powers: &mut [u16; 8]) -> u8 {
        0
    }
}
