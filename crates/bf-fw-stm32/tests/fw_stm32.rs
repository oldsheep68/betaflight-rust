// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/system_stm32f4xx.c

use bf_config::board::{BoardDefaults, Patch};
use bf_config::eeprom::save;
use bf_config::pg::{find, Config, PgState};
use bf_drivers::detect::GyroDrivers;
use bf_fw_stm32::board::{board_data, BoardDef};
use bf_fw_stm32::config::load_config;
use bf_fw_stm32::crash::{after_crash, count, needs_bootloader, CLEARED, MAGIC};
use bf_fw_stm32::led::led_on;
use bf_hal_api::storage::Storage;
use bf_hal_stm32::clock::ClockSource;
use bf_hal_stm32::gpio::Pin;

/// Boardvorgaben für das Test-Board, wie in `firmware/f411`: Kennung
/// und Quarz in Gruppe 18, Rest aus `BASE_DEFAULTS`.
static TEST_PATCHES: &[Patch] = &[
    Patch {
        pgn: 18,
        offset: 7,
        bytes: b"F411",
    },
    Patch {
        pgn: 18,
        offset: 13,
        bytes: &[25],
    },
];

static TEST_DEFAULTS: BoardDefaults = BoardDefaults {
    name: "TestBoard",
    patches: TEST_PATCHES,
};

/// Zweites, von `TEST_DEFAULTS` unterscheidbares `BoardDefaults`-Objekt:
/// gleiche Patches, aber anderer Name und anderer Speicherort, damit
/// `BoardDef` mit diesem `defaults` nicht mit dem Basis-`BoardDef`
/// gleich ist (Vergleich ueber `core::ptr::eq`).
static TEST_DEFAULTS_ALT: BoardDefaults = BoardDefaults {
    name: "TestBoardAlt",
    patches: TEST_PATCHES,
};

static OTHER_ALLOWED_PINS: &[Pin] = &[Pin { port: 0, num: 11 }];

fn def_f411() -> BoardDef {
    BoardDef {
        hse_mhz: 25,
        target_name: "STM32F411",
        board_identifier: *b"F411",
        mcu_type_name: "STM32F411CE",
        board_name: "TestBoard",
        manufacturer_id: "TestMfr",
        usb_product: "TestBoard",
        led: Some(Pin { port: 2, num: 13 }),
        allowed_pins: &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }],
        defaults: &TEST_DEFAULTS,
        gyros: GyroDrivers::MPU6000,
    }
}

/// `PartialEq` fuer `BoardDef`: identische Definitionen sind gleich,
/// jede einzelne Abweichung (jedes Feld und der `defaults`-Zeiger)
/// macht sie ungleich. Ohne diese Tests fallen Mutanten der
/// Feldvergleiche (`==`/`!=`) und der Verknuepfungen (`&&`/`||`)
/// nicht auf.
#[test]
fn board_def_equality_distinguishes_each_field() {
    let base = def_f411();
    assert_eq!(base, def_f411());
    assert!(base == def_f411());
    assert!(!(base != def_f411()));
    // Jede Abweichung einzeln, alle uebrigen Felder unveraendert.
    assert_ne!(
        base,
        BoardDef {
            hse_mhz: 26,
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            target_name: "STM32F411Other",
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            board_identifier: *b"F412",
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            mcu_type_name: "STM32F411Other",
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            board_name: "OtherBoard",
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            manufacturer_id: "OtherMfr",
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            usb_product: "OtherBoard",
            ..base
        }
    );
    assert_ne!(base, BoardDef { led: None, ..base });
    assert_ne!(
        base,
        BoardDef {
            led: Some(Pin { port: 2, num: 14 }),
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            allowed_pins: OTHER_ALLOWED_PINS,
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            defaults: &TEST_DEFAULTS_ALT,
            ..base
        }
    );
    assert_ne!(
        base,
        BoardDef {
            gyros: GyroDrivers::BMI270,
            ..base
        }
    );
    // Zweimal abweichende Felder bleiben ebenfalls ungleich.
    assert_ne!(
        base,
        BoardDef {
            hse_mhz: 8,
            target_name: "STM32F405",
            defaults: &TEST_DEFAULTS_ALT,
            ..base
        }
    );
}

fn group18(cfg: &bf_config::pg::Config) -> Vec<u8> {
    let idx = find(18).expect("PGN 18 vorhanden");
    cfg.bytes(idx).to_vec()
}

