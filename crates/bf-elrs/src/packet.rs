// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs.c
//! Pakete prüfen, Kanäle lesen, Telemetrie bilden: alles, was am Inhalt der acht
//! Bytes eines Pakets hängt.

use bf_common::maths::scale_range;

use crate::base::{switch_1b, switch_3b, switch_nb, RATES};
use crate::{Connection, Hardware, Link, Version, CHANNELS, PACKET};

/// C: `ELRS_RC_DATA_PACKET`
const PACKET_RC: u8 = 0;
/// C: `ELRS_MSP_DATA_PACKET`
const PACKET_MSP: u8 = 1;
/// C: `ELRS_SYNC_PACKET`
const PACKET_SYNC: u8 = 2;
/// C: `ELRS_TLM_PACKET` bei Version 3
const PACKET_TLM_V3: u8 = 3;

/// C: `ELRS_RSSI_CHANNEL`
const RSSI_CHANNEL: usize = 15;
/// C: `ELRS_LQ_CHANNEL`
const LQ_CHANNEL: usize = 14;
/// C: `ELRS_ARM_V3_CHANNEL`
const ARM_V3_CHANNEL: usize = 4;
/// C: `ELRS_ARM_V4_CHANNEL`
const ARM_V4_CHANNEL: usize = 13;

/// C: `ELRS_TELEMETRY_TYPE_LINK`
const TLM_TYPE_LINK: u8 = 1;
/// C: `ELRS_TELEMETRY_TYPE_DATA`
const TLM_TYPE_DATA: u8 = 2;

/// C: `TELEM_MIN_LINK_INTERVAL`
const TELEM_MIN_LINK_INTERVAL: u32 = 512;
/// C: `RATE_FLRC_2G4_500HZ` (Nummer im Abgleichpaket von Version 4)
const V4_RATE_F500: u8 = 32;

impl<H: Hardware> Link<H> {
    /// C: src/main/rx/expresslrs.c:843 (`validatePacketCrcStd`)
    ///
    /// Die Prüfsumme gilt über Byte 0 bis 6. Byte 0 enthält dabei nur die Paketart;
    /// bei Version 3, Kanalpaket und Schaltermodus `Wide` dazu `(nonce % hop + 1) << 2`.
    /// Der Startwert ist `crc_init`, bei Version 4 mit dem Paketzähler verknüpft.
    pub fn valid(&self, packet: &[u8; PACKET]) -> bool {
        let packet_type = packet[0] & 0x03;
        let in_crc = (u16::from(packet[0] >> 2) << 8) | u16::from(packet[7]);

        let mut data = [0u8; 7];
        data[1..].copy_from_slice(&packet[1..7]);

        let nonce_validator: u16 = match self.version {
            Version::V3 => {
                // For smHybrid the CRC only has the packet type in byte 0
                // For smWide the FHSS slot is added to the CRC in byte 0 on PACKET_TYPE_RCDATAs
                let crc_high = if packet_type == PACKET_RC && !self.hybrid {
                    let hop = RATES.get(self.rate).map_or(1, |r| r.hop);
                    // `hop` ist nie 0 (siehe RATES).
                    (self.nonce % hop).wrapping_add(1)
                } else {
                    0
                };
                data[0] = packet_type | (crc_high << 2);
                0
            }
            Version::V4 => {
                data[0] = packet_type;
                if packet_type == PACKET_SYNC {
                    0
                } else {
                    u16::from(self.nonce)
                }
            }
        };

        let calculated = self.crc.sum(&data, self.crc_init ^ nonce_validator);
        in_crc == calculated
    }

    /// Kanäle aus `self.payload`; Schalter, die das Paket nicht enthält, bleiben in `out` stehen.
    ///
    /// C: src/main/rx/expresslrs.c:1212 (`expressLrsSetRcDataFromPayload`)
    pub fn channels(&mut self, out: &mut [u16; CHANNELS]) {
        if self.hybrid {
            self.unpack_hybrid_switch8(out);
        } else {
            self.unpack_hybrid_wide(out);
        }
    }

