// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Host-Test für T-663: Adressprüfung für jeden Offset 0 bis 20000, Folge der
//! Registerzugriffe, Fehler und Zeitgrenzen sowie ein kompletter Speicher- und
//! Ladevorgang mit `bf_config::eeprom`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use bf_config::eeprom;
use bf_config::pg::Config;
use bf_hal_api::storage::Storage;
use bf_hal_at32::flash::{
    ConfigFlash, FlashError, FlashMemory, CONFIG_FLASH_SIZE, CONFIG_FLASH_START, SECTOR_SIZE,
};
use bf_hal_at32::regs::{
    FLASH_ADDR, FLASH_CTRL, FLASH_CTRL_ERSTR, FLASH_CTRL_FPRGM, FLASH_CTRL_OPLK, FLASH_CTRL_SECERS,
    FLASH_STS, FLASH_STS_EPPERR, FLASH_STS_OBF, FLASH_STS_ODF, FLASH_STS_PRGMERR, FLASH_UNLOCK,
};
use common::{Model, Op, Regs, TestClock};

const KEY1: u32 = 0x4567_0123;
const KEY2: u32 = 0xCDEF_89AB;
/// `configClearFlags` für AT32F4: ODF | PRGMERR | EPPERR.
const CLEAR_FLAGS: u32 = FLASH_STS_ODF | FLASH_STS_PRGMERR | FLASH_STS_EPPERR;

/// Was die Hardware im Hook tut und was der Test darüber wissen will. Geteilt
/// zwischen Hook (Registermodell) und `TestMemory` (Flash-Inhalt).
struct Sim {
    /// Polls, die `OBF` nach Löschen oder Programmieren noch meldet.
    busy_polls: u32,
    /// Rest-Polls; bei 0 erfolgt der Abschluss mit der nächsten Statusabfrage.
    busy: u32,
    /// Letzter bekannter `FLASH_STS`-Wert (Write-1-to-Clear braucht ihn).
    sts: u32,
    /// Sektor, der gelöscht wird; `TestMemory` füllt ihn beim nächsten
    /// Interrupt-Wechsel mit 0xFF.
    pending_erase: Option<u32>,
    /// `true` während eines Löschens, sonst Programmieren.
    erase_active: bool,
    /// `OBF` wird nie gelöscht; das Warten läuft in die Zeitgrenze.
    stuck: bool,
    /// Löschen meldet Erfolg, füllt den Sektor aber nicht.
    erase_skips_fill: bool,
    /// Anzahl der Abschlüsse bis zum injizierten Fehler; 0 = kein Fehler.
    error_in: u32,
    /// Flag, das beim injizierten Fehler gesetzt wird.
    error_flag: u32,
    /// Letzter geschriebener `FLASH_CTRL`-Wert für die FPRGM-Flanke.
    prev_ctrl: u32,
    /// Interrupt-Zustand der Hardware.
    irq_on: bool,
    /// `true`, wenn `irq_off` aufgerufen wurde und die Interrupts vorher offen waren.
    irq_log: Vec<bool>,
    /// Adressen der Sektor-Löschungen.
    erases: Vec<u32>,
    /// Programmierte Wörter.
    programs: Vec<(u32, u32)>,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            busy_polls: 1,
            busy: 0,
            sts: 0,
            pending_erase: None,
            erase_active: false,
            stuck: false,
            erase_skips_fill: false,
            error_in: 0,
            error_flag: 0,
            prev_ctrl: 0,
            irq_on: true,
            irq_log: Vec::new(),
            erases: Vec::new(),
            programs: Vec::new(),
        }
    }
}

/// Operation starten: `OBF` setzen, Abschluss nach `busy_polls` Abfragen.
fn start_busy(regs: &mut Regs, sim: &mut Sim) {
    sim.busy = sim.busy_polls;
    if sim.busy == 0 {
        complete(regs, sim);
    } else {
        sim.sts |= FLASH_STS_OBF;
        regs.insert(FLASH_STS, sim.sts);
    }
}

/// Operation abgeschlossen: `OBF` löschen und `ODF` oder den injizierten Fehler
/// melden. Schlägt das Löschen fehl, wird der Sektor nicht gefüllt.
fn complete(regs: &mut Regs, sim: &mut Sim) {
    let mut failed = false;
    if sim.error_in > 0 {
        sim.error_in -= 1;
        failed = sim.error_in == 0;
    }
    sim.sts &= !FLASH_STS_OBF;
    if failed {
        sim.sts |= sim.error_flag;
        if sim.erase_active {
            sim.pending_erase = None; // Sektor bleibt unverändert.
        }
    } else {
        sim.sts |= FLASH_STS_ODF;
        if sim.erase_active && sim.erase_skips_fill {
            sim.pending_erase = None; // Meldet Erfolg, löscht aber nicht.
        }
    }
    regs.insert(FLASH_STS, sim.sts);
}

