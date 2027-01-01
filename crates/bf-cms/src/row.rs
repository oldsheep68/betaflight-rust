// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms.c
//! Eine Menüzeile: Wert auf den Bildschirm schreiben und mit einer Taste ändern.

use bf_config::gen_pg::GyroConfig;
use bf_config::pg::Config;
use bf_io::osd::{severity, Text};

use crate::menu::{flag, Ctx, Entry, Kind, MenuScreen, Names, Num};
use crate::menus::active_pid;

/// C: src/main/cms/cms.c:168 (`NORMAL_SCREEN_MIN_COLS`)
const NORMAL_SCREEN_MIN_COLS: u8 = 18;
/// C: src/main/cms/cms.c:169 (`NORMAL_SCREEN_MAX_COLS`)
const NORMAL_SCREEN_MAX_COLS: u8 = 30;
/// C: src/main/cms/cms.c:402 (`CMS_DRAW_BUFFER_LEN`)
const DRAW_BUFFER_LEN: usize = 12;
/// C: src/main/cms/cms.c:403 (`CMS_TABLE_VALUE_MAX_LEN`)
const TABLE_VALUE_MAX_LEN: usize = 30;
/// C: src/main/cms/cms.c:404 (`CMS_NUM_FIELD_LEN`)
const NUM_FIELD_LEN: u8 = 5;
/// C: src/main/cms/cms.c:405 (`CMS_CURSOR_BLINK_DELAY_MS`)
const CURSOR_BLINK_DELAY_MS: u32 = 500;
/// C: src/main/cms/cms.c:254 (`LOOKUP_TABLE_TICKER_START_CYCLES`)
const TICKER_START_CYCLES: u8 = 20;
/// C: src/main/cms/cms.c:255 (`LOOKUP_TABLE_TICKER_SCROLL_CYCLES`)
const TICKER_SCROLL_CYCLES: u8 = 3;
/// C: src/main/osd/osd.h:40 (`OSD_PROFILE_COUNT` mit `USE_OSD_PROFILES`)
const PROFILE_COUNT: u8 = 3;
/// C: src/main/osd/osd.h:67 (`OSD_PROFILE_BITS_POS`)
const PROFILE_BITS_POS: u32 = 11;

/// Tasten. C: `cms_key_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Key {
    #[default]
    None = 0,
    Up,
    Down,
    Left,
    Right,
    Esc,
    Menu,
    SaveMenu,
}

/// Spalten und Zeilen des Menüs auf dem Bildschirm. C: `smallScreen`, `leftMenuColumn`, `rightMenuColumn`, …
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub small: bool,
    pub left: u8,
    pub right: u8,
    /// Zeilen je Seite. C: `maxMenuItems`
    pub items: u8,
    pub lines: u8,
}

/// Was in einer Zeile noch zu zeichnen ist. C: `runtimeEntryFlags`, `runtimeTableTicker`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub label: bool,
    pub value: bool,
    /// Text ist zu lang und läuft
    pub scroll: bool,
    pub loops: u8,
    pub shift: u8,
}

/// Sichtbarkeit eines OSD-Elements bearbeiten. C: `osdElementEditing`, `osdProfileCursor`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub on: bool,
    pub profile: u8,
}

/// Aufteilung für einen Bildschirm. C: src/main/cms/cms.c:945 (in `cmsMenuOpen`, mit
/// `CMS_OSD_RIGHT_ALIGNED_VALUES`; `full_screen` ist `useFullscreen`)
pub fn layout(size: (u8, u8), full_screen: bool) -> Layout {
    let (cols, rows) = size;
    let mut l = if cols < NORMAL_SCREEN_MIN_COLS {
        Layout {
            small: true,
            left: 0,
            right: cols,
            items: rows / 2,
            lines: 2,
        }
    } else if cols <= NORMAL_SCREEN_MAX_COLS {
        Layout {
            small: false,
            left: 2,
            right: cols.wrapping_sub(2),
            items: rows.wrapping_sub(2),
            lines: 1,
        }
    } else {
        Layout {
            small: false,
            left: (cols / 2).wrapping_sub(13),
            right: (cols / 2).wrapping_add(13),
            items: rows.wrapping_sub(2),
            lines: 1,
        }
    };
    if full_screen {
        // C: überschreibt nur die Spalten und die Zeilenzahl, nicht `smallScreen` oder `linesPerMenuItem`
        l.left = 0;
        l.right = cols;
        l.items = rows;
    }
    l
}

