// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/persistent_at32bsp.c
mod common;

use bf_hal_at32::boot::take_bootloader_request;
use bf_hal_at32::persistent::{self, Obj};
use bf_hal_at32::regs::{
    CRM_APB1EN, CRM_APB1EN_PWC, CRM_CTRLSTS, CRM_CTRLSTS_RSTFC, CRM_CTRLSTS_SWRSTF, ERTC_BPR0,
    ERTC_WP, PWC_CTRL, PWC_CTRL_BPWEN,
};
use common::Model;

/// C: `PERSISTENT_OBJECT_MAGIC_VALUE` (`src/platform/AT32/persistent_at32bsp.c:33`).
const MAGIC: u32 = 0x4265_6631;

/// C: `#define RESET_BOOTLOADER_REQUEST_ROM 1` (`src/main/drivers/persistent.h:50`).
const RESET_BOOTLOADER_REQUEST_ROM: u32 = 1;

fn bpr(n: u32) -> u32 {
    ERTC_BPR0 + 4 * n
}

/// C: `persistentObjectId_e` (`src/main/drivers/persistent.h:28-46`).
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

    // PWC-Takt und Zugriff auf den batteriegepufferten Bereich sind frei.
    assert_eq!(m.get(CRM_APB1EN) & CRM_APB1EN_PWC, CRM_APB1EN_PWC);
    assert_eq!(m.get(PWC_CTRL) & PWC_CTRL_BPWEN, PWC_CTRL_BPWEN);

    // Register 1 bis 6 sind gelöscht, Register 0 trägt den Magic-Wert.
    for n in 1..=6 {
        assert_eq!(m.get(bpr(n)), 0, "Register {n}");
    }
    assert_eq!(m.get(bpr(0)), MAGIC);

    // Der Reset-Merker ist gelöscht.
    assert_ne!(m.get(CRM_CTRLSTS) & CRM_CTRLSTS_RSTFC, 0);
}

#[test]
fn software_reset_mit_richtigem_magic_behaelt_alle_werte() {
    let m = Model::new();
    m.set(CRM_CTRLSTS, CRM_CTRLSTS_SWRSTF);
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
        .any(|(a, _)| (ERTC_BPR0..bpr(7)).contains(a)));
    assert_ne!(m.get(CRM_CTRLSTS) & CRM_CTRLSTS_RSTFC, 0);
}

#[test]
fn software_reset_mit_falschem_magic_schreibt_neu() {
    let m = Model::new();
    m.set(CRM_CTRLSTS, CRM_CTRLSTS_SWRSTF);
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
    }
}

#[test]
fn write_entsperrt_und_sperrt_in_fester_reihenfolge() {
    let m = Model::new();
    persistent::write(&m, Obj::ResetReason, 0xAABB_CCDD);
    assert_eq!(
        m.writes(),
        [
            (ERTC_WP, 0xCA),
            (ERTC_WP, 0x53),
            (bpr(3), 0xAABB_CCDD),
            (ERTC_WP, 0xFF),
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
    assert_eq!(
        m.writes(),
        [
            (ERTC_WP, 0xCA),
            (ERTC_WP, 0x53),
            (bpr(3), 0),
            (ERTC_WP, 0xFF),
        ]
    );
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

/// Beweis für Abweichung D1 (Bericht spec/evidence/review/T-660.md): C schaltet
/// in `persistentObjectRTCEnable` (`persistent_at32bsp.c:48-54`) nach PWC-Takt
/// und BPWEN die ERTC-Schreibsperre mit 0xFF, 0xCA, 0x53 aus und lässt sie
/// offen. Beim Software-Reset mit gültigem Magic schreibt C danach nichts mehr
/// auf `ERTC_WP`; dort stand vorher 0xFF (Sperre zu, letzter Schreibzugriff).
#[test]
fn init_schaltet_ertc_schreibsperre_wie_c_aus() {
    let m = Model::new();
    m.set(CRM_CTRLSTS, CRM_CTRLSTS_SWRSTF);
    m.set(bpr(0), MAGIC);
    m.set(ERTC_WP, 0xFF);

    persistent::init(&m);

    let wp: Vec<(u32, u32)> = m
        .writes()
        .into_iter()
        .filter(|(a, _)| *a == ERTC_WP)
        .collect();
    assert_eq!(wp, [(ERTC_WP, 0xFF), (ERTC_WP, 0xCA), (ERTC_WP, 0x53)]);
    assert_eq!(m.get(ERTC_WP), 0x53, "Sperre muss wie in C offen bleiben");
}

/// Wie in C steht die Entsperrsequenz auf `ERTC_WP` vor den Schreibzugriffen
/// auf die Backup-Register (`persistent_at32bsp.c:52-53` vor :63-67). Die
/// ersten drei Schreibzugriffe auf `ERTC_WP` müssen 0xFF, 0xCA, 0x53 sein;
/// die doppelten Sequenzen der einzelnen `write`-Aufrufe sind in T-660
/// genehmigt („einmal genügt“).
#[test]
fn init_entsperrt_ertc_vor_den_backup_schreibzugriffen() {
    let m = Model::new();
    persistent::init(&m);

    let writes = m.writes();
    let erste_bpr = writes
        .iter()
        .position(|(a, _)| (ERTC_BPR0..bpr(7)).contains(a))
        .unwrap_or(writes.len());
    let wp: Vec<(u32, u32)> = writes
        .iter()
        .take(erste_bpr)
        .filter(|(a, _)| *a == ERTC_WP)
        .take(3)
        .copied()
        .collect();
    assert_eq!(wp, [(ERTC_WP, 0xFF), (ERTC_WP, 0xCA), (ERTC_WP, 0x53)]);
}
