// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_blackbox.c
//! BLACKBOX gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::engine::{Cms, Env};
use bf_cms::menu::{Ctx, Info, MenuScreen, Requests, Storage};
use bf_cms::menus::blackbox;
use bf_cms::menus::State;
use bf_cms::row::Key;
use bf_cms::{Display, Screen};
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{BlackboxConfig, SystemConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use std::ffi::c_char;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Alle anderen Tasten und ihre Verteilung
/// wie in `walk`.
fn walk_blackbox(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&blackbox::MENU, "cmsx_menuBlackbox");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&blackbox::MENU, "cmsx_menuBlackbox");
            b.paint();
        }
        match pick(rng, 0, 99) {
            0..=34 => b.key(Key::Down),
            35..=44 => b.key(Key::Up),
            45..=69 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                (0..n).for_each(|_| b.press(Key::Right));
                b.paint();
            }
            70..=92 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                (0..n).for_each(|_| b.press(Key::Left));
                b.paint();
            }
            93..=96 => b.key(Key::Esc),
            _ => (0..pick(rng, 1, 25)).for_each(|_| b.paint()),
        }
    }
}

/// Die Namen der Samplerate stehen in `LOOKUP` an der Stelle, die `rg -n '"1/1", "1/2"'`
/// in `crates/bf-config/src/gen_cli.rs` findet (Zeile 5927), von `LOOKUP` (Zeile 5888) an
/// gezählt: Tabelle 14. C: `cmsx_BlackboxRateNames`
/// (src/main/cms/cms_menu_blackbox.c:73-79).
#[test]
fn rate_names_are_lookup_table_14() {
    assert_eq!(LOOKUP[14], &["1/1", "1/2", "1/4", "1/8", "1/16"][..]);
}

/// Die Namen der Debug-Modi stehen in `LOOKUP` an der Stelle, die `rg -n '"CYCLETIME"'`
/// in `crates/bf-config/src/gen_cli.rs` findet (Zeile 6040), von `LOOKUP` an gezählt:
/// Tabelle 24. C: `debugModeNames` (src/main/build/debug.c:29).
#[test]
fn debug_mode_names_are_lookup_table_24() {
    assert_eq!(LOOKUP[24].first(), Some(&"NONE"));
    assert_eq!(LOOKUP[24].get(1), Some(&"CYCLETIME"));
    // C: `DEBUG_COUNT` = 116 (src/main/build/debug.h:228), also 116 Namen.
    assert_eq!(LOOKUP[24].len(), 116);
}

/// BLACKBOX mit zufälligen Startwerten: 5000 Tasten auf 30 x 16.
/// Startwerte: Gerät 0..=3, Rate 0..=4, `debug_mode` über die ganze Tabelle
/// (lange Namen laufen). In C sind `USE_FLASHFS`, `USE_SDCARD` und `USE_USB_MSC`
/// nicht an (shim-full/target.h), darum zeigt C immer "---" und "0B", und
/// `blackboxValidateConfig` setzt Gerät 1 und 2 auf 0 zurück; Rust mit
/// `has_flash = false` und `has_sdcard = false` tut dasselbe.
#[test]
fn blackbox_walk_matches_c() {
    let mut rng = Rng::new(1588);
    let device = pick(&mut rng, 0, 3) as u8;
    let rate = pick(&mut rng, 0, 4) as u8;
    let debug_mode = pick(&mut rng, 0, 115) as u8;
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<BlackboxConfig>().device = device;
        c.get_mut::<BlackboxConfig>().sample_rate = rate;
        c.get_mut::<SystemConfig>().debug_mode = debug_mode;
    });
    walk_blackbox(&mut b, 5000, &mut rng);
}

// ---------------------------------------------------------------------------
// Feste Erwartungen ohne C
// ---------------------------------------------------------------------------

