// SPDX-License-Identifier: GPL-3.0-or-later
// T-1814: Echter Flash-Chip als Datenspeicher — `LogFlash` über einem
// Chip im RAM (Vorbild: crates/bf-drivers/tests/flashfs.rs: Bits lassen
// sich nur löschen, Schreiben läuft im Hintergrund, Löschen braucht
// mehrere Abfragen), dazu die Befehle über `Port::process`.

use bf_core::app::App;
use bf_core::dataflash::DataFlash;
use bf_core::log_flash::LogFlash;
use bf_core::port::{Port, Serial, SysRequest};
use bf_drivers::flash::detect::{detect, Flash};
use bf_drivers::flash::{FlashChip, FlashType, Geometry as ChipGeometry};
use bf_hal_api::spi::SpiDevice;
use bf_oracle_fc::spi::{CSpi, Chip, NandChip, NorChip, SimSpi};
use std::collections::VecDeque;

/// NOR-Flash, klein gehalten (W25Q80: 16 Sektoren zu 64 KiB)
fn nor() -> NorChip {
    NorChip::new(0xEF4014, 16, 256)
}

/// NAND-Flash (W25N01GV)
fn nand() -> NandChip {
    NandChip::new(&[0, 0xEF, 0xAA, 0x21])
}

/// Baut den Datenspeicher über einem Chip im RAM; `setup` darf den Rohbus
/// vorbelegen, bevor `detect` den Baustein sucht und einrichtet.
fn log_with<C: Chip>(
    chip: C,
    dma: bool,
    setup: impl FnOnce(&mut SimSpi<C>),
) -> LogFlash<Flash, SimSpi<C>> {
    let mut bus = SimSpi::new(chip, dma);
    setup(&mut bus);
    let flash = detect(&mut bus).expect("bekannter Baustein");
    LogFlash::new(flash, bus)
}

/// Beschreibt ein Byte über den Rohbus (WRITE ENABLE + PAGE PROGRAM mit
/// 3-Byte-Adresse, wie der NOR-Treiber); die Programmierzeit lässt
/// `delay_us` verstreichen, damit der nächste Befehl nicht im Beschäftigt
/// des Bausteins untergeht.
fn program_byte(bus: &mut SimSpi<NorChip>, address: u32, byte: u8) {
    bus.transfer(&[&[0x06]], &mut []);
    let cmd = [
        0x02,
        (address >> 16) as u8,
        (address >> 8) as u8,
        address as u8,
        byte,
    ];
    bus.transfer(&[&cmd], &mut []);
    bus.delay_us(1000);
}

/// Leerer, halb voller und voller Chip: `offset`, `size`, `sectors` und
/// `ready` direkt nach `new` (C: `flashfsInit` mit
/// `flashfsIdentifyStartOfFreeSpace`).
#[test]
fn state_after_new_empty_half_full_and_full() {
    // Leerer Chip: alles 0xFF, der freie Raum beginnt bei 0.
    let mut log = log_with(nor(), true, |_| {});
    assert!(log.supported());
    assert!(log.ready());
    assert_eq!(log.sectors(), 16);
    assert_eq!(log.size(), 16 * 65536);
    assert_eq!(log.offset(), 0);
    let g = log.geometry().expect("Geometrie");
    assert_eq!(g.type_name, "NOR");
    assert_eq!(g.sectors, 16);
    assert_eq!(g.sector_size, 65536);
    assert_eq!(g.pages_per_sector, 256);
    assert_eq!(g.page_size, 256);
    assert_eq!(g.total_size, 16 * 65536);
    assert_eq!(g.jedec_id, 0x00EF_4014);
    assert_eq!(log.partition(0), Some(("FLASHFS  ", 0, 15)));
    assert_eq!(log.partition(1), None);

    // Halb voller Chip: die ersten 256 Blöcke zu 2048 Byte tragen je ein
    // Byte, der freie Raum beginnt darum bei Block 256.
    let mut log = log_with(nor(), true, |bus| {
        for block in 0..256u32 {
            program_byte(bus, block * 2048, 0x5A);
        }
    });
    assert!(log.ready());
    assert_eq!(log.sectors(), 16);
    assert_eq!(log.size(), 16 * 65536);
    assert_eq!(log.offset(), 256 * 2048);

    // Voller Chip: kein freier Block, der freie Raum beginnt hinter dem
    // Volume (C: `flashfsIdentifyStartOfFreeSpace` liefert die Grösse).
    let mut log = log_with(nor(), true, |bus| {
        for block in 0..512u32 {
            program_byte(bus, block * 2048, 0x5A);
        }
    });
    assert!(log.ready());
    assert_eq!(log.sectors(), 16);
    assert_eq!(log.size(), 16 * 65536);
    assert_eq!(log.offset(), log.size());
}

