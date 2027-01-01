// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/sdcard_spi.c
//! Speicherkarte am SPI: Einrichtung und Blockzugriff laufen im Hintergrund weiter,
//! Byte für Byte wie das C-Original an derselben simulierten Karte.

use bf_hal_api::sdcard::{Card, CardBus, CardStatus, Completion, BLOCK};

/// C: SDCARD_MAX_SPI_INIT_CLK_HZ (sdcard_spi.c:52)
const INIT_CLOCK_HZ: u32 = 400_000;
/// C: SDCARD_MAX_SPI_CLK_HZ (sdcard_spi.c:55)
const MAX_CLOCK_HZ: u32 = 25_000_000;
/// C: SDCARD_INIT_NUM_DUMMY_BYTES (sdcard_spi.c:44)
const INIT_DUMMY_BYTES: usize = 10;
/// C: SDCARD_MAXIMUM_BYTE_DELAY_FOR_CMD_REPLY (sdcard_spi.c:45)
const MAX_BYTE_DELAY: i8 = 8;
/// C: SDCARD_TIMEOUT_READ_MSEC (sdcard_standard.h:241)
const TIMEOUT_READ_MS: u32 = 100;
/// C: SDCARD_TIMEOUT_WRITE_MSEC (sdcard_standard.h:242)
const TIMEOUT_WRITE_MS: u32 = 250;
/// C: SDCARD_TIMEOUT_INIT_MILLIS (sdcard_impl.h:37)
const TIMEOUT_INIT_MS: u32 = 1000;
/// C: SDCARD_MAX_CONSECUTIVE_FAILURES (sdcard_impl.h:38)
const MAX_FAILURES: u8 = 8;
/// C: SDCARD_IDLE_TOKEN (sdcard_standard.h:197)
const IDLE_TOKEN: u8 = 0xFF;
/// C: SDCARD_SINGLE_BLOCK_READ_START_TOKEN (sdcard_standard.h:198)
const READ_START_TOKEN: u8 = 0xFE;
/// C: SDCARD_SINGLE_BLOCK_WRITE_START_TOKEN (sdcard_standard.h:199)
const SINGLE_WRITE_TOKEN: u8 = 0xFE;
/// C: SDCARD_MULTIPLE_BLOCK_WRITE_START_TOKEN (sdcard_standard.h:200)
const MULTI_WRITE_TOKEN: u8 = 0xFC;
/// C: SDCARD_MULTIPLE_BLOCK_WRITE_STOP_TOKEN (sdcard_standard.h:201)
const MULTI_STOP_TOKEN: u8 = 0xFD;
/// C: SDCARD_R1_STATUS_BIT_IDLE (sdcard_standard.h:205)
const R1_IDLE: u8 = 0x01;
/// C: SDCARD_R1_STATUS_BIT_ILLEGAL_COMMAND (sdcard_standard.h:207)
const R1_ILLEGAL_COMMAND: u8 = 0x04;
/// C: SDCARD_IF_COND_CHECK_PATTERN (sdcard_spi.c:46)
const IF_COND_PATTERN: u8 = 0xAB;
/// C: SDCARD_COMMAND_GO_IDLE_STATE (sdcard_standard.h:224)
const CMD_GO_IDLE_STATE: u8 = 0;
/// C: SDCARD_COMMAND_SEND_IF_COND (sdcard_standard.h:226)
const CMD_SEND_IF_COND: u8 = 8;
/// C: SDCARD_COMMAND_SEND_CSD (sdcard_standard.h:227)
const CMD_SEND_CSD: u8 = 9;
/// C: SDCARD_COMMAND_SEND_CID (sdcard_standard.h:228)
const CMD_SEND_CID: u8 = 10;
/// C: SDCARD_COMMAND_SET_BLOCKLEN (sdcard_standard.h:230)
const CMD_SET_BLOCKLEN: u8 = 16;
/// C: SDCARD_COMMAND_READ_SINGLE_BLOCK (sdcard_standard.h:231)
const CMD_READ_SINGLE_BLOCK: u8 = 17;
/// C: SDCARD_COMMAND_WRITE_BLOCK (sdcard_standard.h:233)
const CMD_WRITE_BLOCK: u8 = 24;
/// C: SDCARD_COMMAND_WRITE_MULTIPLE_BLOCK (sdcard_standard.h:234)
const CMD_WRITE_MULTIPLE_BLOCK: u8 = 25;
/// C: SDCARD_COMMAND_APP_CMD (sdcard_standard.h:235)
const CMD_APP_CMD: u8 = 55;
/// C: SDCARD_COMMAND_READ_OCR (sdcard_standard.h:236)
const CMD_READ_OCR: u8 = 58;
/// C: SDCARD_ACOMMAND_SEND_OP_COND (sdcard_standard.h:238)
const ACMD_SEND_OP_COND: u8 = 41;
/// C: SDCARD_ACOMMAND_SET_WR_BLOCK_ERASE_COUNT (sdcard_standard.h:239)
const ACMD_SET_WR_BLOCK_ERASE_COUNT: u8 = 23;