    /// C: src/main/rx/expresslrs.c:206 (`unpackAnalogChannelData`)
    fn unpack_analog(&self, out: &mut [u16; CHANNELS]) {
        const SRC_BITS: u8 = 10;
        const MASK: u32 = (1 << SRC_BITS) - 1;

        let mut bits_merged = 0u8;
        let mut read_value = 0u32;
        let mut read_byte_index = 0usize;
        for n in 0..4usize {
            while bits_merged < SRC_BITS {
                // `rc.ch` beginnt bei Byte 1 des Pakets.
                let byte = self.payload.get(1 + read_byte_index).copied().unwrap_or(0);
                read_byte_index += 1;
                read_value |= u32::from(byte) << bits_merged;
                bits_merged += 8;
            }
            if let Some(slot) = out.get_mut(n) {
                *slot = 988 + (read_value & MASK) as u16;
            }
            read_value >>= SRC_BITS;
            bits_merged -= SRC_BITS;
        }

        // The low latency switch: `ch4` ist Bit 7 von Byte 6.
        let ch4 = (self.payload.get(6).copied().unwrap_or(0) >> 7) & 1;
        if let Some(slot) = out.get_mut(ARM_V3_CHANNEL) {
            *slot = switch_1b(u16::from(ch4));
        }
    }

    /// C: src/main/rx/expresslrs.c:198 (`setRssiChannelData`)
    fn set_rssi_channel_data(&self, out: &mut [u16; CHANNELS]) {
        if self.version == Version::V4 {
            // In ELRS V4, Arm (ch5) is copied to ch14 to mimic the behavior of the fullres modes which have it as an extra channel
            let arm = out.get(ARM_V3_CHANNEL).copied().unwrap_or(0);
            if let Some(slot) = out.get_mut(ARM_V4_CHANNEL) {
                *slot = arm;
            }
        }
        // C: `DEFINE_SCALE_FN(scaleRangeLq, 0, 100, 988, 2011)`, in ganzen Zahlen.
        let lq = (i32::from(self.uplink_lq) * (2011 - 988) / 100 + 988) as u16;
        if let Some(slot) = out.get_mut(LQ_CHANNEL) {
            *slot = lq;
        }
        let sensitivity = RATES
            .get(self.rate)
            .map_or(-104, |r| i32::from(r.sensitivity));
        let rssi = i32::from(self.rssi_filtered).clamp(sensitivity, -50);
        let scaled = scale_range(rssi, sensitivity, -50, 988, 2011) as u16;
        if let Some(slot) = out.get_mut(RSSI_CHANNEL) {
            *slot = scaled;
        }
    }

    /// C: src/main/rx/expresslrs.c:233 (`unpackChannelDataHybridSwitch8`)
    fn unpack_hybrid_switch8(&mut self, out: &mut [u16; CHANNELS]) {
        self.unpack_analog(out);

        // `switches` sind die Bits 0 bis 6 von Byte 6.
        let switch_byte = self.payload.get(6).copied().unwrap_or(0) & 0x7F;

        // The round-robin switch, switchIndex is actually index-1
        // to leave the low bit open for switch 7 (sent as 0b11x)
        // where x is the high bit of switch 7
        let switch_index = (switch_byte & 0x38) >> 3;

        if switch_index >= 6 {
            // Because AUX1 (index 0) is the low latency switch, the low bit
            // of the switchIndex can be used as data, and arrives as index "6"
            if let Some(slot) = out.get_mut(11) {
                *slot = switch_nb(u16::from(switch_byte & 0x0F), 15); // 4-bit
            }
        } else if let Some(slot) = out.get_mut(5 + switch_index as usize) {
            *slot = switch_3b(u16::from(switch_byte & 0x07));
        }

        self.set_rssi_channel_data(out);
    }

