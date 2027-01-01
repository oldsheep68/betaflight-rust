// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_lsm6dsv16x.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::imu::ImuKind;
use bf_drivers::lsm6dsv::{detect_dsk, detect_dsv, init};
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{BusOp, SimChip};
use gyro::{chip, compare_detect, compare_init};

/// Die drei Arten, die dieser Treiber erkennt und einrichtet.
const KINDS: [ImuKind; 3] = [
    ImuKind::Lsm6dsv16x,
    ImuKind::Lsm6dsv32x,
    ImuKind::Lsm6dsk320x,
];

/// Baustein im Zustand nach der Erkennung, mit leerem Protokoll;
/// darauf setzt die Einrichtung in `compare_init` auf.
fn nach_erkennung(kind: ImuKind) -> SimChip {
    let mut sim = chip(kind);
    let found = match kind {
        ImuKind::Lsm6dsk320x => detect_dsk(&mut sim),
        _ => detect_dsv(&mut sim),
    };
    assert_eq!(found, Some(kind), "{kind:?} nicht erkannt");
    sim.log.clear();
    sim
}

#[test]
fn detect_alle_kennungen() {
    for kind in KINDS {
        for who_am_i in 0u8..=u8::MAX {
            let mut sim = chip(kind);
            sim.set(0x0F, &[who_am_i]);
            let found_dsv = compare_detect("lsm6dsv16x", &sim, detect_dsv);
            let found_dsk = compare_detect("lsm6dsk320x", &sim, detect_dsk);
            // 0x70 führen 16X und 32X über den Neustart und das Kennbit in
            // CTRL8 auseinander; 0x75 meldet nur der 320X-Treiber, ohne Neustart.
            let expected_dsv = if who_am_i == 0x70 {
                Some(if kind == ImuKind::Lsm6dsv32x {
                    ImuKind::Lsm6dsv32x
                } else {
                    ImuKind::Lsm6dsv16x
                })
            } else {
                None
            };
            assert_eq!(found_dsv, expected_dsv, "{kind:?} WHO_AM_I {who_am_i:#04x}");
            let expected_dsk = (who_am_i == 0x75).then_some(ImuKind::Lsm6dsk320x);
            assert_eq!(found_dsk, expected_dsk, "{kind:?} WHO_AM_I {who_am_i:#04x}");
        }
    }
}

#[test]
fn detect_reste_der_alten_firmware() {
    // Vor der Erkennung stehen noch Registerwerte der alten Firmware im
    // Baustein. Der Neustart in `detect_dsv` muss sie beseitigen, bevor
    // das Kennbit in CTRL8 über die Art entscheidet.
    for kind in KINDS {
        let mut sim = chip(kind);
        sim.set(0x10, &[0x3C]); // CTRL1
        sim.set(0x11, &[0x4C]); // CTRL2
        sim.set(0x17, &[0xFF]); // CTRL8
        let found_dsv = compare_detect("lsm6dsv16x", &sim, detect_dsv);
        let found_dsk = compare_detect("lsm6dsk320x", &sim, detect_dsk);
        let expected_dsv = match kind {
            ImuKind::Lsm6dsv16x => Some(ImuKind::Lsm6dsv16x),
            ImuKind::Lsm6dsv32x => Some(ImuKind::Lsm6dsv32x),
            // 0x75 passt nicht zum 16X-Treiber; der 320X-Treiber neustartet nicht.
            _ => None,
        };
        assert_eq!(found_dsv, expected_dsv, "{kind:?}");
        let expected_dsk = (kind == ImuKind::Lsm6dsk320x).then_some(ImuKind::Lsm6dsk320x);
        assert_eq!(found_dsk, expected_dsk, "{kind:?}");
    }
}

#[test]
fn detect_neustart_haengt() {
    // SW_RESET wird geschrieben, aber CTRL3 wird nie 0x44: Der Neustart
    // läuft in die Zeitüberschreitung, die Erkennung meldet nichts.
    for kind in [ImuKind::Lsm6dsv16x, ImuKind::Lsm6dsv32x] {
        let mut sim = chip(kind);
        sim.on_write(0x12, 0x01, 0x12, &[0x01]);
        let found = compare_detect("lsm6dsv16x", &sim, detect_dsv);
        assert_eq!(found, None, "{kind:?}");
    }
}

#[test]
fn detect_kennung_nach_neustart_falsch() {
    // Der Neustart läuft durch, aber die danach gelesene Kennung stimmt
    // nicht mehr mit der zuerst gelesenen überein.
    for kind in [ImuKind::Lsm6dsv16x, ImuKind::Lsm6dsv32x] {
        let mut sim = chip(kind);
        sim.on_write(0x12, 0x01, 0x0F, &[0x00]);
        let found = compare_detect("lsm6dsv16x", &sim, detect_dsv);
        assert_eq!(found, None, "{kind:?}");
    }
}

