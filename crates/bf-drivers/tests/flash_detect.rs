// SPDX-License-Identifier: GPL-3.0-or-later
//! Erkennen des Flash-Speichers gegen das C-Original: `detect` gegen `CSpi::flash_init`
//! am gleichen simulierten Baustein (T-1120, REQ-FLASH-001).
mod common_flash;

use bf_drivers::flash::detect::{detect, Flash};
use bf_drivers::flash::{limit_to_page, FlashChip, FlashType, Geometry};
use bf_hal_api::spi::SpiDevice;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{CGeometry, CSpi, Chip, DieChip, FramChip, NandChip, NorChip, SimSpi};
use common_flash::same_log;

/// Kenndaten eines erkannten Bausteins zum Vergleich mit `flash_geometry`.
fn kenndaten(g: &Geometry) -> (u16, u16, u32, u32, u16, u32, u8) {
    let art = match g.flash_type {
        FlashType::Nor => 0,
        FlashType::Nand => 1,
        FlashType::Fram => 2,
    };
    (
        g.sectors,
        g.page_size,
        g.sector_size,
        g.total_size,
        g.pages_per_sector,
        g.jedec_id,
        art,
    )
}

/// Kenndaten aus C zum Vergleich mit [`kenndaten`].
fn c_kenndaten(w: &CGeometry) -> (u16, u16, u32, u32, u16, u32, u8) {
    (
        w.sectors,
        w.page_size,
        w.sector_size,
        w.total_size,
        w.pages_per_sector,
        w.jedec_id,
        w.flash_type,
    )
}

/// Sucht auf beiden Seiten und vergleicht Ergebnis, Protokoll, Zeit und Kenndaten.
fn gesucht<C: Chip + Clone>(
    chip: &C,
    dma: bool,
    name: &str,
) -> (Option<Flash>, SimSpi<C>, CSpi<C>) {
    let mut rust = SimSpi::new(chip.clone(), dma);
    let mut c = CSpi::new(SimSpi::new(chip.clone(), dma));
    let found = detect(&mut rust);
    let c_found = c.flash_init();
    assert_eq!(
        found.is_some(),
        c_found,
        "{name}: erkannt (Rust, C), DMA {dma}"
    );
    same_log(&mut rust, &mut c.sim, name);
    assert_eq!(rust.now_us, c.sim.now_us, "{name}: Zeit, DMA {dma}");
    if let Some(f) = &found {
        assert_eq!(
            kenndaten(f.geometry()),
            c_kenndaten(&c.flash_geometry()),
            "{name}: Kenndaten, DMA {dma}"
        );
    }
    (found, rust, c)
}

#[test]
fn jeder_baustein_wie_c() {
    for dma in [false, true] {
        let (f, _, _) = gesucht(&NorChip::new(0xEF4017, 128, 256), dma, "NOR W25Q64");
        assert!(
            matches!(f, Some(Flash::M25p16(_))),
            "NOR: Variante, DMA {dma}"
        );

        // Grosser NOR-Baustein: `configure` schaltet in den 4-Byte-Adressmodus
        let (f, _, _) = gesucht(&NorChip::new(0xEF4019, 512, 256), dma, "NOR W25Q256");
        assert!(
            matches!(f, Some(Flash::M25p16(_))),
            "NOR gross: Variante, DMA {dma}"
        );

        let (f, _, _) = gesucht(&NandChip::new(&[0, 0xEF, 0xAA, 0x21]), dma, "NAND W25N01GV");
        assert!(
            matches!(f, Some(Flash::W25n(_))),
            "NAND: Variante, DMA {dma}"
        );

        let (f, _, _) = gesucht(&NandChip::new(&[0, 0xC2, 0x26, 0x03]), dma, "NAND MX35LF2");
        assert!(
            matches!(f, Some(Flash::W25n(_))),
            "MX35LF2: Variante, DMA {dma}"
        );

        let (f, _, _) = gesucht(&FramChip::new(), dma, "F-RAM FM25V02A");
        assert!(
            matches!(f, Some(Flash::Fm25v02a(_))),
            "F-RAM: Variante, DMA {dma}"
        );

        let (f, _, _) = gesucht(
            &DieChip::new(&[0xEF, 0x71, 0x19], NorChip::new(0xEF4019, 512, 256)),
            dma,
            "W25M512",
        );
        assert!(
            matches!(f, Some(Flash::W25m512(_))),
            "W25M512: Variante, DMA {dma}"
        );

        let (f, _, _) = gesucht(
            &DieChip::new(
                &[0, 0xEF, 0xAB, 0x21],
                NandChip::new(&[0, 0xEF, 0xAA, 0x21]),
            ),
            dma,
            "W25M02G",
        );
        assert!(
            matches!(f, Some(Flash::W25m02g(_))),
            "W25M02G: Variante, DMA {dma}"
        );
    }
}

