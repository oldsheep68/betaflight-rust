// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `MISC PP` (`-- OTHER PP --`): die übrigen Werte des PID-Profils.
//! C: `cmsx_menuProfileOther` mit `cmsx_menuProfileOtherEntries`
//! (src/main/cms/cms_menu_imu.c:509-736). Alle `#ifdef` der Zeilen (USE_FEEDFORWARD,
//! USE_D_MAX, USE_ITERM_RELAX, USE_BATTERY_VOLTAGE_SAG_COMPENSATION, USE_THROTTLE_BOOST,
//! USE_THRUST_LINEARIZATION, USE_LAUNCH_CONTROL) sind im Vergleichsbau gesetzt
//! (src/main/target/common_pre.h:410-470), darum stehen alle Zeilen hier immer.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::PidProfiles;
use bf_io::osd::Text;

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu};
use crate::menus::{active_pid, profile_name};

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen
/// `cmsx_*` in src/main/cms/cms_menu_imu.c:509-551. Die Felder heissen wie die der
/// Konfiguration (`PidProfiles`); Achse 3 ist `PID_LEVEL` (src/main/flight/pid.h:142-147).
/// `tpa_rate` bis `landing_disarm_threshold` deklariert C zusätzlich im Abschnitt des
/// Simplified-Menüs (ebd. 254-261, mehrfache tentative Definition desselben Objekts);
/// benutzt werden sie nur hier.
#[allow(non_snake_case)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// Überschrift, beim Öffnen eingefroren. C: `pidProfileIndexString`
    /// (src/main/cms/cms_menu_imu.c:70), `MAX_PROFILE_NAME_LENGTH + PROFILE_INDEX_STRING_ADDITIONAL_SIZE`
    /// = 8 + 5 = 13 Byte inklusive 0.
    pub heading: [u8; 13],
    /// C: `cmsx_angleP` = `pid[PID_LEVEL].P`
    pub pid_3_P: u8,
    /// C: `cmsx_angleFF` = `pid[PID_LEVEL].F`. In C ist die Kopie `uint8_t`, das Feld
    /// `uint16_t`: Lesen kürzt auf das niedrige Byte, Schreiben löscht das hohe (C-Fund).
    pub pid_3_F: u8,
    /// C: `cmsx_horizonStrength` = `pid[PID_LEVEL].I`
    pub pid_3_I: u8,
    /// C: `cmsx_horizonLimitSticks` = `pid[PID_LEVEL].D`
    pub pid_3_D: u8,
    pub angle_limit: u8,
    pub angle_earth_ref: u8,
    pub horizon_limit_degrees: u8,
    pub anti_gravity_gain: u8,
    pub throttle_boost: u8,
    pub thrustLinearization: u8,
    pub motor_output_limit: u8,
    pub auto_profile_cell_count: i8,
    /// C: `cmsx_d_max[XYZ_AXIS_COUNT]`, Achse 0 Roll, 1 Pitch, 2 Yaw (`FD_ROLL`..`FD_YAW`)
    pub d_max: [u8; 3],
    pub d_max_gain: u8,
    pub d_max_advance: u8,
    pub vbat_sag_compensation: u8,
    pub iterm_relax: u8,
    pub iterm_relax_type: u8,
    pub iterm_relax_cutoff: u8,
    pub feedforward_transition: u8,
    pub feedforward_averaging: u8,
    pub feedforward_boost: u8,
    pub feedforward_smooth_factor: u8,
    pub feedforward_jitter_factor: u8,
    pub tpa_rate: u8,
    pub tpa_breakpoint: u16,
    pub tpa_low_rate: i8,
    pub tpa_low_breakpoint: u16,
    pub tpa_low_always: u8,
    pub landing_disarm_threshold: u8,
}

/// Überschrift mit Profilnummer und -name aus [`Copies::heading`], das `enter` einfriert.
/// C: `setProfileIndexString(pidProfileIndexString, pidProfileIndex, currentPidProfile->profileName)`
/// in `cmsx_profileOtherOnEnter` (src/main/cms/cms_menu_imu.c:557, `setProfileIndexString`
/// ebd. 79-95): die Nummer aus `pidProfileIndex` (`state.imu.pid`), der Name aus
/// `currentPidProfile` (`active_pid`). Wie in C bleibt der String stehen, bis das Menü neu
/// geöffnet wird; eine spätere Änderung des Namens von aussen ändert die Anzeige nicht.
/// Dieselbe Überschrift trägt in C auch das Untermenü `LAUNCH CONTROL`, weil beide Zeilen
/// denselben Puffer `pidProfileIndexString` als Daten haben (ebd. 485 und 672) und
/// `cmsx_profileOtherOnEnter` ihn beim Öffnen dieses Menüs setzt.
fn heading(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(&ctx.state.profile_misc.heading);
}

