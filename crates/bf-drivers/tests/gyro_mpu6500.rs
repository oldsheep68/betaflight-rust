// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_mpu6500.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::imu::ImuKind;
use bf_drivers::mpu6500::{detect, init};
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{CDevice, SimChip};
use gyro::{chip, compare_detect, compare_init};

/// Die fünf Arten, die dieser Treiber erkennt und einrichtet.
const KINDS: [ImuKind; 5] = [
    ImuKind::Mpu6500,
    ImuKind::Mpu9250,
    ImuKind::Icm20601,
    ImuKind::Icm20602,
    ImuKind::Icm20608g,
];

#[test]
fn detect_alle_kennungen() {
    for who_am_i in 0u8..=u8::MAX {
        // Diese drei meldet C hier ebenfalls, Rust nicht (eigener Treiber).
        if matches!(who_am_i, 0x42 | 0x44 | 0x47) {
            continue;
        }
        let mut sim = SimChip::new(BusKind::Spi);
        sim.set(0x75, &[who_am_i]);
        let found = compare_detect("mpu6500", &sim, detect);
        let expected = match who_am_i {
            0x70 => Some(ImuKind::Mpu6500),
            0x71 | 0x73 => Some(ImuKind::Mpu9250),
            0xAC => Some(ImuKind::Icm20601),
            0x12 => Some(ImuKind::Icm20602),
            0xAF => Some(ImuKind::Icm20608g),
            _ => None,
        };
        assert_eq!(found, expected, "WHO_AM_I {who_am_i:#04x}");
    }
}

#[test]
fn detect_icm426xx_meldet_rust_nicht() {
    // 0x42, 0x44 und 0x47 erkennt der icm426xx-Treiber mit Neustart.
    // C meldet sie hier ebenfalls; nur das Ergebnis unterscheidet
    // sich, die Busvorgänge sind gleich.
    for who_am_i in [0x42u8, 0x44, 0x47] {
        let mut sim = SimChip::new(BusKind::Spi);
        sim.set(0x75, &[who_am_i]);
        let mut c = sim.clone();
        let sensor = CDevice::new("mpu6500", BusKind::Spi).gyro_detect(&mut c);
        assert!(sensor.is_some(), "C erkennt {who_am_i:#04x}");
        assert_eq!(detect(&mut sim), None, "WHO_AM_I {who_am_i:#04x}");
        assert_eq!(sim.log, c.log, "WHO_AM_I {who_am_i:#04x}: Busvorgänge");
    }
}

#[test]
fn init_alle_arten_und_filter() {
    for kind in KINDS {
        for hardware_lpf in 0..=4u8 {
            let sim = chip(kind);
            let (ok, _) = compare_init(
                kind,
                &sim,
                hardware_lpf,
                |_| {},
                |bus| init(bus, kind, hardware_lpf),
            );
            assert!(ok, "{kind:?} Filter {hardware_lpf}");
        }
    }
}

#[test]
fn init_liest_nichts_zurueck() {
    // Der Baustein nimmt den Reset-Wert nicht an; da `init` kein
    // Register zurückliest, bleiben beide Seiten trotzdem gleich.
    for kind in KINDS {
        let sim = chip(kind);
        let (ok, _) = compare_init(
            kind,
            &sim,
            0,
            |c| c.on_write(0x6B, 0x80, 0x6B, &[0x00]),
            |bus| init(bus, kind, 0),
        );
        assert!(ok, "{kind:?}");
    }
}

#[test]
fn init_fremde_art() {
    // Eine Art, die nicht zu diesem Treiber gehört: `false` ohne Buszugriff.
    for hardware_lpf in 0..=4u8 {
        let mut sim = chip(ImuKind::Icm20689);
        assert!(!init(&mut sim, ImuKind::Icm20689, hardware_lpf));
        assert!(sim.log.is_empty(), "Filter {hardware_lpf}: {:?}", sim.log);
    }
}
