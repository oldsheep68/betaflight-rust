// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms.c
//! Kern des Menüs: welche Seite und Zeile, was gezeichnet wird, was eine Taste tut.

use bf_config::gen_pg::OsdConfig;
use bf_config::pg::Config;

use crate::keys::Keys;
use crate::menu::{flag, Ctx, Entry, Exit, Flow, Info, Kind, Menu, MenuScreen, Requests};
use crate::menus::{self, State};
use crate::row::{self, Edit, Key, Layout, Row};

/// C: `CMS_MENU_STACK_LIMIT` (src/main/cms/cms.c:80)
const STACK_LIMIT: usize = 10;
/// C: `CMS_MAX_ROWS` (src/main/cms/cms.c:157)
const MAX_ROWS: usize = 31;
/// C: `CMS_POLL_INTERVAL_US` (src/main/cms/cms.c:130)
const POLL_INTERVAL_US: u32 = 100_000;
/// C: `BUTTON_TIME` (src/main/cms/cms.c:1054)
const BUTTON_TIME: u16 = 250;
/// C: `BUTTON_PAUSE` (src/main/cms/cms.c:1055)
const BUTTON_PAUSE: u16 = 500;
/// C: `SYM_ARROW_SMALL_UP` (src/main/drivers/osd_symbols.h:99)
const SYM_ARROW_SMALL_UP: u8 = 0x75;
/// C: `SYM_ARROW_SMALL_DOWN` (src/main/drivers/osd_symbols.h:100)
const SYM_ARROW_SMALL_DOWN: u8 = 0x76;
/// Platz im Ausgabepuffer, unter dem abgebrochen wird. C: `if (room < 30)` in `cmsDrawMenu`
const ROOM_MIN: u32 = 30;

/// Leeres Menü für den Grundzustand. Wird nie geöffnet, nur damit `Nav` ein `Default` hat.
static EMPTY: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[],
};

/// Ort im Menü. C: `cmsCtx_t` (src/main/cms/cms.c:196)
#[derive(Clone, Copy, Debug)]
struct At {
    menu: &'static Menu,
    /// Seite im Menü. C: `page`
    page: u8,
    /// Zeile auf der Seite. C: `cursorRow`
    row: i8,
}

impl Default for At {
    fn default() -> Self {
        Self {
            menu: &EMPTY,
            page: 0,
            row: 0,
        }
    }
}

/// Menü, Seite und Zeile; bleibt zwischen zwei Durchläufen stehen
#[derive(Debug)]
pub struct Nav {
    /// C: `cmsInMenu`
    open: bool,
    /// Nummer des Bildschirms in `Env::screens`. C: `cmsCurrentDevice`, −1 am Anfang
    device: i8,
    /// Aktueller Ort. C: `currentCtx`
    at: At,
    /// Stapel der Orte. C: `menuStack`
    stack: [At; STACK_LIMIT],
    /// Füllstand des Stapels. C: `menuStackIdx`
    stack_idx: u8,
    /// Zahl der Seiten. C: `pageCount`
    page_count: u8,
    /// Letzte Zeile der Seite. C: `pageMaxRow`
    page_max_row: u8,
    /// Laufzeit-Marken je Zeile. C: `runtimeEntryFlags`, `runtimeTableTicker`
    rows: [Row; MAX_ROWS],
    /// Aufteilung für den Bildschirm. C: `smallScreen`, `leftMenuColumn`, …
    layout: Layout,
    /// Sichtbarkeit eines OSD-Elements bearbeiten. C: `osdElementEditing`, `osdProfileCursor`
    edit: Edit,
    /// C: `saveMenuInhibited`
    save_menu_inhibited: bool,
    /// Zeit der letzten Abfrage laufender Werte. C: `lastPolledUs`
    last_polled_us: u32,
    /// Der Bildschirm wurde gelöscht, alles neu zeichnen. C: `pDisplay->cleared`
    cleared: bool,
    /// Zuletzt gezeichnete Zeigerzeile, −1 nach dem Löschen. C: `pDisplay->cursorRow`
    cursor_row: i8,
    /// Pfeile noch zu zeichnen. C-FIX(F-101): C vergisst sie bei vollem Puffer
    arrows: bool,
}

