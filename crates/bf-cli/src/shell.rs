// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

pub use crate::print::Out;
use crate::print::{print, print_error, print_line, print_linefeed};

/// C: src/main/cli/cli.h:36 (`CLI_IN_BUFFER_SIZE`)
pub const IN_BUFFER_SIZE: usize = 256;

/// C: `clicmd_t` (`src/main/cli/cli.c`): Name, Beschreibung, Argumente und
/// Aufruf. Leere `description` / `args` entsprechen `NULL` im C-Original.
pub struct Cmd<C> {
    pub name: &'static str,
    pub description: &'static str,
    pub args: &'static str,
    pub run: fn(&mut C, &mut dyn Out, name: &str, args: &str),
}

/// C: `cliMode` (`src/main/cli/cli.c:9133`): `Exit` beendet die Sitzung,
/// `None` laesst sie offen.
#[derive(PartialEq, Debug)]
pub enum Event {
    None,
    Exit { reboot: bool },
}

/// Zeilenpuffer wie `cliBuffer` / `bufferIndex` (`src/main/cli/cli.c:199`),
/// plus `cliInteractive` und `cliMode`.
pub struct Shell {
    buffer: [u8; IN_BUFFER_SIZE],
    buffer_index: usize,
    interactive: bool,
    active: bool,
}

impl Shell {
    pub fn new() -> Self {
        Self {
            buffer: [0; IN_BUFFER_SIZE],
            buffer_index: 0,
            interactive: false,
            active: false,
        }
    }

    /// C: src/main/cli/cli.c:9160 (`cliEnter`)
    pub fn enter(&mut self, out: &mut dyn Out, interactive: bool) {
        self.interactive = interactive;
        self.active = true;
        self.clear_input_buffer();
        if interactive {
            print_line(
                out,
                "\r\nEntering CLI Mode, type 'exit' to reboot, or 'help'",
            );
            cli_prompt(out);
        } else {
            // Start of text (STX), initiating flow control.
            out.put(0x2);
        }
    }

    /// C: src/main/cli/cli.c:9100 (`cliProcess`): ein Byte. Die 2000-ms-
    /// Zeitgrenze im nicht interaktiven Betrieb prueft der Aufrufer.
    pub fn push<C>(&mut self, byte: u8, table: &[Cmd<C>], ctx: &mut C, out: &mut dyn Out) -> Event {
        if !self.active {
            return Event::None;
        }
        if self.interactive {
            self.process_character_interactive(byte, table, ctx, out)
        } else if byte == 0x3 {
            // CTRL-C (ETX), terminating flow control.
            out.put(0x3);
            self.exit(out, false)
        } else {
            self.process_character(byte, table, ctx, out)
        }
    }

    /// C: src/main/cli/cli.c:351 (`cliClearInputBuffer`)
    fn clear_input_buffer(&mut self) {
        self.buffer.fill(0);
        self.buffer_index = 0;
    }

    /// C: src/main/cli/cli.c:9133 (`cliExit`)
    fn exit(&mut self, out: &mut dyn Out, reboot: bool) -> Event {
        out.flush();
        self.clear_input_buffer();
        self.active = false;
        self.interactive = false;
        Event::Exit { reboot }
    }

