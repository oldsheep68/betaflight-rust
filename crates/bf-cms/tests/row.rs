// SPDX-License-Identifier: GPL-3.0-or-later
//! Eine Menüzeile gegen das C-Original: Zeichnen und Rückgabe gegen `cmsDrawMenuEntry`,
//! der Wert nach jeder Taste gegen die Rechnung aus `cmsHandleKey` (mit C-FIX(F-098)),
//! dazu Aufteilung, Sperrung durch die vereinfachten Regler und übersprungene Zeilen.
//!
//! Die Tabelle unten bildet je eine Zeile jeder Art nach, wie sie in echten Menüs steht
//! (Texte, Arten, Grenzen und Schritte aus `cms_menu_*.c`); die Werte liegen in `config`.

mod common;

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicU32, Ordering};

use bf_cms::menu::{
    flag, At, Ctx, Entry, Exit, Flow, Info, Kind, Menu, MenuScreen, Names, Num, Requests,
};
use bf_cms::menus::{active_pid, active_pid_mut, State};
use bf_cms::row::{change, draw_value, layout, locked, skippable, write, Edit, Key, Layout, Row};
use bf_cms::Text;
use bf_config::gen_pg::{
    BoardAlignment, GyroConfig, OsdElementConfig, PidProfiles, ServoParams, SystemConfig, PG_META,
};
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use common::TestMenu;

/// Arten einer Zeile. C: `OSD_MenuElement` in cms_types.h
const OME_LABEL: u16 = 0;
const OME_BACK: u16 = 1;
const OME_OSD_EXIT: u16 = 2;
const OME_SUBMENU: u16 = 3;
const OME_FUNCALL: u16 = 4;
const OME_BOOL: u16 = 5;
const OME_INT8: u16 = 6;
const OME_UINT8: u16 = 7;
const OME_UINT16: u16 = 8;
const OME_INT16: u16 = 9;
const OME_UINT32: u16 = 10;
const OME_INT32: u16 = 11;
const OME_STRING: u16 = 12;
const OME_FLOAT: u16 = 13;
const OME_VISIBLE: u16 = 14;
const OME_TAB: u16 = 15;

/// Marken zur Laufzeit. C: `PRINT_VALUE`, `PRINT_LABEL`, `OPTSTRING`, `SCROLLING_TICKER`
const PRINT_VALUE: u16 = 0x0020;
const PRINT_LABEL: u16 = 0x0040;
const OPTSTRING: u16 = 0x0100;
const SCROLLING_TICKER: u16 = 0x0400;

/// C: `OSD_Entry` (mit PTR_PACKING gepackt)
#[repr(C, packed)]
struct OsdEntry {
    text: *const c_char,
    flags: u16,
    func: *const c_void,
    data: *mut c_void,
}

/// C: `OSD_UINT8_t` und Verwandte
#[repr(C)]
struct CU8 {
    val: *mut u8,
    min: u8,
    max: u8,
    step: u8,
}
#[repr(C)]
struct CI8 {
    val: *mut i8,
    min: i8,
    max: i8,
    step: i8,
}
#[repr(C)]
struct CU16 {
    val: *mut u16,
    min: u16,
    max: u16,
    step: u16,
}
#[repr(C)]
struct CI16 {
    val: *mut i16,
    min: i16,
    max: i16,
    step: i16,
}
#[repr(C)]
struct CU32 {
    val: *mut u32,
    min: u32,
    max: u32,
    step: u32,
}
#[repr(C)]
struct CI32 {
    val: *mut i32,
    min: i32,
    max: i32,
    step: i32,
}
/// C: `OSD_FLOAT_t`
#[repr(C)]
struct CFloat {
    val: *mut u8,
    min: u8,
    max: u8,
    step: u8,
    multipler: u16,
}
/// C: `OSD_TAB_t`
#[repr(C)]
struct CTab {
    val: *mut u8,
    max: u8,
    names: *const *const c_char,
}

/// Untermenü für die Zeilen, die eins öffnen. C: `cmsMenuChange` als `func`
static SUB_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[],
};

/// Zähler für `changed`. C: `p->func` bei Werten
static CHANGED: AtomicU32 = AtomicU32::new(0);

fn count_changed(_: &mut Ctx, _: &mut dyn MenuScreen) {
    CHANGED.fetch_add(1, Ordering::Relaxed);
}

fn noop_flow(_: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    Flow::Stay
}

// Werte in `config`, wie die echten Menüs sie lesen. Lebensdauern wie im Typ `At<T>`.
fn at_bool<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).vbat_sag_compensation
}
fn at_u8<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_0_P
}
fn at_i8<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i8 {
    &mut ctx.config.get_at_mut::<ServoParams>(0).rate
}
fn at_u16<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut active_pid_mut(ctx.config).pid_0_F
}
fn at_i16<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.config.get_at_mut::<ServoParams>(0).min
}
fn at_u32<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.config.get_at_mut::<ServoParams>(0).reversedSources
}
fn at_i32<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i32 {
    &mut ctx.config.get_mut::<BoardAlignment>().rollDegrees
}
fn at_float<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).simplified_d_gain
}
fn at_tab<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).simplified_pids_mode
}
fn at_visible<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.config.get_mut::<OsdElementConfig>().item_pos[0]
}

fn get_visible(c: &Config) -> u16 {
    c.get::<OsdElementConfig>().item_pos[0]
}
fn set_visible(c: &mut Config, v: u16) {
    c.get_mut::<OsdElementConfig>().item_pos[0] = v;
}

// Texte, die erst zur Laufzeit feststehen. C: `func` bei `OPTSTRING`, `data` bei `OME_String`.
fn say_one(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"1");
}
fn say_vtx(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"VTX");
}
fn say_ok(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"OK");
}
fn say_s4(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"1234");
}
fn say_s12(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"abcdefghijkl");
}
fn say_s16(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"abcdefghijklmnop");
}
fn say_s5(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"ab\x01cd");
}
/// Name der Auswahl: `val` Zeichen, abwechselnd A..Z. C: `ptr->names[*ptr->val]`
fn tab_name(_: &Ctx, val: u8, out: &mut Text) {
    for i in 0..val {
        out.push(b'A' + i % 26);
    }
}

/// Beide Seiten: C mit eigenem Bildschirm und Konfiguration, Rust mit [`TestMenu`].
struct Rig {
    fc: Fc,
    port: *mut c_void,
    /// Zeichenpuffer des C-Bildschirms. C: `bf_screen_cells` in platform.c
    cells: *const [[[u8; 64]; 32]; 2],
    c_draw: extern "C" fn(*mut c_void, *const OsdEntry, u8, bool, *mut u16, *mut [u8; 2]) -> i32,
    c_write: extern "C" fn(*mut c_void, u8, u8, u8, *const c_char) -> i32,
    config: Config,
    state: State,
    info: Info<'static>,
    ask: Requests,
    screen: TestMenu,
    layout: Layout,
    /// Summen, damit die Vergleiche nicht leer laufen: gezeichnete Zeichen und weitester Ticker.
    drawn: u32,
    max_shift: u8,
}