/// Öffnet das BLACKBOX-Menü nur in Rust mit gegebenen `Info`-Werten und liefert den
/// Bildschirmtext. Ohne C: `Info` wird nicht aus C gelesen, sondern fest gesetzt.
fn rust_blackbox_screen(info: &Info<'static>) -> String {
    let mut cms = bf_cms::engine::Cms::new();
    let mut config = bf_config::pg::Config::default();
    let mut screen = TestMenu::new(30, 16);
    screen.symbols = true;
    // Öffnen (ruft on_enter).
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.open_at(
            &blackbox::MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    // Zeichnen.
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.draw(
            0,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    screen.text()
}

/// PID-Frequenz-Text für feste Frequenzen. C: `cmsx_Blackbox_onEnter`
/// (src/main/cms/cms_menu_blackbox.c:228-233).
/// Bis 1000 Hz: `%3dHZ`; darüber: `%1d.%02dKHZ` mit `(pidFreq / 10) / 100` und
/// `(pidFreq / 10) % 100`.
#[test]
fn pid_freq_texts() {
    let base = Info {
        blackbox_may_edit: true,
        ..Info::default()
    };

    // 500 Hz: "%3dHZ" → "500HZ"
    let info = Info {
        pid_frequency: 500.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("500HZ"), "500 Hz fehlt:\n{text}");

    // 999 Hz: "%3dHZ" → "999HZ"
    let info = Info {
        pid_frequency: 999.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("999HZ"), "999 Hz fehlt:\n{text}");

    // 1000 Hz: nicht über 1000, also "%3dHZ" → "1000HZ" (vier Stellen, Breite ist Minimum)
    let info = Info {
        pid_frequency: 1000.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("1000HZ"), "1000 Hz fehlt:\n{text}");

    // 1001 Hz: über 1000, also "%1d.%02dKHZ" → (1001/10)/100 = 1, (1001/10)%100 = 0 → "1.00KHZ"
    let info = Info {
        pid_frequency: 1001.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("1.00KHZ"), "1001 Hz fehlt:\n{text}");

    // 3200 Hz: (3200/10)/100 = 3, (3200/10)%100 = 20 → "3.20KHZ"
    let info = Info {
        pid_frequency: 3200.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("3.20KHZ"), "3200 Hz fehlt:\n{text}");

    // 8000 Hz: (8000/10)/100 = 8, (8000/10)%100 = 0 → "8.00KHZ"
    let info = Info {
        pid_frequency: 8000.0,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("8.00KHZ"), "8000 Hz fehlt:\n{text}");
}

/// Statustexte für die verschiedenen Speicherzustände. C: `cmsx_Blackbox_GetDeviceStatus`
/// (src/main/cms/cms_menu_blackbox.c:89-160).
#[test]
fn storage_status_texts() {
    let base = Info {
        blackbox_may_edit: true,
        ..Info::default()
    };

    // Kein Speicher: "---", "0B", "0B"
    let info = Info {
        storage: Storage::None,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("---"), "Status --- fehlt:\n{text}");
    assert!(text.contains("0B"), "0B fehlt:\n{text}");

    // Flash bereit: "READY", used/free in KB
    let info = Info {
        storage: Storage::Flash(100, 200),
        has_flash: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("READY"), "READY fehlt:\n{text}");
    assert!(text.contains("100KB"), "100KB fehlt:\n{text}");
    assert!(text.contains("200KB"), "200KB fehlt:\n{text}");

    // Flash Fehler: "FAULT", "0KB", "0KB"
    let info = Info {
        storage: Storage::FlashFault,
        has_flash: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("FAULT"), "FAULT fehlt:\n{text}");
    assert!(text.contains("0KB"), "0KB fehlt:\n{text}");

    // Karte bereit: "READY", used/free in MB
    let info = Info {
        storage: Storage::Card(50, 100),
        has_sdcard: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("READY"), "READY fehlt:\n{text}");
    assert!(text.contains("50MB"), "50MB fehlt:\n{text}");
    assert!(text.contains("100MB"), "100MB fehlt:\n{text}");

    // Karte fehlt: "NO CARD", "0MB", "0MB"
    let info = Info {
        storage: Storage::CardMissing,
        has_sdcard: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("NO CARD"), "NO CARD fehlt:\n{text}");
    assert!(text.contains("0MB"), "0MB fehlt:\n{text}");

    // Karte Fehler: "FAULT", "0MB", "0MB"
    let info = Info {
        storage: Storage::CardFault,
        has_sdcard: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("FAULT"), "FAULT fehlt:\n{text}");

    // Karte initialisiert: "INIT", "0MB", "0MB"
    let info = Info {
        storage: Storage::CardInit,
        has_sdcard: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("INIT"), "INIT fehlt:\n{text}");
}

/// ERASE FLASH ist nur mit `has_flash` sichtbar; USB MASS STORAGE nur mit `has_msc`.
/// C: `#ifdef USE_FLASHFS` und `#ifdef USE_USB_MSC`
/// (src/main/cms/cms_menu_blackbox.c:313-316).
#[test]
fn erase_and_msc_entries_only_with_hardware() {
    let base = Info {
        blackbox_may_edit: true,
        ..Info::default()
    };

    // Ohne Flash und ohne MSC: beide Zeilen fehlen.
    let info = Info {
        has_flash: false,
        has_msc: false,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(
        !text.contains("ERASE FLASH"),
        "ERASE FLASH ohne Flash:\n{text}"
    );
    assert!(
        !text.contains("USB MASS STORAGE"),
        "USB MASS STORAGE ohne MSC:\n{text}"
    );

    // Mit Flash: ERASE FLASH ist da, USB MASS STORAGE nicht.
    let info = Info {
        has_flash: true,
        has_msc: false,
        storage: Storage::Flash(0, 100),
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(text.contains("ERASE FLASH"), "ERASE FLASH fehlt:\n{text}");
    assert!(
        !text.contains("USB MASS STORAGE"),
        "USB MASS STORAGE ohne MSC:\n{text}"
    );

    // Mit MSC: USB MASS STORAGE ist da, ERASE FLASH nicht.
    let info = Info {
        has_flash: false,
        has_msc: true,
        ..base
    };
    let text = rust_blackbox_screen(&info);
    assert!(
        !text.contains("ERASE FLASH"),
        "ERASE FLASH ohne Flash:\n{text}"
    );
    assert!(
        text.contains("USB MASS STORAGE"),
        "USB MASS STORAGE fehlt:\n{text}"
    );
}

/// `blackboxValidateConfig`: Gerät 1 nur mit `has_flash`, 2 nur mit `has_sdcard`,
/// 3 immer, sonst 0. C: `blackboxValidateConfig` (src/main/blackbox/blackbox.c:1085).
/// Der Test öffnet das Menü, verlässt mit Esc und prüft die Konfiguration.
#[test]
fn device_validation_on_exit() {
    // Hilfsfunktion: öffnet das Menü nur in Rust, verlässt mit Esc, liefert das Gerät.
    fn run_device(info: &Info<'static>, device: u8) -> u8 {
        let mut cms = bf_cms::engine::Cms::new();
        let mut config = bf_config::pg::Config::default();
        config.get_mut::<BlackboxConfig>().device = device;
        let mut screen = TestMenu::new(30, 16);
        // Öffnen.
        {
            let mut ask = Requests::default();
            let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
            cms.open_at(
                &blackbox::MENU,
                &mut Env {
                    screens: &mut screens,
                    config: &mut config,
                    info,
                    ask: &mut ask,
                },
            );
        }
        // Esc verlässt das Menü und ruft on_exit.
        {
            let mut ask = Requests::default();
            let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
            cms.handle(
                Key::Esc,
                0,
                &mut Env {
                    screens: &mut screens,
                    config: &mut config,
                    info,
                    ask: &mut ask,
                },
            );
        }
        config.get::<BlackboxConfig>().device
    }

    let base = Info {
        blackbox_may_edit: true,
        ..Info::default()
    };

    // Gerät 0 (NONE) bleibt 0.
    assert_eq!(run_device(&base, 0), 0);

    // Gerät 1 (FLASH) ohne has_flash → 0.
    assert_eq!(run_device(&base, 1), 0);
    // Gerät 1 (FLASH) mit has_flash → 1.
    let info = Info {
        has_flash: true,
        ..base
    };
    assert_eq!(run_device(&info, 1), 1);

    // Gerät 2 (SDCARD) ohne has_sdcard → 0.
    assert_eq!(run_device(&base, 2), 0);
    // Gerät 2 (SDCARD) mit has_sdcard → 2.
    let info = Info {
        has_sdcard: true,
        ..base
    };
    assert_eq!(run_device(&info, 2), 2);

    // Gerät 3 (SERIAL) immer gültig → 3.
    assert_eq!(run_device(&base, 3), 3);

    // Gerät 4 und darüber → 0.
    assert_eq!(run_device(&base, 4), 0);

    // Ohne blackbox_may_edit wird das Gerät nicht geschrieben.
    let info = Info {
        blackbox_may_edit: false,
        ..base
    };
    assert_eq!(run_device(&info, 1), 1);
}

// ---------------------------------------------------------------------------
// Genaue Zeilen und Abläufe ohne C
// ---------------------------------------------------------------------------

/// Bildschirm, der jeden Schreibzugriff mit Spalte, Zeile und Text aufzeichnet.
/// So lässt sich prüfen, wo ein Text steht, auch wenn das Menü ihn gleich wieder
/// überschreibt oder der Bildschirm danach gelöscht wird.
struct Rec {
    cols: u8,
    rows: u8,
    cells: Vec<(u8, u8)>,
    /// Alle Schreibzugriffe seit dem letzten [`Rec::snapshot`]: Spalte, Zeile, Text
    log: Vec<(u8, u8, Vec<u8>)>,
    clears: u32,
    redraws: u32,
    grabs: u32,
}

impl Rec {
    fn new(cols: u8, rows: u8) -> Self {
        Self {
            cols,
            rows,
            cells: vec![(b' ', 0); usize::from(cols) * usize::from(rows)],
            log: Vec::new(),
            clears: 0,
            redraws: 0,
            grabs: 0,
        }
    }

    /// Alle Zeilen als Text, auch leere.
    fn rows_text(&self) -> Vec<String> {
        self.cells
            .chunks(usize::from(self.cols))
            .map(|r| r.iter().map(|c| char::from(c.0)).collect())
            .collect()
    }

    /// Bildschirm wie [`TestMenu::text`].
    fn text(&self) -> String {
        lines(&self.cells, self.cols)
    }

    /// Spalte und Zeile, an die `text` geschrieben wurde; `None`, wenn nie.
    fn written(&self, text: &str) -> Option<(u8, u8)> {
        self.log
            .iter()
            .find(|(_, _, t)| t.as_slice() == text.as_bytes())
            .map(|(x, y, _)| (*x, *y))
    }

    /// Legt den Aufzeichnungszustand für die Prüfung des nächsten Tastendrucks an.
    fn snapshot(&mut self) {
        self.log.clear();
        self.clears = 0;
        self.redraws = 0;
    }
}

impl Screen for Rec {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        self.log.push((x, y, text.to_vec()));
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

impl Display for Rec {
    fn size(&self) -> (u8, u8) {
        (self.cols, self.rows)
    }
    fn clear(&mut self, _wait: bool) {
        self.clears += 1;
        self.cells.fill((b' ', 0));
    }
    fn begin(&mut self) {}
    fn commit(&mut self) {}
    fn redraw(&mut self) {
        self.redraws += 1;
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
        false
    }
    fn grabbed(&self) -> bool {
        self.grabs > 0
    }
}

impl MenuScreen for Rec {
    fn grab(&mut self) {
        self.grabs += 1;
    }
    fn release(&mut self) {
        self.grabs = self.grabs.saturating_sub(1);
    }
    fn room(&self) -> u32 {
        1024
    }
    fn put(&mut self, x: u8, y: u8, c: u8) {
        self.write(x, y, 0, &[c]);
    }
    fn full_screen(&self) -> bool {
        false
    }
    fn symbols(&self) -> bool {
        false
    }
    fn background(&mut self, _kind: u8) {}
    fn foreground(&mut self) {}
}

/// Das BLACKBOX-Menü nur in Rust, mit aufzeichnendem Bildschirm und eigenem Auftragspuffer.
struct Rig {
    cms: Cms,
    config: Config,
    screen: Rec,
    info: Info<'static>,
    ask: Requests,
}

impl Rig {
    fn new(info: Info<'static>) -> Self {
        Self {
            cms: Cms::new(),
            config: Config::default(),
            screen: Rec::new(30, 16),
            info,
            ask: Requests::default(),
        }
    }

    fn open(&mut self) {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut self.screen];
        self.cms.open_at(
            &blackbox::MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut self.config,
                info: &self.info,
                ask: &mut self.ask,
            },
        );
    }

    fn key(&mut self, key: Key) {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut self.screen];
        self.cms.handle(
            key,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut self.config,
                info: &self.info,
                ask: &mut self.ask,
            },
        );
    }

    fn draw(&mut self) {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut self.screen];
        self.cms.draw(
            0,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut self.config,
                info: &self.info,
                ask: &mut self.ask,
            },
        );
    }

    /// Sauberen Ausgangszustand für die Prüfung des nächsten Tastendrucks schaffen.
    fn snapshot(&mut self) {
        self.screen.snapshot();
        self.ask = Requests::default();
    }
}

