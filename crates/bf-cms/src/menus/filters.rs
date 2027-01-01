// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Die Menüs `FILTER GLB`, `DYN FILT`, `FILTER PP` und `COPY PROFILE`: die Filter des
//! Gyros und des D-Term sowie das Kopieren der Profile.
//! C: `cmsx_menuFilterGlobal`, `cmsx_menuDynFilt`, `cmsx_menuFilterPerProfile` und
//! `cmsx_menuCopyProfile` (src/main/cms/cms_menu_imu.c:743-1041). Alle `#ifdef` der
//! Zeilen (USE_GYRO_LPF2, USE_DYN_NOTCH_FILTER, USE_DYN_LPF, USE_EXTENDED_CMS_MENUS) sind
//! im Vergleichsbau gesetzt (src/main/target/common_pre.h:408-409,499 und
//! shim-full/platform.h, das USE_DYN_NOTCH_FILTER nach dem `#undef` in
//! src/main/target/common_post.h:761 wieder setzt), darum stehen alle Zeilen hier immer.

use bf_config::gen_pg::{
    ControlRateProfiles, DynNotchConfig, GyroConfig, PidProfiles, SystemConfig,
};

use crate::menu::{flag, Ctx, Entry, Flow, Menu, MenuScreen};
use crate::menus::active_pid_mut;

/// Zahl der PID-Profile. C: `PID_PROFILE_COUNT` (src/main/target/common_pre.h:377)
const PID_PROFILE_COUNT: u8 = 4;
/// Zahl der Ratenprofile. C: `CONTROL_RATE_PROFILE_COUNT` (src/main/target/common_pre.h:379)
const CONTROL_RATE_PROFILE_COUNT: u8 = 4;

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen in
/// src/main/cms/cms_menu_imu.c:743-748, 810-821, 908-912 und 972-973. Die Felder heissen
/// wie die der Konfiguration (`GyroConfig`, `DynNotchConfig`, `PidProfiles`); die beiden
/// Ziele des Kopiermenüs haben kein Gegenstück in der Konfiguration.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `gyroConfig_gyro_lpf1_static_hz` … `gyroConfig_gyro_soft_notch_cutoff_2` (ebd. 743-748)
    pub gyro_lpf1_static_hz: u16,
    pub gyro_lpf2_static_hz: u16,
    pub gyro_soft_notch_hz_1: u16,
    pub gyro_soft_notch_cutoff_1: u16,
    pub gyro_soft_notch_hz_2: u16,
    pub gyro_soft_notch_cutoff_2: u16,
    /// C: `dynFiltNotchMaxHz`, `dynFiltNotchCount`, `dynFiltNotchQ`, `dynFiltNotchMinHz` (ebd. 810-813)
    pub dyn_notch_max_hz: u16,
    pub dyn_notch_count: u8,
    pub dyn_notch_q: u16,
    pub dyn_notch_min_hz: u16,
    /// C: `gyroLpfDynMin`, `gyroLpfDynMax`, `gyroLpfDynExpo` (ebd. 816-818)
    pub gyro_lpf1_dyn_min_hz: u16,
    pub gyro_lpf1_dyn_max_hz: u16,
    pub gyro_lpf1_dyn_expo: u8,
    /// C: `dtermLpfDynMin`, `dtermLpfDynMax`, `dtermLpfDynExpo` (ebd. 819-821)
    pub dterm_lpf1_dyn_min_hz: u16,
    pub dterm_lpf1_dyn_max_hz: u16,
    pub dterm_lpf1_dyn_expo: u8,
    /// C: `cmsx_dterm_lpf1_static_hz` … `cmsx_yaw_lowpass_hz` (ebd. 908-912)
    pub dterm_lpf1_static_hz: u16,
    pub dterm_lpf2_static_hz: u16,
    pub dterm_notch_hz: u16,
    pub dterm_notch_cutoff: u16,
    pub yaw_lowpass_hz: u16,
    /// Ziel der Auswahlzeilen beim Kopieren. C: `cmsx_dstPidProfile`, `cmsx_dstControlRateProfile` (ebd. 972-973)
    pub dst_pid_profile: u8,
    pub dst_control_rate_profile: u8,
}

