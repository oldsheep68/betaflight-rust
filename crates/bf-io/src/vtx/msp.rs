// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/vtx_msp.c

//! Videosender, der über MSP angebunden ist, etwa HDZero und Walksnail.
//!
//! Entfallene Zweige (Vorgabe): `DEBUG_SET` (damit auch `packetCounter`), CMS,
//! die Port-Wahl (`mspVtxPort`, `vtxMspInit`) und der Deskriptor-Vergleich in
//! `setMspVtxDeviceStatusReady`; der Aufrufer reicht den Port durch und
//! entscheidet, wann der Sender bereit ist. `USE_MSP_OVER_TELEMETRY` ist im
//! Vergleichsbuild nicht definiert, der Telemetrie-Zweig entfällt damit.

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::VtxSettingsConfig;
use bf_hal_api::serial::Serial;
use bf_msp::encoder::{encode, MspResult};
use bf_msp::parser::Version;

use super::table::VtxTable;
use super::{VtxDevice, VtxInput};

/// C: `VTXDEV_MSP` (src/main/drivers/vtx_common.h:56)
const VTXDEV_MSP: u8 = 5;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const VTX_STATUS_PIT_MODE: u32 = 1 << 0;
/// C: `MSP_VTX_CONFIG` (src/main/msp/msp_protocol.h:156)
const MSP_VTX_CONFIG: u16 = 88;
/// C: `MSP_VTX_REQUEST_PERIOD_US` (src/main/io/vtx_msp.c:80)
const MSP_VTX_REQUEST_PERIOD_US: i32 = 200 * 1000; // 200ms

/// C: `CRSF_SYNC_BYTE` (src/main/rx/crsf_protocol.h:39)
const CRSF_SYNC_BYTE: u8 = 0xC8;
/// C: `CRSF_FRAMETYPE_MSP_RESP` (src/main/rx/crsf_protocol.h:73)
const CRSF_FRAMETYPE_MSP_RESP: u8 = 0x7B;
/// C: `CRSF_ADDRESS_FLIGHT_CONTROLLER` (src/main/rx/crsf_protocol.h:150)
const CRSF_ADDRESS_FLIGHT_CONTROLLER: u8 = 0xC8;
/// C: `CRSF_ADDRESS_CRSF_RECEIVER` (src/main/rx/crsf_protocol.h:154)
const CRSF_ADDRESS_CRSF_RECEIVER: u8 = 0xEC;
/// C: `CRSF_FRAME_LENGTH_TYPE_CRC` (src/main/rx/crsf_protocol.h:128)
const CRSF_FRAME_LENGTH_TYPE_CRC: u8 = 2;
/// C: `CRSF_FRAME_LENGTH_EXT_TYPE_CRC` (src/main/rx/crsf_protocol.h:129)
const CRSF_FRAME_LENGTH_EXT_TYPE_CRC: u8 = 4;

/// Rahmenlänge nach C: `CRSF_FRAME_LENGTH_EXT_TYPE_CRC + CRSF_FRAME_LENGTH_TYPE_CRC
/// + fullMspFrameSize` = 4 + 2 + (15 + 6 + 1) = 28 (src/main/io/vtx_msp.c:163)
const CRSF_FRAME_SIZE: usize =
    (CRSF_FRAME_LENGTH_EXT_TYPE_CRC + CRSF_FRAME_LENGTH_TYPE_CRC + 15 + 6 + 1) as usize;
const _: () = assert!(CRSF_FRAME_SIZE == 28);

/// C: `cmp32` (src/main/common/utils.h:128)
fn cmp32(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `mspVtxStatus_e` (src/main/io/vtx_msp.h:27)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Offline - device hasn't responded yet
    Offline = 0,
    Ready = 1,
}

/// Nutzdaten von MSP_VTX_CONFIG. C: prepareMspFrame (src/main/io/vtx_msp.c:123)
///
/// `low_power` ist `isLowPowerDisarmed()` (src/main/io/vtx_msp.c:103), `pit_mode`
/// der gemerkte Wunsch (`mspConfPitMode`), `ready` der Status `mspVtxStatus`.
/// Band, Kanal, Leistung, Frequenzen und `lowPowerDisarm` kommen wie in C aus
/// den aktuellen Einstellungen, nicht aus den gemerkten Gerätewerten.
pub fn config_frame(
    cfg: &VtxSettingsConfig,
    table: &VtxTable,
    low_power: bool,
    pit_mode: u8,
    ready: bool,
) -> [u8; 15] {
    let mut frame = [0u8; 15];
    frame[0] = VTXDEV_MSP;
    frame[1] = cfg.band;
    frame[2] = cfg.channel;
    frame[3] = if low_power { 1 } else { cfg.power }; // index based
    frame[4] = pit_mode;
    frame[5] = cfg.freq as u8;
    frame[6] = (cfg.freq >> 8) as u8;
    frame[7] = u8::from(ready);
    frame[8] = cfg.lowPowerDisarm;
    frame[9] = cfg.pitModeFreq as u8;
    frame[10] = (cfg.pitModeFreq >> 8) as u8;
    // USE_VTX_TABLE ist definiert; ohne sie stünden hier vier Nullen.
    frame[11] = 1;
    frame[12] = table.band_count();
    frame[13] = table.channel_count();
    frame[14] = table.power_level_count();
    frame
}