/// C: sdcardState_e (sdcard_impl.h:42), gleiche Reihenfolge
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CardState {
    NotPresent,
    Reset,
    InitInProgress,
    ReceiveCid,
    Ready,
    Reading,
    SendingWrite,
    WaitingForWrite,
    WritingMultiple,
    StoppingMultiple,
}

/// C: sdcardMetadata_t (sdcard.h:28) ohne die Grösse
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardInfo {
    pub manufacturer: u8,
    pub oem: u16,
    pub product: [u8; 5],
    pub revision: (u8, u8),
    pub serial: u32,
    pub year: u16,
    pub month: u8,
}

/// C: sdcardReceiveBlockStatus_e (sdcard_spi.c:336)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receive {
    Success,
    InProgress,
    Error,
}

/// C: sdcard_t (sdcard_impl.h:57), ohne Pins, DMA und Profiling
pub struct SpiCard<B: CardBus> {
    pub bus: B,
    pub state: CardState,
    /// C: sdcard.failureCount
    pub failures: u8,
    /// C: sdcard.version
    pub version: u8,
    /// C: sdcard.highCapacity
    pub high_capacity: bool,
    /// C: sdcard.multiWriteBlocksRemain
    pub multi_remain: u32,
    /// C: sdcard.metadata ohne numBlocks
    pub info: CardInfo,
    /// C: sdcard.multiWriteNextBlock
    pub multi_next: u32,
    /// C: sdcard.metadata.numBlocks
    num_blocks: u32,
    /// C: sdcard.operationStartTime
    operation_start: u32,
    /// C: sdcard.idleCount
    idle_count: i8,
    /// C: sdcard.pendingOperation.blockIndex
    pending_block: u32,
    /// C: Puffer des Aufrufers, in shim-fat/sd.c `buffer`: Schreibdaten und Leseergebnis
    block_data: [u8; BLOCK],
    /// C: Aufruf des Rückrufs in sdcardSpi_poll, hier als abgelegtes Ergebnis
    completion: Option<Completion>,
}

impl<B: CardBus> SpiCard<B> {
    /// C: sdcardSpi_init (sdcard_spi.c:547)
    pub fn new(mut bus: B) -> Self {
        // Max frequency is initially 400kHz
        bus.set_max_clock(INIT_CLOCK_HZ);
        // SDCard wants 1ms minimum delay after power is applied to it
        bus.delay_ms(1000);
        // Transmit at least 74 dummy clock cycles with CS high so the SD card can start up
        bus.idle_clocks(INIT_DUMMY_BYTES);
        let operation_start = bus.now_ms();
        Self {
            bus,
            state: CardState::Reset,
            failures: 0,
            version: 0,
            high_capacity: false,
            multi_remain: 0,
            info: CardInfo::default(),
            multi_next: 0,
            num_blocks: 0,
            operation_start,
            idle_count: 0,
            pending_block: 0,
            block_data: [0; BLOCK],
            completion: None,
        }
    }

    /// C: sdcard_deselect (sdcard_spi.c:74)
    fn deselect(&mut self) {
        self.bus.release();
    }

    /// C: sdcard_reset (sdcard_spi.c:93)
    fn reset(&mut self) {
        if !self.bus.inserted() {
            self.state = CardState::NotPresent;
            return;
        }
        if self.state >= CardState::Ready {
            self.bus.set_max_clock(INIT_CLOCK_HZ);
        }
        self.failures = self.failures.wrapping_add(1);
        if self.failures >= MAX_FAILURES {
            self.state = CardState::NotPresent;
        } else {
            self.operation_start = self.bus.now_ms();
            self.state = CardState::Reset;
        }
    }

