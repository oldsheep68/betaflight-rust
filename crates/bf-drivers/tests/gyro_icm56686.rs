// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm56686.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::icm56686::{detect, init};
use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::SimChip;
use gyro::{chip, compare_detect, compare_init};

#[test]
fn detect_alle_kennungen() {
    for who_am_i in 0u8..=u8::MAX {
        let mut sim = chip(ImuKind::Icm56686);
        sim.set(0x72, &[who_am_i]);
        let found = compare_detect("icm56686", &sim, detect);
        let expected = (who_am_i == 0x08).then_some(ImuKind::Icm56686);
        assert_eq!(found, expected, "WHO_AM_I {who_am_i:#04x}");
    }
}

#[test]
fn detect_neustart_haengt() {
    // Der Soft-Reset wird geschrieben, aber das Bit in REG_MISC2 löscht sich
    // nie: Die Erkennung läuft in die Zeitüberschreitung und meldet nichts.
    let mut sim = chip(ImuKind::Icm56686);
    sim.on_write(0x7F, 0x02, 0x7F, &[0x02]);
    let found = compare_detect("icm56686", &sim, detect);
    assert_eq!(found, None);
}

#[test]
fn init_alle_filter() {
    for hardware_lpf in 0..=4u8 {
        let sim = chip(ImuKind::Icm56686);
        let (ok, info) = compare_init(
            ImuKind::Icm56686,
            &sim,
            hardware_lpf,
            |_| {},
            |bus| init(bus, ImuKind::Icm56686, hardware_lpf),
        );
        assert!(ok, "Filter {hardware_lpf}");
        let expected = ImuKind::Icm56686.info();
        assert_eq!(info.scale, expected.scale, "Filter {hardware_lpf}: Scale");
        assert_eq!(
            info.gyro_rate_hz, expected.gyro_rate_hz,
            "Filter {hardware_lpf}: Gyrorate"
        );
        assert_eq!(
            info.acc_rate_hz, expected.acc_rate_hz,
            "Filter {hardware_lpf}: Accrate"
        );
        assert_eq!(
            info.acc_1g, expected.acc_1g,
            "Filter {hardware_lpf}: acc_1g"
        );
    }
}

#[test]
fn init_andere_vorgabewerte_hinter_dem_fenster() {
    // `change` setzt alle Werte in `indirect` auf 0x00 und einmal auf 0xFF.
    for wert in [0x00u8, 0xFF] {
        for hardware_lpf in 0..=4u8 {
            let sim = chip(ImuKind::Icm56686);
            let (ok, _) = compare_init(
                ImuKind::Icm56686,
                &sim,
                hardware_lpf,
                |c| {
                    if let Some(map) = &mut c.indirect {
                        for v in map.values_mut() {
                            *v = wert;
                        }
                    }
                },
                |bus| init(bus, ImuKind::Icm56686, hardware_lpf),
            );
            assert!(ok, "Vorgabewert {wert:#04x}, Filter {hardware_lpf}");
        }
    }
}

#[test]
fn init_fenster_wird_nie_bereit() {
    // REG_MISC2 bleibt 0: IREG_DONE kommt nie, jeder Fensterzugriff läuft in
    // die Zeitüberschreitung. C schreibt dann ohne zu lesen (Rückfall in
    // `modify_ireg`) und bricht die Einrichtung nicht ab.
    let sim = chip(ImuKind::Icm56686);
    let (ok, _) = compare_init(
        ImuKind::Icm56686,
        &sim,
        0,
        |c| c.set(0x7F, &[0x00]),
        |bus| init(bus, ImuKind::Icm56686, 0),
    );
    assert!(ok, "Einrichtung trotz nie bereitem Fenster");
}

#[test]
fn init_fremde_art() {
    // Eine Art, die nicht zu diesem Treiber gehört: `false` ohne Buszugriff.
    const ANDERE: [ImuKind; 22] = [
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
        ImuKind::Icm20689,
        ImuKind::Lsm6dso,
        ImuKind::Lsm6dsv16x,
        ImuKind::Lsm6dsv32x,
        ImuKind::Lsm6dsk320x,
        ImuKind::Bmi423,
        ImuKind::Icm45605,
        ImuKind::Icm45686,
        ImuKind::Icm40609d,
    ];
    for kind in ANDERE {
        for hardware_lpf in [0, 3, 7] {
            let mut sim = SimChip::new(BusKind::Spi);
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
