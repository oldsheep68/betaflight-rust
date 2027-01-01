// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/persistent_at32bsp.c
//! Werte, die einen Reset überleben: Backup-Register des ERTC.
//!
//! Die Objekt-Nummern sind die Nummern der Backup-Register; das Enum kommt
//! aus `bf-hal-stm32`, weil es für alle Plattformen gleich ist.

use crate::mmio::Mmio;
use crate::regs::{
    CRM_APB1EN, CRM_APB1EN_PWC, CRM_CTRLSTS, CRM_CTRLSTS_RSTFC, CRM_CTRLSTS_SWRSTF, ERTC_BPR0,
    ERTC_WP, PWC_CTRL, PWC_CTRL_BPWEN,
};

pub use bf_hal_stm32::persistent::Obj;

/// Magic-Wert für `Obj::Magic`: `'B' 'e' 'f' '1'`.
///
/// C: `PERSISTENT_OBJECT_MAGIC_VALUE` in `src/platform/AT32/persistent_at32bsp.c:33`.
const PERSISTENT_OBJECT_MAGIC_VALUE: u32 = 0x4265_6631;

/// Liest ein persistentes Objekt aus seinem Backup-Register.
///
/// C: `persistentObjectRead` (`src/platform/AT32/persistent_at32bsp.c:35-39`),
/// dort `ertc_bpr_data_read`: `ERTC_BASE + 0x50 + 4 * Nummer`.
pub fn read(m: &impl Mmio, o: Obj) -> u32 {
    m.read(ERTC_BPR0 + 4 * o as u32)
}

/// Schreibt ein persistentes Objekt in sein Backup-Register.
///
/// C: `persistentObjectWrite` (`src/platform/AT32/persistent_at32bsp.c:41-46`).
/// C entsperrt und sperrt dabei doppelt, weil `ertc_bpr_data_write`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_ertc.c:1513-1527`) die
/// Schutzsequenz selbst noch einmal ausführt; hier genügt eine Sequenz.
pub fn write(m: &impl Mmio, o: Obj, v: u32) {
    m.write(ERTC_WP, 0xCA);
    m.write(ERTC_WP, 0x53);
    m.write(ERTC_BPR0 + 4 * o as u32, v);
    m.write(ERTC_WP, 0xFF);
}

/// Initialisiert die persistenten Objekte nach dem Einschalten.
///
/// C: `persistentObjectInit` (`src/platform/AT32/persistent_at32bsp.c:56-69`)
/// mit `persistentObjectRTCEnable` (:48-54): PWC-Takt und Backup-Zugriff
/// freischalten, dann die ERTC-Schreibsperre mit 0xFF, 0xCA, 0x53 einmal zu
/// und wieder auf schalten; C lässt sie danach offen. Bei fehlendem
/// Software-Reset-Flag oder falschem Magic werden die Register 1 bis 6
/// gelöscht und der Magic-Wert geschrieben. `init_sram_config`
/// (`src/platform/AT32/system_at32f43x.c`) wird nicht übernommen, weil es
/// auch die Schutzbytes der User System Data löscht (Vorgabe T-660).
/// Zum Schluss wird `CRM_CTRLSTS_RSTFC` gesetzt, damit ein alter
/// Software-Reset beim nächsten Einschalten nicht mehr gilt.
pub fn init(m: &impl Mmio) {
    m.modify(CRM_APB1EN, 0, CRM_APB1EN_PWC);
    m.modify(PWC_CTRL, 0, PWC_CTRL_BPWEN);
    // Wie C in `persistentObjectRTCEnable` (:52-53): Sperre zu (0xFF), dann
    // die Entsperrsequenz (0xCA, 0x53); danach ist der ERTC schreiboffen.
    m.write(ERTC_WP, 0xFF);
    m.write(ERTC_WP, 0xCA);
    m.write(ERTC_WP, 0x53);

    let was_soft_reset = m.read(CRM_CTRLSTS) & CRM_CTRLSTS_SWRSTF != 0;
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

    m.modify(CRM_CTRLSTS, 0, CRM_CTRLSTS_RSTFC);
}
