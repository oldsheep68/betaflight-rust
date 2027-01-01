// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Konfiguration im Flash des AT32F435: acht Sektoren zu 2 KiB ab `0x08004000`,
//! wortweise. Bank 2 wird nie entsperrt, die Konfiguration liegt in Bank 1.
//!
//! Die Treiberfunktionen stehen in
//! `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c`.

use bf_hal_api::clock::{micros_to_cycles, Clock};
use bf_hal_api::storage::Storage;

use crate::mmio::Mmio;
use crate::regs::{
    FLASH_ADDR, FLASH_CTRL, FLASH_CTRL_ERSTR, FLASH_CTRL_FPRGM, FLASH_CTRL_OPLK, FLASH_CTRL_SECERS,
    FLASH_STS, FLASH_STS_EPPERR, FLASH_STS_OBF, FLASH_STS_ODF, FLASH_STS_PRGMERR, FLASH_UNLOCK,
};

pub use bf_hal_stm32::flash::FlashError;

/// Erster Byte des Konfigurationsbereichs in Bank 1.
///
/// C: `__config_start` (Linker-Symbol) in `src/platform/common/stm32/config_flash.c:55`;
/// die Adresse `0x08004000` ist Vorgabe von T-663.
pub const CONFIG_FLASH_START: u32 = 0x0800_4000;

/// Größe des Konfigurationsbereichs in Byte: acht Sektoren zu 2 KiB.
///
/// C: Bereich zwischen `__config_start` und `__config_end` in
/// `src/platform/common/stm32/config_flash.c`.
pub const CONFIG_FLASH_SIZE: usize = 16384;

/// Größe eines Flash-Sektors in Byte (AT32F435).
///
/// C: Sektoraufbau in `lib/main/AT32F43x/drivers/inc/at32f435_437_flash.h`.
pub const SECTOR_SIZE: usize = 2048;

/// Erster Entsperr-Schlüssel.
///
/// C: `FLASH_UNLOCK_KEY1` in `flash_unlock`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:288-294`).
const KEY1: u32 = 0x4567_0123;

/// Zweiter Entsperr-Schlüssel.
///
/// C: `FLASH_UNLOCK_KEY2` in `flash_unlock`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:288-294`).
const KEY2: u32 = 0xCDEF_89AB;

/// Zeitgrenze für das Löschen eines Sektors in Mikrosekunden.
///
/// C: Zählschleife mit `ERASE_TIMEOUT` in `flash_bank1_operation_wait_for`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:239-256`); hier über die Uhr.
const ERASE_TIMEOUT_US: u32 = 1_000_000;

/// Zeitgrenze für das Programmieren eines Wortes in Mikrosekunden.
///
/// C: `PROGRAMMING_TIMEOUT` in `flash_word_program`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:606-618`); hier über die Uhr.
const WORD_TIMEOUT_US: u32 = 1_000;

/// Flash-Inhalt und Interrupt-Steuerung, getrennt von den Registern.
///
/// C: der direkte Speicherzugriff `*(__IO uint32_t*)address = data` in
/// `flash_word_program` (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:606-618`)
/// und das Maskieren der Interrupts in `configWriteWord`
/// (`src/platform/common/stm32/config_flash.c:619-650`).
pub trait FlashMemory {
    /// Ganzer Konfigurationsbereich, wie er im Flash steht.
    ///
    /// C: Lesen über `__config_start` in `src/platform/common/stm32/config_flash.c`.
    fn bytes(&self) -> &[u8];

    /// Ein Wort an `addr` in den Flash schreiben.
    ///
    /// C: `*(__IO uint32_t*)address = data;` in `flash_word_program`
    /// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:610`).
    fn program(&mut self, addr: u32, word: u32);

    /// Sperrt alle Interrupts, liefert ob sie vorher offen waren.
    ///
    /// C: `__get_PRIMASK()` und `__disable_irq()` in `configWriteWord`
    /// (`src/platform/common/stm32/config_flash.c:622-624`).
    fn irq_off(&mut self) -> bool;

