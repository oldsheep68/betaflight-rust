// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c,
// src/main/rx/expresslrs_telemetry.c
//! Empfangene Pakete verarbeiten: Prüfsumme prüfen und je nach Art Kanäle,
//! MSP-Stücke, Kopplung oder den Abgleich mit dem Sender übernehmen.

use bf_common::filter::MeanAccumulator;

use crate::base::{self, RATES};
use crate::{Connection, Hardware, Link, TimerLock, Version, PACKET, REQUEST};

/// C: `ELRS_RC_DATA_PACKET`
const PACKET_RC: u8 = 0;
/// C: `ELRS_MSP_DATA_PACKET`
const PACKET_MSP: u8 = 1;
/// C: `ELRS_SYNC_PACKET`
const PACKET_SYNC: u8 = 2;

/// C: `PACKET_HANDLING_TO_TOCK_ISR_DELAY_US`
const TO_TOCK_DELAY_US: u32 = 250;
/// C: `ELRS_MODE_CYCLE_MULTIPLIER_SLOW`
const CYCLE_SLOW: u8 = 10;
/// C: `ELRS_MODELMATCH_MASK`
const MODELMATCH_MASK: u8 = 0x3F;
/// C: `TLM_RATIO_NO_TLM`
const TLM_RATIO_NO_TLM: u8 = 1;
/// C: `ELRS_MSP_BIND`
const MSP_BIND: u8 = 0x09;
/// C: `ELRS_MSP_MODEL_ID`
const MSP_MODEL_ID: u8 = 0x0A;
/// C: `ELRS_MSP_SET_RX_CONFIG`
const MSP_SET_RX_CONFIG: u8 = 45;
/// C: `ELRS_MSP_COMMAND_INDEX`
const MSP_COMMAND_INDEX: usize = 7;
/// C: `ELRS_MSP_PACKET_OFFSET`
const MSP_PACKET_OFFSET: usize = 5;
/// C: `CRSF_FRAMETYPE_DEVICE_PING`
const FRAMETYPE_DEVICE_PING: u8 = 0x28;
/// C: `CRSF_FRAMETYPE_MSP_REQ`
const FRAMETYPE_MSP_REQ: u8 = 0x7A;
/// C: `CRSF_FRAMETYPE_MSP_WRITE`
const FRAMETYPE_MSP_WRITE: u8 = 0x7C;

impl<H: Hardware> Link<H> {
    /// `time_us`: Zeitpunkt des Interrupts. `true`: gültig. Setzt auch `received`.
    ///
    /// C: src/main/rx/expresslrs.c:863 (`processRFPacket`)
    ///
    /// Die Diagnosewerte (`resyncTrigger` und folgende, `lastRcPacketMs`) entfallen;
    /// `freqOffset` ist beim SX1280 immer 0, die Frequenzkorrektur entfällt.
    pub fn packet(&mut self, packet: &[u8; PACKET], time_us: u32) -> bool {
        if !self.valid(packet) {
            // C: `expressLrsSetRfPacketStatus(RX_SPI_RECEIVED_NONE)`
            self.received = false;
            return false;
        }
        // C: src/main/rx/expresslrs.c:126 (`phaseLockEprEvent`, EPR_EXTERNAL)
        self.phase.external = Some(time_us.wrapping_add(TO_TOCK_DELAY_US));

        let time_ms = self.hw.millis();
        self.last_valid_ms = time_ms;

        let mut should_start_timer = false;
        match packet[0] & 0x03 {
            PACKET_RC => self.process_rc(packet),
            PACKET_MSP => self.process_msp(packet),
            PACKET_SYNC => {
                should_start_timer = self.process_sync(packet, time_ms) && !self.binding;
            }
            // Auch Art 3 hat `last_valid_ms` und `phase.external` schon gesetzt.
            _ => {
                self.received = false;
                return false;
            }
        }

        // Store the LQ/RSSI/Antenna, erst nach der Paketart.
        let (rssi, snr) = self.hw.stats();
        self.rssi = rssi;
        self.snr = snr;
        self.snr_mean.add(snr);
        // Received a packet, that's the definition of LQ
        self.quality.increase();
        // Extend sync duration since we've received a packet at this rate
        // but do not extend it indefinitely
        self.cycle_multiplier = CYCLE_SLOW;

        if should_start_timer {
            // The caller MUST call hwTimer.resume(), siehe `tentativeConnection`.
            let r = self.timer.start();
            self.hw.timer_start(r);
        }

        self.received = true;
        true
    }