/// C: `cmsx_profileOtherOnEnter` (src/main/cms/cms_menu_imu.c:553-609). Friert die
/// Überschrift ein und liest `pidProfiles(pidProfileIndex)`, also das Profil
/// `state.imu.pid`, nicht das aktive.
fn enter(ctx: &mut Ctx) -> Flow {
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let mut text = Text::new();
    profile_name(
        ctx.state.imu.pid,
        &active_pid(ctx.config).profileName,
        &mut text,
    );
    let c = &mut ctx.state.profile_misc;
    c.heading = [0; 13];
    let bytes = text.as_bytes();
    let n = bytes.len().min(c.heading.len());
    c.heading[..n].copy_from_slice(&bytes[..n]);
    c.pid_3_P = p.pid_3_P;
    // C: `cmsx_angleFF = pidProfile->pid[PID_LEVEL].F` kürzt `uint16_t` auf `uint8_t`.
    c.pid_3_F = p.pid_3_F as u8;
    c.pid_3_I = p.pid_3_I;
    c.pid_3_D = p.pid_3_D;
    c.angle_limit = p.angle_limit;
    c.angle_earth_ref = p.angle_earth_ref;
    c.horizon_limit_degrees = p.horizon_limit_degrees;
    c.anti_gravity_gain = p.anti_gravity_gain;
    c.throttle_boost = p.throttle_boost;
    c.thrustLinearization = p.thrustLinearization;
    c.motor_output_limit = p.motor_output_limit;
    c.auto_profile_cell_count = p.auto_profile_cell_count;
    c.d_max = p.d_max;
    c.d_max_gain = p.d_max_gain;
    c.d_max_advance = p.d_max_advance;
    c.vbat_sag_compensation = p.vbat_sag_compensation;
    c.iterm_relax = p.iterm_relax;
    c.iterm_relax_type = p.iterm_relax_type;
    c.iterm_relax_cutoff = p.iterm_relax_cutoff;
    c.feedforward_transition = p.feedforward_transition;
    c.feedforward_averaging = p.feedforward_averaging;
    c.feedforward_boost = p.feedforward_boost;
    c.feedforward_smooth_factor = p.feedforward_smooth_factor;
    c.feedforward_jitter_factor = p.feedforward_jitter_factor;
    c.tpa_rate = p.tpa_rate;
    c.tpa_breakpoint = p.tpa_breakpoint;
    c.tpa_low_rate = p.tpa_low_rate;
    c.tpa_low_breakpoint = p.tpa_low_breakpoint;
    c.tpa_low_always = p.tpa_low_always;
    c.landing_disarm_threshold = p.landing_disarm_threshold;
    Flow::Stay
}

