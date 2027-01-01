// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Konfiguration im Flash des STM32F405: Sektor 1, wortweise.
//!
//! C: `src/platform/common/stm32/config_flash.c` (Sektortabelle und
//! `getFLASHSectorForEEPROM`, `configUnlock`/`configLock`/
//! `configClearFlags`, Schreiben am Seitenrand) und die StdPeriph-
//! Treiberfunktionen `FLASH_Unlock`, `FLASH_EraseSector`,
//! `FLASH_ProgramWord`, `FLASH_WaitForLastOperation` und
//! `FLASH_DataCacheReset` in
//! `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c`.
//!
//! `FlashRegs` hat zusaetzlich `acr`, `memory` und den Zykluszaehler:
//! `image` muss den echten Speicher zeigen, sonst waeren die Einstellungen
//! nach dem Einschalten verloren und die Pruefung nach dem Schreiben
//! wirkungslos.

use bf_hal_api::clock::micros_to_cycles;
#[cfg(feature = "stm32f4")]
use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;

/// Erster Byte des Konfigurationsbereichs (Sektor 1).
///
/// C: Sektortabelle in `src/platform/common/stm32/config_flash.c:120`.
pub const CONFIG_FLASH_START: u32 = 0x08004000;

/// Groesse des Konfigurationsbereichs in Byte (Sektor 1, 16 KiB).
///
/// C: `FLASH_PAGE_SIZE ((uint32_t)0x4000)` in
/// `src/platform/STM32/target/STM32F405/target.h`.
pub const CONFIG_FLASH_SIZE: usize = 0x4000;

/// Registerzugriff auf den Flash-Controller des STM32F405.
///
/// C: `FLASH->SR`, `FLASH->CR`, `FLASH->KEYR` und `FLASH->ACR` sowie
/// der Speicherzugriff auf die Flash-Adresse in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c`.
pub trait FlashRegs {
    /// C: `FLASH->SR` lesen.
    fn read_sr(&mut self) -> u32;
    /// C: `FLASH->SR` schreiben (Fehler-Flags loeschen).
    fn write_sr(&mut self, v: u32);
    /// C: `FLASH->CR` lesen.
    fn read_cr(&mut self) -> u32;
    /// C: `FLASH->CR` schreiben.
    fn write_cr(&mut self, v: u32);
    /// C: `FLASH->KEYR` schreiben.
    fn write_key(&mut self, v: u32);
    /// C: `*(__IO uint32_t*)Address = Data` in `FLASH_ProgramWord`.
    fn program(&mut self, addr: u32, word: u32);
    /// Sektor 1, wie er im Flash steht.
    fn memory(&self) -> &[u8];
    /// C: `FLASH->ACR` lesen (Daten-Cache loeschen).
    fn read_acr(&mut self) -> u32;
    /// C: `FLASH->ACR` schreiben (Daten-Cache loeschen).
    fn write_acr(&mut self, v: u32);
    /// C: `getCycleCounter()` in `src/main/drivers/system.h`.
    fn cycles(&mut self) -> u32;
    /// C: `usTicks` in `clockMicrosToCycles` in `src/main/drivers/system.h`.
    fn cycles_per_us(&self) -> u32;
}

/// Fehler beim Schreiben der Konfiguration in den Flash.
///
/// C: die Rueckgabewerte von `FLASH_GetStatus` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FlashError {
    /// Adresse ausserhalb von `0x08004000` bis `0x08007FFF`.
    OutOfRange,
    /// Offset nicht durch 4 teilbar.
    Unaligned,
    /// Flash gesperrt oder Schreibschutz (`WRPERERR`/`RDERR`).
    Protected,
    /// Sequenz- oder Parallelismusfehler (`PGSERR`/`PGPERR`/`OPERR`).
    Sequence,
    /// Zeitgrenze beim Warten auf den Abschluss ueberschritten.
    Timeout,
}

/// Status einer Flash-Operation.
///
/// C: `FLASH_Status` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
enum OpStatus {
    Busy,
    Complete,
    Error(FlashError),
}