    /// C: src/main/rx/expresslrs.c:876 (`processRFPacket`, Zweig `ELRS_RC_DATA_PACKET`)
    ///
    /// Must be fully connected to process RC packets, prevents processing RC
    /// during sync, where packets can be received before connection.
    fn process_rc(&mut self, packet: &[u8; PACKET]) {
        if self.connection != Connection::Connected || !self.model_match {
            return;
        }
        // Die Bestätigung ist Bit 6 von Byte 6 (`rc.switches & (1 << 6)`).
        let confirm = (packet[6] & 0x40) != 0;
        if !self.hybrid {
            self.wide_index = base::wide_switch(self.nonce);
            // In ELRS V3 WIDE mode the confirm bit is only in every packet in 1:2 or 1:4 TLM ratio.
            // In ELRS V4 the confirm bit is in every RC_DATA packet.
            let telem_in_every_packet = match self.version {
                Version::V3 => self.tlm_denom > 1 && self.tlm_denom < 8,
                Version::V4 => true,
            };
            if telem_in_every_packet || self.wide_index == 7 {
                self.sender.confirm(confirm);
            }
        } else {
            self.sender.confirm(confirm);
        }
        // stick data handling is done in expressLrsSetRcDataFromPayload
        self.payload = self.stored_packet(packet);
    }

    /// Das Paket so, wie `validatePacketCrcStd` es im Puffer hinterlässt und
    /// `processRFPacket` kopiert: Byte 0 trägt statt der hohen Prüfsummenbits die
    /// Paketart und bei Version 3 im Wide-Modus den FHSS-Slot. Wie in
    /// [`Link::valid`], nur dass C den Puffer dabei verändert.
    ///
    /// C: src/main/rx/expresslrs.c:843 (`validatePacketCrcStd`)
    fn stored_packet(&self, packet: &[u8; PACKET]) -> [u8; PACKET] {
        let packet_type = packet[0] & 0x03;
        let crc_high = match self.version {
            Version::V3 => {
                // For smHybrid the CRC only has the packet type in byte 0
                // For smWide the FHSS slot is added to the CRC in byte 0 on PACKET_TYPE_RCDATAs
                if packet_type == PACKET_RC && !self.hybrid {
                    let hop = RATES.get(self.rate).map_or(1, |r| r.hop);
                    // `hop` ist nie 0 (siehe RATES).
                    (self.nonce % hop).wrapping_add(1)
                } else {
                    0
                }
            }
            Version::V4 => 0,
        };
        let mut stored = *packet;
        stored[0] = packet_type | (crc_high << 2);
        stored
    }

    /// C: src/main/rx/expresslrs.c:732 (`processRFMspPacket`)
    fn process_msp(&mut self, packet: &[u8; PACKET]) {
        // Byte 1: bei Version 3 die Stücknummer, bei Version 4 nur die unteren 7 Bits.
        let package_index = match self.version {
            Version::V3 => packet[1],
            Version::V4 => packet[1] & 0x7F,
        };
        let payload = [packet[2], packet[3], packet[4], packet[5], packet[6]];

        // Always examine MSP packets for bind information if in bind mode
        // [1] is the package index, first packet of the MSP
        if self.binding && package_index == 1 && payload[0] == MSP_BIND {
            self.unpack_bind(packet);
            return;
        }

        // Must be fully connected to process MSP, prevents processing MSP
        // during sync, where packets can be received before connection
        if self.connection != Connection::Connected {
            return;
        }

        let confirm_before = self.msp.confirm;
        self.msp.receive(package_index, &payload);
        // If the confirm value flipped, then send a linkstats next to send the
        // new confirm bit. Bei Version 4 steht die Bestätigung in jedem
        // Telemetriepaket, der Wechsel entfällt dort.
        if self.version == Version::V3 && confirm_before != self.msp.confirm {
            self.next_is_link = true;
        }

        if self.msp.finished {
            if self.msp.data[MSP_COMMAND_INDEX] == MSP_SET_RX_CONFIG
                && self.msp.data[MSP_COMMAND_INDEX + 1] == MSP_MODEL_ID
            {
                // UpdateModelMatch
                let model = self.msp.data[MSP_COMMAND_INDEX + 2];
                if self.cfg.modelId != model {
                    self.cfg.modelId = model;
                    self.config_changed = true;
                    self.connection = Connection::Pending;
                }
            } else if self.model_match {
                self.process_msp_message();
            }
            self.msp.unlock();
        }
    }

    /// C: src/main/rx/expresslrs.c:713 (`unpackBindPacket`)
    ///
    /// Binding over MSP only contains 4 bytes due to packet size limitations,
    /// clear out any leading bytes. Die Kennung steht in Byte 3 bis 6 des Pakets.
    fn unpack_bind(&mut self, packet: &[u8; PACKET]) {
        self.cfg.UID = [0, 0, packet[3], packet[4], packet[5], packet[6]];
        self.uid = self.cfg.UID;
        self.binding = false;
        self.update_crc_init();
        // after initialize as it sets it to false
        self.config_changed = true;
    }