    /// Stellt den Interrupt-Zustand wieder her, auch nach einem Fehler.
    ///
    /// C: `__set_PRIMASK(primask)` in `configWriteWord`
    /// (`src/platform/common/stm32/config_flash.c:645`); der Aufrufer, der die
    /// Interrupts schon maskiert hatte, bleibt maskiert.
    fn irq_restore(&mut self, were_on: bool);
}

/// Konfiguration im Flash: acht Sektoren zu 2 KiB, wortweise.
///
/// C: `config_streamer_t` in `src/main/config/config_streamer.c:40` und der
/// Flash-Zugriff in den AT32F4-Zweigen von `src/platform/common/stm32/config_flash.c`.
pub struct ConfigFlash<M: Mmio, C: Clock, F: FlashMemory> {
    m: M,
    clock: C,
    memory: F,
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
            unlocked: false,
        }
    }

    /// Auf den Abschluss der laufenden Operation warten.
    ///
    /// Liest `FLASH_STS`, solange `OBF` gesetzt ist; danach `PRGMERR` → `Sequence`,
    /// `EPPERR` → `Protected`. Die Zeitgrenze läuft über die Uhr. Ist sie
    /// überschritten, arbeitet die Hardware noch: Der Aufrufer löscht das
    /// Operationsbit, und alle weiteren `write_word` bis zum nächsten `begin`
    /// liefern `Protected`.
    ///
    /// C: `flash_bank1_operation_wait_for` in
    /// `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:239-256` und
    /// `flash_bank1_operation_status_get` in
    /// `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:156-170`.
    fn wait_ready(&mut self, timeout_us: u32) -> Result<(), FlashError> {
        let start = self.clock.cycles();
        let limit = micros_to_cycles(timeout_us, self.clock.cycles_per_us());
        loop {
            let sts = self.m.read(FLASH_STS);
            if sts & FLASH_STS_OBF == 0 {
                if sts & FLASH_STS_PRGMERR != 0 {
                    return Err(FlashError::Sequence);
                }
                if sts & FLASH_STS_EPPERR != 0 {
                    return Err(FlashError::Protected);
                }
                return Ok(());
            }
            if self.clock.cycles().wrapping_sub(start) >= limit {
                // Die Hardware arbeitet noch; nicht weiter auf sie vertrauen.
                self.unlocked = false;
                return Err(FlashError::Timeout);
            }
        }
    }

    /// Einen Sektor an `addr` löschen, mit gesperrten Interrupts.
    ///
    /// C: `flash_sector_erase` in
    /// `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:355-369`, aufgerufen
    /// mit gesperrten Interrupts aus `configWriteWord`
    /// (`src/platform/common/stm32/config_flash.c:619-650`).
    fn erase_sector(&mut self, addr: u32) -> Result<(), FlashError> {
        let were_on = self.memory.irq_off();
        self.m.modify(FLASH_CTRL, 0, FLASH_CTRL_SECERS);
        self.m.write(FLASH_ADDR, addr);
        self.m.modify(FLASH_CTRL, 0, FLASH_CTRL_ERSTR);
        let result = self.wait_ready(ERASE_TIMEOUT_US);
        // Wie C auch nach einem Fehler zurücksetzen.
        self.m.modify(FLASH_CTRL, FLASH_CTRL_SECERS, 0);
        self.memory.irq_restore(were_on);
        result
    }

    /// Ein Wort an `addr` programmieren, mit gesperrten Interrupts.
    ///
    /// C: `flash_word_program` in
    /// `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:606-618`.
    fn program_word(&mut self, addr: u32, word: u32) -> Result<(), FlashError> {
        let were_on = self.memory.irq_off();
        self.m.modify(FLASH_CTRL, 0, FLASH_CTRL_FPRGM);
        self.memory.program(addr, word);
        let result = self.wait_ready(WORD_TIMEOUT_US);
        // Wie C auch nach einem Fehler zurücksetzen.
        self.m.modify(FLASH_CTRL, FLASH_CTRL_FPRGM, 0);
        self.memory.irq_restore(were_on);
        result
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

    /// Bank 1 entsperren, Merker löschen und alle acht Sektoren löschen.
    /// Beim ersten Fehler wird abgebrochen.
    ///
    /// C: `configUnlock` und `configClearFlags` in den AT32F4-Zweigen von
    /// `src/platform/common/stm32/config_flash.c:446` und `:514` sowie
    /// `flash_unlock` in `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:288-294`.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.m.write(FLASH_UNLOCK, KEY1);
        self.m.write(FLASH_UNLOCK, KEY2);
        self.unlocked = true;
        self.m.write(
            FLASH_STS,
            FLASH_STS_ODF | FLASH_STS_PRGMERR | FLASH_STS_EPPERR,
        );
        for sector in 0..(CONFIG_FLASH_SIZE / SECTOR_SIZE) {
            let addr = CONFIG_FLASH_START + (sector * SECTOR_SIZE) as u32;
            self.erase_sector(addr)?;
        }
        Ok(())
    }

    /// Ein Wort an `offset` schreiben. Die Prüfungen stehen in der Reihenfolge
    /// des Originals: Ausrichtung, Bereich (auch bei Überlauf), dann Entsperrung.
    ///
    /// C: `configWriteWord` in `src/platform/common/stm32/config_flash.c:619-650`
    /// und `flash_word_program` in
    /// `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:606-618`.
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
        let addr = CONFIG_FLASH_START + offset as u32;
        self.program_word(addr, word)
    }

    /// Bank 1 sperren (`OPLK`). Immer, auch nach einem Fehler.
    ///
    /// C: `configLock` in `src/platform/common/stm32/config_flash.c:488` und
    /// `flash_lock` in `lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:323-327`.
    fn finish(&mut self) -> Result<(), Self::Error> {
        self.m.modify(FLASH_CTRL, 0, FLASH_CTRL_OPLK);
        self.unlocked = false;
        Ok(())
    }
}

