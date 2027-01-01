// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm20689.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::icm20689::{detect, init};
use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::SimChip;
use gyro::{chip, compare_detect, compare_init};

/// Alle Arten ausser `Icm20689`; die drei ICM-Arten aus `detect` mit
/// passendem Baustein, die übrigen ohne ( `init` darf nicht zugreifen).
const ANDERE_ARTEN: [ImuKind; 22] = [
    ImuKind::Mpu6000,
    ImuKind::Bmi270,
    ImuKind::Icm42605,
    ImuKind::Icm42622p,
    ImuKind::Icm42686p,
    ImuKind::Icm42688p,
    ImuKind::Iim42652,
    ImuKind::Iim42653,
    ImuKind::Mpu6500,
    ImuKind::Mpu9250,
    ImuKind::Icm20601,
    ImuKind::Icm20602,
    ImuKind::Icm20608g,
    ImuKind::Lsm6dso,
    ImuKind::Lsm6dsv16x,
    ImuKind::Lsm6dsv32x,
    ImuKind::Lsm6dsk320x,
    ImuKind::Bmi423,
    ImuKind::Icm45605,
    ImuKind::Icm45686,
    ImuKind::Icm56686,
    ImuKind::Icm40609d,
];

#[test]
fn detect_alle_kennungen() {
    for who_am_i in 0u8..=u8::MAX {
        let mut sim = SimChip::new(BusKind::Spi);
        sim.set(0x75, &[who_am_i]);
        let found = compare_detect("icm20689", &sim, detect);
        let expected = match who_am_i {
            0xAC => Some(ImuKind::Icm20601),
            0x12 => Some(ImuKind::Icm20602),
            0xAF => Some(ImuKind::Icm20608g),
            0x98 => Some(ImuKind::Icm20689),
            _ => None,
        };
        assert_eq!(found, expected, "WHO_AM_I {who_am_i:#04x}");
    }
}

#[test]
fn detect_reset_loescht_kennung() {
    // Der Neustart löscht die Kennung: Schreiben von 0x80 nach 0x6B
    // setzt Register 0x75 auf 0. Beide Seiten lesen danach 0 und
    // melden nichts; verglichen werden Zugriffe und Ergebnis.
    let mut sim = chip(ImuKind::Icm20689);
    sim.on_write(0x6B, 0x80, 0x75, &[0x00]);
    let found = compare_detect("icm20689", &sim, detect);
    assert_eq!(found, None);
}

#[test]
fn init_icm20689_alle_filter() {
    for hardware_lpf in 0..=4u8 {
        let sim = chip(ImuKind::Icm20689);
        let (ok, _) = compare_init(
            ImuKind::Icm20689,
            &sim,
            hardware_lpf,
            |_| {},
            |bus| init(bus, ImuKind::Icm20689, hardware_lpf),
        );
        assert!(ok, "Filter {hardware_lpf}");
    }
}

#[test]
fn init_andere_arten() {
    // Nur `Icm20689` richtet dieser Treiber ein. Die drei anderen Arten
    // aus `detect` übernimmt der Treiber `mpu6500`; C liesse sie in
    // `icm20689SpiGyroDetect` auch hier zu, darum gibt es für sie
    // keinen Vergleich mit C: `false` ohne Buszugriff, wie für jede
    // andere Art.
    for kind in ANDERE_ARTEN {
        for hardware_lpf in 0..=4u8 {
            let mut sim = match kind {
                ImuKind::Icm20601 | ImuKind::Icm20602 | ImuKind::Icm20608g => chip(kind),
                _ => SimChip::new(BusKind::Spi),
            };
            assert!(
                !init(&mut sim, kind, hardware_lpf),
                "{kind:?} Filter {hardware_lpf}"
            );
            assert!(
                sim.log.is_empty(),
                "{kind:?} Filter {hardware_lpf}: {:?}",
                sim.log
            );
        }
    }
}
