// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_blackbox.c
//! BLACKBOX-Menü: Gerät, Rate, Speicher und Löschen des Flash.

use bf_common::printf::Arg;
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{BlackboxConfig, SystemConfig};
use bf_io::osd::{severity, Text};

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu, MenuScreen, Storage};

/// Gerätenamen. C: `cmsx_BlackboxDeviceNames` (src/main/cms/cms_menu_blackbox.c:66-71).
/// Die CLI-Tabelle `LOOKUP[12]` heisst an Stelle 1 "SPIFLASH" statt "FLASH";
/// das Menü zeigt in C eigene Namen, darum stehen sie hier.
const DEVICE_NAMES: &[&str] = &["NONE", "FLASH", "SDCARD", "SERIAL"];

/// C: `BLACKBOX_DEVICE_FLASH` (src/main/blackbox/blackbox.h:30)
const DEVICE_FLASH: u8 = 1;
/// C: `BLACKBOX_DEVICE_SDCARD` (src/main/blackbox/blackbox.h:31)
const DEVICE_SDCARD: u8 = 2;
/// C: `BLACKBOX_DEVICE_SERIAL` (src/main/blackbox/blackbox.h:32)
const DEVICE_SERIAL: u8 = 3;

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_blackbox.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `cmsx_BlackboxDevice` (src/main/cms/cms_menu_blackbox.c:76)
    pub device: u8,
    /// C: `cmsx_BlackboxRate` (src/main/cms/cms_menu_blackbox.c:78)
    pub sample_rate: u8,
    /// C: `systemConfig_debug_mode` (src/main/cms/cms_menu_blackbox.c:80)
    pub debug_mode: u8,
    /// C: `cmsx_BlackboxStatus` (src/main/cms/cms_menu_blackbox.c:84)
    pub status: Text,
    /// C: `cmsx_BlackboxDeviceStorageUsed` (src/main/cms/cms_menu_blackbox.c:85)
    pub storage_used: Text,
    /// C: `cmsx_BlackboxDeviceStorageFree` (src/main/cms/cms_menu_blackbox.c:86)
    pub storage_free: Text,
    /// C: `cmsx_pidFreq` (src/main/cms/cms_menu_blackbox.c:87)
    pub pid_freq: Text,
}

