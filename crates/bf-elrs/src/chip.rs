// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rx/rx_sx1280.c

//! Der Funkbaustein SX1280 als [`Hardware`]: alle Zugriffe, die auf ihr Ende warten.
//! Die Kette von Zugriffen im Interrupt folgt in T-1676.

use crate::{Bus, Hardware, Setup, Sx1280, PACKET};

/// C: `SX1280_BUSY_TIMEOUT_US`, src/main/drivers/rx/rx_sx1280.c:71
const BUSY_TIMEOUT_US: u32 = 1000;

/// Grösster Zugriff: Befehl plus acht Datenbytes von `sx1280SetDioIrqParams`.
/// C: Puffer auf dem Stack in `sx1280WriteCommandBurst` bis `sx1280ReadRegisterBurst`,
/// src/main/drivers/rx/rx_sx1280.c:244
const TRANSFER_MAX: usize = 11;

// Befehle. C: `sx1280Commands_e`, src/main/drivers/rx/rx_sx1280.h:257
const RADIO_WRITE_REGISTER: u8 = 0x18;
const RADIO_READ_REGISTER: u8 = 0x19;
const RADIO_SET_STANDBY: u8 = 0x80;
const RADIO_SET_RX: u8 = 0x82;
const RADIO_SET_RFFREQUENCY: u8 = 0x86;
const RADIO_SET_PACKETTYPE: u8 = 0x8A;
const RADIO_SET_MODULATIONPARAMS: u8 = 0x8B;
const RADIO_SET_PACKETPARAMS: u8 = 0x8C;
const RADIO_SET_DIOIRQPARAMS: u8 = 0x8D;
const RADIO_SET_TXPARAMS: u8 = 0x8E;
const RADIO_SET_AUTOFS: u8 = 0x9E;

// Register. C: src/main/drivers/rx/rx_sx1280.h:30
const REG_FIRMWARE_VERSION_MSB: u16 = 0x0153;
const REG_RX_GAIN_REGIME: u16 = 0x0891;
const REG_SF_ADDITIONAL_CONFIG: u16 = 0x0925;
const REG_FLRC_CRC_SEED: u16 = 0x09C8;
const REG_FLRC_SYNC_ADDR_CTRL: u16 = 0x09CD;
const REG_FLRC_SYNC_WORD: u16 = 0x09CF;

/// C: `SX1280_PACKET_TYPE_LORA`, src/main/drivers/rx/rx_sx1280.h:90
const PACKET_TYPE_LORA: u8 = 0x01;
/// C: `SX1280_PACKET_TYPE_FLRC`, src/main/drivers/rx/rx_sx1280.h:92
const PACKET_TYPE_FLRC: u8 = 0x03;

// IRQ-Masken. C: `sx1280IrqMasks_e`, src/main/drivers/rx/rx_sx1280.h:296
const IRQ_TX_DONE: u16 = 0x0001;
const IRQ_RX_DONE: u16 = 0x0002;
const IRQ_SYNCWORD_VALID: u16 = 0x0004;
const IRQ_SYNCWORD_ERROR: u16 = 0x0008;
const IRQ_CRC_ERROR: u16 = 0x0040;

// Spreizfaktoren. C: `sx1280LoraSpreadingFactors_e`, src/main/drivers/rx/rx_sx1280.h:138
const LORA_SF5: u8 = 0x50;
const LORA_SF6: u8 = 0x60;
const LORA_SF7: u8 = 0x70;
const LORA_SF8: u8 = 0x80;

/// C: `SX1280_LORA_PACKET_FIXED_LENGTH`, src/main/drivers/rx/rx_sx1280.h:173
const LORA_PACKET_FIXED_LENGTH: u8 = 0x80;
/// C: `SX1280_LORA_CRC_OFF`, src/main/drivers/rx/rx_sx1280.h:180
const LORA_CRC_OFF: u8 = 0x00;
/// C: `SX1280_LORA_IQ_NORMAL`, src/main/drivers/rx/rx_sx1280.h:98
const LORA_IQ_NORMAL: u8 = 0x40;
/// C: `SX1280_LORA_IQ_INVERTED`, src/main/drivers/rx/rx_sx1280.h:99
const LORA_IQ_INVERTED: u8 = 0x00;
/// C: `SX1280_FLRC_SYNC_WORD_LEN_P32S`, src/main/drivers/rx/rx_sx1280.h:215
const FLRC_SYNC_WORD_LEN_P32S: u8 = 0x04;
/// C: `SX1280_FLRC_RX_MATCH_SYNC_WORD_1`, src/main/drivers/rx/rx_sx1280.h:220
const FLRC_RX_MATCH_SYNC_WORD_1: u8 = 0x10;
/// C: `SX1280_FLRC_PACKET_FIXED_LENGTH`, src/main/drivers/rx/rx_sx1280.h:230
const FLRC_PACKET_FIXED_LENGTH: u8 = 0x00;
/// C: `SX1280_FLRC_CRC_3_BYTE`, src/main/drivers/rx/rx_sx1280.h:237
const FLRC_CRC_3_BYTE: u8 = 0x20;
/// C: `SX1280_FLRC_WHITENING_DISABLE`, src/main/drivers/rx/rx_sx1280.h:242
const FLRC_WHITENING_DISABLE: u8 = 0x08;
/// C: `SX1280_FLRC_CR_1_2`, src/main/drivers/rx/rx_sx1280.h:199
const FLRC_CR_1_2: u8 = 0x00;
/// C: `SX1280_FLRC_CR_3_4`, src/main/drivers/rx/rx_sx1280.h:200
const FLRC_CR_3_4: u8 = 0x02;
/// C: `SX1280_RADIO_RAMP_04_US`, src/main/drivers/rx/rx_sx1280.h:114
const RAMP_04_US: u8 = 0x20;
/// C: `SX1280_STDBY_RC`, src/main/drivers/rx/rx_sx1280.h:70
const STDBY_RC: u8 = 0x00;

