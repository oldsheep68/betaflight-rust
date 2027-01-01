// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd.c (`osdInit`) und src/main/fc/tasks.c (`TASK_OSD`)

//! Anzeige im Videobild: hält den Ablauf aus `bf_io::osd` und die Werte, die er zeigt.
//!
//! Die Werte werden einmal je Bild gesammelt, damit die vielen kleinen Schritte dazwischen kurz bleiben; C liest sie
//! in jedem Schritt neu. Ohne Videosender erscheint er wie in C als `?`. Noch ohne
//! Quelle: GPS, Uhr, Flugschreiber, Gas-Statistik und das Menü.

use bf_config::gen_pg::{
    ControlRateProfiles, MixerConfig, MotorConfig, OsdConfig, OsdElementConfig, PidProfiles,
    PilotConfig, SystemConfig,
};
use bf_config::pg::Config;
use bf_config::version::FC_VERSION_STRING;
use bf_io::data::FlightData;
use bf_io::osd::prearm::Limits;
use bf_io::osd::run::{Frame, Osd, Plan, State};
use bf_io::osd::{item, stat, Display, Input, LapTimer, Totals, Values, VtxText};

use crate::vtx::Shown;

/// C: src/main/osd/osd.h:67 (`OSD_PROFILE_BITS_POS`)
const PROFILE_SHIFT: u16 = 11;
/// C: `OSD_X` nimmt fünf Bits und Bit 10, `OSD_Y` fünf Bits (osd.h:91)
const AXIS: u16 = 0x1F;
const WIDE_BIT: u16 = 1 << 10;

/// Passt Einstellungen an den gefundenen Bildschirm an: Grösse der Fläche, und kein Element liegt ausserhalb.
///
/// C: src/main/osd/osd.c:573 (`osdInit`)
pub fn fit_canvas(cfg: &mut Config, (cols, rows): (u8, u8)) {
    if cols == 0 || rows == 0 {
        return;
    }
    let osd = cfg.get_mut::<OsdConfig>();
    (osd.canvas_cols, osd.canvas_rows) = (cols, rows);
    for pos in &mut cfg.get_mut::<OsdElementConfig>().item_pos {
        let x = (*pos & AXIS) | ((*pos & WIDE_BIT) >> 5);
        let y = (*pos >> 5) & AXIS;
        let (new_x, new_y) = (x.min(u16::from(cols) - 1), y.min(u16::from(rows) - 1));
        if (new_x, new_y) != (x, y) {
            // C: `OSD_POS`, dazu Darstellung und Profile
            *pos = (*pos & 0xF800) | (new_x & AXIS) | ((new_x & 0x20) << 5) | (new_y << 5);
        }
    }
}

/// Ein sichtbares Element oder die Statistik braucht den kalibrierten Beschleunigungssensor.
///
/// C: src/main/osd/osd.c (`osdNeedsAccelerometer`)
pub fn needs_accelerometer(cfg: &Config) -> bool {
    let osd = cfg.get::<OsdConfig>();
    let profile = 1u16
        .checked_shl(u32::from(osd.osdProfileIndex.saturating_sub(1)))
        .unwrap_or(0);
    let positions = &cfg.get::<OsdElementConfig>().item_pos;
    osd.enabled_stats & (1 << stat::MAX_G_FORCE) != 0
        || [
            item::ARTIFICIAL_HORIZON,
            item::PITCH_ANGLE,
            item::ROLL_ANGLE,
            item::G_FORCE,
            item::FLIP_ARROW,
            item::UP_DOWN_REFERENCE,
        ]
        .iter()
        .filter_map(|&i| positions.get(usize::from(i)))
        .any(|pos| (pos >> PROFILE_SHIFT) & 7 & profile != 0)
}

pub struct OsdTask {
    osd: Osd,
    pub(crate) data: FlightData,
    pub(crate) values: Values,
    pub(crate) totals: Totals,
    /// Texte des Videosenders
    pub(crate) vtx: Shown,
    /// Die Liste der sichtbaren Elemente ist nach einer Änderung der Einstellungen neu aufzubauen.
    pub(crate) changed: bool,
    /// C: `osdGetVisualBeeperState`
    pub(crate) visual_beeper: bool,
    /// C: `getLastDshotBeaconCommandTimeUs`
    pub(crate) beacon_us: u32,
}