/// C: `cmsx_profileOtherOnExit` (src/main/cms/cms_menu_imu.c:611-669), mit C-FIX(F-100):
/// C ruft `pidInitConfig(currentPidProfile)` auf, bevor es die neuen Werte schreibt, darum
/// wirken Änderungen erst nach dem nächsten Einrichten. Rust schreibt zuerst und fordert
/// dann das Einrichten an (`ask.pid_init`, `ask.esc_endpoints` für `initEscEndpoints`).
///
/// Schreibziel wie in C `pidProfilesMutable(pidProfileIndex)` (ebd. 616), also das Profil
/// `state.imu.pid`, für das das Menü geöffnet wurde — nicht das aktive. Dasselbe Ziel
/// benutzt `launch_exit` in dieser Datei und `rates::launch_exit`; über das Menü erreicht
/// (IMU-Menü, `cmsx_profileIndexOnChange` ebd. 141-149) sind beide Profile ohnehin dasselbe,
/// unterscheiden können sie sich nur durch einen Eingriff von aussen (etwa MSP).
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.profile_misc;
    let p = ctx
        .config
        .get_at_mut::<PidProfiles>(ctx.state.imu.pid.into());
    p.pid_3_P = c.pid_3_P;
    // C: `pidProfile->pid[PID_LEVEL].F = cmsx_angleFF` erweitert `uint8_t` auf `uint16_t`.
    p.pid_3_F = u16::from(c.pid_3_F);
    p.pid_3_I = c.pid_3_I;
    p.pid_3_D = c.pid_3_D;
    p.angle_limit = c.angle_limit;
    p.angle_earth_ref = c.angle_earth_ref;
    p.horizon_limit_degrees = c.horizon_limit_degrees;
    p.anti_gravity_gain = c.anti_gravity_gain;
    p.throttle_boost = c.throttle_boost;
    p.thrustLinearization = c.thrustLinearization;
    p.motor_output_limit = c.motor_output_limit;
    p.auto_profile_cell_count = c.auto_profile_cell_count;
    p.d_max = c.d_max;
    p.d_max_gain = c.d_max_gain;
    p.d_max_advance = c.d_max_advance;
    p.vbat_sag_compensation = c.vbat_sag_compensation;
    p.iterm_relax = c.iterm_relax;
    p.iterm_relax_type = c.iterm_relax_type;
    p.iterm_relax_cutoff = c.iterm_relax_cutoff;
    p.feedforward_transition = c.feedforward_transition;
    p.feedforward_averaging = c.feedforward_averaging;
    p.feedforward_boost = c.feedforward_boost;
    p.feedforward_smooth_factor = c.feedforward_smooth_factor;
    p.feedforward_jitter_factor = c.feedforward_jitter_factor;
    p.tpa_rate = c.tpa_rate;
    p.tpa_breakpoint = c.tpa_breakpoint;
    p.tpa_low_rate = c.tpa_low_rate;
    p.tpa_low_breakpoint = c.tpa_low_breakpoint;
    p.tpa_low_always = c.tpa_low_always;
    p.landing_disarm_threshold = c.landing_disarm_threshold;
    ctx.ask.pid_init = true;
    ctx.ask.esc_endpoints = true;
    Flow::Stay
}

/// Namen der Zeile `FF AVERAGING`. C: `lookupTableFeedforwardAveraging`
/// (src/main/cli/settings.c:518-520) hat vier Namen, die Zeile erlaubt aber `max = 4`
/// (src/main/cms/cms_menu_imu.c:676, `OME_TAB` zählt bis `max` einschliesslich,
/// src/main/cms/cms.c:1233). Bei Wert 4 liest C `names[4]` hinter der Tabelle heraus; im
/// Vergleichsbau steht dort der Anfang der Nachbartabelle `lookupTableDshotBitbangedTimer`,
/// also `"AUTO"` (C-Fund, siehe Bericht; upstream behoben mit PR #15814). Rust bildet das
/// Verhalten des Vergleichsbaus ab, damit Bild und gespeicherter Wert gleich bleiben.
/// `C-COMPAT`: das fünfte Element gehört nicht zur Tabelle, sondern zum Speicher danach.
static FF_AVERAGING_NAMES: &[&str] = &["OFF", "2_POINT", "3_POINT", "4_POINT", "AUTO"];

/// C: `cmsx_launchControlOnEnter` (src/main/cms/cms_menu_imu.c:453-466). Liest
/// `pidProfiles(pidProfileIndex)`, also das Profil `state.imu.pid`. Die Kopien liegen in
/// `state.rates`, weil C für das eine Menü `cmsx_menuLaunchControl` genau einen Satz
/// Statics `cmsx_launchControl*` hat (ebd. 447-451); `rates::LAUNCH` und dieses Menü sind
/// zwei Wege zum selben C-Menü und teilen darum dieselben Kopien.
fn launch_enter(ctx: &mut Ctx) -> Flow {
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let c = &mut ctx.state.rates;
    c.launchControlMode = p.launchControlMode;
    c.launchControlAllowTriggerReset = p.launchControlAllowTriggerReset;
    c.launchControlThrottlePercent = p.launchControlThrottlePercent;
    c.launchControlAngleLimit = p.launchControlAngleLimit;
    c.launchControlGain = p.launchControlGain;
    Flow::Stay
}

/// C: `cmsx_launchControlOnExit` (src/main/cms/cms_menu_imu.c:468-482). Schreibt in
/// `pidProfilesMutable(pidProfileIndex)`, also in das Profil `state.imu.pid`, nicht in das
/// aktive. Wie `rates::LAUNCH` (dort mit gleichem Text dokumentiert).
fn launch_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.rates;
    let p = ctx
        .config
        .get_at_mut::<PidProfiles>(ctx.state.imu.pid.into());
    p.launchControlMode = c.launchControlMode;
    p.launchControlAllowTriggerReset = c.launchControlAllowTriggerReset;
    p.launchControlThrottlePercent = c.launchControlThrottlePercent;
    p.launchControlAngleLimit = c.launchControlAngleLimit;
    p.launchControlGain = c.launchControlGain;
    Flow::Stay
}

