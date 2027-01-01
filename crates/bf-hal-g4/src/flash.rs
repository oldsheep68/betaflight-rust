// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Konfiguration im Flash des STM32G474: 8 KiB ab `0x08004000`,
//! doppelt wortweise (8 Byte). Die Seitengrösse steht in `FLASH_OPTR_DBANK`;
//! Bank 2 wird nie entsperrt, die Konfiguration liegt in Bank 1.
//!
//! Die Treiberfunktionen stehen in
//! `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c`.

use bf_hal_api::clock::{micros_to_cycles, Clock};
use bf_hal_api::storage::Storage;

use crate::mmio::Mmio;
use crate::regs::{
    FLASH_ACR, FLASH_ACR_DCEN, FLASH_ACR_DCRST, FLASH_ACR_ICEN, FLASH_ACR_ICRST, FLASH_CR,
    FLASH_CR_BKER, FLASH_CR_LOCK, FLASH_CR_PER, FLASH_CR_PG, FLASH_CR_PNB, FLASH_CR_STRT,
    FLASH_KEYR, FLASH_OPTR, FLASH_OPTR_DBANK, FLASH_SR, FLASH_SR_BSY, FLASH_SR_EOP,
    FLASH_SR_ERRORS, FLASH_SR_WRPERR,
};

pub use bf_hal_stm32::flash::FlashError;

/// Erster Byte des Konfigurationsbereichs in Bank 1.
///
/// C: `__config_start` (Linker-Symbol) in `src/platform/common/stm32/config_flash.c`;
/// die Adresse `0x08004000` ist Vorgabe von T-686.
pub const CONFIG_FLASH_START: u32 = 0x0800_4000;

/// Größe des Konfigurationsbereichs in Byte: vier Seiten zu 2 KiB
/// oder zwei Seiten zu 4 KiB.
///
/// C: Bereich zwischen `__config_start` und `__config_end` in
/// `src/platform/common/stm32/config_flash.c`.
pub const CONFIG_FLASH_SIZE: usize = 8192;

/// Basis des Flash-Speichers; die Seitenzahl in `FLASH_CR_PNB` zählt ab hier.
///
/// C: `FLASH_BASE` in `stm32g474xx.h`.
const FLASH_BASE: u32 = 0x0800_0000;

/// Erster Entsperr-Schlüssel.
///
/// C: `FLASH_KEY1` in `HAL_FLASH_Unlock`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:493-511`).
const KEY1: u32 = 0x4567_0123;

/// Zweiter Entsperr-Schlüssel.
///
/// C: `FLASH_KEY2` in `HAL_FLASH_Unlock`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:493-511`).
const KEY2: u32 = 0xCDEF_89AB;

/// Zeitgrenze für das Löschen einer Seite in Mikrosekunden (1 s).
///
/// C: `FLASH_TIMEOUT_VALUE` in `FLASH_WaitForLastOperation`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:653-692`);
/// hier über die Uhr.
const ERASE_TIMEOUT_US: u32 = 1_000_000;

/// Zeitgrenze für das Programmieren eines Doppelworts in Mikrosekunden (1 ms).
///
/// C: `FLASH_TIMEOUT_VALUE` in `HAL_FLASH_Program`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:186`);
/// hier über die Uhr.
const PAIR_TIMEOUT_US: u32 = 1_000;

/// Flash-Inhalt, getrennt von den Registern.
///
/// C: der direkte Speicherzugriff in `FLASH_Program_DoubleWord`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717`)
/// und das Lesen über `__config_start` in `src/platform/common/stm32/config_flash.c`.
pub trait FlashMemory {
    /// Ganzer Konfigurationsbereich, wie er im Flash steht.
    ///
    /// C: Lesen über `__config_start` in `src/platform/common/stm32/config_flash.c`.
    fn bytes(&self) -> &[u8];

    /// Zwei Worte an `addr` in den Flash schreiben, das niederwertige zuerst.
    ///
    /// C: `FLASH_Program_DoubleWord` in
    /// `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717`.
    fn program(&mut self, addr: u32, low: u32, high: u32);
}

