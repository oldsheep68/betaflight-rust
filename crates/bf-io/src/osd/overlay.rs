// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Rahmen, Seitenleisten und Knüppel: Elemente, die sich über mehrere Zeilen
//! erstrecken und dafür mehrere Aufrufe brauchen. [`Overlay`] merkt sich den
//! Fortschritt je Element, wie in C die statischen Variablen der
//! Zeichenfunktionen; beide Knüppel teilen sich den Zustand des Hintergrunds.

use super::{item, symbol, Cell, Element, Input};
use bf_common::maths::scale_rangef;
use bf_common::printf::Arg;

/// C: src/main/osd/osd.h:45 (`OSD_RCCHANNELS_COUNT`)
const OSD_RCCHANNELS_COUNT: u8 = 4;

/// C: src/main/osd/osd_elements.c:202 (`AH_SIDEBAR_WIDTH_POS`)
const AH_SIDEBAR_WIDTH_POS: i8 = 7;
/// C: src/main/osd/osd_elements.c:203 (`AH_SIDEBAR_HEIGHT_POS`)
const AH_SIDEBAR_HEIGHT_POS: i8 = 3;

/// C: src/main/osd/osd_elements.c:206 (`OSD_STICK_OVERLAY_WIDTH`)
const OSD_STICK_OVERLAY_WIDTH: u8 = 7;
/// C: src/main/osd/osd_elements.c:207 (`OSD_STICK_OVERLAY_HEIGHT`)
const OSD_STICK_OVERLAY_HEIGHT: u8 = 5;
/// C: src/main/osd/osd_elements.c:208 (`OSD_STICK_OVERLAY_SPRITE_HEIGHT`)
const OSD_STICK_OVERLAY_SPRITE_HEIGHT: u8 = 3;
/// C: src/main/osd/osd_elements.c:209 (`OSD_STICK_OVERLAY_VERTICAL_POSITIONS`)
const OSD_STICK_OVERLAY_VERTICAL_POSITIONS: u8 =
    OSD_STICK_OVERLAY_HEIGHT * OSD_STICK_OVERLAY_SPRITE_HEIGHT;

/// C: src/main/osd/osd.h:53 (`OSD_CAMERA_FRAME_MIN_WIDTH`, MAX7456)
const OSD_CAMERA_FRAME_MIN_WIDTH: u8 = 2;
/// C: src/main/osd/osd.h:54 (`OSD_CAMERA_FRAME_MAX_WIDTH`)
const OSD_CAMERA_FRAME_MAX_WIDTH: u8 = 30;
/// C: src/main/osd/osd.h:55 (`OSD_CAMERA_FRAME_MIN_HEIGHT`)
const OSD_CAMERA_FRAME_MIN_HEIGHT: u8 = 2;
/// C: src/main/osd/osd.h:56 (`OSD_CAMERA_FRAME_MAX_HEIGHT`)
const OSD_CAMERA_FRAME_MAX_HEIGHT: u8 = 16;

/// Kanäle der Knüppel je Modus, je Zeile links vertikal, links horizontal,
/// rechts vertikal, rechts horizontal. ROLL 0, PITCH 1, YAW 2, THROTTLE 3.
/// C: src/main/osd/osd_elements.c:229 (`radioModes`)
const RADIO_MODES: [[u8; 4]; 4] = [
    [1, 2, 3, 0], // Mode 1: PITCH, YAW, THROTTLE, ROLL
    [3, 2, 1, 0], // Mode 2: THROTTLE, YAW, PITCH, ROLL
    [1, 0, 3, 2], // Mode 3: PITCH, ROLL, THROTTLE, YAW
    [3, 0, 1, 2], // Mode 4: THROTTLE, ROLL, PITCH, YAW
];

/// Phase des Kamerarahmens. C: `static enum {TOP, MIDDLE, BOTTOM} renderPhase`
#[derive(Clone, Copy, PartialEq, Eq)]
enum FramePhase {
    Top,
    Middle,
    Bottom,
}