impl Default for Nav {
    fn default() -> Self {
        Self {
            open: false,
            device: -1,
            at: At::default(),
            stack: [At::default(); STACK_LIMIT],
            stack_idx: 0,
            page_count: 0,
            page_max_row: 0,
            rows: [Row::default(); MAX_ROWS],
            layout: Layout::default(),
            edit: Edit::default(),
            save_menu_inhibited: false,
            last_polled_us: 0,
            cleared: false,
            cursor_row: -1,
            arrows: false,
        }
    }
}

/// Das Menü mit allem, was zwischen zwei Durchläufen stehen bleibt
#[derive(Debug, Default)]
pub struct Cms {
    pub(crate) state: State,
    pub(crate) nav: Nav,
    pub(crate) keys: Keys,
}

/// Was die Funktionen des Menüs je Durchlauf brauchen
pub struct Env<'a, 's> {
    pub screens: &'a mut [&'s mut dyn MenuScreen],
    pub config: &'a mut Config,
    pub info: &'a Info<'a>,
    pub ask: &'a mut Requests,
}

/// Zahl der sichtbaren Zeilen eines Menüs. In C entscheiden `#ifdef` oder `cmsAddMenuEntry`
/// darüber, welche Zeilen überhaupt in der Tabelle stehen; hier filtert `shown`.
fn shown_count(menu: &Menu, ctx: &Ctx) -> usize {
    menu.entries
        .iter()
        .filter(|e| e.shown.is_none_or(|f| f(ctx)))
        .count()
}

/// Der `n`-te sichtbare Eintrag (0-basiert) mit seinem Index in `menu.entries`.
fn shown_at<'m>(menu: &'m Menu, ctx: &Ctx, n: usize) -> Option<(usize, &'m Entry)> {
    menu.entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.shown.is_none_or(|f| f(ctx)))
        .nth(n)
}

/// Zugriff auf Einstellungen, Werte und Aufträge für die Funktionen der Menüs
macro_rules! ctx {
    ($cms:ident, $env:ident) => {
        Ctx {
            config: &mut *$env.config,
            state: &mut $cms.state,
            info: $env.info,
            ask: &mut *$env.ask,
            cleared: false,
            no_save: false,
        }
    };
}

impl Cms {
    pub fn new() -> Self {
        Self::default()
    }

    /// C: `cmsInMenu`
    pub fn in_menu(&self) -> bool {
        let _ = &self.keys; // T-1574 benutzt das
        self.nav.open
    }

    /// Nummer des Bildschirms in `Env::screens`, auf dem das Menü steht oder stand. C: `pCurrentDisplay`
    pub fn screen(&self) -> usize {
        self.nav.device.max(0) as usize
    }

    /// Der zuletzt benutzte Bildschirm bleibt gewählt, auch nach dem Schliessen.
    ///
    /// C: `cmsDisplayPortSelectCurrent` (`src/main/cms/cms.c:110`)
    fn select_current(&mut self, count: usize) {
        let last = count.saturating_sub(1).min(i8::MAX as usize) as i8;
        self.nav.device = self.nav.device.clamp(0, last);
    }

