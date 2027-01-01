// SPDX-License-Identifier: GPL-3.0-or-later
//! Flash-Dateisystem des Flugschreibers gegen das C-Original (io/flashfs.c): CS-Phasen,
//! Zeiger, Rückgaben und Speicherinhalt am gleichen simulierten Baustein.
mod common_flash;

use bf_drivers::flash::flashfs::{EraseLed, FlashFs};
use bf_drivers::flash::m25p16::M25p16;
use bf_drivers::flash::w25n::W25n;
use bf_drivers::flash::{FlashChip, FlashType, Geometry};
use bf_hal_api::spi::SpiDevice;
use bf_oracle::Rng;
use bf_oracle_fc::spi::{CSpi, Chip, NandChip, NorChip, SimSpi, SpiOp};
use common_flash::{same_log, Identify};

/// NOR-Flash, klein gehalten (W25Q80: 16 Sektoren zu 64 KiB)
fn nor() -> NorChip {
    NorChip::new(0xEF4014, 16, 256)
}

/// NAND-Flash (W25N01GV)
fn nand() -> NandChip {
    NandChip::new(&[0, 0xEF, 0xAA, 0x21])
}

fn identify_nor(id: [u8; 4]) -> Option<M25p16> {
    M25p16::identify(u32::from_be_bytes([0, id[0], id[1], id[2]]))
}

fn identify_nand(id: [u8; 4]) -> Option<W25n> {
    W25n::identify(u32::from_be_bytes([0, id[1], id[2], id[3]]))
}

/// Speicherinhalt und Zahl ignorierter Befehle für den Vergleich am Ende.
trait MemChip: Chip {
    fn same_mem(&self, other: &Self) -> bool;
    fn ignored(&self) -> usize;
}

impl MemChip for NorChip {
    fn same_mem(&self, other: &Self) -> bool {
        self.mem == other.mem
    }
    fn ignored(&self) -> usize {
        self.ignored
    }
}

impl MemChip for NandChip {
    fn same_mem(&self, other: &Self) -> bool {
        self.mem == other.mem
    }
    fn ignored(&self) -> usize {
        self.ignored
    }
}

/// Rust-Dateisystem und C-Original an gleichen simulierten Bausteinen.
struct FsPair<F: FlashChip, C: Chip> {
    rust: SimSpi<C>,
    c: CSpi<C>,
    fs: FlashFs<F>,
}

fn new_pair<F: FlashChip, C: Chip + Clone>(
    chip: &C,
    dma: bool,
    identify: Identify<F>,
) -> FsPair<F, C> {
    let p = common_flash::pair(chip, dma, identify).expect("bekannter Baustein");
    let mut rust = p.rust;
    let mut c = p.c;
    let fs = FlashFs::new(p.driver, &mut rust);
    // SAFETY: Signatur aus io/flashfs.h
    unsafe { c.call::<extern "C" fn()>("flashfsInit")() };
    same_log(&mut rust, &mut c.sim, "flashfsInit");
    assert_eq!(fs.size(), c_size(&mut c), "flashfsGetSize");
    assert_eq!(fs.is_supported(), c_supported(&mut c), "flashfsIsSupported");
    assert_eq!(fs.offset(), c_offset(&mut c), "Offset nach flashfsInit");
    // C fragt den Bus seltener ab, weil dort der Interrupt die Meldung bringt
    rust.max_polls = u32::MAX;
    FsPair { rust, c, fs }
}

// C-Seite (Signaturen aus io/flashfs.h)
fn c_size<C: Chip>(c: &mut CSpi<C>) -> u32 {
    unsafe { c.call::<extern "C" fn() -> u32>("flashfsGetSize")() }
}
fn c_supported<C: Chip>(c: &mut CSpi<C>) -> bool {
    unsafe { c.call::<extern "C" fn() -> bool>("flashfsIsSupported")() }
}
fn c_offset<C: Chip>(c: &mut CSpi<C>) -> u32 {
    unsafe { c.call::<extern "C" fn() -> u32>("flashfsGetOffset")() }
}
fn c_free_space<C: Chip>(c: &mut CSpi<C>) -> u32 {
    unsafe { c.call::<extern "C" fn() -> u32>("flashfsGetWriteBufferFreeSpace")() }
}
fn c_is_eof<C: Chip>(c: &mut CSpi<C>) -> bool {
    unsafe { c.call::<extern "C" fn() -> bool>("flashfsIsEOF")() }
}
fn c_is_ready<C: Chip>(c: &mut CSpi<C>) -> bool {
    unsafe { c.call::<extern "C" fn() -> bool>("flashfsIsReady")() }
}

/// Wie [`same_log`], aber mit vollem Protokoll bei Abweichung (zur Fehlersuche).
fn compare_log<C: Chip>(rust: &mut SimSpi<C>, c: &mut SimSpi<C>, what: &str) {
    if rust.log != c.log && std::env::var("FLASHFS_DEBUG").is_ok() {
        eprintln!(
            "{what}:\n  Rust: {:02X?}\n  C:    {:02X?}\n  Zeit {} {}",
            rust.log, c.log, rust.now_us, c.now_us
        );
    }
    same_log(rust, c, what);
}

impl<F: FlashChip, C: Chip> FsPair<F, C> {
    /// Beendet laufende Vorgänge auf beiden Seiten wie der DMA-Interrupt und übernimmt
    /// die Meldungen; danach läuft kein Vorgang mehr.
    fn complete(&mut self, what: &str) {
        self.rust.complete();
        self.c.complete();
        self.fs.poll(&mut self.rust);
        compare_log(&mut self.rust, &mut self.c.sim, what);
    }

    /// Zeit ohne Busverkehr auf beiden Seiten.
    fn idle(&mut self, us: u64) {
        self.rust.now_us += us;
        self.c.sim.now_us += us;
    }

    /// Vergleicht Offset, freien Pufferplatz, EOF und Bereitschaft auf beiden Seiten.
    fn compare_state(&mut self, what: &str) {
        assert_eq!(self.fs.offset(), c_offset(&mut self.c), "{what}: Offset");
        assert_eq!(
            self.fs.free_space_in_buffer(),
            c_free_space(&mut self.c),
            "{what}: freier Pufferplatz"
        );
        assert_eq!(self.fs.is_eof(), c_is_eof(&mut self.c), "{what}: is_eof");
        let rust = self.fs.is_ready(&mut self.rust);
        let c = c_is_ready(&mut self.c);
        assert_eq!(rust, c, "{what}: is_ready");
        compare_log(&mut self.rust, &mut self.c.sim, what);
    }