/// C: `cmsx_menuGyro_onEnter` (src/main/cms/cms_menu_imu.c:750-762). Liest `gyroConfig()`,
/// die einzige Gyro-Gruppe, nicht ein Profil.
fn global_enter(ctx: &mut Ctx) -> Flow {
    let g = ctx.config.get::<GyroConfig>();
    let c = &mut ctx.state.filters;
    c.gyro_lpf1_static_hz = g.gyro_lpf1_static_hz;
    c.gyro_lpf2_static_hz = g.gyro_lpf2_static_hz;
    c.gyro_soft_notch_hz_1 = g.gyro_soft_notch_hz_1;
    c.gyro_soft_notch_cutoff_1 = g.gyro_soft_notch_cutoff_1;
    c.gyro_soft_notch_hz_2 = g.gyro_soft_notch_hz_2;
    c.gyro_soft_notch_cutoff_2 = g.gyro_soft_notch_cutoff_2;
    Flow::Stay
}

/// C: `cmsx_menuGyro_onExit` (src/main/cms/cms_menu_imu.c:764-777). Schreibt nach
/// `gyroConfigMutable()`.
fn global_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.filters;
    let g = ctx.config.get_mut::<GyroConfig>();
    g.gyro_lpf1_static_hz = c.gyro_lpf1_static_hz;
    g.gyro_lpf2_static_hz = c.gyro_lpf2_static_hz;
    g.gyro_soft_notch_hz_1 = c.gyro_soft_notch_hz_1;
    g.gyro_soft_notch_cutoff_1 = c.gyro_soft_notch_cutoff_1;
    g.gyro_soft_notch_hz_2 = c.gyro_soft_notch_hz_2;
    g.gyro_soft_notch_cutoff_2 = c.gyro_soft_notch_cutoff_2;
    Flow::Stay
}

/// C: `cmsx_menuDynFilt_onEnter` (src/main/cms/cms_menu_imu.c:824-845). Liest
/// `dynNotchConfig()` und `gyroConfig()` (je eine Gruppe) sowie `pidProfiles(pidProfileIndex)`,
/// also das Profil `state.imu.pid`, nicht das aktive.
fn dyn_enter(ctx: &mut Ctx) -> Flow {
    let d = ctx.config.get::<DynNotchConfig>();
    let g = ctx.config.get::<GyroConfig>();
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let c = &mut ctx.state.filters;
    c.dyn_notch_max_hz = d.dyn_notch_max_hz;
    c.dyn_notch_count = d.dyn_notch_count;
    c.dyn_notch_q = d.dyn_notch_q;
    c.dyn_notch_min_hz = d.dyn_notch_min_hz;
    c.gyro_lpf1_dyn_min_hz = g.gyro_lpf1_dyn_min_hz;
    c.gyro_lpf1_dyn_max_hz = g.gyro_lpf1_dyn_max_hz;
    c.gyro_lpf1_dyn_expo = g.gyro_lpf1_dyn_expo;
    c.dterm_lpf1_dyn_min_hz = p.dterm_lpf1_dyn_min_hz;
    c.dterm_lpf1_dyn_max_hz = p.dterm_lpf1_dyn_max_hz;
    c.dterm_lpf1_dyn_expo = p.dterm_lpf1_dyn_expo;
    Flow::Stay
}

/// C: `cmsx_menuDynFilt_onExit` (src/main/cms/cms_menu_imu.c:847-869). Schreibziel der
/// D-Term-Werte ist `currentPidProfile`, also das aktive Profil (`active_pid_mut`), nicht
/// das beim Öffnen gelesene.
fn dyn_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.filters;
    {
        let d = ctx.config.get_mut::<DynNotchConfig>();
        d.dyn_notch_max_hz = c.dyn_notch_max_hz;
        d.dyn_notch_count = c.dyn_notch_count;
        d.dyn_notch_q = c.dyn_notch_q;
        d.dyn_notch_min_hz = c.dyn_notch_min_hz;
    }
    {
        let g = ctx.config.get_mut::<GyroConfig>();
        g.gyro_lpf1_dyn_min_hz = c.gyro_lpf1_dyn_min_hz;
        g.gyro_lpf1_dyn_max_hz = c.gyro_lpf1_dyn_max_hz;
        g.gyro_lpf1_dyn_expo = c.gyro_lpf1_dyn_expo;
    }
    {
        let p = active_pid_mut(ctx.config);
        p.dterm_lpf1_dyn_min_hz = c.dterm_lpf1_dyn_min_hz;
        p.dterm_lpf1_dyn_max_hz = c.dterm_lpf1_dyn_max_hz;
        p.dterm_lpf1_dyn_expo = c.dterm_lpf1_dyn_expo;
    }
    Flow::Stay
}

