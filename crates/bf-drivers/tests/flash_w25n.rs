// SPDX-License-Identifier: GPL-3.0-or-later
//! NAND-Flash (W25N01, W25N02, MX35LF2) gegen das C-Original.
mod common_flash;

use bf_drivers::flash::w25n::W25n;
use bf_drivers::flash::FlashChip;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{NandChip, SimSpi};
use common_flash::{pair, Pair};

/// `identify` bekommt die vier Bytes der Antwort auf 0x9F und reicht Bytes 1 bis 3 weiter.
fn identify(id: [u8; 4]) -> Option<W25n> {
    W25n::identify(u32::from_be_bytes([0, id[1], id[2], id[3]]))
}

fn new(chip: &NandChip, dma: bool) -> Pair<W25n, NandChip> {
    pair(chip, dma, identify).expect("bekannt")
}

fn w25n01() -> NandChip {
    NandChip::new(&[0, 0xEF, 0xAA, 0x21])
}

fn w25n02() -> NandChip {
    NandChip::new(&[0, 0xEF, 0xAA, 0x22])
}

fn mx35lf2() -> NandChip {
    NandChip::new(&[0, 0xC2, 0x26, 0x03])
}

const PAGE: u32 = 2048;
/// Sektor (Block) = 64 Seiten
const SECTOR: u32 = 64 * PAGE;

#[test]
fn known_and_unknown_ids() {
    // alle drei Bausteine der Tabelle
    for chip in [w25n01(), w25n02(), mx35lf2()] {
        assert!(
            pair(&chip, false, identify).is_some(),
            "Kennung {:02X?} erkannt",
            chip.id
        );
    }
    // mindestens 200 unbekannte Kennungen; 0xEFAB21 ist der W25M02G (eigener Treiber)
    let mut rng = Rng::new(11);
    let mut unknown = 0;
    while unknown < 200 {
        let id = [
            0,
            rng.next_u32() as u8,
            rng.next_u32() as u8,
            rng.next_u32() as u8,
        ];
        let jedec = u32::from_be_bytes([0, id[1], id[2], id[3]]);
        if matches!(jedec, 0xEFAA21 | 0xEFAA22 | 0xC22603 | 0xEFAB21) {
            continue;
        }
        assert!(
            pair(&NandChip::new(&id), false, identify).is_none(),
            "Kennung {jedec:06X} bleibt unbekannt"
        );
        unknown += 1;
    }
}

#[test]
fn sequential_pages_in_pieces() {
    for dma in [false, true] {
        let mut p = new(&w25n01(), dma);
        let mut rng = Rng::new(5);
        let mut data = Vec::new();
        let mut address = 0u32;
        // drei Seiten fortlaufend in Stücken von 1 bis 127 Bytes, complete nach jedem Stück
        while data.len() < 3 * PAGE as usize {
            let len = 1 + (rng.next_u32() % 127) as usize;
            let piece: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            let n = p.program(address, &piece, &[]);
            assert!(n > 0, "Stück bei {address:#x} angenommen");
            p.complete("Stück");
            data.extend_from_slice(&piece[..n as usize]);
            address += n;
        }
        p.flush();
        // Wie flashfs vor dem Lesen auf den Baustein warten: Ist die Frist 0, gibt
        // wait_ready sofort auf, solange der Baustein noch arbeitet (wie in C).
        let mut waited = 0;
        while !p.is_ready() {
            p.idle(100);
            waited += 1;
            assert!(waited < 100, "Baustein wird nicht bereit");
        }
        // alles zurücklesen und mit den Daten vergleichen
        let mut back = Vec::new();
        let mut at = 0u32;
        while back.len() < data.len() {
            let chunk = p.read(at, data.len() - back.len());
            assert!(!chunk.is_empty(), "Lesen bei {at:#x} liefert Daten");
            back.extend_from_slice(&chunk);
            at += chunk.len() as u32;
        }
        assert_eq!(back, data, "Daten nach flush (DMA: {dma})");
    }
}