/// Öffnet das Menü nur in Rust mit gegebenen `Info`-Werten und liefert alle Bildschirmzeilen.
fn rust_blackbox_rows(info: &Info<'static>) -> Vec<String> {
    let mut rig = Rig::new(*info);
    rig.open();
    rig.draw();
    rig.screen.rows_text()
}

/// Der Text hinter `label` in seiner Bildschirmzeile, ohne umgebende Leerzeichen.
/// Der Wert einer Textzeile ist der einzige Text rechts vom Label.
fn value_in(rows: &[String], label: &str) -> String {
    let row = rows
        .iter()
        .find(|r| r.contains(label))
        .unwrap_or_else(|| panic!("Zeile mit {label} fehlt"));
    let end = row.find(label).unwrap_or(0) + label.len();
    row[end..].trim().to_string()
}

/// `true`, wenn der Zeiger `>` in der Zeile mit `label` steht (Spalte 2 bei 30 Spalten).
fn cursor_on(rows: &[String], label: &str) -> bool {
    rows.iter()
        .any(|r| r.contains(label) && r.as_bytes().get(2) == Some(&b'>'))
}

/// Öffnet das Menü und stellt den Zeiger auf die sichtbare Zeile `row` (ab 0).
/// Nach dem ersten Zeichnen steht der Zeiger auf SAMPLERATE (Zeile 2), die Überschrift
/// und die PID-Frequenz überspringt er; darum ab dort abwärts zählen.
fn open_at_row(info: Info<'static>, row: u8) -> Rig {
    let mut rig = Rig::new(info);
    rig.open();
    rig.draw();
    for _ in 2..row {
        rig.key(Key::Down);
    }
    rig.draw();
    rig
}