/// C: `cmsx_FilterPerProfileRead` (src/main/cms/cms_menu_imu.c:914-927). Liest
/// `pidProfiles(pidProfileIndex)`, also das Profil `state.imu.pid`, nicht das aktive.
fn profile_enter(ctx: &mut Ctx) -> Flow {
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let c = &mut ctx.state.filters;
    c.dterm_lpf1_static_hz = p.dterm_lpf1_static_hz;
    c.dterm_lpf2_static_hz = p.dterm_lpf2_static_hz;
    c.dterm_notch_hz = p.dterm_notch_hz;
    c.dterm_notch_cutoff = p.dterm_notch_cutoff;
    c.yaw_lowpass_hz = p.yaw_lowpass_hz;
    Flow::Stay
}

/// C: `cmsx_FilterPerProfileWriteback` (src/main/cms/cms_menu_imu.c:929-943). Schreibt in
/// `currentPidProfile`, also das aktive Profil (`active_pid_mut`).
fn profile_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.filters;
    let p = active_pid_mut(ctx.config);
    p.dterm_lpf1_static_hz = c.dterm_lpf1_static_hz;
    p.dterm_lpf2_static_hz = c.dterm_lpf2_static_hz;
    p.dterm_notch_hz = c.dterm_notch_hz;
    p.dterm_notch_cutoff = c.dterm_notch_cutoff;
    p.yaw_lowpass_hz = c.yaw_lowpass_hz;
    Flow::Stay
}

/// C: `cmsx_menuCopyProfile_onEnter` (src/main/cms/cms_menu_imu.c:985-993). Setzt beide
/// Ziele auf `-` zurück; `on_exit` gibt es in C nicht.
fn copy_enter(ctx: &mut Ctx) -> Flow {
    let c = &mut ctx.state.filters;
    c.dst_pid_profile = 0;
    c.dst_control_rate_profile = 0;
    Flow::Stay
}

/// C: `cmsx_CopyPidProfile` (src/main/cms/cms_menu_imu.c:995-1005) mit `pidCopyProfile`
/// (src/main/flight/pid_init.c:583-589): kopiert von der aktiven Nummer (`SystemConfig`,
/// C: `getCurrentPidProfileIndex`) nach Ziel − 1, nur wenn das Ziel ein anderes Profil ist.
fn copy_pid(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    let dst = ctx.state.filters.dst_pid_profile;
    if dst > 0 {
        let src = ctx.config.get::<SystemConfig>().pidProfileIndex;
        let dst = dst - 1;
        // C: `dstPidProfileIndex < PID_PROFILE_COUNT && srcPidProfileIndex < PID_PROFILE_COUNT
        //     && dstPidProfileIndex != srcPidProfileIndex`
        if dst < PID_PROFILE_COUNT && src < PID_PROFILE_COUNT && dst != src {
            let profile = *ctx.config.get_at::<PidProfiles>(src.into());
            *ctx.config.get_at_mut::<PidProfiles>(dst.into()) = profile;
        }
    }
    Flow::Stay
}

/// C: `cmsx_CopyControlRateProfile` (src/main/cms/cms_menu_imu.c:1007-1017) mit
/// `copyControlRateProfile` (src/main/fc/controlrate_profile.c:93-100): kopiert von der
/// aktiven Nummer (`SystemConfig`, C: `getCurrentControlRateProfileIndex`) nach Ziel − 1,
/// nur bei anderem Ziel.
fn copy_rate(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    let dst = ctx.state.filters.dst_control_rate_profile;
    if dst > 0 {
        let src = ctx.config.get::<SystemConfig>().activeRateProfile;
        let dst = dst - 1;
        // C: `(dstControlRateProfileIndex < CONTROL_RATE_PROFILE_COUNT
        //      && srcControlRateProfileIndex < CONTROL_RATE_PROFILE_COUNT)
        //     && dstControlRateProfileIndex != srcControlRateProfileIndex`
        if dst < CONTROL_RATE_PROFILE_COUNT && src < CONTROL_RATE_PROFILE_COUNT && dst != src {
            let profile = *ctx.config.get_at::<ControlRateProfiles>(src.into());
            *ctx.config.get_at_mut::<ControlRateProfiles>(dst.into()) = profile;
        }
    }
    Flow::Stay
}

