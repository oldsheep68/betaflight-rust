// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_types.h und src/main/cms/cms.h
//! Aufbau der Menüs. Ein Menü ist eine feste Tabelle von [`Entry`]; statt der Zeiger in C stehen
//! Funktionen darin, die den Wert in [`Ctx`] finden.

use bf_config::pg::Config;
use bf_io::osd::{Display, Text};

use crate::menus::State;

/// Marken eines Eintrags. C: `DYNAMIC`, `REBOOT_REQUIRED`, `SLIDER_…`
pub mod flag {
    /// Wert alle 100 ms neu zeichnen
    pub const DYNAMIC: u16 = 0x0080;
    /// Eine Änderung verlangt einen Neustart
    pub const REBOOT_REQUIRED: u16 = 0x0200;
    /// Von den vereinfachten Reglern überschrieben: Zeile gesperrt, Zeichen `S` davor
    pub const SLIDER_RP: u16 = 0x0800;
    pub const SLIDER_RPY: u16 = 0x1000;
    pub const SLIDER_GYRO: u16 = 0x2000;
    pub const SLIDER_DTERM: u16 = 0x4000;
}

/// Findet den Wert eines Eintrags, in den Kopien der Menüs oder in der Konfiguration.
pub type At<T> = for<'c, 'a> fn(&'c mut Ctx<'a>) -> &'c mut T;
/// Schreibt einen Text, der erst zur Laufzeit feststeht.
pub type Say = fn(&Ctx, &mut Text);

/// Was nach einer Funktion eines Menüs geschieht.
#[derive(Clone, Copy, Debug)]
pub enum Flow {
    /// C: `return NULL`
    Stay,
    /// Eine Ebene zurück. C: `MENU_CHAIN_BACK`
    Back,
    /// C: `cmsMenuChange(pDisplay, …)`, danach `return NULL`
    Open(&'static Menu),
    /// C: `cmsMenuExit(pDisplay, …)`
    Exit(Exit),
}

/// Wie das Menü verlassen wird. C: `CMS_EXIT` … `CMS_POPUP_EXITREBOOT`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Leave = 0,
    PopupSave = 3,
    PopupSaveReboot = 4,
    PopupExitReboot = 5,
}

/// Ein Menü. C: `CMS_Menu`
pub struct Menu {
    pub on_enter: Option<fn(&mut Ctx) -> Flow>,
    /// `true`: BACK gewählt. `false`: zurück mit dem Knüppel oder Verlassen. [`Flow::Back`] hält das Menü offen.
    pub on_exit: Option<fn(&mut Ctx, bool) -> Flow>,
    pub on_update: Option<fn(&mut Ctx) -> Flow>,
    /// Ohne Abschluss; C endet mit `OME_END`
    pub entries: &'static [Entry],
}

impl core::fmt::Debug for Menu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Menu({:?})", self.entries.first().map(|e| e.text))
    }
}

/// Eine Zeile. C: `OSD_Entry`
pub struct Entry {
    pub text: &'static str,
    /// Ersetzt `text`, wenn er erst zur Laufzeit feststeht.
    pub label: Option<Say>,
    /// Marken aus [`flag`]
    pub flags: u16,
    pub kind: Kind,
    /// Nach jeder Änderung des Wertes. C: `func` bei Werten
    pub changed: Option<fn(&mut Ctx, &mut dyn MenuScreen)>,
    /// Die Zeile gibt es nur, wenn das zutrifft. In C entscheiden `#ifdef` oder `cmsAddMenuEntry`.
    pub shown: Option<fn(&Ctx) -> bool>,
}

/// Zahl mit Grenzen und Schritt. C: `OSD_UINT8_t` und Verwandte
#[derive(Clone, Copy)]
pub struct Num<T: 'static> {
    pub at: At<T>,
    pub min: T,
    pub max: T,
    pub step: T,
}

/// Namen einer Auswahl
#[derive(Clone, Copy)]
pub enum Names {
    Fixed(&'static [&'static str]),
    /// Name zum Wert; leer, wenn es keinen gibt
    Run(fn(&Ctx, u8, &mut Text)),
}