impl Rig {
    /// Startet C mit einem Bildschirm von `cols` x `rows` und stellt die Aufteilung ein.
    fn new(cols: u8, rows: u8) -> Self {
        let config = test_config();
        let fc = Fc::full();
        fc.boot(&config);
        fc.call("cmsInit");
        fc.screen_init(cols, rows);
        fc.write("bf_screen_counts", true);
        fc.set_time(2_000_000);
        let lay = layout((cols, rows), false);
        fc.write("cms.c:smallScreen", lay.small);
        fc.write("cms.c:leftMenuColumn", lay.left);
        fc.write("cms.c:rightMenuColumn", lay.right);
        // SAFETY: Signaturen aus platform.c und cms.c (mit C-FIX(F-097): uint16_t *flags).
        let (port, cells, c_draw, c_write) = unsafe {
            (
                fc.func::<extern "C" fn() -> *mut c_void>("bf_screen_port")(),
                fc.func::<extern "C" fn() -> *const [[[u8; 64]; 32]; 2]>("bf_screen_cells")(),
                fc.func::<extern "C" fn(
                    *mut c_void,
                    *const OsdEntry,
                    u8,
                    bool,
                    *mut u16,
                    *mut [u8; 2],
                ) -> i32>("cms.c:cmsDrawMenuEntry"),
                fc.func::<extern "C" fn(*mut c_void, u8, u8, u8, *const c_char) -> i32>(
                    "cms.c:cmsDisplayWrite",
                ),
            )
        };
        Self {
            fc,
            port,
            cells,
            c_draw,
            c_write,
            config,
            state: State::default(),
            info: Info::default(),
            ask: Requests::default(),
            screen: TestMenu::new(cols, rows),
            layout: lay,
            drawn: 0,
            max_shift: 0,
        }
    }

    fn clear(&mut self) {
        self.fc.call("bf_screen_clear");
        self.screen.cells.fill((b' ', 0));
    }

    /// Zeichnet auf beiden Seiten und vergleicht Rückgabe, Zellen, Marken und Ticker.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        entry: &Entry,
        c_entry: &OsdEntry,
        y: u8,
        selected: bool,
        row: &mut Row,
        edit: &Edit,
        c_flags: &mut u16,
        ticker: &mut [u8; 2],
    ) {
        let millis = (self.fc.time() / 1000) as u32;
        let r_cnt = {
            let Self {
                config,
                state,
                info,
                ask,
                screen,
                layout,
                ..
            } = self;
            let mut ctx = Ctx {
                config,
                state,
                info,
                ask,
                cleared: false,
                no_save: false,
            };
            draw_value(
                entry, layout, y, selected, row, edit, millis, &mut ctx, screen,
            )
        };
        // Signatur aus cms.c; die Zeiger bleiben während des Aufrufs gültig.
        let c_cnt = (self.c_draw)(self.port, c_entry, y, selected, c_flags, ticker);
        assert_eq!(r_cnt, c_cnt as u32, "Rückgabe bei «{}»", entry.text);
        self.drawn += r_cnt;
        self.max_shift = self.max_shift.max(row.shift);
        self.compare_cells(entry.text);
        assert_eq!(
            row.value,
            *c_flags & PRINT_VALUE != 0,
            "PRINTVALUE bei «{}»",
            entry.text
        );
        assert_eq!(
            row.label,
            *c_flags & PRINT_LABEL != 0,
            "PRINTLABEL bei «{}»",
            entry.text
        );
        assert_eq!(
            row.scroll,
            *c_flags & SCROLLING_TICKER != 0,
            "Ticker-Marke bei «{}»",
            entry.text
        );
        assert_eq!(
            (row.loops, row.shift),
            (ticker[0], ticker[1]),
            "Ticker bei «{}»",
            entry.text
        );
    }

    /// Alle Zellen gegen den Bildschirm von C.
    fn compare_cells(&self, what: &str) {
        // SAFETY: platform.c hält 2 mal 32 mal 64 Byte bereit; die Bibliothek lebt so lange wie `self`.
        let c = unsafe { &*self.cells };
        let cols = usize::from(self.screen.cols);
        for (y, row) in self.screen.cells.chunks(cols).enumerate() {
            for (x, &got) in row.iter().enumerate() {
                assert_eq!(got, (c[0][y][x], c[1][y][x]), "Zelle {x},{y} bei {what}");
            }
        }
    }

    /// Eine Taste auf der Rust-Seite.
    fn change_rust(&mut self, entry: &Entry, key: Key, row: &mut Row, edit: &mut Edit) {
        let Self {
            config,
            state,
            info,
            ask,
            screen,
            ..
        } = self;
        let mut ctx = Ctx {
            config,
            state,
            info,
            ask,
            cleared: false,
            no_save: false,
        };
        change(entry, key, row, edit, &mut ctx, screen);
    }
}

/// Zeichnet eine Zeile dreimal: mit Wert, ohne Marke, mit Wert und Label-Marke.
fn draw_case(rig: &mut Rig, entry: &Entry, c_entry: &OsdEntry, y: u8, selected: bool, edit: &Edit) {
    for (value, label) in [(true, false), (false, false), (true, true)] {
        let mut row = Row {
            value,
            label,
            ..Row::default()
        };
        let mut c_flags =
            (if value { PRINT_VALUE } else { 0 }) | (if label { PRINT_LABEL } else { 0 });
        let mut ticker = [0u8; 2];
        rig.clear();
        rig.draw(
            entry,
            c_entry,
            y,
            selected,
            &mut row,
            edit,
            &mut c_flags,
            &mut ticker,
        );
    }
}

#[test]
fn write_matches_c() {
    let mut rig = Rig::new(30, 16);
    let cases: &[&[u8]] = &[
        b"",
        b"abc",
        b"ABC xyz",
        b"ab\x01\x1f\x7f\x80z",
        b"0123456789abcdefghij",
        b"0123456789abcdefghijklmnopqrstuvwxyz0123456789",
    ];
    for text in cases {
        for x in [0u8, 25] {
            rig.clear();
            let r = write(&mut rig.screen, x, 3, text);
            let c_text = CString::new(text.to_vec()).expect("Text ohne 0");
            // Signatur aus cms.c; der Text lebt bis nach dem Aufruf.
            let c = (rig.c_write)(rig.port, x, 3, 0, c_text.as_ptr());
            assert_eq!(r, c as u32, "Länge bei {text:?} ab Spalte {x}");
            rig.compare_cells("write");
        }
    }
}