#[test]
fn geschuetzter_fram_wird_nicht_angeboten() {
    for dma in [false, true] {
        let mut chip = FramChip::new();
        chip.status = 0x0C;
        chip.locked = true;
        let (f, _, _) = gesucht(&chip, dma, "F-RAM geschützt");
        assert!(f.is_none(), "geschützter F-RAM liefert None, DMA {dma}");
    }
}

/// Grenzwert der Nutzbarkeitsprüfung nach `configure` (C: flash.c:491, `totalSize > 0`):
/// Der F-RAM ist erst unbrauchbar, wenn die array-schützenden BP-Bits nach dem
/// Löschversuch bleiben. WPEN allein schützt nur das Statusregister, und BP-Bits,
/// die sich löschen lassen, räumt `configure` aus. Jeder Fall gegen das C-Original
/// am gleichen Baustein, mit Protokoll-, Zeit- und Kenndatenvergleich.
#[test]
fn fram_schutz_grenzwerte_wie_c() {
    for dma in [false, true] {
        for (status, locked, nutzbar) in [
            (0x80u8, false, true), // WPEN allein, löschbar: nutzbar
            (0x80, true, true),    // WPEN bleibt, schützt aber nicht das Array
            (0x0C, false, true),   // BP-Bits lassen sich löschen: nutzbar
            (0x8C, true, false),   // WPEN und BP-Bits bleiben: keine nutzbare Grösse
        ] {
            let mut chip = FramChip::new();
            chip.status = status;
            chip.locked = locked;
            let name = format!("F-RAM Status {status:#04X}, Register gesperrt {locked}");
            let (f, _, _) = gesucht(&chip, dma, &name);
            assert_eq!(f.is_some(), nutzbar, "{name}, DMA {dma}");
        }
    }
}

/// Baustein, der auf 0x9F die gegebene Kennung antwortet und sonst nichts tut.
/// Reicht für die Suche; wird eine bekannte Kennung erkannt, laufen beide Seiten
/// mit denselben Antworten durch die Einrichtung.
#[derive(Clone)]
struct Kennung {
    id: Vec<u8>,
}

impl Chip for Kennung {
    fn exchange(&mut self, _now_us: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        if tx.first() == Some(&0x9F) {
            for (r, i) in rx[1..].iter_mut().zip(&self.id) {
                *r = *i;
            }
        }
        rx
    }
}

/// Eine Kennung auf beiden Seiten suchen und alles vergleichen.
fn kennung_gegen_c(id: &[u8]) {
    let chip = Kennung { id: id.to_vec() };
    gesucht(&chip, false, &format!("Kennung {id:02X?}"));
}

#[test]
fn zufaellige_kennungen_wie_c() {
    let mut rng = Rng::new(0x1120);
    for _ in 0..3000 {
        let id = [
            rng.next_u32() as u8,
            rng.next_u32() as u8,
            rng.next_u32() as u8,
            rng.next_u32() as u8,
        ];
        kennung_gegen_c(&id);
    }
}

/// Bekannte Kennungen: die Tabellen der Treiber und die beiden W25M-Gehäuse.
#[rustfmt::skip]
const BEKANNTE: &[u32] = &[
    // m25p16FlashConfig
    0xC22016, 0xC22017, 0xC22018, 0xC22019, 0x202015, 0x20BA17, 0x20BA18,
    0xEF4014, 0xEF4015, 0xEF3016, 0xEF4016, 0xEF4017, 0xEF7017, 0xEF6017,
    0xEF8017, 0xEF4018, 0xEF4020, 0x852018, 0x5E4018, 0xEF7018, 0xEF4019,
    0x016017, 0x016018, 0x012018, 0xE04016, 0x684017, 0x206019, 0xC84015,
    0xBA6016, 0xC84018, 0x684018, 0xA14017, 0xA14018, 0xA14019, 0x0B4018,
    0xC46014, 0xC46015, 0xC46016, 0x1C7117, 0x1C7118, 0xC44019, 0xA16018,
    // w25nFlashConfig
    0xEFAA21, 0xEFAA22, 0xC22603,
    // W25M-Gehäuse
    0xEF7119, 0xEFAB21,
];