#[test]
fn init_alle_arten_und_filter() {
    for kind in KINDS {
        for hardware_lpf in 0..=3u8 {
            let sim = chip(kind);
            let (ok, info) = compare_init(
                kind,
                &sim,
                hardware_lpf,
                |_| {},
                |bus| init(bus, kind, hardware_lpf),
            );
            assert!(ok, "{kind:?} Filter {hardware_lpf}");
            let expected = kind.info();
            assert_eq!(info.scale, expected.scale, "{kind:?}: Scale");
            assert_eq!(
                info.gyro_rate_hz, expected.gyro_rate_hz,
                "{kind:?}: Gyrorate"
            );
            assert_eq!(info.acc_rate_hz, expected.acc_rate_hz, "{kind:?}: Accrate");
            assert_eq!(info.acc_1g, expected.acc_1g, "{kind:?}: acc_1g");
        }
    }
}

#[test]
fn init_neustart_haengt() {
    // Wie bei der Erkennung, jetzt als Änderung vor der Einrichtung:
    // CTRL3 wird nie 0x44, jeder Versuch scheitert, nach dreien bricht C ab.
    for kind in KINDS {
        let sim = chip(kind);
        let (ok, _) = compare_init(
            kind,
            &sim,
            0,
            |c| c.on_write(0x12, 0x01, 0x12, &[0x01]),
            |bus| init(bus, kind, 0),
        );
        assert!(!ok, "{kind:?}");
    }
}

#[test]
fn init_kennung_nach_neustart_falsch() {
    // Der Neustart läuft durch, aber die Kennung danach ist eine andere.
    for kind in KINDS {
        let sim = chip(kind);
        let (ok, _) = compare_init(
            kind,
            &sim,
            0,
            |c| c.on_write(0x12, 0x01, 0x0F, &[0x00]),
            |bus| init(bus, kind, 0),
        );
        assert!(!ok, "{kind:?}");
    }
}

#[test]
fn init_register_nimmt_wert_nicht_an() {
    // Jedes Register, das die Einrichtung schreibt, genau einmal: Es nimmt
    // den Wert nicht an. Die verifizierenden Schreibzugriffe scheitern,
    // die Einrichtung bricht nach drei Versuchen mit `false` ab.
    // Werte für Lsm6dsv16x mit Filter 0.
    let kind = ImuKind::Lsm6dsv16x;
    let writes: [(u8, u8); 10] = [
        (0x0D, 0x02), // INT1_CTRL
        (0x10, 0x10), // CTRL1
        (0x11, 0x10), // CTRL2
        (0x12, 0x44), // CTRL3
        (0x13, 0x02), // CTRL4
        (0x15, 0x04), // CTRL6
        (0x16, 0x01), // CTRL7
        (0x17, 0x03), // CTRL8
        (0x18, 0x08), // CTRL9
        (0x62, 0x01), // HAODR_CFG
    ];
    for (reg, value) in writes {
        let other = value ^ 0xFF;
        let sim = chip(kind);
        let (ok, _) = compare_init(
            kind,
            &sim,
            0,
            |c| c.on_write(reg, value, reg, &[other]),
            |bus| init(bus, kind, 0),
        );
        assert!(
            !ok,
            "{reg:#04x}: Einrichtung trotz abgelehntem Wert erfolgreich"
        );

        // Drei Versuche: Jeder schreibt SW_RESET genau einmal.
        let mut sim = nach_erkennung(kind);
        sim.on_write(reg, value, reg, &[other]);
        assert!(!init(&mut sim, kind, 0), "{reg:#04x}");
        let attempts = sim
            .log
            .iter()
            .filter(|op| **op == BusOp::Write(0, 0x12, 0x01))
            .count();
        assert_eq!(attempts, 3, "{reg:#04x}: Versuche");
    }
}

#[test]
fn init_fremde_art() {
    // Eine Art, die nicht zu diesem Treiber gehört: `false` ohne Buszugriff.
    const ANDERE: [ImuKind; 20] = [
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
        ImuKind::Bmi423,
        ImuKind::Icm45605,
        ImuKind::Icm45686,
        ImuKind::Icm56686,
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

#[test]
fn init_filter_ueber_3_wie_0() {
    // In C wäre das ein Feldindex hinter dem Array (undefiniert), darum
    // gibt es hier keinen Vergleich mit C: Werte über 3 gelten wie 0.
    for kind in KINDS {
        let mut wie_0 = nach_erkennung(kind);
        let mut ueber_3 = nach_erkennung(kind);
        let ok_0 = init(&mut wie_0, kind, 0);
        let ok_7 = init(&mut ueber_3, kind, 7);
        assert!(ok_0 && ok_7, "{kind:?}");
        assert_eq!(ueber_3.log, wie_0.log, "{kind:?}");
    }
}
