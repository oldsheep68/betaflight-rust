// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/config_flash.c
//! Host-Test fuer T-340: Adresspruefung fuer jeden Offset 0 bis 20000
//! und Reihenfolge der Registerzugriffe gegen ein Registermodell.

use bf_config::eeprom;
use bf_config::pg::Config;
use bf_hal_api::storage::Storage;
use bf_hal_stm32::flash::{ConfigFlash, FlashError, FlashRegs};

#[derive(Debug, PartialEq)]
enum Op {
    ReadSr,
    WriteSr(u32),
    ReadCr,
    WriteCr(u32),
    WriteKey(u32),
    Program(u32, u32),
    ReadAcr,
    WriteAcr(u32),
    Cycles,
}

const SR_BSY: u32 = 0x00010000;
const SR_EOP: u32 = 0x00000001;
const SR_WRPERERR: u32 = 0x00000010;
const CR_PG: u32 = 0x00000001;
const CR_STRT: u32 = 0x00010000;
const CR_LOCK: u32 = 0x80000000;
const ACR_DCRST: u32 = 0x00001000;
const ACR_DCEN: u32 = 0x00000400;
/// Prefetch, beide Caches, 5 Wartezyklen wie nach `clock::init`.
const ACR_NORMAL: u32 = 0x00000705;
const CR_SER_SECTOR_1: u32 = 0x0000020A;
const KEY1: u32 = 0x45670123;
const KEY2: u32 = 0xCDEF89AB;

/// Registermodell: CR/SR/ACR plus eine Betriebslog. `busy_polls`
/// gibt an, wie viele `read_sr` nach dem Setzen von PG oder STRT
/// noch `BSY` melden. `error_on_program`/`error_on_erase` setzen
/// stattdessen `WRPERERR` beim Abschluss. `stuck` meldet immer
/// `BSY` (Zeitgrenze). `cycles` zaehlt bei jedem Aufruf 168 weiter.
struct Model {
    sr: u32,
    cr: u32,
    acr: u32,
    log: Vec<Op>,
    busy_polls: u32,
    busy_remaining: u32,
    pending_erase: bool,
    error_on_program: bool,
    error_on_erase: bool,
    stuck: bool,
    cycles: u32,
    /// Inhalt des Flash und die veraltete Sicht des Daten-Cache darauf.
    flash: Vec<u8>,
    cached: Vec<u8>,
}

impl Model {
    fn new() -> Self {
        Self {
            sr: 0,
            cr: CR_LOCK,
            acr: ACR_NORMAL,
            log: Vec::new(),
            busy_polls: 0,
            busy_remaining: 0,
            pending_erase: false,
            error_on_program: false,
            error_on_erase: false,
            stuck: false,
            cycles: 0,
            flash: vec![0xFF; 16384],
            cached: vec![0xFF; 16384],
        }
    }

    fn trigger_busy(&mut self, erase: bool) {
        self.pending_erase = erase;
        self.busy_remaining = self.busy_polls;
    }
}

impl FlashRegs for Model {
    fn read_sr(&mut self) -> u32 {
        self.log.push(Op::ReadSr);
        if self.stuck {
            return SR_BSY;
        }
        if self.busy_remaining > 0 {
            self.busy_remaining -= 1;
            if self.busy_remaining == 0 {
                let failed = if self.pending_erase {
                    self.error_on_erase
                } else {
                    self.error_on_program
                };
                self.sr = if failed { SR_WRPERERR } else { SR_EOP };
            }
            return SR_BSY;
        }
        self.sr
    }

    fn write_sr(&mut self, v: u32) {
        self.log.push(Op::WriteSr(v));
        // Write-1-to-Clear wie die Hardware: gesetzte Bits loeschen.
        self.sr &= !v;
    }

    fn read_cr(&mut self) -> u32 {
        self.log.push(Op::ReadCr);
        self.cr
    }

