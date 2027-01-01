// SPDX-License-Identifier: GPL-3.0-or-later
//! Gestapelte Flash-Bausteine (W25M512, W25M02G) gegen das C-Original.
//!
//! C-FIX(F-059): In C bleibt das `couldBeBusy` der inneren Bausteine nach dem ersten
//! Lesen gesetzt (der Callback zeigt auf das äussere Gerät), darum fragt C vor jedem
//! Lesen den Status ab. Hier wird der Zustand je Baustein richtig gepflegt; die
//! CS-Phasen weichen daher ab, die gelesenen Daten und die Speicherinhalte müssen
//! übereinstimmen.
mod common_flash;

use bf_drivers::flash::m25p16::M25p16;
use bf_drivers::flash::w25m::W25m;
use bf_drivers::flash::w25n::W25n;
use bf_drivers::flash::{limit_to_page, FlashChip, FlashType};
use bf_oracle::Rng;
use bf_oracle_fc::spi::{Chip, DieChip, NandChip, NorChip, SimSpi, SpiOp};
use common_flash::{pair, Pair};

/// Wie `flashSpiInit`: erst Bytes 0 bis 2, dann („Newer chips") Bytes 1 bis 3.
fn identify_nor(id: [u8; 4]) -> Option<W25m<M25p16>> {
    for jedec in [
        u32::from_be_bytes([0, id[0], id[1], id[2]]),
        u32::from_be_bytes([0, id[1], id[2], id[3]]),
    ] {
        if jedec == 0xEF7119 {
            return W25m::w25m512();
        }
    }
    None
}

fn identify_nand(id: [u8; 4]) -> Option<W25m<W25n>> {
    for jedec in [
        u32::from_be_bytes([0, id[0], id[1], id[2]]),
        u32::from_be_bytes([0, id[1], id[2], id[3]]),
    ] {
        if jedec == 0xEFAB21 {
            return W25m::w25m02g();
        }
    }
    None
}

fn nor_chip() -> DieChip<NorChip> {
    DieChip::new(&[0xEF, 0x71, 0x19], NorChip::new(0xEF4019, 512, 256))
}

fn nand_chip() -> DieChip<NandChip> {
    DieChip::new(
        &[0, 0xEF, 0xAB, 0x21],
        NandChip::new(&[0, 0xEF, 0xAA, 0x21]),
    )
}

/// Zahl der ignorierten Befehle je Baustein.
trait IgnoredCount {
    fn ignored_counts(&self) -> (usize, usize);
}

impl IgnoredCount for DieChip<NorChip> {
    fn ignored_counts(&self) -> (usize, usize) {
        (self.dies[0].ignored, self.dies[1].ignored)
    }
}

impl IgnoredCount for DieChip<NandChip> {
    fn ignored_counts(&self) -> (usize, usize) {
        (self.dies[0].ignored, self.dies[1].ignored)
    }
}

/// Liest auf beiden Seiten und vergleicht die Daten (nicht die CS-Phasen, siehe F-059).
fn read_data<F: FlashChip, C: Chip>(p: &mut Pair<F, C>, address: u32, len: usize) -> Vec<u8> {
    p.rust.complete();
    p.c.complete();
    p.rust.log.clear();
    p.c.sim.log.clear();
    let (mut r, mut c) = (vec![0xA5; len], vec![0xA5; len]);
    let n = p.driver.read(&mut p.rust, address, &mut r);
    let m = p.c.flash_read(address, &mut c);
    assert_eq!(n as i32, m, "gelesen ab {address:#x}");
    assert_eq!(r, c, "Daten ab {address:#x}");
    p.rust.log.clear();
    p.c.sim.log.clear();
    r.truncate(n);
    r
}

/// Löscht einen Sektor auf beiden Seiten; danach 5 ms idle, weil C zu früh „bereit" meldet.
fn erase_sector_data<F: FlashChip, C: Chip>(p: &mut Pair<F, C>, address: u32) {
    p.rust.complete();
    p.c.complete();
    p.rust.log.clear();
    p.c.sim.log.clear();
    p.driver.erase_sector(&mut p.rust, address);
    p.driver.wait_ready(&mut p.rust);
    p.c.flash_erase_sector(address);
    // C meldet zu früh „bereit" (F-059); 5 ms warten, damit beide Seiten fertig sind
    p.rust.now_us += 5000;
    p.c.sim.now_us += 5000;
    p.rust.log.clear();
    p.c.sim.log.clear();
}