    // Ein zufälliger Aufruf aus allen Funktionen des Dateisystems, auf beiden Seiten.
    fn step(&mut self, rng: &mut Rng, what: &str) {
        let size = self.fs.size();
        let branch = rng.next_u32() % 14;
        if std::env::var("FLASHFS_DEBUG").is_ok() {
            eprintln!("{what}: Zweig {branch}");
        }
        match branch {
            0 => {
                let byte = rng.next_u32() as u8;
                self.fs.write_byte(&mut self.rust, byte);
                unsafe { self.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(byte) };
            }
            1..=3 => {
                // Nur asynchron: C wartet in `while (!flashfsNewData())` ohne Ende, wenn
                // während eines synchronen Schreibens ein Vorgang startet; das kann die
                // Simulation nicht darstellen (kein Interrupt mitten im Aufruf). Synchrone
                // Schreibzugriffe prüfen die eigenen Tests unter kontrollierten Bedingungen.
                // Die Länge bleibt unter dem freien Pufferplatz: Bei DMA liest C die Daten
                // erst beim Abschluss aus seinem Puffer, Rust kopiert sie bei der Vorlage;
                // überholt der Kopf dabei den vorgelegten Bereich, unterscheiden sich die
                // gesendeten Daten (Simulationsartefakt, siehe buffer_overflow_like_c).
                let free = self.fs.free_space_in_buffer() as usize;
                let len = 1 + rng.next_u32() as usize % free.max(1);
                let mut data = vec![0u8; len];
                data.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
                self.fs.write(&mut self.rust, &data, false);
                unsafe {
                    self.c
                        .call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                        data.as_ptr(),
                        len as u32,
                        false,
                    )
                };
            }
            4 => {
                let force = rng.next_u32().is_multiple_of(2);
                let rust = self.fs.flush_async(&mut self.rust, force);
                let c = unsafe {
                    self.c
                        .call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(
                        force
                    )
                };
                assert_eq!(rust, c, "{what}: flush_async");
            }
            5 => {
                // Wartet in C: vorher beide Seiten abschliessen
                self.complete("vor flush_sync");
                self.fs.flush_sync(&mut self.rust);
                unsafe { self.c.call::<extern "C" fn()>("flashfsFlushSync")() };
            }
            6 => {
                self.complete("vor seek_abs");
                let span = size.saturating_mul(2).saturating_add(8192).max(1);
                let offset = rng.next_u32() % span;
                self.fs.seek_abs(&mut self.rust, offset);
                unsafe { self.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(offset) };
            }
            7 => {
                self.complete("vor read_abs");
                let span = size.saturating_mul(2).saturating_add(4096).max(1);
                let address = rng.next_u32() % span;
                let len = 1 + rng.next_u32() as usize % 300;
                let mut rbuf = vec![0xA5u8; len];
                let mut cbuf = vec![0xA5u8; len];
                let rust = self.fs.read_abs(&mut self.rust, address, &mut rbuf);
                let c = unsafe {
                    self.c
                        .call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                        address,
                        cbuf.as_mut_ptr(),
                        len as u32,
                    )
                };
                assert_eq!(rust as i32, c, "{what}: read_abs ab {address:#x}");
                assert_eq!(rbuf, cbuf, "{what}: read_abs Daten ab {address:#x}");
            }
            8 => {
                self.complete("vor erase_all");
                self.fs.erase_all(&mut self.rust);
                unsafe { self.c.call::<extern "C" fn()>("flashfsEraseCompletely")() };
            }
            9 => {
                self.complete("vor erase_range");
                let sector = self.fs.chip().geometry().sector_size.max(1);
                let start = rng.next_u32() % size.saturating_add(sector).max(1);
                let end = start.wrapping_add(rng.next_u32() % (2 * sector + 1));
                self.fs.erase_range(&mut self.rust, start, end);
                unsafe { self.c.call::<extern "C" fn(u32, u32)>("flashfsEraseRange")(start, end) };
            }
            10 => {
                let led = self.fs.erase_async(&mut self.rust);
                let before = self.c.sim.log.len();
                unsafe { self.c.call::<extern "C" fn()>("flashfsEraseAsync")() };
                // Toggle genau dann, wenn C in diesem Aufruf einen Sektor löschte (0xD8)
                let erased = self.c.sim.log[before..]
                    .iter()
                    .any(|op| matches!(op, SpiOp::Phase(p) if p.first() == Some(&0xD8)));
                assert_eq!(led == EraseLed::Toggle, erased, "{what}: erase_async LED");
            }
            11 => {
                let rust = self.fs.find_free_space(&mut self.rust);
                let c = unsafe {
                    self.c
                        .call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")(
                    )
                };
                assert_eq!(rust as i32, c, "{what}: find_free_space");
            }
            12 => {
                self.complete("vor close");
                self.fs.close(&mut self.rust);
                unsafe { self.c.call::<extern "C" fn()>("flashfsClose")() };
            }
            _ => {
                let rust = self.fs.is_ready(&mut self.rust);
                let c = c_is_ready(&mut self.c);
                assert_eq!(rust, c, "{what}: is_ready");
            }
        }
    }
}

/// Schreibt `data` in Stücken wie in bf-oracle-fc/tests/spi.rs, dazwischen abschliessen,
/// Zeit vergeht und flush_async.
fn record<F: FlashChip, C: Chip>(p: &mut FsPair<F, C>, data: &[u8], rng: &mut Rng) {
    let mut at = 0;
    while at < data.len() {
        // Länge unter dem freien Pufferplatz halten (siehe step)
        let free = p.fs.free_space_in_buffer() as usize;
        let n = (1 + rng.next_u32() as usize % 40)
            .min(data.len() - at)
            .min(free.max(1));
        p.fs.write(&mut p.rust, &data[at..at + n], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data[at..].as_ptr(),
                n as u32,
                false,
            )
        };
        at += n;
        p.complete("Schreiben");
        p.idle(3000);
        let rust = p.fs.flush_async(&mut p.rust, false);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(false) };
        assert_eq!(rust, c, "flush_async beim Aufzeichnen");
        p.complete("flush_async");
        p.idle(3000);
    }
}

/// flush_sync auf beiden Seiten (wartet in C: vorher abschliessen).
fn flush_all<F: FlashChip, C: Chip>(p: &mut FsPair<F, C>) {
    p.complete("vor flush_sync");
    p.fs.flush_sync(&mut p.rust);
    unsafe { p.c.call::<extern "C" fn()>("flashfsFlushSync")() };
    p.complete("flush_sync");
}

#[test]
fn random_sequences() {
    for dma in [false, true] {
        for seed in 1..=40u32 {
            let mut rng = Rng::new(seed);
            // NOR
            let mut p = new_pair(&nor(), dma, identify_nor);
            for step in 0..300 {
                let what = format!("NOR DMA {dma} Startwert {seed} Schritt {step}");
                p.step(&mut rng, &what);
                p.complete(&what);
                p.compare_state(&what);
                p.idle(u64::from(rng.next_u32() % 3000));
            }
            assert!(
                p.rust.chip.same_mem(&p.c.sim.chip),
                "NOR DMA {dma} Startwert {seed}: Speicher"
            );
            assert_eq!(
                p.rust.chip.ignored(),
                p.c.sim.chip.ignored(),
                "NOR DMA {dma} Startwert {seed}: ignorierte Befehle"
            );
            // NAND
            let mut p = new_pair(&nand(), dma, identify_nand);
            for step in 0..300 {
                let what = format!("NAND DMA {dma} Startwert {seed} Schritt {step}");
                p.step(&mut rng, &what);
                if std::env::var("FLASHFS_DEBUG").is_ok() {
                    eprintln!(
                        "{what}: ignored {} {}, jetzt {} {}",
                        p.rust.chip.ignored, p.c.sim.chip.ignored, p.rust.now_us, p.c.sim.now_us
                    );
                }
                p.complete(&what);
                p.compare_state(&what);
                p.idle(u64::from(rng.next_u32() % 3000));
            }
            assert!(
                p.rust.chip.same_mem(&p.c.sim.chip),
                "NAND DMA {dma} Startwert {seed}: Speicher"
            );
            assert_eq!(
                p.rust.chip.ignored(),
                p.c.sim.chip.ignored(),
                "NAND DMA {dma} Startwert {seed}: ignorierte Befehle"
            );
        }
    }
}