    fn write_cr(&mut self, v: u32) {
        let was = self.cr;
        self.log.push(Op::WriteCr(v));
        if was & CR_LOCK != 0 {
            return; // gesperrt: Schreiben wirkt nicht
        }
        self.cr = v & !CR_STRT; // STRT loescht die Hardware selbst
        if (v & CR_STRT) != 0 && (was & CR_STRT) == 0 {
            assert_eq!(v & !CR_STRT, CR_SER_SECTOR_1, "nur Sektor 1, 32 Bit");
            if !self.error_on_erase {
                self.flash.fill(0xFF);
            }
            self.trigger_busy(true);
        } else if (v & CR_PG) != 0 && (was & CR_PG) == 0 {
            self.trigger_busy(false);
        }
    }

    fn write_key(&mut self, v: u32) {
        self.log.push(Op::WriteKey(v));
        // Entsperrt nur mit beiden Schluesseln direkt nacheinander.
        if v == KEY2 && self.log.iter().rev().nth(1) == Some(&Op::WriteKey(KEY1)) {
            self.cr &= !CR_LOCK;
        }
    }

    fn program(&mut self, addr: u32, word: u32) {
        self.log.push(Op::Program(addr, word));
        assert_eq!(self.cr, 0x0000_0201, "PG und PSIZE 32 Bit, sonst nichts");
        let at = (addr - 0x08004000) as usize;
        for (cell, byte) in self.flash[at..at + 4].iter_mut().zip(word.to_le_bytes()) {
            *cell &= byte; // Programmieren kann nur Bits loeschen.
        }
    }

    fn read_acr(&mut self) -> u32 {
        self.log.push(Op::ReadAcr);
        self.acr
    }

    fn write_acr(&mut self, v: u32) {
        self.log.push(Op::WriteAcr(v));
        assert_eq!(v & !(ACR_NORMAL | ACR_DCRST), 0, "fremde Bits in ACR");
        // Das Loeschen wirkt nur bei ausgeschaltetem Daten-Cache.
        if v & ACR_DCRST != 0 && self.acr & ACR_DCEN == 0 {
            self.cached.clone_from(&self.flash);
        }
        self.acr = v;
    }

    fn memory(&self) -> &[u8] {
        &self.cached
    }

    fn cycles(&mut self) -> u32 {
        self.log.push(Op::Cycles);
        self.cycles += 168;
        self.cycles
    }

    fn cycles_per_us(&self) -> u32 {
        168
    }
}

fn count_strt(model: &Model) -> usize {
    let mut count = 0;
    let mut prev = 0u32;
    for op in &model.log {
        if let Op::WriteCr(v) = op {
            if (*v & CR_STRT) != 0 && (prev & CR_STRT) == 0 {
                count += 1;
            }
            prev = *v;
        }
    }
    count
}

fn programs(model: &Model) -> Vec<(u32, u32)> {
    model
        .log
        .iter()
        .filter_map(|op| match op {
            Op::Program(addr, word) => Some((*addr, *word)),
            _ => None,
        })
        .collect()
}

fn kinds(log: &[Op]) -> Vec<&'static str> {
    log.iter()
        .map(|op| match op {
            Op::ReadSr => "ReadSr",
            Op::WriteSr(_) => "WriteSr",
            Op::ReadCr => "ReadCr",
            Op::WriteCr(_) => "WriteCr",
            Op::WriteKey(_) => "WriteKey",
            Op::Program(_, _) => "Program",
            Op::ReadAcr => "ReadAcr",
            Op::WriteAcr(_) => "WriteAcr",
            Op::Cycles => "Cycles",
        })
        .collect()
}

#[test]
fn adresspruefung_fuer_jeden_offset_0_bis_20000() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.begin(), Ok(()));
    for offset in 0..=20000usize {
        let result = flash.write_word(offset, 0xAABBCCDD);
        let expected = if offset % 4 != 0 {
            Err(FlashError::Unaligned)
        } else if offset + 4 > 16384 {
            Err(FlashError::OutOfRange)
        } else {
            Ok(())
        };
        assert_eq!(result, expected, "offset {offset}");
    }
    assert_eq!(flash.finish(), Ok(()));
    // Nur gueltige Offsets wurden programmiert, alle im Bereich.
    let model = flash.regs();
    let prog = programs(model);
    assert_eq!(prog.len(), 4096);
    for (addr, _) in &prog {
        assert!(*addr >= 0x08004000 && *addr <= 0x08007FFF);
    }
    assert_eq!(prog[0], (0x08004000, 0xAABBCCDD));
    assert_eq!(prog[4095], (0x08007FFC, 0xAABBCCDD));
}

