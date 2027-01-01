// SPDX-License-Identifier: GPL-3.0-or-later
//! F-RAM FM25V02A gegen das C-Original.
mod common_flash;

use bf_drivers::flash::fm25v02a::Fm25v02a;
use bf_drivers::flash::{limit_to_page, FlashChip, FlashType};
use bf_hal_api::spi::SpiDevice;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{CSpi, FramChip, SimSpi};
use common_flash::same_log;

const TOTAL_SIZE: u32 = 32 * 1024;
const SECTOR_SIZE: u32 = 2048;

/// Eigene Einrichtung mit Vergleich wie `common_flash::Pair`, weil `flash.c` hier zuerst
/// 4, dann 9 Bytes Kennung liest und `pair` nur 4 Bytes übergibt.
struct FramPair {
    rust: SimSpi<FramChip>,
    c: CSpi<FramChip>,
    driver: Fm25v02a,
    written: (u32, u32),
}

impl FramPair {
    /// Sucht den Baustein auf beiden Seiten. `None`: Keine Seite kennt ihn oder die
    /// Geometrie ist nach `configure` genullt (C: `flashDeviceInit` meldet dann falsch).
    fn new(chip: &FramChip, dma: bool) -> Option<Self> {
        let mut rust = SimSpi::new(chip.clone(), dma);
        let mut c = CSpi::new(SimSpi::new(chip.clone(), dma));
        // Suche wie in flash.c: erst 4 Bytes, bei 0x7F-Präfix dann 9 Bytes
        rust.set_max_clock(5_000_000);
        rust.delay_ms(50);
        let mut id4 = [0u8; 4];
        rust.transfer(&[&[0x9F]], &mut id4);
        let driver = if id4.iter().all(|&b| b == 0x7F) {
            let mut id9 = [0u8; 9];
            rust.transfer(&[&[0x9F]], &mut id9);
            Fm25v02a::identify(&id9)
        } else {
            None
        };
        let found = c.flash_init();
        let Some(mut driver) = driver else {
            assert!(!found, "C erkennt unerwartet etwas, Kennung {id4:02X?}");
            return None;
        };
        driver.configure(&mut rust);
        // C meldet Erfolg nur, wenn die Geometrie nach configure nicht genullt ist
        // (flashDeviceInit: `haveFlash && flashDevice.geometry.totalSize > 0`)
        let rust_ok = driver.geometry().total_size > 0;
        assert_eq!(rust_ok, found, "erkannt (Rust, C), Kennung {id4:02X?}");
        if !rust_ok {
            return None;
        }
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
        Some(Self {
            rust,
            c,
            driver,
            written: (0, 0),
        })
    }

    /// Beendet laufende Vorgänge wie der DMA-Interrupt und vergleicht Protokoll und Meldungen.
    fn complete(&mut self, what: &str) {
        self.rust.complete();
        self.c.complete();
        self.check(what);
    }