/// Konfiguration im Flash: 8 KiB, doppelt wortweise (8 Byte).
///
/// C: `config_streamer_t` in `src/main/config/config_streamer.c:40` und der
/// Flash-Zugriff in den STM32G4-Zweigen von `src/platform/common/stm32/config_flash.c`.
pub struct ConfigFlash<M: Mmio, C: Clock, F: FlashMemory> {
    m: M,
    clock: C,
    memory: F,
    /// Erstes Wort eines Doppelworts (`offset % 8 == 0`), noch nicht geschrieben.
    pending: Option<(usize, u32)>,
    /// `true`, nachdem `begin` entsperrt hat; `false` nach `finish` und nach
    /// einer überschrittenen Zeitgrenze.
    unlocked: bool,
}

impl<M: Mmio, C: Clock, F: FlashMemory> ConfigFlash<M, C, F> {
    /// Register, Uhr und Speicher erzeugen, noch gesperrt.
    ///
    /// C: `config_streamer_init` in `src/main/config/config_streamer.c:40`.
    pub fn new(m: M, clock: C, memory: F) -> Self {
        Self {
            m,
            clock,
            memory,
            pending: None,
            unlocked: false,
        }
    }

    /// Seitengrösse aus `FLASH_OPTR_DBANK`: gesetzt 2048, sonst 4096.
    ///
    /// C: `FLASH_PAGE_SIZE` hängt am Option Byte `DBANK`
    /// (`src/platform/common/stm32/config_flash.c:193-228`); C rechnet in
    /// `getFLASHSectorForEEPROM` fest mit 2048 (`:256`), siehe `C-FIX(F-027)`.
    fn page_size(&self) -> u32 {
        if self.m.read(FLASH_OPTR) & FLASH_OPTR_DBANK != 0 {
            2048
        } else {
            4096
        }
    }

    /// Auf das Ende des aktuellen Flash-Betriebs warten: `FLASH_SR` lesen,
    /// solange `BSY` gesetzt ist. Die Zeitgrenze läuft über die Uhr; ist sie
    /// überschritten, arbeitet die Hardware noch: Alle weiteren `write_word`
    /// bis zum nächsten `begin` liefern `Protected`.
    ///
    /// C: `FLASH_WaitForLastOperation` in
    /// `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:653-692`,
    /// die Zeitgrenze dort über `HAL_GetTick`, hier über die Uhr.
    fn wait_while_busy(&mut self, timeout_us: u32) -> Result<(), FlashError> {
        let start = self.clock.cycles();
        let limit = micros_to_cycles(timeout_us, self.clock.cycles_per_us());
        loop {
            if self.m.read(FLASH_SR) & FLASH_SR_BSY == 0 {
                return Ok(());
            }
            if self.clock.cycles().wrapping_sub(start) >= limit {
                // Die Hardware arbeitet noch; nicht weiter auf sie vertrauen.
                self.unlocked = false;
                return Err(FlashError::Timeout);
            }
        }
    }

    /// Wie `wait_while_busy`, danach die Fehlerbits aus `FLASH_SR` auswerten.
    /// Die Bits werden zurückgeschrieben (löschen sie); `WRPERR` → `Protected`,
    /// jedes andere → `Sequence`.
    ///
    /// C: `FLASH_WaitForLastOperation` in
    /// `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:653-692`.
    fn wait_ready(&mut self, timeout_us: u32) -> Result<(), FlashError> {
        self.wait_while_busy(timeout_us)?;
        let errors = self.m.read(FLASH_SR) & FLASH_SR_ERRORS;
        if errors == 0 {
            return Ok(());
        }
        // Zurückschreiben löscht die Bits.
        self.m.write(FLASH_SR, errors);
        if errors & FLASH_SR_WRPERR != 0 {
            Err(FlashError::Protected)
        } else {
            Err(FlashError::Sequence)
        }
    }

    /// Eine Seite löschen.
    ///
    /// C: `HAL_FLASHEx_Erase` mit `FLASH_TYPEERASE_PAGES` im G4-Zweig von
    /// `configWriteWord` in `src/platform/common/stm32/config_flash.c:599-617`.
    fn erase_page(&mut self, page: u32) -> Result<(), FlashError> {
        self.m.modify(
            FLASH_CR,
            FLASH_CR_PNB | FLASH_CR_BKER | FLASH_CR_PG,
            FLASH_CR_PER | (page << 3),
        );
        self.m.modify(FLASH_CR, 0, FLASH_CR_STRT);
        let result = self.wait_ready(ERASE_TIMEOUT_US);
        // Wie C auch nach einem Fehler zurücksetzen.
        self.m.modify(FLASH_CR, FLASH_CR_PER | FLASH_CR_PNB, 0);
        result
    }

