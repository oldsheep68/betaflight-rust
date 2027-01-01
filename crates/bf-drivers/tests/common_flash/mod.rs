// SPDX-License-Identifier: GPL-3.0-or-later
//! Lässt einen Flash-Treiber und sein C-Original an gleichen simulierten Bausteinen laufen und vergleicht jede
//! CS-Phase, jedes Ergebnis und am Ende den Speicher.
#![allow(dead_code)]

use bf_drivers::flash::{limit_to_page, FlashChip, FlashType};
use bf_hal_api::spi::SpiDevice;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{CSpi, Chip, SimSpi, SpiOp};

/// Zuordnung wie `flashSpiInit`: Antwort auf RDID, vier Bytes
pub type Identify<F> = fn([u8; 4]) -> Option<F>;

pub struct Pair<F: FlashChip, C: Chip> {
    pub rust: SimSpi<C>,
    pub c: CSpi<C>,
    pub driver: F,
    written: (u32, u32),
}

/// Vergleicht die Protokolle und leert sie.
pub fn same_log<C: Chip>(rust: &mut SimSpi<C>, c: &mut SimSpi<C>, what: &str) {
    let n = rust
        .log
        .iter()
        .zip(&c.log)
        .take_while(|(a, b)| a == b)
        .count();
    let show = |log: &[SpiOp]| format!("{:02X?}", &log[n.min(log.len())..log.len().min(n + 3)]);
    assert!(
        n == rust.log.len() && n == c.log.len(),
        "{what}: Vorgang {n} weicht ab.\n  Rust: {}\n  C:    {}",
        show(&rust.log),
        show(&c.log)
    );
    rust.log.clear();
    c.log.clear();
}

/// Sucht den Baustein auf beiden Seiten. `None`: Keine Seite kennt ihn.
pub fn pair<F: FlashChip, C: Chip + Clone>(
    chip: &C,
    dma: bool,
    identify: Identify<F>,
) -> Option<Pair<F, C>> {
    let mut rust = SimSpi::new(chip.clone(), dma);
    let mut c = CSpi::new(SimSpi::new(chip.clone(), dma));
    // Suche wie in flash.c, hier nicht Teil des Treibers
    rust.set_max_clock(5_000_000);
    rust.delay_ms(50);
    let mut id = [0u8; 4];
    rust.transfer(&[&[0x9F]], &mut id);
    let driver = identify(id);
    let found = c.flash_init();
    assert_eq!(
        driver.is_some(),
        found,
        "erkannt (Rust, C), Kennung {id:02X?}"
    );
    let mut driver = driver?;
    driver.configure(&mut rust);
    same_log(&mut rust, &mut c.sim, "Einrichtung");
    let (g, w) = (driver.geometry(), c.flash_geometry());
    assert_eq!(
        (
            g.sectors,
            g.page_size,
            g.sector_size,
            g.total_size,
            g.pages_per_sector,
            g.jedec_id
        ),
        (
            w.sectors,
            w.page_size,
            w.sector_size,
            w.total_size,
            w.pages_per_sector,
            w.jedec_id
        )
    );
    let kind = match g.flash_type {
        FlashType::Nor => 0,
        FlashType::Nand => 1,
        FlashType::Fram => 2,
    };
    assert_eq!(kind, w.flash_type);
    Some(Pair {
        rust,
        c,
        driver,
        written: (0, 0),
    })
}

impl<F: FlashChip, C: Chip> Pair<F, C> {
    /// Beendet laufende Vorgänge wie der DMA-Interrupt und vergleicht Protokoll und Meldungen.
    pub fn complete(&mut self, what: &str) {
        self.rust.complete();
        self.c.complete();
        self.check(what);
    }

    pub fn check(&mut self, what: &str) {
        if let Some(n) = self.driver.written(&mut self.rust) {
            self.written.0 += n;
            self.written.1 += 1;
        }
        assert_eq!(
            self.driver.written(&mut self.rust),
            None,
            "nur einmal melden"
        );
        if !self.rust.busy() {
            same_log(&mut self.rust, &mut self.c.sim, what);
            assert_eq!(self.rust.now_us, self.c.sim.now_us, "{what}: Zeit");
        }
        assert_eq!(self.written, self.c.flash_written(), "{what}: gemeldet");
    }

