// SPDX-License-Identifier: GPL-3.0-or-later
//! Menü in C und Rust nebeneinander: gleiche Einstellungen, gleiche Tasten, danach Bildschirm, Einstellungen und
//! Aufträge vergleichen.
#![allow(dead_code)]

use bf_cms::engine::{Cms, Env};
use bf_cms::menu::{Info, Menu, MenuScreen, Requests, Storage};
use bf_cms::row::Key;
use bf_cms::{Display, Screen};
use bf_config::gen_pg::{SystemConfig, PG_META};
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::{c_char, c_void, CStr};

/// ARMING_DISABLED_CMS_MENU
pub const CMS_MENU: u32 = 1 << 14;
/// Zeit zwischen zwei Durchläufen des Tasks
pub const PERIOD_US: u64 = 50_000;

/// Ganzzahl von `lo` bis `hi`, beide eingeschlossen.
pub fn pick(rng: &mut Rng, lo: i32, hi: i32) -> i32 {
    lo + (rng.next_u32() % (hi - lo + 1) as u32) as i32
}

/// Bildschirm für Rust mit demselben Verhalten wie der in shim/platform.c
pub struct TestMenu {
    pub cols: u8,
    pub rows: u8,
    /// Zeichen und Attribut, Zeile für Zeile
    pub cells: Vec<(u8, u8)>,
    /// 'w' gelöscht, 'b' Beginn, 'e' Ende, 'r' neu zeichnen, 'h' heartbeat, 'g' übernommen, 'l' freigegeben
    pub calls: String,
    pub grabs: u32,
    pub background: u8,
    pub room: u32,
    pub symbols: bool,
    pub full: bool,
}

impl TestMenu {
    pub fn new(cols: u8, rows: u8) -> Self {
        Self {
            cols,
            rows,
            cells: vec![(b' ', 0); usize::from(cols) * usize::from(rows)],
            calls: String::new(),
            grabs: 0,
            background: 0,
            room: 1024,
            symbols: false,
            full: false,
        }
    }
    /// Alle Zeilen als Text, ohne leere
    pub fn text(&self) -> String {
        lines(&self.cells, self.cols)
    }
}

pub fn lines(cells: &[(u8, u8)], cols: u8) -> String {
    cells
        .chunks(cols.into())
        .enumerate()
        .map(|(y, r)| (y, r.iter().map(|c| char::from(c.0)).collect::<String>()))
        .filter(|(_, r)| !r.trim().is_empty())
        .map(|(y, r)| format!("{y:2} |{r}|\n"))
        .collect()
}

impl Screen for TestMenu {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        for (x, c) in (usize::from(x)..usize::from(self.cols)).zip(text) {
            if y < self.rows {
                self.cells[usize::from(y) * usize::from(self.cols) + x] = (*c, attr);
            }
        }
    }
    fn system(&mut self, _: u8, _: u8, _: u8) {}
    fn device_blink(&self) -> bool {
        false
    }
}

impl Display for TestMenu {
    fn size(&self) -> (u8, u8) {
        (self.cols, self.rows)
    }
    fn clear(&mut self, _wait: bool) {
        self.calls.push('w');
        self.cells.fill((b' ', 0));
    }
    fn begin(&mut self) {
        self.calls.push('b');
    }
    fn commit(&mut self) {
        self.calls.push('e');
    }
    fn redraw(&mut self) {
        self.calls.push('r');
    }
    fn draw(&mut self) -> bool {
        false
    }
    fn busy(&self) -> bool {
        false
    }
    fn ready(&mut self) -> bool {
        true
    }
    fn heartbeat(&mut self) -> bool {
        self.calls.push('h');
        false
    }
    fn grabbed(&self) -> bool {
        self.grabs > 0
    }
}

impl MenuScreen for TestMenu {
    fn grab(&mut self) {
        self.grabs += 1;
        self.calls.push('g');
    }
    fn release(&mut self) {
        assert!(self.grabs > 0, "Bildschirm freigegeben, ohne ihn zu haben");
        self.grabs -= 1;
        self.calls.push('l');
    }
    fn room(&self) -> u32 {
        self.room
    }
    fn put(&mut self, x: u8, y: u8, c: u8) {
        self.write(x, y, 0, &[c]);
    }
    fn full_screen(&self) -> bool {
        self.full
    }
    fn symbols(&self) -> bool {
        self.symbols
    }
    fn background(&mut self, kind: u8) {
        self.background = kind;
    }
    fn foreground(&mut self) {}
}

