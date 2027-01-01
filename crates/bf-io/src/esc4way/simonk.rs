// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_4way_stk500v2.c

//! Bootloader von SimonK-Reglern (STK500v2 über eine Leitung) ansprechen:
//! anmelden, Kennung lesen, Speicher löschen, lesen und schreiben.
//!
//! Die Uhr der Simulation läuft bei jeder Abfrage von `micros()` 1 µs weiter.
//! Darum steht jede Abfrage genau an der Stelle und in der Zahl wie in C,
//! sonst verschieben sich die Flanken.

use super::Link;

const BIT_LO_US: u32 = 32; // 32uS
const BIT_HI_US: u32 = 2 * BIT_LO_US;

const STK_BIT_TIMEOUT: u32 = 250; // micro seconds
const STK_WAIT_TICKS: u32 = 1000 / STK_BIT_TIMEOUT; // per ms
const STK_WAITCYLCES: u32 = STK_WAIT_TICKS * 35; // 35ms
const STK_WAITCYLCES_START: u32 = STK_WAIT_TICKS / 2; // 0.5 ms
const STK_WAITCYLCES_EXT: u32 = STK_WAIT_TICKS * 5000; // 5 s

// used STK message constants from ATMEL AVR - Application note
const MESSAGE_START: u8 = 0x1B;
const TOKEN: u8 = 0x0E;

const CMD_SIGN_ON: u8 = 0x01;
const CMD_LOAD_ADDRESS: u8 = 0x06;
const CMD_CHIP_ERASE_ISP: u8 = 0x12;
const CMD_PROGRAM_FLASH_ISP: u8 = 0x13;
const CMD_READ_FLASH_ISP: u8 = 0x14;
const CMD_PROGRAM_EEPROM_ISP: u8 = 0x15;
const CMD_READ_EEPROM_ISP: u8 = 0x16;
const CMD_SPI_MULTI: u8 = 0x1D;

const STATUS_CMD_OK: u8 = 0x00;

/// C: `CmdFlashEepromRead`
const CMD_FLASH_EEPROM_READ: u8 = 0xA0;
/// C: `signature_r`
const SIGNATURE_R: u8 = 0x30;

/// Zustand über mehrere Pakete. C: SeqNumber, StkCmd, LastBitTime, HiLoTsh, ckSumIn, ckSumOut
/// sowie das statische `StkInBuf` aus src/main/io/serial_4way_stk500v2.c:46-63.
#[derive(Default)]
pub struct Simonk {
    /// C: `StkInBuf` — behält alte Werte über Aufrufe hinweg (C-COMPAT):
    /// eine kurze Antwort auf die Kennungsabfrage wertet Reste der vorigen aus.
    stk_in_buf: [u8; 16],
    /// C: `LastBitTime`
    last_bit_time: u32,
    /// C: `HiLoTsh`
    hi_lo_tsh: u32,
    /// C: `SeqNumber`
    seq_number: u8,
    /// C: `StkCmd`
    stk_cmd: u8,
    /// C: `ckSumIn`
    ck_sum_in: u8,
    /// C: `ckSumOut`
    ck_sum_out: u8,
}

/// Wartet, bis die Leitung tief ist. `false` bei Zeitüberschreitung.
/// C: src/main/io/serial_4way_stk500v2.c:54 (`WaitPinLo`)
///
/// C-FIX(F-093): `micros() > timeout_timer` wird zum Vergleich der Differenz
/// mit Vorzeichen, damit das Warten auch über den Überlauf der Uhr hinaus dauert.
fn wait_pin_lo(link: &mut Link, timeout_timer: u32) -> bool {
    while link.is_high() {
        let now = link.line.micros();
        if (now.wrapping_sub(timeout_timer) as i32) > 0 {
            return false;
        }
    }
    true
}

/// Wartet, bis die Leitung hoch ist. `false` bei Zeitüberschreitung.
/// C: src/main/io/serial_4way_stk500v2.c:55 (`WaitPinHi`)
///
/// C-FIX(F-093): wie [`wait_pin_lo`].
fn wait_pin_hi(link: &mut Link, timeout_timer: u32) -> bool {
    while !link.is_high() {
        let now = link.line.micros();
        if (now.wrapping_sub(timeout_timer) as i32) > 0 {
            return false;
        }
    }
    true
}