/// Namen der Auswahlzeilen beim Kopieren. C: `cmsx_ProfileNames`
/// (src/main/cms/cms_menu_imu.c:975-980), eine lokale Tabelle des Menüs, keine Lookup-Tabelle
/// aus `settings.c`; darum steht sie hier und nicht in `LOOKUP`.
static PROFILE_NAMES: &[&str] = &["-", "1", "2", "3"];

/// C: `cmsx_menuFilterGlobal` mit `cmsx_menuFilterGlobalEntries`
/// (src/main/cms/cms_menu_imu.c:779-806). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// `LPF_MAX_HZ` = 1000 (src/main/sensors/gyro.h:40). Die Marke `SLIDER_GYRO` sperrt die
/// Zeile, solange der vereinfachte Gyro-Filter sie überschreibt.
#[rustfmt::skip]
pub static GLOBAL: Menu = Menu {
    on_enter: Some(global_enter),
    on_exit: Some(global_exit),
    on_update: None,
    entries: &[
        Entry::title("-- FILTER GLB  --"),
        Entry::u16("GYRO LPF1", |c| &mut c.state.filters.gyro_lpf1_static_hz, 0, 1000, 1).with(flag::SLIDER_GYRO), // 0 .. LPF_MAX_HZ
        Entry::u16("GYRO LPF2", |c| &mut c.state.filters.gyro_lpf2_static_hz, 0, 1000, 1).with(flag::SLIDER_GYRO), // 0 .. LPF_MAX_HZ, #ifdef USE_GYRO_LPF2
        Entry::u16("GYRO NF1", |c| &mut c.state.filters.gyro_soft_notch_hz_1, 0, 500, 1),
        Entry::u16("GYRO NF1C", |c| &mut c.state.filters.gyro_soft_notch_cutoff_1, 0, 500, 1),
        Entry::u16("GYRO NF2", |c| &mut c.state.filters.gyro_soft_notch_hz_2, 0, 500, 1),
        Entry::u16("GYRO NF2C", |c| &mut c.state.filters.gyro_soft_notch_cutoff_2, 0, 500, 1),
        Entry::back(),
    ],
};

/// C: `cmsx_menuDynFilt` mit `cmsx_menuDynFiltEntries`
/// (src/main/cms/cms_menu_imu.c:871-905). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// Grenzwerte: `DYN_NOTCH_COUNT_MAX` = 7 (src/main/flight/dyn_notch_filter.h:29),
/// `DYN_NOTCH_Q_MIN`/`MAX` = 1/1000, `DYN_NOTCH_MIN_HZ_MIN`/`MAX` = 20/250,
/// `DYN_NOTCH_MAX_HZ_MIN`/`MAX` = 200/1000 (src/main/pg/dyn_notch.h:27-32),
/// `DYN_LPF_MAX_HZ` = 1000 (src/main/sensors/gyro.h:41),
/// `DTERM_LPF1_DYN_EXPO_MAX` = 10 (src/main/flight/pid.h:95).
#[rustfmt::skip]
pub static DYNAMIC: Menu = Menu {
    on_enter: Some(dyn_enter),
    on_exit: Some(dyn_exit),
    on_update: None,
    entries: &[
        Entry::title("-- DYN FILT --"),
        Entry::u8("NOTCH COUNT", |c| &mut c.state.filters.dyn_notch_count, 0, 7, 1), // 0 .. DYN_NOTCH_COUNT_MAX, #ifdef USE_DYN_NOTCH_FILTER
        Entry::u16("NOTCH Q", |c| &mut c.state.filters.dyn_notch_q, 1, 1000, 1), // DYN_NOTCH_Q_MIN .. DYN_NOTCH_Q_MAX
        Entry::u16("NOTCH MIN HZ", |c| &mut c.state.filters.dyn_notch_min_hz, 20, 250, 1), // DYN_NOTCH_MIN_HZ_MIN .. …_MAX
        Entry::u16("NOTCH MAX HZ", |c| &mut c.state.filters.dyn_notch_max_hz, 200, 1000, 1), // DYN_NOTCH_MAX_HZ_MIN .. …_MAX
        Entry::u16("GYRO DLPF MIN", |c| &mut c.state.filters.gyro_lpf1_dyn_min_hz, 0, 1000, 1).with(flag::SLIDER_GYRO), // 0 .. DYN_LPF_MAX_HZ, #ifdef USE_DYN_LPF
        Entry::u16("GYRO DLPF MAX", |c| &mut c.state.filters.gyro_lpf1_dyn_max_hz, 0, 1000, 1).with(flag::SLIDER_GYRO), // 0 .. DYN_LPF_MAX_HZ
        Entry::u8("GYRO DLPF EXPO", |c| &mut c.state.filters.gyro_lpf1_dyn_expo, 0, 10, 1),
        Entry::u16("DTERM DLPF MIN", |c| &mut c.state.filters.dterm_lpf1_dyn_min_hz, 0, 1000, 1).with(flag::SLIDER_DTERM), // 0 .. DYN_LPF_MAX_HZ
        Entry::u16("DTERM DLPF MAX", |c| &mut c.state.filters.dterm_lpf1_dyn_max_hz, 0, 1000, 1).with(flag::SLIDER_DTERM), // 0 .. DYN_LPF_MAX_HZ
        Entry::u8("DTERM DLPF EXPO", |c| &mut c.state.filters.dterm_lpf1_dyn_expo, 0, 10, 1), // 0 .. DTERM_LPF1_DYN_EXPO_MAX
        Entry::back(),
    ],
};