impl<B: Bus> Sx1280<B> {
    /// Reset, Kennung lesen, hohe Empfindlichkeit. `false`: kein Baustein.
    /// C: `sx1280Init`, src/main/drivers/rx/rx_sx1280.c:192
    pub fn begin(&mut self) -> bool {
        self.bus.reset(Some(false));
        self.bus.delay_ms(50);
        // Stehen lassen, interner Pullup auf der Seite des SX1280
        self.bus.reset(None);
        self.bus.delay_ms(20);

        let firmware = u16::from(self.read_register(REG_FIRMWARE_VERSION_MSB)) << 8
            | u16::from(self.read_register(REG_FIRMWARE_VERSION_MSB + 1));
        if firmware == 0 || firmware == 65535 {
            return false;
        }

        self.set_standby();
        self.write_command(RADIO_SET_AUTOFS, 0x01);
        // Standard ist Stromsparmodus, stattdessen hohe Empfindlichkeit
        let gain = self.read_register(REG_RX_GAIN_REGIME);
        self.write_register(REG_RX_GAIN_REGIME, gain | 0xC0);

        true
    }

    /// Wartet vor jeder Übertragung auf BUSY = 0, höchstens 1000 µs; danach wird trotzdem
    /// gesendet. C: `sx1280PollBusy`, src/main/drivers/rx/rx_sx1280.c:78
    fn poll_busy(&self) {
        let start = self.bus.micros();
        while self.bus.busy() {
            if self.bus.micros().wrapping_sub(start) > BUSY_TIMEOUT_US {
                break;
            }
        }
    }

    /// Ein Zugriff auf den Baustein: Befehl und Daten in einem Stück, höchstens 11 Bytes,
    /// fester Puffer auf dem Stack; die Antwort überschreibt den Puffer.
    /// C: `rxSpiTransferCommandMulti`, src/main/drivers/rx/rx_spi.c:219
    fn xfer(&mut self, data: &mut [u8]) {
        self.poll_busy();
        self.bus.transfer(data);
    }

    /// C: `sx1280WriteCommand`, src/main/drivers/rx/rx_sx1280.c:238
    fn write_command(&mut self, command: u8, data: u8) {
        let mut buf = [command, data];
        self.xfer(&mut buf);
    }

    /// C: `sx1280WriteCommandBurst`, src/main/drivers/rx/rx_sx1280.c:244
    fn write_command_burst(&mut self, command: u8, data: &[u8]) {
        let mut buf = [0u8; TRANSFER_MAX];
        buf[0] = command;
        buf[1..1 + data.len()].copy_from_slice(data);
        self.xfer(&mut buf[..1 + data.len()]);
    }

    /// C: `sx1280WriteRegisterBurst`, src/main/drivers/rx/rx_sx1280.c:270
    fn write_register_burst(&mut self, address: u16, data: &[u8]) {
        let mut buf = [0u8; TRANSFER_MAX];
        buf[0] = RADIO_WRITE_REGISTER;
        buf[1] = (address >> 8) as u8;
        buf[2] = address as u8;
        buf[3..3 + data.len()].copy_from_slice(data);
        self.xfer(&mut buf[..3 + data.len()]);
    }

    /// C: `sx1280WriteRegister`, src/main/drivers/rx/rx_sx1280.c:284
    fn write_register(&mut self, address: u16, value: u8) {
        self.write_register_burst(address, &[value]);
    }