/// Registermodell, das die Flash-Hardware spielt.
fn model_with(sim: Rc<RefCell<Sim>>) -> Model {
    Model::with_hook(move |regs, op| {
        let mut sim = sim.borrow_mut();
        match op {
            Op::Write(FLASH_STS, v) => {
                // Write-1-to-Clear wie die Hardware.
                sim.sts &= !v;
                regs.insert(FLASH_STS, sim.sts);
            }
            Op::Write(FLASH_ADDR, addr) => {
                // Sektor-Löschen gestartet; der Sektor steht in `FLASH_ADDR`.
                if addr >= CONFIG_FLASH_START
                    && addr < CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32
                    && (addr - CONFIG_FLASH_START).is_multiple_of(SECTOR_SIZE as u32)
                {
                    sim.pending_erase = Some(addr);
                    sim.erases.push(addr);
                    sim.erase_active = true;
                    start_busy(regs, &mut sim);
                }
            }
            Op::Write(FLASH_CTRL, v) => {
                // Programmieren gestartet: FPRGM-Flanke.
                if v & FLASH_CTRL_FPRGM != 0 && sim.prev_ctrl & FLASH_CTRL_FPRGM == 0 {
                    sim.erase_active = false;
                    start_busy(regs, &mut sim);
                }
                sim.prev_ctrl = v;
            }
            Op::Read(FLASH_STS) if !sim.stuck && sim.busy > 0 => {
                sim.busy -= 1;
                if sim.busy == 0 {
                    complete(regs, &mut sim);
                }
            }
            _ => {}
        }
    })
}

/// Flash-Speicher mit 16384 Byte. Das Löschen meldet der Hook und wird hier
/// beim nächsten Interrupt-Wechsel ausgeführt.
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

    /// Ein vom Hook gemeldetes Löschen ausführen.
    fn apply_pending(&mut self) {
        if let Some(addr) = self.sim.borrow_mut().pending_erase.take() {
            let at = (addr - CONFIG_FLASH_START) as usize;
            self.flash[at..at + SECTOR_SIZE].fill(0xFF);
        }
    }
}

impl FlashMemory for TestMemory {
    fn bytes(&self) -> &[u8] {
        &self.flash
    }

    fn program(&mut self, addr: u32, word: u32) {
        self.apply_pending();
        let at = (addr - CONFIG_FLASH_START) as usize;
        assert!(
            at + 4 <= self.flash.len(),
            "Schreiben ausserhalb des Bereichs"
        );
        for (cell, byte) in self.flash[at..at + 4].iter_mut().zip(word.to_le_bytes()) {
            *cell &= byte; // Programmieren kann nur Bits löschen.
        }
        self.sim.borrow_mut().programs.push((addr, word));
    }

    fn irq_off(&mut self) -> bool {
        self.apply_pending();
        let mut sim = self.sim.borrow_mut();
        let were_on = sim.irq_on;
        sim.irq_on = false;
        sim.irq_log.push(were_on);
        were_on
    }

    fn irq_restore(&mut self, were_on: bool) {
        self.apply_pending();
        self.sim.borrow_mut().irq_on = were_on;
    }
}

fn make_flash<'a>(
    sim: &Rc<RefCell<Sim>>,
    model: &'a Model,
) -> ConfigFlash<&'a Model, TestClock, TestMemory> {
    ConfigFlash::new(model, TestClock::default(), TestMemory::new(sim.clone()))
}

