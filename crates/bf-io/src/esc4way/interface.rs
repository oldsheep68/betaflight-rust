// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_4way.c

//! Protokoll der ESC-Durchleitung zum Rechner: Rahmen annehmen, die Befehle an den
//! gewählten Regler weitergeben und antworten, bis der Befehl zum Verlassen kommt.
//!
//! `USE_TIMEOUT_4WAYIF` ist im Original nicht gesetzt: Es wird ohne Grenze auf jedes
//! Byte gewartet, auch mitten im Rahmen (C-COMPAT: ESC-Konfigurator und BLHeliSuite
//! lassen lange Pausen). Darum fragt dieser Code nie die Uhr ab.

use bf_hal_api::esc::EscLine;
use bf_hal_api::serial::Serial;

use super::blheli;
use super::mode;
use super::simonk::Simonk;
use super::Link;

// Rahmen und Befehle. C: src/main/io/serial_4way.c:196-295
const CMD_REMOTE_ESCAPE: u8 = 0x2E;
const CMD_LOCAL_ESCAPE: u8 = 0x2F;
const CMD_INTERFACE_TEST_ALIVE: u8 = 0x30;
const CMD_PROTOCOL_GET_VERSION: u8 = 0x31;
const CMD_INTERFACE_GET_NAME: u8 = 0x32;
const CMD_INTERFACE_GET_VERSION: u8 = 0x33;
const CMD_INTERFACE_EXIT: u8 = 0x34;
const CMD_DEVICE_RESET: u8 = 0x35;
const CMD_DEVICE_INIT_FLASH: u8 = 0x37;
const CMD_DEVICE_ERASE_ALL: u8 = 0x38;
const CMD_DEVICE_PAGE_ERASE: u8 = 0x39;
const CMD_DEVICE_READ: u8 = 0x3A;
const CMD_DEVICE_WRITE: u8 = 0x3B;
const CMD_DEVICE_READ_EEPROM: u8 = 0x3D;
const CMD_DEVICE_WRITE_EEPROM: u8 = 0x3E;
const CMD_INTERFACE_SET_MODE: u8 = 0x3F;
const CMD_DEVICE_VERIFY: u8 = 0x40;

// Antworten. C: src/main/io/serial_4way.c:276-295
const ACK_OK: u8 = 0x00;
const ACK_I_INVALID_CMD: u8 = 0x02;
const ACK_I_INVALID_CRC: u8 = 0x03;
const ACK_I_VERIFY_ERROR: u8 = 0x04;
const ACK_I_INVALID_CHANNEL: u8 = 0x08;
const ACK_I_INVALID_PARAM: u8 = 0x09;
const ACK_D_GENERAL_ERROR: u8 = 0x0F;

/// C: `SERIAL_4WAY_INTERFACE_NAME_STR` (src/main/io/serial_4way.c:71)
const INTERFACE_NAME: &[u8; 9] = b"m4wFCIntf";
/// C: `SERIAL_4WAY_PROTOCOL_VER`
const PROTOCOL_VERSION: u8 = 108;
/// C: `SERIAL_4WAY_VERSION_HI` — (20 * 1000 + 0 * 100 + 6) / 100
const VERSION_HI: u8 = 200;
/// C: `SERIAL_4WAY_VERSION_LO` — (20 * 1000 + 0 * 100 + 6) % 100
const VERSION_LO: u8 = 6;
/// C: `DeviceInfoSize`
const DEVICE_INFO_SIZE: u8 = 4;
/// C: `INTF_MODE_IDX`
const INTF_MODE_IDX: usize = 3;

/// Wohin `O_PARAM` in C zeigt.
enum Source {
    /// C: `Dummy`
    Dummy,
    /// C: `SERIAL_4WAY_INTERFACE_NAME_STR`
    Name,
    /// C: `DeviceInfo`
    Info,
    /// C: `ParamBuf`
    ParamBuf,
}

/// Zustand über mehrere Sitzungen. C: `DeviceInfo`, `CurrentInterfaceMode`, `selected_esc`
/// sowie die Statiken aus src/main/io/serial_4way_stk500v2.c.
#[derive(Default)]
pub struct Interface {
    /// Kennung (niederes Byte zuerst), Bootloaderversion, Betriebsart. C: `DeviceInfo`
    info: [u8; 4],
    /// C: `CurrentInterfaceMode`
    mode: u8,
    /// C: `selected_esc`
    esc: u8,
    /// C: die Statiken aus src/main/io/serial_4way_stk500v2.c
    simonk: Simonk,
}