#[test]
fn reihenfolge_begin_wort_finish() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0x12345678), Ok(()));
    assert_eq!(flash.finish(), Ok(()));

    let model = flash.regs();
    assert_eq!(
        kinds(&model.log),
        [
            // Entsperren: LOCK gesetzt, also beide Schluessel.
            "ReadCr", "WriteKey", "WriteKey", // Flags loeschen.
            "WriteSr",
            // Loeschen: Warten, PSIZE, SECTOR, SER, STRT, Warten,
            // SER loeschen, SECTOR-Maske.
            "Cycles", "ReadSr", "ReadCr", "WriteCr", "ReadCr", "WriteCr", "ReadCr", "WriteCr",
            "ReadCr", "WriteCr", "ReadCr", "WriteCr", "Cycles", "ReadSr", "ReadCr", "WriteCr",
            "ReadCr", "WriteCr",
            // Wort: Warten, PSIZE, PG, Programmieren, Warten,
            // PG loeschen.
            "Cycles", "ReadSr", "ReadCr", "WriteCr", "ReadCr", "WriteCr", "ReadCr", "WriteCr",
            "Program", "Cycles", "ReadSr", "ReadCr", "WriteCr", // Sperren.
            "ReadCr", "WriteCr", // Daten-Cache loeschen.
            "ReadAcr", "WriteAcr", "WriteAcr", "WriteAcr", "WriteAcr",
        ]
    );
    // Entsperr-Schluessel in der C-Reihenfolge.
    assert_eq!(model.log[1], Op::WriteKey(KEY1));
    assert_eq!(model.log[2], Op::WriteKey(KEY2));
    // Flags-Maske wie `configClearFlags`.
    assert_eq!(model.log[3], Op::WriteSr(0xF3));
    // Genau ein Loeschen von Sektor 1, vor dem ersten Wort.
    assert_eq!(count_strt(model), 1);
    assert_eq!(programs(model), vec![(0x08004000, 0x12345678)]);
    // Daten-Cache geloescht.
    assert_eq!(model.acr, ACR_NORMAL);
    // Am Ende gesperrt.
    assert_eq!(model.cr & CR_LOCK, CR_LOCK);
    assert_eq!(flash.image()[0..4], [0x78, 0x56, 0x34, 0x12]);
}

#[test]
fn genau_ein_loeschen_vor_dem_ersten_wort() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.begin(), Ok(()));
    for i in 0..16 {
        assert_eq!(flash.write_word(i * 4, i as u32), Ok(()));
    }
    assert_eq!(flash.finish(), Ok(()));
    let model = flash.regs();
    assert_eq!(count_strt(model), 1);
    let strt_pos = model
        .log
        .iter()
        .position(|op| matches!(op, Op::WriteCr(v) if v & CR_STRT != 0))
        .unwrap_or(0); // erstes Schreiben mit STRT gesetzt
    let first_program = model
        .log
        .iter()
        .position(|op| matches!(op, Op::Program(_, _)))
        .unwrap_or(0);
    assert!(strt_pos < first_program);
    assert_eq!(programs(model).len(), 16);
    assert_eq!(flash.image()[0..4], [0, 0, 0, 0]);
    assert_eq!(flash.image()[60..64], [15, 0, 0, 0]);
    assert!(flash.image()[64..].iter().all(|&b| b == 0xFF));
}

#[test]
fn bereits_entsperrt_keine_schluessel() {
    let mut model = Model::new();
    model.cr = 0;
    let mut flash = ConfigFlash::new(model);
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    let model = flash.regs();
    assert!(!model.log.iter().any(|op| matches!(op, Op::WriteKey(_))));
}

#[test]
fn write_word_ohne_begin_ist_protected() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.write_word(1, 1), Err(FlashError::Unaligned));
    assert_eq!(flash.write_word(16384, 1), Err(FlashError::OutOfRange));
    assert!(flash.regs().log.is_empty());
}