    /// Zeit ohne Busverkehr. Ein laufender Vorgang endet vorher: C fragt den Status erst beim Senden ab, Rust schon
    /// in `program`.
    pub fn idle(&mut self, us: u64) {
        self.complete("vor idle");
        self.rust.now_us += us;
        self.c.sim.now_us += us;
    }

    pub fn is_ready(&mut self) -> bool {
        let r = self.driver.is_ready(&mut self.rust);
        assert_eq!(r, self.c.flash_is_ready(), "is_ready");
        self.check("is_ready");
        r
    }

    pub fn erase_sector(&mut self, address: u32) {
        self.complete("vorher"); // sonst verliert C die Meldung (F-058)
        self.driver.erase_sector(&mut self.rust, address);
        self.driver.wait_ready(&mut self.rust); // wie flashEraseSector
        self.c.flash_erase_sector(address);
        self.check("erase_sector");
    }

    pub fn erase_all(&mut self) {
        self.complete("vorher"); // sonst verliert C die Meldung (F-058)
        self.driver.erase_all(&mut self.rust);
        self.c.flash_erase_all();
        self.check("erase_all");
    }

    /// Schreibt; mit DMA läuft der Vorgang danach noch, bis `complete` oder der nächste Aufruf ihn beendet.
    pub fn program(&mut self, address: u32, a: &[u8], b: &[u8]) -> u32 {
        self.complete("vor program");
        let parts = limit_to_page(self.driver.geometry(), address, [a, b]);
        let n = self.driver.program(&mut self.rust, address, parts);
        let keep = |d: &[u8]| -> &'static [u8] { Box::leak(d.to_vec().into_boxed_slice()) };
        assert_eq!(
            n,
            self.c.flash_program(address, keep(a), keep(b)),
            "angenommen"
        );
        self.check("program");
        n
    }

    pub fn flush(&mut self) {
        self.driver.flush(&mut self.rust);
        if self.driver.geometry().flash_type == FlashType::Nand {
            self.driver.wait_ready(&mut self.rust); // wie flashFlush
        }
        self.c.flash_flush();
        self.check("flush");
    }

    pub fn read(&mut self, address: u32, len: usize) -> Vec<u8> {
        self.complete("vorher"); // sonst verliert C die Meldung (F-058)
        let (mut r, mut c) = (vec![0xA5; len], vec![0xA5; len]);
        let n = self.driver.read(&mut self.rust, address, &mut r);
        assert_eq!(n as i32, self.c.flash_read(address, &mut c), "gelesen");
        assert_eq!(r, c, "Daten ab {address:#x}");
        self.check("read");
        r.truncate(n);
        r
    }

    /// Zufällige Folge aus allen Aufrufen, im Bereich ab `base` über `span` Bytes.
    pub fn random(&mut self, rng: &mut Rng, steps: usize, base: u32, span: u32) {
        for _ in 0..steps {
            let address = base + rng.next_u32() % span;
            match rng.next_u32() % 16 {
                0 => self.erase_sector(address),
                1 => self.flush(),
                2..=4 => {
                    self.read(address, 1 + rng.next_u32() as usize % 300);
                }
                5 | 6 => {
                    self.is_ready();
                }
                7 => self.idle(u64::from(rng.next_u32() % 2000)),
                8 => self.complete("complete"),
                _ => {
                    let mut data = vec![0u8; 256];
                    data.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
                    let a = 1 + rng.next_u32() as usize % 128;
                    let b = if rng.next_u32().is_multiple_of(2) {
                        0
                    } else {
                        1 + rng.next_u32() as usize % 127
                    };
                    self.program(address, &data[..a], &data[a..a + b]);
                }
            }
        }
        self.complete("Ende");
    }
}