    /// Öffnet das Menü oder wechselt den Bildschirm. C: `cmsMenuOpen` (src/main/cms/cms.c:894)
    pub fn open(&mut self, env: &mut Env) {
        let start_menu: &'static Menu;
        if !self.nav.open {
            // Neuer Öffnungsvorgang
            if env.screens.is_empty() {
                return;
            }
            self.nav.open = true;
            self.select_current(env.screens.len());
            self.nav.at = At::default();
            start_menu = if env.config.get::<OsdConfig>().osd_use_quick_menu != 0 {
                &menus::quick::MENU
            } else {
                &menus::main::MENU
            };
            self.nav.stack_idx = 0;
            env.ask.block_arming = Some(true);
            let bg = env.config.get::<OsdConfig>().cms_background_type;
            if let Some(screen) = env.screens.get_mut(self.screen()) {
                let screen = &mut **screen;
                screen.foreground();
                if bg != 0 {
                    screen.background(bg);
                }
                screen.grab();
                let size = screen.size();
                let full = screen.full_screen();
                self.nav.layout = row::layout(size, full);
            }
            env.ask.osd_resume = true;
        } else {
            // Bildschirm wechseln
            let count = env.screens.len() as i8;
            if count == 0 {
                return;
            }
            let next = (self.nav.device + 1) % count;
            start_menu = self.nav.at.menu;
            if next == self.nav.device {
                return;
            }
            // Zeigerzeile in einen absoluten Wert umrechnen. C: `cmsCursorAbsolute`
            let abs = i16::from(self.nav.at.row)
                + i16::from(self.nav.at.page) * i16::from(self.nav.layout.items);
            self.nav.at.row = abs.min(i16::from(i8::MAX)) as i8;
            let bg = env.config.get::<OsdConfig>().cms_background_type;
            if let Some(old) = env.screens.get_mut(self.nav.device.max(0) as usize) {
                let old = &mut **old;
                old.background(0);
                old.release();
            }
            self.nav.device = next;
            if let Some(new) = env.screens.get_mut(next as usize) {
                let new = &mut **new;
                new.background(bg);
                new.grab();
                let size = new.size();
                let full = new.full_screen();
                self.nav.layout = row::layout(size, full);
            }
            env.ask.osd_resume = true;
        }
        self.menu_change(start_menu, env);
    }

    /// Öffnet ein bestimmtes Menü als unterste Ebene, für Tests einzelner Menüs. Ist das Menü schon offen, geschehen
    /// nichts. Hauptmenü und Schnellmenü werden dabei nicht betreten.
    pub fn open_at(&mut self, menu: &'static Menu, env: &mut Env) {
        if self.nav.open && core::ptr::eq(self.nav.at.menu, menu) {
            return;
        }
        if env.screens.is_empty() {
            return;
        }
        self.nav.open = true;
        self.select_current(env.screens.len());
        self.nav.at = At::default();
        self.nav.stack_idx = 0;
        env.ask.block_arming = Some(true);
        let bg = env.config.get::<OsdConfig>().cms_background_type;
        if let Some(screen) = env.screens.get_mut(self.screen()) {
            let screen = &mut **screen;
            screen.foreground();
            if bg != 0 {
                screen.background(bg);
            }
            screen.grab();
            let size = screen.size();
            let full = screen.full_screen();
            self.nav.layout = row::layout(size, full);
        }
        env.ask.osd_resume = true;
        // Wie `cmsMenuChange`, aber ohne das Haupt- oder Schnellmenü zu betreten.
        self.nav.save_menu_inhibited = false;
        self.nav.at.menu = menu;
        self.nav.at.row = 0;
        let flow = {
            let mut ctx = ctx!(self, env);
            let flow = menu.on_enter.map_or(Flow::Stay, |f| f(&mut ctx));
            if ctx.cleared {
                self.nav.cleared = true;
                self.nav.cursor_row = -1;
            }
            self.nav.save_menu_inhibited = ctx.no_save;
            flow
        };
        match flow {
            Flow::Back => self.menu_back(env),
            Flow::Open(m) => {
                // Das neue Menü öffnen; `menu_change` legt das erste dabei auf den Stapel,
                // danach geschieht nichts weiter.
                self.menu_change(m, env);
            }
            Flow::Exit(e) => self.menu_exit(e, env),
            Flow::Stay => {
                self.page_count(env);
                self.page_select(0, env);
            }
        }
    }