#[test]
fn fast_richtige_kennungen_wie_c() {
    for i in 0..200u32 {
        let bekannt = BEKANNTE[(i as usize) % BEKANNTE.len()];
        // Ein Bit der bekannten Kennung kippen
        let b = (bekannt ^ (1 << (i % 24))).to_be_bytes();
        let id = if (i / BEKANNTE.len() as u32).is_multiple_of(2) {
            // Kennung in den Bytes 0 bis 2
            [b[1], b[2], b[3], 0]
        } else {
            // Kennung in den Bytes 1 bis 3
            [0, b[1], b[2], b[3]]
        };
        kennung_gegen_c(&id);
    }
}

/// C ruft `w25m_identify` zweimal auf (flash.c:401 und flash.c:418), und der Switch in
/// flash_w25m.c:118 erkennt beide Gehäuse-Kennungen. Darum wird jede Gehäuse-Kennung an
/// beiden Suchstellen gefunden, auch in der Byte-Lage des anderen Gehäuses.
#[test]
fn w25m_kennung_an_beiden_suchstellen() {
    // W25M512-Gehäuse in den Bytes 1 bis 3: C erkennt den NOR-Stapel
    let (f, _, _) = gesucht(
        &Kennung {
            id: vec![0, 0xEF, 0x71, 0x19],
        },
        false,
        "W25M512 in Bytes 1 bis 3",
    );
    assert!(
        matches!(f, Some(Flash::W25m512(_))),
        "W25M512 aus den Bytes 1 bis 3"
    );
    // W25M02G-Gehäuse in den Bytes 0 bis 2 (ein aus W25N01GV 0xEFAA21 gekipptes Bit):
    // C erkennt den NAND-Stapel schon bei der ersten Suchstelle
    let (f, _, _) = gesucht(
        &Kennung {
            id: vec![0xEF, 0xAB, 0x21, 0],
        },
        false,
        "W25M02G in Bytes 0 bis 2",
    );
    assert!(
        matches!(f, Some(Flash::W25m02g(_))),
        "W25M02G aus den Bytes 0 bis 2"
    );
}

#[test]
fn fast_richtige_fram_kennung_wie_c() {
    // Ein Bit an jeder Stelle der neun Byte Kennung kippen
    let original = [0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0xC2, 0x22, 0x08];
    for pos in 0..9 {
        let mut id = original;
        id[pos] ^= 0x01;
        kennung_gegen_c(&id);
    }
    // Viermal 0x7F mit zufälligem Rest: neun Bytes werden gelesen, passen aber nicht
    let mut rng = Rng::new(7);
    for _ in 0..16 {
        let mut id = [0x7Fu8; 9];
        rng.bytes(&mut id[4..]);
        kennung_gegen_c(&id);
    }
}

/// Ein erkannter Baustein auf beiden Seiten für die Zugriffstests.
struct Zugriff<C: Chip> {
    rust: SimSpi<C>,
    c: CSpi<C>,
    flash: Flash,
    gemeldet: (u32, u32),
}

impl<C: Chip + Clone> Zugriff<C> {
    fn neu(chip: &C, dma: bool, name: &str) -> Self {
        let (found, rust, c) = gesucht(chip, dma, name);
        let Some(flash) = found else {
            panic!("{name}: nicht erkannt")
        };
        Self {
            rust,
            c,
            flash,
            gemeldet: (0, 0),
        }
    }

    /// Beendet laufende Vorgänge wie der DMA-Interrupt und vergleicht Protokoll und Meldungen.
    fn abschliessen(&mut self, what: &str) {
        self.rust.complete();
        self.c.complete();
        if let Some(n) = self.flash.written(&mut self.rust) {
            self.gemeldet.0 += n;
            self.gemeldet.1 += 1;
        }
        assert_eq!(
            self.flash.written(&mut self.rust),
            None,
            "{what}: nur einmal melden"
        );
        if !self.rust.busy() {
            same_log(&mut self.rust, &mut self.c.sim, what);
            assert_eq!(self.rust.now_us, self.c.sim.now_us, "{what}: Zeit");
        }
        assert_eq!(self.gemeldet, self.c.flash_written(), "{what}: gemeldet");
    }