/// Art der Zeile. C: `OSD_MenuElement`
pub enum Kind {
    /// Überschrift, mit Text direkt dahinter
    Label(Option<Say>),
    Back,
    /// C: `OME_OSD_Exit` mit `cmsMenuExit`
    Exit(Exit),
    /// C: `OME_Submenu`; der Text steht vor dem `>` (`OPTSTRING`)
    Submenu(&'static Menu, Option<Say>),
    /// C: `OME_Funcall`; der Text steht vor dem `>`
    Call(fn(&mut Ctx, &mut dyn MenuScreen) -> Flow, Option<Say>),
    Bool(At<u8>),
    U8(Num<u8>),
    I8(Num<i8>),
    U16(Num<u16>),
    I16(Num<i16>),
    U32(Num<u32>),
    I32(Num<i32>),
    /// Wert mal Faktor, als Tausendstel gedruckt. C: `OSD_FLOAT_t`
    Float(Num<u8>, u16),
    /// Auswahl 0 bis `max`. C: `OSD_TAB_t`
    Tab {
        at: At<u8>,
        max: u8,
        names: Names,
    },
    /// OSD-Element je Profil zeigen. C: `OME_VISIBLE`
    Visible(At<u16>),
    Str(Say),
}

impl Entry {
    pub const fn new(text: &'static str, kind: Kind) -> Self {
        Self {
            text,
            label: None,
            flags: 0,
            kind,
            changed: None,
            shown: None,
        }
    }
    pub const fn title(text: &'static str) -> Self {
        Self::new(text, Kind::Label(None))
    }
    pub const fn back() -> Self {
        Self::new("BACK", Kind::Back)
    }
    pub const fn submenu(text: &'static str, menu: &'static Menu) -> Self {
        Self::new(text, Kind::Submenu(menu, None))
    }
    pub const fn call(text: &'static str, run: fn(&mut Ctx, &mut dyn MenuScreen) -> Flow) -> Self {
        Self::new(text, Kind::Call(run, None))
    }
    pub const fn yes_no(text: &'static str, at: At<u8>) -> Self {
        Self::new(text, Kind::Bool(at))
    }
    pub const fn u8(text: &'static str, at: At<u8>, min: u8, max: u8, step: u8) -> Self {
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::U8(n))
    }
    pub const fn i8(text: &'static str, at: At<i8>, min: i8, max: i8, step: i8) -> Self {
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::I8(n))
    }
    pub const fn u16(text: &'static str, at: At<u16>, min: u16, max: u16, step: u16) -> Self {
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::U16(n))
    }
    pub const fn i16(text: &'static str, at: At<i16>, min: i16, max: i16, step: i16) -> Self {
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::I16(n))
    }
    pub const fn u32(text: &'static str, at: At<u32>, min: u32, max: u32, step: u32) -> Self {
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::U32(n))
    }
    /// `range`: kleinster Wert, grösster Wert, Schritt
    pub const fn float(text: &'static str, at: At<u8>, range: [u8; 3], factor: u16) -> Self {
        let [min, max, step] = range;
        #[rustfmt::skip]
        let n = Num { at, min, max, step };
        Self::new(text, Kind::Float(n, factor))
    }
    pub const fn tab(
        text: &'static str,
        at: At<u8>,
        max: u8,
        names: &'static [&'static str],
    ) -> Self {
        let names = Names::Fixed(names);
        Self::new(text, Kind::Tab { at, max, names })
    }
    /// Marken aus [`flag`] setzen
    pub const fn with(mut self, flags: u16) -> Self {
        self.flags |= flags;
        self
    }
    pub const fn only_if(mut self, shown: fn(&Ctx) -> bool) -> Self {
        self.shown = Some(shown);
        self
    }
    pub const fn on_change(mut self, run: fn(&mut Ctx, &mut dyn MenuScreen)) -> Self {
        self.changed = Some(run);
        self
    }
}

/// Alles, worauf Menüs zugreifen
pub struct Ctx<'a> {
    pub config: &'a mut Config,
    /// Kopien der Menüs. C: die statischen Variablen in `cms_menu_*.c`
    pub state: &'a mut State,
    pub info: &'a Info<'a>,
    pub ask: &'a mut Requests,
    /// Der Bildschirm wurde gelöscht, alles neu zeichnen. C: `displayPort->cleared`
    pub cleared: bool,
    /// Von `on_enter` gesetzt: Die Taste Speichern öffnet hier nicht SAVE/EXIT. C: `inhibitSaveMenu`
    pub no_save: bool,
}

impl Ctx<'_> {
    /// Bildschirm löschen und warten. C: `displayClearScreen(…, DISPLAY_CLEAR_WAIT)`
    pub fn clear(&mut self, screen: &mut dyn MenuScreen) {
        screen.clear(true);
        self.cleared = true;
    }
}

