// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_4way_avrootloader.c

//! Bootloader von BLHeli_S, BLHeli_32, AM32 und Atmel-Reglern über die Motorleitung
//! ansprechen: Bits von 52 µs, verbinden, lesen, löschen, schreiben, vergleichen.
//!
//! Die Uhr der Simulation läuft bei jeder Abfrage von `micros()` und `millis()` 1 µs
//! weiter. Darum steht jede Abfrage genau an der Stelle und in der Zahl wie in C,
//! sonst verschieben sich die Flanken.

use super::Link;

/// Status des Bootloaders. C: brSUCCESS und folgende (src/main/io/serial_4way_avrootloader.h:29)
pub mod status {
    pub const SUCCESS: u8 = 0x30;
    pub const ERROR_VERIFY: u8 = 0xC0;
    pub const ERROR_COMMAND: u8 = 0xC1;
    pub const ERROR_CRC: u8 = 0xC2;
    pub const NONE: u8 = 0xFF;
}

// Bootloader-Kommandos. C: src/main/io/serial_4way_avrootloader.c:48
const RESTART_BOOTLOADER: u8 = 0;
const CMD_PROG_FLASH: u8 = 0x01;
const CMD_ERASE_FLASH: u8 = 0x02;
const CMD_READ_FLASH_SIL: u8 = 0x03;
const CMD_VERIFY_FLASH_ARM: u8 = 0x04;
const CMD_READ_EEPROM: u8 = 0x04;
const CMD_PROG_EEPROM: u8 = 0x05;
const CMD_READ_FLASH_ATM: u8 = 0x07;
const CMD_KEEP_ALIVE: u8 = 0xFD;
const CMD_SET_ADDRESS: u8 = 0xFF;
const CMD_SET_BUFFER: u8 = 0xFE;

const START_BIT_TIMEOUT_MS: u32 = 2;

const BIT_TIME: u32 = 52; // 52uS
const BIT_TIME_HALVE: u32 = BIT_TIME >> 1; // 26uS
const BIT_TIME_3_4: u32 = BIT_TIME_HALVE + (BIT_TIME_HALVE >> 1); // 39uS
const START_BIT_TIME: u32 = BIT_TIME_3_4;

/// Wartet, bis die Uhr `btime` erreicht hat.
/// C-FIX(F-093): `while (micros() < btime)` wird zum Vergleich der Differenz mit Vorzeichen,
/// damit das Warten auch über den Überlauf der Uhr hinaus dauert.
fn wait_until(link: &mut Link, btime: u32) {
    loop {
        let now = link.line.micros();
        if (btime.wrapping_sub(now) as i32) <= 0 {
            break;
        }
    }
}

/// Ein Byte empfangen. C: src/main/io/serial_4way_avrootloader.c:77 (`suart_getc_`)
///
/// Bei Misserfolg bleibt `bt` unverändert, wie in C.
fn suart_getc(link: &mut Link, bt: &mut u8) -> bool {
    let wait_time = link.line.millis().wrapping_add(START_BIT_TIMEOUT_MS);
    while link.is_high() {
        // check for startbit begin
        let now = link.line.millis();
        // C-FIX(F-093): `(now.wrapping_sub(wait_time)) as i32 >= 0` statt `millis() >= wait_time`
        if (now.wrapping_sub(wait_time) as i32) >= 0 {
            return false;
        }
    }
    // start bit
    let start_time = link.line.micros();
    let mut btime = start_time.wrapping_add(START_BIT_TIME);
    let mut bitmask: u16 = 0;
    let mut bit: u8 = 0;
    wait_until(link, btime);
    loop {
        if link.is_high() {
            bitmask |= 1u16 << bit;
        }
        btime = btime.wrapping_add(BIT_TIME);
        bit += 1;
        if bit == 10 {
            break;
        }
        wait_until(link, btime);
    }
    // check start bit and stop bit
    if (bitmask & 1) != 0 || (bitmask & (1 << 9)) == 0 {
        return false;
    }
    *bt = (bitmask >> 1) as u8;
    true
}

/// Ein Byte senden. C: src/main/io/serial_4way_avrootloader.c:113 (`suart_putc_`)
fn suart_putc(link: &mut Link, tx_b: u8) {
    // shift out stopbit first
    let mut bitmask: u16 = (u16::from(tx_b) << 2) | 1 | (1 << 10);
    let mut btime = link.line.micros();
    loop {
        if bitmask & 1 != 0 {
            link.set(true); // 1
        } else {
            link.set(false); // 0
        }
        btime = btime.wrapping_add(BIT_TIME);
        bitmask >>= 1;
        if bitmask == 0 {
            break; // stopbit shifted out - but don't wait
        }
        wait_until(link, btime);
    }
}

/// Ein Byte in die Prüfsumme aufnehmen. C: src/main/io/serial_4way_avrootloader.c:135 (`ByteCrc`)
///
/// `CRC_16` ist in C eine Modulvariable; sie wird in `read_buf` und `send_buf` vor jedem
/// Block auf 0 gesetzt und nur dort benutzt, darum ist sie hier ein lokaler Wert.
fn byte_crc(crc: &mut u16, bt: u8) {
    let mut xb = bt;
    for _ in 0..8 {
        if (u16::from(xb & 0x01) ^ (*crc & 0x0001)) != 0 {
            *crc >>= 1;
            *crc ^= 0xA001;
        } else {
            *crc >>= 1;
        }
        xb >>= 1;
    }
}