/// Fortschritt des Kamerarahmens. C: statische Variablen in `osdBackgroundCameraFrame`
struct FrameState {
    phase: FramePhase,
    /// Zeile der Seitenleisten. C: `static uint8_t i = 1` im Mittelteil
    i: u8,
}

/// Fortschritt der Seitenleisten. C: statische Variablen in `osdBackgroundHorizonSidebars`
struct SidebarState {
    /// C: `static bool renderLevel = false`
    render_level: bool,
    /// C: `static int8_t y = -AH_SIDEBAR_HEIGHT_POS`
    y: i8,
}

/// Phase des Knüppelhintergrunds. C: `static enum {VERT, HORZ} renderPhase`
#[derive(Clone, Copy, PartialEq, Eq)]
enum StickPhase {
    Vert,
    Horz,
}

/// Fortschritt des Knüppelhintergrunds; beide Knüppel teilen ihn wie in C.
/// C: statische Variablen in `osdBackgroundStickOverlay`
struct StickState {
    phase: StickPhase,
    /// C: `static uint8_t y = 0` im senkrechten Teil
    y: u8,
}

/// Merkt sich, wie weit jedes Element ist. C: statische Variablen der Zeichenfunktionen
pub struct Overlay {
    frame: FrameState,
    sidebars: SidebarState,
    stick: StickState,
    /// C: `static uint8_t channel = 0` in `osdElementRcChannels`
    rc_channel: u8,
}

impl Overlay {
    pub fn new() -> Self {
        Self {
            frame: FrameState {
                phase: FramePhase::Top,
                i: 1,
            },
            sidebars: SidebarState {
                render_level: false,
                y: -AH_SIDEBAR_HEIGHT_POS,
            },
            stick: StickState {
                phase: StickPhase::Vert,
                y: 0,
            },
            rc_channel: 0,
        }
    }

    /// Vordergrund: `STICK_OVERLAY_LEFT`, `STICK_OVERLAY_RIGHT`, `RC_CHANNELS`.
    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    /// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
    pub fn draw(&mut self, e: &mut Element, input: &Input) {
        match e.item {
            item::STICK_OVERLAY_LEFT | item::STICK_OVERLAY_RIGHT => stick_overlay(e, input),
            item::RC_CHANNELS => rc_channels(e, input, &mut self.rc_channel),
            _ => {}
        }
    }

    /// Hintergrund: `CAMERA_FRAME`, `HORIZON_SIDEBARS`, `STICK_OVERLAY_LEFT`,
    /// `STICK_OVERLAY_RIGHT`. Zeichnet das Element `e.item`; andere Nummern
    /// bleiben unverändert.
    /// C: src/main/osd/osd_elements.c:2401 (`osdElementBackgroundFunction`)
    pub fn background(&mut self, e: &mut Element, input: &Input) {
        match e.item {
            item::CAMERA_FRAME => camera_frame(e, input, &mut self.frame),
            item::HORIZON_SIDEBARS => horizon_sidebars(e, &mut self.sidebars),
            item::STICK_OVERLAY_LEFT | item::STICK_OVERLAY_RIGHT => {
                stick_overlay_background(e, &mut self.stick)
            }
            _ => {}
        }
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self::new()
    }
}

