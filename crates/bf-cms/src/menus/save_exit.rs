// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_saveexit.c
//! Die Menüs `-- SAVE/EXIT --` und `-- SAVE/EXIT (REBOOT REQD) --` und die Wahl zwischen
//! ihnen. C: `cmsx_menuSaveExit`, `cmsx_menuSaveExitReboot` und `getSaveExitMenu`
//! (src/main/cms/cms_menu_saveexit.c:37-86).

use crate::menu::{Ctx, Entry, Exit, Kind, Menu};

/// C: `cmsx_menuSaveExit` mit `cmsx_menuSaveExitEntries`
/// (src/main/cms/cms_menu_saveexit.c:37-56). Eine Zeile je Zeile in C, `OME_END` entfällt.
pub static NORMAL: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- SAVE/EXIT --"),
        Entry::new("EXIT", Kind::Exit(Exit::Leave)),
        Entry::new("SAVE&EXIT", Kind::Exit(Exit::PopupSave)),
        Entry::new("SAVE&REBOOT", Kind::Exit(Exit::PopupSaveReboot)),
        Entry::back(),
    ],
};

/// C: `cmsx_menuSaveExitReboot` mit `cmsx_menuSaveExitRebootEntries`
/// (src/main/cms/cms_menu_saveexit.c:58-76). Eine Zeile je Zeile in C, `OME_END` entfällt.
pub static REBOOT: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- SAVE/EXIT (REBOOT REQD)"),
        Entry::new("EXIT&REBOOT", Kind::Exit(Exit::PopupExitReboot)),
        Entry::new("SAVE&REBOOT", Kind::Exit(Exit::PopupSaveReboot)),
        Entry::back(),
    ],
};

/// Das passende Menü zum Speichern. C: `getSaveExitMenu`
/// (src/main/cms/cms_menu_saveexit.c:78-86): das Reboot-Menü, wenn `getRebootRequired()`
/// steht. Rust prüft den Schnappschuss in [`Ctx::info`] und den Auftrag desselben
/// Durchlaufs, denn C liest den Merker live.
pub fn choose(ctx: &Ctx) -> &'static Menu {
    if ctx.info.reboot_required || ctx.ask.reboot_required {
        &REBOOT
    } else {
        &NORMAL
    }
}