/// Schreiben über eine Seitengrenze, zurücklesen; Lesen über das Ende
/// hinaus (C: `flashfsWrite` mit `flashfsFlushSync`, `flashfsReadAbs`).
#[test]
fn write_across_page_boundary_and_read_beyond_end() {
    let mut log = log_with(nor(), true, |_| {});
    // 20 Byte ab 250 kreuzen die Seitengrenze bei 256; der Treiber teilt
    // das Schreiben an der Grenze (C: `flashPageProgramContinue`).
    let data: Vec<u8> = (0..20u8).map(|i| 0xA0 + i).collect();
    log.write(250, &data);
    let mut buf = [0u8; 32];
    assert_eq!(log.read(250, &mut buf[..20]), 20);
    assert_eq!(&buf[..20], data.as_slice());

    // Lesen über das Ende hinaus liefert nur den Rest oder 0.
    let size = log.size();
    assert_eq!(log.read(size - 4, &mut buf[..16]), 4);
    assert!(buf[..4].iter().all(|&b| b == 0xFF));
    assert_eq!(log.read(size, &mut buf), 0);
    assert_eq!(log.read(size + 100, &mut buf), 0);
}

/// `erase_all`, dann `erase_step`, bis `ready`: Speicher ist 0xFF,
/// `offset` 0 (C: `flashfsEraseCompletely` mit `flashfsEraseAsync`).
#[test]
fn erase_all_then_steps_until_ready() {
    let mut log = log_with(nor(), true, |_| {});
    log.write(0, b"hallo");
    let mut buf = [0u8; 8];
    assert_eq!(log.read(0, &mut buf), 8);
    assert_eq!(&buf[..5], b"hallo");

    log.erase_all();
    let mut steps = 0u32;
    while !log.ready() {
        log.erase_step();
        // Wie die Warteschleife in C (`delay(100)`) lässt der Aufrufer
        // zwischen den Schritten Zeit verstreichen.
        log.fs().1.delay_ms(1);
        steps += 1;
        assert!(steps < 1000, "Löschen endet nicht");
    }
    assert!(steps > 0, "Löschen brauchte keinen Schritt");

    assert_eq!(log.offset(), 0);
    let mut buf = [0u8; 32];
    assert_eq!(log.read(0, &mut buf), 32);
    assert!(buf.iter().all(|&b| b == 0xFF), "Anfang nicht gelöscht");
    let last = log.size() - 32;
    assert_eq!(log.read(last, &mut buf), 32);
    assert!(buf.iter().all(|&b| b == 0xFF), "Ende nicht gelöscht");
}

/// `verify` mit gutem Chip: `true`, Inhalt der ersten und letzten Zeile
/// genau (C: `flashfsVerifyEntireFlash`).
#[test]
fn verify_good_chip() {
    // Die Programmierzeit des Bausteins steht auf 0, damit das Verify
    // über das ganze Volume nicht je Zeile hunderte Statusabfragen
    // kostet; das Schreiben im Hintergrund bleibt über DMA erhalten.
    let mut chip = nor();
    chip.program_us = 0;
    let mut log = log_with(chip, true, |_| {});
    assert!(log.verify(), "Verify mit gutem Chip");

    let mut buf = [0u8; 32];
    assert_eq!(log.read(0, &mut buf), 32);
    assert_eq!(&buf, b"00000000 >> **0123456789ABCDEF**");
    let last = log.size() - 32;
    assert_eq!(log.read(last, &mut buf), 32);
    assert_eq!(&buf, b"000fffe0 >> **0123456789ABCDEF**");

    // C setzt vor dem Zurücklesen mit flashfsSeekAbs(0) den Schwanz auf 0
    // (flashfs.c:734); flashfsReadAbs bewegt ihn nicht (flashfs.c:573),
    // also ist nach dem Verify nichts belegt.
    assert_eq!(log.offset(), 0, "Offset nach Verify");
}

/// NOR-Baustein mit einem festsitzenden Bit: das Bit an `address` liest
/// sich immer als 0, auch nach dem Löschen (wie ein defekter Baustein).
struct StuckBit<C: Chip> {
    inner: C,
    address: u64,
    mask: u8,
}

