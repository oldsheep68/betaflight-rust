// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp_serial.c

use bf_common::crc::crc8_dvb_s2;

/// C: src/main/msp/msp.h:27 (`mspVersion_e`)
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Version {
    V1,
    V2OverV1,
    V2Native,
}

/// C: src/main/msp/msp_serial.h:70 (`mspPacketType_e`)
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Command,
    Reply,
}

/// C: src/main/msp/msp_serial.h:87 (`MSP_PORT_INBUF_SIZE`)
pub const INBUF: usize = 192;

/// C: src/main/msp/msp_serial.h:57 (`mspPacketState_e`).
/// Die Variantennamen entsprechen den C-Namen ohne das Praefix `MSP_`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum PacketState {
    Idle,
    HeaderStart,
    HeaderM,
    HeaderX,
    HeaderV1,
    PayloadV1,
    ChecksumV1,
    HeaderV2OverV1,
    PayloadV2OverV1,
    ChecksumV2OverV1,
    HeaderV2Native,
    PayloadV2Native,
    ChecksumV2Native,
    CommandReceived,
}

/// C: src/main/msp/msp_serial.h:133 (`mspPort_t`), nur die fuer den Empfang
/// genutzten Felder.
pub struct Parser {
    state: PacketState,
    in_buf: [u8; INBUF],
    offset: usize,
    data_size: usize,
    cmd: u16,
    cmd_flags: u8,
    version: Version,
    kind: Kind,
    checksum1: u8,
    checksum2: u8,
}

/// C: src/main/msp/msp_serial.c:486 (`mspSerialProcessReceivedCommand`)
/// und `msp_serial.c:548` (`mspSerialProcessReceivedReply`): Kopf und
/// Pruefsumme stehen nicht im Inhalt, `dataSize` Bytes in `inBuf`.
pub struct Packet<'a> {
    pub version: Version,
    pub kind: Kind,
    pub cmd: u16,
    pub flags: u8,
    pub payload: &'a [u8],
}

impl Default for Parser {
    /// C: src/main/msp/msp_serial.c:48 (`resetMspPort`, `memset` auf 0).
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    /// C: src/main/msp/msp_serial.c:48 (`resetMspPort`, `memset` auf 0:
    /// `MSP_IDLE`, `MSP_V1`, `MSP_PACKET_COMMAND`).
    pub const fn new() -> Self {
        Self {
            state: PacketState::Idle,
            in_buf: [0; INBUF],
            offset: 0,
            data_size: 0,
            cmd: 0,
            cmd_flags: 0,
            version: Version::V1,
            kind: Kind::Command,
            checksum1: 0,
            checksum2: 0,
        }
    }

