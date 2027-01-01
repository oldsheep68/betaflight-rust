// SPDX-License-Identifier: GPL-3.0-or-later
//! Anschluss, Erkennung und Messablauf des Barometers am simulierten Baustein.

use bf_config::boards::betafpvf405::BETAFPVF405;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::{find, Config};
use bf_fw_stm32::baro::{baro_wiring, spi_baro, Baro, BaroTask, BaroWiring, SpiBaro};
use bf_fw_stm32::flash::{flash_wiring, spi_wiring};
use bf_hal_api::device::BusKind;
use bf_hal_stm32::gpio::{Gpio, Pin};
use bf_oracle_fc::device::SimChip;

const SCL: Pin = Pin { port: 1, num: 8 };
const SDA: Pin = Pin { port: 1, num: 9 };

fn wiring(change: impl Fn(&mut Config)) -> Option<BaroWiring> {
    let mut cfg = Config::with_board(&JHEF405PRO);
    change(&mut cfg);
    baro_wiring(&cfg, &Gpio::new(&[SCL, SDA, Pin { port: 1, num: 6 }]))
}

fn set(cfg: &mut Config, pgn: u16, offset: usize, value: u8) {
    cfg.set_u8(find(pgn).unwrap(), offset, value);
}

#[test]
fn board_wiring() {
    assert_eq!(
        wiring(|_| {}),
        Some(BaroWiring {
            scl: SCL,
            sda: SDA,
            pull_up: false,
            clock_khz: 800,
            address: 0,
            hardware: 0,
        })
    );
    assert!(wiring(|c| set(c, 38, 0, 2)).is_none(), "SPI");
    assert!(wiring(|c| set(c, 38, 3, 2)).is_none(), "I2C2");
    assert!(wiring(|c| set(c, 518, 0, 0)).is_none(), "ohne SCL");
    assert!(wiring(|c| set(c, 518, 0, 0x20)).is_none(), "PB0 = Motor");
    assert!(wiring(|c| set(c, 518, 1, 0x28)).is_none(), "SDA auf PB8");
    assert!(wiring(|c| set(c, 518, 1, 0x27)).is_none(), "PB7 gesperrt");
    assert!(wiring(|c| set(c, 518, 0, 0x26)).is_some(), "SCL auf PB6");
    assert!(wiring(|c| set(c, 518, 5, 0xFF)).is_none(), "Takt");
}

const fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

/// Barometer und OSD an SPI3, Flash an SPI2.
#[test]
fn spi_wiring_of_the_betafpvf405() {
    static PINS: &[Pin] = &[
        pin(2, 10),
        pin(2, 11),
        pin(2, 12),
        pin(0, 15),
        pin(1, 13),
        pin(1, 14),
        pin(1, 15),
        pin(1, 12),
        pin(1, 3),
    ];
    let mut cfg = Config::with_board(&BETAFPVF405);
    let gpio = Gpio::new(PINS);
    let spi = spi_wiring(&cfg, &gpio, 3).unwrap();
    let all = (spi.flash_cs, spi.osd_cs, spi.baro_cs);
    assert_eq!(all, (None, Some(pin(0, 15)), Some(pin(1, 3))));
    let baro = SpiBaro {
        spi,
        cs: pin(1, 3),
        hardware: 1,
    };
    assert_eq!(spi_baro(&cfg, &gpio), Some(baro));
    assert!(baro_wiring(&cfg, &gpio).is_none());
    let flash = flash_wiring(&cfg, &gpio).unwrap();
    assert_eq!(
        (flash.bus, flash.flash_cs, flash.baro_cs),
        (2, Some(pin(1, 12)), None)
    );
    let no_cs = Gpio::new(PINS.split_last().unwrap().1);
    assert!(spi_baro(&cfg, &no_cs).is_none(), "CS nicht freigegeben");
    set(&mut cfg, 38, 0, 1);
    assert!(spi_baro(&cfg, &gpio).is_none(), "I2C");
    assert_eq!(spi_wiring(&cfg, &gpio, 3).unwrap().baro_cs, None);
    set(&mut cfg, 38, 0, 2);
    set(&mut cfg, 38, 1, 1);
    assert!(spi_baro(&cfg, &gpio).is_none(), "SPI1");
}

/// Kalibrierung und Messung aus dem Datenblatt des BMP280, Kapitel 3.12: 25,08 °C, 100653 Pa.
fn bmp280() -> SimChip {
    let mut c = SimChip::new(BusKind::I2c);
    c.only_address = Some(0x76);
    c.set(0xD0, &[0x58]);
    let words: [i32; 12] = [
        27504, 26435, -1000, 36477, -10685, 3024, 2855, 140, -7, 15500, -14600, 6000,
    ];
    let bytes: Vec<u8> = words
        .iter()
        .flat_map(|w| (*w as u16).to_le_bytes())
        .collect();
    c.set(0x88, &bytes);
    let (p, t) = (415_148u32 << 4, 519_888u32 << 4);
    c.set(0xF7, &p.to_be_bytes()[1..]);
    c.set(0xFA, &t.to_be_bytes()[1..]);
    c
}

#[test]
fn detection_follows_the_setting() {
    for (hardware, found) in [(0, true), (8, true), (4, true), (14, true), (1, false)] {
        let mut chip = bmp280();
        let baro = Baro::detect(&mut chip, hardware);
        assert_eq!(baro.is_some(), found, "{hardware}");
        assert!(baro.is_none_or(|b| b.name() == "BMP280"));
    }
    let mut empty = SimChip::new(BusKind::I2c);
    empty.only_address = Some(0x10);
    assert!(Baro::detect(&mut empty, 0).is_none());
}

#[test]
fn measures_in_the_background() {
    for busy_polls in [0, 1, 5] {
        let mut chip = bmp280();
        let baro = Baro::detect(&mut chip, 0).unwrap();
        chip.busy_polls = busy_polls;
        let start = u32::MAX - 100_000; // Überlauf des Mikrosekundenzählers mitten im Test
        let mut task = BaroTask::new(baro, start);
        let mut new = 0;
        for us in (0..1_000_000u32).step_by(50) {
            new += u32::from(task.step(&mut chip, start.wrapping_add(us)));
        }
        assert_eq!(new, task.samples);
        // Umwandlungszeit rund 30 ms und wenige ms Ablauf
        assert!((20..60).contains(&new), "{new} Werte je Sekunde");
        assert_eq!((task.pressure, task.temperature), (100_653, 2508));
    }
}

#[test]
fn never_blocks_on_a_silent_bus() {
    let mut chip = bmp280();
    let baro = Baro::detect(&mut chip, 0).unwrap();
    let mut task = BaroTask::new(baro, 0);
    chip.only_address = Some(0x10); // Baustein weg
    let (time, transfers) = (chip.now_us, chip.transfers());
    for us in (0..1_000_000u32).step_by(500) {
        task.step(&mut chip, us);
    }
    // Der Simulator rechnet 100 µs je Busvorgang; mehr Zeit darf nicht vergehen.
    let transfers = (chip.transfers() - transfers) as u32;
    assert!(transfers > 0);
    assert_eq!(chip.now_us - time, 100 * transfers, "kein Warten im Ablauf");
}