/// Schreibt Status, Belegt und Frei aus [`Info::storage`] in die Kopien.
/// C: `cmsx_Blackbox_GetDeviceStatus` (src/main/cms/cms_menu_blackbox.c:89)
fn device_status(ctx: &mut Ctx) {
    let storage = ctx.info.storage;
    let copies = &mut ctx.state.blackbox;
    copies.status.clear();
    copies.storage_used.clear();
    copies.storage_free.clear();
    match storage {
        Storage::None => {
            copies.status.push_bytes(b"---");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(0), Arg::S("B")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(0), Arg::S("B")]);
        }
        Storage::Flash(used, free) => {
            copies.status.push_bytes(b"READY");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(used as i32), Arg::S("KB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(free as i32), Arg::S("KB")]);
        }
        Storage::FlashFault => {
            copies.status.push_bytes(b"FAULT");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(0), Arg::S("KB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(0), Arg::S("KB")]);
        }
        Storage::Card(used, free) => {
            copies.status.push_bytes(b"READY");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(used as i32), Arg::S("MB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(free as i32), Arg::S("MB")]);
        }
        Storage::CardMissing => {
            copies.status.push_bytes(b"NO CARD");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
        }
        Storage::CardFault => {
            copies.status.push_bytes(b"FAULT");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
        }
        Storage::CardInit => {
            copies.status.push_bytes(b"INIT");
            copies
                .storage_used
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
            copies
                .storage_free
                .print("%ld%s", &[Arg::I(0), Arg::S("MB")]);
        }
    }
}

/// C: `cmsx_Blackbox_onEnter` (src/main/cms/cms_menu_blackbox.c:220)
fn enter(ctx: &mut Ctx) -> Flow {
    device_status(ctx);
    let copies = &mut ctx.state.blackbox;
    copies.device = ctx.config.get::<BlackboxConfig>().device;
    copies.sample_rate = ctx.config.get::<BlackboxConfig>().sample_rate;
    copies.debug_mode = ctx.config.get::<SystemConfig>().debug_mode;

    // C: `const uint16_t pidFreq = (uint16_t)pidGetPidFrequency();`
    let pid_freq = ctx.info.pid_frequency as u16;
    copies.pid_freq.clear();
    if pid_freq > 1000 {
        // C: `tfp_sprintf(cmsx_pidFreq, "%1d.%02dKHZ", (pidFreq / 10) / 100, (pidFreq / 10) % 100);`
        copies.pid_freq.print(
            "%1d.%02dKHZ",
            &[
                Arg::I(((pid_freq / 10) / 100) as i32),
                Arg::I(((pid_freq / 10) % 100) as i32),
            ],
        );
    } else {
        // C: `tfp_sprintf(cmsx_pidFreq, "%3dHZ", pidFreq);`
        copies.pid_freq.print("%3dHZ", &[Arg::I(pid_freq as i32)]);
    }
    Flow::Stay
}

/// C: `cmsx_Blackbox_onExit` (src/main/cms/cms_menu_blackbox.c:238)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.blackbox;
    if ctx.info.blackbox_may_edit {
        let cfg = ctx.config.get_mut::<BlackboxConfig>();
        cfg.device = copies.device;
        // C: `blackboxValidateConfig` (src/main/blackbox/blackbox.c:1085).
        // Ohne `USE_FLASHFS` ist FLASH ungültig, ohne `USE_SDCARD` ist SDCARD ungültig;
        // SERIAL ist immer gültig, alles andere wird zu NONE.
        let valid = match cfg.device {
            DEVICE_FLASH => ctx.info.has_flash,
            DEVICE_SDCARD => ctx.info.has_sdcard,
            DEVICE_SERIAL => true,
            _ => false,
        };
        if !valid {
            cfg.device = 0;
        }
    }
    ctx.config.get_mut::<BlackboxConfig>().sample_rate = copies.sample_rate;
    ctx.config.get_mut::<SystemConfig>().debug_mode = copies.debug_mode;
    Flow::Stay
}

/// C: `&cmsx_BlackboxDevice` (src/main/cms/cms_menu_blackbox.c:76)
fn at_device<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.blackbox.device
}

/// C: `&cmsx_BlackboxRate` (src/main/cms/cms_menu_blackbox.c:78)
fn at_sample_rate<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.blackbox.sample_rate
}

/// C: `&systemConfig_debug_mode` (src/main/cms/cms_menu_blackbox.c:80)
fn at_debug_mode<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.blackbox.debug_mode
}

/// C: `cmsx_pidFreq` als Text (src/main/cms/cms_menu_blackbox.c:87)
fn say_pid_freq(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.state.blackbox.pid_freq.as_bytes());
}

/// C: `cmsx_BlackboxStatus` als Text (src/main/cms/cms_menu_blackbox.c:84)
fn say_status(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.state.blackbox.status.as_bytes());
}

/// C: `cmsx_BlackboxDeviceStorageUsed` als Text (src/main/cms/cms_menu_blackbox.c:85)
fn say_storage_used(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.state.blackbox.storage_used.as_bytes());
}

/// C: `cmsx_BlackboxDeviceStorageFree` als Text (src/main/cms/cms_menu_blackbox.c:86)
fn say_storage_free(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.state.blackbox.storage_free.as_bytes());
}

