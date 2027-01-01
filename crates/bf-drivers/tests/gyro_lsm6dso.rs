// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_lsm6dso_init.c

#[path = "common/gyro.rs"]
mod gyro;

use std::cell::Cell;

use bf_drivers::imu::ImuKind;
use bf_drivers::lsm6dso::{detect, init};
use bf_oracle_fc::device::{CGyroInfo, SimChip};
use gyro::{chip, compare_detect, compare_init};

/// Register, die C in `lsm6dsoConfig` über `lsm6dsoWriteRegisterBits` liest und ändert.
const READ_MODIFY_WRITE_REGS: [u8; 5] = [0x0B, 0x12, 0x13, 0x15, 0x18];

/// Einrichtung gegen C vergleichen; der Abschluss legt die Rate von `init` in einer `Cell` ab
/// und gibt `true` zurück. Liefert (C bricht nicht ab, Rate aus Rust, Kennwerte aus C).
fn compare_init_rate(
    chip: &SimChip,
    hardware_lpf: u8,
    change: impl Fn(&mut SimChip),
) -> (bool, u16, CGyroInfo) {
    let rate = Cell::new(0u16);
    let (ok, info) = compare_init(ImuKind::Lsm6dso, chip, hardware_lpf, change, |bus| {
        rate.set(init(bus));
        true
    });
    (ok, rate.get(), info)
}

#[test]
fn detect_every_id() {
    for id in 0..=u8::MAX {
        let mut c = chip(ImuKind::Lsm6dso);
        c.set(0x0F, &[id]);
        let found = compare_detect("lsm6dso", &c, detect);
        let expected = (id == 0x6C).then_some(ImuKind::Lsm6dso);
        assert_eq!(found, expected, "Kennung {id:#04x}");
    }
}

#[test]
fn init_every_freq_fine() {
    for value in 0..=u8::MAX {
        let (ok, rate, info) =
            compare_init_rate(&chip(ImuKind::Lsm6dso), 0, |c| c.set(0x63, &[value]));
        assert!(ok, "INTERNAL_FREQ_FINE {value:#04x}");
        assert_eq!(rate, info.gyro_rate_hz, "INTERNAL_FREQ_FINE {value:#04x}");
    }
}

#[test]
fn init_read_modify_write_registers_extremes() {
    for reg in READ_MODIFY_WRITE_REGS {
        for value in [0x00u8, 0xFF] {
            let (ok, rate, info) =
                compare_init_rate(&chip(ImuKind::Lsm6dso), 0, |c| c.set(reg, &[value]));
            assert!(ok, "Register {reg:#04x} = {value:#04x}");
            assert_eq!(
                rate, info.gyro_rate_hz,
                "Register {reg:#04x} = {value:#04x}"
            );
        }
    }
}

#[test]
fn init_reset_write_does_not_stick() {
    // Der Neustart in CTRL3_C nimmt seinen Wert nicht an: das spätere
    // Lese-Ändere-Schreibe auf demselben Register muss den alten Wert lesen.
    let (ok, rate, info) = compare_init_rate(&chip(ImuKind::Lsm6dso), 0, |c| {
        c.on_write(0x12, 0x01, 0x12, &[0x00]);
    });
    assert!(ok);
    assert_eq!(rate, info.gyro_rate_hz);
}

#[test]
fn init_ignores_hardware_lpf() {
    // Der LSM6DSO-Treiber in C kennt keine Filteroptionen; `hardware_lpf`
    // bleibt dort ohne Wirkung, jeder Wert verhält sich wie jeder andere.
    for hardware_lpf in 0..=u8::MAX {
        let (ok, rate, info) = compare_init_rate(&chip(ImuKind::Lsm6dso), hardware_lpf, |_| {});
        assert!(ok, "Filter {hardware_lpf}");
        assert_eq!(rate, info.gyro_rate_hz, "Filter {hardware_lpf}");
    }
}