/// Status, Belegt und Frei je Speicherzustand exakt in ihrer eigenen Zeile.
/// C: `cmsx_Blackbox_GetDeviceStatus` (src/main/cms/cms_menu_blackbox.c:89-160):
/// ohne funktionierenden Speicher bleibt die Zahl 0, die Einheit richtet sich nach dem Gerät.
#[test]
fn storage_rows_exact() {
    // (Speicher, has_flash, has_sdcard, Status, Belegt, Frei)
    let cases: &[(Storage, bool, bool, &str, &str, &str)] = &[
        (Storage::None, false, false, "---", "0B", "0B"),
        (
            Storage::Flash(100, 200),
            true,
            false,
            "READY",
            "100KB",
            "200KB",
        ),
        (Storage::Flash(0, 0), true, false, "READY", "0KB", "0KB"),
        (Storage::FlashFault, true, false, "FAULT", "0KB", "0KB"),
        (
            Storage::Card(50, 100),
            false,
            true,
            "READY",
            "50MB",
            "100MB",
        ),
        (Storage::Card(0, 0), false, true, "READY", "0MB", "0MB"),
        (Storage::CardMissing, false, true, "NO CARD", "0MB", "0MB"),
        (Storage::CardFault, false, true, "FAULT", "0MB", "0MB"),
        (Storage::CardInit, false, true, "INIT", "0MB", "0MB"),
    ];
    for &(storage, has_flash, has_sdcard, status, used, free) in cases {
        let info = Info {
            storage,
            has_flash,
            has_sdcard,
            blackbox_may_edit: true,
            ..Info::default()
        };
        let rows = rust_blackbox_rows(&info);
        assert_eq!(
            value_in(&rows, "(STATUS)"),
            status,
            "Status bei {storage:?}"
        );
        assert_eq!(value_in(&rows, "(USED)"), used, "Belegt bei {storage:?}");
        assert_eq!(value_in(&rows, "(FREE)"), free, "Frei bei {storage:?}");
    }
}