/// C: `cmsx_menuLaunchControl` mit `cmsx_menuLaunchControlEntries`
/// (src/main/cms/cms_menu_imu.c:484-506, `#ifdef USE_LAUNCH_CONTROL`, hier immer), als
/// Untermenü von `MISC PP`. Die Zeilen entsprechen `rates::LAUNCH`; die Überschrift trägt
/// hier im Unterschied zu dort den Profiltext, weil C beim Öffnen über `MISC PP` den Puffer
/// `pidProfileIndexString` in `cmsx_profileOtherOnEnter` gesetzt hat und die Kopfzeile des
/// Untermenüs denselben Puffer als Daten hat (ebd. 485). `rates::LAUNCH` bleibt für das
/// direkte Öffnen ohne gesetzten Puffer bestehen (T-1595).
/// `LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX` = 90 (src/main/fc/core.h:63).
#[rustfmt::skip]
pub static LAUNCH: Menu = Menu {
    on_enter: Some(launch_enter),
    on_exit: Some(launch_exit),
    on_update: None,
    entries: &[
        Entry::new("-- LAUNCH CONTROL --", Kind::Label(Some(heading))), // Daten: pidProfileIndexString
        Entry::tab("MODE", |c| &mut c.state.rates.launchControlMode, 2, LOOKUP[49]), // LAUNCH_CONTROL_MODE_COUNT - 1, osdLaunchControlModeNames
        Entry::yes_no("ALLOW RESET", |c| &mut c.state.rates.launchControlAllowTriggerReset),
        Entry::u8("TRIGGER THROTTLE", |c| &mut c.state.rates.launchControlThrottlePercent, 0, 90, 1), // 0 .. LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX
        Entry::u8("ANGLE LIMIT", |c| &mut c.state.rates.launchControlAngleLimit, 0, 80, 1),
        Entry::u8("ITERM GAIN", |c| &mut c.state.rates.launchControlGain, 0, 200, 1),
        Entry::back(),
    ],
};