    /// C: src/main/rx/expresslrs.c:267 (`unpackChannelDataHybridWide`)
    fn unpack_hybrid_wide(&mut self, out: &mut [u16; CHANNELS]) {
        self.unpack_analog(out);
        let switch_byte = self.payload.get(6).copied().unwrap_or(0) & 0x7F;

        // The round-robin switch, 6-7 bits with the switch index implied by the nonce. Some logic moved to processRFPacket
        if self.wide_index >= 7 {
            self.tx_power = switch_byte & 0x3F;
        } else {
            let (bins, switch_value) = match self.version {
                Version::V3 => {
                    // ELRS V3 switched between 6 and 7 bit mode depending on TLM ratio
                    // ELRS V4 always uses 6 bit mode
                    if self.tlm_denom < 2 || self.tlm_denom > 4 {
                        (127u16, u16::from(switch_byte & 0x7F)) // 7-bit
                    } else {
                        (63u16, u16::from(switch_byte & 0x3F)) // 6-bit
                    }
                }
                Version::V4 => (63u16, u16::from(switch_byte & 0x3F)), // 6-bit
            };
            if let Some(slot) = out.get_mut(5 + self.wide_index as usize) {
                *slot = switch_nb(switch_value, bins);
            }
        }

        self.set_rssi_channel_data(out);
    }

    /// Frequenz wechseln? Dann steht die neue in `self.freq`.
    ///
    /// C: src/main/rx/expresslrs.c:401 (`expressLrsIsFhssReq`)
    pub fn hop_due(&mut self) -> bool {
        let hop = RATES.get(self.rate).map_or(1, |r| r.hop);
        // `hop` ist nie 0 (siehe RATES); der Rest wird vor allen Merkern geprüft.
        let mod_result = self.nonce.wrapping_add(1) % hop;
        if mod_result != 0
            || self.hopped
            || self.binding
            || self.connection == Connection::Disconnected
        {
            return false;
        }
        self.hopped = true;
        self.freq = self.hopper.next();
        true
    }

    /// C: src/main/rx/expresslrs.c:414 (`expressLrsTelemRespReq`)
    pub fn telemetry_due(&self) -> bool {
        // `currTlmDenom` ist im Betrieb nie 0; zur Sicherheit wie `checked_div` behandeln.
        let mod_result = if self.tlm_denom == 0 {
            1
        } else {
            self.nonce.wrapping_add(1) % self.tlm_denom
        };
        !(self.binding
            || self.connection == Connection::Disconnected
            || self.tlm_denom == 1
            || mod_result != 0)
    }

    /// Nächstes Telemetriepaket.
    ///
    /// C: src/main/rx/expresslrs.c:1232 (`expressLrsDoTelem`) mit
    /// src/main/rx/expresslrs.c:1198 (`expressLrsHandleTelemetryUpdate`) und
    /// src/main/rx/expresslrs.c:422 (`expressLrsSendTelemResp`)
    pub fn telemetry(&mut self) -> [u8; PACKET] {
        self.handle_telemetry_update();
        self.send_telem_resp()
    }

    /// C: src/main/rx/expresslrs.c:1198 (`expressLrsHandleTelemetryUpdate`)
    ///
    /// Alle Betriebsarten haben Telemetrie, die Abfrage von `tlmInterval` entfällt.
    /// Statt `getNextTelemetryPayload` nimmt Rust `self.frame.take()`, nur wenn der
    /// Sender nichts zu tun hat und verbunden ist. Leere Rahmen (Länge 0) sendet C
    /// auch, also `set` mit leerem Slice.
    fn handle_telemetry_update(&mut self) {
        if self.connection != Connection::Connected {
            return;
        }
        if !self.sender.active() {
            if let Some((frame, len)) = self.frame.take() {
                let len = len as usize;
                if let Some(data) = frame.get(..len) {
                    self.sender.set(data);
                }
            }
        }
        self.update_telemetry_burst();
    }