#[test]
fn nor_gegen_c() {
    let mut p = pair(&nor_chip(), false, identify_nor).expect("erkannt");
    let half = p.driver.geometry().total_size / 2;
    // Lesen innerhalb des ersten Bausteins
    assert_eq!(read_data(&mut p, 0, 256), vec![0xFF; 256]);
    // Lesen über die Bausteingrenze
    assert_eq!(read_data(&mut p, half - 128, 256), vec![0xFF; 256]);
    // Lesen über die Bausteingrenze, erstes Stück genau 1 Byte: muss weitergelesen werden
    assert_eq!(read_data(&mut p, half - 1, 4), vec![0xFF; 4]);
    // Lesen im zweiten Baustein
    assert_eq!(read_data(&mut p, half, 256), vec![0xFF; 256]);
    // Löschen je Sektor
    let sector_size = p.driver.geometry().sector_size;
    for sector in [0u32, 1, 511, 512, 1023] {
        erase_sector_data(&mut p, sector * sector_size);
    }
    // Nach dem Löschen ist alles 0xFF
    assert_eq!(read_data(&mut p, 0, 256), vec![0xFF; 256]);
    assert_eq!(read_data(&mut p, half, 256), vec![0xFF; 256]);
    // Speicher auf beiden Seiten gleich
    assert_eq!(p.rust.chip.dies[0].mem, p.c.sim.chip.dies[0].mem);
    assert_eq!(p.rust.chip.dies[1].mem, p.c.sim.chip.dies[1].mem);
}

#[test]
fn nand_gegen_c() {
    let mut p = pair(&nand_chip(), false, identify_nand).expect("erkannt");
    let half = p.driver.geometry().total_size / 2;
    let page = u32::from(p.driver.geometry().page_size);
    // Lesen innerhalb des ersten Bausteins
    assert_eq!(read_data(&mut p, 0, 256), vec![0xFF; 256]);
    // Lesen über eine Seitengrenze
    assert_eq!(read_data(&mut p, page - 128, 256), vec![0xFF; 256]);
    // Lesen über eine Seitengrenze, erstes Stück genau 1 Byte: muss weitergelesen werden
    assert_eq!(read_data(&mut p, page - 1, 4), vec![0xFF; 4]);
    // Lesen über die Bausteingrenze
    assert_eq!(read_data(&mut p, half - 128, 256), vec![0xFF; 256]);
    // Lesen über die Bausteingrenze, erstes Stück genau 1 Byte
    assert_eq!(read_data(&mut p, half - 1, 4), vec![0xFF; 4]);
    // Lesen im zweiten Baustein
    assert_eq!(read_data(&mut p, half, 256), vec![0xFF; 256]);
    // Löschen je Sektor
    let sector_size = p.driver.geometry().sector_size;
    for sector in [0u32, 1, 1023, 1024, 2047] {
        erase_sector_data(&mut p, sector * sector_size);
    }
    assert_eq!(read_data(&mut p, 0, 256), vec![0xFF; 256]);
    assert_eq!(read_data(&mut p, half, 256), vec![0xFF; 256]);
    assert_eq!(p.rust.chip.dies[0].mem, p.c.sim.chip.dies[0].mem);
    assert_eq!(p.rust.chip.dies[1].mem, p.c.sim.chip.dies[1].mem);
}

