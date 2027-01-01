// SPDX-License-Identifier: GPL-3.0-or-later
//! Symboltabelle der Bibliothek: auch modulinterne Namen, die `dlsym` nicht kennt.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

struct Symbol {
    file: String,
    name: String,
    value: isize,
}

#[derive(Clone, Copy)]
pub enum Lib {
    Fc,
    Full,
    /// ExpressLRS: Version 3 oder 4, mit oder ohne Funkbaustein
    Elrs {
        v4: bool,
        chip: bool,
    },
}

impl Lib {
    pub fn path(self) -> &'static str {
        match self {
            Lib::Fc => concat!(env!("OUT_DIR"), "/bf_fc.so"),
            Lib::Full => concat!(env!("OUT_DIR"), "/bf_full.so"),
            Lib::Elrs { v4, chip } => match (v4, chip) {
                (false, true) => concat!(env!("OUT_DIR"), "/bf_elrs3.so"),
                (true, true) => concat!(env!("OUT_DIR"), "/bf_elrs4.so"),
                (false, false) => concat!(env!("OUT_DIR"), "/bf_elrs3_link.so"),
                (true, false) => concat!(env!("OUT_DIR"), "/bf_elrs4_link.so"),
            },
        }
    }
    fn number(self) -> usize {
        match self {
            Lib::Fc => 0,
            Lib::Full => 1,
            Lib::Elrs { v4, chip } => 2 + usize::from(v4) + 2 * usize::from(chip),
        }
    }
}

fn table(lib: Lib) -> &'static [Symbol] {
    static TABLES: [OnceLock<Vec<Symbol>>; 6] = [const { OnceLock::new() }; 6];
    let (table, path) = (&TABLES[lib.number()], lib.path());
    table.get_or_init(|| {
        parse(&std::fs::read(path).expect("Bibliothek")).expect("ELF64 mit .symtab")
    })
}

fn num(b: &[u8], at: usize, len: usize) -> Option<usize> {
    let bytes = b.get(at..at + len)?;
    Some(bytes.iter().rev().fold(0, |n, x| n << 8 | *x as usize))
}

fn text(b: &[u8], at: usize) -> Option<String> {
    let rest = b.get(at..)?;
    let end = rest.iter().position(|c| *c == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

fn parse(b: &[u8]) -> Option<Vec<Symbol>> {
    let (shoff, shnum) = (num(b, 0x28, 8)?, num(b, 0x3c, 2)?);
    let section = |i: usize, field: usize, len: usize| num(b, shoff + i * 64 + field, len);
    let symtab = (0..shnum).find(|i| section(*i, 4, 4) == Some(2))?;
    let strtab = section(section(symtab, 40, 4)?, 24, 8)?;
    let (start, size) = (section(symtab, 24, 8)?, section(symtab, 32, 8)?);
    let mut file = String::new();
    let mut out = Vec::new();
    for at in (start..start + size).step_by(24) {
        let name = text(b, strtab + num(b, at, 4)?)?;
        match b.get(at + 4)? & 15 {
            4 => file = name,
            1 | 2 => out.push(Symbol {
                file: file.clone(),
                name,
                value: num(b, at + 8, 8)? as isize,
            }),
            _ => {}
        }
    }
    Some(out)
}

/// Adresse relativ zum Anfang der Bibliothek. Tests fragen dieselben Namen tausendfach ab, deshalb gemerkt.
pub fn find(lib: Lib, name: &str) -> isize {
    thread_local! {
        static KNOWN: RefCell<HashMap<(usize, String), isize>> = RefCell::default();
    }
    let key = (lib.number(), name.to_owned());
    if let Some(value) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return value;
    }
    let value = search(lib, name);
    KNOWN.with_borrow_mut(|known| known.insert(key, value));
    value
}

fn search(lib: Lib, name: &str) -> isize {
    let (file, short) = name.split_once(':').unwrap_or(("", name));
    let hits: Vec<&Symbol> = table(lib)
        .iter()
        .filter(|s| file.is_empty() || s.file == file)
        // `static` innerhalb einer Funktion heisst in der Tabelle `name.123`.
        .filter(|s| {
            s.name.strip_prefix(short).is_some_and(|rest| {
                rest.is_empty()
                    || rest
                        .strip_prefix('.')
                        .is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit()))
            })
        })
        .collect();
    match hits[..] {
        [] => panic!("C-Symbol fehlt: {name}"),
        [one] => one.value,
        _ => panic!(
            "C-Symbol mehrdeutig: {name} in {:?}",
            hits.iter()
                .map(|s| format!("{}:{}", s.file, s.name))
                .collect::<Vec<_>>()
        ),
    }
}