    /// C: src/main/cli/cli.c:8970 (`processCharacter`)
    fn process_character<C>(
        &mut self,
        byte: u8,
        table: &[Cmd<C>],
        ctx: &mut C,
        out: &mut dyn Out,
    ) -> Event {
        if self.buffer_index > 0 && (byte == b'\n' || byte == b'\r') {
            if self.interactive {
                // Echo new line back to terminal.
                print_linefeed(out);
            }

            // Strip comment starting with `#` from line.
            if let Some(pos) = self.buffer[..self.buffer_index]
                .iter()
                .position(|&b| b == b'#')
            {
                self.buffer_index = pos;
            }

            // Strip trailing whitespace (spaces only, as in C).
            while self.buffer_index > 0 && self.buffer.get(self.buffer_index - 1) == Some(&b' ') {
                self.buffer_index -= 1;
            }

            let line_len = self.buffer_index;
            if line_len > 0 {
                let found = table.iter().find_map(|cmd| {
                    check_command(&self.buffer[..line_len], cmd.name)
                        .map(|args_start| (cmd, args_start))
                });
                match found {
                    Some((cmd, args_start)) => {
                        let args = core::str::from_utf8(&self.buffer[args_start..line_len])
                            .unwrap_or_default();
                        if cmd.name.eq_ignore_ascii_case("help") {
                            // `help` needs the table, which `run` does not receive.
                            cmd_help(table, out, args);
                        } else if cmd.name.eq_ignore_ascii_case("exit") {
                            // `cliExitCmd`: reboot unless the argument is `noreboot`.
                            let reboot = !args.eq_ignore_ascii_case("noreboot");
                            print(out, "\r\n# ");
                            print_line(
                                out,
                                if reboot {
                                    "leaving CLI mode, unsaved changes lost"
                                } else {
                                    "leaving CLI mode, no reboot"
                                },
                            );
                            return self.exit(out, reboot);
                        } else {
                            let run = cmd.run;
                            let name = cmd.name;
                            run(ctx, out, name, args);
                        }
                    }
                    None => {
                        let line =
                            core::str::from_utf8(&self.buffer[..line_len]).unwrap_or_default();
                        if self.interactive {
                            print_error(out, "input", "UNKNOWN COMMAND, TRY 'HELP'");
                        } else {
                            print(out, "ERR_CMD_NA: ");
                            print_line(out, line);
                        }
                    }
                }
            }

            self.clear_input_buffer();

            // Prompt if in interactive mode.
            if self.interactive {
                cli_prompt(out);
            }
            Event::None
        } else if self.buffer_index < IN_BUFFER_SIZE - 1 && (32..=126).contains(&byte) {
            if self.buffer_index == 0 && byte == b' ' {
                return Event::None; // Ignore leading spaces.
            }
            if let Some(slot) = self.buffer.get_mut(self.buffer_index) {
                *slot = byte;
                self.buffer_index += 1;
            }

            // Echo the character if interactive.
            if self.interactive {
                out.put(byte);
            }
            Event::None
        } else {
            Event::None
        }
    }