#[test]
fn layout_fixed() {
    // (Spalten, Zeilen, Vollbild) -> feste Erwartung aus cms.c:945 (cmsMenuOpen)
    let cases: [((u8, u8), bool, Layout); 18] = [
        (
            (13, 16),
            false,
            Layout {
                small: true,
                left: 0,
                right: 13,
                items: 8,
                lines: 2,
            },
        ),
        (
            (13, 16),
            true,
            Layout {
                small: true,
                left: 0,
                right: 13,
                items: 16,
                lines: 2,
            },
        ),
        (
            (17, 16),
            false,
            Layout {
                small: true,
                left: 0,
                right: 17,
                items: 8,
                lines: 2,
            },
        ),
        (
            (17, 16),
            true,
            Layout {
                small: true,
                left: 0,
                right: 17,
                items: 16,
                lines: 2,
            },
        ),
        (
            (18, 16),
            false,
            Layout {
                small: false,
                left: 2,
                right: 16,
                items: 14,
                lines: 1,
            },
        ),
        (
            (18, 16),
            true,
            Layout {
                small: false,
                left: 0,
                right: 18,
                items: 16,
                lines: 1,
            },
        ),
        (
            (21, 16),
            false,
            Layout {
                small: false,
                left: 2,
                right: 19,
                items: 14,
                lines: 1,
            },
        ),
        (
            (21, 16),
            true,
            Layout {
                small: false,
                left: 0,
                right: 21,
                items: 16,
                lines: 1,
            },
        ),
        (
            (30, 16),
            false,
            Layout {
                small: false,
                left: 2,
                right: 28,
                items: 14,
                lines: 1,
            },
        ),
        (
            (30, 16),
            true,
            Layout {
                small: false,
                left: 0,
                right: 30,
                items: 16,
                lines: 1,
            },
        ),
        (
            (31, 16),
            false,
            Layout {
                small: false,
                left: 2,
                right: 28,
                items: 14,
                lines: 1,
            },
        ),
        (
            (31, 16),
            true,
            Layout {
                small: false,
                left: 0,
                right: 31,
                items: 16,
                lines: 1,
            },
        ),
        (
            (53, 16),
            false,
            Layout {
                small: false,
                left: 13,
                right: 39,
                items: 14,
                lines: 1,
            },
        ),
        (
            (53, 16),
            true,
            Layout {
                small: false,
                left: 0,
                right: 53,
                items: 16,
                lines: 1,
            },
        ),
        (
            (53, 20),
            false,
            Layout {
                small: false,
                left: 13,
                right: 39,
                items: 18,
                lines: 1,
            },
        ),
        (
            (53, 20),
            true,
            Layout {
                small: false,
                left: 0,
                right: 53,
                items: 20,
                lines: 1,
            },
        ),
        (
            (13, 9),
            false,
            Layout {
                small: true,
                left: 0,
                right: 13,
                items: 4,
                lines: 2,
            },
        ),
        (
            (13, 9),
            true,
            Layout {
                small: true,
                left: 0,
                right: 13,
                items: 9,
                lines: 2,
            },
        ),
    ];
    for ((cols, rows), full, want) in cases {
        assert_eq!(
            layout((cols, rows), full),
            want,
            "layout({cols}, {rows}, {full})"
        );
    }
}