/// Schreibt `text` in Grossbuchstaben, liefert die Zahl der Zeichen. C: src/main/cms/cms.c:371
/// (`cmsDisplayWrite`): Zeichen ausserhalb 0x20..=0x5F werden zu Leerzeichen; die Länge gilt auch,
/// wenn der Text über den Rand geht.
pub fn write(screen: &mut dyn MenuScreen, x: u8, y: u8, text: &[u8]) -> u32 {
    let mut n = 0u32;
    let mut x = x;
    // C legt einen Puffer von `strlen(s) + 1` auf den Stapel; hier in Stücken fester Grösse.
    for chunk in text.chunks(32) {
        let mut buf = [0u8; 32];
        for (i, c) in chunk.iter().enumerate() {
            let c = c.to_ascii_uppercase();
            buf[i] = if (0x20..=0x5f).contains(&c) { c } else { b' ' };
        }
        screen.write(x, y, severity::NORMAL, &buf[..chunk.len()]);
        x = x.wrapping_add(chunk.len() as u8);
        n += chunk.len() as u32;
    }
    n
}

/// Zeichnet den Wert in Bildschirmzeile `y`, liefert die Zahl der Zeichen. C: src/main/cms/cms.c:399
/// (`cmsDrawMenuEntry`). `y` ist der Parameter `row` in C; bei `layout.small` kommt 1 dazu, bei
/// Untermenü und Aufruf nicht. Geschrieben wird nur, wenn `row.value` oder bei einer Auswahl
/// `row.scroll` gesetzt ist; danach ist `row.value` gelöscht wie `CLR_PRINTVALUE`.
#[allow(clippy::too_many_arguments)]
pub fn draw_value(
    entry: &Entry,
    layout: &Layout,
    y: u8,
    selected: bool,
    row: &mut Row,
    edit: &Edit,
    millis: u32,
    ctx: &mut Ctx,
    screen: &mut dyn MenuScreen,
) -> u32 {
    let mut cnt = 0;
    // C: `if (smallScreen) row++;`
    let y = if layout.small { y.wrapping_add(1) } else { y };
    match &entry.kind {
        // C: OME_String
        Kind::Str(say) => {
            if row.value {
                let mut text = Text::new();
                say(ctx, &mut text);
                let bytes = text.as_bytes();
                // C: `strncpy(buff, p->data, CMS_DRAW_BUFFER_LEN)`
                let cut = &bytes[..bytes.len().min(DRAW_BUFFER_LEN)];
                cnt = draw_field(screen, layout, cut, y, DRAW_BUFFER_LEN as u8);
                row.value = false;
            }
        }
        // C: OME_Submenu und OME_Funcall
        Kind::Submenu(_, say) | Kind::Call(_, say) => {
            if row.value {
                let mut text = Text::new();
                if let Some(say) = say {
                    say(ctx, &mut text);
                }
                let bytes = text.as_bytes();
                let cut = &bytes[..bytes.len().min(DRAW_BUFFER_LEN)];
                // C: `strncat(buff, ">", CMS_DRAW_BUFFER_LEN)`
                let mut buff = [0u8; DRAW_BUFFER_LEN + 2];
                buff[..cut.len()].copy_from_slice(cut);
                buff[cut.len()] = b'>';
                let len = cut.len() + 1;
                // C: `row = smallScreen ? row - 1 : row;` hebt das +1 von oben wieder auf
                let y = if layout.small { y.wrapping_sub(1) } else { y };
                cnt = draw_field(screen, layout, &buff[..len], y, len as u8);
                row.value = false;
            }
        }
        // C: OME_Bool
        Kind::Bool(at) => {
            if row.value {
                let text: &[u8] = if *(at)(ctx) != 0 { b"YES" } else { b"NO " };
                cnt = draw_field(screen, layout, text, y, 3);
                row.value = false;
            }
        }
        // C: OME_TAB
        Kind::Tab { at, names, .. } => {
            if row.value || row.scroll {
                let val = *(at)(ctx);
                let mut text = Text::new();
                // C: `ptr->names[*ptr->val]`, ein fehlender Name ist "" — auch ausserhalb der Liste
                let name: &[u8] = match names {
                    Names::Fixed(list) => list.get(usize::from(val)).map_or(b"", |s| s.as_bytes()),
                    Names::Run(run) => {
                        run(ctx, val, &mut text);
                        text.as_bytes()
                    }
                };
                // C: `const int labelLength = strlen(p->text) + 1;`
                let label_len = entry.text.len() as i32 + 1;
                // C: `MAX(CMS_DRAW_BUFFER_LEN, rightMenuColumn - labelLength - leftMenuColumn - 1)`
                let available = (i32::from(layout.right) - label_len - i32::from(layout.left) - 1)
                    .max(DRAW_BUFFER_LEN as i32);
                let display_len = name.len() as i32;
                let mut draw_text = false;
                if row.value {
                    draw_text = true;
                    row.shift = 0;
                    row.loops = 0;
                    // C: SET/CLR_SCROLLINGTICKER
                    row.scroll = display_len > available;
                } else {
                    // C: der Zweig `IS_SCROLLINGTICKER` (row.scroll ist hier gesetzt)
                    row.loops = row.loops.wrapping_add(1);
                    let rest = display_len - available;
                    let limit = if row.shift == 0 || i32::from(row.shift) == rest {
                        TICKER_START_CYCLES
                    } else {
                        TICKER_SCROLL_CYCLES
                    };
                    if row.loops >= limit {
                        row.loops = 0;
                        draw_text = true;
                        row.shift = row.shift.wrapping_add(1);
                        if i32::from(row.shift) > rest {
                            row.shift = 0;
                        }
                    }
                }
                if draw_text {
                    // C: `strncpy(tableBuff, str + ticker->state, CMS_TABLE_VALUE_MAX_LEN)`
                    let window = name.get(usize::from(row.shift)..).unwrap_or(b"");
                    let cut = &window[..window.len().min(TABLE_VALUE_MAX_LEN)];
                    cnt = draw_field(screen, layout, cut, y, available as u8);
                }
                // C: `CLR_PRINTVALUE(*flags)` steht innerhalb des äusseren if
                row.value = false;
            }
        }
        // C: OME_VISIBLE
        Kind::Visible(at) => {
            if row.value {
                let val = *(at)(ctx);
                // C: `millis() % (2 * CMS_CURSOR_BLINK_DELAY_MS) < CMS_CURSOR_BLINK_DELAY_MS`
                let blink = millis % (2 * CURSOR_BLINK_DELAY_MS) < CURSOR_BLINK_DELAY_MS;
                let mut buff = [b'-'; PROFILE_COUNT as usize];
                for (i, c) in buff.iter_mut().enumerate() {
                    let profile = i as u8 + 1;
                    // C: `VISIBLE_IN_OSD_PROFILE(*val, x)` = `*val & OSD_PROFILE_FLAG(x)`
                    let flag = 1u16 << (PROFILE_BITS_POS + u32::from(profile) - 1);
                    *c = if val & flag != 0 { b'X' } else { b'-' };
                    if edit.on && blink && selected && profile == edit.profile {
                        *c = b' ';
                    }
                }
                cnt = draw_field(screen, layout, &buff, y, 3);
                row.value = false;
            }
        }
        // C: OME_UINT8, OME_INT8, OME_UINT16, OME_INT16, OME_UINT32, OME_INT32
        Kind::U8(n) => cnt = draw_num(screen, layout, y, row, ctx, n, i32::from),
        Kind::I8(n) => cnt = draw_num(screen, layout, y, row, ctx, n, i32::from),
        Kind::U16(n) => cnt = draw_num(screen, layout, y, row, ctx, n, i32::from),
        Kind::I16(n) => cnt = draw_num(screen, layout, y, row, ctx, n, i32::from),
        // C: `itoa(*ptr->val, …)` nimmt ein `int`; aus `uint32_t` wird dabei das Bitmuster gewickelt
        Kind::U32(n) => cnt = draw_num(screen, layout, y, row, ctx, n, |v| v as i32),
        Kind::I32(n) => cnt = draw_num(screen, layout, y, row, ctx, n, |v| v),
        // C: OME_FLOAT
        Kind::Float(n, multipler) => {
            if row.value {
                let val = *(n.at)(ctx);
                let mut buff = [0u8; 13];
                // C: `cmsFormatFloat(*ptr->val * ptr->multipler, buff)`
                let len = format_float(i32::from(val) * i32::from(*multipler), &mut buff);
                cnt = draw_field(screen, layout, &buff[..len], y, NUM_FIELD_LEN);
                row.value = false;
            }
        }
        // C: OME_Label
        Kind::Label(say) => {
            if row.value {
                if let Some(say) = say {
                    let mut text = Text::new();
                    say(ctx, &mut text);
                    // C: `leftMenuColumn + 1 + (uint8_t)strlen(p->text)`
                    let x = layout
                        .left
                        .wrapping_add(1)
                        .wrapping_add(entry.text.len() as u8);
                    cnt = write(screen, x, y, text.as_bytes());
                    row.value = false;
                }
            }
        }
        // C: OME_Back, OME_OSD_Exit, OME_END: nichts
        Kind::Back | Kind::Exit(_) => {}
    }
    cnt
}