/// Beide Seiten
pub struct Bench {
    pub fc: Fc,
    pub config: Config,
    pub cms: Cms,
    pub screen: TestMenu,
    /// Anzeigewerte für Rust, aus C gelesen; je Schritt neu
    pub info: Info<'static>,
    /// Aufträge des letzten Schritts
    pub ask: Requests,
    /// Zähler für Rust, zum Vergleich mit C
    saves: u32,
    resets: u32,
    reboot_required: bool,
    blocked: bool,
    /// zuletzt gedrückte Tasten, für die Fehlermeldung
    trail: Vec<String>,
}

impl Bench {
    /// Startet C mit einem Bildschirm von `cols` x `rows` Zeichen.
    pub fn new(cols: u8, rows: u8, change: impl Fn(&mut Config)) -> Self {
        let mut config = test_config();
        change(&mut config);
        let fc = Fc::full();
        fc.boot(&config);
        fc.call("cmsInit"); // sonst käme der Bildschirm über MSP zuerst
        fc.screen_init(cols, rows);
        fc.write("bf_screen_counts", true);
        fc.set_time(2_000_000);
        let mut b = Self {
            fc,
            config,
            cms: Cms::new(),
            screen: TestMenu::new(cols, rows),
            info: Info::default(),
            ask: Requests::default(),
            saves: 0,
            resets: 0,
            reboot_required: false,
            blocked: false,
            trail: Vec::new(),
        };
        b.load_config();
        b.read_info();
        b
    }