    /// Lesen eines Registers: `0x19, hoch, tief, 0, 0`, das Ergebnis steht in Byte 4.
    /// C schickt als letztes Byte Zufall vom Stack, hier 0.
    /// C: `sx1280ReadRegister`, src/main/drivers/rx/rx_sx1280.c:303
    fn read_register(&mut self, address: u16) -> u8 {
        let mut buf = [
            RADIO_READ_REGISTER,
            (address >> 8) as u8,
            address as u8,
            0x00,
            0x00,
        ];
        self.xfer(&mut buf);
        buf[4]
    }

    /// C: `sx1280SetMode(SX1280_MODE_STDBY_RC)`, src/main/drivers/rx/rx_sx1280.c:473
    fn set_standby(&mut self) {
        self.write_command(RADIO_SET_STANDBY, STDBY_RC);
    }

    /// C: `sx1280SetMode(SX1280_MODE_RX)`, src/main/drivers/rx/rx_sx1280.c:473
    fn set_receive_mode(&mut self) {
        // periodBase = 1 ms, kein Timeout
        self.write_command_burst(RADIO_SET_RX, &[0x00, 0xFF, 0xFF]);
    }

    /// C: `sx1280SetOutputPower`, src/main/drivers/rx/rx_sx1280.c:465
    fn set_output_power(&mut self, dbm: i8) {
        self.write_command_burst(
            RADIO_SET_TXPARAMS,
            &[dbm.wrapping_add(18) as u8, RAMP_04_US],
        );
    }

    /// C: `sx1280SetPacketParamsFlrc`, src/main/drivers/rx/rx_sx1280.c:392
    fn flrc_packet_params(&mut self, setup: &Setup) {
        let cr = setup.modulation.cr;
        // C: PreambleLength < 8 wird zu 8
        let preamble = setup.preamble.max(8);
        let params = [
            (((u16::from(preamble) / 4) - 1) << 4) as u8, // AGCPreambleLength
            FLRC_SYNC_WORD_LEN_P32S,                      // SyncWordLength
            FLRC_RX_MATCH_SYNC_WORD_1,                    // SyncWordMatch
            FLRC_PACKET_FIXED_LENGTH,                     // PacketType
            PACKET as u8,                                 // PayloadLength
            FLRC_CRC_3_BYTE,                              // CrcLength
            FLRC_WHITENING_DISABLE,                       // Muss Whitening abgeschaltet sein
        ];
        self.write_command_burst(RADIO_SET_PACKETPARAMS, &params);

        // CRC-Seed (eigener Cipher)
        self.write_register_burst(
            REG_FLRC_CRC_SEED,
            &[(setup.crc_seed >> 8) as u8, setup.crc_seed as u8],
        );

        // SyncWord1 setzen. DS_SX1280-1_V3.2.pdf - 16.4 FLRC Modem: Increased PER in FLRC
        // Packets with Synch Word: bei CR 1/2 und 3/4 und diesen Synchronwörtern die ersten
        // beiden Bytes tauschen
        let mut sync = [
            (setup.sync_word >> 24) as u8,
            (setup.sync_word >> 16) as u8,
            (setup.sync_word >> 8) as u8,
            setup.sync_word as u8,
        ];
        if (cr == FLRC_CR_1_2 || cr == FLRC_CR_3_4)
            && ((sync[0] == 0x8C && sync[1] == 0x38) || (sync[0] == 0x63 && sync[1] == 0x0E))
        {
            sync.swap(0, 1);
            // Für CR 3/4 sagt das Datenblatt ausserdem: "In addition to this the two LSB
            // values XX XX must not be in the range 0x0000 to 0x3EFF"
            if cr == FLRC_CR_3_4 && sync[3] <= 0x3E {
                sync[3] |= 0x80; // 0x80 oder 0x40 würden gehen
            }
        }
        self.write_register_burst(REG_FLRC_SYNC_WORD, &sync);

        // Erlaubte Synchronfehler = 0
        let ctrl = self.read_register(REG_FLRC_SYNC_ADDR_CTRL);
        self.write_register(REG_FLRC_SYNC_ADDR_CTRL, ctrl & 0xF0);
    }
}

impl<B: Bus> Hardware for Sx1280<B> {
    /// C: `micros`
    fn micros(&self) -> u32 {
        self.bus.micros()
    }

    /// C: `millis`
    fn millis(&self) -> u32 {
        self.bus.millis()
    }

    /// C: `timerReconfigureTimeBase`, `timerSetPeriod`
    fn timer_setup(&mut self, reload: u16) {
        self.bus.timer_setup(reload);
    }

    /// C: `timerSetPeriod`
    fn timer_reload(&mut self, reload: u16) {
        self.bus.timer_reload(reload);
    }

    /// C: `timerSetPeriod`, `timerSetCounter`, `timerEnable`
    fn timer_start(&mut self, reload: u16) {
        self.bus.timer_start(reload);
    }

    /// C: `timerDisable`, `timerSetCounter`
    fn timer_stop(&mut self) {
        self.bus.timer_stop();
    }