/// Zahl als Text zeichnen. C: die Zahlzweige in `cmsDrawMenuEntry` (src/main/cms/cms.c:539)
fn draw_num<T: Copy>(
    screen: &mut dyn MenuScreen,
    layout: &Layout,
    y: u8,
    row: &mut Row,
    ctx: &mut Ctx,
    n: &Num<T>,
    to_i32: fn(T) -> i32,
) -> u32 {
    if !row.value {
        return 0;
    }
    let val = *(n.at)(ctx);
    let mut buff = [0u8; 13];
    // C: `itoa(*ptr->val, buff, 10)`
    let len = c_itoa(to_i32(val), &mut buff);
    let cnt = draw_field(screen, layout, &buff[..len], y, NUM_FIELD_LEN);
    row.value = false;
    cnt
}

/// Ändert den Wert mit einer Taste; Zeilen ohne Wert bleiben unberührt. C: src/main/cms/cms.c:1146
/// (`cmsHandleKey` ab `OME_Bool`). `Key::Right` erhöht, jede andere Taste senkt; der Wert bleibt an
/// der Grenze stehen (C-FIX(F-098)).
pub fn change(
    entry: &Entry,
    key: Key,
    row: &mut Row,
    edit: &mut Edit,
    ctx: &mut Ctx,
    screen: &mut dyn MenuScreen,
) {
    match &entry.kind {
        // C: OME_Bool
        Kind::Bool(at) => {
            let (previous, now) = {
                let val = (at)(ctx);
                let previous = *val;
                *val = if key == Key::Right { 1 } else { 0 };
                (previous, *val)
            };
            finish(entry, row, ctx, screen, previous != now, true);
        }
        // C: OME_UINT8 und OME_FLOAT, OME_INT8, OME_UINT16, OME_INT16, OME_UINT32, OME_INT32
        Kind::U8(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as u8),
        Kind::I8(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as i8),
        Kind::U16(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as u16),
        Kind::I16(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as i16),
        Kind::U32(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as u32),
        Kind::I32(n) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as i32),
        Kind::Float(n, _) => change_num(entry, key, row, ctx, screen, n, i64::from, |v| v as u8),
        // C: OME_TAB (Schritt 1, untere Grenze 0)
        Kind::Tab { at, max, .. } => {
            let (previous, now) = {
                let val = (at)(ctx);
                let previous = *val;
                if key == Key::Right {
                    if *val < *max {
                        *val = val.wrapping_add(1);
                    }
                } else if *val > 0 {
                    *val -= 1;
                }
                (previous, *val)
            };
            finish(entry, row, ctx, screen, previous != now, true);
        }
        // C: OME_VISIBLE
        Kind::Visible(at) => {
            let (previous, now) = {
                let val = (at)(ctx);
                let previous = *val;
                if key == Key::Right && !edit.on {
                    edit.on = true;
                    edit.profile = 1;
                } else if edit.on {
                    // C: `USE_OSD_PROFILES` ist gesetzt
                    if key == Key::Right && edit.profile < PROFILE_COUNT {
                        edit.profile += 1;
                    }
                    if key == Key::Left && edit.profile > 1 {
                        edit.profile -= 1;
                    }
                    // C: `OSD_PROFILE_FLAG(osdProfileCursor)` = 1 << (cursor - 1 + 11)
                    let shift = u32::from(edit.profile)
                        .wrapping_sub(1)
                        .wrapping_add(PROFILE_BITS_POS);
                    let flag = 1u16.checked_shl(shift).unwrap_or(0);
                    if key == Key::Up {
                        *val |= flag;
                    }
                    if key == Key::Down {
                        *val &= !flag;
                    }
                }
                (previous, *val)
            };
            // C: der Zweig ruft im Unterschied zu den anderen Werten kein `p->func` auf
            finish(entry, row, ctx, screen, previous != now, false);
        }
        // C: OME_Label, OME_String, OME_Back, OME_OSD_Exit, OME_Submenu, OME_Funcall, OME_END
        _ => {}
    }
}

