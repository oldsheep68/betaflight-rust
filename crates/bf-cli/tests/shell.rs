// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::print::{print, print_error, print_error_line, print_line, print_linefeed, Out};
use bf_cli::shell::{cmd_help, Cmd, Event, Shell};

struct Capture {
    bytes: Vec<u8>,
    flushes: usize,
}

impl Capture {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            flushes: 0,
        }
    }
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.bytes.push(b);
    }

    fn flush(&mut self) {
        self.flushes += 1;
    }
}

struct Ctx {
    calls: Vec<(String, String)>,
}

fn record_run(ctx: &mut Ctx, _out: &mut dyn Out, name: &str, args: &str) {
    ctx.calls.push((name.to_owned(), args.to_owned()));
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "dump",
            description: "dump settings",
            args: "[diff]",
            run: record_run,
        },
        Cmd {
            name: "exit",
            description: "exit command line interface and reboot (default)",
            args: "[noreboot]",
            run: record_run,
        },
        Cmd {
            name: "get",
            description: "get setting",
            args: "<name>",
            run: record_run,
        },
        Cmd {
            name: "help",
            description: "display command help",
            args: "[search string]",
            run: record_run,
        },
        Cmd {
            name: "timer",
            description: "show/set timers",
            args: "list | show",
            run: record_run,
        },
        Cmd {
            name: "tuning",
            description: "tuning settings",
            args: "",
            run: record_run,
        },
        Cmd {
            name: "version",
            description: "show version",
            args: "",
            run: record_run,
        },
        Cmd {
            name: "vtx",
            description: "vtx channels on switch",
            args: "",
            run: record_run,
        },
    ]
}

fn feed(
    shell: &mut Shell,
    table: &[Cmd<Ctx>],
    ctx: &mut Ctx,
    out: &mut Capture,
    bytes: &[u8],
) -> Vec<Event> {
    let mut events = Vec::new();
    for byte in bytes {
        events.push(shell.push(*byte, table, ctx, out));
    }
    events
}

fn feed_str(
    shell: &mut Shell,
    table: &[Cmd<Ctx>],
    ctx: &mut Ctx,
    out: &mut Capture,
    text: &str,
) -> Vec<Event> {
    feed(shell, table, ctx, out, text.as_bytes())
}

fn assert_bytes(out: &Capture, expected: &str) {
    assert_eq!(out.bytes, expected.as_bytes());
}

fn has_exit(events: &[Event], reboot: bool) -> bool {
    events.contains(&Event::Exit { reboot })
}

fn enter_interactive() -> (Shell, Vec<Cmd<Ctx>>, Ctx, Capture) {
    let mut shell = Shell::new();
    let table = table();
    let ctx = Ctx { calls: Vec::new() };
    let mut out = Capture::new();
    shell.enter(&mut out, true);
    (shell, table, ctx, out)
}

#[test]
fn print_functions() {
    let mut out = Capture::new();
    print(&mut out, "abc");
    assert_bytes(&out, "abc");

    let mut out = Capture::new();
    print_line(&mut out, "abc");
    assert_bytes(&out, "abc\r\n");

    let mut out = Capture::new();
    print_linefeed(&mut out);
    assert_bytes(&out, "\r\n");

    let mut out = Capture::new();
    print_error(&mut out, "input", "UNKNOWN COMMAND, TRY 'HELP'");
    assert_bytes(&out, "###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###");

    let mut out = Capture::new();
    print_error_line(&mut out, "help", "NO MATCHES");
    assert_bytes(&out, "###ERROR IN help: NO MATCHES###\r\n");
}

#[test]
fn enter_interactive_and_unknown_command() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    assert_bytes(
        &out,
        "\r\nEntering CLI Mode, type 'exit' to reboot, or 'help'\r\n\r\n# ",
    );
    out.bytes.clear();
    let events = feed_str(&mut shell, &table, &mut ctx, &mut out, "xyz\n");
    assert_bytes(
        &out,
        "xyz\r\n###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###\r\n# ",
    );
    assert!(ctx.calls.is_empty());
    assert!(!has_exit(&events, true) && !has_exit(&events, false));
}