/// C: src/main/osd/osd_elements.c:943 (`osdBackgroundCameraFrame`)
fn camera_frame(e: &mut Element, input: &Input, state: &mut FrameState) {
    let xpos = e.x;
    let ypos = e.y;
    let width = input
        .cfg
        .camera_frame_width
        .clamp(OSD_CAMERA_FRAME_MIN_WIDTH, OSD_CAMERA_FRAME_MAX_WIDTH);
    let height = input
        .cfg
        .camera_frame_height
        .clamp(OSD_CAMERA_FRAME_MIN_HEIGHT, OSD_CAMERA_FRAME_MAX_HEIGHT);

    if state.phase != FramePhase::Bottom {
        // Rendering not yet complete
        e.rendered = false;
    }

    if state.phase == FramePhase::Middle {
        let i = state.i;
        e.cells[0] = Some(Cell {
            x: xpos,
            y: ypos.wrapping_add(i),
            c: symbol::STICK_OVERLAY_VERTICAL,
        });
        e.cells[1] = Some(Cell {
            x: xpos.wrapping_add(width).wrapping_sub(1),
            y: ypos.wrapping_add(i),
            c: symbol::STICK_OVERLAY_VERTICAL,
        });

        e.draw = false; // element already drawn

        state.i = i.wrapping_add(1);
        // C: `if (++i == height)`. Wird die Höhe mitten im Bild kleiner, zählt C
        // bis 255 weiter; Rust beendet die Phase schon bei `>=` (Vorgabe T-1338).
        if state.i >= height {
            state.i = 1;
            state.phase = FramePhase::Bottom;
        }
    } else {
        e.text.push(symbol::STICK_OVERLAY_CENTER);
        for _ in 1..(width - 1) {
            e.text.push(symbol::STICK_OVERLAY_HORIZONTAL);
        }
        e.text.push(symbol::STICK_OVERLAY_CENTER);

        if state.phase == FramePhase::Top {
            state.phase = FramePhase::Middle;
        } else {
            e.dy = height.wrapping_sub(1);
            state.phase = FramePhase::Top;
        }
    }
}

/// C: src/main/osd/osd_elements.c:1503 (`osdBackgroundHorizonSidebars`)
fn horizon_sidebars(e: &mut Element, state: &mut SidebarState) {
    // Draw AH sides
    let hudwidth = AH_SIDEBAR_WIDTH_POS;
    let hudheight = AH_SIDEBAR_HEIGHT_POS;

    if state.render_level {
        // AH level indicators
        e.cells[0] = Some(Cell {
            x: e.x.wrapping_sub(hudwidth as u8).wrapping_add(1),
            y: e.y,
            c: symbol::AH_LEFT,
        });
        e.cells[1] = Some(Cell {
            x: e.x.wrapping_add(hudwidth as u8).wrapping_sub(1),
            y: e.y,
            c: symbol::AH_RIGHT,
        });
        state.render_level = false;
    } else {
        let y = state.y as u8;
        e.cells[0] = Some(Cell {
            x: e.x.wrapping_sub(hudwidth as u8),
            y: e.y.wrapping_add(y),
            c: symbol::AH_DECORATION,
        });
        e.cells[1] = Some(Cell {
            x: e.x.wrapping_add(hudwidth as u8),
            y: e.y.wrapping_add(y),
            c: symbol::AH_DECORATION,
        });

        if state.y == hudheight {
            // Rendering is complete, so prepare to start again
            state.y = -hudheight;
            // On next pass render the level markers
            state.render_level = true;
        } else {
            state.y = state.y.wrapping_add(1);
        }
        // Rendering not yet complete
        e.rendered = false;
    }

    e.draw = false; // element already drawn
}

/// C: src/main/osd/osd_elements.c:1911 (`osdBackgroundStickOverlay`)
/// Beide Knüppel rufen in C dieselbe Funktion mit denselben statischen
/// Variablen auf; daher ein gemeinsamer Zustand.
fn stick_overlay_background(e: &mut Element, state: &mut StickState) {
    if state.phase == StickPhase::Vert {
        let y = state.y;
        e.text
            .print("%c", &[Arg::C(symbol::STICK_OVERLAY_VERTICAL)]);
        e.dx = (OSD_STICK_OVERLAY_WIDTH - 1) / 2;
        e.dy = y;

        state.y = y.wrapping_add(1);

        if state.y == (OSD_STICK_OVERLAY_HEIGHT - 1) / 2 {
            // Skip over horizontal
            state.y = state.y.wrapping_add(1);
        }

        if state.y == OSD_STICK_OVERLAY_HEIGHT {
            state.y = 0;
            state.phase = StickPhase::Horz;
        }

        e.rendered = false;
    } else {
        for i in 0..OSD_STICK_OVERLAY_WIDTH {
            e.text.push(if i == (OSD_STICK_OVERLAY_WIDTH - 1) / 2 {
                symbol::STICK_OVERLAY_CENTER
            } else {
                symbol::STICK_OVERLAY_HORIZONTAL
            });
        }

        e.dy = (OSD_STICK_OVERLAY_HEIGHT - 1) / 2;

        state.phase = StickPhase::Vert;
    }
}