impl<C: Chip> Chip for StuckBit<C> {
    fn exchange(&mut self, now_us: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = self.inner.exchange(now_us, tx);
        // READ (0x03) mit 3-Byte-Adresse (W25Q80): die Daten folgen ab Byte 4.
        if tx.first() == Some(&0x03) && tx.len() > 4 {
            let base = tx[1..4].iter().fold(0u64, |a, &b| a << 8 | u64::from(b));
            let len = (tx.len() - 4) as u64;
            if base <= self.address && self.address < base + len {
                let at = 4 + (self.address - base) as usize;
                if let Some(byte) = rx.get_mut(at) {
                    *byte &= !self.mask;
                }
            }
        }
        rx
    }
}

/// `verify` mit einem festsitzenden Bit: `false`.
#[test]
fn verify_with_stuck_bit_fails() {
    // Bit 0 an Adresse 15: in der ersten Zeile steht dort '1' (0x31),
    // zurückgelesen wird 0x30.
    let mut inner = nor();
    inner.program_us = 0;
    let chip = StuckBit {
        inner,
        address: 15,
        mask: 0x01,
    };
    let mut log = log_with(chip, true, |_| {});
    assert!(!log.verify(), "Verify mit festsitzendem Bit");
}

/// `verify` mit einem Chip, der nie fertig löscht: `false` und kein
/// Hänger (C wartet dort ohne Ende, flashfs.c:711).
#[test]
fn verify_with_chip_that_never_finishes_erasing() {
    let mut log = log_with(nand(), true, |_| {});
    // Der Baustein antwortet nie «fertig» (wie ein defekter Baustein).
    log.fs().1.chip.stuck = true;
    assert!(!log.verify(), "Verify mit nie fertig löschendem Chip");
}

/// Chip mit weniger nutzbaren als vorhandenen Sektoren (NAND mit Reserve
/// für defekte Blöcke): Partition, Sektoren und Grösse umfassen nur die
/// nutzbaren Sektoren, die Geometrie meldet alle.
#[test]
fn nand_with_fewer_usable_than_present_sectors() {
    let mut log = log_with(nand(), true, |_| {});
    assert!(log.supported());
    assert!(log.ready());

    let g = log.geometry().expect("Geometrie");
    assert_eq!(g.type_name, "NAND");
    assert_eq!(g.sectors, 1024);
    assert_eq!(g.sector_size, 64 * 2048);
    assert_eq!(g.pages_per_sector, 64);
    assert_eq!(g.page_size, 2048);
    assert_eq!(g.total_size, 1024 * 64 * 2048);
    assert_eq!(g.jedec_id, 0x00EF_AA21);

    // 1024 Sektoren vorhanden, 21 davon Reserve: 1003 nutzbar, letzter
    // Sektor inklusiv.
    assert_eq!(log.partition(0), Some(("FLASHFS  ", 0, 1002)));
    assert_eq!(log.partition(1), None);
    assert_eq!(log.sectors(), 1003);
    assert_eq!(log.size(), 1003 * 64 * 2048);

    // Bei NAND endet ein Lesen an der Seitengrenze; die Aufrufer lesen
    // weiter (C: `w25n_readBytes`).
    let mut buf = [0u8; 16];
    assert_eq!(log.read(2048 - 4, &mut buf), 4);
    assert_eq!(log.read(0, &mut buf), 16);
    assert!(buf.iter().all(|&b| b == 0xFF));
}

/// Serielle Schnittstelle im RAM (Vorbild: tests/dataflash.rs).
struct MockSerial {
    input: VecDeque<u8>,
    output: Vec<u8>,
}

impl MockSerial {
    fn new() -> Self {
        Self {
            input: VecDeque::new(),
            output: Vec::new(),
        }
    }

    fn feed(&mut self, data: &[u8]) {
        self.input.extend(data.iter().copied());
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
}

impl Serial for MockSerial {
    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn available(&self) -> usize {
        self.input.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.output.extend_from_slice(data);
        data.len()
    }

    fn write_all(&mut self, data: &[u8]) {
        self.output.extend_from_slice(data);
    }

    fn tx_free(&self) -> usize {
        4096
    }

    fn is_drained(&self) -> bool {
        true
    }