    /// Alle Seiten des Konfigurationsbereichs löschen, beim ersten Fehler abbrechen.
    ///
    /// C-FIX(F-027): C rechnet die Seitennummer in `getFLASHSectorForEEPROM`
    /// immer mit 2048 (`src/platform/common/stm32/config_flash.c:256`); ist
    /// `DBANK` gelöscht (4-KiB-Seiten), würde das aus Seite 8 die Adresse
    /// `0x08008000` und damit Programmcode löschen. Hier steht die
    /// Seitengrösse in `FLASH_OPTR_DBANK`.
    fn erase_all(&mut self) -> Result<(), FlashError> {
        let page_size = self.page_size();
        let first_page = (CONFIG_FLASH_START - FLASH_BASE) / page_size;
        let pages = CONFIG_FLASH_SIZE as u32 / page_size;
        for i in 0..pages {
            self.erase_page(first_page + i)?;
        }
        Ok(())
    }

    /// Ein Doppelwort (8 Byte) an `addr` programmieren.
    ///
    /// C: `FLASH_Program_DoubleWord` in
    /// `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717`.
    fn program_pair(&mut self, addr: u32, low: u32, high: u32) -> Result<(), FlashError> {
        self.m.modify(FLASH_CR, 0, FLASH_CR_PG);
        self.memory.program(addr, low, high);
        let result = self.wait_ready(PAIR_TIMEOUT_US);
        // Wie C auch nach einem Fehler zurücksetzen.
        self.m.modify(FLASH_CR, FLASH_CR_PG, 0);
        result
    }

    /// Instruction- und Data-Cache leeren: `ICEN`/`DCEN` merken und löschen,
    /// `ICRST | DCRST` setzen und wieder löschen, die gemerkten Bits setzen.
    /// Übrige Bits von `FLASH_ACR` bleiben.
    ///
    /// C: dem Muster von `FLASH_DataCacheReset` in
    /// `lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/src/stm32f4xx_flash.c:367`;
    /// der G4 hat zusätzlich den Instruction-Cache, der G4-Zweig von
    /// `configLock` (`src/platform/common/stm32/config_flash.c:455`) leert
    /// noch keinen Cache.
    fn clear_cache(&mut self) {
        let acr = self.m.read(FLASH_ACR);
        let enabled = acr & (FLASH_ACR_ICEN | FLASH_ACR_DCEN);
        let base = acr & !enabled;
        self.m.write(FLASH_ACR, base);
        self.m
            .write(FLASH_ACR, base | FLASH_ACR_ICRST | FLASH_ACR_DCRST);
        self.m.write(FLASH_ACR, base);
        self.m.write(FLASH_ACR, base | enabled);
    }
}

impl<M: Mmio, C: Clock, F: FlashMemory> Storage for ConfigFlash<M, C, F> {
    type Error = FlashError;

    /// Ganzer Konfigurationsbereich, wie er im Flash steht.
    ///
    /// C: `__config_start` in `src/platform/common/stm32/config_flash.c`.
    fn image(&self) -> &[u8] {
        self.memory.bytes()
    }

    /// Entsperren, Merker löschen und alle Seiten des Bereichs löschen.
    /// Danach wird der Cache geleert, auch nach einem Fehler.
    ///
    /// C: `configUnlock` und `configClearFlags` in
    /// `src/platform/common/stm32/config_flash.c:438` und `:500` sowie
    /// `HAL_FLASH_Unlock` in `stm32g4xx_hal_flash.c:493-511`. Der G4-Zweig von
    /// `configClearFlags` ist in C ein NOP (`:512`); das Löschen der Merker
    /// ist Vorgabe von T-686.
    fn begin(&mut self) -> Result<(), FlashError> {
        // `begin` löscht alle Seiten; ein gemerktes Wort wäre damit wertlos.
        self.pending = None;
        if self.m.read(FLASH_CR) & FLASH_CR_LOCK != 0 {
            self.m.write(FLASH_KEYR, KEY1);
            self.m.write(FLASH_KEYR, KEY2);
        }
        if self.m.read(FLASH_CR) & FLASH_CR_LOCK != 0 {
            return Err(FlashError::Protected);
        }
        self.unlocked = true;
        let result = self.wait_while_busy(ERASE_TIMEOUT_US).and_then(|()| {
            self.m.write(FLASH_SR, FLASH_SR_ERRORS | FLASH_SR_EOP);
            self.erase_all()
        });
        self.clear_cache();
        result
    }