/// Schreibt zufällige Stücke fortlaufend über Seiten- und Bausteingrenze; jedes
/// angenommene Byte wird genau einmal gemeldet. Ohne C-Vergleich (F-059).
/// Der Bereich liegt um die Bausteingrenze bei `total_size / 2`.
fn write_readback<D: FlashChip, C: Chip + IgnoredCount>(
    chip: C,
    dma: bool,
    make: impl Fn() -> Option<D>,
    seed: u32,
) {
    let mut bus = SimSpi::new(chip, dma);
    let mut d = make().expect("bekannt");
    d.configure(&mut bus);
    bus.log.clear();

    let total = d.geometry().total_size;
    let half = total / 2;
    let page = u32::from(d.geometry().page_size);
    let nand = d.geometry().flash_type == FlashType::Nand;

    let mut rng = Rng::new(seed);
    // Beginn einige Seiten vor der Bausteingrenze, Ende einige Seiten danach
    let mut address = half - 3 * page;
    let end = half + 3 * page;
    let start = address;
    let mut expected: Vec<u8> = Vec::new();
    let mut reported: u32 = 0;
    while address < end {
        let len = 1 + (rng.next_u32() % 200) as usize;
        let data: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        let parts = limit_to_page(d.geometry(), address, [&data, &[]]);
        let n = d.program(&mut bus, address, parts);
        if n == 0 {
            // Baustein noch nicht bereit; Zeit vergehen lassen und erneut versuchen
            bus.now_us += 1000;
            continue;
        }
        bus.complete();
        let w = d.written(&mut bus);
        assert_eq!(w, Some(n), "angenommene Bytes genau einmal gemeldet");
        assert_eq!(d.written(&mut bus), None, "nicht zweimal gemeldet");
        reported += n;
        expected.extend_from_slice(&data[..n as usize]);
        address += n;
    }
    assert_eq!(reported, expected.len() as u32, "Summe der Meldungen");

    // Flush und auf Bereitschaft warten
    d.flush(&mut bus);
    bus.complete();
    if nand {
        let mut waited = 0;
        while !d.is_ready(&mut bus) {
            bus.now_us += 1000;
            waited += 1;
            assert!(waited < 100, "Baustein wird nicht bereit");
        }
    }

    // Alles zurücklesen
    let mut back = Vec::new();
    let mut at = start;
    while back.len() < expected.len() {
        let mut buf = vec![0u8; expected.len() - back.len()];
        let n = d.read(&mut bus, at, &mut buf);
        assert!(n > 0, "Lesen bei {at:#x} liefert Daten");
        back.extend_from_slice(&buf[..n]);
        at += n as u32;
    }
    assert_eq!(back, expected, "Daten nach Schreiben (DMA: {dma})");

    // ignored bleibt in beiden Bausteinen 0
    let (ig0, ig1) = bus.chip.ignored_counts();
    assert_eq!(ig0, 0, "Baustein 0: Befehl im falschen Augenblick");
    assert_eq!(ig1, 0, "Baustein 1: Befehl im falschen Augenblick");
}

#[test]
fn schreiben_nor() {
    for dma in [false, true] {
        write_readback(nor_chip(), dma, W25m::w25m512, 42);
    }
}

#[test]
fn schreiben_nand() {
    for dma in [false, true] {
        write_readback(nand_chip(), dma, W25m::w25m02g, 43);
    }
}

/// F-059: 100 Bytes ab 200 werden durch `limit_to_page` auf 56 begrenzt (Seitenende
/// bei 256). In C liefen sie über das Seitenende und überschrieben den Seitenanfang.
#[test]
fn f059_seitengrenze() {
    for dma in [false, true] {
        let mut bus = SimSpi::new(nor_chip(), dma);
        let mut d = W25m::w25m512().expect("bekannt");
        d.configure(&mut bus);
        bus.log.clear();

        let data = [0x55u8; 100];
        let parts = limit_to_page(d.geometry(), 200, [&data, &[]]);
        assert_eq!(parts[0].len(), 56, "auf das Seitenende begrenzt");
        assert_eq!(parts[1].len(), 0);

        let n = d.program(&mut bus, 200, parts);
        assert_eq!(n, 56, "angenommen");
        bus.complete();
        assert_eq!(d.written(&mut bus), Some(56), "gemeldet");
        assert_eq!(d.written(&mut bus), None, "nicht zweimal");

        // Seitenanfang unverändert 0xFF, Daten ab 200
        let mut buf = [0u8; 256];
        let n = d.read(&mut bus, 0, &mut buf);
        assert_eq!(n, 256);
        assert_eq!(buf[..200], [0xFF; 200], "Seitenanfang unverändert");
        assert_eq!(buf[200..], [0x55; 56], "Daten ab 200");

        // ignored bleibt 0
        let (ig0, ig1) = bus.chip.ignored_counts();
        assert_eq!(ig0, 0);
        assert_eq!(ig1, 0);
    }
}