/// ERASE FLASH mit vorhandenem Flash: Bildschirm löschen, `ERASING FLASH...` in Spalte 5,
/// Zeile 3, neu zeichnen, Auftrag an den Aufrufer, eine Ebene zurück.
/// C: `cmsx_EraseFlash` (src/main/cms/cms_menu_blackbox.c:167-193); das Warten und Piepsen
/// macht hier der Aufrufer, darum heisst der Auftrag `erase_flash`.
#[test]
fn erase_flash_with_flash() {
    let info = Info {
        has_flash: true,
        storage: Storage::Flash(100, 200),
        blackbox_may_edit: true,
        ..Info::default()
    };
    let mut rig = open_at_row(info, 8);
    assert!(
        cursor_on(&rig.screen.rows_text(), "ERASE FLASH"),
        "Zeiger nicht auf ERASE FLASH:\n{}",
        rig.screen.text()
    );
    rig.key(Key::Right); // Rückfrage öffnen
    rig.draw();
    rig.key(Key::Down); // von NO auf YES
    rig.draw();
    assert!(
        cursor_on(&rig.screen.rows_text(), "YES"),
        "Zeiger nicht auf YES:\n{}",
        rig.screen.text()
    );
    rig.snapshot();
    rig.key(Key::Right); // YES ausführen

    assert!(rig.ask.erase_flash, "Auftrag erase_flash fehlt");
    assert_eq!(
        rig.screen.written("ERASING FLASH..."),
        Some((5, 3)),
        "ERASING FLASH... steht nicht in Spalte 5, Zeile 3"
    );
    assert!(rig.screen.clears >= 1, "Bildschirm wurde nicht gelöscht");
    assert!(
        rig.screen.redraws >= 1,
        "Bildschirm wurde nicht neu gezeichnet"
    );

    // Eine Ebene zurück: das BLACKBOX-Menü ist wieder oben und zeichnet sich neu.
    rig.draw();
    let text = rig.screen.text();
    assert!(
        text.contains("-- BLACKBOX --"),
        "nach YES nicht zurück im BLACKBOX-Menü:\n{text}"
    );
    assert!(
        rig.cms.in_menu(),
        "Menü ist zu, statt eine Ebene zurück zu gehen"
    );
}