#[test]
fn adresspruefung_fuer_jeden_offset_0_bis_20000() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    for offset in 0..=20000usize {
        let result = flash.write_word(offset, 0xAABBCCDD);
        let expected = if offset % 4 != 0 {
            Err(FlashError::Unaligned)
        } else if offset + 4 > CONFIG_FLASH_SIZE {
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

    // Nur gültige Offsets wurden programmiert, alle im Bereich 0x08004000-0x08007FFF.
    let sim = sim.borrow();
    assert_eq!(sim.programs.len(), CONFIG_FLASH_SIZE / 4);
    for (addr, _) in &sim.programs {
        assert!(
            *addr >= CONFIG_FLASH_START && *addr < CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32
        );
    }
    assert_eq!(sim.programs[0], (CONFIG_FLASH_START, 0xAABBCCDD));
    let last = CONFIG_FLASH_START + CONFIG_FLASH_SIZE as u32 - 4;
    assert_eq!(sim.programs[CONFIG_FLASH_SIZE / 4 - 1], (last, 0xAABBCCDD));
    // Acht Sektoren zu 2 KiB, der Reihe nach.
    assert_eq!(sim.erases.len(), 8);
    for (i, addr) in sim.erases.iter().enumerate() {
        assert_eq!(*addr, CONFIG_FLASH_START + (i * SECTOR_SIZE) as u32);
    }
    drop(sim);
    assert_eq!(flash.image()[0..4], 0xAABBCCDDu32.to_le_bytes());
    assert_eq!(
        flash.image()[CONFIG_FLASH_SIZE - 4..],
        0xAABBCCDDu32.to_le_bytes()
    );
}

/// Lesen und Schreiben der Register im Wechsel, Wort für Wort.
#[test]
fn lesen_und_schreiben_im_wechsel() {
    let sim = Rc::new(RefCell::new(Sim {
        busy_polls: 0,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    model.clear_log();
    assert_eq!(flash.write_word(4, 0xAABBCCDD), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(
        model.log(),
        [
            Op::Read(FLASH_CTRL),
            Op::Write(FLASH_CTRL, 0x41), // FPRGM dazu (ERSTR steht noch).
            Op::Read(FLASH_STS),
            Op::Read(FLASH_CTRL),
            Op::Write(FLASH_CTRL, 0x40), // FPRGM wieder weg.
            Op::Read(FLASH_CTRL),
            Op::Write(FLASH_CTRL, 0xC0), // OPLK dazu.
        ]
    );
}

#[test]
fn reihenfolge_begin_wort_finish() {
    let sim = Rc::new(RefCell::new(Sim {
        busy_polls: 0,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.finish(), Ok(()));

    let writes = model.writes();
    // Entsperren mit beiden Schlüsseln, dann die Merker löschen.
    assert_eq!(writes[0], (FLASH_UNLOCK, KEY1));
    assert_eq!(writes[1], (FLASH_UNLOCK, KEY2));
    assert_eq!(writes[2], (FLASH_STS, CLEAR_FLAGS));
    // Je Sektor: SECERS setzen, Adresse, ERSTR setzen, SECERS löschen.
    let mut at = 3;
    for i in 0..8u32 {
        let addr = CONFIG_FLASH_START + i * SECTOR_SIZE as u32;
        assert_eq!(writes[at].0, FLASH_CTRL, "Sektor {i}");
        assert_ne!(writes[at].1 & FLASH_CTRL_SECERS, 0);
        assert_eq!(writes[at + 1], (FLASH_ADDR, addr));
        assert_eq!(writes[at + 2].0, FLASH_CTRL);
        assert_ne!(writes[at + 2].1 & FLASH_CTRL_ERSTR, 0);
        assert_eq!(writes[at + 3].0, FLASH_CTRL);
        assert_eq!(writes[at + 3].1 & FLASH_CTRL_SECERS, 0);
        at += 4;
    }
    // Wort: FPRGM setzen und wieder löschen; zum Schluss OPLK.
    assert_eq!(writes[at].0, FLASH_CTRL);
    assert_ne!(writes[at].1 & FLASH_CTRL_FPRGM, 0);
    assert_eq!(writes[at + 1].0, FLASH_CTRL);
    assert_eq!(writes[at + 1].1 & FLASH_CTRL_FPRGM, 0);
    assert_eq!(writes[at + 2].0, FLASH_CTRL);
    assert_ne!(writes[at + 2].1 & FLASH_CTRL_OPLK, 0);
    assert_eq!(at + 3, writes.len());

    let sim = sim.borrow();
    assert_eq!(sim.programs, [(CONFIG_FLASH_START, 0x12345678)]);
    // Zwischen zwei Sektoren und nach dem Wort sind die Interrupts wieder offen.
    assert_eq!(sim.irq_log, [true; 9]);
    assert!(sim.irq_on);
}

#[test]
fn abbruch_beim_dritten_sektor_und_nur_geloeschte_sektoren_gefuellt() {
    let sim = Rc::new(RefCell::new(Sim {
        error_in: 3,
        error_flag: FLASH_STS_PRGMERR,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    // Mit 0x00 füllen, damit das Löschen sichtbar wird.
    let memory = TestMemory::with_content(sim.clone(), vec![0x00; CONFIG_FLASH_SIZE]);
    let mut flash = ConfigFlash::new(&model, TestClock::default(), memory);
    assert_eq!(flash.begin(), Err(FlashError::Sequence));
    // Die ersten zwei Sektoren sind gelöscht, der dritte und alle weiteren nicht.
    let img = flash.image();
    assert!(img[..2 * SECTOR_SIZE].iter().all(|&b| b == 0xFF));
    assert!(img[2 * SECTOR_SIZE..].iter().all(|&b| b == 0x00));
    // SECERS ist auch nach dem Fehler gelöscht.
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_SECERS, 0);
    // Sperren auch nach dem Fehler.
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

#[test]
fn eppfehler_beim_loeschen_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim {
        error_in: 1,
        error_flag: FLASH_STS_EPPERR,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Err(FlashError::Protected));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_SECERS, 0);
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

#[test]
fn fehler_beim_schreiben_und_fprgm_geloescht() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    {
        let mut sim = sim.borrow_mut();
        sim.error_in = 1;
        sim.error_flag = FLASH_STS_PRGMERR;
    }
    assert_eq!(flash.write_word(0, 0x12345678), Err(FlashError::Sequence));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_FPRGM, 0);
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

#[test]
fn eppfehler_beim_schreiben_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    {
        let mut sim = sim.borrow_mut();
        sim.error_in = 1;
        sim.error_flag = FLASH_STS_EPPERR;
    }
    assert_eq!(flash.write_word(0, 0x12345678), Err(FlashError::Protected));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_FPRGM, 0);
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

/// Wie `flash_bank1_operation_status_get`
/// (`lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:156-170`): OBF zuerst,
/// dann PRGMERR vor EPPERR.
#[test]
fn prgmerr_hat_vorrang_vor_epperr() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    {
        let mut sim = sim.borrow_mut();
        sim.error_in = 1;
        sim.error_flag = FLASH_STS_PRGMERR | FLASH_STS_EPPERR;
    }
    assert_eq!(flash.write_word(0, 0x12345678), Err(FlashError::Sequence));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_FPRGM, 0);
    assert_eq!(flash.finish(), Ok(()));
}

#[test]
fn timeout_beim_loeschen_sperrt_weitere_schreibzugriffe() {
    let sim = Rc::new(RefCell::new(Sim {
        stuck: true,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Err(FlashError::Timeout));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_SECERS, 0);
    // Bis zum nächsten begin alle weiteren write_word: Protected.
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

#[test]
fn timeout_beim_wort_sperrt_weitere_schreibzugriffe() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    sim.borrow_mut().stuck = true;
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Timeout));
    assert_eq!(model.get(FLASH_CTRL) & FLASH_CTRL_FPRGM, 0);
    assert_eq!(flash.write_word(4, 1), Err(FlashError::Protected));
    assert_eq!(flash.finish(), Ok(()));
    assert_ne!(model.get(FLASH_CTRL) & FLASH_CTRL_OPLK, 0);
}

#[test]
fn begin_nach_zeitgrenze_entsperrt_wieder() {
    let sim = Rc::new(RefCell::new(Sim {
        stuck: true,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Err(FlashError::Timeout));
    sim.borrow_mut().stuck = false;
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.image()[0..4], [0x78, 0x56, 0x34, 0x12]);
}

#[test]
fn write_word_ohne_begin_ist_protected() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.write_word(1, 1), Err(FlashError::Unaligned));
    assert_eq!(flash.write_word(16384, 1), Err(FlashError::OutOfRange));
    assert!(model.log().is_empty());
}

#[test]
fn bereits_maskierte_interrupts_bleiben_maskiert() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    // Der Aufrufer hat die Interrupts schon maskiert.
    sim.borrow_mut().irq_on = false;
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    let sim = sim.borrow();
    assert_eq!(sim.irq_log.last(), Some(&false));
    assert!(!sim.irq_on); // nicht wieder eingeschaltet
}

#[test]
fn busy_wird_abgewartet() {
    let sim = Rc::new(RefCell::new(Sim {
        busy_polls: 3,
        ..Sim::default()
    }));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0xDEADBEEF), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.image()[0..4], [0xEF, 0xBE, 0xAD, 0xDE]);
    assert_eq!(sim.borrow().programs, [(CONFIG_FLASH_START, 0xDEADBEEF)]);
}

/// Einstellungen überleben Aus- und Einschalten: Ein neues `ConfigFlash`
/// liest, was ein früheres geschrieben hat.
#[test]
fn inhalt_bleibt_nach_neustart_erhalten() {
    let sim = Rc::new(RefCell::new(Sim::default()));
    let model = model_with(sim.clone());
    let mut flash = make_flash(&sim, &model);
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 123); // dyn_notch_min_hz
    assert!(matches!(eeprom::save(&mut flash, &mut cfg), Ok(true)));

    // Neustart: neue Register, gleicher Flash-Inhalt.
    let content = flash.image().to_vec();
    let sim2 = Rc::new(RefCell::new(Sim::default()));
    let model2 = model_with(sim2.clone());
    let memory2 = TestMemory::with_content(sim2.clone(), content);
    let flash2 = ConfigFlash::new(&model2, TestClock::default(), memory2);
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
    let model = model_with(sim.clone());
    let memory = TestMemory::with_content(sim.clone(), vec![0x00; CONFIG_FLASH_SIZE]);
    let mut flash = ConfigFlash::new(&model, TestClock::default(), memory);
    let mut cfg = Config::new();
    assert!(eeprom::save(&mut flash, &mut cfg).is_err());
}