#[test]
fn write_beyond_end() {
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        let size = p.fs.size();
        let mut rng = Rng::new(9);
        // Bekanntes Muster an den Anfang schreiben
        let pattern: Vec<u8> = (0..256).map(|i| i as u8 ^ 0x5A).collect();
        record(&mut p, &pattern, &mut rng);
        flush_all(&mut p);
        // An das Ende springen und darüber hinaus schreiben
        p.complete("vor seek_abs");
        p.fs.seek_abs(&mut p.rust, size - 100);
        unsafe { p.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(size - 100) };
        for _ in 0..80 {
            // Länge unter dem freien Pufferplatz halten (siehe step)
            let free = p.fs.free_space_in_buffer() as usize;
            let n = 37.min(free.max(1));
            let mut data = [0u8; 37];
            data.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
            p.fs.write(&mut p.rust, &data[..n], false);
            unsafe {
                p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                    data.as_ptr(),
                    n as u32,
                    false,
                )
            };
            p.complete("Schreiben über das Ende");
            flush_all(&mut p);
        }
        assert!(p.fs.is_eof(), "NOR DMA {dma}: am Ende");
        assert_eq!(p.fs.is_eof(), c_is_eof(&mut p.c), "NOR DMA {dma}: is_eof");
        p.compare_state("NOR über das Ende");
        // Nichts überschrieben: das Muster am Anfang steht noch, Speicher gleich C
        let mut back = vec![0u8; 256];
        let n = p.fs.read_abs(&mut p.rust, 0, &mut back);
        let c = unsafe {
            p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                0,
                back.as_mut_ptr(),
                256,
            )
        };
        assert_eq!(n as i32, c, "NOR DMA {dma}: Lesen am Anfang");
        assert_eq!(back, pattern, "NOR DMA {dma}: Anfang unverändert");
        assert!(
            p.rust.chip.same_mem(&p.c.sim.chip),
            "NOR DMA {dma}: Speicher"
        );

        // NAND dasselbe
        let mut p = new_pair(&nand(), dma, identify_nand);
        let size = p.fs.size();
        let pattern: Vec<u8> = (0..256).map(|i| i as u8 ^ 0xA5).collect();
        record(&mut p, &pattern, &mut rng);
        flush_all(&mut p);
        p.complete("vor seek_abs");
        p.fs.seek_abs(&mut p.rust, size - 100);
        unsafe { p.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(size - 100) };
        for _ in 0..80 {
            // Länge unter dem freien Pufferplatz halten (siehe step)
            let free = p.fs.free_space_in_buffer() as usize;
            let n = 37.min(free.max(1));
            let mut data = [0u8; 37];
            data.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
            p.fs.write(&mut p.rust, &data[..n], false);
            unsafe {
                p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                    data.as_ptr(),
                    n as u32,
                    false,
                )
            };
            p.complete("Schreiben über das Ende");
            flush_all(&mut p);
        }
        assert!(p.fs.is_eof(), "NAND DMA {dma}: am Ende");
        assert_eq!(p.fs.is_eof(), c_is_eof(&mut p.c), "NAND DMA {dma}: is_eof");
        p.compare_state("NAND über das Ende");
        // Nichts überschrieben: das Muster am Anfang steht noch. Das Lesen muss auf
        // beiden Seiten laufen: Wie in C schreibt es bei NAND den Seitenpuffer des
        // Bausteins in den Speicher (w25n_flush in w25n_readBytes).
        let mut back = vec![0u8; 256];
        let mut cbuf = vec![0u8; 256];
        let n = p.fs.read_abs(&mut p.rust, 0, &mut back);
        let c = unsafe {
            p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                0,
                cbuf.as_mut_ptr(),
                256,
            )
        };
        assert_eq!(n as i32, c, "NAND DMA {dma}: Lesen am Anfang");
        assert_eq!(back, cbuf, "NAND DMA {dma}: gelesene Daten");
        assert_eq!(back, pattern, "NAND DMA {dma}: Anfang unverändert");
        p.complete("NAND lesen");
        assert!(
            p.rust.chip.same_mem(&p.c.sim.chip),
            "NAND DMA {dma}: Speicher"
        );
    }
}

#[test]
fn buffer_overflow_like_c() {
    // Der Ringpuffer läuft über: bufferHead überholt bufferTail, Daten gehen still
    // verloren — wie in C. Nur ohne DMA: Bei DMA liest C die Daten erst beim Abschluss
    // aus seinem eigenen Puffer, Rust kopiert sie bei der Vorlage; überholt der Kopf den
    // vorgelegten Bereich, während ein Vorgang läuft, unterscheiden sich die gesendeten
    // Daten (Simulationsartefakt des aufgeschobenen DMA, kein Unterschied im Verhalten).
    // Ohne DMA kopiert C genauso bei der Vorlage.
    let mut p = new_pair(&nor(), false, identify_nor);
    let mut rng = Rng::new(21);
    // 300 Bytes auf einmal: der Kopf überholt den Schwanz mehrmals
    let data: Vec<u8> = (0..300).map(|_| rng.next_u32() as u8).collect();
    p.fs.write(&mut p.rust, &data, false);
    unsafe {
        p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(data.as_ptr(), 300, false)
    };
    p.complete("Überlauf");
    p.compare_state("Überlauf");
    flush_all(&mut p);
    p.compare_state("Überlauf flush");
    // Zurücklesen: beide Seiten liefern dasselbe (vom Überlauf verstümmelte) Bild
    let mut rbuf = vec![0u8; 300];
    let mut cbuf = vec![0u8; 300];
    let r = p.fs.read_abs(&mut p.rust, 0, &mut rbuf);
    let c = unsafe {
        p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
            0,
            cbuf.as_mut_ptr(),
            300,
        )
    };
    assert_eq!(r as i32, c, "Überlauf: gelesen");
    assert_eq!(rbuf, cbuf, "Überlauf: Daten");
    assert!(p.rust.chip.same_mem(&p.c.sim.chip), "Überlauf: Speicher");
    // Es muss tatsächlich übergelaufen sein: nicht alle 300 Bytes kamen an
    assert!(rbuf != data, "Überlauf: Daten gingen verloren");
    // Weiter schreiben funktioniert danach normal
    let more: Vec<u8> = (0..50).map(|_| rng.next_u32() as u8).collect();
    record(&mut p, &more, &mut rng);
    flush_all(&mut p);
    p.compare_state("nach Überlauf");
    assert!(
        p.rust.chip.same_mem(&p.c.sim.chip),
        "nach Überlauf: Speicher"
    );
}

#[test]
fn find_free_space_after_recordings() {
    for dma in [false, true] {
        for len in [0usize, 1, 2047, 2048, 2049] {
            let mut p = new_pair(&nor(), dma, identify_nor);
            let mut rng = Rng::new(3);
            let data = vec![0x55u8; len];
            record(&mut p, &data, &mut rng);
            flush_all(&mut p);
            let rust = p.fs.find_free_space(&mut p.rust);
            let c = unsafe {
                p.c.call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")()
            };
            assert_eq!(rust as i32, c, "NOR DMA {dma} Länge {len}");
            let expected = if len == 0 {
                0
            } else {
                ((len - 1) / 2048 + 1) * 2048
            };
            assert_eq!(rust, expected as u32, "NOR DMA {dma} Länge {len}");
            p.complete("find_free_space");

            // NAND mit denselben Längen
            let mut p = new_pair(&nand(), dma, identify_nand);
            record(&mut p, &data, &mut rng);
            flush_all(&mut p);
            let rust = p.fs.find_free_space(&mut p.rust);
            let c = unsafe {
                p.c.call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")()
            };
            assert_eq!(rust as i32, c, "NAND DMA {dma} Länge {len}");
            assert_eq!(rust, expected as u32, "NAND DMA {dma} Länge {len}");
            p.complete("find_free_space");
        }

        // Volle Aufzeichnung: kein gelöschter Block mehr, Ergebnis ist die Grösse
        let mut p = new_pair(&nor(), dma, identify_nor);
        let size = p.fs.size() as usize;
        let mut rng = Rng::new(4);
        let data = vec![0x5Au8; size];
        record(&mut p, &data, &mut rng);
        flush_all(&mut p);
        let rust = p.fs.find_free_space(&mut p.rust);
        let c = unsafe {
            p.c.call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")()
        };
        assert_eq!(rust as i32, c, "NOR DMA {dma} voll");
        assert_eq!(rust, size as u32, "NOR DMA {dma} voll");
        p.complete("find_free_space voll");

        // Daten aus lauter 0xFF am Anfang täuschen einen gelöschten Block vor
        let mut p = new_pair(&nor(), dma, identify_nor);
        let data = vec![0xFFu8; 100];
        record(&mut p, &data, &mut rng);
        flush_all(&mut p);
        let rust = p.fs.find_free_space(&mut p.rust);
        let c = unsafe {
            p.c.call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")()
        };
        assert_eq!(rust as i32, c, "NOR DMA {dma} 0xFF");
        assert_eq!(rust, 0, "NOR DMA {dma} 0xFF am Anfang");
        p.complete("find_free_space 0xFF");
    }
}