impl Simonk {
    /// Ein Byte senden. C: src/main/io/serial_4way_stk500v2.c:90 (`StkSendByte`)
    fn send_byte(&mut self, link: &mut Link, dat: u8) {
        self.ck_sum_out ^= dat;
        let mut dat = dat;
        for _ in 0..8 {
            if dat & 0x01 != 0 {
                // 1-bits are encoded as 64.0us high, 72.8us low (135.8us total).
                link.set(true);
                link.line.delay_us(BIT_HI_US);
                link.set(false);
                link.line.delay_us(BIT_HI_US);
            } else {
                // 0-bits are encoded as 27.8us high, 34.5us low, 34.4us high, 37.9 low (134.6us total)
                link.set(true);
                link.line.delay_us(BIT_LO_US);
                link.set(false);
                link.line.delay_us(BIT_LO_US);
                link.set(true);
                link.line.delay_us(BIT_LO_US);
                link.set(false);
                link.line.delay_us(BIT_LO_US);
            }
            dat >>= 1;
        }
    }

    /// C: src/main/io/serial_4way_stk500v2.c:115 (`StkSendPacketHeader`)
    fn send_packet_header(&mut self, link: &mut Link) {
        link.set_output(true);
        self.send_byte(link, 0xFF);
        self.send_byte(link, 0xFF);
        self.send_byte(link, 0x7F);
        self.ck_sum_out = 0;
        self.send_byte(link, MESSAGE_START);
        self.seq_number = self.seq_number.wrapping_add(1);
        self.send_byte(link, self.seq_number);
    }

    /// C: src/main/io/serial_4way_stk500v2.c:127 (`StkSendPacketFooter`)
    fn send_packet_footer(&mut self, link: &mut Link) {
        self.send_byte(link, self.ck_sum_out);
        link.set(true);
        link.line.delay_us(BIT_LO_US);
        link.set_output(false);
    }

    /// Ein Bit empfangen. `None` entspricht dem C-Rückgabewert -1 (Zeitüberschreitung).
    /// C: src/main/io/serial_4way_stk500v2.c:136 (`ReadBit`)
    fn read_bit(&mut self, link: &mut Link) -> Option<bool> {
        let btimer = link.line.micros();
        let mut timeout_timer = btimer.wrapping_add(STK_BIT_TIMEOUT);
        if !wait_pin_lo(link, timeout_timer) || !wait_pin_hi(link, timeout_timer) {
            return None;
        }
        self.last_bit_time = link.line.micros().wrapping_sub(btimer);
        if self.last_bit_time <= self.hi_lo_tsh {
            timeout_timer = timeout_timer.wrapping_add(STK_BIT_TIMEOUT);
            if !wait_pin_lo(link, timeout_timer) || !wait_pin_hi(link, timeout_timer) {
                return None;
            }
            // lo-bit
            Some(false)
        } else {
            Some(true)
        }
    }

    /// Ein Byte empfangen. Bei Misserfolg bleibt das Zielbyte unverändert,
    /// wie in C; es enthält dann die bis dahin gelesenen Bits.
    /// C: src/main/io/serial_4way_stk500v2.c:156 (`ReadByte`)
    fn read_byte(&mut self, link: &mut Link, bt: &mut u8) -> bool {
        *bt = 0;
        for i in 0..8 {
            match self.read_bit(link) {
                None => return false,
                Some(true) => *bt |= 1 << i,
                Some(false) => {}
            }
        }
        self.ck_sum_in ^= *bt;
        true
    }

    /// C: src/main/io/serial_4way_stk500v2.c:172 (`StkReadLeader`)
    fn stk_read_leader(&mut self, link: &mut Link) -> bool {
        // Reset learned timing
        self.hi_lo_tsh = BIT_HI_US + BIT_LO_US;

        // Wait for the first bit
        let mut waitcycl: u32 =
            if self.stk_cmd == CMD_PROGRAM_EEPROM_ISP || self.stk_cmd == CMD_CHIP_ERASE_ISP {
                STK_WAITCYLCES_EXT
            } else if self.stk_cmd == CMD_SIGN_ON {
                STK_WAITCYLCES_START
            } else {
                STK_WAITCYLCES
            };
        while waitcycl > 0 {
            // check is not timeout
            if self.read_bit(link).is_some() {
                break;
            }
            waitcycl -= 1;
        }

        // Skip the first bits
        if waitcycl == 0 {
            return false;
        }

        for _ in 0..10 {
            if self.read_bit(link).is_none() {
                return false;
            }
        }

        // learn timing
        self.hi_lo_tsh = (self.last_bit_time >> 1) + (self.last_bit_time >> 2);

        // Read until we get a 0 bit
        loop {
            match self.read_bit(link) {
                None => return false,
                Some(true) => {}
                Some(false) => break,
            }
        }
        true
    }