/// Rahmen für einen CRSF-Empfänger, der MSP weiterleitet. C: mspCrsfPush
/// (src/main/io/vtx_msp.c:149)
///
/// Die Länge folgt aus C: 15 Nutzdaten + 6 MSP-Kopf + 1 MSP-Prüfsumme ergeben
/// `fullMspFrameSize` 22, dazu 5 Bytes CRSF-Kopf (Sync, Länge, Typ, Empfänger,
/// Absender) und die CRSF-Prüfsumme. C rechnet
/// `CRSF_FRAME_LENGTH_EXT_TYPE_CRC + CRSF_FRAME_LENGTH_TYPE_CRC + fullMspFrameSize`
/// = 4 + 2 + 22 = 28, das ist die Größe des Rückgabetyps.
pub fn crsf_frame(command: u8, payload: &[u8; 15]) -> [u8; 28] {
    let command = u16::from(command);
    let size = payload.len() as u16;
    // C: `uint8_t mspHeader[6] = {0x50, 0, …}` (MSP V2 over CRSF header)
    let header = [
        0x50,
        0,
        command as u8,
        (command >> 8) as u8,
        size as u8,
        (size >> 8) as u8,
    ];
    // C: erstes Zeichen ist nicht prüfsummiert (`crc8_dvb_s2_update(0, &mspHeader[1], 5)`)
    let mut checksum = crc8_dvb_s2_update(0, &header[1..]);
    checksum = crc8_dvb_s2_update(checksum, payload);

    // C: `fullMspFrameSize = mspFrameSize + sizeof(mspHeader) + 1`
    let full_msp_frame_size = size as u8 + 6 + 1;
    let mut frame = [0u8; 28];
    frame[0] = CRSF_SYNC_BYTE;
    // C: Größe des CRSF-Rahmens, alles außer Sync und Länge selbst
    frame[1] = full_msp_frame_size + CRSF_FRAME_LENGTH_EXT_TYPE_CRC;
    frame[2] = CRSF_FRAMETYPE_MSP_RESP;
    frame[3] = CRSF_ADDRESS_CRSF_RECEIVER;
    frame[4] = CRSF_ADDRESS_FLIGHT_CONTROLLER;
    frame[5..11].copy_from_slice(&header);
    frame[11..26].copy_from_slice(payload);
    frame[26] = checksum;
    // C: `crc8_dvb_s2_sbuf_append(dst, &crsfFrame[2])`; die CRSF-Prüfsumme läuft
    // über Typ, Adressen, MSP-Kopf, Nutzdaten und MSP-Prüfsumme.
    let crc = crc8_dvb_s2_update(0, &frame[2..27]);
    frame[27] = crc;
    frame
}

/// Steuert einen Videosender, der über MSP angebunden ist.
///
/// Alle C-`static`-Variablen des Moduls sind Felder; der Aufrufer besitzt die
/// Struktur. Die Leistungsstufen hält das Gerät als Kopie, weil die
/// Trait-Methode `power_levels` die Tabelle nicht übergeben bekommt (C liest
/// dort die Tabellen-Globals); die Kopie wird bei jeder Gelegenheit mit
/// Tabelle aufgefrischt.
pub struct MspVtx {
    /// C: `mspConfFreq` (src/main/io/vtx_msp.c:63)
    conf_freq: u16,
    /// C: `mspConfBand` (src/main/io/vtx_msp.c:64)
    conf_band: u8,
    /// C: `mspConfChannel` (src/main/io/vtx_msp.c:65)
    conf_channel: u8,
    /// C: `mspConfPower` (src/main/io/vtx_msp.c:66)
    conf_power: u16,
    /// C: `mspConfPitMode` (src/main/io/vtx_msp.c:67)
    conf_pit_mode: u8,
    /// C: `mspVtxConfigChanged` (src/main/io/vtx_msp.c:68)
    config_changed: bool,
    /// C: `mspVtxLastTimeUs` (src/main/io/vtx_msp.c:69)
    last_time_us: u32,
    /// C: `prevLowPowerDisarmedState` (src/main/io/vtx_msp.c:70)
    prev_low_power_disarmed_state: bool,
    /// C: `mspVtxStatus` (src/main/io/vtx_msp.c:77)
    status: Status,
    /// C: `isCrsfPort(port)` (src/main/io/vtx_msp.c:98); den Port kennt der Aufrufer
    crsf: bool,
    /// Aktuelle Einstellungen. C: `vtxSettingsConfig()` in `prepareMspFrame`
    /// (src/main/io/vtx_msp.c:123) und `isLowPowerDisarmed` (103)
    cfg: VtxSettingsConfig,
    /// C: `isLowPowerDisarmed()` (src/main/io/vtx_msp.c:103), vom Aufrufer gerechnet
    low_power: bool,
    /// Kopie der Gerätewerte der Leistungsstufen. C: `vtxTablePowerValues`
    /// (src/main/drivers/vtx_table.c), das `vtxTableInit` beim Start füllt
    power_values: [u16; 8],
    /// C: `vtxTablePowerLevels` (src/main/drivers/vtx_table.c)
    power_level_count: u8,
}