    /// C: sdcard_waitForIdle mit sdcard_callbackIdle (sdcard_spi.c:161 und 115)
    fn wait_for_idle(&mut self, max_bytes: i8) -> bool {
        self.idle_count = max_bytes;
        let mut byte = 0u8;
        loop {
            self.bus.read(core::slice::from_mut(&mut byte));
            if byte == IDLE_TOKEN {
                // Default for next call to sdcard_callbackNotIdle()
                self.idle_count = MAX_BYTE_DELAY;
                return true;
            }
            self.idle_count -= 1;
            if self.idle_count <= 0 {
                return false;
            }
        }
    }

    /// C: sdcard_waitForNonIdleByte mit sdcard_callbackNotIdle (sdcard_spi.c:187 und 138)
    fn wait_for_non_idle(&mut self, max_delay: i8) -> u8 {
        self.idle_count = max_delay;
        let mut byte = 0u8;
        loop {
            self.bus.read(core::slice::from_mut(&mut byte));
            if byte != IDLE_TOKEN {
                return byte;
            }
            let old = self.idle_count;
            self.idle_count -= 1;
            if old <= 0 {
                return byte;
            }
        }
    }

    /// C: sdcard_sendCommand (sdcard_spi.c:215) mit C-FIX(F-113): Bricht die Karte vor dem
    /// Kommando ab, sendet C es nicht und benutzt einen ungelesenen Wert als Antwort;
    /// hier ist die Antwort 0xFF, bei allen Kommandos.
    fn send_command(&mut self, code: u8, arg: u32) -> u8 {
        let command = [
            0x40 | code,
            (arg >> 24) as u8,
            (arg >> 16) as u8,
            (arg >> 8) as u8,
            arg as u8,
            // Statische CRC, gültig für CMD0 mit Argument 0 und CMD8 mit 0x1AB
            0x95,
        ];
        // Erstes Segment: auf Bereitschaft warten (sdcard_callbackIdle)
        self.idle_count = MAX_BYTE_DELAY;
        let mut idle = 0u8;
        loop {
            self.bus.read(core::slice::from_mut(&mut idle));
            if idle == IDLE_TOKEN {
                // Default for next call to sdcard_callbackNotIdle()
                self.idle_count = MAX_BYTE_DELAY;
                break;
            }
            self.idle_count -= 1;
            if self.idle_count <= 0 {
                // Abbruch: die übrigen Segmente folgen nicht (C-FIX(F-113))
                return IDLE_TOKEN;
            }
        }
        // Zweites Segment: das Kommando
        self.bus.write(&command);
        // Drittes Segment: auf die Antwort warten (sdcard_callbackNotIdle)
        let mut response = 0u8;
        loop {
            self.bus.read(core::slice::from_mut(&mut response));
            if response != IDLE_TOKEN {
                return response;
            }
            let old = self.idle_count;
            self.idle_count -= 1;
            if old <= 0 {
                return response;
            }
        }
    }

    /// C: sdcard_sendAppCommand (sdcard_spi.c:253)
    fn send_app_command(&mut self, code: u8, arg: u32) -> u8 {
        self.send_command(CMD_APP_CMD, 0);
        self.send_command(code, arg)
    }

    /// C: sdcard_receiveDataBlock mit sdcard_callbackNotIdleDataBlock (sdcard_spi.c:370 und 343).
    /// Als Funktionen der Felder, damit Puffer und Bus gleichzeitig geliehen werden können.
    fn receive_data_block(bus: &mut B, idle_count: &mut i8, buffer: &mut [u8]) -> Receive {
        *idle_count = MAX_BYTE_DELAY;
        let mut token = 0u8;
        let started = loop {
            bus.read(core::slice::from_mut(&mut token));
            if token == READ_START_TOKEN {
                break true;
            }
            if token != IDLE_TOKEN {
                break false;
            }
            let old = *idle_count;
            *idle_count -= 1;
            if old <= 0 {
                break false;
            }
        };
        if started {
            bus.read(buffer);
            // Discard trailing CRC, we don't care
            let mut crc = [0u8; 2];
            bus.read(&mut crc);
        }
        match token {
            IDLE_TOKEN => Receive::InProgress,
            READ_START_TOKEN => Receive::Success,
            _ => Receive::Error,
        }
    }