/// `FLASH_CR_PG` (Bit 0).
///
/// C: `FLASH_CR_PG ((uint32_t)0x00000001)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const CR_PG: u32 = 0x00000001;

/// `FLASH_CR_SER` (Bit 1).
///
/// C: `FLASH_CR_SER ((uint32_t)0x00000002)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const CR_SER: u32 = 0x00000002;

/// `FLASH_Sector_1` (Bits 3..=7, Sektor 1).
///
/// C: `FLASH_Sector_1 ((uint32_t)0x00000008)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SECTOR_1: u32 = 0x00000008;

/// `FLASH_PSIZE_WORD` (Bits 8..=9, 32 Bit bei 2,7 bis 3,6 V).
///
/// C: `FLASH_PSIZE_WORD ((uint32_t)0x00000200)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const PSIZE_WORD: u32 = 0x00000200;

/// `FLASH_CR_STRT` (Bit 16).
///
/// C: `FLASH_CR_STRT ((uint32_t)0x00010000)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const CR_STRT: u32 = 0x00010000;

/// `FLASH_CR_LOCK` (Bit 31).
///
/// C: `FLASH_CR_LOCK ((uint32_t)0x80000000)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const CR_LOCK: u32 = 0x80000000;

/// Maske, die die PSIZE-Bits (8..=9) loescht.
///
/// C: `CR_PSIZE_MASK ((uint32_t)0xFFFFFCFF)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c`.
const CR_PSIZE_MASK: u32 = 0xFFFFFCFF;

/// Maske, die die SNB-Bits (3..=7) loescht.
///
/// C: `SECTOR_MASK ((uint32_t)0xFFFFFF07)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c`.
const SECTOR_MASK: u32 = 0xFFFFFF07;

/// `FLASH_ACR_DCRST` (Bit 12, Daten-Cache loeschen).
///
/// C: `FLASH_ACR_DCRST ((uint32_t)0x00001000)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const ACR_DCRST: u32 = 0x00001000;

/// `FLASH_ACR_DCEN` (Bit 10, Daten-Cache an).
const ACR_DCEN: u32 = 0x00000400;

/// Erster Entsperr-Schluessel.
///
/// C: `FLASH_KEY1 ((uint32_t)0x45670123)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const KEY1: u32 = 0x45670123;

/// Zweiter Entsperr-Schluessel.
///
/// C: `FLASH_KEY2 ((uint32_t)0xCDEF89AB)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const KEY2: u32 = 0xCDEF89AB;

/// `FLASH_FLAG_BSY` (Bit 16, Betrieb laeuft).
///
/// C: `FLASH_FLAG_BSY ((uint32_t)0x00010000)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_BSY: u32 = 0x00010000;

/// `FLASH_FLAG_EOP` (Bit 0).
///
/// C: `FLASH_FLAG_EOP ((uint32_t)0x00000001)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_EOP: u32 = 0x00000001;

/// `FLASH_FLAG_OPERR` (Bit 1).
///
/// C: `FLASH_FLAG_OPERR ((uint32_t)0x00000002)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_OPERR: u32 = 0x00000002;

/// `FLASH_FLAG_WRPERR` (Bit 4).
///
/// C: `FLASH_FLAG_WRPERR ((uint32_t)0x00000010)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_WRPERERR: u32 = 0x00000010;

/// `FLASH_FLAG_PGAERR` (Bit 5).
///
/// C: `FLASH_FLAG_PGAERR ((uint32_t)0x00000020)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_PGAERR: u32 = 0x00000020;

/// `FLASH_FLAG_PGPERR` (Bit 6).
///
/// C: `FLASH_FLAG_PGPERR ((uint32_t)0x00000040)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_PGPERR: u32 = 0x00000040;

/// `FLASH_FLAG_PGSERR` (Bit 7).
///
/// C: `FLASH_FLAG_PGSERR ((uint32_t)0x00000080)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_PGSERR: u32 = 0x00000080;

/// `FLASH_FLAG_RDERR` (Bit 8).
///
/// C: `FLASH_FLAG_RDERR ((uint32_t)0x00000100)` in
/// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc/stm32f4xx_flash.h`.
const SR_RDERR: u32 = 0x00000100;

