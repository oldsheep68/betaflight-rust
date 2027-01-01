// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Grundgerüst der Abschnitte von `dump` und `diff` und der Befehle, die sie anzeigen.

use crate::print::{print, print_error, print_error_line, print_line, print_linefeed, Out};
use bf_config::pg::Config;
use bf_config::view::PgView;
use core::fmt::{self, Write};

struct Text<'a>(&'a mut dyn Out);

impl Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            self.0.put(b);
        }
        Ok(())
    }
}

/// C: `cliPrintf`. Aufruf: `printf(out, format_args!("led {i}"))`
pub fn printf(out: &mut dyn Out, text: fmt::Arguments) {
    let _ = Text(out).write_fmt(text);
    out.flush();
}

/// C: `cliPrintLinef`
pub fn printf_line(out: &mut dyn Out, text: fmt::Arguments) {
    printf(out, text);
    print_linefeed(out);
}

/// C: `cliPrintHashLine`
pub fn hash_line(out: &mut dyn Out, text: &str) {
    print(out, "\r\n# ");
    print_line(out, text);
}

/// C: `cliPrintErrorLinef` mit Argumenten
pub fn errorf_line(out: &mut dyn Out, name: &str, text: fmt::Arguments) {
    print(out, "###ERROR IN ");
    print(out, name);
    print(out, ": ");
    printf(out, text);
    print_line(out, "###");
}

/// C: `cliShowParseError`
pub fn parse_error(out: &mut dyn Out, name: &str) {
    print_error_line(out, name, "PARSING FAILED");
}

/// C: `cliShowInvalidArgumentCountError`
pub fn count_error(out: &mut dyn Out, name: &str) {
    print_error_line(out, name, "INVALID ARGUMENT COUNT");
}

/// C: `cliShowArgumentRangeError`; `what` leer entspricht `NULL`
pub fn range_error(out: &mut dyn Out, name: &str, what: &str, min: i32, max: i32) {
    if what.is_empty() {
        print_error(out, name, "ARGUMENT OUT OF RANGE");
        print_linefeed(out);
    } else {
        errorf_line(
            out,
            name,
            format_args!("{what} NOT BETWEEN {min} AND {max}"),
        );
    }
}

/// C: `atoi` auf dem STM32: Leerzeichen, Vorzeichen, Ziffern; sonst 0. Zu grosse Werte sättigen.
pub fn atoi(text: &str) -> i32 {
    let t = text.trim_start_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']);
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let mut value = 0i64;
    for b in digits.bytes().take_while(u8::is_ascii_digit) {
        value = (value * 10 + i64::from(b - b'0')).min(1 << 31);
    }
    let value = if negative { -value } else { value };
    value.min(i64::from(i32::MAX)) as i32
}

/// C: `nextArg`: Text nach dem nächsten Leerzeichen; `None`, wenn keines folgt.
pub fn next_arg(text: &str) -> Option<&str> {
    let at = text.find(' ')?;
    Some(text[at..].trim_start_matches(' '))
}

/// Ausgabe eines Abschnitts. C: `dumpMask` mit `DO_DIFF`, `SHOW_DEFAULTS`, `HIDE_UNUSED` und dem Unterschied
/// zwischen Dump (Vergleich mit Standardwerten) und Einzelbefehl (`default… == NULL`).
pub struct Dump<'o> {
    pub out: &'o mut dyn Out,
    pub diff: bool,
    pub show_defaults: bool,
    pub hide_unused: bool,
    pub with_defaults: bool,
}

impl<'o> Dump<'o> {
    /// Einzelbefehl ohne Argument: `printX(DUMP_MASTER, …, NULL, NULL)`
    pub fn command(out: &'o mut dyn Out) -> Self {
        Self {
            out,
            diff: false,
            show_defaults: false,
            hide_unused: false,
            with_defaults: false,
        }
    }

    /// Standardwert zum Vergleich; `None`, wo C `NULL` übergibt.
    pub fn default_of<T: PgView>(&self, cfg: &Config, element: usize) -> Option<T> {
        if self.with_defaults {
            cfg.default_at::<T>(element)
        } else {
            None
        }
    }

    /// C: `cliPrintSectionHeading`. Gibt die Überschrift zurück, solange sie noch fehlt:
    /// `heading = d.heading(heading, !equal);`
    pub fn heading(
        &mut self,
        heading: Option<&'static str>,
        changed: bool,
    ) -> Option<&'static str> {
        match heading {
            Some(text) if !self.diff || changed => {
                hash_line(self.out, text);
                None
            }
            other => other,
        }
    }

    /// C: `cliDumpPrintLinef`. `true`: Zeile gedruckt.
    pub fn line(&mut self, equal: bool, text: fmt::Arguments) -> bool {
        let shown = !(self.diff && equal);
        if shown {
            printf_line(self.out, text);
        }
        shown
    }

    /// C: `cliDefaultPrintLinef`: Standardwert als Kommentar mit `#` davor
    pub fn default_line(&mut self, equal: bool, text: fmt::Arguments) -> bool {
        let shown = self.show_defaults && !equal;
        if shown {
            self.out.put(b'#');
            printf_line(self.out, text);
        }
        shown
    }
}