    fn is_connected(&self) -> bool {
        true
    }
}

/// Zeile in der interaktiven CLI ausführen, Ausgabe als Text.
fn run_line(
    io: &mut MockSerial,
    port: &mut Port,
    app: &mut App,
    now_ms: u32,
    line: &str,
) -> String {
    io.feed(line.as_bytes());
    io.feed(b"\n");
    port.process(io, app, now_ms);
    String::from_utf8_lossy(&io.take_output()).into_owned()
}

/// `flash_info`, `flash_write 0 hallo`, `flash_read 0 5` und `flash_erase`
/// als Befehle über `Port::process` mit diesem Speicher.
#[test]
fn cli_commands_over_port_with_real_chip() {
    // Programmier- und Löschzeit 0, damit die Befehle über den Port nicht
    // auf die Bausteinzeit warten müssen; das Schreiben im Hintergrund
    // bleibt über DMA erhalten.
    let mut chip = nor();
    chip.program_us = 0;
    chip.erase_us = 0;
    let log = log_with(chip, true, |_| {});
    let mut app = App::new();
    let df: &'static mut dyn DataFlash = Box::leak(Box::new(log));
    app.data_flash = Some(df);

    let mut port = Port::new();
    let mut io = MockSerial::new();
    // Interaktive CLI öffnen (`#`, erst nach 100 ms).
    io.feed(b"#");
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert_eq!(port.process(&mut io, &mut app, 100), SysRequest::None);
    io.take_output();

    let text = run_line(&mut io, &mut port, &mut app, 200, "flash_info");
    assert!(text.contains("Flash type=NOR"), "{text:?}");
    assert!(text.contains("sectors=16"), "{text:?}");
    assert!(text.contains("sectorSize=65536"), "{text:?}");
    assert!(text.contains("totalSize=1048576"), "{text:?}");
    assert!(text.contains("JEDEC ID=0x00ef4014"), "{text:?}");
    assert!(text.contains("0: FLASHFS   0 15"), "{text:?}");
    assert!(
        text.contains("FlashFS size=1048576, usedSize=0"),
        "{text:?}"
    );

    let text = run_line(&mut io, &mut port, &mut app, 300, "flash_write 0 hallo");
    assert!(text.contains("Wrote 5 bytes at 0."), "{text:?}");

    let text = run_line(&mut io, &mut port, &mut app, 400, "flash_read 0 5");
    assert!(
        text.contains("Reading 5 bytes at 0:\r\nhallo\r\n"),
        "{text:?}"
    );

    // `flash_erase`: das Löschen läuft über weitere Aufrufe von `process`.
    let text = run_line(&mut io, &mut port, &mut app, 500, "flash_erase");
    assert!(text.contains("Erasing, please wait ..."), "{text:?}");

    let mut done = false;
    let mut now = 600u32;
    for _ in 0..10 {
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
        now += 100;
        let text = String::from_utf8_lossy(&io.take_output()).into_owned();
        if text.contains("Done.") {
            done = true;
            break;
        }
    }
    assert!(done, "flash_erase endet nicht");

    // Danach ist der Speicher gelöscht.
    let df = app.data_flash.as_deref_mut().expect("Speicher");
    let mut buf = [0u8; 8];
    assert_eq!(df.read(0, &mut buf), 8);
    assert!(
        buf.iter().all(|&b| b == 0xFF),
        "nach flash_erase nicht 0xFF"
    );
}

/// Baustein mit frei wählbarer Geometrie für die Grenzwerte von
/// `geometry` und `partition`; die Busaufrufe bleiben ohne Wirkung,
/// Lesen liefert gelöschtes (0xFF) Speicherbild.
struct MockChip {
    geometry: ChipGeometry,
    usable: u16,
}

impl FlashChip for MockChip {
    fn geometry(&self) -> &ChipGeometry {
        &self.geometry
    }
    fn usable_sectors(&self) -> u16 {
        self.usable
    }
    fn configure<B: SpiDevice>(&mut self, _bus: &mut B) {}
    fn is_ready<B: SpiDevice>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn wait_ready<B: SpiDevice>(&mut self, _bus: &mut B) -> bool {
        true
    }
    fn erase_sector<B: SpiDevice>(&mut self, _bus: &mut B, _address: u32) {}
    fn erase_all<B: SpiDevice>(&mut self, _bus: &mut B) {}
    fn program<B: SpiDevice>(&mut self, _bus: &mut B, _address: u32, _parts: [&[u8]; 2]) -> u32 {
        0
    }
    fn written<B: SpiDevice>(&mut self, _bus: &mut B) -> Option<u32> {
        None
    }
    fn read<B: SpiDevice>(&mut self, _bus: &mut B, _address: u32, buf: &mut [u8]) -> usize {
        buf.fill(0xFF);
        buf.len()
    }
}

/// Datenspeicher über einem [`MockChip`]; der Bus bleibt unbenutzt.
fn mock_log(geometry: ChipGeometry, usable: u16) -> LogFlash<MockChip, SimSpi<NorChip>> {
    LogFlash::new(MockChip { geometry, usable }, SimSpi::new(nor(), false))
}

/// Grenzwert von `geometry`: `None` genau bei `total_size` 0
/// (C: `noFlashGeometry`, flash.c:631), knapp darüber noch eine Geometrie.
#[test]
fn geometry_boundary_total_size() {
    // total_size 0: kein Chip erkannt.
    let log = mock_log(ChipGeometry::default(), 0);
    assert_eq!(log.geometry(), None);
    assert!(!log.supported());

    // total_size 1: die Geometrie wird noch gemeldet.
    let small = ChipGeometry {
        sectors: 1,
        page_size: 1,
        sector_size: 1,
        total_size: 1,
        pages_per_sector: 1,
        flash_type: FlashType::Nor,
        jedec_id: 0x00EF_4014,
    };
    let log = mock_log(small, 1);
    let g = log.geometry().expect("Geometrie bei total_size 1");
    assert_eq!(g.total_size, 1);
    assert_eq!(g.type_name, "NOR");
    assert_eq!(g.sectors, 1);
    assert_eq!(g.jedec_id, 0x00EF_4014);

    // Typname wie flashTypeGetName (flash.c:644): auch FRAM.
    let fram = ChipGeometry {
        flash_type: FlashType::Fram,
        total_size: 32768,
        sector_size: 32768,
        pages_per_sector: 128,
        page_size: 256,
        ..small
    };
    let log = mock_log(fram, 1);
    assert_eq!(
        log.geometry().expect("Geometrie").type_name,
        "FRAM",
        "Typname wie flashTypeGetName"
    );
}

/// Grenzwerte von `partition` und `sectors`: die eine Partition
/// `"FLASHFS  "` umfasst genau die nutzbaren Sektoren ab 0, letzter
/// Sektor inklusiv (C: `flashPartitionSet`, flash.c:747).
#[test]
fn partition_boundary_usable_sectors() {
    let geometry = ChipGeometry {
        sectors: 4,
        page_size: 256,
        sector_size: 4096,
        total_size: 4 * 4096,
        pages_per_sector: 16,
        flash_type: FlashType::Nor,
        jedec_id: 0x00EF_4014,
    };

    // Kein nutzbarer Sektor: keine Partition, kein Speicher.
    let log = mock_log(geometry, 0);
    assert!(!log.supported());
    assert_eq!(log.sectors(), 0);
    assert_eq!(log.size(), 0);
    assert_eq!(log.partition(0), None);
    assert_eq!(log.partition(1), None);

    // Genau ein nutzbarer Sektor: Partition von Sektor 0 bis 0.
    let log = mock_log(geometry, 1);
    assert!(log.supported());
    assert_eq!(log.sectors(), 1);
    assert_eq!(log.size(), 4096);
    assert_eq!(log.partition(0), Some(("FLASHFS  ", 0, 0)));
    assert_eq!(log.partition(1), None);
}

/// Bus um einen simulierten NOR-Baustein, der die Uhr nur über
/// Wartezeiten weiterstellt und jeden `delay_ms`-Aufruf aufzeichnet.
/// So ist die Frist in `verify` genau messbar, ohne dass die SPI-Phasen
/// die Uhr mitziehen.
struct Probe {
    inner: SimSpi<NorChip>,
    /// Virtuelle Uhr in Millisekunden.
    ms: u64,
    /// Argumente aller `delay_ms`-Aufrufe.
    delays: Vec<u32>,
}

impl Probe {
    fn new(mut inner: SimSpi<NorChip>) -> Self {
        let ms = u64::from(inner.now_ms());
        Self {
            inner,
            ms,
            delays: Vec::new(),
        }
    }
}

impl SpiDevice for Probe {
    fn set_max_clock(&mut self, hz: u32) {
        self.inner.set_max_clock(hz);
    }
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) {
        self.inner.transfer(tx, rx);
    }
    fn start_write(&mut self, tx: &[&[u8]]) {
        self.inner.start_write(tx);
    }
    fn busy(&mut self) -> bool {
        self.inner.busy()
    }
    fn wait(&mut self) {
        self.inner.wait();
    }
    fn has_dma(&self) -> bool {
        self.inner.has_dma()
    }
    fn delay_us(&mut self, us: u32) {
        self.ms += u64::from(us / 1000);
        self.inner.delay_us(us);
    }
    fn delay_ms(&mut self, ms: u32) {
        self.delays.push(ms);
        self.ms += u64::from(ms);
        self.inner.delay_ms(ms);
    }
    fn now_ms(&mut self) -> u32 {
        self.ms as u32
    }
    fn now_us(&mut self) -> u32 {
        (self.ms * 1000) as u32
    }
}