    /// C: sdcard_receiveCID (sdcard_spi.c:460)
    fn receive_cid(&mut self) -> bool {
        let mut cid = [0u8; 16];
        if Self::receive_data_block(&mut self.bus, &mut self.idle_count, &mut cid)
            != Receive::Success
        {
            return false;
        }
        self.info.manufacturer = cid[0];
        self.info.oem = (u16::from(cid[1]) << 8) | u16::from(cid[2]);
        self.info.product.copy_from_slice(&cid[3..8]);
        self.info.revision = (cid[8] >> 4, cid[8] & 0x0F);
        self.info.serial = (u32::from(cid[9]) << 24)
            | (u32::from(cid[10]) << 16)
            | (u32::from(cid[11]) << 8)
            | u32::from(cid[12]);
        self.info.year = ((u16::from(cid[13] & 0x0F) << 4) | u16::from(cid[14] >> 4)) + 2000;
        self.info.month = cid[14] & 0x0F;
        true
    }

    /// C: readBitfield (sdcard_standard.c:32): Bit 0 ist das höchste Bit des ersten Bytes.
    fn csd_field(csd: &[u8; 16], bit: usize, len: usize) -> u32 {
        let mut result = 0u32;
        let mut index = bit;
        let mut remaining = len;
        while remaining > 0 {
            let byte = csd.get(index / 8).copied().unwrap_or(0);
            let offset = index % 8;
            let take = (8 - offset).min(remaining);
            let mask = (1u32 << take) - 1;
            result = (result << take) | ((u32::from(byte) >> (8 - offset - take)) & mask);
            index += take;
            remaining -= take;
        }
        result
    }

    /// C: sdcard_fetchCSD (sdcard_spi.c:484)
    fn fetch_csd(&mut self) -> bool {
        let mut csd = [0u8; 16];
        /* The CSD command's data block should always arrive within 8 idle clock cycles (SD card spec). This is because
         * the information about card latency is stored in the CSD register itself, so we can't use that yet!
         */
        let mut success = self.send_command(CMD_SEND_CSD, 0) == 0
            && Self::receive_data_block(&mut self.bus, &mut self.idle_count, &mut csd)
                == Receive::Success
            && Self::csd_field(&csd, 127, 1) == 1;
        if success {
            match Self::csd_field(&csd, 0, 2) {
                // SDCARD_CSD_STRUCTURE_VERSION_1
                0 => {
                    // Block size in bytes (doesn't have to be 512)
                    let read_block_len = 1u32 << Self::csd_field(&csd, 44, 4);
                    let block_count_mult = 1u32 << (Self::csd_field(&csd, 78, 3) + 2);
                    let block_count = (Self::csd_field(&csd, 54, 12) + 1) * block_count_mult;
                    // We could do this in 32 bits but it makes the 2GB case awkward
                    let capacity_bytes = u64::from(block_count) * u64::from(read_block_len);
                    // Re-express that capacity (max 2GB) in our standard 512-byte block size
                    self.num_blocks = (capacity_bytes / BLOCK as u64) as u32;
                }
                // SDCARD_CSD_STRUCTURE_VERSION_2
                1 => {
                    self.num_blocks = Self::csd_field(&csd, 58, 22)
                        .wrapping_add(1)
                        .wrapping_mul(1024);
                }
                _ => success = false,
            }
        }
        self.deselect();
        success
    }

    /// C: sdcard_checkInitDone (sdcard_spi.c:529)
    fn check_init_done(&mut self) -> bool {
        // Version 2: We support high capacity cards
        let arg = if self.version == 2 { 1 << 30 } else { 0 };
        let status = self.send_app_command(ACMD_SEND_OP_COND, arg);
        self.deselect();
        // When card init is complete, the idle bit in the response becomes zero.
        status == 0
    }

    /// C: sdcard_validateInterfaceCondition (sdcard_spi.c:264)
    fn validate_interface_condition(&mut self) -> bool {
        self.version = 0;
        let status = self.send_command(
            CMD_SEND_IF_COND,
            (0x01u32 << 8) | u32::from(IF_COND_PATTERN),
        );
        // Don't deselect the card right away, because we'll want to read the rest of its reply if it's a V2 card
        if status == (R1_ILLEGAL_COMMAND | R1_IDLE) {
            // V1 cards don't support this command
            self.version = 1;
        } else if status == R1_IDLE {
            let mut reply = [0u8; 4];
            self.bus.read(&mut reply);
            /*
             * We don't bother to validate the SDCard's operating voltage range since the spec requires it to accept our
             * 3.3V, but do check that it echoed back our check pattern properly.
             */
            if reply[3] == IF_COND_PATTERN {
                self.version = 2;
            }
        }
        self.deselect();
        self.version > 0
    }

