// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `PID`: die Regler P, I, D und F der Achsen Roll, Pitch und Yaw.
//! C: `cmsx_menuPid` mit `cmsx_menuPidEntries` (src/main/cms/cms_menu_imu.c:205-237).

use bf_config::gen_pg::PidProfiles;
use bf_io::osd::Text;

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu};
use crate::menus::{active_pid, active_pid_mut, profile_name};

/// Kopien der Einstellungen, solange das Menü offen ist. C: `tempPid[3][3]` und `tempPidF[3]`
/// (src/main/cms/cms_menu_imu.c:71-72). Die Felder heissen wie die der Konfiguration
/// (`PidProfiles`): Achse 0 ist Roll, 1 Pitch, 2 Yaw (`PID_ROLL`, `PID_PITCH`, `PID_YAW`).
#[allow(non_snake_case)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// Überschrift, beim Öffnen eingefroren. C: `pidProfileIndexString`
    /// (src/main/cms/cms_menu_imu.c:70), `MAX_PROFILE_NAME_LENGTH + 5` = 13 Byte inklusive 0.
    pub heading: [u8; 13],
    pub pid_0_P: u8,
    pub pid_0_I: u8,
    pub pid_0_D: u8,
    pub pid_0_F: u16,
    pub pid_1_P: u8,
    pub pid_1_I: u8,
    pub pid_1_D: u8,
    pub pid_1_F: u16,
    pub pid_2_P: u8,
    pub pid_2_I: u8,
    pub pid_2_D: u8,
    pub pid_2_F: u16,
}

/// Überschrift mit Profilnummer und -name aus [`Copies::heading`], das `enter` einfriert.
/// C: `setProfileIndexString(pidProfileIndexString, pidProfileIndex,
/// currentPidProfile->profileName)` in `cmsx_PidOnEnter`
/// (src/main/cms/cms_menu_imu.c:178-186): die Nummer aus `pidProfileIndex` (`state.imu.pid`),
/// der Name aus `currentPidProfile` (`active_pid`). Wie in C bleibt der String stehen, bis
/// das Menü neu geöffnet wird; eine spätere Änderung des Namens von aussen (etwa
/// MSP2TEXT_PID_PROFILE_NAME) ändert die Anzeige nicht.
fn heading(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(&ctx.state.pids.heading);
}

/// C: `cmsx_PidOnEnter` mit `cmsx_PidRead` (src/main/cms/cms_menu_imu.c:164-186). Friert die
/// Überschrift ein und liest `pidProfiles(pidProfileIndex)`, also das Profil `state.imu.pid`,
/// nicht das aktive.
fn enter(ctx: &mut Ctx) -> Flow {
    let mut text = Text::new();
    profile_name(
        ctx.state.imu.pid,
        &active_pid(ctx.config).profileName,
        &mut text,
    );
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let c = &mut ctx.state.pids;
    c.heading = [0; 13];
    let bytes = text.as_bytes();
    let n = bytes.len().min(c.heading.len());
    c.heading[..n].copy_from_slice(&bytes[..n]);
    c.pid_0_P = p.pid_0_P;
    c.pid_0_I = p.pid_0_I;
    c.pid_0_D = p.pid_0_D;
    c.pid_0_F = p.pid_0_F;
    c.pid_1_P = p.pid_1_P;
    c.pid_1_I = p.pid_1_I;
    c.pid_1_D = p.pid_1_D;
    c.pid_1_F = p.pid_1_F;
    c.pid_2_P = p.pid_2_P;
    c.pid_2_I = p.pid_2_I;
    c.pid_2_D = p.pid_2_D;
    c.pid_2_F = p.pid_2_F;
    Flow::Stay
}

/// C: `cmsx_PidWriteback` (src/main/cms/cms_menu_imu.c:188-203). Schreibt in
/// `currentPidProfile`, also das aktive Profil (`active_pid_mut`), und ruft danach
/// `pidInitConfig(currentPidProfile)`; das ist hier der Auftrag `pid_init`.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.pids;
    let p = active_pid_mut(ctx.config);
    p.pid_0_P = c.pid_0_P;
    p.pid_0_I = c.pid_0_I;
    p.pid_0_D = c.pid_0_D;
    p.pid_0_F = c.pid_0_F;
    p.pid_1_P = c.pid_1_P;
    p.pid_1_I = c.pid_1_I;
    p.pid_1_D = c.pid_1_D;
    p.pid_1_F = c.pid_1_F;
    p.pid_2_P = c.pid_2_P;
    p.pid_2_I = c.pid_2_I;
    p.pid_2_D = c.pid_2_D;
    p.pid_2_F = c.pid_2_F;
    ctx.ask.pid_init = true;
    Flow::Stay
}

/// C: `cmsx_menuPid` mit `cmsx_menuPidEntries` (src/main/cms/cms_menu_imu.c:205-237).
/// Eine Zeile je Zeile in C, `OME_END` entfällt. Die Marken `SLIDER_RP` und `SLIDER_RPY`
/// sperren die Zeile, solange die vereinfachten Regler sie überschreiben.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::new("-- PID --", Kind::Label(Some(heading))), // Daten: pidProfileIndexString
        Entry::u8("ROLL  P", |c| &mut c.state.pids.pid_0_P, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u8("ROLL  I", |c| &mut c.state.pids.pid_0_I, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u8("ROLL  D", |c| &mut c.state.pids.pid_0_D, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u16("ROLL  F", |c| &mut c.state.pids.pid_0_F, 0, 1000, 1).with(flag::SLIDER_RP), // 0 .. F_GAIN_MAX
        Entry::u8("PITCH P", |c| &mut c.state.pids.pid_1_P, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u8("PITCH I", |c| &mut c.state.pids.pid_1_I, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u8("PITCH D", |c| &mut c.state.pids.pid_1_D, 0, 200, 1).with(flag::SLIDER_RP),
        Entry::u16("PITCH F", |c| &mut c.state.pids.pid_1_F, 0, 1000, 1).with(flag::SLIDER_RP), // 0 .. F_GAIN_MAX
        Entry::u8("YAW   P", |c| &mut c.state.pids.pid_2_P, 0, 200, 1).with(flag::SLIDER_RPY),
        Entry::u8("YAW   I", |c| &mut c.state.pids.pid_2_I, 0, 200, 1).with(flag::SLIDER_RPY),
        Entry::u8("YAW   D", |c| &mut c.state.pids.pid_2_D, 0, 200, 1).with(flag::SLIDER_RPY),
        Entry::u16("YAW   F", |c| &mut c.state.pids.pid_2_F, 0, 1000, 1).with(flag::SLIDER_RPY), // 0 .. F_GAIN_MAX
        Entry::back(),
    ],
};