    /// C: src/main/cli/cli.c:9020 (`processCharacterInteractive`)
    fn process_character_interactive<C>(
        &mut self,
        byte: u8,
        table: &[Cmd<C>],
        ctx: &mut C,
        out: &mut dyn Out,
    ) -> Event {
        if byte == b'\t' || byte == b'?' {
            // Do tab completion.
            let start_index = self.buffer_index;
            let mut pstart: Option<usize> = None;
            let mut pend: Option<usize> = None;
            for (index, cmd) in table.iter().enumerate() {
                if self.buffer_index > 0
                    && !prefix_matches(cmd.name, &self.buffer[..self.buffer_index])
                {
                    continue;
                }
                if pstart.is_none() {
                    pstart = Some(index);
                }
                pend = Some(index);
            }
            if let (Some(start), Some(end)) = (pstart, pend) {
                while self.buffer_index < IN_BUFFER_SIZE - 1 {
                    let start_byte = byte_at(table[start].name, self.buffer_index);
                    let end_byte = byte_at(table[end].name, self.buffer_index);
                    if start_byte != end_byte {
                        break;
                    }
                    if start_byte == 0 {
                        // Unambiguous -- append a space.
                        if self.buffer_index < IN_BUFFER_SIZE - 2 {
                            if let Some(slot) = self.buffer.get_mut(self.buffer_index) {
                                *slot = b' ';
                            }
                            self.buffer_index += 1;
                            if let Some(slot) = self.buffer.get_mut(self.buffer_index) {
                                *slot = 0;
                            }
                        }
                        break;
                    }
                    if let Some(slot) = self.buffer.get_mut(self.buffer_index) {
                        *slot = start_byte;
                    }
                    self.buffer_index += 1;
                }
            }
            if self.buffer_index == 0 || pstart != pend {
                // Print list of ambiguous matches.
                if let (Some(start), Some(end)) = (pstart, pend) {
                    print(out, "\r\n\x1b[K");
                    for cmd in table.iter().take(end + 1).skip(start) {
                        print(out, cmd.name);
                        out.put(b'\t');
                    }
                    cli_prompt(out);
                    for index in 0..self.buffer_index {
                        if let Some(byte) = self.buffer.get(index) {
                            out.put(*byte);
                        }
                    }
                    return Event::None;
                }
            }
            for index in start_index..self.buffer_index {
                if let Some(byte) = self.buffer.get(index) {
                    out.put(*byte);
                }
            }
            Event::None
        } else if self.buffer_index == 0 && byte == 4 {
            // CTRL-D.
            self.exit(out, true)
        } else if byte == 12 {
            // NewPage / CTRL-L: clear screen.
            print(out, "\x1b[2J\x1b[1;1H");
            cli_prompt(out);
            Event::None
        } else if byte == 127 {
            // Backspace.
            if self.buffer_index > 0 {
                self.buffer_index -= 1;
                if let Some(slot) = self.buffer.get_mut(self.buffer_index) {
                    *slot = 0;
                }
                print(out, "\x08 \x08");
            }
            Event::None
        } else {
            self.process_character(byte, table, ctx, out)
        }
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

/// C: src/main/cli/cli.c:1145 (`cliPrompt`)
fn cli_prompt(out: &mut dyn Out) {
    print(out, "\r\n# ");
}

/// C: src/main/cli/cli.c:4421 (`checkCommand`): Befehlsname muss
/// gross-/kleinschreibungsunabhaengig stimmen und von einem Leerzeichen
/// (oder dem Zeilenende) gefolgt sein. Rueckgabe: Start der Argumente
/// nach dem Trennzeichen und nach `skipSpace`.
pub(crate) fn check_command(line: &[u8], name: &str) -> Option<usize> {
    if name.len() > line.len() || !bytes_eq_ignore_case(&line[..name.len()], name.as_bytes()) {
        return None;
    }
    if line.len() == name.len() {
        return Some(name.len());
    }
    let separator = match line.get(name.len()) {
        Some(byte) => *byte,
        None => return None,
    };
    if !matches!(separator, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        return None;
    }
    let mut start = name.len() + 1;
    while line.get(start) == Some(&b' ') {
        start += 1;
    }
    Some(start)
}

fn bytes_eq_ignore_case(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn prefix_matches(name: &str, buffer: &[u8]) -> bool {
    buffer.len() <= name.len() && bytes_eq_ignore_case(buffer, &name.as_bytes()[..buffer.len()])
}

fn byte_at(text: &str, index: usize) -> u8 {
    match text.as_bytes().get(index) {
        Some(byte) => *byte,
        None => 0,
    }
}

fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let hay = haystack.as_bytes();
    let needle_bytes = needle.as_bytes();
    for start in 0..=(hay.len() - needle.len()) {
        if let Some(window) = hay.get(start..start + needle.len()) {
            if bytes_eq_ignore_case(window, needle_bytes) {
                return true;
            }
        }
    }
    false
}

/// C: src/main/cli/cli.c:8960 (`cliHelp`): sucht in Name und Beschreibung,
/// gross-/kleinschreibungsunabhaengig. Leere `args` gibt alle Befehle aus.
/// Die Tabelle ist alphabetisch sortiert.
#[inline(never)]
pub fn cmd_help<C>(table: &[Cmd<C>], out: &mut dyn Out, args: &str) {
    let mut any_matches = false;
    for cmd in table {
        let print_entry = if args.is_empty() {
            true
        } else {
            contains_case_insensitive(cmd.name, args)
                || (!cmd.description.is_empty() && contains_case_insensitive(cmd.description, args))
        };
        if print_entry {
            any_matches = true;
            print(out, cmd.name);
            if !cmd.description.is_empty() {
                print(out, " - ");
                print(out, cmd.description);
            }
            if !cmd.args.is_empty() {
                print(out, "\r\n\t");
                print(out, cmd.args);
            }
            print_linefeed(out);
        }
    }
    if !args.is_empty() && !any_matches {
        // `cliPrintErrorLinef(cmdName, "NO MATCHES FOR '%s'", cmdline)`.
        print(out, "###ERROR IN ");
        print(out, "help");
        print(out, ": NO MATCHES FOR '");
        print(out, args);
        print(out, "'###");
        print_linefeed(out);
    }
}
