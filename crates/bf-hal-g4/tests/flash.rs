// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Host-Test für T-686: Seitenzahlen in beiden `DBANK`-Fällen, Doppelworte,
//! Fehler, Zeitgrenzen, Cache-Leeren und ein kompletter Speicher- und
//! Ladevorgang mit `bf_config::eeprom`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use bf_config::eeprom;
use bf_config::pg::Config;
use bf_hal_api::storage::Storage;
use bf_hal_g4::flash::{
    ConfigFlash, FlashError, FlashMemory, CONFIG_FLASH_SIZE, CONFIG_FLASH_START,
};
use bf_hal_g4::regs::{
    FLASH_ACR, FLASH_ACR_DCEN, FLASH_ACR_DCRST, FLASH_ACR_ICEN, FLASH_ACR_ICRST, FLASH_CR,
    FLASH_CR_BKER, FLASH_CR_LOCK, FLASH_CR_PER, FLASH_CR_PG, FLASH_CR_PNB, FLASH_CR_STRT,
    FLASH_KEYR, FLASH_OPTR, FLASH_OPTR_DBANK, FLASH_SR, FLASH_SR_BSY, FLASH_SR_EOP,
    FLASH_SR_ERRORS, FLASH_SR_WRPERR,
};
use common::{Model, Op, Regs, TestClock};

const KEY1: u32 = 0x4567_0123;
const KEY2: u32 = 0xCDEF_89AB;
/// Basis des Flash-Speichers; die Seitenzahl zählt ab hier.
const FLASH_BASE: u32 = 0x0800_0000;
/// OPERR (Bit 1), ein Fehlerbit aus `FLASH_SR_ERRORS` ohne `WRPERR`.
const OPERR: u32 = 1 << 1;

/// Was die Hardware im Hook tut und was der Test darüber wissen will. Geteilt
/// zwischen Hook (Registermodell) und `TestMemory` (Flash-Inhalt).
struct Sim {
    /// Polls, die `BSY` nach Löschen oder Programmieren noch meldet.
    busy_polls: u32,
    /// Rest-Polls; bei 0 erfolgt der Abschluss mit der nächsten Statusabfrage.
    busy: u32,
    /// Schattenwert von `FLASH_SR`: `Model::write` überschreibt das Register
    /// vor dem Hook, Write-1-to-Clear braucht den alten Wert.
    sr: u32,
    /// `true`, während ein Löschen läuft.
    erase_active: bool,
    /// Adresse und Länge der Seite, die beim Löschen gefüllt wird.
    erase_addr: u32,
    erase_len: usize,
    /// `BSY` wird nie gelöscht; das Warten läuft in die Zeitgrenze.
    stuck: bool,
    /// Löschen meldet Erfolg, füllt die Seite aber nicht.
    erase_skips_fill: bool,
    /// Anzahl der Abschlüsse bis zum injizierten Fehler; 0 = kein Fehler.
    error_in: u32,
    /// Flag, das beim injizierten Fehler gesetzt wird.
    error_flag: u32,
    /// Ob das Entsperren mit den Schlüsseln gelingt.
    unlock_ok: bool,
    /// Adressen der begonnenen Löschungen.
    erases: Vec<u32>,
    /// Programmierte Doppelworte (Adresse, niedrig, hoch).
    programs: Vec<(u32, u32, u32)>,
    /// Vom Hook gemeldete, noch nicht angewendete Löschungen (Adresse, Länge).
    pending_fills: Vec<(u32, usize)>,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            busy_polls: 1,
            busy: 0,
            sr: 0,
            erase_active: false,
            erase_addr: 0,
            erase_len: 0,
            stuck: false,
            erase_skips_fill: false,
            error_in: 0,
            error_flag: 0,
            unlock_ok: true,
            erases: Vec::new(),
            programs: Vec::new(),
            pending_fills: Vec::new(),
        }
    }
}

/// Operation starten: `BSY` setzen, Abschluss nach `busy_polls` Abfragen.
fn start_busy(regs: &mut Regs, sim: &mut Sim) {
    sim.busy = sim.busy_polls;
    if sim.busy == 0 {
        complete(regs, sim);
    } else {
        sim.sr |= FLASH_SR_BSY;
        regs.insert(FLASH_SR, sim.sr);
    }
}

