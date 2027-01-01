// SPDX-License-Identifier: GPL-3.0-or-later
//! Persistente Objekte in den RTC-Backup-Registern.
//!
//! C: `ref/betaflight/src/platform/STM32/persistent.c`,
//! `ref/betaflight/src/main/drivers/persistent.h`.
//! Die Nummern der Objekte sind die Nummern der RTC-Backup-Register.

/// Persistentes Objekt; die Diskriminante ist die RTC-Backup-Register-Nummer.
///
/// C: `persistentObjectId_e` in `ref/betaflight/src/main/drivers/persistent.h:20-58`.
#[repr(u8)]
pub enum Obj {
    Magic = 0,
    HseValue = 1,
    OverclockLevel = 2,
    ResetReason = 3,
    RtcHigh = 4,
    RtcLow = 5,
    SerialRxBaud = 6,
}

/// Magic-Wert für `Obj::Magic`.
///
/// C: `PERSISTENT_OBJECT_MAGIC_VALUE` in `ref/betaflight/src/platform/STM32/persistent.c:32`.
#[cfg(feature = "stm32f4")]
const MAGIC_VALUE: u32 =
    (('B' as u32) << 24) | (('e' as u32) << 16) | (('f' as u32) << 8) | ('1' as u32);

#[cfg(feature = "stm32f4")]
fn index(o: Obj) -> usize {
    o as u8 as usize
}

/// RTC-Schreibschutz ein- und danach wieder ausschalten.
///
/// C: `RTC_WriteProtectionCmd(ENABLE)` gefolgt von `RTC_WriteProtectionCmd(DISABLE)`
/// in `persistentObjectRTCEnable` (`ref/betaflight/src/platform/STM32/persistent.c`).
/// ENABLE schreibt `WPR = 0xFF`, DISABLE schreibt `WPR = 0xCA` und danach `WPR = 0x53`.
#[cfg(feature = "stm32f4")]
fn rtc_write_protection_reset() {
    stm32_metapac::RTC.wpr().write(|w| w.set_key(0xFF));
    stm32_metapac::RTC.wpr().write(|w| w.set_key(0xCA));
    stm32_metapac::RTC.wpr().write(|w| w.set_key(0x53));
}

/// Initialisiert die persistenten Objekte.
///
/// C: `persistentObjectInit` (`ref/betaflight/src/platform/STM32/persistent.c:98-146`):
/// zuerst `persistentObjectRTCEnable` (PWR-Takt, Backup-Schreibschutz aus,
/// RTC-Schreibschutz-Sequenz), dann Auswertung von `RCC_CSR.SFTRSTF` und
/// des Magic-Werts; bei fehlendem Software-Reset oder falschem Magic
/// werden Register 1 bis 6 gelöscht und der Magic-Wert geschrieben.
/// Danach `RCC_CSR.RMVF` wie `RCC_ClearFlag` in `systemInit`
/// (`ref/betaflight/src/platform/STM32/system_stm32f4xx.c:35-77`).
pub fn init() {
    #[cfg(feature = "stm32f4")]
    {
        stm32_metapac::RCC.apb1enr().modify(|r| r.set_pwren(true));
        stm32_metapac::PWR.cr1().modify(|r| r.set_dbp(true));
        rtc_write_protection_reset();

        let was_soft_reset = stm32_metapac::RCC.csr().read().sftrstf();

        if !was_soft_reset || read(Obj::Magic) != MAGIC_VALUE {
            for o in [
                Obj::HseValue,
                Obj::OverclockLevel,
                Obj::ResetReason,
                Obj::RtcHigh,
                Obj::RtcLow,
                Obj::SerialRxBaud,
            ] {
                write(o, 0);
            }
            write(Obj::Magic, MAGIC_VALUE);
        }

        stm32_metapac::RCC.csr().modify(|r| r.set_rmvf(true));
    }
    #[cfg(not(feature = "stm32f4"))]
    {
        // Ohne Feature ist kein Hardware-Zugriff verfügbar; die Schnittstelle
        // bleibt erhalten.
    }
}

/// Liest ein persistentes Objekt.
///
/// C: `persistentObjectRead` (`ref/betaflight/src/platform/STM32/persistent.c`),
/// dort `RTC_ReadBackupRegister(id)`.
pub fn read(o: Obj) -> u32 {
    #[cfg(feature = "stm32f4")]
    {
        stm32_metapac::RTC.bkpr(index(o)).read().bkp()
    }
    #[cfg(not(feature = "stm32f4"))]
    {
        let _ = o;
        0
    }
}

/// Schreibt ein persistentes Objekt.
///
/// C: `persistentObjectWrite` (`ref/betaflight/src/platform/STM32/persistent.c`),
/// dort `RTC_WriteBackupRegister(id, value)`.
pub fn write(o: Obj, v: u32) {
    #[cfg(feature = "stm32f4")]
    {
        stm32_metapac::RTC.bkpr(index(o)).write(|r| r.set_bkp(v));
    }
    #[cfg(not(feature = "stm32f4"))]
    {
        let _ = (o, v);
    }
}