/// Prüfsumme CRC-16/XMODEM um ein Byte fortschreiben.
/// C: src/main/io/serial_4way.c:329 (`_crc_xmodem_update`)
fn crc_xmodem_update(crc: u16, data: u8) -> u16 {
    let mut crc = crc ^ (u16::from(data) << 8);
    for _ in 0..8 {
        if crc & 0x8000 != 0 {
            crc = (crc << 1) ^ 0x1021;
        } else {
            crc <<= 1;
        }
    }
    crc
}

/// Ein Byte lesen. Ohne `USE_TIMEOUT_4WAYIF` wartet C ohne Grenze (C-COMPAT).
/// C: src/main/io/serial_4way.c:404 (`ReadByte`)
fn read_byte(port: &mut dyn Serial) -> u8 {
    loop {
        if let Some(byte) = port.read() {
            return byte;
        }
    }
}

/// Ein Byte lesen und in die Rahmen-Prüfsumme aufnehmen.
/// C: src/main/io/serial_4way.c:416 (`ReadByteCrc`)
fn read_crc(port: &mut dyn Serial, crc: &mut u16) -> u8 {
    let byte = read_byte(port);
    *crc = crc_xmodem_update(*crc, byte);
    byte
}

/// C: `ATMEL_DEVICE_MATCH` (src/main/io/serial_4way.c:344); `words[0]` ist little-endian
fn atmel_match(info: &[u8; 4]) -> bool {
    matches!(
        u16::from_le_bytes([info[0], info[1]]),
        0x9307 | 0x930A | 0x930F | 0x940B
    )
}

/// C: `SILABS_DEVICE_MATCH` (src/main/io/serial_4way.c:346)
fn silabs_match(info: &[u8; 4]) -> bool {
    let word = u16::from_le_bytes([info[0], info[1]]);
    word > 0xE800 && word < 0xF900
}

/// C: `ARM_DEVICE_MATCH` (src/main/io/serial_4way.c:349)
fn arm_match(info: &[u8; 4]) -> bool {
    info[1] > 0x00 && info[1] < 0x90 && info[0] == 0x06
}

impl Interface {
    /// C: `SET_DISCONNECTED` — löscht nur die ersten beiden Bytes (src/main/io/serial_4way.c:187)
    fn set_disconnected(&mut self) {
        self.info[0] = 0;
        self.info[1] = 0;
    }

    /// Mit dem Regler an `self.esc` verbinden und die Betriebsart merken.
    /// Mit SimonK zuerst `Simonk::connect`, dann BLHeli, je dreimal, ausser die
    /// Betriebsart ist ARM; ohne SimonK nur BLHeli.
    /// C: src/main/io/serial_4way.c:352 (`Connect`)
    fn connect(&mut self, line: &mut dyn EscLine, with_simonk: bool) -> bool {
        for _ in 0..3 {
            if with_simonk && self.mode != mode::ARM {
                let stk_ok = {
                    let mut link = Link {
                        line: &mut *line,
                        esc: self.esc,
                        info: self.info,
                    };
                    let ok = self.simonk.connect(&mut link);
                    self.info = link.info;
                    ok
                };
                if stk_ok && atmel_match(&self.info) {
                    self.mode = mode::SIMONK;
                    return true;
                }
            }
            let bl_ok = {
                let mut link = Link {
                    line: &mut *line,
                    esc: self.esc,
                    info: self.info,
                };
                let ok = blheli::connect(&mut link, with_simonk);
                self.info = link.info;
                ok
            };
            if bl_ok {
                if silabs_match(&self.info) {
                    self.mode = mode::SILABS;
                    return true;
                }
                if atmel_match(&self.info) {
                    self.mode = mode::ATMEL;
                    return true;
                }
                if arm_match(&self.info) {
                    self.mode = mode::ARM;
                    return true;
                }
            }
        }
        false
    }