#[test]
fn random_sequences() {
    // Bereich über eine Seiten- und eine Blockgrenze (Sektor = 64 Seiten)
    let base = SECTOR - 4096;
    let span = 8192;
    for seed in 1..=40u32 {
        let mut rng = Rng::new(seed);
        let chip = if seed % 3 == 0 { mx35lf2() } else { w25n01() };
        let mut p = new(&chip, seed % 2 == 0);
        p.random(&mut rng, 200, base, span);
        assert_eq!(p.rust.chip.mem, p.c.sim.chip.mem, "Startwert {seed}");
        assert_eq!(
            p.rust.chip.ignored, p.c.sim.chip.ignored,
            "Startwert {seed}: Befehl im falschen Augenblick"
        );
    }
}

#[test]
fn write_elsewhere_while_page_started() {
    let mut p = new(&w25n01(), true);
    // Seite 1 bei Spalte 100 anfangen
    let a = [0x11u8; 50];
    assert_eq!(p.program(PAGE + 100, &a, &[]), 50);
    p.complete("anfangen");
    // Schreiben an einer anderen Adresse, während die Seite angefangen ist: wie in C wird
    // an der alten Ladeadresse weitergeladen, die neue Adresse entfällt
    let b = [0x22u8; 30];
    assert_eq!(p.program(3 * PAGE + 7, &b, &[]), 30);
    p.complete("anderswo");
    p.flush();
    // Dieselbe Seite lesen: die Daten liegen ab der alten Ladeadresse
    let mut expected = vec![0xFF; PAGE as usize];
    expected[100..150].copy_from_slice(&a);
    expected[150..180].copy_from_slice(&b);
    assert_eq!(p.read(PAGE, PAGE as usize), expected);
    // Eine andere Seite bleibt unverändert
    assert_eq!(p.read(2 * PAGE, 256), vec![0xFF; 256]);
}

#[test]
fn ecc_codes_on_read() {
    for ecc in 0..=3u8 {
        let mut p = new(&w25n01(), false);
        let data = [0x5Au8; 64];
        assert_eq!(p.program(100, &data, &[]), 64);
        p.flush();
        p.rust.chip.ecc = ecc;
        p.c.sim.chip.ecc = ecc;
        // Die Daten werden trotz ECC-Fehler geliefert (ab 2 mit Rücksetzen des Bausteins)
        assert_eq!(p.read(100, 64), data, "ECC {ecc}");
        // danach nochmals schreiben und lesen
        let more = [0xA5u8; 32];
        assert_eq!(p.program(200, &more, &[]), 32);
        p.flush();
        assert_eq!(p.read(200, 32), more, "ECC {ecc}");
    }
}

#[test]
fn stuck_chip_ends_without_c() {
    // C wartet in den Segmentlisten ohne Ende auf einen Baustein, der nie fertig wird,
    // darum ohne C-Vergleich (wie F-057 beim NOR-Flash).
    let mut bus = SimSpi::new(w25n01(), true);
    let mut d = W25n::identify(0xEFAA21).expect("bekannt");
    d.configure(&mut bus);
    bus.chip.stuck = true;
    bus.log.clear();
    assert!(!d.wait_ready(&mut bus), "wait_ready endet");
    assert_eq!(d.read(&mut bus, 0, &mut [0; 16]), 0, "read liefert 0");
    bus.log.clear();
    assert_eq!(
        d.program(&mut bus, 0, [&[1, 2, 3], &[]]),
        0,
        "program liefert 0"
    );
    assert_eq!(d.written(&mut bus), None);
}

#[test]
fn usable_sectors_without_bad_block_reserve() {
    assert_eq!(
        W25n::identify(0xEFAA21).expect("W25N01").usable_sectors(),
        1003
    );
    assert_eq!(
        W25n::identify(0xEFAA22).expect("W25N02").usable_sectors(),
        2027
    );
    assert_eq!(
        W25n::identify(0xC22603).expect("MX35LF2").usable_sectors(),
        2007
    );
}