#[test]
fn dispatch_is_case_insensitive_and_passes_args() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "VeRsIoN  foo bar\n");
    assert_bytes(&out, "VeRsIoN  foo bar\r\n\r\n# ");
    assert_eq!(
        ctx.calls,
        vec![("version".to_owned(), "foo bar".to_owned())]
    );

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "versionX\n");
    assert_bytes(
        &out,
        "versionX\r\n###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###\r\n# ",
    );
    assert_eq!(ctx.calls.len(), 1);

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "get  foo  bar\n");
    assert_eq!(
        ctx.calls.last(),
        Some(&("get".to_owned(), "foo  bar".to_owned()))
    );

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "get#nosave\n");
    assert_bytes(&out, "get#nosave\r\n\r\n# ");
    assert_eq!(ctx.calls.last(), Some(&("get".to_owned(), "".to_owned())));

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "get foo # bar\n");
    assert_bytes(&out, "get foo # bar\r\n\r\n# ");
    assert_eq!(
        ctx.calls.last(),
        Some(&("get".to_owned(), "foo".to_owned()))
    );
}

#[test]
fn leading_trailing_spaces_and_comment() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "   get   foo   \n");
    // Leading spaces are not echoed, trailing spaces are.
    assert_bytes(&out, "get   foo   \r\n\r\n# ");
    assert_eq!(ctx.calls, vec![("get".to_owned(), "foo".to_owned())]);

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "# only comment\n");
    assert_bytes(&out, "# only comment\r\n\r\n# ");
    assert_eq!(ctx.calls.len(), 1);

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "get # nosave\n");
    assert_bytes(&out, "get # nosave\r\n\r\n# ");
    assert_eq!(ctx.calls.last(), Some(&("get".to_owned(), "".to_owned())));
}

#[test]
fn backspace() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed(&mut shell, &table, &mut ctx, &mut out, b"versioX");
    feed(&mut shell, &table, &mut ctx, &mut out, &[127]);
    feed(&mut shell, &table, &mut ctx, &mut out, b"n\r");
    assert_bytes(&out, "versioX\x08 \x08n\r\n\r\n# ");
    assert_eq!(ctx.calls, vec![("version".to_owned(), "".to_owned())]);

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let event = shell.push(127, &table, &mut ctx, &mut out);
    assert_eq!(event, Event::None);
    assert_bytes(&out, "");
    feed(&mut shell, &table, &mut ctx, &mut out, b"ab");
    feed(&mut shell, &table, &mut ctx, &mut out, &[127, 127]);
    assert_bytes(&out, "ab\x08 \x08\x08 \x08");
}

#[test]
fn tab_completion() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    // The table is sorted alphabetically.
    let names: Vec<&str> = table.iter().map(|cmd| cmd.name).collect();
    assert!(names.windows(2).all(|pair| pair[0] <= pair[1]));

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "ver");
    feed(&mut shell, &table, &mut ctx, &mut out, b"\t");
    assert_bytes(&out, "version ");
    feed_str(&mut shell, &table, &mut ctx, &mut out, "\n");
    assert_bytes(&out, "version \r\n\r\n# ");
    assert_eq!(ctx.calls, vec![("version".to_owned(), "".to_owned())]);

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "v");
    feed(&mut shell, &table, &mut ctx, &mut out, b"\t");
    assert_bytes(&out, "v\r\n\x1b[Kversion\tvtx\t\r\n# v");
    feed_str(&mut shell, &table, &mut ctx, &mut out, "\n");
    assert_bytes(
        &out,
        "v\r\n\x1b[Kversion\tvtx\t\r\n# v\r\n###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###\r\n# ",
    );

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "t");
    feed(&mut shell, &table, &mut ctx, &mut out, b"?");
    assert_bytes(&out, "t\r\n\x1b[Ktimer\ttuning\t\r\n# t");

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed(&mut shell, &table, &mut ctx, &mut out, b"\t");
    assert_bytes(
        &out,
        "\r\n\x1b[Kdump\texit\tget\thelp\ttimer\ttuning\tversion\tvtx\t\r\n# ",
    );
}