/// Zahl mit einer Taste ändern. C: die Zahlzweige in `cmsHandleKey` (src/main/cms/cms.c:1200) mit
/// C-FIX(F-098): `MIN((int64_t)wert + schritt, (int64_t)max)` bzw. `MAX(… - schritt, …min)` in i64.
#[allow(clippy::too_many_arguments)]
fn change_num<T: Copy + PartialOrd>(
    entry: &Entry,
    key: Key,
    row: &mut Row,
    ctx: &mut Ctx,
    screen: &mut dyn MenuScreen,
    n: &Num<T>,
    to_i64: fn(T) -> i64,
    from_i64: fn(i64) -> T,
) {
    let (previous, now) = {
        let val = (n.at)(ctx);
        let previous = *val;
        if key == Key::Right {
            if *val < n.max {
                // C-FIX(F-098): `*ptr->val = MIN((int64_t)*ptr->val + ptr->step, (int64_t)ptr->max)`
                *val = from_i64((to_i64(*val) + to_i64(n.step)).min(to_i64(n.max)));
            }
        } else if *val > n.min {
            // C-FIX(F-098): `*ptr->val = MAX((int64_t)*ptr->val - ptr->step, (int64_t)ptr->min)`
            *val = from_i64((to_i64(*val) - to_i64(n.step)).max(to_i64(n.min)));
        }
        (previous, *val)
    };
    finish(entry, row, ctx, screen, previous != now, true);
}