/// Umschalten nur bei Wechsel: 20 Lesevorgänge im selben Baustein lösen genau eine
/// 0xC2-Phase aus (nach `configure` ist Baustein 1 aktiv, der erste Lesevorgang
/// wechselt zu 0).
#[test]
fn umschalten_nur_bei_wechsel() {
    let mut bus = SimSpi::new(nor_chip(), false);
    let mut d = W25m::w25m512().expect("bekannt");
    d.configure(&mut bus);
    bus.log.clear();

    for i in 0..20u32 {
        let mut buf = [0u8; 64];
        let n = d.read(&mut bus, i * 64, &mut buf);
        assert_eq!(n, 64);
    }

    let c2_count = bus
        .log
        .iter()
        .filter(|op| matches!(op, SpiOp::Phase(p) if p.len() == 2 && p[0] == 0xC2))
        .count();
    assert_eq!(c2_count, 1, "genau ein Umschalten auf Baustein 0");

    // Jetzt 20 Lesevorgänge im zweiten Baustein: ein weiteres Umschalten
    bus.log.clear();
    let half = d.geometry().total_size / 2;
    for i in 0..20u32 {
        let mut buf = [0u8; 64];
        let n = d.read(&mut bus, half + i * 64, &mut buf);
        assert_eq!(n, 64);
    }
    let c2_count = bus
        .log
        .iter()
        .filter(|op| matches!(op, SpiOp::Phase(p) if p.len() == 2 && p[0] == 0xC2))
        .count();
    assert_eq!(c2_count, 1, "genau ein Umschalten auf Baustein 1");
}

/// `usable_sectors`: bei NAND nur die Sektoren des ersten Bausteins ohne Reserve,
/// bei NOR alle.
#[test]
fn usable_sectors_stacked() {
    let nor = W25m::w25m512().expect("W25M512");
    assert_eq!(nor.usable_sectors(), 1024);
    let nand = W25m::w25m02g().expect("W25M02G");
    assert_eq!(nand.usable_sectors(), 1003);
}

/// Bereitschaft wird über beide Bausteine entschieden (C-FIX(F-059)): gesund melden
/// beide bereit, ein hängender Baustein macht `is_ready` und `wait_ready` falsch.
#[test]
fn bereitschaft_beider_bausteine() {
    let mut bus = SimSpi::new(nor_chip(), false);
    let mut d = W25m::w25m512().expect("bekannt");
    d.configure(&mut bus);
    assert!(d.is_ready(&mut bus), "beide Bausteine bereit");
    assert!(d.wait_ready(&mut bus), "wait_ready meldet bereit");

    let mut bus = SimSpi::new(nand_chip(), false);
    let mut d = W25m::w25m02g().expect("bekannt");
    d.configure(&mut bus);
    assert!(d.is_ready(&mut bus), "beide Bausteine bereit");
    assert!(d.wait_ready(&mut bus), "wait_ready meldet bereit");
    // Baustein 1 antwortet nie „fertig" (C-FIX(F-057): Frist endet das Warten)
    bus.chip.dies[1].stuck = true;
    assert!(!d.is_ready(&mut bus), "hängender Baustein 1");
    assert!(
        !d.wait_ready(&mut bus),
        "wait_ready mit hängendem Baustein 1"
    );
}

/// Solange noch gesendet wird, liefert `is_ready` `false`, ohne den Baustein zu wechseln.
#[test]
fn is_ready_waehrend_des_sendens() {
    let mut bus = SimSpi::new(nor_chip(), true);
    let mut d = W25m::w25m512().expect("bekannt");
    d.configure(&mut bus);
    bus.log.clear();
    assert_eq!(d.program(&mut bus, 0, [&[1, 2, 3, 4], &[]]), 4);
    let sent = bus.log.len();
    assert!(!d.is_ready(&mut bus), "während des Sendens nicht bereit");
    assert_eq!(bus.log.len(), sent, "kein Umschalten während des Sendens");
    bus.complete();

    let mut bus = SimSpi::new(nand_chip(), true);
    let mut d = W25m::w25m02g().expect("bekannt");
    d.configure(&mut bus);
    bus.log.clear();
    assert_eq!(d.program(&mut bus, 0, [&[1, 2, 3, 4], &[]]), 4);
    let sent = bus.log.len();
    assert!(!d.is_ready(&mut bus), "während des Sendens nicht bereit");
    assert_eq!(bus.log.len(), sent, "kein Umschalten während des Sendens");
    bus.complete();
}