#[test]
fn close_rounds_offset() {
    for dma in [false, true] {
        // NOR: nach close steht der Offset auf einer 2048-Grenze
        let mut p = new_pair(&nor(), dma, identify_nor);
        let mut rng = Rng::new(5);
        let data = vec![0x33u8; 100];
        record(&mut p, &data, &mut rng);
        flush_all(&mut p);
        p.complete("vor close");
        p.fs.close(&mut p.rust);
        unsafe { p.c.call::<extern "C" fn()>("flashfsClose")() };
        assert_eq!(p.fs.offset(), c_offset(&mut p.c), "NOR DMA {dma}: close");
        assert_eq!(p.fs.offset(), 2048, "NOR DMA {dma}: close rundet auf 2048");
        p.complete("close");

        // NOR mit dreckigem Puffer: die Pufferbytes zählen weiter zum Offset
        let mut p = new_pair(&nor(), dma, identify_nor);
        p.complete("vor seek_abs");
        p.fs.seek_abs(&mut p.rust, 100);
        unsafe { p.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(100) };
        p.fs.write(&mut p.rust, &[0x77u8; 50], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                [0x77u8; 50].as_ptr(),
                50,
                false,
            )
        };
        p.complete("vor close");
        p.fs.close(&mut p.rust);
        unsafe { p.c.call::<extern "C" fn()>("flashfsClose")() };
        assert_eq!(
            p.fs.offset(),
            c_offset(&mut p.c),
            "NOR DMA {dma}: close dreckig"
        );
        assert_eq!(p.fs.offset(), 2048 + 50, "NOR DMA {dma}: close mit Puffer");
        p.complete("close dreckig");

        // NAND: zuerst auf die Seitengrenze, dann auf 2048
        let mut p = new_pair(&nand(), dma, identify_nand);
        let data = vec![0x99u8; 3000];
        record(&mut p, &data, &mut rng);
        flush_all(&mut p);
        p.complete("vor close");
        p.fs.close(&mut p.rust);
        unsafe { p.c.call::<extern "C" fn()>("flashfsClose")() };
        assert_eq!(p.fs.offset(), c_offset(&mut p.c), "NAND DMA {dma}: close");
        assert_eq!(
            p.fs.offset(),
            4096,
            "NAND DMA {dma}: close auf Seite und 2048"
        );
        p.complete("close");
    }
}

#[test]
fn calls_while_write_pending() {
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        // 100 Bytes asynchron schreiben; mit DMA läuft der Vorgang danach noch
        let data = [0x3Cu8; 100];
        p.fs.write(&mut p.rust, &data, false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data.as_ptr(),
                100,
                false,
            )
        };
        // Ohne abschliessen: flush_async meldet wie C
        let rust = p.fs.flush_async(&mut p.rust, false);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(false) };
        assert_eq!(rust, c, "DMA {dma}: flush_async bei laufendem Schreiben");
        // is_ready ist wie C
        let rust = p.fs.is_ready(&mut p.rust);
        let c = c_is_ready(&mut p.c);
        assert_eq!(rust, c, "DMA {dma}: is_ready bei laufendem Schreiben");
        // write bricht wie C ab, write_byte puffert nur
        p.fs.write(&mut p.rust, &[1, 2, 3], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                [1u8, 2, 3].as_ptr(),
                3,
                false,
            )
        };
        p.fs.write_byte(&mut p.rust, 4);
        unsafe { p.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(4) };
        // Erst wenn kein Vorgang mehr läuft, vergleichen sich die Protokolle
        p.complete("Aufrufe bei laufendem Schreiben");
        p.compare_state("DMA nach Abschluss");
        let more = [0xE7u8; 20];
        p.fs.write(&mut p.rust, &more, false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                more.as_ptr(),
                20,
                false,
            )
        };
        p.complete("weiter schreiben");
        flush_all(&mut p);
        p.compare_state("DMA {dma} weiter schreiben");
        assert!(p.rust.chip.same_mem(&p.c.sim.chip), "DMA {dma}: Speicher");
    }
}

#[test]
fn write_sync_controlled() {
    // Synchrone Schreibzugriffe: C wartet in `while (!flashfsNewData())` ohne Ende, sobald
    // während des Schreibens ein Vorgang startet. Das stellt die Simulation nicht dar,
    // darum läuft der Baustein hier beschäftigt (gerade programmiert), damit die
    // automatischen Flushversuche abbrechen wie in C.
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        // Vorgang starten, der den Baustein beschäftigt hält
        let data = [0x11u8; 100];
        p.fs.write(&mut p.rust, &data, false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data.as_ptr(),
                100,
                false,
            )
        };
        p.complete("Vorlage");
        // Sofort synchron schreiben, ohne dass Zeit vergeht: der Baustein arbeitet noch
        let more = [0x22u8; 100];
        p.fs.write(&mut p.rust, &more, true);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                more.as_ptr(),
                100,
                true,
            )
        };
        p.complete("synchron");
        p.compare_state("DMA {dma} synchron schreiben");
        assert!(p.rust.chip.same_mem(&p.c.sim.chip), "DMA {dma}: Speicher");

        // Kurzer synchroner Schreibzugriff unter der Flussschwelle
        let mut p = new_pair(&nor(), dma, identify_nor);
        flush_all(&mut p);
        let small = [0x44u8; 30];
        p.fs.write(&mut p.rust, &small, true);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                small.as_ptr(),
                30,
                true,
            )
        };
        p.complete("kurz synchron");
        p.compare_state("DMA {dma} kurz synchron");
        flush_all(&mut p);
        let mut back = [0u8; 30];
        let n = p.fs.read_abs(&mut p.rust, 0, &mut back);
        assert_eq!(n, 30, "DMA {dma}: zurücklesen");
        assert_eq!(back, small, "DMA {dma}: Daten nach synchronem Schreiben");
    }
}

#[test]
fn erase_all_with_open_operation() {
    // C-FIX(F-058): ohne C-Vergleich, denn C verliert hier die Meldung des laufenden
    // Schreibens (flashEraseCompletely setzt den Rückruf auf NULL).
    for dma in [false, true] {
        let mut bus = SimSpi::new(nor(), dma);
        let mut chip = M25p16::identify(0xEF4014).expect("bekannt");
        chip.configure(&mut bus);
        let mut fs = FlashFs::new(chip, &mut bus);
        // Schreiben beginnen, das noch läuft (mit DMA), dann sofort alles löschen
        fs.write(&mut bus, &[0x5Au8; 100], false);
        fs.erase_all(&mut bus);
        // Der laufende Vorgang ist beendet und seine Meldung übernommen: weiter schreiben
        let mut waited = 0;
        while !fs.is_ready(&mut bus) {
            fs.erase_async(&mut bus);
            bus.now_us += 1000;
            waited += 1;
            assert!(waited < 100, "Löschen endet");
        }
        let more = [0xA5u8; 50];
        fs.write(&mut bus, &more, false);
        bus.complete();
        fs.poll(&mut bus);
        fs.flush_sync(&mut bus);
        bus.complete();
        fs.poll(&mut bus);
        let mut back = [0u8; 50];
        let n = fs.read_abs(&mut bus, 0, &mut back);
        assert_eq!(n, 50, "DMA {dma}: zurücklesen nach erase_all");
        assert_eq!(
            back, more,
            "DMA {dma}: Weiterschreiben nach erase_all (F-058)"
        );
    }
}

#[test]
fn stuck_chip_ends_every_call() {
    // C-FIX(F-057): C wartet auf einen Baustein, der nie fertig wird, ohne Ende,
    // darum ohne C-Vergleich. Jeder Aufruf muss hier enden.
    let mut bus = SimSpi::new(nor(), true);
    let mut chip = M25p16::identify(0xEF4014).expect("bekannt");
    chip.configure(&mut bus);
    let mut fs = FlashFs::new(chip, &mut bus);
    bus.chip.stuck = true;
    bus.log.clear();
    fs.write_byte(&mut bus, 1);
    bus.log.clear();
    fs.write(&mut bus, &[1, 2, 3], false);
    bus.log.clear();
    fs.write(&mut bus, &[1, 2, 3], true);
    bus.log.clear();
    fs.flush_async(&mut bus, false);
    fs.flush_async(&mut bus, true);
    bus.log.clear();
    fs.flush_sync(&mut bus);
    bus.log.clear();
    fs.seek_abs(&mut bus, 100);
    bus.log.clear();
    assert_eq!(fs.read_abs(&mut bus, 0, &mut [0; 16]), 0, "Lesen liefert 0");
    bus.log.clear();
    fs.erase_all(&mut bus);
    bus.log.clear();
    fs.erase_range(&mut bus, 0, 4096);
    bus.log.clear();
    fs.erase_async(&mut bus);
    bus.log.clear();
    fs.find_free_space(&mut bus);
    bus.log.clear();
    fs.close(&mut bus);
    bus.log.clear();
    fs.is_ready(&mut bus);
    fs.poll(&mut bus);
}