    /// Schreibt ein Stück; C kürzt in `flashPageProgramContinue` selbst auf die Seite.
    fn schreiben(&mut self, address: u32, data: &[u8]) -> u32 {
        self.abschliessen("vor dem Schreiben");
        let parts = limit_to_page(self.flash.geometry(), address, [data, &[]]);
        let n = self.flash.program(&mut self.rust, address, parts);
        let keep: &'static [u8] = Box::leak(data.to_vec().into_boxed_slice());
        assert_eq!(n, self.c.flash_program(address, keep, &[]), "angenommen");
        self.abschliessen("Schreiben");
        n
    }

    fn flush(&mut self) {
        self.flash.flush(&mut self.rust);
        if self.flash.geometry().flash_type == FlashType::Nand {
            self.flash.wait_ready(&mut self.rust); // wie flashFlush
        }
        self.c.flash_flush();
        self.abschliessen("Flush");
    }

    fn lesen(&mut self, address: u32, len: usize) -> Vec<u8> {
        self.abschliessen("vor dem Lesen"); // sonst verliert C die Meldung (F-058)
        let (mut r, mut c) = (vec![0xA5; len], vec![0xA5; len]);
        let n = self.flash.read(&mut self.rust, address, &mut r);
        assert_eq!(n as i32, self.c.flash_read(address, &mut c), "gelesen");
        assert_eq!(r, c, "Daten ab {address:#x}");
        self.abschliessen("Lesen");
        r.truncate(n);
        r
    }

    fn sektor_loeschen(&mut self, address: u32) {
        self.abschliessen("vor dem Löschen"); // sonst verliert C die Meldung (F-058)
        self.flash.erase_sector(&mut self.rust, address);
        self.flash.wait_ready(&mut self.rust); // wie flashEraseSector
        self.c.flash_erase_sector(address);
        self.abschliessen("Löschen");
    }
}

#[test]
fn zugriffe_ueber_den_typ_flash() {
    for dma in [false, true] {
        // NOR: schreiben, melden, flush, lesen, löschen, lesen
        let mut z = Zugriff::neu(&NorChip::new(0xEF4017, 128, 256), dma, "NOR");
        let data = [0x5Au8; 100];
        assert_eq!(z.schreiben(100, &data), 100, "NOR: angenommen, DMA {dma}");
        z.flush();
        assert_eq!(z.lesen(100, 100), data, "NOR: gelesen, DMA {dma}");
        z.sektor_loeschen(0);
        assert_eq!(
            z.lesen(100, 100),
            vec![0xFF; 100],
            "NOR: gelöscht, DMA {dma}"
        );
        assert_eq!(
            z.rust.chip.mem, z.c.sim.chip.mem,
            "NOR: Speicher, DMA {dma}"
        );

        // NAND: das Löschen trifft einen anderen Block als das Schreiben, damit das
        // Lesen nach dem Löschen die Seite frisch aus dem Speicher holt
        const SEKTOR: u32 = 64 * 2048;
        let mut z = Zugriff::neu(&NandChip::new(&[0, 0xEF, 0xAA, 0x21]), dma, "NAND");
        let data = [0xA5u8; 100];
        assert_eq!(z.schreiben(100, &data), 100, "NAND: angenommen, DMA {dma}");
        z.flush();
        assert_eq!(z.lesen(100, 100), data, "NAND: gelesen, DMA {dma}");
        z.sektor_loeschen(SEKTOR);
        assert_eq!(
            z.lesen(SEKTOR + 100, 100),
            vec![0xFF; 100],
            "NAND: gelöscht, DMA {dma}"
        );
        assert_eq!(
            z.lesen(100, 100),
            data,
            "NAND: anderswo unverändert, DMA {dma}"
        );
        assert_eq!(
            z.rust.chip.mem, z.c.sim.chip.mem,
            "NAND: Speicher, DMA {dma}"
        );

        // F-RAM: schreiben, melden, flush, lesen, löschen, lesen
        let mut z = Zugriff::neu(&FramChip::new(), dma, "F-RAM");
        let data = [0x3Cu8; 100];
        assert_eq!(z.schreiben(100, &data), 100, "F-RAM: angenommen, DMA {dma}");
        z.flush();
        assert_eq!(z.lesen(100, 100), data, "F-RAM: gelesen, DMA {dma}");
        z.sektor_loeschen(0);
        assert_eq!(
            z.lesen(100, 100),
            vec![0xFF; 100],
            "F-RAM: gelöscht, DMA {dma}"
        );
        assert_eq!(
            z.rust.chip.mem, z.c.sim.chip.mem,
            "F-RAM: Speicher, DMA {dma}"
        );
    }
}