    /// C: src/main/msp/msp_serial.c:183 (`mspSerialProcessReceivedPacketData`).
    /// Ein Rahmen beginnt nur mit `$` (`mspSerialProcess`); jedes andere Byte
    /// laesst den Parser im Ruhezustand. Auf `$` muss direkt `M` oder `X` folgen.
    pub fn push(&mut self, byte: u8) -> bool {
        match self.state {
            PacketState::Idle | PacketState::CommandReceived => {
                // C: `mspSerialProcess` beginnt einen Rahmen nur mit `$`.
                self.state = if byte == b'$' {
                    PacketState::HeaderStart
                } else {
                    PacketState::Idle
                };
            }
            PacketState::HeaderStart => {
                self.offset = 0;
                self.checksum1 = 0;
                self.checksum2 = 0;
                match byte {
                    b'M' => {
                        self.state = PacketState::HeaderM;
                        self.version = Version::V1;
                    }
                    b'X' => {
                        self.state = PacketState::HeaderX;
                        self.version = Version::V2Native;
                    }
                    _ => {
                        self.state = PacketState::Idle;
                    }
                }
            }
            PacketState::HeaderM => {
                // C: `MSP_HEADER_M` wartet auf `<` / `>`.
                self.state = PacketState::HeaderV1;
                match byte {
                    b'<' => {
                        self.kind = Kind::Command;
                    }
                    b'>' => {
                        self.kind = Kind::Reply;
                    }
                    _ => {
                        self.state = PacketState::Idle;
                    }
                }
            }
            PacketState::HeaderX => {
                // C: `MSP_HEADER_X` wartet auf `<` / `>`.
                self.state = PacketState::HeaderV2Native;
                match byte {
                    b'<' => {
                        self.kind = Kind::Command;
                    }
                    b'>' => {
                        self.kind = Kind::Reply;
                    }
                    _ => {
                        self.state = PacketState::Idle;
                    }
                }
            }
            PacketState::HeaderV1 => {
                self.store(byte);
                self.checksum1 ^= byte;
                if self.offset == 2 {
                    // `sizeof(mspHeaderV1_t) == 2`: size, cmd.
                    let size = self.byte_at(0) as usize;
                    let cmd = self.byte_at(1);
                    if size > INBUF {
                        self.state = PacketState::Idle;
                    } else if cmd == 255 {
                        // `MSP_V2_FRAME_ID`: V1-Inhalt muss V2-Kopf
                        // plus eine Pruefsumme aufnehmen koennen.
                        if size > 5 {
                            self.version = Version::V2OverV1;
                            self.state = PacketState::HeaderV2OverV1;
                        } else {
                            self.state = PacketState::Idle;
                        }
                    } else {
                        self.data_size = size;
                        self.cmd = cmd as u16;
                        self.cmd_flags = 0;
                        self.offset = 0; // Puffer wiederverwenden
                        self.state = if self.data_size > 0 {
                            PacketState::PayloadV1
                        } else {
                            PacketState::ChecksumV1
                        };
                    }
                }
            }
            PacketState::PayloadV1 => {
                self.store(byte);
                self.checksum1 ^= byte;
                if self.offset == self.data_size {
                    self.state = PacketState::ChecksumV1;
                }
            }
            PacketState::ChecksumV1 => {
                self.state = if self.checksum1 == byte {
                    PacketState::CommandReceived
                } else {
                    PacketState::Idle
                };
            }
            PacketState::HeaderV2OverV1 => {
                self.store(byte);
                self.checksum1 ^= byte;
                self.checksum2 = crc8_dvb_s2(self.checksum2, byte);
                if self.offset == 5 + 2 {
                    // V2-Kopf ab `sizeof(mspHeaderV1_t) == 2`:
                    // flags, cmd (LE), size (LE).
                    let size = self.u16_le_at(2 + 3) as usize;
                    if size > INBUF {
                        self.state = PacketState::Idle;
                    } else {
                        self.data_size = size;
                        self.cmd = self.u16_le_at(2 + 1);
                        self.cmd_flags = self.byte_at(2);
                        self.offset = 0; // Puffer wiederverwenden
                        self.state = if self.data_size > 0 {
                            PacketState::PayloadV2OverV1
                        } else {
                            PacketState::ChecksumV2OverV1
                        };
                    }
                }
            }
            PacketState::PayloadV2OverV1 => {
                self.checksum2 = crc8_dvb_s2(self.checksum2, byte);
                self.checksum1 ^= byte;
                self.store(byte);
                if self.offset == self.data_size {
                    self.state = PacketState::ChecksumV2OverV1;
                }
            }
            PacketState::ChecksumV2OverV1 => {
                // Zuerst die CRC-Byte in die XOR-Pruefsumme aufnehmen,
                // dann die V2-Pruefsumme pruefen.
                self.checksum1 ^= byte;
                self.state = if self.checksum2 == byte {
                    PacketState::ChecksumV1
                } else {
                    PacketState::Idle
                };
            }
            PacketState::HeaderV2Native => {
                self.store(byte);
                self.checksum2 = crc8_dvb_s2(self.checksum2, byte);
                if self.offset == 5 {
                    // `sizeof(mspHeaderV2_t) == 5`:
                    // flags, cmd (LE), size (LE).
                    let size = self.u16_le_at(3) as usize;
                    if size > INBUF {
                        self.state = PacketState::Idle;
                    } else {
                        self.data_size = size;
                        self.cmd = self.u16_le_at(1);
                        self.cmd_flags = self.byte_at(0);
                        self.offset = 0; // Puffer wiederverwenden
                        self.state = if self.data_size > 0 {
                            PacketState::PayloadV2Native
                        } else {
                            PacketState::ChecksumV2Native
                        };
                    }
                }
            }
            PacketState::PayloadV2Native => {
                self.checksum2 = crc8_dvb_s2(self.checksum2, byte);
                self.store(byte);
                if self.offset == self.data_size {
                    self.state = PacketState::ChecksumV2Native;
                }
            }
            PacketState::ChecksumV2Native => {
                self.state = if self.checksum2 == byte {
                    PacketState::CommandReceived
                } else {
                    PacketState::Idle
                };
            }
        }
        self.state == PacketState::CommandReceived
    }

    /// C: src/main/msp/msp_serial.c:567 (`MSP_COMMAND_RECEIVED`).
    /// Nur in diesem Zustand gibt es ein Paket; danach `reset()` aufrufen.
    pub fn packet(&self) -> Option<Packet<'_>> {
        if self.state != PacketState::CommandReceived {
            return None;
        }
        let payload = self.in_buf.get(..self.data_size)?;
        Some(Packet {
            version: self.version,
            kind: self.kind,
            cmd: self.cmd,
            flags: self.cmd_flags,
            payload,
        })
    }

    /// C: src/main/msp/msp_serial.c:575 (`mspPort->packetState = MSP_IDLE`
    /// nach der Verarbeitung). Hier wird der Parser vollstaendig auf den
    /// Anfangszustand zurueckgesetzt.
    pub fn reset(&mut self) {
        self.state = PacketState::Idle;
        self.in_buf = [0; INBUF];
        self.offset = 0;
        self.data_size = 0;
        self.cmd = 0;
        self.cmd_flags = 0;
        self.version = Version::V1;
        self.kind = Kind::Command;
        self.checksum1 = 0;
        self.checksum2 = 0;
    }

    /// C: src/main/msp/msp_serial.c:613 (`mspPort->portState == PORT_IDLE`
    /// bzw. `packetState == MSP_IDLE`): Nur dann werden Bytes wie `#`
    /// (CLI) und `R` (Reboot) ausgewertet.
    pub fn is_idle(&self) -> bool {
        self.state == PacketState::Idle
    }

    /// C: `mspPort->inBuf[mspPort->offset++] = c` in den Kopf- und
    /// Daten-Faellen. Die Laengenchecks in den Kopf-Faellen halten
    /// `offset` innerhalb von `INBUF`.
    fn store(&mut self, byte: u8) {
        if let Some(slot) = self.in_buf.get_mut(self.offset) {
            *slot = byte;
        }
        self.offset += 1;
    }

    /// C: Felder eines `__attribute__((packed))`-Kopfes auf `inBuf`.
    fn byte_at(&self, index: usize) -> u8 {
        match self.in_buf.get(index) {
            Some(byte) => *byte,
            None => 0,
        }
    }

    /// C: `uint16_t`-Felder der Kopfe sind Little-Endian.
    fn u16_le_at(&self, index: usize) -> u16 {
        (self.byte_at(index + 1) as u16) << 8 | self.byte_at(index) as u16
    }
}
