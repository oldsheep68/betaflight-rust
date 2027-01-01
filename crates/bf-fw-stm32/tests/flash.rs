// SPDX-License-Identifier: GPL-3.0-or-later
//! Anschluss des Flash-Speichers und Selbsttest am simulierten Baustein.

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::boards::jhef411::JHEF411;
use bf_config::pg::{find, Config};
use bf_drivers::flash::{m25p16::M25p16, FlashChip};
use bf_fw_stm32::flash::{flash_wiring, spi_wiring, FlashTest, SpiWiring};
use bf_hal_api::spi::SpiDevice;
use bf_hal_stm32::gpio::{Gpio, Pin};
use bf_oracle_fc::spi::{NorChip, SimSpi, SpiOp};

const fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}
static PINS: &[Pin] = &[pin(2, 10), pin(2, 11), pin(2, 12), pin(1, 3), pin(1, 14)];

fn wiring(pins: &'static [Pin], change: impl Fn(&mut Config)) -> Option<SpiWiring> {
    let mut cfg = Config::with_board(&JHEF405PRO);
    change(&mut cfg);
    spi_wiring(&cfg, &Gpio::new(pins), 3)
}

fn set(cfg: &mut Config, pgn: u16, offset: usize, value: u8) {
    cfg.set_u8(find(pgn).unwrap(), offset, value);
}

#[test]
fn board_wiring() {
    let board = SpiWiring {
        bus: 3,
        sck: pin(2, 10),
        sdi: pin(2, 11),
        sdo: pin(2, 12),
        flash_cs: Some(pin(1, 3)),
        osd_cs: Some(pin(1, 14)),
        baro_cs: None,
    };
    assert_eq!(wiring(PINS, |_| {}), Some(board));
    assert!(
        wiring(&PINS[..4], |_| {}).is_none(),
        "OSD-CS nicht freigegeben"
    );
    assert!(
        wiring(&PINS[1..], |_| {}).is_none(),
        "SCK nicht freigegeben"
    );
    assert!(wiring(PINS, |c| set(c, 520, 10, 0)).is_none(), "ohne SCK");
    assert!(
        wiring(PINS, |c| set(c, 520, 11, 0x3C)).is_none(),
        "SDI auf PC12"
    );
    assert!(
        wiring(PINS, |c| set(c, 520, 12, 0x3B)).is_none(),
        "SDO auf PC11"
    );
    let other = wiring(PINS, |c| set(c, 506, 1, 2)).expect("Flash an SPI2");
    assert_eq!((other.flash_cs, other.osd_cs), (None, Some(pin(1, 14))));
    let none = wiring(PINS, |c| set(c, 524, 1, 0)).expect("ohne OSD");
    assert_eq!((none.flash_cs, none.osd_cs), (Some(pin(1, 3)), None));
}

#[test]
fn flash_on_spi2() {
    static PINS: &[Pin] = &[pin(1, 13), pin(1, 14), pin(1, 15), pin(1, 2), pin(1, 12)];
    let gpio = Gpio::new(PINS);
    let mut cfg = Config::with_board(&JHEF411);
    let board = SpiWiring {
        bus: 2,
        sck: pin(1, 13),
        sdi: pin(1, 14),
        sdo: pin(1, 15),
        flash_cs: Some(pin(1, 2)),
        osd_cs: Some(pin(1, 12)),
        baro_cs: None,
    };
    assert_eq!(flash_wiring(&cfg, &gpio), Some(board));
    assert!(flash_wiring(&cfg, &Gpio::new(&PINS[..4])).is_none());
    // Ohne Flash zählt der Bus des OSD-Bausteins, ohne beide gibt es keinen.
    set(&mut cfg, 506, 0, 0);
    let osd = flash_wiring(&cfg, &gpio).expect("nur OSD");
    assert_eq!(
        (osd.bus, osd.flash_cs, osd.osd_cs),
        (2, None, Some(pin(1, 12)))
    );
    set(&mut cfg, 524, 1, 0);
    assert!(flash_wiring(&cfg, &gpio).is_none());
    for bus in [0, 1, 4, 255] {
        assert!(spi_wiring(&cfg, &gpio, bus).is_none(), "Bus {bus}");
    }
    let cfg = Config::with_board(&JHEF405PRO);
    let pins = Gpio::new(self::PINS);
    assert_eq!(flash_wiring(&cfg, &pins), spi_wiring(&cfg, &pins, 3));
    assert!(flash_wiring(&cfg, &pins).is_some());
}