/// ERASE FLASH ohne funktionierenden Flash (`Storage` nicht `Flash`): nur bleiben,
/// kein Löschen, kein Text, kein Auftrag. C: `if (!flashfsIsSupported()) return NULL;`
/// (src/main/cms/cms_menu_blackbox.c:171).
#[test]
fn erase_flash_without_flash_stays() {
    let info = Info {
        has_flash: true,
        storage: Storage::FlashFault,
        blackbox_may_edit: true,
        ..Info::default()
    };
    let mut rig = open_at_row(info, 8);
    assert!(
        cursor_on(&rig.screen.rows_text(), "ERASE FLASH"),
        "Zeiger nicht auf ERASE FLASH:\n{}",
        rig.screen.text()
    );
    rig.key(Key::Right);
    rig.draw();
    rig.key(Key::Down);
    rig.draw();
    rig.snapshot();
    rig.key(Key::Right); // YES ausführen

    assert!(!rig.ask.erase_flash, "Auftrag erase_flash ohne Flash");
    assert_eq!(
        rig.screen.written("ERASING FLASH..."),
        None,
        "ERASING FLASH... ohne Flash geschrieben"
    );
    assert_eq!(rig.screen.clears, 0, "Bildschirm ohne Flash gelöscht");
    assert_eq!(rig.screen.redraws, 0, "ohne Flash neu gezeichnet");

    // Geblieben: die Rückfrage ist noch offen, das BLACKBOX-Menü nicht wieder da.
    rig.draw();
    let text = rig.screen.text();
    assert!(
        text.contains("CONFIRM ERASE"),
        "Rückfrage nach YES ohne Flash nicht mehr offen:\n{text}"
    );
    assert!(
        !text.contains("-- BLACKBOX --"),
        "trotz Stay zurück im BLACKBOX-Menü:\n{text}"
    );
}

/// USB MASS STORAGE mit bereitem Dateisystem: Bildschirm löschen, die beiden Texte
/// an ihre Stellen, neu zeichnen, Auftrag an den Aufrufer, bleiben.
/// C: `cmsx_StorageDevice` (src/main/cms/cms_menu_blackbox.c:196-217); das Umschalten
/// macht hier der Aufrufer, darum heisst der Auftrag `mass_storage`.
#[test]
fn mass_storage_ready() {
    let info = Info {
        has_msc: true,
        msc_ready: true,
        blackbox_may_edit: true,
        ..Info::default()
    };
    let mut rig = open_at_row(info, 8);
    assert!(
        cursor_on(&rig.screen.rows_text(), "USB MASS STORAGE"),
        "Zeiger nicht auf USB MASS STORAGE:\n{}",
        rig.screen.text()
    );
    rig.key(Key::Right);
    rig.draw();
    rig.key(Key::Down);
    rig.draw();
    assert!(
        cursor_on(&rig.screen.rows_text(), "YES"),
        "Zeiger nicht auf YES:\n{}",
        rig.screen.text()
    );
    rig.snapshot();
    rig.key(Key::Right); // YES ausführen

    assert!(rig.ask.mass_storage, "Auftrag mass_storage fehlt");
    assert_eq!(
        rig.screen.written("USB MASS STORAGE MODE IS ON"),
        Some((2, 4)),
        "erster Text steht nicht in Spalte 2, Zeile 4"
    );
    assert_eq!(
        rig.screen.written("CONNECT YOUR GADGET"),
        Some((4, 5)),
        "zweiter Text steht nicht in Spalte 4, Zeile 5"
    );
    assert!(rig.screen.clears >= 1, "Bildschirm wurde nicht gelöscht");
    assert!(
        rig.screen.redraws >= 1,
        "Bildschirm wurde nicht neu gezeichnet"
    );

    // Geblieben: die Rückfrage ist noch offen.
    rig.draw();
    let text = rig.screen.text();
    assert!(
        text.contains("CONFIRM USB MASS STORAGE"),
        "Rückfrage nach YES nicht mehr offen:\n{text}"
    );
}