    /// Verarbeitet eine Taste, liefert die Pause danach in ms. C: `cmsHandleKey` (src/main/cms/cms.c:1058)
    pub fn handle(&mut self, key: Key, _millis: u32, env: &mut Env) -> u16 {
        let mut res = BUTTON_TIME;
        if !self.nav.open {
            return res;
        }

        if key == Key::Menu {
            self.open(env);
            return BUTTON_PAUSE;
        }

        if key == Key::Esc {
            if self.nav.edit.on {
                self.nav.edit.on = false;
            } else {
                self.menu_back(env);
            }
            return BUTTON_PAUSE;
        }

        if key == Key::SaveMenu && !self.nav.save_menu_inhibited {
            self.nav.edit.on = false;
            let save = {
                let ctx = ctx!(self, env);
                menus::save_exit::choose(&ctx)
            };
            self.menu_change(save, env);
            return BUTTON_PAUSE;
        }

        // Zeiger bewegen, wenn nicht bearbeitet wird. C: `osdElementEditing`
        if key == Key::Down && !self.nav.edit.on {
            if self.nav.at.row < self.nav.page_max_row as i8 {
                self.nav.at.row += 1;
            } else {
                self.page_next(env);
                self.nav.at.row = 0;
            }
        }

        if key == Key::Up && !self.nav.edit.on {
            self.nav.at.row -= 1;
            // Überschriften, Texte und gesperrte Zeilen überspringen
            loop {
                let skippable = {
                    let ctx = ctx!(self, env);
                    let abs = self.nav.at.page as usize * self.nav.layout.items as usize
                        + self.nav.at.row.max(0) as usize;
                    match shown_at(self.nav.at.menu, &ctx, abs) {
                        Some((_, e)) => row::skippable(e, ctx.config),
                        None => false,
                    }
                };
                if !skippable || self.nav.at.row <= 0 {
                    break;
                }
                self.nav.at.row -= 1;
            }
            let on_label = {
                let ctx = ctx!(self, env);
                let abs = self.nav.at.page as usize * self.nav.layout.items as usize
                    + self.nav.at.row.max(0) as usize;
                match shown_at(self.nav.at.menu, &ctx, abs) {
                    Some((_, e)) => matches!(e.kind, Kind::Label(_)),
                    None => false,
                }
            };
            if self.nav.at.row == -1 || on_label {
                // Zur vorherigen Seite
                self.page_prev(env);
                self.nav.at.row = self.nav.page_max_row as i8;
            }
        }

        if (key == Key::Down || key == Key::Up) && !self.nav.edit.on {
            return res;
        }

        // Die Zeile unter dem Zeiger. C: `p = pageTop + currentCtx.cursorRow`
        let abs_row = self.nav.at.page as usize * self.nav.layout.items as usize
            + self.nav.at.row.max(0) as usize;
        let entry = {
            let ctx = ctx!(self, env);
            shown_at(self.nav.at.menu, &ctx, abs_row).map(|(_, e)| e)
        };
        let Some(entry) = entry else {
            return res;
        };

        match &entry.kind {
            // C: OME_Submenu
            Kind::Submenu(menu, _) => {
                if key == Key::Right {
                    self.menu_change(menu, env);
                    res = BUTTON_PAUSE;
                }
            }
            // C: OME_Funcall
            Kind::Call(run, _) => {
                if key == Key::Right {
                    let device = self.nav.device.max(0) as usize;
                    let (flow, cleared) = {
                        let mut ctx = ctx!(self, env);
                        let flow = match env.screens.get_mut(device) {
                            Some(screen) => run(&mut ctx, &mut **screen),
                            None => Flow::Stay,
                        };
                        (flow, ctx.cleared)
                    };
                    if cleared {
                        self.nav.cleared = true;
                        self.nav.cursor_row = -1;
                    }
                    // C: `if (retval == MENU_CHAIN_BACK) cmsMenuBack(…)`; `Flow::Open` und
                    // `Flow::Exit` wirken wie `cmsMenuChange` bzw. `cmsMenuExit`.
                    match flow {
                        Flow::Stay => {}
                        Flow::Back => self.menu_back(env),
                        Flow::Open(m) => self.menu_change(m, env),
                        Flow::Exit(e) => self.menu_exit(e, env),
                    }
                    if entry.flags & flag::REBOOT_REQUIRED != 0 {
                        env.ask.reboot_required = true;
                    }
                    res = BUTTON_PAUSE;
                }
            }
            // C: OME_OSD_Exit
            Kind::Exit(exit) => {
                if key == Key::Right {
                    self.menu_exit(*exit, env);
                    res = BUTTON_PAUSE;
                }
            }
            // C: OME_Back
            Kind::Back => {
                self.menu_back(env);
                res = BUTTON_PAUSE;
                self.nav.edit.on = false;
            }
            // Werte ändern. C: OME_Bool … OME_INT32
            _ => {
                let device = self.nav.device.max(0) as usize;
                let row_idx = self.nav.at.row.max(0) as usize;
                if let Some(screen) = env.screens.get_mut(device) {
                    if let Some(r) = self.nav.rows.get_mut(row_idx) {
                        let mut ctx = ctx!(self, env);
                        let mut edit = self.nav.edit;
                        row::change(entry, key, r, &mut edit, &mut ctx, &mut **screen);
                        self.nav.edit = edit;
                        if ctx.cleared {
                            self.nav.cleared = true;
                            self.nav.cursor_row = -1;
                        }
                    }
                }
            }
        }
        res
    }