/// `verify` mit einem Baustein, dessen Chip-Löschung nie endet: `false`
/// nach genau 400 s und kein Hänger. C wartet in
/// `flashfsVerifyEntireFlash` ohne Ende (`while (!flashfsIsReady())`,
/// flashfs.c:711); hier ist das Warten auf 400 s begrenzt.
#[test]
fn verify_erase_wait_bounded() {
    // Der Baustein ist sonst gesund; nur das Chip-Löschen dauert praktisch
    // unendlich, damit keine Treiber-Warteschleife auf die stehende Uhr
    // trifft (die Frist in `verify` ist die einzige Warteschleife hier).
    let mut chip = nor();
    chip.erase_us = 1_000_000_000_000;
    let mut bus = Probe::new(SimSpi::new(chip, true));
    let flash = detect(&mut bus).expect("bekannter Baustein");
    let mut log = LogFlash::new(flash, bus);
    // Erst die Wartezeiten innerhalb von `verify` zählen.
    log.fs().1.delays.clear();
    let start = log.fs().1.now_ms();

    assert!(!log.verify(), "Verify muss nach 400 s abbrechen");

    // 4000 Schritte zu je 100 ms, dann ist die Frist erreicht; kein
    // Schritt danach und keine andere Schrittweite.
    let probe = log.fs().1;
    assert_eq!(probe.delays.len(), 4000, "Zahl der Warteschritte");
    assert!(
        probe.delays.iter().all(|&ms| ms == 100),
        "Schrittweite der Warteschleife"
    );
    assert_eq!(probe.now_ms() - start, 400_000, "verstrichene Zeit");
}