    /// C: sdcard_readOCRRegister (sdcard_spi.c:304)
    fn read_ocr_register(&mut self) -> Option<u32> {
        let status = self.send_command(CMD_READ_OCR, 0);
        let mut response = [0u8; 4];
        self.bus.read(&mut response);
        self.deselect();
        if status == 0 {
            Some(u32::from_be_bytes(response))
        } else {
            None
        }
    }

    /// C: sdcard_setBlockLength (sdcard_spi.c:604)
    fn set_block_length(&mut self, block_len: u32) -> bool {
        let status = self.send_command(CMD_SET_BLOCKLEN, block_len);
        self.deselect();
        status == 0
    }

    /// C: sdcard_isReady (sdcard_spi.c:616)
    fn is_ready(&self) -> bool {
        self.state == CardState::Ready || self.state == CardState::WritingMultiple
    }

    /// C: sdcard_endWriteBlocks (sdcard_spi.c:631)
    fn end_write_blocks(&mut self) -> CardStatus {
        self.multi_remain = 0;
        // 8 dummy clocks to guarantee N_WR clocks between the last card response and this token
        self.bus.write(&[0xFF]);
        self.bus.write(&[MULTI_STOP_TOKEN]);
        // Card may choose to raise a busy (non-SDCARD_IDLE_TOKEN) signal after at most N_BR (1 byte) delay
        if self.wait_for_non_idle(1) == IDLE_TOKEN {
            self.state = CardState::Ready;
            CardStatus::Done
        } else {
            self.state = CardState::StoppingMultiple;
            self.operation_start = self.bus.now_ms();
            CardStatus::InProgress
        }
    }

    /// C: sdcard_sendDataBlockFinish (sdcard_spi.c:401)
    fn send_data_block_finish(&mut self) -> bool {
        // Dummy-CRC
        self.bus.write(&[0, 0]);
        let mut token = 0u8;
        self.bus.read(core::slice::from_mut(&mut token));
        /*
         * Check if the card accepted the write (no CRC error / no address error)
         * Statuses: 010 - Data accepted, 101 - CRC error, 110 - Write error
         */
        (token & 0x1F) == 0x05
    }

    /// C: sdcard.highCapacity ? blockIndex : blockIndex * SDCARD_BLOCK_SIZE (überlaufend)
    fn address(&self, sector: u32) -> u32 {
        if self.high_capacity {
            sector
        } else {
            sector.wrapping_mul(BLOCK as u32)
        }
    }
}