    /// Zeichnet, was sich geändert hat. C: `cmsDrawMenu` (src/main/cms/cms.c:711)
    pub fn draw(&mut self, now_us: u32, millis: u32, env: &mut Env) {
        if !self.nav.open || self.nav.at.menu.entries.is_empty() {
            return;
        }
        let device = self.nav.device.max(0) as usize;
        let Some(screen) = env.screens.get_mut(device) else {
            return;
        };
        let screen = &mut **screen;

        let display_was_cleared = self.nav.cleared;
        let layout = self.nav.layout;
        let rows_count = screen.size().1;
        let top = if layout.small {
            1
        } else {
            (rows_count - self.nav.page_max_row) / 2
        };

        self.nav.cleared = false;

        // Laufende Werte alle 100 ms neu zeichnen. C-FIX(F-099): Differenz mit Überlauf.
        let draw_polled = now_us.wrapping_sub(self.nav.last_polled_us) > POLL_INTERVAL_US;
        if draw_polled {
            self.nav.last_polled_us = now_us;
        }

        let mut room = screen.room();

        // Marken für das Zeichnen setzen
        if display_was_cleared {
            for r in self
                .nav
                .rows
                .iter_mut()
                .take(self.nav.page_max_row as usize + 1)
            {
                r.label = true;
                r.value = true;
            }
            self.nav.arrows = true;
        } else if draw_polled {
            for i in 0..=self.nav.page_max_row as usize {
                let abs = self.nav.at.page as usize * layout.items as usize + i;
                let dynamic = {
                    let ctx = ctx!(self, env);
                    match shown_at(self.nav.at.menu, &ctx, abs) {
                        Some((_, e)) => e.flags & flag::DYNAMIC != 0,
                        None => false,
                    }
                };
                if dynamic {
                    if let Some(r) = self.nav.rows.get_mut(i) {
                        r.value = true;
                    }
                }
            }
        }

        // Zeiger-Manipulation: überspringbare Zeilen überspringen
        loop {
            let abs =
                self.nav.at.page as usize * layout.items as usize + self.nav.at.row.max(0) as usize;
            let skippable = {
                let ctx = ctx!(self, env);
                match shown_at(self.nav.at.menu, &ctx, abs) {
                    Some((_, e)) => row::skippable(e, ctx.config),
                    None => false,
                }
            };
            if !skippable {
                break;
            }
            self.nav.at.row += 1;
        }

        // Alten Zeiger löschen, neuen setzen
        if self.nav.cursor_row >= 0 && self.nav.at.row != self.nav.cursor_row {
            let old = self.nav.cursor_row as u8;
            room = room.saturating_sub(row::write(
                screen,
                layout.left,
                top + old * layout.lines,
                b" ",
            ));
        }

        if room < ROOM_MIN {
            return;
        }

        if self.nav.cursor_row != self.nav.at.row {
            room = room.saturating_sub(row::write(
                screen,
                layout.left,
                top + self.nav.at.row as u8 * layout.lines,
                b">",
            ));
            self.nav.cursor_row = self.nav.at.row;
        }

        if room < ROOM_MIN {
            return;
        }

        // on_display_update. C: `currentCtx.menu->onDisplayUpdate`
        if let Some(on_update) = self.nav.at.menu.on_update {
            let flow = {
                let mut ctx = ctx!(self, env);
                let flow = on_update(&mut ctx);
                if ctx.cleared {
                    self.nav.cleared = true;
                    self.nav.cursor_row = -1;
                }
                flow
            };
            if let Flow::Back = flow {
                self.menu_back(env);
                return;
            }
        }

        // Zeilen zeichnen
        for i in 0..=self.nav.page_max_row as usize {
            let abs = self.nav.at.page as usize * layout.items as usize + i;
            let entry = {
                let ctx = ctx!(self, env);
                shown_at(self.nav.at.menu, &ctx, abs).map(|(_, e)| e)
            };
            let Some(entry) = entry else {
                break;
            };
            let y = top + i as u8 * layout.lines;

            // Text links
            let has_label = self.nav.rows.get(i).is_some_and(|r| r.label);
            if has_label {
                let coloff = layout.left
                    + if matches!(entry.kind, Kind::Label(_)) {
                        0
                    } else {
                        1
                    };
                let n = match entry.label {
                    Some(say) => {
                        let mut text = bf_io::osd::Text::new();
                        {
                            let ctx = ctx!(self, env);
                            say(&ctx, &mut text);
                        }
                        let bytes = text.as_bytes();
                        let mut buf = [0u8; 64];
                        let n = bytes.len().min(buf.len());
                        buf[..n].copy_from_slice(&bytes[..n]);
                        row::write(screen, coloff, y, &buf[..n])
                    }
                    None => row::write(screen, coloff, y, entry.text.as_bytes()),
                };
                room = room.saturating_sub(n);
                if let Some(r) = self.nav.rows.get_mut(i) {
                    r.label = false;
                }
                if room < ROOM_MIN {
                    return;
                }
            }

            // Durch vereinfachte Regler überschriebene Werte markieren
            let locked = {
                let ctx = ctx!(self, env);
                row::locked(entry.flags, ctx.config)
            };
            if locked {
                // C: `displayWriteChar(pDisplay, leftMenuColumn - 1, …)`; bei kleiner Schrift ist
                // die Spalte 255 und das Treiberbild verwirft sie.
                screen.put(layout.left.wrapping_sub(1), y, b'S');
            }

            // Wert rechts
            let selected = i as i8 == self.nav.at.row;
            let draw = self.nav.rows.get(i).is_some_and(|r| r.value || r.scroll);
            if draw {
                if let Some(r) = self.nav.rows.get_mut(i) {
                    let mut ctx = ctx!(self, env);
                    let edit = self.nav.edit;
                    let cnt = row::draw_value(
                        entry, &layout, y, selected, r, &edit, millis, &mut ctx, screen,
                    );
                    if ctx.cleared {
                        self.nav.cleared = true;
                        self.nav.cursor_row = -1;
                    }
                    room = room.saturating_sub(cnt);
                    if room < ROOM_MIN {
                        return;
                    }
                }
            }
        }

        // Pfeile für weitere Seiten. C-FIX(F-101): bleiben vorgemerkt, bis alle Zeilen gezeichnet sind.
        if self.nav.arrows && layout.left > 0 {
            self.nav.arrows = false;
            if self.nav.at.page > 0 {
                let symbol = if screen.symbols() {
                    SYM_ARROW_SMALL_UP
                } else {
                    b'^'
                };
                screen.put(layout.left - 1, top, symbol);
            }
            if self.nav.at.page < self.nav.page_count - 1 {
                let symbol = if screen.symbols() {
                    SYM_ARROW_SMALL_DOWN
                } else {
                    b'v'
                };
                screen.put(layout.left - 1, top + self.nav.page_max_row, symbol);
            }
        }
    }

