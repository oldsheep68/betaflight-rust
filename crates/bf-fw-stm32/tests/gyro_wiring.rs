// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/gyrodev.c und src/main/pg/bus_spi.c

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::{find, Config};
use bf_fw_stm32::gyro_wiring::{gyro_wiring, tag_to_pin, GyroWiring, WiringError};
use bf_hal_stm32::gpio::{Gpio, Pin};

/// Whitelist wie in `firmware/f405/src/board.rs`: USB, LED und
/// Gyro-SPI1 (PA5/PA6/PA7, PB12, PB13).
static ALLOWED_PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    Pin { port: 2, num: 14 },
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    Pin { port: 1, num: 12 },
    Pin { port: 1, num: 13 },
];

fn gpio() -> Gpio {
    Gpio::new(ALLOWED_PINS)
}

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

fn set_byte(cfg: &mut Config, pgn: u16, offset: usize, value: u8) {
    let idx = find(pgn).expect("PGN muss vorhanden sein");
    cfg.set_u8(idx, offset, value);
}

fn pa(num: u8) -> Pin {
    Pin { port: 0, num }
}

fn pb(num: u8) -> Pin {
    Pin { port: 1, num }
}

#[test]
fn jhef405pro_gyro_is_spi1() {
    let cfg = board_cfg();
    let wiring = gyro_wiring(&cfg, &gpio()).expect("JHEF405PRO-Gyro muss gefunden werden");
    assert_eq!(
        wiring,
        GyroWiring {
            spi: 1,
            sck: pa(5),
            sdi: pa(6),
            sdo: pa(7),
            cs: pb(12),
            exti: Some(pb(13)),
            af: 5,
        }
    );
}

#[test]
fn tag_to_pin_decodes() {
    assert_eq!(tag_to_pin(0), None);
    assert_eq!(tag_to_pin(0x10), Some(pa(0)));
    assert_eq!(tag_to_pin(0x2d), Some(pb(13)));
    assert_eq!(tag_to_pin(0xff), Some(Pin { port: 14, num: 15 }));
}

#[test]
fn cs_on_motor_pin_is_not_allowed() {
    let mut cfg = board_cfg();
    // CS auf PB0 (Motorpin): Tag ((1 + 1) << 4) | 0 = 0x20.
    set_byte(&mut cfg, 540, 3, 0x20);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::PinNotAllowed));
}

#[test]
fn cs_on_swd_pin_is_not_allowed() {
    let mut cfg = board_cfg();
    // CS auf PA13 (SWD): Tag ((0 + 1) << 4) | 13 = 0x1d.
    set_byte(&mut cfg, 540, 3, 0x1d);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::PinNotAllowed));
}

#[test]
fn spi3_is_unsupported() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 540, 2, 3);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::UnsupportedBus));
}

#[test]
fn bus_type_1_is_unsupported() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 540, 1, 1);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::UnsupportedBus));
}

#[test]
fn bus_type_0_is_no_gyro() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 540, 1, 0);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::NoGyro));
}

#[test]
fn missing_cs_is_no_gyro() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 540, 3, 0);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::NoGyro));
}

#[test]
fn no_exti_is_ok() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 540, 6, 0);
    let wiring = gyro_wiring(&cfg, &gpio()).expect("ohne EXTI muss es weitergehen");
    assert_eq!(wiring.exti, None);
    assert_eq!(wiring.spi, 1);
    assert_eq!(wiring.cs, pb(12));
    assert_eq!(wiring.af, 5);
}

#[test]
fn missing_sck_is_missing_pin() {
    let mut cfg = board_cfg();
    set_byte(&mut cfg, 520, 0, 0);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::MissingPin));
}

#[test]
fn sdo_on_swd_pin_is_not_allowed() {
    let mut cfg = board_cfg();
    // SDO auf PA13: Tag 0x1d.
    set_byte(&mut cfg, 520, 2, 0x1d);
    assert_eq!(gyro_wiring(&cfg, &gpio()), Err(WiringError::PinNotAllowed));
}