/// C: `cmsx_EraseFlash` (src/main/cms/cms_menu_blackbox.c:167).
/// C wartet beim Löschen; hier meldet das Menü den Auftrag an den Aufrufer und geht zurück.
fn erase_flash(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow {
    // C: `if (!flashfsIsSupported()) return NULL;`
    if !matches!(ctx.info.storage, Storage::Flash(..)) {
        return Flow::Stay;
    }
    ctx.clear(screen);
    screen.write(5, 3, severity::INFO, b"ERASING FLASH...");
    screen.redraw();
    ctx.ask.erase_flash = true;
    // C: `cmsx_Blackbox_GetDeviceStatus()` nach dem Löschen; der Aufrufer führt das
    // Löschen aus und aktualisiert [`Info::storage`].
    device_status(ctx);
    Flow::Back
}

/// C: `cmsx_StorageDevice` (src/main/cms/cms_menu_blackbox.c:196)
fn mass_storage(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow {
    if ctx.info.msc_ready {
        ctx.clear(screen);
        screen.write(2, 4, severity::INFO, b"USB MASS STORAGE MODE IS ON");
        screen.write(4, 5, severity::INFO, b"CONNECT YOUR GADGET");
        screen.redraw();
        ctx.ask.mass_storage = true;
        Flow::Stay
    } else {
        screen.write(
            5,
            3,
            severity::INFO,
            b"STORAGE NOT PRESENT OR FAILED TO INITIALIZE!",
        );
        screen.redraw();
        Flow::Back
    }
}

/// Die Zeile USB MASS STORAGE gibt es nur mit `USE_USB_MSC`. C: `#ifdef USE_USB_MSC`
/// (src/main/cms/cms_menu_blackbox.c:313)
fn has_msc(ctx: &Ctx) -> bool {
    ctx.info.has_msc
}

/// Die Zeile ERASE FLASH gibt es nur mit `USE_FLASHFS`. C: `#ifdef USE_FLASHFS`
/// (src/main/cms/cms_menu_blackbox.c:315)
fn has_flash(ctx: &Ctx) -> bool {
    ctx.info.has_flash
}

/// Rückfrage vor dem Löschen. C: `cmsx_menuEraseFlashCheck`
/// (src/main/cms/cms_menu_blackbox.c:258)
static ERASE_CHECK: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("CONFIRM ERASE"),
        Entry::new("NO", Kind::Back),
        Entry::call("YES", erase_flash),
    ],
};

/// Rückfrage vor dem USB-Massenspeicher. C: `cmsx_menuStorageDeviceCheck`
/// (src/main/cms/cms_menu_blackbox.c:278)
static STORAGE_CHECK: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("CONFIRM USB MASS STORAGE"),
        Entry::new("NO", Kind::Back),
        Entry::call("YES", mass_storage),
    ],
};

/// BLACKBOX. C: `cmsx_menuBlackbox` (src/main/cms/cms_menu_blackbox.c:297)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- BLACKBOX --"),
        Entry::new("(PID FREQ)", Kind::Str(say_pid_freq)),
        // C: Maximum 4, Namen `cmsx_BlackboxRateNames` (src/main/cms/cms_menu_blackbox.c:73-79),
        // inhaltgleich mit `LOOKUP[14]`; die Zählung prüft der Test.
        Entry::tab("SAMPLERATE", at_sample_rate, 4, LOOKUP[14]).with(flag::REBOOT_REQUIRED),
        // C: Maximum 3, Namen `cmsx_BlackboxDeviceNames` (src/main/cms/cms_menu_blackbox.c:66-71).
        Entry::tab("DEVICE", at_device, 3, DEVICE_NAMES).with(flag::REBOOT_REQUIRED),
        Entry::new("(STATUS)", Kind::Str(say_status)),
        Entry::new("(USED)", Kind::Str(say_storage_used)),
        Entry::new("(FREE)", Kind::Str(say_storage_free)),
        // C: Maximum `DEBUG_COUNT - 1` = 115 (src/main/build/debug.h:228), Namen
        // `debugModeNames` (src/main/build/debug.c:29). Das ist Tabelle 24 in `LOOKUP`;
        // die Zählung prüft der Test.
        Entry::tab("DEBUG MODE", at_debug_mode, 115, LOOKUP[24]).with(flag::REBOOT_REQUIRED),
        Entry::submenu("USB MASS STORAGE", &STORAGE_CHECK).only_if(has_msc),
        Entry::submenu("ERASE FLASH", &ERASE_CHECK).only_if(has_flash),
        Entry::back(),
    ],
};