/// Minimaler Baustreiber für Grenzwert-Tests des Dateisystems ohne C-Vergleich (Vertragstests
/// gegen die Zusagen aus `FlashChip` und aus io/flashfs.c). Der Bus bleibt unberührt, der
/// Speicher liegt im Treiber.
struct StubChip {
    geometry: Geometry,
    usable: u16,
    mem: Vec<u8>,
    /// Zahl der Anfragen an `program`, die mit 0 abgelehnt werden
    reject_programs: u32,
    /// Einmal `is_ready` mit false beantworten (beschäftigter Baustein)
    busy_once: bool,
    program_calls: u32,
    erase_all_calls: u32,
    erase_sector_calls: Vec<u32>,
    writing: Option<u32>,
}

impl StubChip {
    fn new(
        flash_type: FlashType,
        sectors: u16,
        sector_size: u32,
        page_size: u16,
        usable: u16,
    ) -> Self {
        let total_size = u32::from(sectors) * sector_size;
        Self {
            geometry: Geometry {
                sectors,
                page_size,
                sector_size,
                total_size,
                pages_per_sector: (sector_size / u32::from(page_size.max(1))) as u16,
                flash_type,
                jedec_id: 0,
            },
            usable,
            mem: vec![0xFF; total_size as usize],
            reject_programs: 0,
            busy_once: false,
            program_calls: 0,
            erase_all_calls: 0,
            erase_sector_calls: Vec::new(),
            writing: None,
        }
    }
}

impl FlashChip for StubChip {
    fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    fn usable_sectors(&self) -> u16 {
        self.usable
    }

    fn configure<B: SpiDevice>(&mut self, _bus: &mut B) {}

    fn is_ready<B: SpiDevice>(&mut self, _bus: &mut B) -> bool {
        if self.busy_once {
            self.busy_once = false;
            return false;
        }
        true
    }

    fn wait_ready<B: SpiDevice>(&mut self, _bus: &mut B) -> bool {
        true
    }

    fn erase_sector<B: SpiDevice>(&mut self, _bus: &mut B, address: u32) {
        self.erase_sector_calls.push(address);
        let sector_size = self.geometry.sector_size.max(1);
        let start = (address / sector_size * sector_size) as usize;
        let end = start
            .saturating_add(self.geometry.sector_size as usize)
            .min(self.mem.len());
        if start < end {
            for slot in &mut self.mem[start..end] {
                *slot = 0xFF;
            }
        }
    }

    fn erase_all<B: SpiDevice>(&mut self, _bus: &mut B) {
        self.erase_all_calls += 1;
        self.mem.iter_mut().for_each(|b| *b = 0xFF);
    }

    fn program<B: SpiDevice>(&mut self, _bus: &mut B, address: u32, parts: [&[u8]; 2]) -> u32 {
        self.program_calls += 1;
        if self.reject_programs > 0 {
            // Vertrag von FlashChip::program: 0 heisst nichts begonnen, `written` meldet nichts.
            self.reject_programs -= 1;
            return 0;
        }
        for (at, &b) in (address as usize..).zip(parts[0].iter().chain(parts[1].iter())) {
            if let Some(slot) = self.mem.get_mut(at) {
                *slot &= b; // NOR: Bits lassen sich nur löschen
            }
        }
        let n = (parts[0].len() + parts[1].len()) as u32;
        self.writing = Some(n);
        n
    }

    fn written<B: SpiDevice>(&mut self, _bus: &mut B) -> Option<u32> {
        self.writing.take()
    }

    fn read<B: SpiDevice>(&mut self, _bus: &mut B, address: u32, buf: &mut [u8]) -> usize {
        let start = address as usize;
        let n = buf.len().min(self.mem.len().saturating_sub(start));
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = self.mem.get(start + i).copied().unwrap_or(0xFF);
        }
        n
    }
}

#[test]
fn read_abs_at_volume_boundaries() {
    // Grenzwerte von flashfsReadLength (io/flashfs.h:34): Lesen am Volumenende, genau bis
    // dahin, ein Byte darüber und hinter dem Volumen. Rückgabe und Daten gegen C.
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        let size = p.fs.size();
        let mut rng = Rng::new(11);
        let head: Vec<u8> = (0..256).map(|_| rng.next_u32() as u8).collect();
        let tail: Vec<u8> = (0..256).map(|_| rng.next_u32() as u8).collect();
        record(&mut p, &head, &mut rng);
        p.complete("vor seek_abs");
        p.fs.seek_abs(&mut p.rust, size - 256);
        unsafe { p.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(size - 256) };
        record(&mut p, &tail, &mut rng);
        flush_all(&mut p);

        for (address, len) in [
            (0u32, 16u32),
            (size - 256, 256),
            (size - 1, 100),   // nur noch 1 Byte bis zum Ende
            (size - 100, 100), // genau bis zum Ende
            (size - 100, 101), // ein Byte über das Ende hinaus
            (size - 250, 300), // weit über das Ende hinaus
            (size, 16),        // ab dem Ende: nichts
            (size + 1, 16),    // hinter dem Ende: nichts
        ] {
            p.complete("vor read_abs");
            let mut rbuf = vec![0xA5u8; len as usize];
            let mut cbuf = vec![0xA5u8; len as usize];
            let r = p.fs.read_abs(&mut p.rust, address, &mut rbuf);
            let c = unsafe {
                p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                    address,
                    cbuf.as_mut_ptr(),
                    len,
                )
            };
            assert_eq!(
                r as i32, c,
                "NOR DMA {dma}: read_abs ab {address:#x} mit {len} Bytes"
            );
            assert_eq!(
                rbuf, cbuf,
                "NOR DMA {dma}: Daten ab {address:#x} mit {len} Bytes"
            );
            p.complete("read_abs");
        }
        // Der Inhalt muss zu den geschriebenen Mustern passen (beide Seiten, wie oben)
        for (address, expected) in [(0u32, &head), (size - 256, &tail)] {
            let mut back = vec![0u8; 256];
            let mut cbuf = vec![0u8; 256];
            p.complete("vor read_abs");
            let n = p.fs.read_abs(&mut p.rust, address, &mut back);
            let c = unsafe {
                p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                    address,
                    cbuf.as_mut_ptr(),
                    256,
                )
            };
            assert_eq!(n as i32, c, "NOR DMA {dma}: Lesen ab {address:#x}");
            assert_eq!(back, cbuf, "NOR DMA {dma}: Daten ab {address:#x}");
            assert_eq!(&back, expected, "NOR DMA {dma}: Inhalt ab {address:#x}");
            p.complete("read_abs");
        }

        // NAND dieselben Grenzfälle (dort begrenzt der Treiber zusätzlich auf die Seite)
        let mut p = new_pair(&nand(), dma, identify_nand);
        let size = p.fs.size();
        let mut rng = Rng::new(12);
        let data: Vec<u8> = (0..300).map(|_| rng.next_u32() as u8).collect();
        record(&mut p, &data, &mut rng);
        flush_all(&mut p);
        for (address, len) in [
            (0u32, 16u32),
            (size - 1, 100),
            (size - 100, 100),
            (size - 100, 101),
            (size - 250, 300),
            (size, 16),
            (size + 1, 16),
        ] {
            p.complete("vor read_abs");
            let mut rbuf = vec![0xA5u8; len as usize];
            let mut cbuf = vec![0xA5u8; len as usize];
            let r = p.fs.read_abs(&mut p.rust, address, &mut rbuf);
            let c = unsafe {
                p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                    address,
                    cbuf.as_mut_ptr(),
                    len,
                )
            };
            assert_eq!(
                r as i32, c,
                "NAND DMA {dma}: read_abs ab {address:#x} mit {len} Bytes"
            );
            assert_eq!(
                rbuf, cbuf,
                "NAND DMA {dma}: Daten ab {address:#x} mit {len} Bytes"
            );
            p.complete("read_abs");
        }
    }
}