/// C: `cmsx_menuFilterPerProfile` mit `cmsx_menuFilterPerProfileEntries`
/// (src/main/cms/cms_menu_imu.c:945-969). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// `YAW_LOWPASS_HZ_MAX` = 500 (src/main/flight/pid.h:96). Die Marke `SLIDER_DTERM` sperrt
/// die Zeile, solange der vereinfachte D-Term-Filter sie überschreibt.
#[rustfmt::skip]
pub static PROFILE: Menu = Menu {
    on_enter: Some(profile_enter),
    on_exit: Some(profile_exit),
    on_update: None,
    entries: &[
        Entry::title("-- FILTER PP  --"),
        Entry::u16("DTERM LPF1", |c| &mut c.state.filters.dterm_lpf1_static_hz, 0, 1000, 1).with(flag::SLIDER_DTERM), // 0 .. LPF_MAX_HZ
        Entry::u16("DTERM LPF2", |c| &mut c.state.filters.dterm_lpf2_static_hz, 0, 1000, 1).with(flag::SLIDER_DTERM), // 0 .. LPF_MAX_HZ
        Entry::u16("DTERM NF", |c| &mut c.state.filters.dterm_notch_hz, 0, 1000, 1), // 0 .. LPF_MAX_HZ
        Entry::u16("DTERM NFCO", |c| &mut c.state.filters.dterm_notch_cutoff, 0, 1000, 1), // 0 .. LPF_MAX_HZ
        Entry::u16("YAW LPF", |c| &mut c.state.filters.yaw_lowpass_hz, 0, 500, 1), // 0 .. YAW_LOWPASS_HZ_MAX
        Entry::back(),
    ],
};

/// C: `cmsx_menuCopyProfile` mit `cmsx_menuCopyProfileEntries`
/// (src/main/cms/cms_menu_imu.c:1019-1041, `#ifdef USE_EXTENDED_CMS_MENUS`, hier immer).
/// Eine Zeile je Zeile in C, `OME_END` entfällt. Beide Auswahlzeilen zählen 0 bis 3
/// (C: `OSD_TAB_t` mit `max = 3`, src/main/cms/cms_menu_imu.c:982-983).
#[rustfmt::skip]
pub static COPY: Menu = Menu {
    on_enter: Some(copy_enter),
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- COPY PROFILE --"),
        Entry::tab("CPY PID PROF TO", |c| &mut c.state.filters.dst_pid_profile, 3, PROFILE_NAMES),
        Entry::call("COPY PP", copy_pid),
        Entry::tab("CPY RATE PROF TO", |c| &mut c.state.filters.dst_control_rate_profile, 3, PROFILE_NAMES),
        Entry::call("COPY RP", copy_rate),
        Entry::back(),
    ],
};
