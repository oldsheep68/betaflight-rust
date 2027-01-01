// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/persistent.c
mod common;

use bf_hal_g4::boot::{map_system_memory, take_bootloader_request};
use bf_hal_g4::persistent::{self, Obj};
use bf_hal_g4::regs::{
    PWR_CR1, PWR_CR1_DBP, RCC_APB1ENR1, RCC_APB1_PWR, RCC_APB1_RTCAPB, RCC_APB2ENR,
    RCC_APB2_SYSCFG, RCC_BDCR, RCC_BDCR_RTCEN, RCC_CSR, RCC_CSR_RMVF, RCC_CSR_SFTRSTF,
    SYSCFG_MEMRMP, TAMP_BKP0R,
};
use common::{Model, Op};

/// C: `PERSISTENT_OBJECT_MAGIC_VALUE` (`src/platform/STM32/persistent.c:32`).
const MAGIC: u32 = 0x4265_6631;

/// C: `#define RESET_BOOTLOADER_REQUEST_ROM 1` (`src/main/drivers/persistent.h`).
const RESET_BOOTLOADER_REQUEST_ROM: u32 = 1;

fn bpr(n: u32) -> u32 {
    TAMP_BKP0R + 4 * n
}

/// C: `persistentObjectId_e` (`src/main/drivers/persistent.h`).
fn obj(n: u32) -> Obj {
    match n {
        0 => Obj::Magic,
        1 => Obj::HseValue,
        2 => Obj::OverclockLevel,
        3 => Obj::ResetReason,
        4 => Obj::RtcHigh,
        5 => Obj::RtcLow,
        6 => Obj::SerialRxBaud,
        _ => unreachable!("nur die sieben Backup-Register 0 bis 6"),
    }
}

#[test]
fn einschalten_ohne_software_reset_schreibt_magic() {
    let m = Model::new();
    persistent::init(&m);

    // Takte und Backup-Zugriff sind frei.
    assert_eq!(
        m.get(RCC_APB1ENR1) & (RCC_APB1_PWR | RCC_APB1_RTCAPB),
        RCC_APB1_PWR | RCC_APB1_RTCAPB
    );
    assert_eq!(m.get(PWR_CR1) & PWR_CR1_DBP, PWR_CR1_DBP);
    assert_eq!(m.get(RCC_BDCR) & RCC_BDCR_RTCEN, RCC_BDCR_RTCEN);

    // Register 1 bis 6 sind gelöscht, Register 0 trägt den Magic-Wert.
    for n in 1..=6 {
        assert_eq!(m.get(bpr(n)), 0, "Register {n}");
    }
    assert_eq!(m.get(bpr(0)), MAGIC);

    // Der Reset-Merker ist gelöscht.
    assert_ne!(m.get(RCC_CSR) & RCC_CSR_RMVF, 0);
}

#[test]
fn software_reset_mit_richtigem_magic_behaelt_alle_werte() {
    let m = Model::new();
    m.set(RCC_CSR, RCC_CSR_SFTRSTF);
    for n in 0..=6 {
        m.set(bpr(n), if n == 0 { MAGIC } else { 100 + n });
    }

    persistent::init(&m);

    for n in 0..=6 {
        let expect = if n == 0 { MAGIC } else { 100 + n };
        assert_eq!(m.get(bpr(n)), expect, "Register {n}");
    }
    // Kein Backup-Register wurde beschrieben.
    assert!(!m
        .writes()
        .iter()
        .any(|(a, _)| (TAMP_BKP0R..bpr(7)).contains(a)));
    assert_ne!(m.get(RCC_CSR) & RCC_CSR_RMVF, 0);
}

#[test]
fn software_reset_mit_falschem_magic_schreibt_neu() {
    let m = Model::new();
    m.set(RCC_CSR, RCC_CSR_SFTRSTF);
    m.set(bpr(0), 0xDEAD_BEEF);
    m.set(bpr(3), 77);

    persistent::init(&m);

    assert_eq!(m.get(bpr(0)), MAGIC);
    for n in 1..=6 {
        assert_eq!(m.get(bpr(n)), 0, "Register {n}");
    }
}