/// Operation abgeschlossen: `BSY` löschen und `EOP` oder den injizierten
/// Fehler melden. Schlägt das Löschen fehl, wird die Seite nicht gefüllt.
fn complete(regs: &mut Regs, sim: &mut Sim) {
    let mut failed = false;
    if sim.error_in > 0 {
        sim.error_in -= 1;
        failed = sim.error_in == 0;
    }
    sim.sr &= !FLASH_SR_BSY;
    if failed {
        sim.sr |= sim.error_flag;
        sim.erase_active = false; // Seite bleibt unverändert.
    } else {
        sim.sr |= FLASH_SR_EOP;
        if sim.erase_active && !sim.erase_skips_fill {
            sim.pending_fills.push((sim.erase_addr, sim.erase_len));
        }
        sim.erase_active = false;
    }
    regs.insert(FLASH_SR, sim.sr);
}

/// Registermodell, das die Flash-Hardware spielt.
fn model_with(sim: Rc<RefCell<Sim>>) -> Model {
    Model::with_hook(move |regs, op| {
        let mut sim = sim.borrow_mut();
        match op {
            Op::Write(FLASH_SR, v) => {
                // Write-1-to-Clear wie die Hardware.
                sim.sr &= !v;
                regs.insert(FLASH_SR, sim.sr);
            }
            Op::Write(FLASH_KEYR, KEY2) if sim.unlock_ok => {
                // Entsperren gelingt: `LOCK` löschen.
                let cr = regs.get(&FLASH_CR).copied().unwrap_or(0);
                regs.insert(FLASH_CR, cr & !FLASH_CR_LOCK);
            }
            Op::Write(FLASH_CR, v) => {
                if v & FLASH_CR_STRT != 0 {
                    // `STRT` startet das Löschen; die Hardware löscht das Bit
                    // wieder. Die Seite steht in `PNB`.
                    if v & FLASH_CR_PER != 0 {
                        let page = (v & FLASH_CR_PNB) >> 3;
                        let optr = regs.get(&FLASH_OPTR).copied().unwrap_or(0);
                        let page_size = if optr & FLASH_OPTR_DBANK != 0 {
                            2048
                        } else {
                            4096
                        };
                        sim.erase_active = true;
                        sim.erase_addr = FLASH_BASE + page * page_size;
                        sim.erase_len = page_size as usize;
                        sim.erases.push(FLASH_BASE + page * page_size);
                        start_busy(regs, &mut sim);
                    }
                    regs.insert(FLASH_CR, v & !FLASH_CR_STRT);
                } else if v & FLASH_CR_PG != 0 {
                    // Programmieren gestartet: `PG` gesetzt.
                    sim.erase_active = false;
                    start_busy(regs, &mut sim);
                }
            }
            Op::Read(FLASH_SR) if !sim.stuck && sim.busy > 0 => {
                sim.busy -= 1;
                if sim.busy == 0 {
                    complete(regs, &mut sim);
                }
            }
            _ => {}
        }
    })
}

/// Registermodell im Reset-Zustand: `LOCK` gesetzt.
fn locked_model(sim: &Rc<RefCell<Sim>>) -> Model {
    let m = model_with(sim.clone());
    m.set(FLASH_CR, FLASH_CR_LOCK);
    m
}

/// Flash-Speicher mit 8192 Byte. Vom Hook gemeldete Löschungen werden hier
/// ausgeführt; eine Seite ausserhalb des Bereichs lässt den Test scheitern.
struct TestMemory {
    flash: Vec<u8>,
    sim: Rc<RefCell<Sim>>,
}

impl TestMemory {
    fn new(sim: Rc<RefCell<Sim>>) -> Self {
        Self::with_content(sim, vec![0xFF; CONFIG_FLASH_SIZE])
    }

    fn with_content(sim: Rc<RefCell<Sim>>, content: Vec<u8>) -> Self {
        assert_eq!(content.len(), CONFIG_FLASH_SIZE);
        Self {
            flash: content,
            sim,
        }
    }

