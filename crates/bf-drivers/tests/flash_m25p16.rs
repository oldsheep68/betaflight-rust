// SPDX-License-Identifier: GPL-3.0-or-later
//! NOR-Flash gegen das C-Original.
mod common_flash;

use bf_drivers::flash::m25p16::M25p16;
use bf_drivers::flash::FlashChip;
use bf_hal_api::spi::SpiDevice;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{NorChip, SimSpi, SpiOp};
use common_flash::{pair, Pair};

fn identify(id: [u8; 4]) -> Option<M25p16> {
    M25p16::identify(u32::from_be_bytes([0, id[0], id[1], id[2]]))
}

fn new(chip: &NorChip, dma: bool) -> Pair<M25p16, NorChip> {
    pair(chip, dma, identify).expect("bekannt")
}

const W25Q64: (u32, u32, u32) = (0xEF4017, 128, 256);
const W25Q256: (u32, u32, u32) = (0xEF4019, 512, 256);

fn chip((id, sectors, pages): (u32, u32, u32)) -> NorChip {
    NorChip::new(id, sectors, pages)
}

#[test]
fn every_known_id() {
    // alle Hersteller der Tabelle mit jeder Typnummer: gleiche Auswahl, Kenndaten und Einrichtung wie C
    let mut known = 0;
    for maker in [
        0xC2, 0x20, 0xEF, 0x85, 0x5E, 0x01, 0xE0, 0x68, 0xC8, 0xBA, 0xA1, 0x0B, 0xC4, 0x1C,
    ] {
        for kind in [
            0x20, 0xBA, 0x40, 0x30, 0x70, 0x60, 0x80, 0x71, 0x44, 0x41, 0x18,
        ] {
            for size in 0x14..=0x21 {
                let id = maker << 16 | kind << 8 | size;
                if id == 0xEF7119 {
                    continue; // W25M512, eigener Treiber
                }
                known += usize::from(pair(&chip((id, 8, 16)), false, identify).is_some());
            }
        }
    }
    assert_eq!(known, 42);
}

#[test]
fn random_sequences() {
    for seed in 1..=60u32 {
        let mut rng = Rng::new(seed);
        let kind = if seed % 3 == 0 { W25Q256 } else { W25Q64 };
        let mut p = new(&chip(kind), seed % 2 == 0);
        let base = if seed % 3 == 0 {
            0x0100_0000 - 4096
        } else {
            0x1_0000 - 4096
        };
        p.random(&mut rng, 400, base, 8192);
        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem);
        assert_eq!(p.rust.chip.ignored, 0, "Befehl im falschen Augenblick");
    }
}

#[test]
fn data_survives() {
    for (kind, address) in [(W25Q64, 0x7F_FF80), (W25Q256, 0x1FF_FF80)] {
        let mut p = new(&chip(kind), true);
        let data: Vec<u8> = (0..128).collect();
        assert_eq!(p.program(address, &data[..100], &data[100..]), 128);
        assert!(!p.is_ready(), "Vorgang läuft noch");
        assert_eq!(p.read(address, 128), data);
        p.erase_sector(address);
        assert_eq!(p.read(address, 128), vec![0xFF; 128]);
        p.program(0, &data, &[]);
        p.complete("program");
        p.erase_all();
        assert!(!p.is_ready());
        p.idle(60_000);
        assert!(p.is_ready());
        assert_eq!(p.read(0, 4), vec![0xFF; 4]);
    }
}

#[test]
fn report_survives_a_read() {
    // C-FIX(F-058): C vergisst die Meldung, wenn während des Sendens gelesen oder gelöscht wird
    let mut bus = SimSpi::new(chip(W25Q64), true);
    let mut d = M25p16::identify(W25Q64.0).expect("bekannt");
    assert_eq!(d.program(&mut bus, 0, [&[1, 2], &[3]]), 3);
    assert_eq!(d.written(&mut bus), None);
    d.read(&mut bus, 0, &mut [0; 4]);
    assert_eq!(d.written(&mut bus), Some(3));
    assert_eq!(d.written(&mut bus), None);
}

#[test]
fn page_boundary_limits_the_write() {
    let mut p = new(&chip(W25Q64), false);
    for (a, b, wanted) in [
        (10, 10, 16),
        (16, 5, 16),
        (17, 0, 16),
        (15, 1, 16),
        (3, 4, 7),
    ] {
        assert_eq!(p.program(0x1F0, &[1; 32][..a], &[2; 32][..b]), wanted);
        p.idle(1000);
    }
}

#[test]
fn stuck_chip_ends_after_the_time_limit() {
    // C-FIX(F-057): C wartet hier ohne Ende, darum ohne Vergleich
    let mut bus = SimSpi::new(chip(W25Q64), true);
    let mut d = M25p16::identify(W25Q64.0).expect("bekannt");
    bus.chip.stuck = true;
    let t = bus.now_ms();
    assert!(!d.wait_ready(&mut bus));
    assert!((5000..5010).contains(&(bus.now_ms() - t)));
    bus.log.clear();
    assert_eq!(d.program(&mut bus, 0, [&[1], &[]]), 0);
    assert_eq!(d.written(&mut bus), None);
    d.erase_sector(&mut bus, 0);
    d.erase_all(&mut bus);
    assert_eq!(d.read(&mut bus, 0, &mut [0; 4]), 0);
    let only_status = |o: &SpiOp| match o {
        SpiOp::Phase(p) => p[0] == 0x05,
        _ => true,
    };
    assert!(bus.log.iter().all(only_status));
    assert_eq!(bus.log.last(), Some(&SpiOp::Clock(133_000_000)));
    bus.chip.stuck = false;
    assert!(d.is_ready(&mut bus));
}