/// Knüppelzustand und Anzeigewerte von aussen
#[derive(Clone, Copy, Debug, Default)]
pub struct Info<'a> {
    /// `rcData` von −1 bis 1: Roll, Nick, Gier, Gas, AUX1 bis AUX4. C: `rcGetChannel`
    pub rc: [f32; 8],
    pub armed: bool,
    /// Schalter BOXPARALYZE, BOXSTICKCOMMANDDISABLE
    pub paralyze: bool,
    pub stick_commands_off: bool,
    /// Eine andere Bedienung hat die Knüppel. C: `rcdeviceInMenu`, `cdcDeviceIsMayBeActive()`
    pub sticks_taken: bool,
    /// C: `getRebootRequired()`
    pub reboot_required: bool,
    /// Vorhandene Sensoren. C: `sensors(…)`, Maske aus `bf_io::data::sensors`
    pub sensors: u32,
    /// C: `gyroIsCalibrationComplete`, `accIsCalibrationComplete`, `accHasBeenCalibrated`, `baroIsCalibrated`
    pub gyro_calibrated: bool,
    pub acc_done: bool,
    pub acc_calibrated: bool,
    pub baro_calibrated: bool,
    /// ARMING_DISABLED_ACC_CALIBRATION steht an
    pub acc_needed: bool,
    /// C: `hasUsedMAh()`
    pub used_mah: bool,
    /// Das Board hat diesen Baustein. C: `USE_FLASHFS`, `USE_SDCARD`, `USE_USB_MSC`, `USE_MAX7456`, `USE_ADC_INTERNAL`
    pub has_flash: bool,
    pub has_sdcard: bool,
    pub has_msc: bool,
    pub has_max7456: bool,
    pub has_core_sensor: bool,
    /// Blackbox
    pub storage: Storage,
    /// C: `blackboxMayEditConfig`
    pub blackbox_may_edit: bool,
    /// Hz. C: `pidGetPidFrequency`
    pub pid_frequency: f32,
    /// C: `mscCheckFilesystemReady`
    pub msc_ready: bool,
    /// C: `FC_FIRMWARE_IDENTIFIER`, `FC_VERSION_STRING`, `__REVISION__`, `__TARGET__`
    pub firmware: [&'a str; 4],
    /// C: `getManufacturerId`, `getBoardName`
    pub manufacturer: &'a [u8],
    pub board: &'a [u8],
}

/// Speicher der Blackbox. C: `cmsx_Blackbox_GetDeviceStatus`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Storage {
    #[default]
    None,
    /// Belegt, frei in KiB
    Flash(u32, u32),
    FlashFault,
    /// Belegt, frei in MB
    Card(u32, u32),
    CardMissing,
    CardFault,
    CardInit,
}

/// Aufträge an den Aufrufer. Er führt sie nach dem Durchlauf aus, `save` vor `reboot`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requests {
    /// ARMING_DISABLED_CMS_MENU setzen oder löschen
    pub block_arming: Option<bool>,
    /// C: `saveConfigAndNotify`
    pub save: bool,
    /// Motoren anhalten, 200 ms warten, neu starten. C: `stopMotors`, `motorShutdown`, `systemReset`
    pub reboot: bool,
    /// C: `setRebootRequired`
    pub reboot_required: bool,
    /// C: `resumeRefreshAt = 0`
    pub osd_resume: bool,
    /// Regler neu einrichten. C: `pidInitConfig(currentPidProfile)`
    pub pid_init: bool,
    /// C: `initEscEndpoints`
    pub esc_endpoints: bool,
    /// Das Menü hat die Nummer schon in die Konfiguration geschrieben; der Aufrufer richtet Regler, Mischer und
    /// Raten danach neu ein. C: `changePidProfile`, `changeControlRateProfile`
    pub pid_profile: Option<u8>,
    pub rate_profile: Option<u8>,
    /// C: `gyroStartCalibration(false)`, `accStartCalibration`, `baroStartCalibration`
    pub calibrate_gyro: bool,
    pub calibrate_acc: bool,
    pub calibrate_baro: bool,
    /// Verbrauchte mAh übernehmen. C: `setMAhDrawn`
    pub restore_mah: Option<u32>,
    /// C: `featureEnableImmediate(FEATURE_LED_STRIP)` mit `ledStripEnable`, oder umgekehrt
    pub led_strip: Option<bool>,
    /// C: `flashfsEraseCompletely`; der Aufrufer wartet und piepst
    pub erase_flash: bool,
    /// C: `systemResetToMsc`
    pub mass_storage: bool,
    /// Nummer steht schon in der Konfiguration. C: `changeOsdProfileIndex`
    pub osd_profile: Option<u8>,
    /// C: `osdAnalyzeActiveElements`
    pub osd_elements: bool,
}

/// Bildschirm mit den Fähigkeiten, die nur das Menü braucht
pub trait MenuScreen: Display {
    /// Zählt die Benutzer; solange einer da ist, zeichnet das OSD nicht. C: `displayGrab`, `displayRelease`
    fn grab(&mut self);
    fn release(&mut self);
    /// Platz im Ausgabepuffer in Bytes. C: `displayTxBytesFree`
    fn room(&self) -> u32;
    /// Ein einzelnes Zeichen. C: `displayWriteChar`
    fn put(&mut self, x: u8, y: u8, c: u8);
    /// C: `useFullscreen`
    fn full_screen(&self) -> bool;
    /// C: `displaySupportsOsdSymbols`
    fn symbols(&self) -> bool;
    /// C: `displaySetBackgroundType`, 0 durchsichtig
    fn background(&mut self, kind: u8);
    /// C: `displayLayerSelect(DISPLAYPORT_LAYER_FOREGROUND)`
    fn foreground(&mut self);
}