impl<B: CardBus> Card for SpiCard<B> {
    /// C: sdcardSpi_poll (sdcard_spi.c:667); `goto doMore` ist die Schleife
    fn poll(&mut self) -> bool {
        loop {
            let more = match self.state {
                CardState::Reset => {
                    let status = self.send_command(CMD_GO_IDLE_STATE, 0);
                    self.deselect();
                    if status == R1_IDLE {
                        // Check card voltage and version
                        if self.validate_interface_condition() {
                            self.state = CardState::InitInProgress;
                            true
                        } else {
                            // Bad reply/voltage, we ought to refrain from accessing the card.
                            self.state = CardState::NotPresent;
                            false
                        }
                    } else {
                        false
                    }
                }
                CardState::InitInProgress => {
                    if self.check_init_done() {
                        if self.version == 2 {
                            // Check for high capacity card
                            match self.read_ocr_register() {
                                Some(ocr) => self.high_capacity = (ocr & (1 << 30)) != 0,
                                None => {
                                    self.reset();
                                    continue;
                                }
                            }
                        } else {
                            // Version 1 cards are always low-capacity
                            self.high_capacity = false;
                        }
                        // Now fetch the CSD and CID registers
                        if self.fetch_csd() {
                            let status = self.send_command(CMD_SEND_CID, 0);
                            if status == 0 {
                                // Keep the card selected to receive the response block
                                self.state = CardState::ReceiveCid;
                                continue;
                            }
                            self.deselect();
                            self.reset();
                            continue;
                        }
                    }
                    false
                }
                CardState::ReceiveCid => {
                    if self.receive_cid() {
                        self.deselect();
                        /* The spec is a little iffy on what the default block size is for Standard Size cards (it can be changed on
                         * standard size cards) so let's just set it to 512 explicitly so we don't have a problem.
                         */
                        if !self.high_capacity && !self.set_block_length(BLOCK as u32) {
                            self.reset();
                            continue;
                        }
                        // Now we're done with init and we can switch to the full speed clock (<25MHz)
                        self.bus.set_max_clock(MAX_CLOCK_HZ);
                        self.multi_remain = 0;
                        self.state = CardState::Ready;
                        continue;
                    } // else keep waiting for the CID to arrive
                    false
                }
                CardState::SendingWrite => {
                    // Have we finished sending the write yet?
                    if !self.bus.busy() {
                        // Finish up by sending the CRC and checking the SD-card's acceptance/rejectance
                        if self.send_data_block_finish() {
                            // The SD card is now busy committing that write to the card
                            self.state = CardState::WaitingForWrite;
                            self.operation_start = self.bus.now_ms();
                            // Since we've transmitted the buffer we can go ahead and tell the caller
                            self.completion = Some(Completion {
                                write: true,
                                sector: self.pending_block,
                                ok: true,
                            });
                        } else {
                            /* Our write was rejected! This could be due to a bad address but we hope not to attempt that, so assume
                             * the card is broken and needs reset.
                             */
                            self.reset();
                            // Announce write failure
                            self.completion = Some(Completion {
                                write: true,
                                sector: self.pending_block,
                                ok: false,
                            });
                            continue;
                        }
                    }
                    false
                }
                CardState::WaitingForWrite => {
                    if self.wait_for_idle(MAX_BYTE_DELAY) {
                        self.failures = 0; // Assume the card is good if it can complete a write
                                           // Still more blocks left to write in a multi-block chain?
                        if self.multi_remain > 1 {
                            self.multi_remain -= 1;
                            self.multi_next = self.multi_next.wrapping_add(1);
                            self.state = CardState::WritingMultiple;
                        } else if self.multi_remain == 1 {
                            // This function changes the sd card state for us whether immediately succesful or delayed:
                            if self.end_write_blocks() == CardStatus::Done {
                                self.deselect();
                            }
                        } else {
                            self.state = CardState::Ready;
                            self.deselect();
                        }
                    } else if self.bus.now_ms()
                        > self.operation_start.wrapping_add(TIMEOUT_WRITE_MS)
                    {
                        /*
                         * The caller has already been told that their write has completed, so they will have discarded
                         * their buffer and have no hope of retrying the operation.
                         */
                        self.reset();
                        continue;
                    }
                    false
                }
                CardState::Reading => {
                    match Self::receive_data_block(
                        &mut self.bus,
                        &mut self.idle_count,
                        &mut self.block_data,
                    ) {
                        Receive::Success => {
                            self.deselect();
                            self.state = CardState::Ready;
                            self.failures = 0; // Assume the card is good if it can complete a read
                            self.completion = Some(Completion {
                                write: false,
                                sector: self.pending_block,
                                ok: true,
                            });
                        }
                        Receive::InProgress => {
                            if self.bus.now_ms()
                                <= self.operation_start.wrapping_add(TIMEOUT_READ_MS)
                            {
                                // Timeout not reached yet so keep waiting
                            } else {
                                // Timeout has expired, so convert to a fatal error
                                self.deselect();
                                self.reset();
                                self.completion = Some(Completion {
                                    write: false,
                                    sector: self.pending_block,
                                    ok: false,
                                });
                                continue;
                            }
                        }
                        Receive::Error => {
                            self.deselect();
                            self.reset();
                            self.completion = Some(Completion {
                                write: false,
                                sector: self.pending_block,
                                ok: false,
                            });
                            continue;
                        }
                    }
                    false
                }
                CardState::StoppingMultiple => {
                    if self.wait_for_idle(MAX_BYTE_DELAY) {
                        self.deselect();
                        self.state = CardState::Ready;
                    } else if self.bus.now_ms()
                        > self.operation_start.wrapping_add(TIMEOUT_WRITE_MS)
                    {
                        self.reset();
                        continue;
                    }
                    false
                }
                CardState::NotPresent | CardState::Ready | CardState::WritingMultiple => false,
            };
            if !more {
                break;
            }
        }
        // Is the card's initialization taking too long?
        if self.state >= CardState::Reset
            && self.state < CardState::Ready
            && self.bus.now_ms().wrapping_sub(self.operation_start) > TIMEOUT_INIT_MS
        {
            self.reset();
        }
        self.is_ready()
    }