    fn check(&mut self, what: &str) {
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

    /// Zeit ohne Busverkehr.
    fn idle(&mut self, us: u64) {
        self.complete("vor idle");
        self.rust.now_us += us;
        self.c.sim.now_us += us;
    }

    fn is_ready(&mut self) -> bool {
        let r = self.driver.is_ready(&mut self.rust);
        assert_eq!(r, self.c.flash_is_ready(), "is_ready");
        self.check("is_ready");
        r
    }

    fn erase_sector(&mut self, address: u32) {
        self.complete("vorher"); // sonst verliert C die Meldung (F-058)
        self.driver.erase_sector(&mut self.rust, address);
        self.driver.wait_ready(&mut self.rust); // wie flashEraseSector
        self.c.flash_erase_sector(address);
        self.check("erase_sector");
    }

    fn erase_all(&mut self) {
        self.complete("vorher"); // sonst verliert C die Meldung (F-058)
        self.driver.erase_all(&mut self.rust);
        self.c.flash_erase_all();
        self.check("erase_all");
    }

    /// Schreibt; mit DMA läuft der Vorgang danach noch, bis `complete` oder der nächste Aufruf ihn beendet.
    fn program(&mut self, address: u32, a: &[u8], b: &[u8]) -> u32 {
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

    /// Wie `program`, aber ohne `limit_to_page`: prüft die eigene Begrenzung des Treibers
    /// gegen C. Dort kürzt `flashPageProgramContinue` in flash.c die Stücke und der Treiber in
    /// `pageProgramContinue` noch einmal auf dasselbe Mass.
    fn program_raw(&mut self, address: u32, a: &[u8], b: &[u8]) -> u32 {
        self.complete("vor program_raw");
        let n = self.driver.program(&mut self.rust, address, [a, b]);
        let keep = |d: &[u8]| -> &'static [u8] { Box::leak(d.to_vec().into_boxed_slice()) };
        assert_eq!(
            n,
            self.c.flash_program(address, keep(a), keep(b)),
            "angenommen (roh)"
        );
        self.check("program_raw");
        n
    }

    fn read(&mut self, address: u32, len: usize) -> Vec<u8> {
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
    fn random(&mut self, rng: &mut Rng, steps: usize, base: u32, span: u32) {
        for _ in 0..steps {
            let address = base + rng.next_u32() % span;
            match rng.next_u32() % 16 {
                0 => self.erase_sector(address),
                1 => self.idle(u64::from(rng.next_u32() % 2000)),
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

fn fram() -> FramChip {
    FramChip::new()
}

#[test]
fn identification() {
    // Letztes Byte 0x08 (Standard) und 0x48 (erweitert): erkannt
    for last in [0x08u8, 0x48] {
        let mut chip = fram();
        chip.id[8] = last;
        assert!(
            FramPair::new(&chip, false).is_some(),
            "Kennung mit letztem Byte {last:#04X} erkannt"
        );
    }
    // Alle anderen Werte für das letzte Byte: nicht erkannt
    for last in 0..=255u8 {
        if last == 0x08 || last == 0x48 {
            continue;
        }
        let mut chip = fram();
        chip.id[8] = last;
        assert!(
            FramPair::new(&chip, false).is_none(),
            "Kennung mit letztem Byte {last:#04X} bleibt unbekannt"
        );
    }
    // Ein falsches Byte an jeder Stelle davor: nicht erkannt
    for pos in 0..8 {
        let mut chip = fram();
        chip.id[pos] ^= 0xFF;
        assert!(
            FramPair::new(&chip, false).is_none(),
            "Kennung mit falschem Byte an Stelle {pos} bleibt unbekannt"
        );
    }
}

#[test]
fn status_and_configure() {
    // Auch Bits ausserhalb von 0x8C (BP0, BP1, WPEN): Sie dürfen weder ein Schreiben des
    // Statusregisters auslösen noch die Geometrie nullen. Bit 0/1 sind sonst belegt (WEL).
    for status in [
        0x00u8, 0x01, 0x02, 0x03, 0x04, 0x05, 0x08, 0x0C, 0x10, 0x20, 0x40, 0x80, 0x81, 0x8C, 0xFF,
    ] {
        for locked in [false, true] {
            let mut chip = fram();
            chip.status = status;
            chip.locked = locked;

            // Eigene Einrichtung: auch bei genullter Geometrie Kenndaten vergleichen
            let mut rust = SimSpi::new(chip.clone(), false);
            let mut c = CSpi::new(SimSpi::new(chip.clone(), false));
            rust.set_max_clock(5_000_000);
            rust.delay_ms(50);
            let mut id4 = [0u8; 4];
            rust.transfer(&[&[0x9F]], &mut id4);
            assert!(id4.iter().all(|&b| b == 0x7F), "0x7F-Präfix");
            let mut id9 = [0u8; 9];
            rust.transfer(&[&[0x9F]], &mut id9);
            let mut driver = Fm25v02a::identify(&id9).expect("Kennung bekannt");
            driver.configure(&mut rust);

            let found = c.flash_init();
            // C meldet Erfolg nur, wenn totalSize nach configure > 0 ist
            let rust_ok = driver.geometry().total_size > 0;
            assert_eq!(
                rust_ok, found,
                "Status {status:#04X}, locked {locked}: flash_init"
            );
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
                ),
                "Status {status:#04X}, locked {locked}: Kenndaten"
            );

            // BP-Bits (0x0C) bleiben nur bei locked und gesetztem Status erhalten
            let bp_remain = locked && status & 0x0C != 0;
            if bp_remain {
                assert_eq!(
                    g.sectors, 0,
                    "Status {status:#04X}, locked {locked}: Sektoren"
                );
                assert_eq!(
                    g.total_size, 0,
                    "Status {status:#04X}, locked {locked}: Gesamtgrösse"
                );
                assert!(
                    !found,
                    "Status {status:#04X}, locked {locked}: flash_init falsch"
                );
            } else {
                assert_eq!(
                    g.sectors,
                    (TOTAL_SIZE / SECTOR_SIZE) as u16,
                    "Status {status:#04X}, locked {locked}: Sektoren"
                );
                assert_eq!(
                    g.total_size, TOTAL_SIZE,
                    "Status {status:#04X}, locked {locked}: Gesamtgrösse"
                );
                assert!(
                    found,
                    "Status {status:#04X}, locked {locked}: flash_init wahr"
                );
            }
        }
    }
}

#[test]
fn random_sequences() {
    // Bereich über das Speicherende hinaus (Lesen und Schreiben auch jenseits von TOTAL_SIZE)
    let base = TOTAL_SIZE - 4096;
    let span = 8192;
    for seed in 1..=60u32 {
        let mut rng = Rng::new(seed);
        let mut p = FramPair::new(&fram(), seed % 2 == 0).expect("bekannt");
        p.random(&mut rng, 200, base, span);
        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Startwert {seed}");
        assert_eq!(
            p.rust.chip.ignored, p.c.sim.chip.ignored,
            "Startwert {seed}: Befehl im falschen Augenblick"
        );
    }
}

#[test]
fn erase_all_sets_everything_to_ff() {
    for dma in [false, true] {
        let mut p = FramPair::new(&fram(), dma).expect("bekannt");
        // Erst etwas schreiben, dann alles löschen
        let data = [0x5Au8; 64];
        assert_eq!(p.program(100, &data, &[]), 64);
        p.complete("geschrieben");
        assert_eq!(p.read(100, 64), data);
        p.erase_all();
        p.complete("gelöscht");
        assert_eq!(p.read(0, 256), vec![0xFF; 256]);
        assert_eq!(p.read(TOTAL_SIZE - 256, 256), vec![0xFF; 256]);
        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Speicher nach erase_all");
        assert!(p.rust.chip.mem.iter().all(|&b| b == 0xFF), "alles 0xFF");
    }
}

#[test]
fn program_at_end_returns_zero() {
    let mut p = FramPair::new(&fram(), false).expect("bekannt");
    // Ab dem Speicherende: nichts begonnen
    assert_eq!(p.program(TOTAL_SIZE, &[1, 2, 3], &[]), 0);
    assert_eq!(p.program(TOTAL_SIZE + 100, &[1, 2, 3], &[]), 0);
    // Knapp davor: nur der Rest wird angenommen
    let data = [0xAAu8; 16];
    let n = p.program(TOTAL_SIZE - 4, &data, &[]);
    assert_eq!(n, 4, "nur 4 Bytes bis zum Ende");
    p.complete("geschrieben");
    assert_eq!(p.read(TOTAL_SIZE - 4, 4), vec![0xAA; 4]);
}

#[test]
fn read_beyond_end_returns_zero() {
    let mut p = FramPair::new(&fram(), false).expect("bekannt");
    assert_eq!(p.read(TOTAL_SIZE, 16), Vec::<u8>::new());
    assert_eq!(p.read(TOTAL_SIZE + 100, 16), Vec::<u8>::new());
    // Knapp davor: nur der Rest wird gelesen
    let data = p.read(TOTAL_SIZE - 4, 16);
    assert_eq!(data.len(), 4, "nur 4 Bytes bis zum Ende");
}

#[test]
fn read_with_empty_buffer() {
    for dma in [false, true] {
        let mut p = FramPair::new(&fram(), dma).expect("bekannt");
        // Leerer Puffer mitten im Speicher: 0 Bytes, kein Busverkehr, wie C.
        assert!(p.read(100, 0).is_empty());
        assert!(p.read(TOTAL_SIZE, 0).is_empty());
        assert!(p.read(TOTAL_SIZE + 100, 0).is_empty());
        // Genau ein Byte am Ende: eines wird gelesen, nicht vier.
        assert_eq!(p.read(TOTAL_SIZE - 1, 4), vec![0; 1]);
        p.complete("Ende");
    }
}

#[test]
fn program_with_empty_parts() {
    for dma in [false, true] {
        let mut p = FramPair::new(&fram(), dma).expect("bekannt");
        let before = p.rust.chip.mem.clone();

        // Beide Stücke leer: nichts begonnen, kein Busverkehr, keine Meldung, wie C.
        assert_eq!(p.program(100, &[], &[]), 0);
        assert_eq!(p.program(TOTAL_SIZE - 4, &[], &[]), 0);
        assert_eq!(p.rust.chip.mem, before, "leere Stücke verändern nichts");

        // Nur das zweite Stück: C legt es in DATA1 (firstSize == 0 → buffers[1]).
        let data = [0x5Au8; 8];
        assert_eq!(p.program(200, &[], &data), 8);
        p.complete("zweites Stück");
        assert_eq!(p.read(200, 8), data);

        // Nur das erste Stück.
        assert_eq!(p.program(300, &data, &[]), 8);
        p.complete("erstes Stück");
        assert_eq!(p.read(300, 8), data);

        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Speicher");
        assert_eq!(p.rust.chip.ignored, p.c.sim.chip.ignored, "Befehle");
        p.complete("Ende");
    }
}

#[test]
fn program_raw_boundaries() {
    // Ohne limit_to_page fordert dieser Test die eigene Begrenzung des Treibers
    // (C: flash.c kürzt in flashPageProgramContinue, der Treiber noch einmal).
    for dma in [false, true] {
        let mut p = FramPair::new(&fram(), dma).expect("bekannt");
        let a = [0x11u8; 16];
        let b = [0x22u8; 16];

        // Ein Stück allein über das Ende: auf den Rest gekürzt, das zweite entfällt.
        assert_eq!(p.program_raw(TOTAL_SIZE - 4, &a, &b), 4);
        p.complete("roh 1");
        assert_eq!(p.read(TOTAL_SIZE - 4, 8), vec![0x11; 4]);

        // Erstes Stück passt, das zweite wird auf den Rest gekürzt.
        assert_eq!(p.program_raw(TOTAL_SIZE - 8, &a[..2], &b), 8);
        p.complete("roh 2");
        assert_eq!(
            p.read(TOTAL_SIZE - 8, 8),
            vec![0x11, 0x11, 0x22, 0x22, 0x22, 0x22, 0x22, 0x22]
        );

        // Nur das zweite Stück am Ende: C legt es in DATA1 (firstSize == 0).
        assert_eq!(p.program_raw(TOTAL_SIZE - 4, &[], &b), 4);
        p.complete("roh 3");
        assert_eq!(p.read(TOTAL_SIZE - 4, 8), vec![0x22; 4]);

        // Mitten im Speicher nur das zweite Stück.
        assert_eq!(p.program_raw(500, &[], &b[..4]), 4);
        p.complete("roh 4");
        assert_eq!(p.read(500, 4), vec![0x22; 4]);

        // Ab dem Speicherende und mit leeren Stücken: nichts begonnen, kein Busverkehr.
        assert_eq!(p.program_raw(TOTAL_SIZE, &a, &b), 0);
        assert_eq!(p.program_raw(TOTAL_SIZE + 100, &a, &b), 0);
        assert_eq!(p.program_raw(600, &[], &[]), 0);

        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Speicher");
        assert_eq!(p.rust.chip.ignored, p.c.sim.chip.ignored, "Befehle");
        p.complete("Ende");
    }
}

#[test]
fn erase_sector_boundaries() {
    for dma in [false, true] {
        let mut p = FramPair::new(&fram(), dma).expect("bekannt");
        let data = [0x5Au8; 64];
        assert_eq!(p.program(0, &data, &[]), 64);
        assert_eq!(p.program(TOTAL_SIZE - 64, &data, &[]), 64);
        p.complete("geschrieben");

        // Ab dem Speicherende: kein Löschen, kein Busverkehr, wie C.
        p.erase_sector(TOTAL_SIZE);
        p.erase_sector(TOTAL_SIZE + 5000);
        assert_eq!(p.read(0, 64), data, "Anfang unverändert");
        assert_eq!(p.read(TOTAL_SIZE - 64, 64), data, "Ende unverändert");

        // Adresse im letzten Sektor löscht den ganzen Sektor ab seiner Grenze.
        p.erase_sector(TOTAL_SIZE - 1);
        assert_eq!(p.read(TOTAL_SIZE - 64, 64), vec![0xFF; 64]);
        assert_eq!(p.read(0, 64), data, "Anfang bleibt");

        // Adresse mitten in Sektor 0 löscht ab Sektor Grenze 0.
        p.erase_sector(1000);
        assert_eq!(p.read(0, 64), vec![0xFF; 64]);

        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Speicher");
        p.complete("Ende");
    }
}

#[test]
fn report_survives_a_read() {
    // C-FIX(F-058): flash.c setzt beim Lesen und Löschen callback=NULL und verliert so die
    // Meldung eines laufenden Schreibens. Rust hebt sie auf, written() liefert sie danach.
    // Darum ohne Vergleich mit C.
    let id = [0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0xC2, 0x22, 0x08];
    let mut bus = SimSpi::new(fram(), true);
    let mut d = Fm25v02a::identify(&id).expect("bekannt");
    assert_eq!(d.program(&mut bus, 0, [&[1, 2], &[3]]), 3);
    assert_eq!(d.written(&mut bus), None, "Vorgang läuft noch");
    d.read(&mut bus, 0, &mut [0; 4]);
    assert_eq!(d.written(&mut bus), Some(3), "Meldung überlebt das Lesen");
    assert_eq!(d.written(&mut bus), None, "nur einmal");

    assert_eq!(d.program(&mut bus, 16, [&[4], &[5]]), 2);
    d.erase_sector(&mut bus, 0);
    assert_eq!(d.written(&mut bus), Some(2), "Meldung überlebt das Löschen");
    assert_eq!(d.written(&mut bus), None, "nur einmal");
}