/// Alle Fehler-Flags, die `configClearFlags` loescht.
///
/// C: `FLASH_ClearFlag(FLASH_FLAG_EOP | FLASH_FLAG_OPERR | FLASH_FLAG_WRPERR |
/// FLASH_FLAG_PGAERR | FLASH_FLAG_PGPERR | FLASH_FLAG_PGSERR)` in
/// `src/platform/common/stm32/config_flash.c:438`.
const CLEAR_FLAGS_MASK: u32 = SR_EOP | SR_OPERR | SR_WRPERERR | SR_PGAERR | SR_PGPERR | SR_PGSERR;

/// Zeitgrenze fuer das Loeschen eines Sektors in Mikrosekunden.
///
/// Vorgabe von T-340: 1 s.
const ERASE_TIMEOUT_US: u32 = 1_000_000;

/// Zeitgrenze fuer das Programmieren eines Wortes in Mikrosekunden.
///
/// Vorgabe von T-340: 1 ms.
const WORD_TIMEOUT_US: u32 = 1_000;

/// Konfiguration im Flash, Sektor 1, wortweise.
///
/// C: `config_streamer_t` in `src/main/config/config_streamer.c` und der
/// Flash-Zugriff in `src/platform/common/stm32/config_flash.c`.
pub struct ConfigFlash<R: FlashRegs> {
    regs: R,
    unlocked: bool,
}

impl<R: FlashRegs> ConfigFlash<R> {
    /// Zugriff auf die Register, z. B. um Fehlerzustande im Test zu setzen.
    ///
    /// C: keine Entsprechung; nur fuer die Host-Tests von T-340.
    pub fn regs(&mut self) -> &mut R {
        &mut self.regs
    }

    /// Greift auf den vorhandenen Inhalt zu, ohne ihn zu aendern.
    ///
    /// C: `config_streamer_init` in `src/main/config/config_streamer.c:40`.
    pub fn new(regs: R) -> Self {
        Self {
            regs,
            unlocked: false,
        }
    }

    /// `FLASH->CR` lesen und mit `mask` verunden, dann schreiben.
    ///
    /// C: `FLASH->CR &= mask` in `stm32f4xx_flash.c`.
    fn cr_and(&mut self, mask: u32) {
        let v = self.regs.read_cr();
        self.regs.write_cr(v & mask);
    }

    /// `FLASH->CR` lesen und `bits` setzen, dann schreiben.
    ///
    /// C: `FLASH->CR |= bits` in `stm32f4xx_flash.c`.
    fn cr_or(&mut self, bits: u32) {
        let v = self.regs.read_cr();
        self.regs.write_cr(v | bits);
    }

    /// Status der letzten Operation auslesen.
    ///
    /// C: `FLASH_GetStatus` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:1582`.
    /// Die Reihenfolge der Pruefungen entspricht dem Original; die
    /// Fehler-Bits `0xE0` werden wie im Original zusammengefasst,
    /// hier aber je nach Bit einem Fehler zugeordnet.
    fn get_status(&mut self) -> OpStatus {
        let sr = self.regs.read_sr();
        if (sr & SR_BSY) != 0 {
            return OpStatus::Busy;
        }
        if (sr & SR_WRPERERR) != 0 {
            return OpStatus::Error(FlashError::Protected);
        }
        if (sr & SR_RDERR) != 0 {
            return OpStatus::Error(FlashError::Protected);
        }
        if (sr & 0xE0) != 0 {
            if (sr & SR_PGAERR) != 0 {
                return OpStatus::Error(FlashError::Unaligned);
            }
            return OpStatus::Error(FlashError::Sequence);
        }
        if (sr & SR_OPERR) != 0 {
            return OpStatus::Error(FlashError::Sequence);
        }
        OpStatus::Complete
    }