#[test]
fn erase_completes_sector_wise() {
    // Sektorweises Löschen (NAND) über alle nutzbaren Sektoren gegen C: jeder Aufruf von
    // flashfsEraseAsync, die LED-Folge und am Ende Speicher und freier Platz.
    for dma in [false, true] {
        let mut p = new_pair(&nand(), dma, identify_nand);
        let size = p.fs.size();
        let sector = p.fs.chip().geometry().sector_size;
        let usable = usize::from(p.fs.chip().usable_sectors());
        // Marker in den letzten nutzbaren Sektor: er muss nach dem Löschen weg sein
        let last = size - sector;
        let mut rng = Rng::new(13);
        let marker: Vec<u8> = (0..100).map(|_| rng.next_u32() as u8).collect();
        p.complete("vor seek_abs");
        p.fs.seek_abs(&mut p.rust, last);
        unsafe { p.c.call::<extern "C" fn(u32)>("flashfsSeekAbs")(last) };
        record(&mut p, &marker, &mut rng);
        flush_all(&mut p);
        p.complete("vor close");
        p.fs.close(&mut p.rust);
        unsafe { p.c.call::<extern "C" fn()>("flashfsClose")() };
        p.complete("close");

        p.complete("vor erase_all");
        p.fs.erase_all(&mut p.rust);
        unsafe { p.c.call::<extern "C" fn()>("flashfsEraseCompletely")() };
        p.complete("erase_all");

        let mut leds = Vec::new();
        for step in 0..usable + 2 {
            let led = p.fs.erase_async(&mut p.rust);
            let before = p.c.sim.log.len();
            unsafe { p.c.call::<extern "C" fn()>("flashfsEraseAsync")() };
            // Toggle genau dann, wenn C in diesem Aufruf einen Sektor löschte (0xD8)
            let erased = p.c.sim.log[before..]
                .iter()
                .any(|op| matches!(op, SpiOp::Phase(ph) if ph.first() == Some(&0xD8)));
            assert_eq!(
                led == EraseLed::Toggle,
                erased,
                "DMA {dma} Schritt {step}: LED beim sektorweisen Löschen"
            );
            leds.push(led);
            p.complete(&format!("Löschen Schritt {step}"));
            if led == EraseLed::Off {
                break;
            }
        }
        let mut expected = vec![EraseLed::Toggle; usable];
        expected.push(EraseLed::Off);
        assert_eq!(
            leds, expected,
            "DMA {dma}: LED-Folge über alle {usable} nutzbaren Sektoren"
        );
        assert!(
            p.rust.chip.same_mem(&p.c.sim.chip),
            "DMA {dma}: Speicher nach dem Löschen"
        );
        let rust = p.fs.find_free_space(&mut p.rust);
        let c = unsafe {
            p.c.call::<extern "C" fn() -> i32>("flashfsIdentifyStartOfFreeSpace")()
        };
        assert_eq!(
            rust as i32, c,
            "DMA {dma}: find_free_space nach dem Löschen"
        );
        assert_eq!(rust, 0, "DMA {dma}: alles gelöscht");
        p.complete("find_free_space");
        // Der Marker im letzten Sektor ist weg
        let mut back = vec![0u8; 100];
        let mut cbuf = vec![0u8; 100];
        p.complete("vor read_abs");
        let n = p.fs.read_abs(&mut p.rust, last, &mut back);
        let c = unsafe {
            p.c.call::<extern "C" fn(u32, *mut u8, u32) -> i32>("flashfsReadAbs")(
                last,
                cbuf.as_mut_ptr(),
                100,
            )
        };
        assert_eq!(n as i32, c, "DMA {dma}: letzter Sektor lesen");
        assert_eq!(back, cbuf, "DMA {dma}: Daten im letzten Sektor");
        assert_eq!(back, vec![0xFF; 100], "DMA {dma}: letzter Sektor gelöscht");
        p.complete("read_abs");
        assert!(
            p.rust.chip.same_mem(&p.c.sim.chip),
            "DMA {dma}: Speicher am Ende"
        );
    }
}

#[test]
fn erase_all_at_geometry_boundaries() {
    // Grenzwerte der Bedingung in flashfsEraseCompletely (io/flashfs.c:168): C prüft
    // `flashGeometry->sectors > 0` und ob eine Partition existiert (hier `size > 0`).
    let mut bus = SimSpi::new(nor(), false);

    // Genau ein Sektor: die Grenze von `sectors > 0` ist 1.
    let chip = StubChip::new(FlashType::Nor, 1, 4096, 256, 1);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 4096);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        1,
        "ein Sektor muss das Löschen auslösen"
    );
    assert_eq!(
        fs.erase_async(&mut bus),
        EraseLed::Off,
        "der Chip-Erase-Zweig muss in erase_async abschliessen"
    );

    // Dateisystem von genau einem Byte: die Grenze von `size > 0` ist 1.
    let chip = StubChip::new(FlashType::Nor, 1, 1, 1, 1);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 1);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        1,
        "eine Groesse von 1 Byte muss das Löschen auslösen"
    );

    // Sektorweises Löschen an der Grenze: zwei nutzbare Sektoren, der letzte ist
    // `usable_sectors() - 1` (flashfsEraseAsync, io/flashfs.c:461).
    let chip = StubChip::new(FlashType::Nand, 4, 4096, 256, 2);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 8192);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "NAND löscht sektorweise, nicht auf einmal"
    );
    let mut leds = Vec::new();
    for _ in 0..4 {
        leds.push(fs.erase_async(&mut bus));
    }
    assert_eq!(
        leds,
        [
            EraseLed::Toggle,
            EraseLed::Toggle,
            EraseLed::Off,
            EraseLed::Unchanged
        ],
        "LED-Folge über beide nutzbaren Sektoren"
    );
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0, 4096],
        "beide nutzbaren Sektoren werden gelöscht"
    );
}

#[test]
fn rejected_program_keeps_data() {
    // Vertrag aus flashfsWriteBuffers (io/flashfs.c:306): Nimmt der Treiber nichts an
    // (`program` liefert 0), ruft er den Abschluss nicht auf. Das Dateisystem löst die
    // Verriegelung selbst (`dataWritten = true`) und behält die Daten im Puffer, damit
    // sie beim nächsten Versuch wieder vorgelegt werden.
    let mut bus = SimSpi::new(nor(), false);
    let mut chip = StubChip::new(FlashType::Nor, 4, 4096, 256, 4);
    chip.reject_programs = 1;
    let mut fs = FlashFs::new(chip, &mut bus);
    let data: Vec<u8> = (0..100u32).map(|i| (i * 7 + 3) as u8).collect();
    fs.write(&mut bus, &data, false);
    assert!(
        fs.chip().program_calls >= 2,
        "nach der Ablehnung wird erneut vorgelegt"
    );
    fs.flush_sync(&mut bus);
    assert_eq!(
        fs.free_space_in_buffer(),
        127,
        "Puffer ist nach flush_sync leer"
    );
    assert_eq!(fs.offset(), 100, "Offset nach flush_sync");
    let mut back = vec![0u8; 100];
    let n = fs.read_abs(&mut bus, 0, &mut back);
    assert_eq!(n, 100, "zurücklesen");
    assert_eq!(
        back, data,
        "trotz abgelehntem ersten Schreiben kommen alle Bytes an"
    );
}