impl MspVtx {
    /// Startwerte wie in C (src/main/io/vtx_msp.c:63-77).
    /// `crsf`: Der Port gehört einem CRSF-Empfänger. C: `isCrsfPort`
    pub fn new(crsf: bool) -> Self {
        Self {
            conf_freq: 0,
            conf_band: 0,
            conf_channel: 0,
            conf_power: 0,
            conf_pit_mode: 0,
            config_changed: false,
            last_time_us: 0,
            prev_low_power_disarmed_state: false,
            status: Status::Offline,
            crsf,
            cfg: VtxSettingsConfig {
                band: 0,
                channel: 0,
                power: 0,
                _pad3: [0],
                freq: 0,
                pitModeFreq: 0,
                lowPowerDisarm: 0,
                softserialAlt: 0,
                vtx_type: 0,
                vtx_uart: 0,
            },
            low_power: false,
            power_values: [0; 8],
            power_level_count: 0,
        }
    }

    /// Vor jedem `process`: aktuelle Einstellungen und `control::low_power_disarmed`.
    /// C: `vtxSettingsConfig()` und `isLowPowerDisarmed()` (src/main/io/vtx_msp.c:103)
    pub fn set_input(&mut self, cfg: &VtxSettingsConfig, low_power: bool) {
        self.cfg = *cfg;
        self.low_power = low_power;
    }

    /// Der Videosender hat geantwortet; gilt nur mit gefüllter Tabelle.
    /// C: setMspVtxDeviceStatusReady (src/main/io/vtx_msp.c:110); den
    /// Deskriptor-Vergleich prüft der Aufrufer.
    pub fn set_ready(&mut self, table: &VtxTable) {
        if self.status != Status::Ready
            && table.band_count() != 0
            && table.channel_count() != 0
            && table.power_level_count() != 0
        {
            self.status = Status::Ready;
        }
        self.refresh_power_values(table);
    }

    /// Leistungsstufen aus der Tabelle in die eigene Kopie übernehmen.
    /// C liest in `vtxMspGetPowerLevels` die Globals, die `vtxTableInit`
    /// beim Start aus der Konfiguration füllt.
    fn refresh_power_values(&mut self, table: &VtxTable) {
        self.power_level_count = table.power_level_count();
        for (i, &value) in table.power_values().iter().enumerate() {
            if let Some(slot) = self.power_values.get_mut(i) {
                *slot = value;
            }
        }
    }
}

impl VtxDevice for MspVtx {
    /// C: src/main/io/vtx_msp.c:246 (`vtxMspGetDeviceType`)
    fn kind(&self) -> u8 {
        VTXDEV_MSP
    }

    /// C: src/main/io/vtx_msp.c:252 (`vtxMspIsReady`); der NULL-Zweig entfällt.
    fn is_ready(&self) -> bool {
        self.status == Status::Ready
    }

    /// C: src/main/io/vtx_msp.c:192 (`vtxMspProcess`); DEBUG_SET und CMS entfallen
    /// (Vorgabe). Den `default:`-Zweig für unbekannte Statuswerte kann das Enum
    /// nicht ausdrücken.
    fn process(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        self.refresh_power_values(input.table);

        match self.status {
            Status::Offline => {
                // wait for MSP communication from the VTX
            }
            Status::Ready => {
                if self.low_power != self.prev_low_power_disarmed_state {
                    self.config_changed = true;
                    self.prev_low_power_disarmed_state = self.low_power;
                }

                // send an update if stuff has changed with 200ms period
                if self.config_changed
                    && cmp32(input.now_us, self.last_time_us) >= MSP_VTX_REQUEST_PERIOD_US
                {
                    let frame = config_frame(
                        &self.cfg,
                        input.table,
                        self.low_power,
                        self.conf_pit_mode,
                        true,
                    );

                    if self.crsf {
                        port.write_all(&crsf_frame(MSP_VTX_CONFIG as u8, &frame));
                    } else {
                        // C: mspSerialPush(port, MSP_VTX_CONFIG, frame, sizeof(frame),
                        // MSP_DIRECTION_REPLY, MSP_V2_NATIVE) (src/main/io/vtx_msp.c:220);
                        // `result` 0 (NO_REPLY) ergibt die Richtung `>`, `flags` ist 0.
                        let encoded = encode(
                            Version::V2Native,
                            MSP_VTX_CONFIG,
                            0,
                            MspResult::NoReply,
                            false,
                            &frame,
                        );
                        port.write_all(encoded.header());
                        port.write_all(&frame);
                        port.write_all(encoded.trailer());
                    }
                    self.last_time_us = input.now_us;
                    self.config_changed = false;
                }
            }
        }
    }