/// Gemeinsamer Abschluss der wertändernden Arten. C: `SET_PRINTVALUE`, `setRebootRequired` und
/// `p->func` (als `entry.changed`); `call_changed` ist falsch, wo C kein `func` aufruft.
fn finish(
    entry: &Entry,
    row: &mut Row,
    ctx: &mut Ctx,
    screen: &mut dyn MenuScreen,
    value_changed: bool,
    call_changed: bool,
) {
    row.value = true;
    if value_changed && entry.flags & flag::REBOOT_REQUIRED != 0 {
        ctx.ask.reboot_required = true;
    }
    if call_changed {
        if let Some(run) = entry.changed {
            run(ctx, screen);
        }
    }
}

/// Zeile von den vereinfachten Reglern überschrieben. C: src/main/cms/cms.c:666 (`rowSliderOverride`)
pub fn locked(flags: u16, config: &Config) -> bool {
    let pid = active_pid(config);
    // C: `PID_SIMPLIFIED_TUNING_RP` = 1, `PID_SIMPLIFIED_TUNING_RPY` = 2 (config/simplified_tuning.h:33)
    let rpy = pid.simplified_pids_mode == 2;
    let rp = rpy || pid.simplified_pids_mode == 1;
    let gyro = config.get::<GyroConfig>().simplified_gyro_filter != 0;
    let dterm = pid.simplified_dterm_filter != 0;
    (flags & flag::SLIDER_RP != 0 && rp)
        || (flags & flag::SLIDER_RPY != 0 && rpy)
        || (flags & flag::SLIDER_GYRO != 0 && gyro)
        || (flags & flag::SLIDER_DTERM != 0 && dterm)
}