    /// Auf den Abschluss der letzten Operation warten.
    ///
    /// C: `FLASH_WaitForLastOperation` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:1582`.
    /// Abweichung: die Schleife bekommt die Zeitgrenze `timeout_us`
    /// ueber den Zykluszaehler (Vorgabe von T-340).
    fn wait_for_last_operation(&mut self, timeout_us: u32) -> Result<(), FlashError> {
        let start = self.regs.cycles();
        let timeout = micros_to_cycles(timeout_us, self.regs.cycles_per_us());
        loop {
            match self.get_status() {
                OpStatus::Busy => {
                    if self.regs.cycles().wrapping_sub(start) >= timeout {
                        return Err(FlashError::Timeout);
                    }
                }
                OpStatus::Complete => return Ok(()),
                OpStatus::Error(e) => return Err(e),
            }
        }
    }

    /// Flash entsperren.
    ///
    /// C: `FLASH_Unlock` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:414`.
    fn unlock(&mut self) {
        if (self.regs.read_cr() & CR_LOCK) != 0 {
            self.regs.write_key(KEY1);
            self.regs.write_key(KEY2);
        }
    }

    /// Flash sperren.
    ///
    /// C: `FLASH_Lock` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:414`.
    fn lock(&mut self) {
        self.cr_or(CR_LOCK);
    }

    /// Fehler-Flags loeschen.
    ///
    /// C: `configClearFlags` in `src/platform/common/stm32/config_flash.c:438`.
    fn clear_flags(&mut self) {
        self.regs.write_sr(CLEAR_FLAGS_MASK);
    }

    /// Sektor 1 loeschen (PSIZE 32 Bit, 2,7 bis 3,6 V).
    ///
    /// C: `FLASH_EraseSector` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:472`.
    /// Der Sektorwert ist `FLASH_Sector_1`, `getFLASHSectorForEEPROM`
    /// in `src/platform/common/stm32/config_flash.c:120` liefert fuer
    /// den F405-Konfigurationsbereich denselben Wert.
    fn erase_sector_1(&mut self) -> Result<(), FlashError> {
        self.wait_for_last_operation(ERASE_TIMEOUT_US)?;
        self.cr_and(CR_PSIZE_MASK);
        self.cr_or(PSIZE_WORD);
        self.cr_and(SECTOR_MASK);
        self.cr_or(CR_SER | SECTOR_1);
        self.cr_or(CR_STRT);
        let result = self.wait_for_last_operation(ERASE_TIMEOUT_US);
        // Wie C auch nach einem Fehler zuruecksetzen.
        self.cr_and(!CR_SER);
        self.cr_and(SECTOR_MASK);
        result
    }

    /// Ein Wort an `addr` programmieren (PSIZE 32 Bit).
    ///
    /// C: `FLASH_ProgramWord` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:788`.
    fn program_word(&mut self, addr: u32, word: u32) -> Result<(), FlashError> {
        self.wait_for_last_operation(WORD_TIMEOUT_US)?;
        self.cr_and(CR_PSIZE_MASK);
        self.cr_or(PSIZE_WORD);
        self.cr_or(CR_PG);
        self.regs.program(addr, word);
        let result = self.wait_for_last_operation(WORD_TIMEOUT_US);
        // Wie C auch nach einem Fehler zuruecksetzen.
        self.cr_and(!CR_PG);
        result
    }

    /// Daten-Cache loeschen, damit `image` den neuen Inhalt liest.
    ///
    /// C: `FLASH_DataCacheReset` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:369`:
    /// Das Loeschen wirkt nur bei ausgeschaltetem Daten-Cache.
    fn data_cache_reset(&mut self) {
        let acr = self.regs.read_acr() & !ACR_DCRST;
        self.regs.write_acr(acr & !ACR_DCEN);
        self.regs.write_acr(acr & !ACR_DCEN | ACR_DCRST);
        self.regs.write_acr(acr & !ACR_DCEN);
        self.regs.write_acr(acr);
    }
}

impl<R: FlashRegs> Storage for ConfigFlash<R> {
    type Error = FlashError;

    /// Ganzer Konfigurationsbereich.
    ///
    /// C: `&__config_start` in `src/platform/common/stm32/config_flash.c`.
    fn image(&self) -> &[u8] {
        self.regs.memory()
    }