    /// Zählt die Seiten des aktuellen Menüs. C: `cmsMenuCountPage` (src/main/cms/cms.c:629)
    fn page_count(&mut self, env: &mut Env) {
        let count = {
            let ctx = ctx!(self, env);
            shown_count(self.nav.at.menu, &ctx)
        };
        let items = self.nav.layout.items as usize;
        // C: `(p - entries - 1) / maxMenuItems + 1`; bei 0 Einträgen ergibt C 1 (Abschneiden gegen 0).
        self.nav.page_count = (count.saturating_sub(1) / items.max(1) + 1) as u8;
    }

    /// Wählt eine Seite aus und löscht den Bildschirm. C: `cmsPageSelect` (src/main/cms/cms.c:264)
    fn page_select(&mut self, new_page: i8, env: &mut Env) {
        let count = self.nav.page_count as i8;
        if count <= 0 {
            return;
        }
        self.nav.at.page = ((new_page + count) % count) as u8;
        self.update_max_row(env);
        // Laufzeit-Marken der Seite zurücksetzen. C: `runtimeEntryFlags[i] = p->flags`
        for r in self
            .nav
            .rows
            .iter_mut()
            .take(self.nav.page_max_row as usize + 1)
        {
            *r = Row::default();
        }
        // Bildschirm löschen. C: `displayClearScreen(instance, DISPLAY_CLEAR_WAIT)`
        self.nav.cleared = true;
        self.nav.cursor_row = -1;
        if let Some(screen) = env.screens.get_mut(self.nav.device.max(0) as usize) {
            screen.clear(true);
        }
    }