#[test]
fn jedes_objekt_belegt_sein_backup_register() {
    let m = Model::new();
    for n in 0..=6 {
        let value = 0x1000 + n;
        persistent::write(&m, obj(n), value);
        assert_eq!(persistent::read(&m, obj(n)), value, "Objekt {n}");
        assert_eq!(m.get(bpr(n)), value, "Register {n}");
        // Ein einziger Schreibzugriff, keine Sperrsequenz.
        assert_eq!(m.writes(), vec![(bpr(n), value)]);
        m.clear_log();
    }
}

#[test]
fn init_schreibt_in_fester_reihenfolge() {
    let m = Model::new();
    persistent::init(&m);
    assert_eq!(
        m.writes(),
        vec![
            (RCC_APB1ENR1, RCC_APB1_PWR | RCC_APB1_RTCAPB),
            (PWR_CR1, PWR_CR1_DBP),
            (RCC_BDCR, RCC_BDCR_RTCEN),
            (bpr(1), 0),
            (bpr(2), 0),
            (bpr(3), 0),
            (bpr(4), 0),
            (bpr(5), 0),
            (bpr(6), 0),
            (bpr(0), MAGIC),
            (RCC_CSR, RCC_CSR_RMVF),
        ]
    );
}

#[test]
fn bootloader_anfrage_wird_genau_einmal_erfuellt() {
    let m = Model::new();

    // Ohne Merker: kein Sprung, kein Schreiben.
    assert!(!take_bootloader_request(&m));
    assert!(m.writes().is_empty());

    persistent::write(&m, Obj::ResetReason, RESET_BOOTLOADER_REQUEST_ROM);
    m.clear_log();

    // Einmal verlangt: Merker löschen und true liefern.
    assert!(take_bootloader_request(&m));
    assert_eq!(m.get(bpr(3)), 0);

    // Zweimal nachgefragt: kein weiteres Schreiben, false.
    assert!(!take_bootloader_request(&m));
    assert_eq!(m.writes(), vec![(bpr(3), 0)]);
}

#[test]
fn andere_reset_werte_bleiben_unberuehrt() {
    let m = Model::new();
    for value in [0, 2, 3, u32::MAX] {
        persistent::write(&m, Obj::ResetReason, value);
        m.clear_log();
        assert!(!take_bootloader_request(&m), "Wert {value}");
        assert!(m.writes().is_empty(), "Wert {value}");
        assert_eq!(m.get(bpr(3)), value, "Wert {value}");
    }
}

#[test]
fn system_memory_schaltet_mit_erhaltenen_restbits_um() {
    for initial in [0xFFFF_FFFF, 0] {
        let m = Model::new();
        m.set(SYSCFG_MEMRMP, initial);
        map_system_memory(&m);

        assert_eq!(m.get(RCC_APB2ENR) & RCC_APB2_SYSCFG, RCC_APB2_SYSCFG);
        assert_eq!(
            m.get(SYSCFG_MEMRMP) & 0b111,
            0b001,
            "Startwert {initial:#X}"
        );
        // Übrige Bits bleiben.
        assert_eq!(m.get(SYSCFG_MEMRMP) & !0b111, initial & !0b111);
    }
}

#[test]
fn kaltstart_mit_gueltigem_magic_loescht_trotzdem() {
    let m = Model::new();
    // Backup-gepuffert: Magic gilt und ein Sprung ist angefordert, aber das
    // Software-Reset-Flag fehlt (Kaltstart).
    m.set(bpr(0), MAGIC);
    m.set(bpr(1), 42);
    m.set(bpr(3), RESET_BOOTLOADER_REQUEST_ROM);

    persistent::init(&m);

    // Wie C: `!wasSoftReset` dominiert die Oder-Bedingung, Register 1 bis 6
    // werden trotz gueltigem Magic geloescht, der Sprungwunsch ist verworfen.
    for n in 1..=6 {
        assert_eq!(m.get(bpr(n)), 0, "Register {n}");
    }
    assert_eq!(m.get(bpr(0)), MAGIC);
    // Wie C kurzschliesst (`!wasSoftReset || ...`): der Magic-Wert wird
    // nicht gelesen.
    assert!(!m.log().contains(&Op::Read(bpr(0))));
    assert!(!take_bootloader_request(&m));
}