/// C: src/main/osd/osd_elements.c:1947 (`stickOverlayPosition`)
fn stick_overlay_position(input: &Input, channel: u8, positions: u8) -> u8 {
    // C: `constrainf(rcGetChannel(channel), NORMALISED_RANGE_MIN, NORMALISED_RANGE_MAX)`
    let x = input.channel(channel).clamp(-1.0, 1.0);
    let scaled = scale_rangef(x, -1.0, 1.0, 0.0, f32::from(positions));
    // C: `MIN((int)scaleRangef(...), positions - 1)`; `(int)` schneidet nach Null ab.
    (scaled as i32).min(i32::from(positions) - 1) as u8
}

/// C: src/main/osd/osd_elements.c:1952 (`osdElementStickOverlay`)
fn stick_overlay(e: &mut Element, input: &Input) {
    // Now draw the cursor
    let raw_mode = input.cfg.overlay_radio_mode;
    // Ausserhalb 1 bis 4 gilt Modus 2; C liest dort ausserhalb der Tabelle.
    let mode = if (1..=4).contains(&raw_mode) {
        raw_mode
    } else {
        2
    };
    let row = RADIO_MODES
        .get(usize::from(mode - 1))
        .copied()
        .unwrap_or(RADIO_MODES[1]);
    let (vertical_channel, horizontal_channel) = if e.item == item::STICK_OVERLAY_LEFT {
        (row[0], row[1])
    } else {
        (row[2], row[3])
    };

    let cursor_x = stick_overlay_position(input, horizontal_channel, OSD_STICK_OVERLAY_WIDTH);
    let cursor_y = (OSD_STICK_OVERLAY_VERTICAL_POSITIONS - 1).wrapping_sub(stick_overlay_position(
        input,
        vertical_channel,
        OSD_STICK_OVERLAY_VERTICAL_POSITIONS,
    ));

    let cursor = symbol::STICK_OVERLAY_SPRITE_HIGH + (cursor_y % OSD_STICK_OVERLAY_SPRITE_HEIGHT);

    e.text.print("%c", &[Arg::C(cursor)]);
    e.dx = cursor_x;
    e.dy = cursor_y / OSD_STICK_OVERLAY_SPRITE_HEIGHT;
}

/// C: src/main/osd/osd_elements.c:1821 (`osdElementRcChannels`)
fn rc_channels(e: &mut Element, input: &Input, channel: &mut u8) {
    let current = *channel;
    // C: `osdConfig()->rcChannels[channel]`, -1 bedeutet kein Kanal.
    let rc = input
        .cfg
        .rcChannels
        .get(usize::from(current))
        .copied()
        .unwrap_or(-1);
    if rc >= 0 {
        // C: `int data = rcGetChannel(...) * 1000` — Kommazahl, danach `int`
        // (Abschneiden nach Null).
        let data = (input.channel(rc as u8) * 1000.0) as i32;
        // Opt for the simplest formatting for now.
        // Decimal notation can be added when tfp_sprintf supports float among fancy options.
        e.text.print("%5d", &[Arg::I(data)]);
        e.dy = current;
    }

    *channel = current.wrapping_add(1);
    if *channel == OSD_RCCHANNELS_COUNT {
        *channel = 0;
    } else {
        e.rendered = false;
    }
}