/// Der Zeiger überspringt diese Zeile. C: src/main/cms/cms.c:691 (`rowIsSkippable`)
pub fn skippable(entry: &Entry, config: &Config) -> bool {
    match &entry.kind {
        // C: OME_Label und OME_String
        Kind::Label(_) | Kind::Str(_) => true,
        // C: nur OME_UINT8, OME_INT8, OME_UINT16 und OME_INT16
        Kind::U8(_) | Kind::I8(_) | Kind::U16(_) | Kind::I16(_) => {
            // C-COMPAT(F-097): C prüft `row->flags == DYNAMIC` auf dem ganzen Markenwort
            // einschliesslich der Art-Bits; die Bedingung trifft nie zu. Zeilen mit `DYNAMIC`
            // überspringt auch C nicht, darum fehlt der Vergleich hier.
            locked(entry.flags, config)
        }
        _ => false,
    }
}

/// Wert rechtsbündig in ein Feld von `size` Zeichen schreiben. C: src/main/cms/cms.c:384
/// (`cmsDrawMenuItemValue` mit `cmsPadToSize` und `cmsPadLeftToSize`, `CMS_OSD_RIGHT_ALIGNED_VALUES`
/// ist gesetzt): `cmsPadToSize` schneidet den Text zuerst auf `size` Zeichen zu (`buf[size] = 0`,
/// es bleiben die linken Zeichen) und füllt danach links mit Leerzeichen auf. Der Text steht ab
/// Spalte `right - size`.
fn draw_field(screen: &mut dyn MenuScreen, layout: &Layout, text: &[u8], y: u8, size: u8) -> u32 {
    let size = usize::from(size);
    // Grösser als 64 Spalten gibt es auf keinem Bildschirm; darüber wäre C ohnehin outside des Puffers.
    let n = size.min(64);
    let mut field = [b' '; 64];
    let len = text.len().min(n);
    field[n - len..n].copy_from_slice(&text[..len]);
    let col = layout.right.wrapping_sub(size as u8);
    write(screen, col, y, &field[..n])
}

/// Dezimaltext wie C. C: src/main/common/typeconversion.c:143 (`itoa` mit `_i2a`): negatives
/// Vorzeichen, danach die Ziffern des Betrags; aus `uint32_t` wird vorher das Bitmuster in `int`
/// gewickelt (Aufruferseite).
fn c_itoa(i: i32, out: &mut [u8; 13]) -> usize {
    let (neg, mag) = if i < 0 {
        (true, (i as u32).wrapping_neg())
    } else {
        (false, i as u32)
    };
    let mut digits = [0u8; 10];
    let mut m = mag;
    let mut nd = 0;
    loop {
        digits[nd] = b'0' + (m % 10) as u8;
        nd += 1;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    let mut len = 0;
    if neg {
        out[len] = b'-';
        len += 1;
    }
    for d in digits[..nd].iter().rev() {
        out[len] = *d;
        len += 1;
    }
    out[len] = 0;
    len
}

/// Tausendstel mit zwei Stellen vor dem Punkt. C: src/main/cms/cms.c:288 (`cmsFormatFloat`)
fn format_float(value: i32, out: &mut [u8; 13]) -> usize {
    // C: `itoa(100000 + value, floatString, 10)` — value ist hier nie negativ (uint8 * uint16),
    // darum hat der Text immer mindestens sechs Stellen
    c_itoa(100000 + value, out);
    out[0] = out[1];
    out[1] = out[2];
    out[2] = b'.';
    // C: endende Nullen und den Punkt entfernen, eine Nachkommastelle behalten
    let mut k = 5;
    while k > 3 {
        if out[k] == b'0' || out[k] == b'.' {
            out[k] = 0;
        } else {
            break;
        }
        k -= 1;
    }
    // C: führende Null zu Leerzeichen
    if out[0] == b'0' {
        out[0] = b' ';
    }
    out.iter().position(|c| *c == 0).unwrap_or(13)
}