    /// Nächste Seite. C: `cmsPageNext`
    fn page_next(&mut self, env: &mut Env) {
        let page = self.nav.at.page as i8;
        self.page_select(page + 1, env);
    }

    /// Vorherige Seite. C: `cmsPagePrev`
    fn page_prev(&mut self, env: &mut Env) {
        let page = self.nav.at.page as i8;
        self.page_select(page - 1, env);
    }

    /// Letzte Zeile der aktuellen Seite bestimmen. C: `cmsUpdateMaxRow` (src/main/cms/cms.c:226)
    fn update_max_row(&mut self, env: &mut Env) {
        let start = self.nav.at.page as usize * self.nav.layout.items as usize;
        let mut count = 0usize;
        {
            let ctx = ctx!(self, env);
            let mut n = start;
            while shown_at(self.nav.at.menu, &ctx, n).is_some() {
                count += 1;
                n += 1;
            }
        }
        let items = self.nav.layout.items as usize;
        if count > items {
            count = items;
        }
        if count > MAX_ROWS {
            count = MAX_ROWS;
        }
        // C: `pageMaxRow--`; bei 0 Zeilen bleibt es in Rust 0 statt 255.
        self.nav.page_max_row = count.saturating_sub(1) as u8;
    }

    /// Eine Ebene zurück. C: `cmsMenuBack` (src/main/cms/cms.c:637)
    fn menu_back(&mut self, env: &mut Env) {
        // onExit entscheiden lassen. C: `currentCtx.menu->onExit(pDisplay, pageTop + currentCtx.cursorRow)`
        let back = {
            let ctx = ctx!(self, env);
            let abs = self.nav.at.page as usize * self.nav.layout.items as usize
                + self.nav.at.row.max(0) as usize;
            matches!(
                shown_at(self.nav.at.menu, &ctx, abs),
                Some((_, e)) if matches!(e.kind, Kind::Back)
            )
        };
        let stay = {
            let mut ctx = ctx!(self, env);
            let flow = self
                .nav
                .at
                .menu
                .on_exit
                .map_or(Flow::Stay, |f| f(&mut ctx, back));
            if ctx.cleared {
                self.nav.cleared = true;
                self.nav.cursor_row = -1;
            }
            matches!(flow, Flow::Back)
        };
        if stay {
            return;
        }

        self.nav.save_menu_inhibited = false;

        if self.nav.stack_idx == 0 {
            return;
        }

        self.nav.stack_idx -= 1;
        self.nav.at = self.nav.stack[self.nav.stack_idx as usize];

        self.page_count(env);
        let page = self.nav.at.page;
        self.page_select(page as i8, env);
    }