#[test]
fn sperren_auch_nach_fehler_beim_schreiben() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.begin(), Ok(()));
    flash.regs().busy_polls = 1;
    flash.regs().error_on_program = true;
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.regs().cr & CR_PG, 0);
    assert_eq!(flash.finish(), Ok(()));
    let model = flash.regs();
    assert_eq!(model.cr & CR_LOCK, CR_LOCK);
    let log_len = model.log.len();
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Protected));
    assert_eq!(flash.regs().log.len(), log_len);
}

#[test]
fn sperren_auch_nach_fehler_beim_loeschen() {
    let mut flash = ConfigFlash::new(Model::new());
    flash.regs().busy_polls = 1;
    flash.regs().error_on_erase = true;
    assert_eq!(flash.begin(), Err(FlashError::Protected));
    assert_eq!(flash.regs().cr & 0xFA, 0); // SER und Sektor zurueckgesetzt
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.regs().cr & CR_LOCK, CR_LOCK);
}

#[test]
fn timeout_beim_loeschen() {
    let mut flash = ConfigFlash::new(Model::new());
    flash.regs().stuck = true;
    assert_eq!(flash.begin(), Err(FlashError::Timeout));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.regs().cr & CR_LOCK, CR_LOCK);
}

#[test]
fn timeout_beim_wort() {
    let mut flash = ConfigFlash::new(Model::new());
    assert_eq!(flash.begin(), Ok(()));
    flash.regs().stuck = true;
    assert_eq!(flash.write_word(0, 1), Err(FlashError::Timeout));
    assert_eq!(flash.finish(), Ok(()));
    assert_eq!(flash.regs().cr & CR_LOCK, CR_LOCK);
}

#[test]
fn busy_melden_wird_abgewartet() {
    let mut flash = ConfigFlash::new(Model::new());
    flash.regs().busy_polls = 3;
    assert_eq!(flash.begin(), Ok(()));
    assert_eq!(flash.write_word(0, 0xDEADBEEF), Ok(()));
    assert_eq!(flash.finish(), Ok(()));
    let model = flash.regs();
    assert_eq!(programs(model), vec![(0x08004000, 0xDEADBEEF)]);
    assert_eq!(flash.image()[0..4], [0xEF, 0xBE, 0xAD, 0xDE]);
}

/// Einstellungen ueberleben Aus- und Einschalten: Ein neues `ConfigFlash`
/// liest, was ein frueheres geschrieben hat.
#[test]
fn inhalt_bleibt_nach_neustart_erhalten() {
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 123); // dyn_notch_min_hz
    let mut flash = ConfigFlash::new(Model::new());
    assert!(matches!(eeprom::save(&mut flash, &mut cfg), Ok(true)));

    let mut model = Model::new();
    model.flash.clone_from(&flash.regs().flash);
    model.cached.clone_from(&model.flash);
    let flash = ConfigFlash::new(model);
    let mut loaded = Config::new();
    assert!(eeprom::load(flash.image(), &mut loaded).is_ok());
    assert_eq!(loaded.bytes(75), cfg.bytes(75));
}

/// Ein Wort, das im Flash falsch ankommt, faellt beim Pruefen auf.
#[test]
fn falsch_geschriebenes_wort_wird_bemerkt() {
    let mut flash = ConfigFlash::new(Model::new());
    flash.regs().error_on_erase = true; // meldet keinen Fehler, loescht nur nicht
    flash.regs().flash.fill(0);
    let mut cfg = Config::new();
    assert!(eeprom::save(&mut flash, &mut cfg).is_err());
}

#[test]
fn fehlerbits_werden_zugeordnet() {
    for (bits, error) in [
        (0x02, FlashError::Sequence),
        (0x10, FlashError::Protected),
        (0x20, FlashError::Unaligned),
        (0x40, FlashError::Sequence),
        (0x80, FlashError::Sequence),
        (0x100, FlashError::Protected),
    ] {
        let mut flash = ConfigFlash::new(Model::new());
        assert_eq!(flash.begin(), Ok(()));
        flash.regs().sr = bits;
        assert_eq!(flash.write_word(0, 1), Err(error), "{bits:#x}");
    }
}