    /// C: src/main/rx/expresslrs_telemetry.c:300 (`processMspPacket`)
    ///
    /// In C entsteht die Antwort im Interrupt; hier bereitet die Hauptschleife
    /// sie vor (T-1672). Die Nachricht liegt fertig in `msp.data`.
    fn process_msp_message(&mut self) {
        match self.msp.data[2] {
            FRAMETYPE_DEVICE_PING => self.ping = true,
            FRAMETYPE_MSP_REQ | FRAMETYPE_MSP_WRITE => {
                // C: `bufferCrsfMspFrame(&packet[ELRS_MSP_PACKET_OFFSET], CRSF_FRAME_RX_MSP_FRAME_SIZE)`
                if let Some(frame) = self
                    .msp
                    .data
                    .get(MSP_PACKET_OFFSET..MSP_PACKET_OFFSET + REQUEST)
                {
                    let mut request = [0u8; REQUEST];
                    request.copy_from_slice(frame);
                    self.request = Some(request);
                }
            }
            _ => {}
        }
    }

    /// C: src/main/rx/expresslrs.c:774 (`processRFSyncPacket`)
    ///
    /// Liefert `true`, wenn der Aufrufer den Timer danach starten muss.
    /// `domainIsTeam24` ist beim SX1280 immer wahr, es gilt die 2,4-GHz-Tabelle.
    fn process_sync(&mut self, packet: &[u8; PACKET], time_ms: u32) -> bool {
        // Feldgrenzen je Version, C: `elrsOtaPacket_t` in expresslrs_common.h.
        // Version 3: Byte 3 ist switchEncMode | newTlmRatio << 1 | rateIndex << 4,
        // Bytes 4 bis 6 die Kennung 3, 4, 5. Version 4: Byte 3 die Betriebsart,
        // Byte 4 switchEncMode | newTlmRatio << 1, Bytes 5 und 6 die Kennung 4, 5.
        let (fhss_index, nonce, rate_value, switch_enc_mode, new_tlm_ratio, uid3, uid4, uid5) =
            match self.version {
                Version::V3 => (
                    packet[1],
                    packet[2],
                    packet[3] >> 4,
                    packet[3] & 0x01,
                    (packet[3] >> 1) & 0x07,
                    packet[4],
                    packet[5],
                    packet[6],
                ),
                Version::V4 => (
                    packet[1],
                    packet[2],
                    packet[3],
                    packet[4] & 0x01,
                    (packet[4] >> 1) & 0x07,
                    0,
                    packet[5],
                    packet[6],
                ),
            };

        // Verify the first two of three bytes of the binding ID, which should always match
        if (self.version == Version::V3 && uid3 != self.uid[3]) || uid4 != self.uid[4] {
            return false;
        }
        // The third byte will be XORed with inverse of the ModelId if ModelMatch is on
        // Only require the first 18 bits of the UID to match to establish a connection
        // but the last 6 bits must modelmatch before sending any data to the FC
        if (uid5 & !MODELMATCH_MASK) != (self.uid[5] & !MODELMATCH_MASK) {
            return false;
        }

        self.last_sync_ms = time_ms;

        // Will change the packet air rate in loop() if this changes
        self.next_rate = base::rate_from_sync(self.version, rate_value, self.rate_index);
        // Update switch mode encoding immediately
        self.hybrid = switch_enc_mode != 0;

        // Update TLM ratio
        let tlm_rate_in = new_tlm_ratio.wrapping_add(TLM_RATIO_NO_TLM);
        let tlm_denom = base::telemetry_denominator(tlm_rate_in);
        if self.tlm_denom != tlm_denom {
            self.tlm_denom = tlm_denom;
            self.burst_valid = false;
        }

        // modelId = 0xff indicates modelMatch is disabled, the XOR does nothing in that case
        let model_xor = !self.cfg.modelId & MODELMATCH_MASK;
        let model_matched = uid5 == (self.uid[5] ^ model_xor);

        let was_disconnected = self.connection == Connection::Disconnected;
        let nonce_mismatch = self.nonce != nonce;
        let fhss_mismatch = self.hopper.index != fhss_index;
        let model_match_changed = self.model_match != model_matched;

        if was_disconnected || nonce_mismatch || fhss_mismatch || model_match_changed {
            // Die Diagnosezähler (`resyncTrigger` und folgende) entfallen.
            self.hopper.set(fhss_index);
            self.nonce = nonce;

            self.tentative_connection(time_ms);
            self.model_match = model_matched;

            if !self.timer.running {
                return true;
            }
        }

        false
    }

    /// C: src/main/rx/expresslrs.c:619 (`tentativeConnection`)
    ///
    /// Der Aufrufer muss den Timer danach starten; das ist hier nicht done,
    /// weil der Timer-Interrupt sofort dazwischenfunken würde.
    fn tentative_connection(&mut self, time_ms: u32) {
        self.connection = Connection::Tentative;
        self.model_match = false;
        self.lock = TimerLock::Disconnected;
        self.phase.offset_us = 0;
        self.phase.previous_raw_us = 0;
        // also resets PFD
        self.phase.reset();
        self.snr_mean = MeanAccumulator::new();
        // give another 3 sec for lock to occur
        self.cycled_ms = time_ms;
    }
}
