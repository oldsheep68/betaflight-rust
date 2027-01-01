// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Gyro-Teil des Bausteinorakels: Die C-Treiber erkennen ihren Baustein und nur diesen.

use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{CDevice, SimChip};

/// Treiber, Register und Wert von WHO_AM_I
const CHIPS: [(&str, u8, u8); 5] = [
    ("mpu6500", 0x75, 0x70),
    ("icm20689", 0x75, 0x98),
    ("icm456xx", 0x72, 0xE9),
    ("icm56686", 0x72, 0x08),
    ("icm40609", 0x75, 0x3B),
];

#[test]
fn detects_only_its_own_chip() {
    for (name, reg, id) in CHIPS {
        let c = CDevice::new(name, BusKind::Spi);
        let mut chip = SimChip::new(BusKind::Spi);
        chip.set(reg, &[id]);
        // Der Neustart löscht sein Bit in REG_MISC2 selbst (ICM-456xx, ICM-56686).
        chip.on_write(0x7F, 0x02, 0x7F, &[0x01]);
        assert!(c.gyro_detect(&mut chip).is_some(), "{name}");
        let mut other = SimChip::new(BusKind::Spi);
        other.set(reg, &[0x55]);
        other.on_write(0x7F, 0x02, 0x7F, &[0x01]);
        assert_eq!(c.gyro_detect(&mut other), None, "{name}");
    }
}
