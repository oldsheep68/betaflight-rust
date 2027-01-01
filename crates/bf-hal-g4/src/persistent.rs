// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/persistent.c
//! Werte, die einen Reset überleben: Backup-Register des TAMP.
//!
//! Die Objekt-Nummern sind die Nummern der Backup-Register; das Enum kommt
//! aus `bf-hal-stm32`, weil es für alle Plattformen gleich ist.

use crate::mmio::Mmio;
use crate::regs::{
    PWR_CR1, PWR_CR1_DBP, RCC_APB1ENR1, RCC_APB1_PWR, RCC_APB1_RTCAPB, RCC_BDCR, RCC_BDCR_RTCEN,
    RCC_CSR, RCC_CSR_RMVF, RCC_CSR_SFTRSTF, TAMP_BKP0R,
};

pub use bf_hal_stm32::persistent::Obj;

/// Magic-Wert für `Obj::Magic`: `'B' 'e' 'f' '1'`.
///
/// C: `PERSISTENT_OBJECT_MAGIC_VALUE` in `src/platform/STM32/persistent.c:32`.
const PERSISTENT_OBJECT_MAGIC_VALUE: u32 = 0x4265_6631;

/// Liest ein persistentes Objekt aus seinem Backup-Register.
///
/// C: `persistentObjectRead` (`src/platform/STM32/persistent.c:36-43`),
/// dort `HAL_RTCEx_BKUPRead`; auf dem G4 liegen die Backup-Register im TAMP.
pub fn read(m: &impl Mmio, o: Obj) -> u32 {
    m.read(TAMP_BKP0R + 4 * o as u32)
}

/// Schreibt ein persistentes Objekt in sein Backup-Register.
///
/// C: `persistentObjectWrite` (`src/platform/STM32/persistent.c:45-60`),
/// dort `HAL_RTCEx_BKUPWrite`. Im Gegensatz zum AT32 gibt es für die
/// TAMP-Backup-Register keine Schreibsperre; ein einziger Zugriff genügt.
pub fn write(m: &impl Mmio, o: Obj, v: u32) {
    m.write(TAMP_BKP0R + 4 * o as u32, v)
}

/// Initialisiert die persistenten Objekte nach dem Einschalten.
///
/// C: `persistentObjectInit` (`src/platform/STM32/persistent.c:124-146`) mit
/// `persistentObjectRTCEnable` (`src/platform/STM32/persistent.c:63-97`):
/// PWR- und RTCAPB-Takt und Backup-Zugriff freischalten, dann bei fehlendem
/// Software-Reset-Flag oder falschem Magic die Register 1 bis 6 löschen
/// und den Magic-Wert schreiben. Zum Schluss wird `RCC_CSR_RMVF` gesetzt,
/// damit ein alter Software-Reset beim nächsten Einschalten nicht mehr gilt.
pub fn init(m: &impl Mmio) {
    m.modify(RCC_APB1ENR1, 0, RCC_APB1_PWR | RCC_APB1_RTCAPB);
    // Einmal zurücklesen, damit der Takt wirklich läuft, bevor auf PWR
    // und RTC zugegriffen wird.
    let _ = m.read(RCC_APB1ENR1);
    m.modify(PWR_CR1, 0, PWR_CR1_DBP);
    m.modify(RCC_BDCR, 0, RCC_BDCR_RTCEN);

    let was_soft_reset = m.read(RCC_CSR) & RCC_CSR_SFTRSTF != 0;
    if !was_soft_reset || read(m, Obj::Magic) != PERSISTENT_OBJECT_MAGIC_VALUE {
        for o in [
            Obj::HseValue,
            Obj::OverclockLevel,
            Obj::ResetReason,
            Obj::RtcHigh,
            Obj::RtcLow,
            Obj::SerialRxBaud,
        ] {
            write(m, o, 0);
        }
        write(m, Obj::Magic, PERSISTENT_OBJECT_MAGIC_VALUE);
    }

    m.modify(RCC_CSR, 0, RCC_CSR_RMVF);
}