/// `verify` Seite an Seite mit `flashfsVerifyEntireFlash` aus dem
/// C-Original (io/flashfs.c:705, im Shim mit USE_FLASH_TOOLS übersetzt):
/// Rückgabe, Speicherinhalt und Offset danach müssen übereinstimmen.
#[test]
fn verify_matches_c_original() {
    let mut chip = nor();
    chip.program_us = 0;
    let mut log = log_with(chip.clone(), true, |_| {});

    let mut c = CSpi::new(SimSpi::new(chip, true));
    assert!(c.flash_init(), "C erkennt den Baustein");
    // SAFETY: Signatur aus io/flashfs.h
    unsafe { c.call::<extern "C" fn()>("flashfsInit")() };

    let rust_ok = log.verify();
    // SAFETY: Signatur aus io/flashfs.h
    let c_ok = unsafe { c.call::<extern "C" fn() -> bool>("flashfsVerifyEntireFlash")() };
    assert!(rust_ok, "Verify mit gutem Chip (Rust)");
    assert!(c_ok, "Verify mit gutem Chip (C)");
    assert_eq!(rust_ok, c_ok);

    // Gleicher Speicherinhalt: beide beschreiben das ganze Volume mit
    // `%08x >> **0123456789ABCDEF**` je 32 Byte (flashfs.c:725).
    assert!(
        log.fs().1.chip.mem == c.sim.chip.mem,
        "Speicherinhalt nach Verify weicht vom C-Original ab"
    );

    // C setzt vor dem Zurücklesen den Schwanz mit flashfsSeekAbs(0) auf 0
    // (flashfs.c:734) und flashfsReadAbs bewegt ihn nicht (flashfs.c:573);
    // flashfsGetOffset ist danach 0 (flashfs.c:387). Das gilt auch für
    // Rust — eine Zeile über das Volume-Ende hinaus oder ein Seek auf 1
    // würden den Offset verändern.
    // SAFETY: Signatur aus io/flashfs.h
    let c_offset = unsafe { c.call::<extern "C" fn() -> u32>("flashfsGetOffset")() };
    assert_eq!(c_offset, 0, "Offset nach C-Verify");
    assert_eq!(log.offset(), c_offset, "Offset nach Rust-Verify");
}