/// Gestapelte Bausteine über den Typ `Flash`, ohne C-Vergleich: Bei C geht die
/// Meldung des Schreibens verloren und die Adresse wird nicht in den Baustein
/// umgerechnet (F-059); Protokoll und Meldungen weichen darum absichtlich ab.
#[test]
fn zugriffe_gestapelt_ueber_den_typ_flash() {
    for dma in [false, true] {
        // W25M512: zwei NOR-Bausteine
        let chip = DieChip::new(&[0xEF, 0x71, 0x19], NorChip::new(0xEF4019, 512, 256));
        let mut bus = SimSpi::new(chip, dma);
        let mut flash = detect(&mut bus).unwrap_or_else(|| panic!("W25M512 nicht erkannt"));
        assert!(matches!(flash, Flash::W25m512(_)), "W25M512: Variante");
        bus.log.clear();
        let data = [0x5Au8; 100];
        let half = flash.geometry().total_size / 2;
        for address in [100u32, half + 100] {
            let parts = limit_to_page(flash.geometry(), address, [&data, &[]]);
            assert_eq!(flash.program(&mut bus, address, parts), 100, "angenommen");
            bus.complete();
            assert_eq!(flash.written(&mut bus), Some(100), "gemeldet");
            assert_eq!(flash.written(&mut bus), None, "nicht zweimal");
            flash.flush(&mut bus);
            let mut buf = [0u8; 100];
            assert_eq!(flash.read(&mut bus, address, &mut buf), 100, "gelesen");
            assert_eq!(buf, data, "Daten ab {address:#x}, DMA {dma}");
        }
        flash.erase_sector(&mut bus, 0);
        assert!(flash.wait_ready(&mut bus), "bereit nach dem Löschen");
        let mut buf = [0u8; 100];
        assert_eq!(flash.read(&mut bus, 100, &mut buf), 100);
        assert_eq!(buf, [0xFF; 100], "erster Baustein gelöscht, DMA {dma}");
        assert_eq!(flash.read(&mut bus, half + 100, &mut buf), 100);
        assert_eq!(buf, data, "zweiter Baustein unverändert, DMA {dma}");

        // W25M02G: zwei NAND-Bausteine
        const SEKTOR: u32 = 64 * 2048;
        let chip = DieChip::new(
            &[0, 0xEF, 0xAB, 0x21],
            NandChip::new(&[0, 0xEF, 0xAA, 0x21]),
        );
        let mut bus = SimSpi::new(chip, dma);
        let mut flash = detect(&mut bus).unwrap_or_else(|| panic!("W25M02G nicht erkannt"));
        assert!(matches!(flash, Flash::W25m02g(_)), "W25M02G: Variante");
        bus.log.clear();
        let data = [0xA5u8; 100];
        let half = flash.geometry().total_size / 2;
        for address in [100u32, half + 100] {
            let parts = limit_to_page(flash.geometry(), address, [&data, &[]]);
            assert_eq!(flash.program(&mut bus, address, parts), 100, "angenommen");
            bus.complete();
            assert_eq!(flash.written(&mut bus), Some(100), "gemeldet");
            assert_eq!(flash.written(&mut bus), None, "nicht zweimal");
            flash.flush(&mut bus);
            assert!(flash.wait_ready(&mut bus), "bereit nach dem Flush");
            let mut buf = [0u8; 100];
            assert_eq!(flash.read(&mut bus, address, &mut buf), 100, "gelesen");
            assert_eq!(buf, data, "Daten ab {address:#x}, DMA {dma}");
        }
        flash.erase_sector(&mut bus, SEKTOR);
        assert!(flash.wait_ready(&mut bus), "bereit nach dem Löschen");
        let mut buf = [0u8; 100];
        assert_eq!(flash.read(&mut bus, SEKTOR + 100, &mut buf), 100);
        assert_eq!(buf, [0xFF; 100], "Block gelöscht, DMA {dma}");
        assert_eq!(flash.read(&mut bus, 100, &mut buf), 100);
        assert_eq!(buf, data, "anderer Block unverändert, DMA {dma}");
    }
}