#[test]
fn auto_flush_threshold() {
    // Grenze des automatischen Flush in flashfsWriteByte (io/flashfs.c:518): unter 64
    // Bytes geht nichts zum Baustein, ab 64 wird geschrieben. flush_async schreibt
    // unter der Schwelle nur mit force. Gegen C an demselben Baustein.
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        // 63 Bytes einzeln: kein Busverkehr auf beiden Seiten.
        for i in 0..63u8 {
            p.fs.write_byte(&mut p.rust, i);
            unsafe { p.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(i) };
        }
        p.complete("63 Bytes");
        assert_eq!(
            p.fs.free_space_in_buffer(),
            127 - 63,
            "DMA {dma}: freier Platz nach 63 Bytes"
        );
        // Das 64. Byte löst den automatischen Flush aus.
        p.fs.write_byte(&mut p.rust, 63);
        unsafe { p.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(63) };
        p.complete("64. Byte");
        p.compare_state("64. Byte");
        // 30 Bytes puffer: flush_async(false) schreibt nicht, flush_async(true) schon.
        for i in 0..30u8 {
            p.fs.write_byte(&mut p.rust, 100 + i);
            unsafe { p.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(100 + i) };
        }
        p.complete("30 Bytes");
        let rust = p.fs.flush_async(&mut p.rust, false);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(false) };
        assert_eq!(rust, c, "DMA {dma}: flush_async(false) unter der Schwelle");
        assert!(
            !rust,
            "DMA {dma}: ohne force wird unter 64 Bytes nicht geschrieben"
        );
        p.complete("flush_async false");
        let rust = p.fs.flush_async(&mut p.rust, true);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(true) };
        assert_eq!(rust, c, "DMA {dma}: flush_async(true) unter der Schwelle");
        p.complete("flush_async true");
        p.compare_state("flush_async true");
        assert!(p.rust.chip.same_mem(&p.c.sim.chip), "DMA {dma}: Speicher");
    }
}

#[test]
fn ring_buffer_tail_wrap() {
    // Ringpuffer mit bufferTail am oberen Rand (io/flashfs.c:265): beim Vorlegen läuft
    // der Schwanz über das Pufferende hinaus und bricht bei 128 um – genau an der
    // Grenze und darüber hinaus. Gegen C an demselben Baustein.
    for dma in [false, true] {
        let mut p = new_pair(&nor(), dma, identify_nor);
        let mut rng = Rng::new(31);
        let data: Vec<u8> = (0..300).map(|_| rng.next_u32() as u8).collect();
        // 120 Bytes schreiben und synchron flushen: bufferTail steht bei 120.
        p.fs.write(&mut p.rust, &data[..120], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data.as_ptr(),
                120,
                false,
            )
        };
        p.complete("120 Bytes");
        flush_all(&mut p);
        p.compare_state("120 geflusht");

        // 8 Bytes: bufferHead umbricht auf 0, bufferTail steht noch bei 120. Der
        // Force-Flush legt 8 Bytes ab Position 120 vor; bufferTail läuft genau auf
        // 128 und bricht auf 0 um.
        p.fs.write(&mut p.rust, &data[120..128], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data[120..].as_ptr(),
                8,
                false,
            )
        };
        p.complete("8 Bytes");
        let rust = p.fs.flush_async(&mut p.rust, true);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(true) };
        assert_eq!(rust, c, "DMA {dma}: Flush an der Puffergrenze");
        p.complete("Flush an der Grenze");
        p.compare_state("Tail genau auf 128");

        // Nochmal 120 Bytes, bis bufferTail wieder bei 120 steht ...
        p.fs.write(&mut p.rust, &data[128..248], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data[128..].as_ptr(),
                120,
                false,
            )
        };
        p.complete("120 Bytes");
        flush_all(&mut p);
        p.compare_state("wieder 120");

        // ... und 20 Bytes darüber: bufferTail läuft über 128 hinaus (120+20=140 -> 12).
        p.fs.write(&mut p.rust, &data[248..268], false);
        unsafe {
            p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                data[248..].as_ptr(),
                20,
                false,
            )
        };
        p.complete("20 Bytes");
        let rust = p.fs.flush_async(&mut p.rust, true);
        let c = unsafe { p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(true) };
        assert_eq!(rust, c, "DMA {dma}: Flush über die Puffergrenze");
        p.complete("Flush über der Grenze");
        p.compare_state("Tail über 128 hinaus");
        assert!(p.rust.chip.same_mem(&p.c.sim.chip), "DMA {dma}: Speicher");
    }
}

#[test]
fn erase_all_geometry_gates() {
    // Grenzwerte der Bedingungen in flashfsEraseCompletely (io/flashfs.c:170-174):
    // welcher Löschbefehl geht bei degenerierter Geometrie hinaus?
    let mut bus = SimSpi::new(nor(), false);

    // Baustein ohne Sektoren und ohne nutzbare Sektoren: kein Löschbefehl.
    let chip = StubChip::new(FlashType::Nor, 0, 4096, 256, 0);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 0);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "ohne Sektoren kein Chip-Erase"
    );
    assert!(
        fs.chip().erase_sector_calls.is_empty(),
        "ohne Sektoren kein Sektor-Erase"
    );
    assert_eq!(
        fs.erase_async(&mut bus),
        EraseLed::Unchanged,
        "ohne Sektoren bleibt alles idle"
    );

    // Baustein ohne Sektoren, aber ein nutzbarer Sektor (degeneriert): `sectors > 0`
    // muss den Löschbefehl weiterhin unterdrücken.
    let chip = StubChip::new(FlashType::Nor, 0, 4096, 256, 1);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 4096);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "sectors == 0 unterdrückt das Chip-Erase"
    );
    assert!(
        fs.chip().erase_sector_calls.is_empty(),
        "sectors == 0 unterdrückt das Sektor-Erase"
    );
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Unchanged);

    // Partition der Grösse 0 bei vorhandenen Sektoren (usable == 0): kein Löschbefehl.
    let chip = StubChip::new(FlashType::Nor, 4, 4096, 256, 0);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 0);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "size == 0 unterdrückt das Chip-Erase"
    );
    assert!(
        fs.chip().erase_sector_calls.is_empty(),
        "size == 0 unterdrückt das Sektor-Erase"
    );
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Unchanged);

    // Partition der Grösse 0 durch Sektorgrösse 0: auch bei usable == sectors kein
    // Chip-Erase.
    let chip = StubChip::new(FlashType::Nor, 4, 0, 256, 4);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 0);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "size == 0 unterdrückt auch bei usable == sectors"
    );
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Unchanged);

    // NOR mit usable_sectors < sectors: sektorweise, nicht auf einmal.
    let chip = StubChip::new(FlashType::Nor, 4, 4096, 256, 2);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 8192);
    fs.erase_all(&mut bus);
    assert_eq!(
        fs.chip().erase_all_calls,
        0,
        "nur ein Teil des NOR: kein Chip-Erase"
    );
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Toggle);
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Toggle);
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Off);
    assert_eq!(fs.erase_async(&mut bus), EraseLed::Unchanged);
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0, 4096],
        "beide nutzbaren Sektoren werden gelöscht"
    );

    // NAND mit usable == sectors: trotzdem sektorweise (kein NOR).
    let chip = StubChip::new(FlashType::Nand, 4, 4096, 256, 4);
    let mut fs = FlashFs::new(chip, &mut bus);
    fs.erase_all(&mut bus);
    assert_eq!(fs.chip().erase_all_calls, 0, "NAND löscht nie auf einmal");
    let leds: Vec<_> = (0..6).map(|_| fs.erase_async(&mut bus)).collect();
    assert_eq!(
        leds,
        [
            EraseLed::Toggle,
            EraseLed::Toggle,
            EraseLed::Toggle,
            EraseLed::Toggle,
            EraseLed::Off,
            EraseLed::Unchanged
        ],
        "LED-Folge über alle nutzbaren Sektoren"
    );
    assert_eq!(fs.chip().erase_sector_calls, [0, 4096, 8192, 12288]);
}