    /// Ein Antwortpaket empfangen, Daten nach `buf`.
    /// C: src/main/io/serial_4way_stk500v2.c:216 (`StkRcvPacket`)
    ///
    /// C-FIX(F-092): Bytes hinter dem Ende von `buf` werden gelesen und zählen
    /// für die Prüfsumme, werden aber verworfen, statt über den Puffer hinaus
    /// zu schreiben. Das Ergebnis bleibt `true`, wenn die Prüfsumme stimmt.
    ///
    /// Die Längenbytes und die Prüfsumme liest C ohne Prüfung auf
    /// Zeitüberschreitung; das Byte enthält dann die bis dahin gelesenen Bits.
    /// So übernommen. Bei Länge 1 kommen keine Daten (C rechnet `Len.word - 2`
    /// in `int`, das ergibt -1).
    fn stk_rcv_packet(&mut self, link: &mut Link, buf: &mut [u8]) -> bool {
        if !self.stk_read_leader(link) {
            return false;
        }
        self.ck_sum_in = 0;
        let mut bt = 0u8;
        if !self.read_byte(link, &mut bt) || bt != MESSAGE_START {
            return false;
        }
        if !self.read_byte(link, &mut bt) || bt != self.seq_number {
            return false;
        }
        let mut len_hi = 0u8;
        self.read_byte(link, &mut len_hi);
        if len_hi > 1 {
            return false;
        }
        let mut len_lo = 0u8;
        self.read_byte(link, &mut len_lo);
        if len_lo < 1 {
            return false;
        }
        if !self.read_byte(link, &mut bt) || bt != TOKEN {
            return false;
        }
        if !self.read_byte(link, &mut bt) || bt != self.stk_cmd {
            return false;
        }
        if !self.read_byte(link, &mut bt) || bt != STATUS_CMD_OK {
            return false;
        }
        let len_word = u16::from_le_bytes([len_lo, len_hi]);
        let data_len = (i32::from(len_word) - 2).max(0) as usize;
        for index in 0..data_len {
            let mut byte = 0u8;
            let ok = self.read_byte(link, &mut byte);
            // C-FIX(F-092): nur schreiben, wenn der Puffer Platz hat
            if let Some(slot) = buf.get_mut(index) {
                *slot = byte;
            }
            if !ok {
                return false;
            }
        }
        self.read_byte(link, &mut bt);
        self.ck_sum_in == 0
    }

    /// `StkRcvPacket` mit `StkInBuf` als Ziel. Das Feld behält seine alten Werte
    /// wie der statische Puffer in C (C-COMPAT).
    fn rcv_into_stk_in_buf(&mut self, link: &mut Link) -> bool {
        let mut buf = core::mem::take(&mut self.stk_in_buf);
        let ok = self.stk_rcv_packet(link, &mut buf);
        self.stk_in_buf = buf;
        ok
    }