    /// Alle vom Hook gemeldeten Löschungen ausführen.
    fn apply_fills(&mut self) {
        let fills = std::mem::take(&mut self.sim.borrow_mut().pending_fills);
        for (addr, len) in fills {
            let offset = addr
                .checked_sub(CONFIG_FLASH_START)
                .expect("Löschen unterhalb des Konfigurationsbereichs")
                as usize;
            assert!(
                offset + len <= CONFIG_FLASH_SIZE,
                "Löschen ausserhalb des Konfigurationsbereichs: {addr:#X}"
            );
            self.flash[offset..offset + len].fill(0xFF);
        }
    }
}

impl FlashMemory for TestMemory {
    fn bytes(&self) -> &[u8] {
        &self.flash
    }

    fn program(&mut self, addr: u32, low: u32, high: u32) {
        self.apply_fills();
        let offset = addr
            .checked_sub(CONFIG_FLASH_START)
            .expect("Schreiben unterhalb des Konfigurationsbereichs") as usize;
        assert!(
            offset + 8 <= CONFIG_FLASH_SIZE && offset.is_multiple_of(8),
            "Schreiben ausserhalb des Bereichs: {addr:#X}"
        );
        for (cell, byte) in self.flash[offset..offset + 4]
            .iter_mut()
            .zip(low.to_le_bytes())
        {
            *cell &= byte; // Programmieren kann nur Bits löschen.
        }
        for (cell, byte) in self.flash[offset + 4..offset + 8]
            .iter_mut()
            .zip(high.to_le_bytes())
        {
            *cell &= byte;
        }
        self.sim.borrow_mut().programs.push((addr, low, high));
    }
}

fn make_flash<'a>(
    sim: &Rc<RefCell<Sim>>,
    model: &'a Model,
) -> ConfigFlash<&'a Model, TestClock, TestMemory> {
    ConfigFlash::new(model, TestClock::default(), TestMemory::new(sim.clone()))
}

#[test]
fn seitennummern_beide_dbank_faelle() {
    // DBANK gesetzt: Seiten zu 2 KiB, Seiten 8 bis 11.
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(
        sim.borrow().erases,
        [0x0800_4000, 0x0800_4800, 0x0800_5000, 0x0800_5800]
    );

    // DBANK gelöscht: Seiten zu 4 KiB, Seiten 4 und 5.
    // C-FIX(F-027): C rechnet mit 2048 und würde Seite 8 (0x08008000,
    // Programmcode) löschen.
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(sim.borrow().erases, [0x0800_4000, 0x0800_5000]);
}

#[test]
fn adresspruefung_fuer_jeden_offset() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    for offset in 0..=(CONFIG_FLASH_SIZE + 8) {
        let result = flash.write_word(offset, 0xAABBCCDD);
        let expected = if !offset.is_multiple_of(4) {
            Err(FlashError::Unaligned)
        } else if offset
            .checked_add(4)
            .is_none_or(|end| end > CONFIG_FLASH_SIZE)
        {
            Err(FlashError::OutOfRange)
        } else {
            Ok(())
        };
        assert_eq!(result, expected, "offset {offset}");
    }
    // Überlauf bei der Bereichsprüfung.
    assert_eq!(
        flash.write_word(usize::MAX - 3, 1),
        Err(FlashError::OutOfRange)
    );
    assert_eq!(flash.finish(), Ok(()));

    // Nur gültige Offsets wurden programmiert, alle im Bereich
    // 0x08004000-0x08005FFF, ebenso die Löschungen.
    let sim = sim.borrow();
    assert_eq!(sim.programs.len(), CONFIG_FLASH_SIZE / 8);
    for (addr, _, _) in &sim.programs {
        assert!(
            *addr >= CONFIG_FLASH_START && *addr < CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32
        );
    }
    assert_eq!(
        sim.programs[0],
        (CONFIG_FLASH_START, 0xAABBCCDD, 0xAABBCCDD)
    );
    let last = CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32 - 8;
    assert_eq!(
        sim.programs[CONFIG_FLASH_SIZE / 8 - 1],
        (last, 0xAABBCCDD, 0xAABBCCDD)
    );
    assert_eq!(sim.erases.len(), 4);
    for addr in &sim.erases {
        assert!(
            *addr >= CONFIG_FLASH_START && *addr < CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32
        );
    }
    drop(sim);
    assert_eq!(flash.image()[0..4], 0xAABBCCDDu32.to_le_bytes());
    assert_eq!(
        flash.image()[CONFIG_FLASH_SIZE - 4..],
        0xAABBCCDDu32.to_le_bytes()
    );
}