    /// C: Rückruf aus sdcardSpi_poll, in shim-fat/sd.c `bf_sd_done`
    fn completion(&mut self) -> Option<Completion> {
        self.completion.take()
    }

    /// C: gelesene Daten, in shim-fat/sd.c `bf_sd_block`
    fn block(&self) -> &[u8; BLOCK] {
        &self.block_data
    }

    /// C: sdcardSpi_readBlock (sdcard_spi.c:1042)
    fn read(&mut self, sector: u32) -> bool {
        if self.state != CardState::Ready {
            if self.state == CardState::WritingMultiple {
                if self.end_write_blocks() != CardStatus::Done {
                    return false;
                }
            } else {
                return false;
            }
        }
        // Standard size cards use byte addressing, high capacity cards use block addressing
        let arg = self.address(sector);
        let status = self.send_command(CMD_READ_SINGLE_BLOCK, arg);
        if status == 0 {
            self.pending_block = sector;
            self.state = CardState::Reading;
            self.operation_start = self.bus.now_ms();
            // Leave the card selected for the whole transaction
            true
        } else {
            self.deselect();
            false
        }
    }

    /// C: sdcardSpi_beginWriteBlocks (sdcard_spi.c:996)
    fn begin_write(&mut self, sector: u32, count: u32) -> CardStatus {
        if self.state != CardState::Ready {
            if self.state == CardState::WritingMultiple {
                if sector == self.multi_next {
                    // Assume that the caller wants to continue the multi-block write they already have in progress!
                    return CardStatus::Done;
                } else if self.end_write_blocks() != CardStatus::Done {
                    return CardStatus::Busy;
                } // Else we've completed the previous multi-block write and can fall through to start the new one
            } else {
                return CardStatus::Busy;
            }
        }
        let arg = self.address(sector);
        if self.send_app_command(ACMD_SET_WR_BLOCK_ERASE_COUNT, count) == 0
            && self.send_command(CMD_WRITE_MULTIPLE_BLOCK, arg) == 0
        {
            self.state = CardState::WritingMultiple;
            self.multi_remain = count;
            self.multi_next = sector;
            // Leave the card selected
            CardStatus::Done
        } else {
            self.deselect();
            self.reset();
            CardStatus::Failed
        }
    }

    /// C: sdcardSpi_writeBlock (sdcard_spi.c:931); `goto doMore` ist die Schleife
    fn write(&mut self, sector: u32, data: &[u8; BLOCK]) -> CardStatus {
        // Der Aufrufer darf den Puffer sofort wieder ändern
        self.block_data.copy_from_slice(data);
        loop {
            match self.state {
                CardState::WritingMultiple => {
                    // Do we need to cancel the previous multi-block write?
                    if sector != self.multi_next {
                        if self.end_write_blocks() == CardStatus::Done {
                            // Now we've entered the ready state, we can try again
                            continue;
                        }
                        return CardStatus::Busy;
                    }
                    // We're continuing a multi-block write
                    break;
                }
                CardState::Ready => {
                    // We're not continuing a multi-block write so we need to send a single-block write command
                    let arg = self.address(sector);
                    let status = self.send_command(CMD_WRITE_BLOCK, arg);
                    if status != 0 {
                        self.deselect();
                        self.reset();
                        return CardStatus::Failed;
                    }
                    break;
                }
                _ => return CardStatus::Busy,
            }
        }
        let token = if self.state == CardState::WritingMultiple {
            MULTI_WRITE_TOKEN
        } else {
            SINGLE_WRITE_TOKEN
        };
        // C: sdcard_sendDataBlockBegin (sdcard_spi.c:436), der Zweig ohne DMA entfällt
        self.bus.start_block(token, &self.block_data);
        self.pending_block = sector;
        self.state = CardState::SendingWrite;
        CardStatus::InProgress
    }

    /// C: sdcard_isInserted() && sdcardSpi_isFunctional (sdcard_spi.c:69)
    fn is_working(&self) -> bool {
        self.bus.inserted() && self.state != CardState::NotPresent
    }

    /// C: sdcardSpi_getMetadata()->numBlocks (sdcard_spi.c:1089)
    fn blocks(&self) -> u32 {
        self.num_blocks
    }
}