    /// C: src/main/io/serial_4way_stk500v2.c:247 (`_CMD_SPI_MULTI_EX`)
    ///
    /// Rückgabe: ob das Antwortpaket gelang, und — nur bei erfüllten Prüfungen —
    /// das Ergebnisbyte (C schreibt es durch den Zeiger `ResByte`, sonst bleibt
    /// das Ziel unverändert).
    fn cmd_spi_multi_ex(
        &mut self,
        link: &mut Link,
        cmd: u8,
        adr_hi: u8,
        adr_lo: u8,
    ) -> (bool, Option<u8>) {
        self.stk_cmd = CMD_SPI_MULTI;
        self.send_packet_header(link);
        self.send_byte(link, 0); // hi byte Msg len
        self.send_byte(link, 8); // lo byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, CMD_SPI_MULTI);
        self.send_byte(link, 4); // NumTX
        self.send_byte(link, 4); // NumRX
        self.send_byte(link, 0); // RxStartAdr
        self.send_byte(link, cmd); // {TxData} Cmd
        self.send_byte(link, adr_hi); // {TxData} AdrHi
        self.send_byte(link, adr_lo); // {TxData} AdrLoch
        self.send_byte(link, 0); // {TxData} 0
        self.send_packet_footer(link);
        if self.rcv_into_stk_in_buf(link) {
            // NumRX + 3
            let buf = &self.stk_in_buf;
            let byte = (buf[0] == 0x00 && (buf[1] == cmd || buf[1] == 0x00) && buf[2] == 0x00)
                .then(|| buf[3]);
            (true, byte)
        } else {
            (false, None)
        }
    }

    /// Adresse setzen, überspringt 0xFFFF. `addr`: hohes Byte zuerst.
    /// C: src/main/io/serial_4way_stk500v2.c:272 (`_CMD_LOAD_ADDRESS`)
    fn cmd_load_address(&mut self, link: &mut Link, addr: [u8; 2]) -> bool {
        // ignore 0xFFFF
        // assume address is set before and we read or write the immediately following package
        if addr[0] == 0xFF && addr[1] == 0xFF {
            return true;
        }
        self.stk_cmd = CMD_LOAD_ADDRESS;
        self.send_packet_header(link);
        self.send_byte(link, 0); // hi byte Msg len
        self.send_byte(link, 5); // lo byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, CMD_LOAD_ADDRESS);
        self.send_byte(link, 0);
        self.send_byte(link, 0);
        self.send_byte(link, addr[0]);
        self.send_byte(link, addr[1]);
        self.send_packet_footer(link);
        self.rcv_into_stk_in_buf(link)
    }

    /// Lesen vom Flash oder EEPROM. `len` 0 bedeutet 256. Die Antwort geht in
    /// `buf` (C: `pMem->D_PTR_I`), `stk_cmd` steht schon fest.
    /// C: src/main/io/serial_4way_stk500v2.c:291 (`_CMD_READ_MEM_ISP`)
    fn cmd_read_mem(&mut self, link: &mut Link, len: u8, buf: &mut [u8]) -> bool {
        let len_hi = if len > 0 { 0 } else { 1 };
        self.send_packet_header(link);
        self.send_byte(link, 0); // hi byte Msg len
        self.send_byte(link, 4); // lo byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, self.stk_cmd);
        self.send_byte(link, len_hi);
        self.send_byte(link, len);
        self.send_byte(link, CMD_FLASH_EEPROM_READ);
        self.send_packet_footer(link);
        self.stk_rcv_packet(link, buf)
    }

    /// Schreiben in den Flash oder das EEPROM. `len` 0 bedeutet 256.
    /// C: src/main/io/serial_4way_stk500v2.c:311 (`_CMD_PROGRAM_MEM_ISP`)
    fn cmd_program_mem(&mut self, link: &mut Link, len: u8, buf: &[u8; 256]) -> bool {
        let len_lo = len;
        let (len_hi, len_word): (u8, u16) = if len_lo != 0 {
            (0, u16::from(len_lo) + 10)
        } else {
            (1, 256 + 10)
        };
        let len_bytes = len_word.to_le_bytes();
        self.send_packet_header(link);
        self.send_byte(link, len_bytes[1]); // high byte Msg len
        self.send_byte(link, len_bytes[0]); // low byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, self.stk_cmd);
        self.send_byte(link, len_hi);
        self.send_byte(link, len_lo);
        self.send_byte(link, 0); // mode
        self.send_byte(link, 0); // delay
        self.send_byte(link, 0); // cmd1
        self.send_byte(link, 0); // cmd2
        self.send_byte(link, 0); // cmd3
        self.send_byte(link, 0); // poll1
        self.send_byte(link, 0); // poll2
        let count = if len_lo == 0 {
            256
        } else {
            usize::from(len_lo)
        };
        for &byte in buf.iter().take(count) {
            self.send_byte(link, byte);
        }
        self.send_packet_footer(link);
        self.rcv_into_stk_in_buf(link)
    }