    /// Funk einrichten, danach in Bereitschaft. C: `sx1280Config`,
    /// src/main/drivers/rx/rx_sx1280.c:437
    fn configure(&mut self, setup: &Setup) {
        let modulation = &setup.modulation;
        self.set_standby();

        self.flrc = modulation.flrc;
        let packet_type = if modulation.flrc {
            PACKET_TYPE_FLRC
        } else {
            PACKET_TYPE_LORA
        };
        self.write_command(RADIO_SET_PACKETTYPE, packet_type);

        if modulation.flrc {
            // C: `sx1280ConfigModParamsFlrc`, src/main/drivers/rx/rx_sx1280.c:382:
            // bw, cr, Filter (sfbt) als drittes Byte
            self.write_command_burst(
                RADIO_SET_MODULATIONPARAMS,
                &[modulation.bw, modulation.cr, modulation.sf],
            );
            self.flrc_packet_params(setup);
        } else {
            // C: `sx1280ConfigModParamsLora`, src/main/drivers/rx/rx_sx1280.c:344:
            // sfbt als erstes Byte, dann bw, cr
            self.write_command_burst(
                RADIO_SET_MODULATIONPARAMS,
                &[modulation.sf, modulation.bw, modulation.cr],
            );
            let additional = match modulation.sf {
                LORA_SF5 | LORA_SF6 => 0x1E, // SF5 oder SF6
                LORA_SF7 | LORA_SF8 => 0x37, // SF7 oder SF8
                _ => 0x32,                   // SF9, SF10, SF11, SF12
            };
            self.write_register(REG_SF_ADDITIONAL_CONFIG, additional);
            // C: `sx1280SetPacketParamsLora`, src/main/drivers/rx/rx_sx1280.c:367
            let iq = if setup.iq_inverted {
                LORA_IQ_INVERTED
            } else {
                LORA_IQ_NORMAL
            };
            self.write_command_burst(
                RADIO_SET_PACKETPARAMS,
                &[
                    setup.preamble,
                    LORA_PACKET_FIXED_LENGTH,
                    PACKET as u8,
                    LORA_CRC_OFF,
                    iq,
                    0x00,
                    0x00,
                ],
            );
        }

        // C: `sx1280SetDioIrqParams`, src/main/drivers/rx/rx_sx1280.c:537
        let irq_mask =
            IRQ_TX_DONE | IRQ_RX_DONE | IRQ_SYNCWORD_VALID | IRQ_SYNCWORD_ERROR | IRQ_CRC_ERROR;
        let dio1_mask = IRQ_TX_DONE | IRQ_RX_DONE;
        self.write_command_burst(
            RADIO_SET_DIOIRQPARAMS,
            &[
                (irq_mask >> 8) as u8,
                irq_mask as u8,
                (dio1_mask >> 8) as u8,
                dio1_mask as u8,
                0x00,
                0x00,
                0x00,
                0x00,
            ],
        );

        // C: `sx1280SetOutputPower(13)` am Ende von `sx1280Config`: Standard ist maximale
        // Leistung (12,5 dBm für SX1280 RX)
        self.set_output_power(13);
        // C: `sx1280SetFrequencyReg`, src/main/drivers/rx/rx_sx1280.c:511
        self.write_command_burst(
            RADIO_SET_RFFREQUENCY,
            &[
                (setup.freq >> 16) as u8,
                (setup.freq >> 8) as u8,
                setup.freq as u8,
            ],
        );
    }

    /// Sendeleistung in dBm. C: `sx1280SetOutputPower`,
    /// src/main/drivers/rx/rx_sx1280.c:465
    fn power(&mut self, dbm: i8) {
        self.set_output_power(dbm);
    }

    /// Empfang einschalten. Tut nichts, solange eine Kette von Zugriffen läuft.
    /// C: `sx1280StartReceiving` mit `sx1280MarkBusy` und `sx1280MarkFree`,
    /// src/main/drivers/rx/rx_sx1280.c:572
    fn receive(&mut self) {
        if self.since.is_some() {
            return;
        }
        self.since = Some(self.bus.micros());
        self.set_receive_mode();
        self.since = None;
    }

    /// Feldstärke in dBm und Rauschabstand in dB/4 des letzten Pakets.
    /// C: `sx1280GetLastPacketStats`, src/main/drivers/rx/rx_sx1280.c:580
    fn stats(&self) -> (i8, i8) {
        if self.flrc {
            // Kein Rauschabstand bei FLRC
            (((self.status[1] / 2) as i8).wrapping_neg(), 0)
        } else {
            let rssi = ((self.status[0] / 2) as i8).wrapping_neg();
            let snr = self.status[1] as i8;
            let offset = if snr < 0 { snr / 4 } else { 0 };
            (rssi.wrapping_add(offset), snr)
        }
    }
}