#[test]
fn reihenfolge_begin_wort_finish() {
    let sim = Rc::new(RefCell::new(Sim {
        busy_polls: 0,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Ok(()));
    assert_eq!(flash.finish(), Ok(()));

    let reset = FLASH_ACR_ICRST | FLASH_ACR_DCRST;
    let mut expected = vec![
        (FLASH_KEYR, KEY1),
        (FLASH_KEYR, KEY2),
        (FLASH_SR, FLASH_SR_ERRORS | FLASH_SR_EOP),
    ];
    // Je Seite: PER | Seite << 3, dann STRT, dann PER | PNB löschen.
    for i in 0..4u32 {
        let page = 8 + i;
        expected.push((FLASH_CR, FLASH_CR_PER | (page << 3)));
        expected.push((FLASH_CR, FLASH_CR_PER | (page << 3) | FLASH_CR_STRT));
        expected.push((FLASH_CR, 0));
    }
    // Cache leeren am Ende von begin (ACR startet bei 0).
    expected.extend([
        (FLASH_ACR, 0),
        (FLASH_ACR, reset),
        (FLASH_ACR, 0),
        (FLASH_ACR, 0),
    ]);
    // Das Doppelwort: PG setzen und wieder löschen.
    expected.push((FLASH_CR, FLASH_CR_PG));
    expected.push((FLASH_CR, 0));
    // Cache leeren und Sperren in finish.
    expected.extend([
        (FLASH_ACR, 0),
        (FLASH_ACR, reset),
        (FLASH_ACR, 0),
        (FLASH_ACR, 0),
    ]);
    expected.push((FLASH_CR, FLASH_CR_LOCK));
    assert_eq!(model.writes(), expected);

    assert_eq!(
        sim.borrow().programs,
        [(CONFIG_FLASH_START, 0x12345678, 0x9ABCDEF0)]
    );
}

#[test]
fn doppelwort_sequenz_und_fehler() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    // Erstes Wort wird nur gemerkt.
    assert_eq!(flash.write_word(0, 0x11111111), Ok(()));
    assert!(sim.borrow().programs.is_empty());
    // Zweites Wort direkt darauf: Doppelwort.
    assert_eq!(flash.write_word(4, 0x22222222), Ok(()));
    assert_eq!(
        sim.borrow().programs,
        [(CONFIG_FLASH_START, 0x11111111, 0x22222222)]
    );
    // Ein zweites Wort an %8 == 0, während eines gemerkt ist: Sequence.
    assert_eq!(flash.write_word(8, 0x33333333), Ok(()));
    assert_eq!(flash.write_word(16, 0x44444444), Err(FlashError::Sequence));
    // Das gemerkte Wort bleibt; das zweite Wort muss direkt darauf folgen.
    assert_eq!(flash.write_word(20, 0x55555555), Err(FlashError::Sequence));
    assert_eq!(flash.write_word(12, 0x66666666), Ok(()));
    assert_eq!(
        sim.borrow().programs.last(),
        Some(&(CONFIG_FLASH_START + 8, 0x33333333, 0x66666666))
    );
    // Zweites Wort ohne gemerktes Wort: Sequence.
    assert_eq!(flash.write_word(20, 0x77777777), Err(FlashError::Sequence));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn ungerade_wortzahl_wird_bei_finish_ergaenzt() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Ok(()));
    assert_eq!(flash.write_word(8, 0xDEADBEEF), Ok(())); // gemerkt
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(
        sim.borrow().programs,
        [
            (CONFIG_FLASH_START, 0x12345678, 0x9ABCDEF0),
            (CONFIG_FLASH_START + 8, 0xDEADBEEF, 0),
        ]
    );
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn cache_wird_geleerrt_und_uebrige_bits_bleiben() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let acr0 = 0x0004_0704 | FLASH_ACR_ICEN | FLASH_ACR_DCEN;
    model.set(FLASH_ACR, acr0);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    let base = acr0 & !(FLASH_ACR_ICEN | FLASH_ACR_DCEN);
    let one = [
        (FLASH_ACR, base),
        (FLASH_ACR, base | FLASH_ACR_ICRST | FLASH_ACR_DCRST),
        (FLASH_ACR, base),
        (FLASH_ACR, acr0),
    ];
    let acr_writes: Vec<(u32, u32)> = model
        .writes()
        .into_iter()
        .filter(|(a, _)| *a == FLASH_ACR)
        .collect();
    let mut expected = one.to_vec();
    expected.extend_from_slice(&one);
    assert_eq!(acr_writes, expected);
}