/// `written` fragt den zuletzt beschriebenen Baustein (C-FIX(F-059)): 0 angenommene
/// Bytes melden nichts, genau 1 Byte wird von seinem Baustein gemeldet, und ein
/// abgelehnter Vorgang auf dem anderen Baustein vertreibt die offene Meldung nicht.
#[test]
fn meldung_gehoert_zum_zuletzt_beschriebenen_baustein() {
    for dma in [false, true] {
        // Leere Daten auf Baustein 1: nichts begonnen, `written` meldet nichts.
        let mut bus = SimSpi::new(nor_chip(), dma);
        let mut d = W25m::w25m512().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        assert_eq!(d.program(&mut bus, half, [&[], &[]]), 0, "leere Daten");
        bus.complete();
        assert_eq!(
            d.written(&mut bus),
            None,
            "0 angenommene Bytes melden nichts (DMA: {dma})"
        );
        assert_eq!(d.written(&mut bus), None, "nicht zweimal melden");

        // Genau 1 Byte auf Baustein 1: die Meldung kommt von Baustein 1.
        let mut bus = SimSpi::new(nor_chip(), dma);
        let mut d = W25m::w25m512().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        assert_eq!(d.program(&mut bus, half, [&[0x42], &[]]), 1);
        bus.complete();
        assert_eq!(
            d.written(&mut bus),
            Some(1),
            "1 Byte von Baustein 1 gemeldet (DMA: {dma})"
        );
        assert_eq!(d.written(&mut bus), None, "nicht zweimal melden");
        let mut buf = [0u8; 1];
        assert_eq!(d.read(&mut bus, half, &mut buf), 1);
        assert_eq!(buf, [0x42], "Daten liegen in Baustein 1");

        // NAND: angenommener Vorgang auf Baustein 0, dann abgelehnter (leere Daten)
        // auf Baustein 1; die offene Meldung bleibt bei Baustein 0.
        let mut bus = SimSpi::new(nand_chip(), dma);
        let mut d = W25m::w25m02g().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        assert_eq!(d.program(&mut bus, 0, [&[1, 2, 3, 4], &[]]), 4);
        assert_eq!(
            d.program(&mut bus, half, [&[], &[]]),
            0,
            "leere Daten abgelehnt"
        );
        bus.complete();
        assert_eq!(
            d.written(&mut bus),
            Some(4),
            "Meldung bleibt bei Baustein 0 (DMA: {dma})"
        );
        assert_eq!(d.written(&mut bus), None, "nicht zweimal melden");
    }
}

/// C-FIX(F-059): `program` und `erase_sector` rechnen die Adresse in den Baustein um;
/// auf der Leitung muss die Adresse innerhalb des Bausteins stehen, nicht die ganze.
#[test]
fn adresse_wird_in_den_baustein_umgerechnet() {
    let mut bus = SimSpi::new(nor_chip(), false);
    let mut d = W25m::w25m512().expect("bekannt");
    d.configure(&mut bus);
    let half = d.geometry().total_size / 2;

    /// Adressbytes (4-Byte-Modus) des ersten Befehls `code` im Protokoll.
    fn command_address(log: &[SpiOp], code: u8) -> [u8; 4] {
        log.iter()
            .find_map(|op| match op {
                SpiOp::Phase(p) if p[0] == code => {
                    Some(p[1..5].try_into().expect("vier Adressbytes"))
                }
                _ => None,
            })
            .expect("Befehl auf der Leitung")
    }

    for address in [200u32, half + 200] {
        bus.log.clear();
        let data = [0x55u8; 8];
        let parts = limit_to_page(d.geometry(), address, [&data, &[]]);
        let n = d.program(&mut bus, address, parts);
        assert!(n > 0, "angenommen bei {address:#x}");
        bus.complete();
        assert_eq!(
            command_address(&bus.log, 0x02),
            (address % half).to_be_bytes(),
            "Schreibadresse {address:#x} im Baustein"
        );
        assert_eq!(d.written(&mut bus), Some(n));
    }

    for address in [123u32, half + 123] {
        bus.log.clear();
        d.erase_sector(&mut bus, address);
        assert_eq!(
            command_address(&bus.log, 0xD8),
            (address % half).to_be_bytes(),
            "Löschadresse {address:#x} im Baustein"
        );
        assert!(d.wait_ready(&mut bus));
    }
}

