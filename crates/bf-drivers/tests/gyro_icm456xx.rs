// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm456xx.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::icm456xx::{detect, init};
use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{BusOp, CDevice, SimChip};
use gyro::{c_driver, chip, compare_detect, compare_init};

const KINDS: [ImuKind; 2] = [ImuKind::Icm45605, ImuKind::Icm45686];

/// Die vier Adressen hinter dem Fenster, die die Einrichtung aus C beschreibt:
/// GYRO_SRC_CTRL, GYRO_UI_LPF_CFG, ACCEL_SRC_CTRL, ACCEL_UI_LPF_CFG.
const IREG_ADDRS: [u16; 4] = [0xA4A6, 0xA4AC, 0xA57B, 0xA583];

/// Setzt die Werte hinter dem Fenster auf das, was die Einrichtung schreiben würde;
/// nur die maskierten Bits ändern sich, der Rest bleibt wie nach dem Einschalten.
/// Dann schreibt C nichts.
fn setze_passende_werte(c: &mut SimChip, hardware_lpf: u8) {
    // Zielwert des Gyro-LPF je Filter wie in `getGyroLpfConfig`:
    // 0 normal → ODR/32 (4), 1 → ODR/16 (3), 2 → ODR/8 (2), 3 experimentell → ODR/4 (1),
    // jeder andere Wert → BYPASS (0). Ausgangswerte: 0xA4A6 = 0xFD, 0xA4AC = 0x7F,
    // 0xA57B = 0xBF, 0xA583 = 0xBF.
    let gyro_lpf = match hardware_lpf {
        0 => 0x7Cu8,
        1 => 0x7B,
        2 => 0x7A,
        3 => 0x79,
        _ => 0x78,
    };
    if let Some(map) = &mut c.indirect {
        map.insert(0xA4A6, 0xDD); // Bits 6:5 = 2 (INTERP_FIR)
        map.insert(0xA4AC, gyro_lpf); // Bits 2:0 = Filterwert
        map.insert(0xA57B, 0xBE); // Bits 1:0 = 2 (INTERP_FIR)
        map.insert(0xA583, 0xBA); // Bits 2:0 = 2 (ODR/8)
    }
}

#[test]
fn detect_every_id() {
    for id in 0..=u8::MAX {
        let mut c = chip(ImuKind::Icm45686);
        c.set(0x72, &[id]);
        let found = compare_detect("icm456xx", &c, detect);
        let expected = match id {
            0xE5 => Some(ImuKind::Icm45605),
            0xE9 => Some(ImuKind::Icm45686),
            _ => None,
        };
        assert_eq!(found, expected, "Kennung {id:#04x}");
    }
}

#[test]
fn detect_reset_hangs() {
    let mut c = chip(ImuKind::Icm45686);
    // Der Neustart löscht sein Bit in REG_MISC2 nicht: das Warten läuft in die Zeitüberschreitung.
    c.on_write(0x7F, 0x02, 0x7F, &[0x02]);
    assert_eq!(compare_detect("icm456xx", &c, detect), None);
}

#[test]
fn init_every_kind_and_filter() {
    for kind in KINDS {
        for hardware_lpf in 0..=4u8 {
            let (ok, _) = compare_init(
                kind,
                &chip(kind),
                hardware_lpf,
                |_| {},
                |bus| init(bus, kind, hardware_lpf),
            );
            assert!(ok, "{kind:?} Filter {hardware_lpf}");
        }
    }
}

#[test]
fn init_foreign_kind_without_access() {
    for kind in [ImuKind::Mpu6000, ImuKind::Icm42688p, ImuKind::Icm56686] {
        let mut bus = chip(ImuKind::Icm45686);
        assert!(!init(&mut bus, kind, 0), "{kind:?}");
        assert!(bus.log.is_empty(), "{kind:?}: doch ein Zugriff");
    }
}

#[test]
fn init_with_stuck_ireg_address() {
    // Je einmal jede der vier Adressen aus C in `indirect_stuck` legen.
    for kind in KINDS {
        for addr in IREG_ADDRS {
            let (ok, _) = compare_init(
                kind,
                &chip(kind),
                0,
                |c| c.indirect_stuck.push(addr),
                |bus| init(bus, kind, 0),
            );
            assert!(ok, "{kind:?}, klemmt {addr:#06x}");
        }
    }
}

#[test]
fn init_with_all_ireg_addresses_stuck() {
    // Alle vier zusammen: Rückfall auf den Vorgabewert (BYPASS beziehungsweise 0).
    for kind in KINDS {
        for hardware_lpf in 0..=4u8 {
            let (ok, _) = compare_init(
                kind,
                &chip(kind),
                hardware_lpf,
                |c| c.indirect_stuck.extend(IREG_ADDRS),
                |bus| init(bus, kind, hardware_lpf),
            );
            assert!(ok, "{kind:?} Filter {hardware_lpf}, alle Adressen klemmen");
        }
    }
}

#[test]
fn init_window_never_ready() {
    for kind in KINDS {
        // Register 0x7F auf 0: das Fenster wird nie bereit, jeder Filter versagt.
        let (ok, _) = compare_init(
            kind,
            &chip(kind),
            0,
            |c| c.set(0x7F, &[0x00]),
            |bus| init(bus, kind, 0),
        );
        assert!(ok, "{kind:?}");
    }
}

#[test]
fn init_values_already_match() {
    for kind in KINDS {
        for hardware_lpf in 0..=4u8 {
            let (ok, _) = compare_init(
                kind,
                &chip(kind),
                hardware_lpf,
                |c| setze_passende_werte(c, hardware_lpf),
                |bus| init(bus, kind, hardware_lpf),
            );
            assert!(ok, "{kind:?} Filter {hardware_lpf}");
        }
    }

    // Gegenprobe, damit der Fall nicht leer läuft: C schreibt bei schon passenden
    // Werten wirklich nicht hinter dem Fenster. Ein Schreibzugriff hinter dem Fenster
    // ist eine Burst-Übertragung ab 0x7C mit drei Bytes, also zwei `WriteNext` hintereinander.
    let (driver, sensor) = c_driver(ImuKind::Icm45686);
    let device = CDevice::new(driver, BusKind::Spi);
    let mut c = chip(ImuKind::Icm45686);
    assert_eq!(device.gyro_detect(&mut c), Some(sensor));
    c.log.clear();
    setze_passende_werte(&mut c, 0);
    assert!(device.gyro_init(&mut c, 0));
    let burst_write = c
        .log
        .windows(2)
        .any(|w| matches!(w, [BusOp::WriteNext(_), BusOp::WriteNext(_)]));
    assert!(!burst_write, "C schreibt trotz passender Werte");
}