#[test]
fn board_data_uses_def_and_fixed_defaults() {
    let d = board_data(&def_f411(), [1, 2, 3]);
    assert_eq!(d.board_identifier, *b"F411");
    assert_eq!(d.target_name, "STM32F411");
    assert_eq!(d.mcu_type_name, "STM32F411CE");
    assert_eq!(d.board_name, "TestBoard");
    assert_eq!(d.manufacturer_id, "TestMfr");
    assert_eq!(d.hardware_revision, 0);
    assert!(!d.has_max7456);
    assert_eq!(d.capabilities, 1);
    assert_eq!(d.configuration_state, 0);
    assert_eq!(d.gyro_rate_hz, 0);
    assert_eq!(d.problems, 0);
    assert_eq!(d.spi_devices, 0);
    assert_eq!(d.i2c_devices, 0);
    assert_eq!(d.signature, [0; 32]);
    assert_eq!(d.build_date, *b"Dec 27 2026");
    assert_eq!(d.build_time, *b"16:45:00");
    assert_eq!(d.git_revision, *b"f2dcc02");
    assert_eq!(
        d.build_options,
        &[0x4026, 0x402b, 0x401c, 0x401f, 0x0294, 0x202b]
    );
    assert_eq!(d.uid, [1, 2, 3]);
}

#[test]
fn crash_count_without_magic_is_zero() {
    assert_eq!(count([0x1234, 7]), 0);
    assert_eq!(count([MAGIC, 2]), 2);
    assert_eq!(count([MAGIC, 0]), 0);
    assert_eq!(count([0, u32::MAX]), 0);
}

#[test]
fn crash_three_from_random_only_third_triggers() {
    let mut mem = [0xdead_beef, 0x1234_5678];
    mem = after_crash(mem);
    assert_eq!(count(mem), 1);
    assert!(!needs_bootloader(mem));
    mem = after_crash(mem);
    assert_eq!(count(mem), 2);
    assert!(!needs_bootloader(mem));
    mem = after_crash(mem);
    assert_eq!(count(mem), 3);
    assert!(needs_bootloader(mem));
}

#[test]
fn crash_cleared_resets_counting() {
    let mut mem = CLEARED;
    mem = after_crash(mem);
    mem = after_crash(mem);
    assert_eq!(count(mem), 2);
    assert!(!needs_bootloader(mem));
    let mut mem2 = CLEARED;
    mem2 = after_crash(mem2);
    assert!(!needs_bootloader(mem2));
    mem2 = after_crash(mem2);
    assert!(!needs_bootloader(mem2));
}

#[test]
fn crash_after_saturates() {
    assert_eq!(after_crash([MAGIC, u32::MAX]), [MAGIC, u32::MAX]);
    assert_eq!(after_crash([MAGIC, u32::MAX - 1]), [MAGIC, u32::MAX]);
}

#[test]
fn load_config_fallback_sets_board_and_hse() {
    let d = def_f411();
    for image in [vec![0xFF; 16384], vec![0u8; 16384], Vec::<u8>::new()] {
        let cfg = load_config(&image, &d);
        for idx in 0..98 {
            assert_ne!(cfg.state(idx), PgState::Unported, "Gruppe {idx} Unported");
        }
        let g = group18(&cfg);
        assert_eq!(&g[7..11], b"F411");
        assert_eq!(g[13], 25);
        assert_eq!(g[5], 0, "cpu_overclock bleibt 0");
        assert!(!cfg.is_dirty());
    }
}

#[test]
fn load_config_golden_uses_image_not_def() {
    let image = include_bytes!("../../../spec/contracts/golden/f405-config.bin");
    let d = def_f411();
    let cfg = load_config(image, &d);
    let g = group18(&cfg);
    assert_eq!(
        &g[7..11],
        b"F405",
        "boardIdentifier kommt aus dem Abbild, nicht aus def (F411)"
    );
    assert_eq!(g[13], 0, "hseMhz kommt aus dem Abbild, nicht aus def (25)");
}