    /// Ein Wort an `offset` schreiben. Die Prüfungen stehen in der Reihenfolge
    /// des Originals: Ausrichtung, Bereich (auch bei Überlauf), dann Entsperrung.
    /// Ein Wort an `offset % 8 == 0` wird nur gemerkt, das Wort an `offset % 8 == 4`
    /// muss direkt darauf folgen und schreibt dann das Doppelwort.
    ///
    /// C: `configWriteWord` in `src/platform/common/stm32/config_flash.c`
    /// (G4-Zweig `:599-617`) und `FLASH_Program_DoubleWord` in
    /// `stm32g4xx_hal_flash.c:700-717`; das Merken der halben Doppelworte ist
    /// Vorgabe von T-686 (der Streamer schreibt 8 Byte auf einmal).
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
        if !self.unlocked {
            return Err(FlashError::Protected);
        }
        if offset.is_multiple_of(8) {
            // Erstes Wort des Doppelworts: nur merken.
            if self.pending.is_some() {
                return Err(FlashError::Sequence);
            }
            self.pending = Some((offset, word));
            return Ok(());
        }
        // Zweites Wort: muss direkt auf das gemerkte folgen.
        let Some((at, low)) = self.pending else {
            return Err(FlashError::Sequence);
        };
        if at + 4 != offset {
            return Err(FlashError::Sequence);
        }
        self.pending = None;
        let addr = CONFIG_FLASH_START + at as u32;
        self.program_pair(addr, low, word)
    }

    /// Ein noch gemerktes Wort mit 0 als zweitem Wort schreiben (wie
    /// `config_streamer_flush`), Cache leeren und sperren. Das Sperren passiert
    /// immer, auch nach einem Fehler; der Fehler wird geliefert, das gemerkte
    /// Wort in jedem Fall verworfen.
    ///
    /// C: `configLock` in `src/platform/common/stm32/config_flash.c:455` und
    /// `HAL_FLASH_Lock` in `stm32g4xx_hal_flash.c:517-530` sowie
    /// `config_streamer_flush` in `src/main/config/config_streamer.c`.
    fn finish(&mut self) -> Result<(), Self::Error> {
        let result = match self.pending.take() {
            Some((offset, word)) if self.unlocked => {
                let addr = CONFIG_FLASH_START + offset as u32;
                self.program_pair(addr, word, 0)
            }
            _ => Ok(()),
        };
        self.clear_cache();
        self.m.modify(FLASH_CR, 0, FLASH_CR_LOCK);
        self.unlocked = false;
        result
    }
}

/// Flash-Zugriff auf dem Chip: echtes Flash.
///
/// C: `*(uint32_t *)Address = ...` in `FLASH_Program_DoubleWord`
/// (`lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717`).
#[cfg(target_os = "none")]
pub struct HwFlashMemory;

#[cfg(target_os = "none")]
impl FlashMemory for HwFlashMemory {
    /// Liest das echte Flash, nie eine Kopie.
    ///
    /// C: Lesen über `__config_start` in `src/platform/common/stm32/config_flash.c`.
    fn bytes(&self) -> &[u8] {
        // SAFETY: Der Konfigurationsbereich ist auf dem Chip immer lesbar;
        // geschrieben wird nur über `program` mit `&mut self`.
        unsafe { core::slice::from_raw_parts(CONFIG_FLASH_START as *const u8, CONFIG_FLASH_SIZE) }
    }

    /// Prüft Bereich und Ausrichtung auf 8 Byte noch einmal, schreibt beide
    /// Worte mit `write_volatile`, dazwischen `isb()`, danach `dsb`.
    ///
    /// C: `FLASH_Program_DoubleWord` in
    /// `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717`.
    fn program(&mut self, addr: u32, low: u32, high: u32) {
        let offset = addr.wrapping_sub(CONFIG_FLASH_START);
        if offset < CONFIG_FLASH_SIZE as u32 && offset.is_multiple_of(8) {
            // SAFETY: Geprüfte, auf 8 Byte ausgerichtete Adresse im
            // Konfigurationsbereich. Dort liegt kein Programmcode;
            // `&mut self` schliesst nebenläufige Zugriffe aus.
            unsafe {
                core::ptr::write_volatile(addr as *mut u32, low);
                cortex_m::asm::isb();
                core::ptr::write_volatile((addr + 4) as *mut u32, high);
            }
            cortex_m::asm::dsb();
        }
    }
}