    /// Bedient `port`, bis der Rechner die Durchleitung verlässt. `esc_count`: Zahl der
    /// Motorleitungen, `with_simonk`: `USE_SERIAL_4WAY_SK_BOOTLOADER`. Der Aufrufer hat
    /// die Motoren angehalten und die Leitungen auf Eingang gestellt und gibt sie danach
    /// zurück. C: src/main/io/serial_4way.c:445 (`esc4wayProcess`)
    pub fn process(
        &mut self,
        port: &mut dyn Serial,
        line: &mut dyn EscLine,
        esc_count: u8,
        with_simonk: bool,
    ) {
        let mut param_buf = [0u8; 256];

        loop {
            // C: do { CRC_in.word = 0; ReadByteCrc(&ESC, 0); } while (ESC != cmd_Local_Escape);
            // Die Prüfsumme beginnt mit jedem wartenden Byte neu.
            let mut crc_in: u16 = loop {
                let byte = read_byte(port);
                let crc = crc_xmodem_update(0, byte);
                if byte == CMD_LOCAL_ESCAPE {
                    break crc;
                }
            };
            // C: RX_LED_ON — LED1 ist nie definiert, beide Leuchten sind LED0
            line.led(true);

            // C: Dummy.word = 0; O_PARAM = &Dummy.bytes[0]; O_PARAM_LEN = 1
            let mut dummy = [0u8; 2];
            let mut o_param_len: u8 = 1;
            let mut o_source = Source::Dummy;
            let mut exit = false;

            let cmd = read_crc(port, &mut crc_in);
            let mut addr_h = read_crc(port, &mut crc_in);
            let mut addr_l = read_crc(port, &mut crc_in);
            let i_param_len = read_crc(port, &mut crc_in);

            // C: do { ReadByteCrc(InBuff++, …) } while (--i > 0 && !timedOut);
            // der uint8_t-Zähler macht aus Länge 0 genau 256 Bytes.
            let mut remaining = i_param_len;
            for slot in param_buf.iter_mut() {
                *slot = read_crc(port, &mut crc_in);
                remaining = remaining.wrapping_sub(1);
                if remaining == 0 {
                    break;
                }
            }

            // C: for (int8_t i = 1; i >= 0; i--) ReadByte(&CRC_check.bytes[i], …);
            // hohes Byte zuerst, die Prüfsummenbytes zählen nicht mit.
            let crc_hi = read_byte(port);
            let crc_lo = read_byte(port);

            let mut ack_out = if u16::from_be_bytes([crc_hi, crc_lo]) == crc_in {
                ACK_OK
            } else {
                ACK_I_INVALID_CRC
            };

            // C: TX_LED_ON — ebenfalls LED0
            line.led(true);

            if ack_out == ACK_OK {
                // C: ioMem.D_PTR_I = ParamBuf; ioMem.D_NUM_BYTES wird in C je Fall
                // gesetzt, bevor es gelesen wird, darum genügt hier eine lokale Variable.
                match cmd {
                    CMD_INTERFACE_TEST_ALIVE => {
                        // C: isMcuConnected()
                        if self.info[0] > 0 {
                            match self.mode {
                                mode::SILABS | mode::ATMEL | mode::ARM => {
                                    let mut link = Link {
                                        line: &mut *line,
                                        esc: self.esc,
                                        info: self.info,
                                    };
                                    let ok = blheli::keep_alive(&mut link);
                                    self.info = link.info;
                                    if !ok {
                                        ack_out = ACK_D_GENERAL_ERROR;
                                    }
                                }
                                mode::SIMONK if with_simonk => {
                                    let mut link = Link {
                                        line: &mut *line,
                                        esc: self.esc,
                                        info: self.info,
                                    };
                                    let ok = self.simonk.sign_on(&mut link);
                                    self.info = link.info;
                                    if !ok {
                                        ack_out = ACK_D_GENERAL_ERROR;
                                    }
                                }
                                _ => {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            if ack_out != ACK_OK {
                                self.set_disconnected();
                            }
                        }
                    }
                    CMD_PROTOCOL_GET_VERSION => {
                        dummy[0] = PROTOCOL_VERSION;
                    }
                    CMD_INTERFACE_GET_NAME => {
                        o_param_len = INTERFACE_NAME.len() as u8;
                        o_source = Source::Name;
                    }
                    CMD_INTERFACE_GET_VERSION => {
                        o_param_len = 2;
                        dummy[0] = VERSION_HI;
                        dummy[1] = VERSION_LO;
                    }
                    CMD_INTERFACE_EXIT => {
                        exit = true;
                    }
                    CMD_INTERFACE_SET_MODE => {
                        let requested = param_buf[0];
                        // C: mit beiden Bootloadern 1..=4, mit nur BLHeli 1, 2 und 4
                        let allowed = if with_simonk {
                            (mode::SILABS..=mode::ARM).contains(&requested)
                        } else {
                            (requested <= mode::ATMEL || requested == mode::ARM)
                                && requested >= mode::SILABS
                        };
                        if allowed {
                            self.mode = requested;
                        } else {
                            ack_out = ACK_I_INVALID_PARAM;
                        }
                    }
                    CMD_DEVICE_RESET => {
                        let channel = param_buf[0];
                        if channel < esc_count {
                            // C: Channel may change here
                            self.esc = channel;
                            let reboot = addr_l == 1;
                            // C: Restart nur in den BLHeli-Betriebsarten; imSK und
                            // alle anderen Betriebsarten tun nichts (kein default).
                            if matches!(self.mode, mode::SILABS | mode::ATMEL | mode::ARM) {
                                {
                                    let mut link = Link {
                                        line: &mut *line,
                                        esc: self.esc,
                                        info: self.info,
                                    };
                                    blheli::restart(&mut link);
                                    self.info = link.info;
                                }
                                if reboot {
                                    // C: ESC_OUTPUT, setEscLo, 300 ms tief, setEscHi, ESC_INPUT
                                    line.set_output(self.esc, true);
                                    line.set(self.esc, false);
                                    let start = line.millis();
                                    while line.millis().wrapping_sub(start) < 300 {}
                                    line.set(self.esc, true);
                                    line.set_output(self.esc, false);
                                }
                            }
                            self.set_disconnected();
                        } else {
                            ack_out = ACK_I_INVALID_CHANNEL;
                        }
                    }
                    CMD_DEVICE_INIT_FLASH => {
                        self.set_disconnected();
                        let channel = param_buf[0];
                        if channel < esc_count {
                            // C: Channel may change here
                            self.esc = channel;
                            o_param_len = DEVICE_INFO_SIZE;
                            o_source = Source::Info;
                            if self.connect(&mut *line, with_simonk) {
                                self.info[INTF_MODE_IDX] = self.mode;
                            } else {
                                self.set_disconnected();
                                ack_out = ACK_D_GENERAL_ERROR;
                            }
                        } else {
                            ack_out = ACK_I_INVALID_CHANNEL;
                        }
                    }
                    CMD_DEVICE_ERASE_ALL => {
                        // C: der Fall existiert nur mit USE_SERIAL_4WAY_SK_BOOTLOADER
                        if with_simonk && self.mode == mode::SIMONK {
                            let mut link = Link {
                                line: &mut *line,
                                esc: self.esc,
                                info: self.info,
                            };
                            let ok = self.simonk.chip_erase(&mut link);
                            self.info = link.info;
                            if !ok {
                                ack_out = ACK_D_GENERAL_ERROR;
                            }
                        } else {
                            ack_out = ACK_I_INVALID_CMD;
                        }
                    }
                    CMD_DEVICE_PAGE_ERASE => {
                        match self.mode {
                            mode::SILABS | mode::ARM => {
                                dummy[0] = param_buf[0];
                                let page = dummy[0];
                                // C: Adresse = Seite * 1024 (ARM) bzw. Seite * 512
                                addr_h = if self.mode == mode::ARM {
                                    page << 2
                                } else {
                                    page << 1
                                };
                                addr_l = 0;
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = blheli::page_erase(&mut link, [addr_h, addr_l]);
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            _ => {
                                ack_out = ACK_I_INVALID_CMD;
                            }
                        }
                    }
                    CMD_DEVICE_READ => {
                        let len = param_buf[0];
                        match self.mode {
                            mode::SILABS | mode::ATMEL | mode::ARM => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = blheli::read_flash(
                                    &mut link,
                                    self.mode,
                                    [addr_h, addr_l],
                                    len,
                                    &mut param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            mode::SIMONK if with_simonk => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = self.simonk.read_flash(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &mut param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            _ => {
                                ack_out = ACK_I_INVALID_CMD;
                            }
                        }
                        if ack_out == ACK_OK {
                            o_param_len = len;
                            o_source = Source::ParamBuf;
                        }
                    }
                    CMD_DEVICE_READ_EEPROM => {
                        let len = param_buf[0];
                        match self.mode {
                            mode::ATMEL => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = blheli::read_eeprom(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &mut param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            mode::SIMONK if with_simonk => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = self.simonk.read_eeprom(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &mut param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            _ => {
                                ack_out = ACK_I_INVALID_CMD;
                            }
                        }
                        if ack_out == ACK_OK {
                            o_param_len = len;
                            o_source = Source::ParamBuf;
                        }
                    }
                    CMD_DEVICE_WRITE => {
                        let len = i_param_len;
                        match self.mode {
                            mode::SILABS | mode::ATMEL | mode::ARM => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = blheli::write_flash(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            mode::SIMONK if with_simonk => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = self.simonk.write_flash(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &param_buf,
                                );
                                self.info = link.info;
                                if !ok {
                                    ack_out = ACK_D_GENERAL_ERROR;
                                }
                            }
                            // C-FIX(F-091): C hat hier keinen default-Zweig und meldet
                            // ACK_OK, obwohl kein Byte zum Regler ging; wie beim Lesen
                            // ACK_I_INVALID_CMD melden.
                            _ => {
                                ack_out = ACK_I_INVALID_CMD;
                            }
                        }
                    }
                    CMD_DEVICE_WRITE_EEPROM => {
                        let len = i_param_len;
                        ack_out = ACK_D_GENERAL_ERROR;
                        match self.mode {
                            mode::SILABS => {
                                ack_out = ACK_I_INVALID_CMD;
                            }
                            mode::ATMEL => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = blheli::write_eeprom(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &param_buf,
                                );
                                self.info = link.info;
                                if ok {
                                    ack_out = ACK_OK;
                                }
                            }
                            mode::SIMONK if with_simonk => {
                                let mut link = Link {
                                    line: &mut *line,
                                    esc: self.esc,
                                    info: self.info,
                                };
                                let ok = self.simonk.write_eeprom(
                                    &mut link,
                                    [addr_h, addr_l],
                                    len,
                                    &param_buf,
                                );
                                self.info = link.info;
                                if ok {
                                    ack_out = ACK_OK;
                                }
                            }
                            _ => {}
                        }
                    }
                    CMD_DEVICE_VERIFY => match self.mode {
                        mode::ARM => {
                            let len = i_param_len;
                            let mut link = Link {
                                line: &mut *line,
                                esc: self.esc,
                                info: self.info,
                            };
                            let status =
                                blheli::verify_flash(&mut link, [addr_h, addr_l], len, &param_buf);
                            self.info = link.info;
                            ack_out = match status {
                                blheli::status::SUCCESS => ACK_OK,
                                blheli::status::ERROR_VERIFY => ACK_I_VERIFY_ERROR,
                                _ => ACK_D_GENERAL_ERROR,
                            };
                        }
                        _ => {
                            ack_out = ACK_I_INVALID_CMD;
                        }
                    },
                    _ => {
                        ack_out = ACK_I_INVALID_CMD;
                    }
                }
            }

            // Antwort. C: CRCout.word = 0; RX_LED_OFF; serialBeginWrite; …
            line.led(false);
            let mut crc_out: u16 = 0;
            let header = [CMD_REMOTE_ESCAPE, cmd, addr_h, addr_l, o_param_len];
            for &byte in header.iter() {
                crc_out = crc_xmodem_update(crc_out, byte);
            }
            port.write_all(&header);

            // C: do { … WriteByteCrc(*O_PARAM); O_PARAM++; i--; } while (i > 0);
            // Länge 0 bedeutet 256 Bytes.
            let count = if o_param_len == 0 {
                256
            } else {
                usize::from(o_param_len)
            };
            let data: &[u8] = match o_source {
                Source::Dummy => &dummy,
                Source::Name => INTERFACE_NAME,
                Source::Info => &self.info,
                Source::ParamBuf => &param_buf,
            };
            // Die Befehlsfälle begrenzen `count` auf die Grösse der Quelle (Dummy 2,
            // Name 9, Info 4, ParamBuf 256); `min` sichert den Zugriff dagegen ab.
            let chunk = &data[..count.min(data.len())];
            for &byte in chunk.iter() {
                crc_out = crc_xmodem_update(crc_out, byte);
            }
            port.write_all(chunk);

            crc_out = crc_xmodem_update(crc_out, ack_out);
            port.write_all(&[ack_out]);
            // C: WriteByte(CRCout.bytes[1]); WriteByte(CRCout.bytes[0]); — hohes Byte zuerst
            port.write_all(&crc_out.to_be_bytes());

            // C: TX_LED_OFF
            line.led(false);

            if exit {
                // C: esc4wayRelease(); return; — das Zurückgeben der Leitungen
                // gehört zum Aufrufer und ist hier nicht zu sehen.
                return;
            }
        }
    }
}