/// Je eine Zeile jeder Art auf einem Bildschirm. Die C-Einträge bilden die Rows nach,
/// wie sie in `cms_menu_*.c` stehen.
fn draw_all_kinds(rig: &mut Rig) {
    let y = 3;
    let edit = Edit::default();

    // Überschrift mit Text direkt dahinter. C: {"-- PID --", OME_Label, NULL, string}
    {
        let text = CString::new("-- PID --").expect("Text");
        let data = CString::new("1").expect("Text");
        let entry = Entry::new("-- PID --", Kind::Label(Some(say_one)));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_LABEL,
            func: std::ptr::null(),
            data: data.as_ptr() as *mut c_void,
        };
        draw_case(rig, &entry, &c, y, false, &edit);
        // Ohne Text zeichnet C nichts und löscht die Marke nicht (data == NULL).
        let entry = Entry::new("-- PID --", Kind::Label(None));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_LABEL,
            func: std::ptr::null(),
            data: std::ptr::null_mut(),
        };
        draw_case(rig, &entry, &c, y, false, &edit);
    }

    // Zurück und Verlassen zeichnen nie. C: {"BACK", OME_Back, ...}, OME_OSD_Exit
    {
        let text = CString::new("BACK").expect("Text");
        let entry = Entry::back();
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_BACK,
            func: std::ptr::null(),
            data: std::ptr::null_mut(),
        };
        draw_case(rig, &entry, &c, y, false, &edit);
        let text = CString::new("SAVE").expect("Text");
        let entry = Entry::new("SAVE", Kind::Exit(Exit::Leave));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_OSD_EXIT,
            func: std::ptr::null(),
            data: std::ptr::null_mut(),
        };
        draw_case(rig, &entry, &c, y, false, &edit);
    }

    // Untermenü ohne Zusatztext: nur ">". C: {"RC PREV", OME_Submenu, cmsMenuChange, &menu}
    {
        let text = CString::new("RC PREV").expect("Text");
        let entry = Entry::new("RC PREV", Kind::Submenu(&SUB_MENU, None));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_SUBMENU,
            func: rig.fc.addr("getBoardName"),
            data: std::ptr::null_mut(),
        };
        draw_case(rig, &entry, &c, y, false, &edit);
    }

    // Untermenü mit Zusatztext (OPTSTRING): `func` liefert den Text, dahinter ">".
    {
        // C: den Boardnamen setzen, den `getBoardName` zurückgibt. Der Aufruf über
        // `CMSEntryFuncPtr` mit zwei Argumenten ist auf x86-64 und aarch64 folgenlos.
        rig.fc.write("board_info.c:boardName", *b"VTX\0");
        let text = CString::new("VTX").expect("Text");
        let entry = Entry::new("VTX", Kind::Submenu(&SUB_MENU, Some(say_vtx)));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_SUBMENU,
            func: rig.fc.addr("getBoardName"),
            data: std::ptr::null_mut(),
        };
        let mut row = Row {
            value: true,
            ..Row::default()
        };
        let mut c_flags = PRINT_VALUE | OPTSTRING;
        let mut ticker = [0u8; 2];
        rig.clear();
        rig.draw(
            &entry,
            &c,
            y,
            false,
            &mut row,
            &edit,
            &mut c_flags,
            &mut ticker,
        );
    }

    // Aufruf ohne und mit Text. C: {"START CALIBRATION", OME_Funcall, func, NULL},
    // {"GYRO", OME_Funcall | DYNAMIC, func, status}
    {
        let text = CString::new("START CALIBRATION").expect("Text");
        let entry = Entry::new("START CALIBRATION", Kind::Call(noop_flow, None));
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_FUNCALL,
            func: rig.fc.addr("getBoardName"),
            data: std::ptr::null_mut(),
        };
        draw_case(rig, &entry, &c, y, false, &edit);
        let text = CString::new("GYRO").expect("Text");
        let data = CString::new("OK").expect("Text");
        let entry = Entry::new("GYRO", Kind::Call(noop_flow, Some(say_ok))).with(flag::DYNAMIC);
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_FUNCALL | flag::DYNAMIC,
            func: rig.fc.addr("getBoardName"),
            data: data.as_ptr() as *mut c_void,
        };
        draw_case(rig, &entry, &c, y, false, &edit);
    }

    // Bool. C: {"INVERT", OME_Bool, func, &invert}
    {
        let text = CString::new("INVERT").expect("Text");
        let entry = Entry::new("INVERT", Kind::Bool(at_bool));
        let mut c_val: u8 = 0;
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_BOOL,
            func: std::ptr::null(),
            data: &mut c_val as *mut u8 as *mut c_void,
        };
        for v in [0u8, 1, 7] {
            active_pid_mut(&mut rig.config).vbat_sag_compensation = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }

    // Zahlen. C: {"ROLL  P", OME_UINT8 | SLIDER_RP, ...}, {"ROLL  F", OME_UINT16 | SLIDER_RP, ...},
    // {"AUTO CELL CNT", OME_INT8, ...}, {"RSSI DBM", OME_INT16, ...}, {"FLIGHTS", OME_UINT32, ...}
    {
        let text = CString::new("ROLL  P").expect("Text");
        let entry = Entry::new(
            "ROLL  P",
            Kind::U8(Num {
                at: at_u8,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP);
        let mut c_val: u8 = 0;
        let mut c_num = CU8 {
            val: &mut c_val,
            min: 0,
            max: 200,
            step: 1,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_UINT8 | flag::SLIDER_RP,
            func: std::ptr::null(),
            data: &mut c_num as *mut CU8 as *mut c_void,
        };
        for v in [0u8, 5, 200, 255] {
            active_pid_mut(&mut rig.config).pid_0_P = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }
    {
        let text = CString::new("AUTO CELL CNT").expect("Text");
        let entry = Entry::new(
            "AUTO CELL CNT",
            Kind::I8(Num {
                at: at_i8,
                min: 2,
                max: 8,
                step: 1,
            }),
        );
        let mut c_val: i8 = 0;
        let mut c_num = CI8 {
            val: &mut c_val,
            min: 2,
            max: 8,
            step: 1,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_INT8,
            func: std::ptr::null(),
            data: &mut c_num as *mut CI8 as *mut c_void,
        };
        for v in [-128i8, -5, 0, 127] {
            rig.config.get_at_mut::<ServoParams>(0).rate = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }
    {
        let text = CString::new("ROLL  F").expect("Text");
        let entry = Entry::new(
            "ROLL  F",
            Kind::U16(Num {
                at: at_u16,
                min: 0,
                max: 2000,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP);
        let mut c_val: u16 = 0;
        let mut c_num = CU16 {
            val: &mut c_val,
            min: 0,
            max: 2000,
            step: 1,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_UINT16 | flag::SLIDER_RP,
            func: std::ptr::null(),
            data: &mut c_num as *mut CU16 as *mut c_void,
        };
        for v in [0u16, 5000, 65535] {
            active_pid_mut(&mut rig.config).pid_0_F = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }
    {
        let text = CString::new("RSSI DBM").expect("Text");
        let entry = Entry::new(
            "RSSI DBM",
            Kind::I16(Num {
                at: at_i16,
                min: -120,
                max: 0,
                step: 5,
            }),
        );
        let mut c_val: i16 = 0;
        let mut c_num = CI16 {
            val: &mut c_val,
            min: -120,
            max: 0,
            step: 5,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_INT16,
            func: std::ptr::null(),
            data: &mut c_num as *mut CI16 as *mut c_void,
        };
        for v in [-32768i16, -300, 0, 32767] {
            rig.config.get_at_mut::<ServoParams>(0).min = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }
    {
        let text = CString::new("FLIGHTS").expect("Text");
        let entry = Entry::new(
            "FLIGHTS",
            Kind::U32(Num {
                at: at_u32,
                min: 0,
                max: u32::MAX,
                step: 1,
            }),
        );
        let mut c_val: u32 = 0;
        let mut c_num = CU32 {
            val: &mut c_val,
            min: 0,
            max: u32::MAX,
            step: 1,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_UINT32,
            func: std::ptr::null(),
            data: &mut c_num as *mut CU32 as *mut c_void,
        };
        // Ab 2^31 wicked C die Bits in `int` (itoa), Rust ebenso.
        for v in [0u32, 123456, 2147483648, 4294967294, 4294967295] {
            rig.config.get_at_mut::<ServoParams>(0).reversedSources = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }
    {
        // OME_INT32 kommt in keinem echten Menü vor; die Zeile ist nachgebildet.
        let text = CString::new("ROLL DEG").expect("Text");
        let entry = Entry::new(
            "ROLL DEG",
            Kind::I32(Num {
                at: at_i32,
                min: -180,
                max: 180,
                step: 1,
            }),
        );
        let mut c_val: i32 = 0;
        let mut c_num = CI32 {
            val: &mut c_val,
            min: -180,
            max: 180,
            step: 1,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_INT32,
            func: std::ptr::null(),
            data: &mut c_num as *mut CI32 as *mut c_void,
        };
        for v in [i32::MIN, -1, 0, 1, i32::MAX] {
            rig.config.get_mut::<BoardAlignment>().rollDegrees = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }

    // Tausendstel. C: {"D GAINS", OME_FLOAT, NULL, {val, min, max, 5, 10}}
    {
        let text = CString::new("D GAINS").expect("Text");
        let entry = Entry::new(
            "D GAINS",
            Kind::Float(
                Num {
                    at: at_float,
                    min: 20,
                    max: 200,
                    step: 5,
                },
                10,
            ),
        );
        let mut c_val: u8 = 0;
        let mut c_num = CFloat {
            val: &mut c_val,
            min: 20,
            max: 200,
            step: 5,
            multipler: 10,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_FLOAT,
            func: std::ptr::null(),
            data: &mut c_num as *mut CFloat as *mut c_void,
        };
        for v in [0u8, 5, 100, 255] {
            active_pid_mut(&mut rig.config).simplified_d_gain = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
        // Großer Faktor: der Text wird länger als das Feld und links abgeschnitten.
        let entry = Entry::new(
            "BIG",
            Kind::Float(
                Num {
                    at: at_float,
                    min: 0,
                    max: 255,
                    step: 1,
                },
                4000,
            ),
        );
        let mut c_num = CFloat {
            val: &mut c_val,
            min: 0,
            max: 255,
            step: 1,
            multipler: 4000,
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_FLOAT,
            func: std::ptr::null(),
            data: &mut c_num as *mut CFloat as *mut c_void,
        };
        for v in [100u8, 255] {
            active_pid_mut(&mut rig.config).simplified_d_gain = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }

    // Auswahl mit kurzen Namen. C: {"PID TUNING", OME_TAB, NULL, {val, max, names}}
    {
        static NAMES: &[&str] = &["OFF", "RP", "RPY"];
        let text = CString::new("PID TUNING").expect("Text");
        let entry = Entry::new(
            "PID TUNING",
            Kind::Tab {
                at: at_tab,
                max: 2,
                names: Names::Fixed(NAMES),
            },
        );
        let n0 = CString::new("OFF").expect("Text");
        let n1 = CString::new("RP").expect("Text");
        let n2 = CString::new("RPY").expect("Text");
        let names: [*const c_char; 3] = [n0.as_ptr(), n1.as_ptr(), n2.as_ptr()];
        let mut c_val: u8 = 0;
        let mut c_tab = CTab {
            val: &mut c_val,
            max: 2,
            names: names.as_ptr(),
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_TAB,
            func: std::ptr::null(),
            data: &mut c_tab as *mut CTab as *mut c_void,
        };
        for v in [0u8, 1, 2] {
            active_pid_mut(&mut rig.config).simplified_pids_mode = v;
            c_val = v;
            draw_case(rig, &entry, &c, y, false, &edit);
            assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
        }
    }

    // Sichtbarkeit je Profil. C: {"RSSI", OME_VISIBLE | DYNAMIC, NULL, &item_pos[...]}
    {
        let text = CString::new("RSSI").expect("Text");
        let entry = Entry::new("RSSI", Kind::Visible(at_visible)).with(flag::DYNAMIC);
        let mut c_val: u16 = 0;
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_VISIBLE | flag::DYNAMIC,
            func: std::ptr::null(),
            data: &mut c_val as *mut u16 as *mut c_void,
        };
        for val in [0u16, 0xFFFF, 1 << 11, (1 << 11) | (1 << 13), 1 << 12] {
            for edit in [
                Edit::default(),
                Edit {
                    on: true,
                    profile: 1,
                },
                Edit {
                    on: true,
                    profile: 2,
                },
                Edit {
                    on: true,
                    profile: 3,
                },
            ] {
                for selected in [false, true] {
                    // Blinkt an (2000 % 1000 < 500), aus (1500 % 1000 = 500) und nach Überlauf.
                    for now_us in [2_000_000u64, 1_500_000, 4_294_967_296_000] {
                        set_visible(&mut rig.config, val);
                        c_val = val;
                        rig.fc.write("cms.c:osdElementEditing", edit.on);
                        rig.fc
                            .write("cms.c:osdProfileCursor", u32::from(edit.profile));
                        rig.fc.set_time(now_us);
                        let mut row = Row {
                            value: true,
                            ..Row::default()
                        };
                        let mut c_flags = PRINT_VALUE;
                        let mut ticker = [0u8; 2];
                        rig.clear();
                        rig.draw(
                            &entry,
                            &c,
                            y,
                            selected,
                            &mut row,
                            &edit,
                            &mut c_flags,
                            &mut ticker,
                        );
                        assert_eq!(c_val, val, "Zeichnen lässt den Wert unverändert");
                    }
                }
            }
        }
        rig.fc.write("cms.c:osdElementEditing", false);
        rig.fc.set_time(2_000_000);
    }

    // Text. C: {"(PID FREQ)", OME_String, NULL, &buffer}
    {
        let text = CString::new("(PID FREQ)").expect("Text");
        for (say, raw) in [
            (say_s4 as fn(&Ctx, &mut Text), &b"1234"[..]),
            (say_s12, b"abcdefghijkl"),
            (say_s16, b"abcdefghijklmnop"),
            (say_s5, b"ab\x01cd"),
        ] {
            let entry = Entry::new("(PID FREQ)", Kind::Str(say));
            let data = CString::new(raw.to_vec()).expect("Text ohne 0");
            let c = OsdEntry {
                text: text.as_ptr(),
                flags: OME_STRING,
                func: std::ptr::null(),
                data: data.as_ptr() as *mut c_void,
            };
            draw_case(rig, &entry, &c, y, false, &edit);
        }
    }
}

#[test]
fn draw_all_kinds_on_three_screens() {
    for (cols, rows) in [(30u8, 16u8), (53, 20), (13, 9)] {
        let mut rig = Rig::new(cols, rows);
        draw_all_kinds(&mut rig);
        assert!(rig.drawn > 0, "auf {cols} x {rows} wurde nichts gezeichnet");
    }
}

/// Laufende Auswahltexte: Namen mit 0 bis 30 Zeichen, je 200 Durchläufe mit Ticker.
#[test]
fn draw_tab_ticker() {
    for (cols, rows) in [(30u8, 16u8), (53, 20), (13, 9)] {
        let mut rig = Rig::new(cols, rows);
        let text = CString::new("T").expect("Text");
        let entry = Entry::new(
            "T",
            Kind::Tab {
                at: at_tab,
                max: 30,
                names: Names::Run(tab_name),
            },
        );
        // C: names[val] hat val Zeichen, wie `tab_name` auf der Rust-Seite.
        let stores: Vec<CString> = (0..=30u8)
            .map(|v| {
                CString::new(
                    (0..v)
                        .map(|i| char::from(b'A' + i % 26))
                        .collect::<String>(),
                )
                .expect("Text")
            })
            .collect();
        let ptrs: Vec<*const c_char> = stores.iter().map(|s| s.as_ptr()).collect();
        let mut c_val: u8 = 0;
        let mut c_tab = CTab {
            val: &mut c_val,
            max: 30,
            names: ptrs.as_ptr(),
        };
        let c = OsdEntry {
            text: text.as_ptr(),
            flags: OME_TAB,
            func: std::ptr::null(),
            data: &mut c_tab as *mut CTab as *mut c_void,
        };
        for val in 0..=30u8 {
            active_pid_mut(&mut rig.config).simplified_pids_mode = val;
            c_val = val;
            let mut row = Row {
                value: true,
                ..Row::default()
            };
            let mut c_flags = PRINT_VALUE;
            let mut ticker = [0u8; 2];
            rig.clear();
            rig.draw(
                &entry,
                &c,
                3,
                false,
                &mut row,
                &Edit::default(),
                &mut c_flags,
                &mut ticker,
            );
            for _ in 0..200 {
                rig.draw(
                    &entry,
                    &c,
                    3,
                    false,
                    &mut row,
                    &Edit::default(),
                    &mut c_flags,
                    &mut ticker,
                );
            }
            assert_eq!(c_val, val, "Zeichnen lässt den Wert unverändert");
        }
        assert!(rig.drawn > 0, "auf {cols} x {rows} wurde nichts gezeichnet");
        assert!(rig.max_shift > 0, "auf {cols} x {rows} lief kein Text");
    }
}
#[test]
fn draw_tab_missing_name() {
    let mut rig = Rig::new(30, 16);
    static NAMES: &[&str] = &["OFF", "ON"];
    let text = CString::new("T").expect("Text");
    let entry = Entry::new(
        "T",
        Kind::Tab {
            at: at_tab,
            max: 5,
            names: Names::Fixed(NAMES),
        },
    );
    let n0 = CString::new("OFF").expect("Text");
    let n1 = CString::new("ON").expect("Text");
    // Lücken in der Tabelle, wie ein Debug-Modus ohne Eintrag in debugModeNames[].
    let names: [*const c_char; 6] = [
        n0.as_ptr(),
        n1.as_ptr(),
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
    ];
    let mut c_val: u8 = 0;
    let mut c_tab = CTab {
        val: &mut c_val,
        max: 5,
        names: names.as_ptr(),
    };
    let c = OsdEntry {
        text: text.as_ptr(),
        flags: OME_TAB,
        func: std::ptr::null(),
        data: &mut c_tab as *mut CTab as *mut c_void,
    };
    for v in [0u8, 1, 2, 5] {
        active_pid_mut(&mut rig.config).simplified_pids_mode = v;
        c_val = v;
        draw_case(&mut rig, &entry, &c, 3, false, &Edit::default());
        assert_eq!(c_val, v, "Zeichnen lässt den Wert unverändert");
    }
}

/// Der erwartete Wert nach einer Taste, gerechnet wie das berichtigte C (C-FIX(F-098)) in i64:
/// RIGHT und Wert unter `max`: `MIN(wert + schritt, max)`; sonst Wert über `min`:
/// `MAX(wert - schritt, min)`; die Zuweisung zurück in den Typ wickelt wie in C.
fn expected<T: Copy + PartialOrd>(
    val: T,
    min: T,
    max: T,
    step: T,
    right: bool,
    to: fn(T) -> i64,
    from: fn(i64) -> T,
) -> T {
    if right {
        if val < max {
            from((to(val) + to(step)).min(to(max)))
        } else {
            val
        }
    } else if val > min {
        from((to(val) - to(step)).max(to(min)))
    } else {
        val
    }
}

/// Ein Zahlentyp: 5000 zufällige Werte mit Grenzen und Schritt, je zehn Tasten.
#[allow(clippy::too_many_arguments)]
fn change_num<T: Copy + PartialOrd + core::fmt::Debug + 'static>(
    rig: &mut Rig,
    rng: &mut Rng,
    rand: impl Fn(&mut Rng) -> T,
    to_i64: fn(T) -> i64,
    from_i64: fn(i64) -> T,
    make_kind: impl Fn(At<T>, T, T, T) -> Kind,
    at: At<T>,
    get: impl Fn(&Config) -> T,
    set: impl Fn(&mut Config, T),
) {
    let keys = [
        Key::None,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Esc,
        Key::Menu,
        Key::SaveMenu,
        Key::Right,
        Key::Left,
    ];
    for _ in 0..5000 {
        let (val, min, max, step) = (rand(rng), rand(rng), rand(rng), rand(rng));
        let entry = Entry::new("N", make_kind(at, min, max, step));
        for &key in &keys {
            set(&mut rig.config, val);
            let mut row = Row::default();
            rig.change_rust(&entry, key, &mut row, &mut Edit::default());
            let want = expected(val, min, max, step, key == Key::Right, to_i64, from_i64);
            assert_eq!(
                get(&rig.config),
                want,
                "val={val:?} min={min:?} max={max:?} step={step:?} key={key:?}"
            );
            assert!(row.value, "PRINTVALUE muss nach jeder Taste gesetzt sein");
        }
    }
}

#[test]
fn change_numbers() {
    let mut rig = Rig::new(30, 16);
    let mut rng = Rng::new(1570);
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as u8,
        i64::from,
        |v| v as u8,
        |at, min, max, step| Kind::U8(Num { at, min, max, step }),
        at_u8,
        |c| active_pid(c).pid_0_P,
        |c, v| active_pid_mut(c).pid_0_P = v,
    );
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as i8,
        i64::from,
        |v| v as i8,
        |at, min, max, step| Kind::I8(Num { at, min, max, step }),
        at_i8,
        |c| c.get_at::<ServoParams>(0).rate,
        |c, v| c.get_at_mut::<ServoParams>(0).rate = v,
    );
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as u16,
        i64::from,
        |v| v as u16,
        |at, min, max, step| Kind::U16(Num { at, min, max, step }),
        at_u16,
        |c| active_pid(c).pid_0_F,
        |c, v| active_pid_mut(c).pid_0_F = v,
    );
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as i16,
        i64::from,
        |v| v as i16,
        |at, min, max, step| Kind::I16(Num { at, min, max, step }),
        at_i16,
        |c| c.get_at::<ServoParams>(0).min,
        |c, v| c.get_at_mut::<ServoParams>(0).min = v,
    );
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32(),
        i64::from,
        |v| v as u32,
        |at, min, max, step| Kind::U32(Num { at, min, max, step }),
        at_u32,
        |c| c.get_at::<ServoParams>(0).reversedSources,
        |c, v| c.get_at_mut::<ServoParams>(0).reversedSources = v,
    );
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as i32,
        i64::from,
        |v| v as i32,
        |at, min, max, step| Kind::I32(Num { at, min, max, step }),
        at_i32,
        |c| c.get::<BoardAlignment>().rollDegrees,
        |c, v| c.get_mut::<BoardAlignment>().rollDegrees = v,
    );
    // OME_FLOAT teilt in C den Zweig mit OME_UINT8.
    change_num(
        &mut rig,
        &mut rng,
        |r| r.next_u32() as u8,
        i64::from,
        |v| v as u8,
        |at, min, max, step| Kind::Float(Num { at, min, max, step }, 10),
        at_float,
        |c| active_pid(c).simplified_d_gain,
        |c, v| active_pid_mut(c).simplified_d_gain = v,
    );
}

#[test]
fn change_bool_tab_visible() {
    let mut rig = Rig::new(30, 16);
    let keys = [
        Key::None,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Esc,
        Key::Menu,
        Key::SaveMenu,
    ];

    // Bool: RIGHT setzt 1, jede andere Taste 0. C: `*val = (key == CMS_KEY_RIGHT) ? 1 : 0`
    let entry = Entry::new("INVERT", Kind::Bool(at_bool));
    for &key in &keys {
        for start in [0u8, 1, 7] {
            active_pid_mut(&mut rig.config).vbat_sag_compensation = start;
            let mut row = Row::default();
            rig.change_rust(&entry, key, &mut row, &mut Edit::default());
            let want = if key == Key::Right { 1 } else { 0 };
            assert_eq!(
                active_pid(&rig.config).vbat_sag_compensation,
                want,
                "start={start} key={key:?}"
            );
            assert!(row.value);
        }
    }

    // Auswahl: RIGHT zählt bis `max`, jede andere Taste bis 0. C: OME_TAB in cmsHandleKey
    let mut rng = Rng::new(1571);
    for _ in 0..5000 {
        let val = rng.next_u32() as u8;
        let max = rng.next_u32() as u8;
        let entry = Entry::new(
            "T",
            Kind::Tab {
                at: at_tab,
                max,
                names: Names::Fixed(&[]),
            },
        );
        for &key in &keys {
            active_pid_mut(&mut rig.config).simplified_pids_mode = val;
            let mut row = Row::default();
            rig.change_rust(&entry, key, &mut row, &mut Edit::default());
            let want = if key == Key::Right {
                if val < max {
                    val + 1
                } else {
                    val
                }
            } else if val > 0 {
                val - 1
            } else {
                val
            };
            assert_eq!(
                active_pid(&rig.config).simplified_pids_mode,
                want,
                "val={val} max={max} key={key:?}"
            );
            assert!(row.value);
        }
    }

    // Sichtbarkeit: RIGHT beginnt das Bearbeiten bei Profil 1, Pfeile bewegen den Zeiger,
    // UP/DOWN setzen und löschen sein Bit. C: OME_VISIBLE in cmsHandleKey
    let entry = Entry::new("RSSI", Kind::Visible(at_visible));
    let profile_flag = |profile: u8| 1u16 << (11 + u32::from(profile) - 1);
    set_visible(&mut rig.config, 0);
    let mut edit = Edit::default();
    let mut row = Row::default();
    rig.change_rust(&entry, Key::Right, &mut row, &mut edit);
    assert!(
        edit.on && edit.profile == 1,
        "Bearbeiten beginnt bei Profil 1"
    );
    assert_eq!(get_visible(&rig.config), 0, "der Wert bleibt beim Beginnen");
    assert!(row.value);
    for &key in &[Key::Up, Key::Down, Key::Left, Key::None, Key::Esc] {
        set_visible(&mut rig.config, 0xAAAA);
        let mut edit = Edit::default();
        rig.change_rust(&entry, key, &mut Row::default(), &mut edit);
        assert!(!edit.on, "{key:?} ohne Bearbeiten tut nichts");
        assert_eq!(get_visible(&rig.config), 0xAAAA);
    }
    let mut edit = Edit {
        on: true,
        profile: 3,
    };
    rig.change_rust(&entry, Key::Right, &mut Row::default(), &mut edit);
    assert_eq!(edit.profile, 3, "am Ende bleibt der Zeiger stehen");
    let mut edit = Edit {
        on: true,
        profile: 1,
    };
    rig.change_rust(&entry, Key::Left, &mut Row::default(), &mut edit);
    assert_eq!(edit.profile, 1, "am Anfang bleibt der Zeiger stehen");
    for profile in 1..=3u8 {
        let mut edit = Edit { on: true, profile };
        set_visible(&mut rig.config, 0);
        rig.change_rust(&entry, Key::Up, &mut Row::default(), &mut edit);
        assert_eq!(
            get_visible(&rig.config),
            profile_flag(profile),
            "UP setzt Bit {profile}"
        );
        rig.change_rust(&entry, Key::Down, &mut Row::default(), &mut edit);
        assert_eq!(get_visible(&rig.config), 0, "DOWN löscht Bit {profile}");
    }
}

#[test]
fn change_marks_and_calls() {
    let mut rig = Rig::new(30, 16);
    CHANGED.store(0, Ordering::Relaxed);

    // Zahl mit REBOOT_REQUIRED und `changed`. C: SET_PRINTVALUE, setRebootRequired, p->func
    let entry = Entry::new(
        "U8",
        Kind::U8(Num {
            at: at_u8,
            min: 0,
            max: 10,
            step: 5,
        }),
    )
    .with(flag::REBOOT_REQUIRED)
    .on_change(count_changed);

    active_pid_mut(&mut rig.config).pid_0_P = 3;
    rig.ask = Requests::default();
    let mut row = Row::default();
    rig.change_rust(&entry, Key::Right, &mut row, &mut Edit::default());
    assert_eq!(active_pid(&rig.config).pid_0_P, 8);
    assert!(rig.ask.reboot_required, "Änderung mit REBOOT_REQUIRED");
    assert_eq!(CHANGED.load(Ordering::Relaxed), 1);
    assert!(row.value);

    // 8 -> 10: an der Grenze geändert, Neustart weiter nötig.
    rig.ask = Requests::default();
    rig.change_rust(
        &entry,
        Key::Right,
        &mut Row::default(),
        &mut Edit::default(),
    );
    assert_eq!(active_pid(&rig.config).pid_0_P, 10);
    assert!(rig.ask.reboot_required);

    // 10 -> 10: unverändert, kein Neustart; `changed` ruft C trotzdem auf.
    rig.ask = Requests::default();
    let mut row = Row::default();
    rig.change_rust(&entry, Key::Right, &mut row, &mut Edit::default());
    assert_eq!(active_pid(&rig.config).pid_0_P, 10);
    assert!(!rig.ask.reboot_required, "an der Grenze kein Neustart");
    assert_eq!(CHANGED.load(Ordering::Relaxed), 3);
    assert!(row.value, "PRINTVALUE wird immer gesetzt");

    // Bool: RIGHT auf schon 1 ändert nichts, ruft aber `changed`.
    let bentry = Entry::new("B", Kind::Bool(at_bool))
        .with(flag::REBOOT_REQUIRED)
        .on_change(count_changed);
    active_pid_mut(&mut rig.config).vbat_sag_compensation = 1;
    rig.ask = Requests::default();
    rig.change_rust(
        &bentry,
        Key::Right,
        &mut Row::default(),
        &mut Edit::default(),
    );
    assert!(!rig.ask.reboot_required);
    assert_eq!(CHANGED.load(Ordering::Relaxed), 4);

    // Visible ruft `changed` nicht (C: kein p->func in OME_VISIBLE), reboot schon.
    let ventry = Entry::new("V", Kind::Visible(at_visible))
        .with(flag::REBOOT_REQUIRED)
        .on_change(count_changed);
    set_visible(&mut rig.config, 0);
    rig.ask = Requests::default();
    let mut edit = Edit {
        on: true,
        profile: 1,
    };
    rig.change_rust(&ventry, Key::Up, &mut Row::default(), &mut edit);
    assert_eq!(get_visible(&rig.config), 1 << 11);
    assert!(rig.ask.reboot_required);
    assert_eq!(CHANGED.load(Ordering::Relaxed), 4, "Visible ohne changed");

    // Zeilen ohne Wert lässt `change` unverändert.
    for entry in [
        Entry::new("L", Kind::Label(Some(say_one))),
        Entry::back(),
        Entry::new("E", Kind::Exit(Exit::Leave)),
        Entry::new("S", Kind::Submenu(&SUB_MENU, None)),
        Entry::new("C", Kind::Call(noop_flow, None)),
        Entry::new("T", Kind::Str(say_ok)),
    ] {
        active_pid_mut(&mut rig.config).pid_0_P = 42;
        rig.ask = Requests::default();
        let mut row = Row::default();
        rig.change_rust(&entry, Key::Right, &mut row, &mut Edit::default());
        assert_eq!(
            active_pid(&rig.config).pid_0_P,
            42,
            "«{}» bleibt unverändert",
            entry.text
        );
        assert!(
            !row.value && !rig.ask.reboot_required,
            "«{}» ohne Marken",
            entry.text
        );
        assert_eq!(CHANGED.load(Ordering::Relaxed), 4);
    }
}

/// Alle Marken ohne die Art-Bits (die niedrigen fünf), wie `Entry::flags` sie trägt.
const FLAGS: &[u16] = &[
    0,
    flag::DYNAMIC,
    flag::REBOOT_REQUIRED,
    flag::SLIDER_RP,
    flag::SLIDER_RPY,
    flag::SLIDER_GYRO,
    flag::SLIDER_DTERM,
    flag::SLIDER_RP | flag::SLIDER_RPY,
    flag::SLIDER_GYRO | flag::SLIDER_DTERM,
    flag::SLIDER_RP | flag::SLIDER_RPY | flag::SLIDER_GYRO | flag::SLIDER_DTERM,
    flag::DYNAMIC | flag::SLIDER_RP,
    flag::REBOOT_REQUIRED | flag::SLIDER_DTERM,
    0xFFE0,
];

/// Je eine Zeile jeder Art als Bauer, der die Marken einsetzt; dazu die Art in C.
type KindMaker = (u16, fn(u16) -> Entry);

fn kind_makers() -> Vec<KindMaker> {
    vec![
        (OME_LABEL, |w| Entry::new("L", Kind::Label(None)).with(w)),
        (OME_BACK, |w| Entry::back().with(w)),
        (OME_OSD_EXIT, |w| {
            Entry::new("E", Kind::Exit(Exit::Leave)).with(w)
        }),
        (OME_SUBMENU, |w| {
            Entry::new("S", Kind::Submenu(&SUB_MENU, None)).with(w)
        }),
        (OME_FUNCALL, |w| {
            Entry::new("F", Kind::Call(noop_flow, None)).with(w)
        }),
        (OME_BOOL, |w| Entry::new("B", Kind::Bool(at_bool)).with(w)),
        (OME_INT8, |w| {
            Entry::new(
                "I8",
                Kind::I8(Num {
                    at: at_i8,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_UINT8, |w| {
            Entry::new(
                "U8",
                Kind::U8(Num {
                    at: at_u8,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_UINT16, |w| {
            Entry::new(
                "U16",
                Kind::U16(Num {
                    at: at_u16,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_INT16, |w| {
            Entry::new(
                "I16",
                Kind::I16(Num {
                    at: at_i16,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_UINT32, |w| {
            Entry::new(
                "U32",
                Kind::U32(Num {
                    at: at_u32,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_INT32, |w| {
            Entry::new(
                "I32",
                Kind::I32(Num {
                    at: at_i32,
                    min: 0,
                    max: 0,
                    step: 0,
                }),
            )
            .with(w)
        }),
        (OME_STRING, |w| Entry::new("STR", Kind::Str(say_ok)).with(w)),
        (OME_FLOAT, |w| {
            Entry::new(
                "FL",
                Kind::Float(
                    Num {
                        at: at_float,
                        min: 0,
                        max: 0,
                        step: 0,
                    },
                    10,
                ),
            )
            .with(w)
        }),
        (OME_VISIBLE, |w| {
            Entry::new("VIS", Kind::Visible(at_visible)).with(w)
        }),
        (OME_TAB, |w| {
            Entry::new(
                "TAB",
                Kind::Tab {
                    at: at_tab,
                    max: 0,
                    names: Names::Fixed(&[]),
                },
            )
            .with(w)
        }),
    ]
}

#[test]
fn locked_and_skippable_match_c() {
    let mut rig = Rig::new(30, 16);
    // C hat die Einstellungen beim Start geprüft; Rust übernimmt sie.
    for (i, meta) in PG_META.iter().enumerate() {
        if let Some(b) = rig.fc.pg(meta.pgn) {
            let to = rig.config.bytes_mut(i);
            if to.len() == b.len() {
                to.copy_from_slice(&b);
            }
        }
    }
    // SAFETY: Signaturen aus cms.c.
    let (c_slider, c_skippable) = unsafe {
        (
            rig.fc
                .func::<extern "C" fn(u16) -> bool>("cms.c:rowSliderOverride"),
            rig.fc
                .func::<extern "C" fn(*const OsdEntry) -> bool>("cms.c:rowIsSkippable"),
        )
    };
    for profile in 0..rig.config.count::<PidProfiles>() {
        for mode in 0..3u8 {
            for dterm in [0u8, 1] {
                for gyro in [0u8, 1] {
                    {
                        let c = &mut rig.config;
                        c.get_mut::<SystemConfig>().pidProfileIndex = profile as u8;
                        active_pid_mut(c).simplified_pids_mode = mode;
                        active_pid_mut(c).simplified_dterm_filter = dterm;
                        c.get_mut::<GyroConfig>().simplified_gyro_filter = gyro;
                    }
                    rig.fc.set_config(&rig.config);
                    rig.fc.call("loadPidProfile");
                    for &w in FLAGS {
                        assert_eq!(
                            locked(w, &rig.config),
                            c_slider(w),
                            "locked({w:#06x}) Profil {profile} Modus {mode} Dterm {dterm} Gyro {gyro}"
                        );
                        for (c_type, make) in kind_makers() {
                            let c_entry = OsdEntry {
                                text: std::ptr::null(),
                                flags: c_type | w,
                                func: std::ptr::null(),
                                data: std::ptr::null_mut(),
                            };
                            // `rowIsSkippable` liest nur `flags`.
                            let c_skip = c_skippable(&c_entry);
                            assert_eq!(
                                skippable(&make(w), &rig.config),
                                c_skip,
                                "skippable Art {c_type} Marken {w:#06x} Profil {profile} \
                                 Modus {mode} Dterm {dterm} Gyro {gyro}"
                            );
                        }
                    }
                }
            }
        }
    }
}