#[test]
fn buffer_limit_300_chars() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let mut input = vec![b'x'; 300];
    input.push(b'\n');
    feed(&mut shell, &table, &mut ctx, &mut out, &input);
    let expected = format!(
        "{}\r\n###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###\r\n# ",
        "x".repeat(255)
    );
    assert_eq!(out.bytes, expected.as_bytes());
    assert!(ctx.calls.is_empty());
}

#[test]
fn help_direct_and_via_push() {
    let table = table();
    let mut out = Capture::new();
    cmd_help(&table, &mut out, "");
    assert_bytes(
        &out,
        concat!(
            "dump - dump settings\r\n\t[diff]\r\n",
            "exit - exit command line interface and reboot (default)\r\n\t[noreboot]\r\n",
            "get - get setting\r\n\t<name>\r\n",
            "help - display command help\r\n\t[search string]\r\n",
            "timer - show/set timers\r\n\tlist | show\r\n",
            "tuning - tuning settings\r\n",
            "version - show version\r\n",
            "vtx - vtx channels on switch\r\n"
        ),
    );

    let mut out = Capture::new();
    cmd_help(&table, &mut out, "ver");
    assert_bytes(&out, "version - show version\r\n");

    let mut out = Capture::new();
    cmd_help(&table, &mut out, "TIMER");
    assert_bytes(&out, "timer - show/set timers\r\n\tlist | show\r\n");

    // Search in the description.
    let mut out = Capture::new();
    cmd_help(&table, &mut out, "timers");
    assert_bytes(&out, "timer - show/set timers\r\n\tlist | show\r\n");

    let mut out = Capture::new();
    cmd_help(&table, &mut out, "zzz");
    assert_bytes(&out, "###ERROR IN help: NO MATCHES FOR 'zzz'###\r\n");

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "help ver\n");
    assert_bytes(&out, "help ver\r\nversion - show version\r\n\r\n# ");
    assert!(ctx.calls.is_empty());

    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "HELP\n");
    assert_bytes(
        &out,
        concat!(
            "HELP\r\n",
            "dump - dump settings\r\n\t[diff]\r\n",
            "exit - exit command line interface and reboot (default)\r\n\t[noreboot]\r\n",
            "get - get setting\r\n\t<name>\r\n",
            "help - display command help\r\n\t[search string]\r\n",
            "timer - show/set timers\r\n\tlist | show\r\n",
            "tuning - tuning settings\r\n",
            "version - show version\r\n",
            "vtx - vtx channels on switch\r\n",
            "\r\n# "
        ),
    );
    assert!(ctx.calls.is_empty());
}

#[test]
fn exit_and_control_keys() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let events = feed_str(&mut shell, &table, &mut ctx, &mut out, "exit\n");
    assert_bytes(
        &out,
        "exit\r\n\r\n# leaving CLI mode, unsaved changes lost\r\n",
    );
    assert!(has_exit(&events, true));
    assert!(ctx.calls.is_empty());
    let event = shell.push(b'x', &table, &mut ctx, &mut out);
    assert_eq!(event, Event::None);
    assert_bytes(
        &out,
        "exit\r\n\r\n# leaving CLI mode, unsaved changes lost\r\n",
    );

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let events = feed_str(&mut shell, &table, &mut ctx, &mut out, "exit noreboot\n");
    assert_bytes(
        &out,
        "exit noreboot\r\n\r\n# leaving CLI mode, no reboot\r\n",
    );
    assert!(has_exit(&events, false));

    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let events = feed_str(&mut shell, &table, &mut ctx, &mut out, "exit NoReboot\n");
    assert_bytes(
        &out,
        "exit NoReboot\r\n\r\n# leaving CLI mode, no reboot\r\n",
    );
    assert!(has_exit(&events, false));

    // CTRL-D on an empty buffer exits with reboot.
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    let event = shell.push(4, &table, &mut ctx, &mut out);
    assert_eq!(event, Event::Exit { reboot: true });
    assert_bytes(
        &out,
        "\r\nEntering CLI Mode, type 'exit' to reboot, or 'help'\r\n\r\n# ",
    );

    // CTRL-D with content is ignored.
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "v");
    let event = shell.push(4, &table, &mut ctx, &mut out);
    assert_eq!(event, Event::None);
    assert_bytes(&out, "v");
    feed_str(&mut shell, &table, &mut ctx, &mut out, "\n");
    assert_bytes(
        &out,
        "v\r\n###ERROR IN input: UNKNOWN COMMAND, TRY 'HELP'###\r\n# ",
    );

    // CTRL-L clears the screen and prints the prompt.
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    let event = shell.push(12, &table, &mut ctx, &mut out);
    assert_eq!(event, Event::None);
    assert_bytes(&out, "\x1b[2J\x1b[1;1H\r\n# ");
}