/// Lässt den Selbsttest laufen; `between` sieht den Bus nach jedem Schritt.
fn run(
    chip: NorChip,
    dma: bool,
    mut between: impl FnMut(&mut SimSpi<NorChip>),
) -> (FlashTest, SimSpi<NorChip>) {
    let mut driver = M25p16::identify(0xEF4017).unwrap();
    let mut bus = SimSpi::new(chip, dma);
    driver.configure(&mut bus);
    let mut test = FlashTest::new();
    test.step(&mut driver, &mut bus);
    assert_eq!(test.state(), "IDLE");
    test.start(bus.now_ms());
    for _ in 0..200_000 {
        if test.state() != "RUNNING" {
            break;
        }
        test.step(&mut driver, &mut bus);
        bus.now_us += 125;
        between(&mut bus);
    }
    (test, bus)
}

const W25Q64: (u32, u32, u32) = (0xEF4017, 128, 256);

fn chip() -> NorChip {
    NorChip::new(W25Q64.0, W25Q64.1, W25Q64.2)
}

#[test]
fn writes_verifies_and_leaves_the_sector_empty() {
    for dma in [false, true] {
        let (test, bus) = run(chip(), dma, |_| {});
        assert_eq!((test.state(), test.pages, test.errors), ("DONE", 256, 0));
        assert!(
            test.program_ms > 150 && test.erase_ms >= 2,
            "{} {}",
            test.program_ms,
            test.erase_ms
        );
        assert_eq!(bus.chip.mem, chip().mem);
        assert_eq!(bus.chip.ignored, 0);
        // nur der letzte Sektor wird verändert
        for op in &bus.log {
            if let SpiOp::Phase(p) = op {
                if matches!(p[0], 0x02 | 0xD8) {
                    assert_eq!(p[1], 0x7F);
                }
                assert_ne!(p[0], 0xC7, "nie den ganzen Speicher löschen");
            }
        }
    }
}

#[test]
fn refuses_a_used_sector() {
    let mut used = SimSpi::new(chip(), false);
    used.transfer(&[&[0x06]], &mut []);
    used.transfer(&[&[0x02, 0x7F, 0xFF, 0xFF, 0xFE]], &mut []); // letztes Byte des Speichers
    let (test, bus) = run(used.chip.clone(), false, |_| {});
    assert_eq!((test.state(), test.pages), ("NOT_EMPTY", 0));
    assert_eq!(bus.chip.mem, used.chip.mem);
}

#[test]
fn counts_wrong_bytes_and_ends_on_a_dead_chip() {
    // 0x7F0000 wird nach dem Schreiben nochmals verändert
    let mut done = false;
    let (test, _) = run(chip(), false, |bus| {
        if !done && bus.chip.mem.read(0x7F_0000, 1) != [0xFF] && !bus.chip.is_busy(bus.now_us) {
            bus.transfer(&[&[0x06]], &mut []);
            bus.transfer(&[&[0x02, 0x7F, 0, 1, 0]], &mut []);
            done = true;
        }
    });
    assert_eq!((test.state(), test.errors), ("DONE", 1));
    let (test, _) = run(chip(), false, |bus| {
        if bus.now_us > 1_200_000 {
            bus.chip.stuck = true;
        }
    });
    assert_eq!(test.state(), "FAILED");
}

/// Der Millisekundenzähler springt irgendwann während eines Schritts um, auch beim Start des Löschens.
#[test]
fn the_millisecond_may_change_at_any_moment() {
    for offset in (0..1000).step_by(20) {
        let mut first = true;
        let (test, _) = run(chip(), false, |bus| {
            if core::mem::take(&mut first) {
                bus.now_us += offset;
            }
        });
        assert_eq!((test.state(), test.errors), ("DONE", 0), "{offset}");
    }
}