/// USB MASS STORAGE ohne bereites Dateisystem: Fehlertext in Spalte 5, Zeile 3,
/// neu zeichnen, eine Ebene zurück, kein Auftrag.
/// C: `cmsx_StorageDevice`, Else-Zweig (src/main/cms/cms_menu_blackbox.c:212-216).
#[test]
fn mass_storage_not_ready() {
    let info = Info {
        has_msc: true,
        msc_ready: false,
        blackbox_may_edit: true,
        ..Info::default()
    };
    let mut rig = open_at_row(info, 8);
    assert!(
        cursor_on(&rig.screen.rows_text(), "USB MASS STORAGE"),
        "Zeiger nicht auf USB MASS STORAGE:\n{}",
        rig.screen.text()
    );
    rig.key(Key::Right);
    rig.draw();
    rig.key(Key::Down);
    rig.draw();
    rig.snapshot();
    rig.key(Key::Right); // YES ausführen

    assert!(
        !rig.ask.mass_storage,
        "Auftrag mass_storage ohne Dateisystem"
    );
    assert_eq!(
        rig.screen
            .written("STORAGE NOT PRESENT OR FAILED TO INITIALIZE!"),
        Some((5, 3)),
        "Fehlertext steht nicht in Spalte 5, Zeile 3"
    );
    assert!(
        rig.screen.redraws >= 1,
        "Bildschirm wurde nicht neu gezeichnet"
    );

    // Eine Ebene zurück: das BLACKBOX-Menü ist wieder oben, der Fehlertext ist weg.
    rig.draw();
    let text = rig.screen.text();
    assert!(
        text.contains("-- BLACKBOX --"),
        "nach YES nicht zurück im BLACKBOX-Menü:\n{text}"
    );
    assert!(
        !text.contains("STORAGE NOT PRESENT"),
        "Fehlertext steht noch nach dem Zurückgehen:\n{text}"
    );
}

// ---------------------------------------------------------------------------
// Gegenprüfung T-5588: Beweise gegen das C-Original
// ---------------------------------------------------------------------------

/// Signatur von `tfp_sprintf` aus `common/printf.c` des Originals.
type Sprint = extern "C" fn(*mut c_char, *const c_char, ...) -> i32;

/// Lädt das Original und liefert sein `tfp_sprintf`.
fn c_sprintf() -> (Fc, Sprint) {
    let fc = Fc::full();
    // SAFETY: `tfp_sprintf` hat die Signatur `int (char *, const char *, ...)`; die
    // Aufrufer übergeben zu den Formaten passende Argumente (%d nimmt int).
    let sprintf = unsafe { fc.func::<Sprint>("tfp_sprintf") };
    (fc, sprintf)
}