#[test]
fn non_interactive() {
    let mut shell = Shell::new();
    let table = table();
    let mut ctx = Ctx { calls: Vec::new() };
    let mut out = Capture::new();
    shell.enter(&mut out, false);
    assert_eq!(out.bytes, vec![0x2]);

    feed_str(&mut shell, &table, &mut ctx, &mut out, "version\n");
    assert_eq!(out.bytes, vec![0x2]);
    assert_eq!(ctx.calls, vec![("version".to_owned(), "".to_owned())]);

    feed_str(&mut shell, &table, &mut ctx, &mut out, "xyz\n");
    assert_bytes(&out, "\x02ERR_CMD_NA: xyz\r\n");

    feed_str(&mut shell, &table, &mut ctx, &mut out, "help ver\n");
    assert_bytes(&out, "\x02ERR_CMD_NA: xyz\r\nversion - show version\r\n");

    let mut input = vec![b'x'; 300];
    input.push(b'\n');
    feed(&mut shell, &table, &mut ctx, &mut out, &input);
    let expected = format!(
        "\x02ERR_CMD_NA: xyz\r\nversion - show version\r\nERR_CMD_NA: {}\r\n",
        "x".repeat(255)
    );
    assert_eq!(out.bytes, expected.as_bytes());

    let event = shell.push(0x3, &table, &mut ctx, &mut out);
    assert_eq!(event, Event::Exit { reboot: false });
    assert_eq!(out.bytes.last(), Some(&0x3));

    let event = shell.push(b'x', &table, &mut ctx, &mut out);
    assert_eq!(event, Event::None);
    assert_eq!(out.bytes.last(), Some(&0x3));

    let mut shell = Shell::new();
    let mut out = Capture::new();
    shell.enter(&mut out, false);
    let events = feed_str(&mut shell, &table, &mut ctx, &mut out, "exit noreboot\n");
    assert_bytes(&out, "\x02\r\n# leaving CLI mode, no reboot\r\n");
    assert!(has_exit(&events, false));
}

#[test]
fn empty_line_prints_nothing() {
    let (mut shell, table, mut ctx, mut out) = enter_interactive();
    out.bytes.clear();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "\r\n\n");
    assert_bytes(&out, "");
}

#[test]
fn input_outside_a_session_is_ignored() {
    // Vor `enter`.
    let table = table();
    let mut shell = Shell::new();
    let mut ctx = Ctx { calls: Vec::new() };
    let mut out = Capture::new();
    feed_str(&mut shell, &table, &mut ctx, &mut out, "version\n");
    assert!(ctx.calls.is_empty());

    // Nach dem Ende der Sitzung.
    shell.enter(&mut out, false);
    feed(&mut shell, &table, &mut ctx, &mut out, &[3]);
    feed_str(&mut shell, &table, &mut ctx, &mut out, "version\n");
    assert!(ctx.calls.is_empty());
}

#[test]
fn delete_is_no_character_when_not_interactive() {
    let table = table();
    let mut shell = Shell::new();
    let mut ctx = Ctx { calls: Vec::new() };
    let mut out = Capture::new();
    shell.enter(&mut out, false);
    feed(&mut shell, &table, &mut ctx, &mut out, b"get a\x7f\x1fb\n");
    assert_eq!(ctx.calls, [("get".to_owned(), "ab".to_owned())]);
}