/// Flash-Zugriff auf dem Chip: echtes Flash und PRIMASK.
///
/// C: `*(__IO uint32_t*)address = data` in `flash_word_program`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:610`) und
/// `__get_PRIMASK`/`__set_PRIMASK` in `configWriteWord`
/// (`src/platform/common/stm32/config_flash.c:619-650`).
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

    /// Prüft Bereich und Ausrichtung noch einmal, schreibt mit `write_volatile`,
    /// danach `dsb`.
    ///
    /// C: `*(__IO uint32_t*)address = data;` in `flash_word_program`
    /// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:610`).
    fn program(&mut self, addr: u32, word: u32) {
        let offset = addr.wrapping_sub(CONFIG_FLASH_START);
        if offset < CONFIG_FLASH_SIZE as u32 && offset.is_multiple_of(4) {
            // SAFETY: Geprüfte, ausgerichtete Adresse im Konfigurationsbereich.
            // Dort liegt kein Programmcode; `&mut self` schliesst nebenläufige
            // Zugriffe aus.
            unsafe { core::ptr::write_volatile(addr as *mut u32, word) };
            cortex_m::asm::dsb();
        }
    }

    /// Sperrt alle Interrupts über PRIMASK, liefert ob sie vorher offen waren.
    ///
    /// C: `__get_PRIMASK()` und `__disable_irq()` in `configWriteWord`
    /// (`src/platform/common/stm32/config_flash.c:622-624`).
    fn irq_off(&mut self) -> bool {
        let were_on = cortex_m::register::primask::read().is_active();
        cortex_m::interrupt::disable();
        were_on
    }

    /// Stellt PRIMASK wieder her, auch wenn der Aufrufer sie schon maskiert hatte.
    ///
    /// C: `__set_PRIMASK(primask)` in `configWriteWord`
    /// (`src/platform/common/stm32/config_flash.c:645`).
    fn irq_restore(&mut self, were_on: bool) {
        if were_on {
            // SAFETY: Nur aufrufen, wenn die Interrupts vorher offen waren
            // (`were_on` aus `irq_off`); sonst bliebe PRIMASK unverändert
            // maskiert, wie `__set_PRIMASK(primask)` in C.
            unsafe { cortex_m::interrupt::enable() };
        }
    }
}