impl OsdTask {
    pub fn new(cfg: &Config) -> Self {
        Self {
            osd: Osd::new(false, cfg.get::<OsdConfig>().framerate_hz),
            data: FlightData::default(),
            values: Values::default(),
            totals: Totals::default(),
            vtx: Shown::default(),
            changed: false,
            visual_beeper: false,
            beacon_us: 0,
        }
    }

    /// Ein neues Bild beginnt: Der Aufrufer füllt `data`, `values` und `totals`.
    pub fn starts_frame(&self) -> bool {
        matches!(self.osd.state(), State::Init | State::Check)
    }

    /// C: `osdUpdateCheck`
    pub fn due(&mut self, screen: &dyn Display, cfg: &Config, now_us: u32) -> bool {
        self.osd
            .due(screen, cfg.get::<OsdConfig>().framerate_hz, now_us)
    }

    /// C: `osdUpdate`
    pub fn step(
        &mut self,
        screen: &mut dyn Display,
        cfg: &Config,
        now_us: u32,
        micros: &dyn Fn() -> u32,
    ) -> Plan {
        let starts = self.starts_frame();
        self.values.now_us = now_us;
        self.values.visual_beeper = u8::from(self.visual_beeper);
        self.osd.session.export(&mut self.values);
        let system = cfg.get::<SystemConfig>();
        let pid = cfg.get_at::<PidProfiles>(usize::from(system.pidProfileIndex));
        let positions = &cfg.get::<OsdElementConfig>().item_pos;
        let input = Input {
            data: &self.data,
            cfg: cfg.get::<OsdConfig>(),
            pilot: cfg.get::<PilotConfig>(),
            values: &self.values,
            lap: LapTimer::default(),
            // C: ohne Gerät liefert jede Abfrage `?` (vtx_common.c:160)
            vtx: VtxText {
                band_letter: self.vtx.band_letter,
                channel: self.vtx.channel(),
                power: self.vtx.power(),
                pit_mode: self.vtx.pit_mode,
                locked: self.vtx.locked,
            },
            pid: pid_rows(pid),
        };
        if starts && core::mem::take(&mut self.changed) {
            self.osd.refresh_active(positions, &input);
        }
        let plan = self.osd.update(
            screen,
            &Frame {
                input: &input,
                totals: &self.totals,
                limits: &limits(cfg, pid, self.values.dshot_enabled != 0),
                positions,
                version: FC_VERSION_STRING,
            },
            now_us,
            micros,
        );
        if self.osd.take_beeper_shown() {
            self.visual_beeper = false;
        }
        plan
    }
}

fn pid_rows(p: &PidProfiles) -> [[u16; 5]; 3] {
    let [roll, pitch, yaw] = p.d_max;
    let row =
        |p: u8, i: u8, d: u8, d_max: u8, f: u16| [p.into(), i.into(), d.into(), d_max.into(), f];
    [
        row(p.pid_0_P, p.pid_0_I, p.pid_0_D, roll, p.pid_0_F),
        row(p.pid_1_P, p.pid_1_I, p.pid_1_D, pitch, p.pid_1_F),
        row(p.pid_2_P, p.pid_2_I, p.pid_2_D, yaw, p.pid_2_F),
    ]
}

/// C: `osdDrawSpec` (osd_elements.c:2678)
fn limits(cfg: &Config, pid: &PidProfiles, bidir: bool) -> Limits {
    let mixer = cfg.get::<MixerConfig>();
    let motor = cfg.get::<MotorConfig>();
    let rates =
        cfg.get_at::<ControlRateProfiles>(usize::from(cfg.get::<SystemConfig>().activeRateProfile));
    Limits {
        rpm_active: mixer.rpm_limit > 0 && bidir,
        rpm: mixer.rpm_limit_value,
        rpm_pid: [mixer.rpm_limit_p, mixer.rpm_limit_i, mixer.rpm_limit_d],
        kv: motor.kv,
        poles: motor.motorPoleCount,
        throttle_kind: rates.throttle_limit_type,
        throttle_percent: rates.throttle_limit_percent,
        motor_percent: pid.motor_output_limit,
    }
}