    /// Entsperren, Flags loeschen und Sektor 1 loeschen.
    ///
    /// C: `config_streamer_start` in `src/main/config/config_streamer.c:40`
    /// (Entsperren und `configClearFlags`) sowie das Loeschen am
    /// Seitenrand in `write_word` in `src/main/config/config_streamer.c:679`.
    /// Die Vorgabe von T-340 legt das Loeschen in `begin`, vor dem
    /// ersten Wort, statt in `write_word`.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.unlock();
        self.unlocked = true;
        self.clear_flags();
        self.erase_sector_1()
    }

    /// Ein Wort an `offset` schreiben.
    ///
    /// C: `write_word` in `src/main/config/config_streamer.c:40` und
    /// `FLASH_ProgramWord` in `stm32f4xx_flash.c:788`.
    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        if !offset.is_multiple_of(4) {
            return Err(FlashError::Unaligned);
        }
        let Some(end) = offset.checked_add(4) else {
            return Err(FlashError::OutOfRange);
        };
        if end > CONFIG_FLASH_SIZE {
            return Err(FlashError::OutOfRange);
        }
        let Ok(offset_u32) = u32::try_from(offset) else {
            return Err(FlashError::OutOfRange);
        };
        let addr = CONFIG_FLASH_START + offset_u32;
        if !self.unlocked {
            return Err(FlashError::Protected);
        }
        self.program_word(addr, word)
    }

    /// Sperren. Wird auch nach einem Fehler aufgerufen.
    ///
    /// C: `configLock` in `src/platform/common/stm32/config_flash.c:438`
    /// und `config_streamer_finish` in `src/main/config/config_streamer.c`.
    fn finish(&mut self) -> Result<(), Self::Error> {
        self.lock();
        self.unlocked = false;
        self.data_cache_reset();
        Ok(())
    }
}

/// Flash-Controller des Chips; braucht `time::init_time` fuer die Zeitgrenzen.
#[cfg(feature = "stm32f4")]
pub struct HwFlashRegs;

#[cfg(feature = "stm32f4")]
impl FlashRegs for HwFlashRegs {
    fn read_sr(&mut self) -> u32 {
        stm32_metapac::FLASH.sr().read().0
    }

    fn write_sr(&mut self, v: u32) {
        let v = stm32_metapac::flash::regs::Sr(v);
        stm32_metapac::FLASH.sr().write_value(v);
    }

    fn read_cr(&mut self) -> u32 {
        stm32_metapac::FLASH.cr().read().0
    }

    fn write_cr(&mut self, v: u32) {
        let v = stm32_metapac::flash::regs::Cr(v);
        stm32_metapac::FLASH.cr().write_value(v);
    }

    fn write_key(&mut self, v: u32) {
        stm32_metapac::FLASH.keyr().write_value(v);
    }

    fn program(&mut self, addr: u32, word: u32) {
        let offset = addr.wrapping_sub(CONFIG_FLASH_START);
        if offset < CONFIG_FLASH_SIZE as u32 && offset.is_multiple_of(4) {
            // SAFETY: ausgerichtete Adresse in Sektor 1. Dort liegt kein
            // Programm (memory.x), und `&mut self` schliesst eine lebende
            // Referenz aus `memory` aus.
            unsafe { core::ptr::write_volatile(addr as *mut u32, word) };
            cortex_m::asm::dsb();
        }
    }

    fn memory(&self) -> &[u8] {
        // SAFETY: Sektor 1 ist immer lesbar; geaendert wird er nur ueber
        // `program` und das Loeschen, beide verlangen `&mut self`.
        unsafe { core::slice::from_raw_parts(CONFIG_FLASH_START as *const u8, CONFIG_FLASH_SIZE) }
    }

    fn read_acr(&mut self) -> u32 {
        stm32_metapac::FLASH.acr().read().0
    }

    fn write_acr(&mut self, v: u32) {
        let v = stm32_metapac::flash::regs::Acr(v);
        stm32_metapac::FLASH.acr().write_value(v);
    }

    fn cycles(&mut self) -> u32 {
        crate::time::Stm32Clock.cycles()
    }

    fn cycles_per_us(&self) -> u32 {
        crate::time::Stm32Clock.cycles_per_us()
    }
}