    /// C: src/main/io/serial_4way_stk500v2.c:346 (`Stk_SignOn`)
    pub fn sign_on(&mut self, link: &mut Link) -> bool {
        self.stk_cmd = CMD_SIGN_ON;
        self.send_packet_header(link);
        self.send_byte(link, 0); // hi byte Msg len
        self.send_byte(link, 1); // lo byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, CMD_SIGN_ON);
        self.send_packet_footer(link);
        self.rcv_into_stk_in_buf(link)
    }

    /// C: src/main/io/serial_4way_stk500v2.c:358 (`Stk_ConnectEx`)
    ///
    /// Setzt `link.info[0..2]` (Kennung, niederes Byte zuerst), nur bei
    /// erfüllten Prüfungen der Antwort.
    pub fn connect(&mut self, link: &mut Link) -> bool {
        if self.sign_on(link) {
            let (ok, byte) = self.cmd_spi_multi_ex(link, SIGNATURE_R, 0, 1);
            if ok {
                if let Some(byte) = byte {
                    link.info[1] = byte;
                }
                let (ok, byte) = self.cmd_spi_multi_ex(link, SIGNATURE_R, 0, 2);
                if ok {
                    if let Some(byte) = byte {
                        link.info[0] = byte;
                    }
                    return true;
                }
            }
        }
        false
    }

    /// C: src/main/io/serial_4way_stk500v2.c:370 (`Stk_Chip_Erase`)
    pub fn chip_erase(&mut self, link: &mut Link) -> bool {
        self.stk_cmd = CMD_CHIP_ERASE_ISP;
        self.send_packet_header(link);
        self.send_byte(link, 0); // high byte Msg len
        self.send_byte(link, 7); // low byte Msg len
        self.send_byte(link, TOKEN);
        self.send_byte(link, CMD_CHIP_ERASE_ISP);
        self.send_byte(link, 20); // ChipErase_eraseDelay atmega8
        self.send_byte(link, 0); // ChipErase_pollMethod atmega8
        self.send_byte(link, 0xAC);
        self.send_byte(link, 0x88);
        self.send_byte(link, 0x13);
        self.send_byte(link, 0x76);
        self.send_packet_footer(link);
        self.rcv_into_stk_in_buf(link)
    }

    /// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
    /// C: src/main/io/serial_4way_stk500v2.c:388 (`Stk_ReadFlash`)
    pub fn read_flash(
        &mut self,
        link: &mut Link,
        addr: [u8; 2],
        len: u8,
        buf: &mut [u8; 256],
    ) -> bool {
        if self.cmd_load_address(link, addr) {
            self.stk_cmd = CMD_READ_FLASH_ISP;
            return self.cmd_read_mem(link, len, buf);
        }
        false
    }

    /// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
    /// C: src/main/io/serial_4way_stk500v2.c:397 (`Stk_ReadEEprom`)
    pub fn read_eeprom(
        &mut self,
        link: &mut Link,
        addr: [u8; 2],
        len: u8,
        buf: &mut [u8; 256],
    ) -> bool {
        if self.cmd_load_address(link, addr) {
            self.stk_cmd = CMD_READ_EEPROM_ISP;
            return self.cmd_read_mem(link, len, buf);
        }
        false
    }

    /// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
    /// C: src/main/io/serial_4way_stk500v2.c:406 (`Stk_WriteFlash`)
    pub fn write_flash(
        &mut self,
        link: &mut Link,
        addr: [u8; 2],
        len: u8,
        buf: &[u8; 256],
    ) -> bool {
        if self.cmd_load_address(link, addr) {
            self.stk_cmd = CMD_PROGRAM_FLASH_ISP;
            return self.cmd_program_mem(link, len, buf);
        }
        false
    }

    /// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
    /// C: src/main/io/serial_4way_stk500v2.c:415 (`Stk_WriteEEprom`)
    pub fn write_eeprom(
        &mut self,
        link: &mut Link,
        addr: [u8; 2],
        len: u8,
        buf: &[u8; 256],
    ) -> bool {
        if self.cmd_load_address(link, addr) {
            self.stk_cmd = CMD_PROGRAM_EEPROM_ISP;
            return self.cmd_program_mem(link, len, buf);
        }
        false
    }
}