/// Block lesen. C: src/main/io/serial_4way_avrootloader.c:150 (`BL_ReadBuf`)
///
/// `len` 0 bedeutet 256. `buf` muss Platz für so viele Bytes haben. Bis zur ersten
/// Störung gelesene Bytes bleiben im Puffer, auch wenn das Ergebnis `false` ist.
fn read_buf(link: &mut Link, buf: &mut [u8], len: u8) -> bool {
    let count = if len == 0 { 256 } else { usize::from(len) };
    let mut crc: u16 = 0;
    let mut last_ack: u8 = status::NONE;
    for slot in buf.iter_mut().take(count) {
        let mut byte = 0u8;
        if !suart_getc(link, &mut byte) {
            // goto timeout
            return last_ack == status::SUCCESS;
        }
        byte_crc(&mut crc, byte);
        *slot = byte;
    }
    if link.connected() {
        // With CRC read 3 more
        let mut lo = 0u8;
        let mut hi = 0u8;
        if !suart_getc(link, &mut lo) {
            // goto timeout
            return last_ack == status::SUCCESS;
        }
        if !suart_getc(link, &mut hi) {
            // goto timeout
            return last_ack == status::SUCCESS;
        }
        if !suart_getc(link, &mut last_ack) {
            // goto timeout
            return last_ack == status::SUCCESS;
        }
        if crc != u16::from_le_bytes([lo, hi]) {
            last_ack = status::ERROR_CRC;
        }
    } else if !suart_getc(link, &mut last_ack) {
        // goto timeout
        return last_ack == status::SUCCESS;
    }
    last_ack == status::SUCCESS
}

/// Block senden. C: src/main/io/serial_4way_avrootloader.c:178 (`BL_SendBuf`)
///
/// Der Aufrufer reicht so viele Bytes, wie C mit `len` senden würde (0 bedeutet 256).
/// Mit verbundenem Regler trägt der Block eine Prüfsumme (niederes Byte zuerst).
fn send_buf(link: &mut Link, bytes: impl IntoIterator<Item = u8>) {
    link.set_output(true);
    let mut crc: u16 = 0;
    for byte in bytes {
        suart_putc(link, byte);
        byte_crc(&mut crc, byte);
    }
    if link.connected() {
        for byte in crc.to_le_bytes() {
            suart_putc(link, byte);
        }
    }
    link.set_output(false);
}

/// Verbinden mit dem Bootloader. `with_simonk`: Vorspann mit 12 statt 8 Nullbytes
/// (21 statt 17 Bytes). Setzt `link.info[0..3]`, prüft nur die Buchstaben `471`.
/// C: src/main/io/serial_4way_avrootloader.c:196 (`BL_ConnectEx`)
pub fn connect(link: &mut Link, with_simonk: bool) -> bool {
    // x * 0 + 9
    const BOOT_INIT: [u8; 17] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0x0D, b'B', b'L', b'H', b'e', b'l', b'i', 0xF4, 0x7D,
    ];
    const BOOT_INIT_SIMONK: [u8; 21] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0D, b'B', b'L', b'H', b'e', b'l', b'i', 0xF4, 0x7D,
    ];
    let boot_init: &[u8] = if with_simonk {
        &BOOT_INIT_SIMONK
    } else {
        &BOOT_INIT
    };
    send_buf(link, boot_init.iter().copied());
    // Format = BootMsg("471c") SIGNATURE_001, SIGNATURE_002, BootVersion (always 6), BootPages (,ACK)
    let mut boot_info = [0u8; 8];
    if !read_buf(link, &mut boot_info, 8) {
        return false;
    }
    // BootInfo has no CRC (ACK byte already analyzed...)
    // Check only the first 3 letters -> 471x OK
    if boot_info[0] != b'4' || boot_info[1] != b'7' || boot_info[2] != b'1' {
        return false;
    }
    // only 2 bytes used $1E9307 -> 0x9307
    link.info[2] = boot_info[3];
    link.info[1] = boot_info[4];
    link.info[0] = boot_info[5];
    true
}

/// Auf einen Status warten, höchstens `timeout + 1` Versuche.
/// C: src/main/io/serial_4way_avrootloader.c:231 (`BL_GetACK`)
fn get_ack(link: &mut Link, timeout: u32) -> u8 {
    let mut last_ack = status::NONE;
    let mut timeout = timeout;
    loop {
        if suart_getc(link, &mut last_ack) {
            break;
        }
        if timeout == 0 {
            break;
        }
        timeout -= 1;
    }
    last_ack
}

/// C: src/main/io/serial_4way_avrootloader.c:240 (`BL_SendCMDKeepAlive`)
pub fn keep_alive(link: &mut Link) -> bool {
    send_buf(link, [CMD_KEEP_ALIVE, 0]);
    get_ack(link, 1) == status::ERROR_COMMAND
}