#[test]
fn wrperr_beim_schreiben_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    {
        let mut sim = sim.borrow_mut();
        sim.error_in = 1;
        sim.error_flag = FLASH_SR_WRPERR;
    }
    assert_eq!(flash.write_word(0, 0x12345678), Ok(())); // gemerkt
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Err(FlashError::Protected));
    // PG ist auch nach dem Fehler gelöscht, die Fehlerbits sind gelöscht.
    assert_eq!(model.get(FLASH_CR) & FLASH_CR_PG, 0);
    assert_eq!(model.get(FLASH_SR) & FLASH_SR_WRPERR, 0);
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn anderer_fehler_beim_schreiben_ist_sequence() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    {
        let mut sim = sim.borrow_mut();
        sim.error_in = 1;
        sim.error_flag = OPERR;
    }
    assert_eq!(flash.write_word(0, 0x12345678), Ok(())); // gemerkt
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Err(FlashError::Sequence));
    assert_eq!(model.get(FLASH_CR) & FLASH_CR_PG, 0);
    assert_eq!(model.get(FLASH_SR) & OPERR, 0);
    assert_eq!(flash.finish(), Ok(()));
}

#[test]
fn abbruch_beim_zweiten_seiten_loeschen() {
    let sim = Rc::new(RefCell::new(Sim {
        error_in: 2,
        error_flag: OPERR,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    // Mit 0x00 füllen, damit das Löschen sichtbar wird.
    let mut flash = ConfigFlash::new(
        &model,
        TestClock::default(),
        TestMemory::with_content(sim.clone(), vec![0x00; CONFIG_FLASH_SIZE]),
    );
    assert_eq!(flash.begin(), Err(FlashError::Sequence));
    // Zwei Löschungen begonnen, die zweite fehlgeschlagen; die übrigen nicht.
    assert_eq!(sim.borrow().erases.len(), 2);
    assert_eq!(model.get(FLASH_CR) & (FLASH_CR_PER | FLASH_CR_PNB), 0);
    // Ein Paar schreiben wendet die erste (erfolgreiche) Löschung an.
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Ok(()));
    let img = flash.image();
    assert!(img[8..2048].iter().all(|&b| b == 0xFF));
    assert!(img[2048..].iter().all(|&b| b == 0x00));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn timeout_beim_loeschen_sperrt_weitere_schreibzugriffe() {
    let sim = Rc::new(RefCell::new(Sim {
        stuck: true,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Err(FlashError::Timeout));
    // Bis zum nächsten begin alle weiteren write_word: Protected.
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);

    // Ein neuer begin nach Ende der Störung entsperrt wieder.
    sim.borrow_mut().stuck = false;
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.image()[0..4], 0x12345678u32.to_le_bytes());
}

#[test]
fn timeout_beim_paar_sperrt_weitere_schreibzugriffe() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    sim.borrow_mut().stuck = true;
    assert_eq!(flash.write_word(0, 0x12345678), Ok(())); // gemerkt
    assert_eq!(flash.write_word(4, 0x9ABCDEF0), Err(FlashError::Timeout));
    assert_eq!(model.get(FLASH_CR) & FLASH_CR_PG, 0);
    assert_eq!(flash.write_word(8, 1), Err(FlashError::Protected));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn busy_wird_abgewartet() {
    let sim = Rc::new(RefCell::new(Sim {
        busy_polls: 3,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0xDEADBEEF), Ok(()));
    assert_eq!(flash.write_word(4, 0x12345678), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.image()[0..4], 0xDEADBEEFu32.to_le_bytes());
    assert_eq!(flash.image()[4..8], 0x12345678u32.to_le_bytes());
    assert_eq!(
        sim.borrow().programs,
        [(CONFIG_FLASH_START, 0xDEADBEEF, 0x12345678)]
    );
}

#[test]
fn begin_ohne_gesperrten_flash_ueberspringt_schluessel() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone()); // LOCK nicht gesetzt
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert!(!model.writes().iter().any(|(a, _)| *a == FLASH_KEYR));
    assert_eq!(flash.finish(), Ok(()));
}

#[test]
fn begin_bei_gesperrtem_flash_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim {
        unlock_ok: false,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Err(FlashError::Protected));
    // Keine Löschung begonnen.
    assert!(sim.borrow().erases.is_empty());
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CR) & FLASH_CR_LOCK, 0);
}