    /// Zu einem anderen Menü wechseln. C: `cmsMenuChange` (src/main/cms/cms.c:852)
    fn menu_change(&mut self, menu: &'static Menu, env: &mut Env) {
        if core::ptr::eq(menu, self.nav.at.menu) {
            // Gleiches Menü: Zeigerzeile ist absolut gespeichert; in Seite + relativ umrechnen.
            let abs = self.nav.at.row;
            let items = self.nav.layout.items as i8;
            self.nav.at.row = if items > 0 { abs % items } else { 0 };
            self.page_count(env);
            self.page_select(if items > 0 { abs / items } else { 0 }, env);
            return;
        }

        self.nav.save_menu_inhibited = false;

        // Aktuelles Menü auf den Stapel. C: `if (currentCtx.menu && pMenu != &cmsx_menuMain)`
        let has_current = !self.nav.at.menu.entries.is_empty();
        let opening_main = core::ptr::eq(menu, &menus::main::MENU);
        if has_current && !opening_main {
            if self.nav.stack_idx as usize >= STACK_LIMIT - 1 {
                // Stapelgrenze erreicht
                return;
            }
            self.nav.stack[self.nav.stack_idx as usize] = self.nav.at;
            self.nav.stack_idx += 1;
        }

        self.nav.at.menu = menu;
        self.nav.at.row = 0;

        let flow = {
            let mut ctx = ctx!(self, env);
            let flow = menu.on_enter.map_or(Flow::Stay, |f| f(&mut ctx));
            if ctx.cleared {
                self.nav.cleared = true;
                self.nav.cursor_row = -1;
            }
            self.nav.save_menu_inhibited = ctx.no_save;
            flow
        };
        match flow {
            Flow::Back => self.menu_back(env),
            Flow::Open(m) => {
                // Das neue Menü öffnen; `menu_change` legt das erste dabei auf den Stapel,
                // danach geschieht nichts weiter.
                self.menu_change(m, env);
            }
            Flow::Exit(e) => self.menu_exit(e, env),
            Flow::Stay => {
                self.page_count(env);
                self.page_select(0, env);
            }
        }
    }

    /// Menü verlassen. C: `cmsMenuExit` (src/main/cms/cms.c:991)
    fn menu_exit(&mut self, exit: Exit, env: &mut Env) {
        match exit {
            Exit::PopupSave | Exit::PopupSaveReboot => {
                // onExit des offenen Menüs, dann des Stapels von oben nach unten.
                {
                    let mut ctx = ctx!(self, env);
                    if let Some(on_exit) = self.nav.at.menu.on_exit {
                        let _ = on_exit(&mut ctx, false);
                    }
                    if ctx.cleared {
                        self.nav.cleared = true;
                        self.nav.cursor_row = -1;
                    }
                }
                for i in (0..self.nav.stack_idx as usize).rev() {
                    let at = self.nav.stack[i];
                    if let Some(on_exit) = at.menu.on_exit {
                        let mut ctx = ctx!(self, env);
                        let _ = on_exit(&mut ctx, false);
                        if ctx.cleared {
                            self.nav.cleared = true;
                            self.nav.cursor_row = -1;
                        }
                    }
                }
                env.ask.save = true;
            }
            Exit::Leave | Exit::PopupExitReboot => {}
        }

        self.nav.open = false;

        if let Some(screen) = env.screens.get_mut(self.nav.device.max(0) as usize) {
            screen.background(0);
            screen.release();
        }
        self.nav.at.menu = &EMPTY;

        if matches!(exit, Exit::PopupSaveReboot | Exit::PopupExitReboot) {
            if let Some(screen) = env.screens.get_mut(self.nav.device.max(0) as usize) {
                screen.clear(true);
                row::write(&mut **screen, 5, 3, b"REBOOTING...");
                screen.redraw();
            }
            env.ask.reboot = true;
        }

        env.ask.block_arming = Some(false);
    }
}