    /// C: src/main/io/vtx_msp.c:257 (`vtxMspSetBandAndChannel`)
    fn set_band_and_channel(&mut self, table: &VtxTable, band: u8, channel: u8) {
        self.refresh_power_values(table);
        if band != self.conf_band || channel != self.conf_channel {
            self.config_changed = true;
        }
        self.conf_band = band;
        self.conf_channel = channel;
    }

    /// C: src/main/io/vtx_msp.c:267 (`vtxMspSetPowerByIndex`)
    fn set_power_by_index(&mut self, table: &VtxTable, index: u8) {
        self.refresh_power_values(table);
        // C: `vtxCommonLookupPowerValue` (src/main/drivers/vtx_common.c:167)
        if let Some(power_value) = table.power_value(index) {
            if power_value != self.conf_power {
                self.config_changed = true;
            }
            self.conf_power = power_value;
        }
    }

    /// C: src/main/io/vtx_msp.c:279 (`vtxMspSetPitMode`)
    fn set_pit_mode(&mut self, onoff: u8) {
        if onoff != self.conf_pit_mode {
            self.config_changed = true;
        }
        self.conf_pit_mode = onoff;
    }

    /// C: src/main/io/vtx_msp.c:288 (`vtxMspSetFreq`)
    fn set_frequency(&mut self, freq: u16) {
        if freq != self.conf_freq {
            self.config_changed = true;
        }
        self.conf_freq = freq;
    }

    /// C: src/main/io/vtx_msp.c:297 (`vtxMspGetBandAndChannel`)
    fn band_and_channel(&self, _table: &VtxTable) -> Option<(u8, u8)> {
        if !self.is_ready() {
            return None;
        }
        Some((self.conf_band, self.conf_channel))
    }

    /// C: src/main/io/vtx_msp.c:308 (`vtxMspGetPowerIndex`)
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

    /// C: src/main/io/vtx_msp.c:334 (`vtxMspGetFreq`); die Frequenz kommt aus Band
    /// und Kanal (`vtxCommonLookupFrequency`), nicht aus `set_frequency`.
    fn frequency(&self, table: &VtxTable) -> Option<u16> {
        if !self.is_ready() {
            return None;
        }
        Some(table.frequency(self.conf_band, self.conf_channel))
    }

    /// C: src/main/io/vtx_msp.c:344 (`vtxMspGetStatus`)
    fn status(&self) -> Option<u32> {
        if !self.is_ready() {
            return None;
        }
        // C-COMPAT: meldet den gewünschten Pit-Modus (`mspConfPitMode`), nicht den
        // bestätigten; C begründet das mit der Logik in `vtxProcessPitMode`, die
        // bei schnellem Umschalten sonst nicht in den richtigen Zustand käme.
        Some(if self.conf_pit_mode != 0 {
            VTX_STATUS_PIT_MODE
        } else {
            0
        })
    }

    /// C: src/main/io/vtx_msp.c:358 (`vtxMspGetPowerLevels`); liest die eigene
    /// Kopie der Tabelle (siehe [`MspVtx`]).
    fn power_levels(&self, levels: &mut [u16; 8], powers: &mut [u16; 8]) -> u8 {
        if !self.is_ready() {
            return 0;
        }

        for i in 0..usize::from(self.power_level_count) {
            let (Some(&level), Some(level_out), Some(power_out)) = (
                self.power_values.get(i),
                levels.get_mut(i),
                powers.get_mut(i),
            ) else {
                // C liest bei mehr Stufen als VTX_TABLE_MAX_POWER_LEVELS (8)
                // außerhalb der Felder; hier endet es an der Feldgrenze.
                break;
            };
            *level_out = level;
            // C: `(uint16_t)powf(10.0f, levels[i] / 10.0f)`; zu große Werte sättigt
            // Rust mit `as u16` (in C undefiniert, Vorgabe).
            *power_out = libm::powf(10.0, f32::from(level) / 10.0) as u16;
        }

        self.power_level_count
    }
}