/// CRC-16/CCITT, wie `bf_common::crc::crc16_ccitt_update` (Testlokal,
/// da `bf-fw-stm32` `bf-common` nicht direkt abhängt).
fn crc16_ccitt_update(mut crc: u16, data: &[u8]) -> u16 {
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Abbild mit nur einem Datensatz (PGN 5, Version 4, 12 Bytes).
fn single_group_image() -> Vec<u8> {
    let mut img = vec![178, 0xBE];
    let mut crc = crc16_ccitt_update(0xFFFF, &img);
    let mut record = Vec::new();
    record.extend_from_slice(&18u16.to_le_bytes());
    record.extend_from_slice(&5u16.to_le_bytes());
    record.push(4);
    record.push(0);
    record.extend_from_slice(&[9u8; 12]);
    crc = crc16_ccitt_update(crc, &record);
    img.extend(record);
    crc = crc16_ccitt_update(crc, &[0, 0]);
    img.extend([0, 0]);
    let inverted = !(((crc & 0xFF) << 8) | (crc >> 8));
    img.extend(inverted.to_le_bytes());
    img
}

#[test]
fn load_config_missing_group_keeps_rest() {
    let d = def_f411();
    let cfg = load_config(&single_group_image(), &d);
    let blackbox = find(5).expect("PGN 5 vorhanden");
    assert_eq!(cfg.bytes(blackbox), &[9u8; 12]);
    assert_eq!(cfg.state(blackbox), PgState::Loaded);
    let expected = Config::with_board(&TEST_DEFAULTS);
    for idx in 0..98 {
        if idx == blackbox {
            continue;
        }
        assert_eq!(cfg.bytes(idx), expected.bytes(idx), "Gruppe {idx}");
        assert_eq!(cfg.state(idx), PgState::Reset, "Gruppe {idx}");
    }
    assert!(!cfg.is_dirty());
}

#[test]
fn load_config_corrupt_crc_uses_board_defaults() {
    let mut image = include_bytes!("../../../spec/contracts/golden/f405-config.bin").to_vec();
    image[4758] ^= 0x01;
    let d = def_f411();
    let cfg = load_config(&image, &d);
    for idx in 0..98 {
        assert_ne!(cfg.state(idx), PgState::Unported, "Gruppe {idx} Unported");
    }
    let g = group18(&cfg);
    assert_eq!(&g[7..11], b"F411");
    assert_eq!(g[13], 25);
    assert!(!cfg.is_dirty());
}

#[derive(Debug, PartialEq)]
enum StorageError {
    Misaligned,
    OutOfBounds,
    NotErased,
}

struct RamStorage {
    data: Vec<u8>,
}

impl RamStorage {
    fn erased(size: usize) -> Self {
        Self {
            data: vec![0xFF; size],
        }
    }
}

impl Storage for RamStorage {
    type Error = StorageError;
    fn image(&self) -> &[u8] {
        &self.data
    }
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.data.fill(0xFF);
        Ok(())
    }
    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        if !offset.is_multiple_of(4) {
            return Err(StorageError::Misaligned);
        }
        let Some(end) = offset.checked_add(4) else {
            return Err(StorageError::OutOfBounds);
        };
        let Some(existing) = self.data.get(offset..end) else {
            return Err(StorageError::OutOfBounds);
        };
        if existing.iter().any(|&b| b != 0xFF) {
            return Err(StorageError::NotErased);
        }
        if let Some(slot) = self.data.get_mut(offset..end) {
            slot.copy_from_slice(&word.to_le_bytes());
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[test]
fn load_config_changed_value_survives_save_and_load() {
    let d = def_f411();
    let mut cfg = load_config(&vec![0xFF; 16384], &d);
    let blackbox = find(5).expect("PGN 5 vorhanden");
    cfg.set_u8(blackbox, 0, 42);
    assert!(cfg.is_dirty());
    let mut st = RamStorage::erased(16384);
    assert_eq!(save(&mut st, &mut cfg), Ok(true));
    let reloaded = load_config(st.image(), &d);
    assert_eq!(reloaded.u8_at(blackbox, 0), 42);
    assert_eq!(reloaded.state(blackbox), PgState::Loaded);
    let g = group18(&reloaded);
    assert_eq!(&g[7..11], b"F411");
    assert_eq!(g[13], 25);
    assert!(!reloaded.is_dirty());
}

#[test]
fn led_hse_pattern() {
    for (now, expected) in [
        (0, true),
        (499, true),
        (500, false),
        (999, false),
        (1000, true),
    ] {
        assert_eq!(led_on(now, ClockSource::Hse), expected, "Hse {now}");
    }
}

#[test]
fn led_hsi_pattern() {
    for (now, expected) in [(0, true), (99, true), (100, false), (200, true)] {
        assert_eq!(led_on(now, ClockSource::Hsi), expected, "Hsi {now}");
    }
}
