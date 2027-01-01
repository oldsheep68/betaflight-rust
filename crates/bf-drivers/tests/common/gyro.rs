// SPDX-License-Identifier: GPL-3.0-or-later
//! Gyros: Rust und C laufen gegen denselben simulierten Baustein; jeder Busvorgang und jede Pause wird verglichen.
#![allow(dead_code)]

use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{CDevice, CGyroInfo, SimChip};

/// C-Treiber und Nummer aus `mpuSensor_e`
pub fn c_driver(kind: ImuKind) -> (&'static str, u32) {
    match kind {
        ImuKind::Mpu6500 => ("mpu6500", 5),
        ImuKind::Mpu9250 => ("mpu6500", 6),
        ImuKind::Icm20601 => ("mpu6500", 7),
        ImuKind::Icm20602 => ("mpu6500", 8),
        ImuKind::Icm20608g => ("mpu6500", 9),
        ImuKind::Icm20689 => ("icm20689", 11),
        ImuKind::Bmi423 => ("bmi423", 20),
        ImuKind::Lsm6dso => ("lsm6dso", 21),
        ImuKind::Lsm6dsv16x => ("lsm6dsv16x", 23),
        ImuKind::Lsm6dsk320x => ("lsm6dsk320x", 24),
        ImuKind::Icm45605 => ("icm456xx", 25),
        ImuKind::Icm45686 => ("icm456xx", 26),
        ImuKind::Icm56686 => ("icm56686", 27),
        ImuKind::Icm40609d => ("icm40609", 28),
        ImuKind::Lsm6dsv32x => ("lsm6dsv16x", 29),
        _ => panic!("{kind:?} ist nicht im Vergleichsbau"),
    }
}

/// Ein Baustein dieser Art nach dem Einschalten.
pub fn chip(kind: ImuKind) -> SimChip {
    let mut chip = SimChip::new(BusKind::Spi);
    match kind {
        ImuKind::Mpu6500 => chip.set(0x75, &[0x70]),
        ImuKind::Mpu9250 => chip.set(0x75, &[0x71]),
        ImuKind::Icm20601 => chip.set(0x75, &[0xAC]),
        ImuKind::Icm20602 => chip.set(0x75, &[0x12]),
        ImuKind::Icm20608g => chip.set(0x75, &[0xAF]),
        ImuKind::Icm20689 => chip.set(0x75, &[0x98]),
        ImuKind::Icm40609d => chip.set(0x75, &[0x3B]),
        ImuKind::Lsm6dso => chip.set(0x0F, &[0x6C]),
        ImuKind::Lsm6dsv16x | ImuKind::Lsm6dsv32x | ImuKind::Lsm6dsk320x => {
            chip.set(
                0x0F,
                &[if kind == ImuKind::Lsm6dsk320x {
                    0x75
                } else {
                    0x70
                }],
            );
            // Der Neustart setzt CTRL3 zurück und lässt in CTRL8 das Kennbit der Art stehen.
            chip.on_write(0x12, 0x01, 0x12, &[0x44]);
            let variant = if kind == ImuKind::Lsm6dsv32x { 0x04 } else { 0 };
            chip.on_write(0x12, 0x01, 0x17, &[variant]);
        }
        ImuKind::Bmi423 => {
            chip.set(0x00, &[0xAB]);
            chip.dummy = 2;
        }
        ImuKind::Icm45605 | ImuKind::Icm45686 | ImuKind::Icm56686 => {
            let id = match kind {
                ImuKind::Icm45605 => 0xE5,
                ImuKind::Icm45686 => 0xE9,
                _ => 0x08,
            };
            chip.set(0x72, &[id]);
            // Neustart fertig, Registerfenster bereit
            chip.on_write(0x7F, 0x02, 0x7F, &[0x01]);
            chip.indirect = Some(
                [0xA4A6u16, 0xA4AC, 0xA4AA, 0xA57B, 0xA583, 0xA267, 0xA26B]
                    .into_iter()
                    .map(|a| (a, 0xF7u8.rotate_left(u32::from(a) % 8)))
                    .collect(),
            );
        }
        _ => panic!("{kind:?} ist nicht im Vergleichsbau"),
    }
    chip
}

fn same_log(rust: &SimChip, c: &SimChip, what: &str) {
    let n = rust
        .log
        .iter()
        .zip(&c.log)
        .take_while(|(a, b)| a == b)
        .count();
    assert!(
        n == rust.log.len() && n == c.log.len(),
        "{what}: Busvorgang {n} weicht ab.\n  Rust: {:?}\n  C:    {:?}\n  davor: {:?}",
        &rust.log[n..rust.log.len().min(n + 3)],
        &c.log[n..c.log.len().min(n + 3)],
        &c.log[n.saturating_sub(3)..n]
    );
}

/// Erkennung mit dem C-Treiber `driver` und mit Rust gegen je eine Kopie von `chip`.
/// Vergleicht Busvorgänge und Ergebnis und gibt dieses zurück.
pub fn compare_detect(
    driver: &str,
    chip: &SimChip,
    detect: impl Fn(&mut SimChip) -> Option<ImuKind>,
) -> Option<ImuKind> {
    let (mut rust, mut c) = (chip.clone(), chip.clone());
    let found = detect(&mut rust);
    let sensor = CDevice::new(driver, BusKind::Spi).gyro_detect(&mut c);
    same_log(&rust, &c, &format!("{driver} erkennen"));
    assert_eq!(found.map(|k| c_driver(k).1), sensor, "{driver}: Ergebnis");
    found
}

/// Einrichtung: C erkennt den Baustein zuerst (`kind` muss dabei herauskommen), danach richten beide Seiten
/// je eine Kopie davon ein. `change` ändert den Baustein zwischen Erkennung und Einrichtung.
/// Vergleicht Busvorgänge und Rückgabe und gibt diese mit den Kennwerten aus C zurück; `false`: C bricht den Start ab.
pub fn compare_init(
    kind: ImuKind,
    chip: &SimChip,
    hardware_lpf: u8,
    change: impl Fn(&mut SimChip),
    init: impl Fn(&mut SimChip) -> bool,
) -> (bool, CGyroInfo) {
    let (driver, sensor) = c_driver(kind);
    let mut c = chip.clone();
    let device = CDevice::new(driver, BusKind::Spi);
    assert_eq!(device.gyro_detect(&mut c), Some(sensor), "{kind:?} in C");
    c.log.clear();
    change(&mut c);
    let mut rust = c.clone();
    let ok = init(&mut rust);
    let c_ok = device.gyro_init(&mut c, hardware_lpf);
    let what = format!("{kind:?} einrichten, Filter {hardware_lpf}");
    same_log(&rust, &c, &what);
    assert_eq!(ok, c_ok, "{what}: Ergebnis");
    (ok, device.gyro_info())
}