    /// C: src/main/rx/expresslrs.c:931 (`updateTelemetryBurst`)
    ///
    /// C-FIX(F-118): `burst_max` in `u32` ausrechnen, eins abziehen, dann auf 255
    /// begrenzen. C verliert bei 1000 Hz und Verhältnis 1:2 das oberste Bit.
    fn update_telemetry_burst(&mut self) {
        if self.burst_valid {
            return;
        }
        self.burst_valid = true;

        let hz = RATES.get(self.rate).map_or(0, |r| u32::from(r.hz));
        let denom = u32::from(self.tlm_denom);
        let burst = (TELEM_MIN_LINK_INTERVAL * hz)
            .checked_div(denom)
            .unwrap_or(0)
            .checked_div(1000)
            .unwrap_or(0);
        // Reserve one slot for LINK telemetry
        let burst = if burst > 1 { burst - 1 } else { 1 };
        self.burst_max = burst.min(255) as u8;

        // Notify the sender to adjust its expected throughput
        self.sender.set_rate(self.tlm_denom, self.burst_max);
    }

    /// C: src/main/rx/expresslrs.c:422 (`expressLrsSendTelemResp`)
    fn send_telem_resp(&mut self) -> [u8; PACKET] {
        let mut packet = [0u8; PACKET];

        self.replied = true;

        let msp_confirm = u8::from(self.msp.confirm);

        if self.next_is_link || !self.sender.active() {
            match self.version {
                Version::V3 => {
                    packet[0] = PACKET_TLM_V3;
                    packet[1] = TLM_TYPE_LINK;
                }
                Version::V4 => {
                    packet[0] = PACKET_RC; // `ELRS_TLM_PACKET` ist bei Version 4 die 0
                                           // Ein Byte Nutzdaten passt neben die Verbindungswerte in Byte 6.
                    let index = self.sender.next(self.version, &mut packet[6..7]);
                    packet[1] = index | (msp_confirm << 7);
                }
            }
            // Verbindungswerte ab Byte 2.
            // `uplink_RSSI_1`: nur die unteren 7 Bits.
            let rssi_1 = if self.rssi_filtered > 0 {
                0
            } else {
                (self.rssi_filtered.wrapping_neg() as u8) & 0x7F
            };
            packet[2] = rssi_1; // antenna = 0
            packet[3] = u8::from(self.model_match) << 7; // uplink_RSSI_2 = 0
            let lq = self.uplink_lq & 0x7F;
            match self.version {
                Version::V3 => packet[4] = lq | (msp_confirm << 7),
                // trueDiversityAvailable = 0 (kein TrueDiversity SPI SX1280)
                Version::V4 => packet[4] = lq,
            }
            packet[5] = self.snr_mean.calc(-16) as u8;

            self.next_is_link = false;
            // Start the count at 1 because the next will be DATA and doing +1 before checking
            // against Max below is for some reason 10 bytes more code
            self.burst_count = 1;
        } else {
            if self.burst_count < self.burst_max {
                self.burst_count = self.burst_count.wrapping_add(1);
            } else {
                self.next_is_link = true;
            }

            match self.version {
                Version::V3 => {
                    packet[0] = PACKET_TLM_V3;
                    let index = self.sender.next(self.version, &mut packet[2..7]);
                    packet[1] = TLM_TYPE_DATA | (index << 2);
                }
                Version::V4 => {
                    packet[0] = PACKET_MSP;
                    let index = self.sender.next(self.version, &mut packet[2..7]);
                    packet[1] = index | (msp_confirm << 7);
                }
            }
        }

        let nonce_validator: u16 = match self.version {
            Version::V3 => 0,
            Version::V4 => {
                // This is a hack because this implementation sends telemetry right after a packet is received
                // this is not a problem for all rates except F500, which will send telemetry in the previous
                // packet period, which 4.0 will not accept, so we fake the validator to be in the correct/wrong period
                let is_f500 = RATES.get(self.rate).is_some_and(|r| r.v4 == V4_RATE_F500);
                u16::from(self.nonce.wrapping_add(if is_f500 { 0 } else { 1 }))
            }
        };
        let crc = self.crc.sum(&packet[..7], self.crc_init ^ nonce_validator);
        packet[0] |= ((crc >> 8) as u8) << 2;
        packet[7] = crc as u8;

        packet
    }
}
