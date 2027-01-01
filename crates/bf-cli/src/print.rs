// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

/// Ausgabekanal der CLI. C: `bufWriter_t *cliWriter` mit `bufWriterAppend` und
/// `bufWriterFlush` (`src/main/cli/cli.c:373`).
pub trait Out {
    fn put(&mut self, b: u8);
    fn flush(&mut self);
}

/// C: src/main/cli/cli.c:373 (`cliPrintInternal` / `cliPrint`)
pub fn print(out: &mut dyn Out, text: &str) {
    for byte in text.bytes() {
        out.put(byte);
    }
    out.flush();
}

/// C: src/main/cli/cli.c:390 (`cliPrintLinefeed`)
#[inline(never)]
pub fn print_linefeed(out: &mut dyn Out) {
    print(out, "\r\n");
}

/// C: src/main/cli/cli.c:395 (`cliPrintLine`)
#[inline(never)]
pub fn print_line(out: &mut dyn Out, text: &str) {
    print(out, text);
    print_linefeed(out);
}

/// C: src/main/cli/cli.c:514 (`cliPrintErrorVa`) und `cliPrintError`.
/// Ohne Zeilenende: In C wird nur bei fehlendem `cliWriter` ein Zeilenende
/// nachgesetzt; hier ist der Kanal immer vorhanden. Das folgende Prompt
/// (`\r\n# `) oder ein `print_error_line` liefert das Zeilenende.
/// Präfix: `###ERROR IN <name>: <msg>###`.
#[inline(never)]
pub fn print_error(out: &mut dyn Out, name: &str, msg: &str) {
    print(out, "###ERROR IN ");
    print(out, name);
    print(out, ": ");
    print(out, msg);
    print(out, "###");
}

/// C: src/main/cli/cli.c:549 (`cliPrintErrorLinef`)
#[inline(never)]
pub fn print_error_line(out: &mut dyn Out, name: &str, msg: &str) {
    print_error(out, name, msg);
    print_linefeed(out);
}