/// Ein leerer Lesepuffer löst wie in C (`while (bytesRead < length)`) keinen
/// Busverkehr aus; Adressen hinter dem Ende liefern 0 ohne Zugriff.
#[test]
fn lesen_mit_leerem_puffer_und_hinter_dem_ende() {
    for dma in [false, true] {
        let mut bus = SimSpi::new(nor_chip(), dma);
        let mut d = W25m::w25m512().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        bus.log.clear();
        assert_eq!(d.read(&mut bus, 0, &mut []), 0);
        assert_eq!(d.read(&mut bus, half, &mut []), 0);
        assert!(
            bus.log.is_empty(),
            "leeres Lesen ohne Busverkehr (DMA: {dma})"
        );
        let mut buf = [0u8; 4];
        assert_eq!(
            d.read(&mut bus, d.geometry().total_size, &mut buf),
            0,
            "hinter dem Ende nichts gelesen"
        );
    }

    let mut bus = SimSpi::new(nand_chip(), false);
    let mut d = W25m::w25m02g().expect("bekannt");
    d.configure(&mut bus);
    bus.log.clear();
    assert_eq!(d.read(&mut bus, 0, &mut []), 0);
    assert!(bus.log.is_empty(), "leeres Lesen ohne Busverkehr");
}

/// Lesen über die Bausteingrenze mit Daten: liefert der erste Baustein nur 1 Byte,
/// muss am zweiten weitergelesen werden, bis der Puffer voll ist.
#[test]
fn lesen_an_der_bausteingrenze_mit_daten() {
    for dma in [false, true] {
        let mut bus = SimSpi::new(nor_chip(), dma);
        let mut d = W25m::w25m512().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        let parts = limit_to_page(d.geometry(), half - 2, [&[0xAA, 0xBB], &[]]);
        assert_eq!(d.program(&mut bus, half - 2, parts), 2);
        bus.complete();
        assert_eq!(d.written(&mut bus), Some(2));
        assert_eq!(d.program(&mut bus, half, [&[0xCC, 0xDD], &[]]), 2);
        bus.complete();
        assert_eq!(d.written(&mut bus), Some(2));
        let mut buf = [0u8; 4];
        assert_eq!(
            d.read(&mut bus, half - 1, &mut buf),
            4,
            "weiterlesen über die Grenze (DMA: {dma})"
        );
        assert_eq!(buf, [0xBB, 0xCC, 0xDD, 0xFF]);

        let mut bus = SimSpi::new(nand_chip(), dma);
        let mut d = W25m::w25m02g().expect("bekannt");
        d.configure(&mut bus);
        let half = d.geometry().total_size / 2;
        let parts = limit_to_page(d.geometry(), half - 2, [&[0xAA, 0xBB], &[]]);
        assert_eq!(d.program(&mut bus, half - 2, parts), 2);
        bus.complete();
        assert_eq!(d.written(&mut bus), Some(2));
        assert_eq!(d.program(&mut bus, half, [&[0xCC, 0xDD], &[]]), 2);
        bus.complete();
        assert_eq!(d.written(&mut bus), Some(2));
        let mut buf = [0u8; 4];
        assert_eq!(
            d.read(&mut bus, half - 1, &mut buf),
            4,
            "weiterlesen über die Grenze (DMA: {dma})"
        );
        assert_eq!(buf, [0xBB, 0xCC, 0xDD, 0xFF]);
    }
}

/// `configure` richtet beide Bausteine ein (C wählt beim Erkennen beide nacheinander):
/// nach dem Rücksetzen ist jeder Baustein bereit, das erste Schreiben fragt deshalb
/// den Status nicht noch einmal ab.
#[test]
fn configure_richtet_beide_bausteine_ein() {
    let mut bus = SimSpi::new(nand_chip(), false);
    let mut d = W25m::w25m02g().expect("bekannt");
    d.configure(&mut bus);
    let half = d.geometry().total_size / 2;
    for address in [0u32, half] {
        bus.log.clear();
        assert_eq!(d.program(&mut bus, address, [&[1, 2, 3, 4], &[]]), 4);
        bus.complete();
        let polls = bus
            .log
            .iter()
            .filter(|op| matches!(op, SpiOp::Phase(p) if p[0] == 0x05 || p[0] == 0x0F))
            .count();
        assert_eq!(
            polls, 0,
            "keine Statusabfrage vor dem ersten Schreiben bei {address:#x}"
        );
        assert_eq!(d.written(&mut bus), Some(4));
    }
}