    /// Einstellungen aus C übernehmen, denn der Start prüft und berichtigt sie.
    pub fn load_config(&mut self) {
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(b) = self.fc.pg(meta.pgn) {
                let to = self.config.bytes_mut(i);
                if to.len() == b.len() {
                    to.copy_from_slice(&b);
                }
            }
        }
    }

    /// Zufällige Bytes in einer Gruppe, auf beiden Seiten gleich; `change` begrenzt sie auf erlaubte Werte.
    pub fn set(&mut self, change: impl Fn(&mut Config)) {
        change(&mut self.config);
        self.fc.set_config(&self.config);
        self.fc.call("loadPidProfile");
        self.fc.call("loadControlRateProfile");
        self.load_config();
    }

    fn flag(&self, name: &str) -> bool {
        // SAFETY: Alle so gelesenen Funktionen liefern bool und haben keine Parameter.
        unsafe { self.fc.func::<extern "C" fn() -> bool>(name)() }
    }

    /// Werte, die Rust von aussen bekommt
    pub fn read_info(&mut self) {
        // SAFETY: Signaturen aus sensors.h, pid.h, fc/board_info.h.
        unsafe {
            let sensors = self.fc.func::<extern "C" fn(u32) -> bool>("sensors");
            self.info.sensors = (0..16).filter(|b| sensors(1 << b)).map(|b| 1 << b).sum();
            self.info.pid_frequency =
                self.fc.func::<extern "C" fn() -> f32>("pidGetPidFrequency")();
            let text = |name: &str| {
                let p = self.fc.func::<extern "C" fn() -> *const c_char>(name)();
                let v: &'static [u8] = CStr::from_ptr(p).to_bytes().to_vec().leak();
                v
            };
            self.info.manufacturer = text("getManufacturerId");
            self.info.board = text("getBoardName");
        }
        self.info.rc = self.fc.read::<[f32; 8]>("rcData");
        self.info.gyro_calibrated = self.flag("gyroIsCalibrationComplete");
        self.info.acc_done = self.flag("accIsCalibrationComplete");
        self.info.acc_calibrated = self.flag("accHasBeenCalibrated");
        self.info.baro_calibrated = self.flag("baroIsCalibrated");
        self.info.used_mah = self.flag("hasUsedMAh");
        self.info.blackbox_may_edit = self.flag("blackboxMayEditConfig");
        self.info.acc_needed = self.fc.arming_disable_flags() >> 23 & 1 != 0;
        self.info.reboot_required = self.reboot_required;
        self.info.storage = Storage::None;
        self.info.has_flash = false;
        self.info.has_sdcard = false;
        self.info.has_msc = false;
        self.info.has_max7456 = false;
        self.info.has_core_sensor = false;
    }

    /// Knüppel von −1 bis 1: Roll, Nick, Gier, Gas, AUX1 bis AUX4
    pub fn sticks(&mut self, rc: [f32; 8]) {
        self.fc.write("rcData", rc);
        self.info.rc = rc;
    }

    /// Öffnet ein einzelnes Menü. `name`: Symbol in C, etwa `"cms_menu_imu.c:cmsx_menuPid"` oder `"cmsx_menuMisc"`.
    pub fn open(&mut self, menu: &'static Menu, name: &str) {
        let ptr = self.fc.addr(name);
        // SAFETY: Signatur aus der Änderung an cms.c in build.rs.
        unsafe { self.fc.func::<extern "C" fn(*const c_void)>("bf_cms_start")(ptr) };
        self.rust(|cms, env| cms.open_at(menu, env));
        self.trail = vec![format!("öffnen {name}")];
        self.compare();
    }

    fn now(&self) -> u32 {
        self.fc.time() as u32
    }
    fn millis(&self) -> u32 {
        (self.fc.time() / 1000) as u32
    }

    /// Eine Funktion von Rust mit allem, was sie braucht; führt danach die Aufträge aus.
    fn rust<R>(&mut self, run: impl FnOnce(&mut Cms, &mut Env) -> R) -> R {
        let mut ask = Requests::default();
        let r = {
            let mut screens: [&mut dyn MenuScreen; 1] = [&mut self.screen];
            run(
                &mut self.cms,
                &mut Env {
                    screens: &mut screens,
                    config: &mut self.config,
                    info: &self.info,
                    ask: &mut ask,
                },
            )
        };
        self.take(ask);
        r
    }

    /// Aufträge wie die Hauptschleife
    fn take(&mut self, ask: Requests) {
        self.saves += u32::from(ask.save);
        self.resets += u32::from(ask.reboot);
        self.reboot_required |= ask.reboot_required;
        self.info.reboot_required = self.reboot_required;
        if let Some(b) = ask.block_arming {
            self.blocked = b;
        }
        self.ask = ask;
    }

    /// Eine Taste ohne Wartezeit und Zeichnen auf beiden Seiten, danach 50 ms weiter. Vergleicht alles.
    pub fn key(&mut self, key: Key) {
        self.press(key);
        self.paint();
    }

    /// Nur die Taste
    pub fn press(&mut self, key: Key) {
        self.read_info();
        self.trail.push(format!("{key:?}"));
        let ptr: *mut c_void = self.fc.read("pCurrentDisplay");
        // SAFETY: Signatur aus cms.c.
        let c = unsafe {
            self.fc
                .func::<extern "C" fn(*mut c_void, u8) -> u16>("cms.c:cmsHandleKey")(
                ptr, key as u8
            )
        };
        let ms = self.millis();
        let r = self.rust(|cms, env| cms.handle(key, ms, env));
        assert_eq!(r, c, "Pause nach {:?}", self.trail);
        self.compare_config();
    }

    /// Nur zeichnen, danach 50 ms weiter
    pub fn paint(&mut self) {
        self.read_info();
        let ptr: *mut c_void = self.fc.read("pCurrentDisplay");
        let (us, ms) = (self.now(), self.millis());
        // SAFETY: Signatur aus cms.c.
        unsafe {
            self.fc
                .func::<extern "C" fn(*mut c_void, u32)>("cms.c:cmsDrawMenu")(ptr, us)
        };
        self.rust(|cms, env| cms.draw(us, ms, env));
        self.compare();
        self.fc.set_time(self.fc.time() + PERIOD_US);
    }

    /// Ein ganzer Durchlauf des Tasks mit den Knüppeln aus [`Bench::sticks`], danach 50 ms weiter. Vergleicht alles.
    pub fn step(&mut self) {
        self.read_info();
        let (us, ms) = (self.now(), self.millis());
        // SAFETY: Signatur aus cms.h.
        unsafe { self.fc.func::<extern "C" fn(u32)>("cmsHandler")(us) };
        let ask = {
            let mut screens: [&mut dyn MenuScreen; 1] = [&mut self.screen];
            self.cms
                .update(us, &|| ms, &mut screens, &mut self.config, &self.info)
        };
        self.trail.push(format!("{:?}", &self.info.rc[..4]));
        self.take(ask);
        self.compare_config();
        self.compare();
        self.fc.set_time(self.fc.time() + PERIOD_US);
    }

    /// Zeichen und Attribute auf dem Bildschirm von C
    pub fn c_cells(&self) -> Vec<(u8, u8)> {
        // SAFETY: platform.c hält 2 mal 32 mal 64 Byte bereit.
        let c = unsafe {
            self.fc
                .func::<extern "C" fn() -> *const [[[u8; 64]; 32]; 2]>("bf_screen_cells")(
            )
            .read()
        };
        (0..usize::from(self.screen.rows))
            .flat_map(|y| (0..usize::from(self.screen.cols)).map(move |x| (c[0][y][x], c[1][y][x])))
            .collect()
    }

    /// Text der Zeile, auf der der Zeiger in C steht; `None`: Menü geschlossen
    pub fn c_row(&self) -> Option<String> {
        // SAFETY: Signatur aus der Änderung an cms.c in build.rs; der Text ist eine Konstante oder ein Puffer in C.
        unsafe {
            let p = self
                .fc
                .func::<extern "C" fn() -> *const c_char>("bf_cms_row")();
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    /// Bildschirm, Zustand und Aufträge gegen C
    pub fn compare(&self) {
        let tail = &self.trail[self.trail.len().saturating_sub(12)..];
        let c = self.c_cells();
        assert!(
            c == self.screen.cells,
            "nach {tail:?}\nC:\n{}Rust:\n{}",
            lines(&c, self.screen.cols),
            self.screen.text()
        );
        // SAFETY: Signatur aus platform.c.
        let state = unsafe { self.fc.func::<extern "C" fn() -> u32>("bf_screen_state")() };
        assert_eq!(
            self.screen.grabs | u32::from(self.screen.background) << 8,
            state,
            "Benutzer und Hintergrund, nach {tail:?}"
        );
        assert_eq!(
            self.cms.in_menu(),
            self.fc.read::<bool>("cmsInMenu"),
            "offen, nach {tail:?}"
        );
        assert_eq!(
            self.saves,
            self.fc.read::<u32>("bf_cms_saves"),
            "gespeichert, nach {tail:?}"
        );
        assert_eq!(
            self.resets,
            self.fc.read::<u32>("bf_cms_resets"),
            "Neustart, nach {tail:?}"
        );
        assert_eq!(
            self.reboot_required,
            self.flag("getRebootRequired"),
            "Neustart nötig, nach {tail:?}"
        );
        assert_eq!(
            self.blocked,
            self.fc.arming_disable_flags() & CMS_MENU != 0,
            "Armen gesperrt, nach {tail:?}"
        );
    }

    /// Alle Einstellungen gegen C
    pub fn compare_config(&self) {
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(c) = self.fc.pg(meta.pgn) {
                let r = self.config.bytes(i);
                if r.len() == c.len() && r != c {
                    let at = r.iter().zip(&c).position(|(a, b)| a != b).unwrap_or(0);
                    panic!(
                        "Gruppe {} ab Byte {at}: Rust {:?}, C {:?}, nach {:?}",
                        meta.pgn,
                        &r[at..(at + 8).min(r.len())],
                        &c[at..(at + 8).min(c.len())],
                        &self.trail[self.trail.len().saturating_sub(12)..]
                    );
                }
            }
        }
    }

    /// Schliesst das Menü ohne Speichern auf beiden Seiten und beginnt neu.
    pub fn restart(&mut self) {
        if self.fc.read::<bool>("cmsInMenu") {
            let ptr: *mut c_void = self.fc.read("pCurrentDisplay");
            // SAFETY: Signatur aus drivers/display.h.
            unsafe { self.fc.func::<extern "C" fn(*mut c_void)>("displayRelease")(ptr) };
        }
        self.fc.write("cmsInMenu", false);
        // SAFETY: Signaturen aus fc/runtime_config.h.
        unsafe { self.fc.func::<extern "C" fn(u32)>("unsetArmingDisabled")(CMS_MENU) };
        let (cols, rows, room) = (self.screen.cols, self.screen.rows, self.screen.room);
        self.fc.call("bf_screen_clear");
        self.cms = Cms::new();
        self.screen = TestMenu::new(cols, rows);
        self.screen.room = room;
        // SAFETY: Signatur aus platform.c.
        let state = unsafe { self.fc.func::<extern "C" fn() -> u32>("bf_screen_state")() };
        self.screen.background = (state >> 8) as u8;
        self.blocked = false;
    }

    /// Läuft mit `keys` zufälligen Tasten durch ein Menü. Bleibt meist auf den Werten, ändert sie und verlässt das
    /// Menü auf verschiedenen Wegen; danach öffnet es sich neu. Die Kopien der Menüs in C bleiben stehen, darum
    /// behält auch Rust sein [`Cms`].
    pub fn walk(&mut self, menu: &'static Menu, name: &str, keys: usize, rng: &mut Rng) {
        self.open(menu, name);
        self.paint();
        for _ in 0..keys {
            if !self.cms.in_menu() {
                self.open(menu, name);
                self.paint();
            }
            match pick(rng, 0, 99) {
                0..=34 => self.key(Key::Down),
                35..=44 => self.key(Key::Up),
                45..=69 => {
                    let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                    (0..n).for_each(|_| self.press(Key::Right));
                    self.paint();
                }
                70..=92 => {
                    let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                    (0..n).for_each(|_| self.press(Key::Left));
                    self.paint();
                }
                93..=96 => self.key(Key::Esc),
                97 => self.key(Key::SaveMenu),
                _ => (0..pick(rng, 1, 25)).for_each(|_| self.paint()),
            }
        }
    }
}

/// Aktives PID- und Ratenprofil auf beiden Seiten zufällig, dazu zufällige Reglerstellungen
pub fn random_profiles(b: &mut Bench, rng: &mut Rng) {
    let (p, r) = (pick(rng, 0, 3) as u8, pick(rng, 0, 3) as u8);
    b.set(|c| {
        let s = c.get_mut::<SystemConfig>();
        (s.pidProfileIndex, s.activeRateProfile) = (p, r);
    });
}