#[test]
fn write_word_ohne_begin_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.write_word(1, 1), Err(FlashError::Unaligned));
    assert_eq!(
        flash.write_word(CONFIG_FLASH_SIZE, 1),
        Err(FlashError::OutOfRange)
    );
    assert!(model.log().is_empty());
}

#[test]
fn nach_finish_ist_wieder_gesperrt() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let mut flash = make_flash(&sim, &model);
    flash.begin().unwrap();
    flash.finish().unwrap();
    assert_eq!(model.get(FLASH_CR), FLASH_CR_LOCK);
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.write_word(4, 1), Err(FlashError::Protected));
    assert!(sim.borrow().programs.is_empty());
}

/// Alte Bits in `FLASH_CR` dürfen weder Bank 2 noch eine andere Seite treffen.
#[test]
fn loeschen_mit_alten_bits_trifft_nur_die_eigene_seite() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    model.set(
        FLASH_CR,
        FLASH_CR_LOCK | FLASH_CR_BKER | FLASH_CR_PG | FLASH_CR_PNB,
    );
    let mut flash = make_flash(&sim, &model);
    flash.begin().unwrap();
    let starts: Vec<u32> = model
        .writes()
        .iter()
        .filter(|(a, v)| *a == FLASH_CR && v & FLASH_CR_STRT != 0)
        .map(|(_, v)| *v)
        .collect();
    let expected: Vec<u32> = (8..12)
        .map(|page| FLASH_CR_STRT | FLASH_CR_PER | page << 3)
        .collect();
    assert_eq!(starts, expected);
}

/// Einstellungen überleben Aus- und Einschalten: Ein neues `ConfigFlash`
/// liest, was ein früheres geschrieben hat.
#[test]
fn inhalt_bleibt_nach_neustart_erhalten() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = locked_model(&sim);
    model.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let mut flash = make_flash(&sim, &model);
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 123); // dyn_notch_min_hz
    assert!(matches!(eeprom::save(&mut flash, &mut cfg), Ok(true)));

    // Neustart: neue Register, gleicher Flash-Inhalt.
    let content = flash.image().to_vec();
    let sim2 = Rc::new(RefCell::new(Sim::default()));
    let model2 = locked_model(&sim2);
    model2.set(FLASH_OPTR, FLASH_OPTR_DBANK);
    let flash2 = ConfigFlash::new(
        &model2,
        TestClock::default(),
        TestMemory::with_content(sim2.clone(), content),
    );
    let mut loaded = Config::new();
    assert!(eeprom::load(flash2.image(), &mut loaded).is_ok());
    assert_eq!(loaded.bytes(75), cfg.bytes(75));
}

/// Ein Löschen, das Erfolg meldet aber nicht löscht: Das Speichern fällt
/// bei der Prüfung auf.
#[test]
fn nicht_geloeschter_speicher_wird_beim_speichern_bemerkt() {
    let sim = Rc::new(RefCell::new(Sim {
        erase_skips_fill: true,
        ..Sim::default()
    }));
    let model = locked_model(&sim);
    let mut flash = ConfigFlash::new(
        &model,
        TestClock::default(),
        TestMemory::with_content(sim.clone(), vec![0x00; CONFIG_FLASH_SIZE]),
    );
    let mut cfg = Config::new();
    assert!(eeprom::save(&mut flash, &mut cfg).is_err());
}

/// C-FIX(F-027): Seite 8 mit 2 KiB wäre 0x08008000, also Programmcode.
/// Das Füllen muss daran scheitern.
#[test]
#[should_panic]
fn loeschen_ausserhalb_des_bereichs_laesst_den_test_scheitern() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let mut memory = TestMemory::new(sim.clone());
    sim.borrow_mut().pending_fills.push((0x0800_8000, 2048));
    memory.apply_fills();
}