/// Die PID-Frequenz-Texte aus `on_enter` gegen das `tfp_sprintf` des C-Originals.
/// C: `cmsx_Blackbox_onEnter` (src/main/cms/cms_menu_blackbox.c:228-235). Der Shim
/// erreicht nur 1000 Hz (gyro.sampleRateHz = 1000, shim/platform.h:708), darum vergleicht
/// dieser Test die Formatierung direkt mit dem Original-printf über den ganzen Wertebereich.
#[test]
fn pid_freq_text_matches_c_printf() {
    let (_fc, sprintf) = c_sprintf();
    let mut rng = Rng::new(5588);
    let mut cases: Vec<u16> = vec![
        0, 1, 9, 10, 99, 100, 999, 1000, 1001, 1009, 1010, 1099, 1100, 9999, 10000, 10001, 10999,
        11000, 16000, 32000, 65000, 65535,
    ];
    for _ in 0..300 {
        cases.push(pick(&mut rng, 0, 65535) as u16);
    }

    for pid_freq in cases {
        // Rust: on_enter mit dieser Frequenz, dann den Text aus den Kopien lesen.
        let mut config = Config::default();
        let mut state = State::default();
        let info = Info {
            pid_frequency: f32::from(pid_freq),
            ..Info::default()
        };
        let mut ask = Requests::default();
        let mut ctx = Ctx {
            config: &mut config,
            state: &mut state,
            info: &info,
            ask: &mut ask,
            cleared: false,
            no_save: false,
        };
        if let Some(enter) = blackbox::MENU.on_enter {
            enter(&mut ctx);
        }
        let rust = ctx.state.blackbox.pid_freq.as_bytes().to_vec();

        // C: dieselbe Fallunterscheidung und Rechnung mit dem Original-printf.
        // Der Aufruf des Zeigers ist sicher; die Signatur steht in `c_sprintf` unter SAFETY.
        let mut buf = [0xAAu8; 64];
        if pid_freq > 1000 {
            sprintf(
                buf.as_mut_ptr().cast(),
                c"%1d.%02dKHZ".as_ptr(),
                i32::from((pid_freq / 10) / 100),
                i32::from((pid_freq / 10) % 100),
            );
        } else {
            sprintf(
                buf.as_mut_ptr().cast(),
                c"%3dHZ".as_ptr(),
                i32::from(pid_freq),
            );
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        assert_eq!(rust.as_slice(), &buf[..end], "pidFreq {pid_freq}");
    }
}

/// C-Fund: `cmsx_pidFreq` hat 8 Bytes (src/main/cms/cms_menu_blackbox.c:87-91), aber
/// `"%1d.%02dKHZ"` braucht ab 10000 Hz 9 Bytes (8 Zeichen plus Abschluss-Null). Der Beweis
/// lässt das Original-`tfp_sprintf` mit einem Wächterbyte hinter dem Puffer laufen.
/// Rust mit `Text` (31 Bytes) zeigt den vollen Text, wie bei F-104 gewollt; der
/// Rust-Code bleibt darum unverändert.
#[test]
fn c_pid_freq_buffer_overflows_at_10khz() {
    let (_fc, sprintf) = c_sprintf();

    // Kontrolle 8000 Hz: "8.00KHZ" = 7 Zeichen + Null = 8 Bytes, passt genau ins Feld.
    // Argumente wie in C: (8000/10)/100 = 8, (8000/10)%100 = 0.
    let mut buf = [0xAAu8; 16];
    sprintf(buf.as_mut_ptr().cast(), c"%1d.%02dKHZ".as_ptr(), 8, 0);
    assert_eq!(&buf[..8], b"8.00KHZ\0");
    assert_eq!(buf[8], 0xAA, "Kontrolle: nichts hinter 8 Bytes geschrieben");

    // 16000 Hz: "16.00KHZ" = 8 Zeichen + Null = 9 Bytes; die Null landet hinter dem Feld.
    // Argumente wie in C: (16000/10)/100 = 16, (16000/10)%100 = 0.
    let mut buf = [0xAAu8; 16];
    sprintf(buf.as_mut_ptr().cast(), c"%1d.%02dKHZ".as_ptr(), 16, 0);
    assert_eq!(&buf[..8], b"16.00KHZ");
    assert_eq!(
        buf[8], 0,
        "C schreibt das Abschluss-Null hinter das 8-Byte-Feld cmsx_pidFreq"
    );
}

/// Alle Auswahlwerte der drei TAB-Zeilen der Reihe nach gegen C: jeder Name und jede
/// Grenze. Der zufällige Walk allein könnte einen falschen Namen an einer selten
/// besuchten Stelle übersehen. C: `cmsx_menuBlackboxEntries`
/// (src/main/cms/cms_menu_blackbox.c:297-320).
#[test]
fn tab_values_sweep_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<BlackboxConfig>().device = 0;
        c.get_mut::<BlackboxConfig>().sample_rate = 0;
        c.get_mut::<SystemConfig>().debug_mode = 0;
    });
    b.open(&blackbox::MENU, "cmsx_menuBlackbox");
    b.paint();
    // Der Zeiger steht auf SAMPLERATE; Überschrift und (PID FREQ) überspringt er.
    assert_eq!(b.c_row().as_deref(), Some("SAMPLERATE"));
    for _ in 0..5 {
        b.key(Key::Right); // 0 bis 4, an 4 stehen bleiben (auf beiden Seiten so)
    }
    for _ in 0..5 {
        b.key(Key::Left);
    }
    b.key(Key::Down);
    assert_eq!(b.c_row().as_deref(), Some("DEVICE"));
    for _ in 0..4 {
        b.key(Key::Right); // 0 bis 3
    }
    for _ in 0..4 {
        b.key(Key::Left);
    }
    // Ein Down überspringt (STATUS), (USED) und (FREE) und steht auf DEBUG MODE.
    b.key(Key::Down);
    assert_eq!(b.c_row().as_deref(), Some("DEBUG MODE"));
    for _ in 0..116 {
        b.key(Key::Right); // 0 bis 115 über die ganze debugModeNames-Tabelle
    }
    for _ in 0..116 {
        b.key(Key::Left);
    }
}