#[test]
fn erase_range_sector_size_boundary() {
    // Grenze der Bedingung in flashfsEraseRange (io/flashfs.c:199): Sektorgrösse 0
    // bricht ab, Sektorgrösse 1 löscht byteweise.
    let mut bus = SimSpi::new(nor(), false);

    let chip = StubChip::new(FlashType::Nor, 4, 1, 1, 4);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 4);
    fs.erase_range(&mut bus, 0, 1);
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0],
        "ein Byte löscht Sektor 0"
    );
    fs.erase_range(&mut bus, 1, 2);
    assert_eq!(fs.chip().erase_sector_calls, [0, 1]);
    fs.erase_range(&mut bus, 0, 3);
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0, 1, 0, 1, 2],
        "das Ende wird aufgerundet"
    );
    fs.erase_range(&mut bus, 2, 2);
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0, 1, 0, 1, 2],
        "leerer Bereich löscht nichts"
    );
    fs.erase_range(&mut bus, 3, 10);
    assert_eq!(
        fs.chip().erase_sector_calls,
        [0, 1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
    );

    // Sektorgrösse 0: kein Löschen, kein Absturz (Division durch 0).
    let chip = StubChip::new(FlashType::Nor, 4, 0, 256, 4);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 0);
    fs.erase_range(&mut bus, 0, 100);
    assert!(
        fs.chip().erase_sector_calls.is_empty(),
        "Sektorgrösse 0 löscht nichts"
    );
    fs.erase_range(&mut bus, 5, 7);
    assert!(fs.chip().erase_sector_calls.is_empty());
}

#[test]
fn write_possible_after_empty_page() {
    // Erreicht limit_to_page einen Raum von 0 (hier: FRAM mit tail_address hinter dem
    // Speicher, aber vor dem Dateisystemende), schreibt write_buffers nichts und löst
    // die Verriegelung (data_written). Danach muss das nächste Schreiben wieder
    // möglich sein; die liegen gebliebenen Daten werden später mit vorgelegt.
    let mut bus = SimSpi::new(nor(), false);
    // FRAM: 2 Sektoren à 1 KiB Speicher (total_size 2048), aber 4 nutzbare Sektoren
    // (Dateisystemgrösse 4096) – degeneriert, aber vom Vertrag gedeckt.
    let chip = StubChip::new(FlashType::Fram, 2, 1024, 1, 4);
    let mut fs = FlashFs::new(chip, &mut bus);
    assert_eq!(fs.size(), 4096);

    // Normal schreiben vor dem Speicherende.
    let a: Vec<u8> = (0..100u32).map(|i| (i * 3 + 7) as u8).collect();
    fs.seek_abs(&mut bus, 100);
    fs.write(&mut bus, &a, false);
    fs.flush_sync(&mut bus);
    let mut back = vec![0u8; 100];
    assert_eq!(fs.read_abs(&mut bus, 100, &mut back), 100);
    assert_eq!(back, a, "Schreiben vor dem Speicherende");

    // Hinter dem Speicherende (ab total_size 2048, vor size 4096) nimmt limit_to_page
    // nichts an: die Daten bleiben im Puffer.
    let b: Vec<u8> = (0..60u32).map(|i| (i * 11 + 3) as u8).collect();
    fs.seek_abs(&mut bus, 3000);
    fs.write(&mut bus, &b, false);
    fs.flush_sync(&mut bus);
    assert_eq!(fs.offset(), 3000 + 60, "Daten bleiben im Puffer");
    assert_eq!(fs.free_space_in_buffer(), 127 - 60);

    // Zurück vor das Speicherende: das nächste Schreiben muss möglich sein.
    let c: Vec<u8> = (0..60u32).map(|i| (i * 13 + 5) as u8).collect();
    fs.seek_abs(&mut bus, 500);
    fs.write(&mut bus, &c, false);
    fs.flush_sync(&mut bus);
    let mut back = vec![0u8; 120];
    assert_eq!(fs.read_abs(&mut bus, 500, &mut back), 120);
    let mut expected = b.clone();
    expected.extend_from_slice(&c);
    assert_eq!(back, expected, "liegen gebliebene und neue Daten kommen an");
}

#[test]
fn rejected_program_flush_async() {
    // Vertrag aus flashfsWriteBuffers (io/flashfs.c:306): Nimmt der Baustein nichts an,
    // bleibt der Puffer dirty und flush_async meldet false; der nächste Versuch legt
    // wieder vor.
    let mut bus = SimSpi::new(nor(), false);
    let mut chip = StubChip::new(FlashType::Nor, 4, 4096, 256, 4);
    chip.reject_programs = 1;
    let mut fs = FlashFs::new(chip, &mut bus);
    let data: Vec<u8> = (0..63u32).map(|i| (i * 5 + 1) as u8).collect();
    for &b in &data {
        fs.write_byte(&mut bus, b);
    }
    assert_eq!(fs.free_space_in_buffer(), 127 - 63);
    // Erzwungener Flush wird abgelehnt: Daten bleiben, Rückgabe false.
    assert!(
        !fs.flush_async(&mut bus, true),
        "abgelehnt: Puffer nicht leer"
    );
    assert_eq!(
        fs.free_space_in_buffer(),
        127 - 63,
        "Daten bleiben im Puffer"
    );
    assert_eq!(fs.offset(), 63);
    // Nächster Versuch legt wieder vor und schreibt.
    assert!(fs.flush_async(&mut bus, true), "zweiter Versuch schreibt");
    assert_eq!(fs.free_space_in_buffer(), 127);
    assert_eq!(fs.offset(), 63);
    let mut back = vec![0u8; 63];
    assert_eq!(fs.read_abs(&mut bus, 0, &mut back), 63);
    assert_eq!(back, data, "trotz Ablehnung kommen alle Bytes an");
}

#[test]
fn auto_flush_while_chip_busy() {
    // Der automatische Flush in write_byte legt asynchron wie in C nur vor, wenn der
    // Baustein bereit ist; ist er beschäftigt, bleiben die Daten im Puffer.
    let mut bus = SimSpi::new(nor(), false);
    let mut chip = StubChip::new(FlashType::Nor, 4, 4096, 256, 4);
    chip.busy_once = true;
    let mut fs = FlashFs::new(chip, &mut bus);
    let data: Vec<u8> = (0..64u32).map(|i| (i * 7 + 1) as u8).collect();
    for &b in &data {
        fs.write_byte(&mut bus, b);
    }
    // Der Auto-Flush bei 64 Bytes traf auf einen beschäftigten Baustein.
    assert_eq!(
        fs.free_space_in_buffer(),
        127 - 64,
        "beschäftigt: Daten bleiben im Puffer"
    );
    assert_eq!(fs.offset(), 64);
    // Jetzt bereit: der Flush legt vor.
    assert!(fs.flush_async(&mut bus, true));
    assert_eq!(fs.free_space_in_buffer(), 127);
    let mut back = vec![0u8; 64];
    assert_eq!(fs.read_abs(&mut bus, 0, &mut back), 64);
    assert_eq!(back, data);
}

/// Nur `write_byte`, `write` oder `flush_async`, nie `poll`: Das Ende des DMA-Vorgangs muss trotzdem ankommen, sonst
/// steht der Flugschreiber nach der ersten Vorlage still. In C bringt es der Interrupt.
#[test]
fn dma_completion_is_noticed_by_every_writer() {
    for way in 0..3 {
        let mut p = new_pair(&nor(), true, identify_nor);
        for n in 0..3000u32 {
            let byte = [(n % 251) as u8];
            // SAFETY: Signaturen aus io/flashfs.h
            unsafe {
                if way == 0 {
                    p.fs.write_byte(&mut p.rust, byte[0]);
                    p.c.call::<extern "C" fn(u8)>("flashfsWriteByte")(byte[0]);
                } else {
                    p.fs.write(&mut p.rust, &byte, false);
                    p.c.call::<extern "C" fn(*const u8, u32, bool)>("flashfsWrite")(
                        byte.as_ptr(),
                        1,
                        false,
                    );
                }
                if way == 2 {
                    let rust = p.fs.flush_async(&mut p.rust, false);
                    let c = p.c.call::<extern "C" fn(bool) -> bool>("flashfsFlushAsync")(false);
                    assert_eq!(rust, c);
                }
            }
            // Der Bus wird fertig, niemand ruft `poll`
            p.rust.complete();
            p.c.complete();
            p.idle(100);
        }
        assert!(p.fs.offset() == 3000, "Weg {way}: {}", p.fs.offset());
        flush_all(&mut p);
        p.compare_state("nach dem Schreiben");
        assert!(p.rust.chip.same_mem(&p.c.sim.chip), "Weg {way}: Speicher");
    }
}