/// C: `cmsx_menuProfileOther` mit `cmsx_menuProfileOtherEntries`
/// (src/main/cms/cms_menu_imu.c:671-729). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// Grenzwerte aus src/main/flight/pid.h, src/main/sensors/battery.h:41-47 und
/// src/main/drivers/motor_types.h:28-29. Die Marken `SLIDER_RP` und `SLIDER_RPY` sperren
/// die D_MAX-Zeilen, solange die vereinfachten Regler sie überschreiben.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::new("-- OTHER PP --", Kind::Label(Some(heading))), // Daten: pidProfileIndexString
        Entry::float("FF TRANSITION", |c| &mut c.state.profile_misc.feedforward_transition, [0, 100, 1], 10), // 0 .. FEEDFORWARD_TRANSITION_MAX
        Entry::tab("FF AVERAGING", |c| &mut c.state.profile_misc.feedforward_averaging, 4, FF_AVERAGING_NAMES), // max 4, lookupTableFeedforwardAveraging (vier Namen, siehe dort)
        Entry::u8("FF SMOOTHNESS", |c| &mut c.state.profile_misc.feedforward_smooth_factor, 0, 95, 1), // 0 .. FEEDFORWARD_SMOOTH_FACTOR_MAX
        Entry::u8("FF JITTER", |c| &mut c.state.profile_misc.feedforward_jitter_factor, 0, 20, 1), // 0 .. FEEDFORWARD_JITTER_FACTOR_MAX
        Entry::u8("FF BOOST", |c| &mut c.state.profile_misc.feedforward_boost, 0, 50, 1), // 0 .. FEEDFORWARD_BOOST_MAX
        Entry::u8("ANGLE P", |c| &mut c.state.profile_misc.pid_3_P, 0, 200, 1), // 0 .. ANGLE_P_GAIN_MAX
        Entry::u8("ANGLE FF", |c| &mut c.state.profile_misc.pid_3_F, 0, 200, 1),
        Entry::u8("ANGLE LIMIT", |c| &mut c.state.profile_misc.angle_limit, 10, 80, 1), // ANGLE_LIMIT_MIN .. ANGLE_LIMIT_MAX
        Entry::u8("ANGLE E_REF", |c| &mut c.state.profile_misc.angle_earth_ref, 0, 100, 1),
        Entry::u8("HORZN STR", |c| &mut c.state.profile_misc.pid_3_I, 0, 100, 1), // 0 .. HORIZON_LEVEL_STRENGTH_MAX
        Entry::u8("HORZN LIM_STK", |c| &mut c.state.profile_misc.pid_3_D, 10, 200, 1), // HORIZON_LIMIT_STICKS_MIN .. HORIZON_LIMIT_STICKS_MAX
        Entry::u8("HORZN LIM_DEG", |c| &mut c.state.profile_misc.horizon_limit_degrees, 10, 250, 1),
        Entry::float("AG GAIN", |c| &mut c.state.profile_misc.anti_gravity_gain, [0, 250, 1], 100), // ANTI_GRAVITY_GAIN_OFF .. ANTI_GRAVITY_GAIN_MAX
        Entry::u8("THR BOOST", |c| &mut c.state.profile_misc.throttle_boost, 0, 100, 1), // 0 .. THROTTLE_BOOST_MAX
        Entry::u8("THR LINEAR", |c| &mut c.state.profile_misc.thrustLinearization, 0, 150, 1), // 0 .. THRUST_LINEARIZATION_MAX
        Entry::tab("I_RELAX", |c| &mut c.state.profile_misc.iterm_relax, 4, LOOKUP[44]), // ITERM_RELAX_COUNT - 1, lookupTableItermRelax
        Entry::tab("I_RELAX TYPE", |c| &mut c.state.profile_misc.iterm_relax_type, 1, LOOKUP[45]), // ITERM_RELAX_TYPE_COUNT - 1, lookupTableItermRelaxType
        Entry::u8("I_RELAX CUTOFF", |c| &mut c.state.profile_misc.iterm_relax_cutoff, 1, 50, 1), // ITERM_RELAX_CUTOFF_MIN .. ITERM_RELAX_CUTOFF_MAX
        Entry::submenu("LAUNCH CONTROL", &LAUNCH),
        Entry::u8("MTR OUT LIM %", |c| &mut c.state.profile_misc.motor_output_limit, 1, 100, 1), // MOTOR_OUTPUT_LIMIT_PERCENT_MIN .. …_MAX
        Entry::i8("AUTO CELL CNT", |c| &mut c.state.profile_misc.auto_profile_cell_count, -1, 8, 1), // AUTO_PROFILE_CELL_COUNT_CHANGE .. MAX_AUTO_DETECT_CELL_COUNT
        Entry::u8("D_MAX ROLL", |c| &mut c.state.profile_misc.d_max[0], 0, 100, 1).with(flag::SLIDER_RP),
        Entry::u8("D_MAX PITCH", |c| &mut c.state.profile_misc.d_max[1], 0, 100, 1).with(flag::SLIDER_RP),
        Entry::u8("D_MAX YAW", |c| &mut c.state.profile_misc.d_max[2], 0, 100, 1).with(flag::SLIDER_RPY),
        Entry::u8("D_MAX GAIN", |c| &mut c.state.profile_misc.d_max_gain, 0, 100, 1), // 0 .. D_MAX_GAIN_MAX
        Entry::u8("D_MAX ADV", |c| &mut c.state.profile_misc.d_max_advance, 0, 200, 1), // 0 .. D_MAX_ADVANCE_MAX
        Entry::u8("VBAT_SAG_COMP", |c| &mut c.state.profile_misc.vbat_sag_compensation, 0, 150, 1), // 0 .. VBAT_SAG_COMPENSATION_MAX
        Entry::float("TPA RATE", |c| &mut c.state.profile_misc.tpa_rate, [0, 100, 1], 10), // 0 .. TPA_MAX
        Entry::u16("TPA BRKPT", |c| &mut c.state.profile_misc.tpa_breakpoint, 1000, 2000, 10),
        Entry::i8("TPA LOW RATE", |c| &mut c.state.profile_misc.tpa_low_rate, 0, 100, 1), // TPA_LOW_RATE_MIN .. TPA_MAX
        Entry::u16("TPA LOW BRKPT", |c| &mut c.state.profile_misc.tpa_low_breakpoint, 1000, 2000, 10),
        Entry::yes_no("TPA LOW ALWYS", |c| &mut c.state.profile_misc.tpa_low_always),
        Entry::u8("EZDISARM THR", |c| &mut c.state.profile_misc.landing_disarm_threshold, 0, 150, 1),
        Entry::back(),
    ],
};