/// C: src/main/io/serial_4way_avrootloader.c:250 (`BL_SendCMDRunRestartBootloader`)
///
/// Setzt `info[0]` auf 1, bevor es sendet; der Block trägt also immer eine Prüfsumme.
pub fn restart(link: &mut Link) {
    link.info[0] = 1;
    send_buf(link, [RESTART_BOOTLOADER, 0]); // sends simply 4 x 0x00 (CRC = 00)
}

/// Adresse setzen, überspringt 0xFFFF. C: src/main/io/serial_4way_avrootloader.c:258
/// (`BL_SendCMDSetAddress`, supports only 16 bit Adr)
fn send_cmd_set_address(link: &mut Link, addr: [u8; 2]) -> bool {
    // skip if adr == 0xFFFF
    if addr[0] == 0xFF && addr[1] == 0xFF {
        return true;
    }
    send_buf(link, [CMD_SET_ADDRESS, 0, addr[0], addr[1]]);
    get_ack(link, 2) == status::SUCCESS
}

/// Puffer announce und senden. C: src/main/io/serial_4way_avrootloader.c:267 (`BL_SendCMDSetBuffer`)
fn send_cmd_set_buffer(link: &mut Link, len: u8, buf: &[u8; 256]) -> bool {
    let mut cmd = [CMD_SET_BUFFER, 0, 0, len];
    if len == 0 {
        // set high byte
        cmd[2] = 1;
    }
    send_buf(link, cmd);
    if get_ack(link, 2) != status::NONE {
        return false;
    }
    let count = if len == 0 { 256 } else { usize::from(len) };
    send_buf(link, buf.iter().copied().take(count));
    get_ack(link, 40) == status::SUCCESS
}

/// C: src/main/io/serial_4way_avrootloader.c:280 (`BL_ReadA`)
fn read_a(link: &mut Link, cmd: u8, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool {
    if send_cmd_set_address(link, addr) {
        send_buf(link, [cmd, len]);
        return read_buf(link, buf, len);
    }
    false
}

/// C: src/main/io/serial_4way_avrootloader.c:290 (`BL_WriteA`)
fn write_a(
    link: &mut Link,
    cmd: u8,
    addr: [u8; 2],
    len: u8,
    buf: &[u8; 256],
    timeout: u32,
) -> bool {
    if send_cmd_set_address(link, addr) {
        if !send_cmd_set_buffer(link, len, buf) {
            return false;
        }
        send_buf(link, [cmd, 0x01]);
        return get_ack(link, timeout) == status::SUCCESS;
    }
    false
}

/// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
/// C: src/main/io/serial_4way_avrootloader.c:301 (`BL_ReadFlash`)
pub fn read_flash(link: &mut Link, mode: u8, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool {
    if mode == super::mode::ATMEL {
        read_a(link, CMD_READ_FLASH_ATM, addr, len, buf)
    } else {
        read_a(link, CMD_READ_FLASH_SIL, addr, len, buf)
    }
}

/// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
/// C: src/main/io/serial_4way_avrootloader.c:310 (`BL_ReadEEprom`)
pub fn read_eeprom(link: &mut Link, addr: [u8; 2], len: u8, buf: &mut [u8; 256]) -> bool {
    read_a(link, CMD_READ_EEPROM, addr, len, buf)
}

/// C: src/main/io/serial_4way_avrootloader.c:315 (`BL_PageErase`)
pub fn page_erase(link: &mut Link, addr: [u8; 2]) -> bool {
    if send_cmd_set_address(link, addr) {
        send_buf(link, [CMD_ERASE_FLASH, 0x01]);
        return get_ack(link, 3000 / START_BIT_TIMEOUT_MS) == status::SUCCESS;
    }
    false
}

/// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
/// C: src/main/io/serial_4way_avrootloader.c:325 (`BL_WriteEEprom`)
pub fn write_eeprom(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool {
    write_a(
        link,
        CMD_PROG_EEPROM,
        addr,
        len,
        buf,
        3000 / START_BIT_TIMEOUT_MS,
    )
}

/// `addr`: hohes Byte zuerst. `len` 0 bedeutet 256.
/// C: src/main/io/serial_4way_avrootloader.c:330 (`BL_WriteFlash`)
pub fn write_flash(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> bool {
    write_a(
        link,
        CMD_PROG_FLASH,
        addr,
        len,
        buf,
        500 / START_BIT_TIMEOUT_MS,
    )
}

/// Status, 0 wenn Adresse oder Puffer misslingt. `addr`: hohes Byte zuerst, `len` 0 bedeutet 256.
/// C: src/main/io/serial_4way_avrootloader.c:335 (`BL_VerifyFlash`)
pub fn verify_flash(link: &mut Link, addr: [u8; 2], len: u8, buf: &[u8; 256]) -> u8 {
    if send_cmd_set_address(link, addr) {
        if !send_cmd_set_buffer(link, len, buf) {
            return 0;
        }
        send_buf(link, [CMD_VERIFY_FLASH_ARM, 0x01]);
        return get_ack(link, 40 / START_BIT_TIMEOUT_MS);
    }
    0
}
