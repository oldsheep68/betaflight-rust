// SPDX-License-Identifier: GPL-3.0-or-later
//! Das C-Dateisystem an jedem simulierten Speicher: schreiben, schliessen, zurücklesen.
use bf_oracle_fc::spi::{CSpi, Chip, DieChip, FramChip, NandChip, NorChip, SimSpi};

/// Schreibt `len` Zufallsbytes in kurzen Stücken und liefert (geschrieben, gelesen).
fn log_file<C: Chip>(chip: C, dma: bool, len: usize) -> (Vec<u8>, Vec<u8>) {
    let mut c = CSpi::new(SimSpi::new(chip, dma));
    assert!(c.flash_init());
    let mut x = 7u32;
    let mut next = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 16) as usize
    };
    let data: Vec<u8> = (0..len).map(|_| next() as u8 & 0x7F).collect();
    let mut back = vec![0; len];
    // SAFETY: Signaturen aus io/flashfs.h.
    unsafe {
        c.call::<extern "C" fn()>("flashfsInit")();
        c.call::<extern "C" fn()>("flashfsEraseCompletely")();
        while !c.call::<extern "C" fn() -> bool>("flashfsIsReady")() {
            c.call::<extern "C" fn()>("flashfsEraseAsync")();
            c.sim.now_us += 1000;
        }
        let mut at = 0;
        while at < len {
            let n = (1 + next() % 40).min(len - at);
            c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data[at..].as_ptr(),
                n as u32,
                false,
            );
            at += n;
            c.complete();
            c.sim.now_us += 3000;
            c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(false);
            c.complete();
            c.sim.now_us += 3000;
        }
        c.call::<extern "C" fn()>("flashfsFlushSync")();
        c.complete();
        c.call::<extern "C" fn()>("flashfsClose")();
        at = 0;
        while at < len {
            let n = c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                at as u32,
                back[at..].as_mut_ptr(),
                (len - at).min(100) as u32,
            );
            assert!(n > 0, "Lesen ab {at}");
            at += n as usize;
        }
    }
    (data, back)
}

fn differences((a, b): (Vec<u8>, Vec<u8>)) -> (Option<usize>, usize) {
    let mut wrong = a.iter().zip(&b).enumerate().filter(|(_, (a, b))| a != b);
    let first = wrong.next().map(|(i, _)| i);
    (first, wrong.count() + usize::from(first.is_some()))
}

#[test]
fn nor_and_fram() {
    for dma in [false, true] {
        let nor = log_file(NorChip::new(0xEF4017, 128, 256), dma, 20_000);
        assert_eq!(differences(nor), (None, 0), "NOR, DMA {dma}");
        let fram = log_file(FramChip::new(), dma, 20_000);
        assert_eq!(differences(fram), (None, 0), "FRAM, DMA {dma}");
    }
}

#[test]
fn nand() {
    for dma in [false, true] {
        let nand = log_file(NandChip::new(&[0, 0xEF, 0xAA, 0x21]), dma, 20_000);
        assert_eq!(differences(nand), (None, 0), "NAND, DMA {dma}");
    }
}

/// Schreibt 100 Bytes ab `address`; liefert angenommene und gemeldete Bytes.
fn one_write<C: Chip>(chip: C, address: u32) -> (CSpi<C>, u32, u32) {
    static DATA: [u8; 100] = [0x55; 100];
    let mut c = CSpi::new(SimSpi::new(chip, true));
    assert!(c.flash_init());
    let n = c.flash_program(address, &DATA, &[]);
    c.complete();
    let reported = c.flash_written().0;
    (c, n, reported)
}

/// F-059: Beim gestapelten Baustein geht die Meldung an das falsche Gerät, und Schreiben über das Seitenende wird
/// nicht begrenzt. Hält das Verhalten von C fest.
#[test]
fn stacked_chips_never_report_in_c() {
    let single = NorChip::new(0xEF4019, 512, 256);
    let (_, n, reported) = one_write(single.clone(), 200);
    assert_eq!(
        (n, reported),
        (56, 56),
        "einzelner Baustein: bis zum Seitenende"
    );

    let (c, n, reported) = one_write(DieChip::new(&[0xEF, 0x71, 0x19], single), 200);
    assert_eq!((n, reported), (100, 0));
    // 56 Bytes am Seitenende, der Rest überschreibt den Seitenanfang
    let mem = &c.sim.chip.dies[0].mem;
    assert_eq!(mem.read(200, 56), [0x55; 56]);
    assert_eq!(mem.read(0, 45), [&[0x55; 44][..], &[0xFF]].concat());
    assert_eq!(mem.read(256, 4), [0xFF; 4]);

    let die = NandChip::new(&[0, 0xEF, 0xAA, 0x21]);
    let nand = DieChip::new(&[0, 0xEF, 0xAB, 0x21], die);
    let (_, n, reported) = one_write(nand, 200);
    assert_eq!((n, reported), (100, 0));
}
