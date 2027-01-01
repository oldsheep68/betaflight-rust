// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c und src/main/osd/osd.c
//! Seite mit den Grenzwerten vor dem Start und die Lage der Elemente auf dem Bildschirm.
//!
//! [`Prearm`] zeichnet die Seite zeilenweise wie `osdDrawSpec`, [`fit`] rückt die
//! Elementlagen wie `osdInit` auf die Grösse des Bildschirms zurecht. Beiden
//! gemeinsam sind die Bitfelder der Lage aus `osd.h`.

use super::{format, item, severity, symbol, Input, Screen, Text};
use bf_common::printf::Arg;

/// C: src/main/osd/osd.h:67 (`OSD_PROFILE_BITS_POS`)
const OSD_PROFILE_BITS_POS: u16 = 11;
/// C: src/main/osd/osd.h:68 (`OSD_PROFILE_MASK`, `OSD_PROFILE_COUNT` ist 3)
const OSD_PROFILE_MASK: u16 = 0x7 << OSD_PROFILE_BITS_POS;
/// C: src/main/osd/osd.h:84 (`OSD_POSITION_BITS`)
const OSD_POSITION_BITS: u16 = 5;
/// C: src/main/osd/osd.h:85 (`OSD_POSITION_BIT_XHD`)
const OSD_POSITION_BIT_XHD: u16 = 10;
/// C: src/main/osd/osd.h:87 (`OSD_POSITION_XY_MASK`)
const OSD_POSITION_XY_MASK: u16 = (1 << OSD_POSITION_BITS) - 1;
/// C: src/main/osd/osd.h:88 (`OSD_TYPE_MASK`)
const OSD_TYPE_MASK: u16 = 0xC000;

/// Grenzwerte aus Mischer, Motor-, Raten- und PID-Einstellungen
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// `rpm_limit` eingeschaltet und bidirektionales DShot
    pub rpm_active: bool,
    pub rpm: u16,
    pub rpm_pid: [u16; 3],
    pub kv: u16,
    pub poles: u8,
    /// 0 OFF, 1 SCALE, 2 CLIP
    pub throttle_kind: u8,
    pub throttle_percent: u8,
    pub motor_percent: u8,
}

/// C: OSD_X (src/main/osd/osd.h:91)
fn osd_x(pos: u16) -> u8 {
    ((pos & OSD_POSITION_XY_MASK)
        | ((pos & (1 << OSD_POSITION_BIT_XHD)) >> (OSD_POSITION_BIT_XHD - OSD_POSITION_BITS)))
        as u8
}

/// C: OSD_Y (src/main/osd/osd.h:92)
fn osd_y(pos: u16) -> u8 {
    ((pos >> OSD_POSITION_BITS) & OSD_POSITION_XY_MASK) as u8
}

/// C: OSD_POS (src/main/osd/osd.h:89)
fn osd_pos(x: u8, y: u8) -> u16 {
    (u16::from(x) & OSD_POSITION_XY_MASK)
        | ((u16::from(x) << (OSD_POSITION_BIT_XHD - OSD_POSITION_BITS))
            & (1 << OSD_POSITION_BIT_XHD))
        | ((u16::from(y) & OSD_POSITION_XY_MASK) << OSD_POSITION_BITS)
}

/// Schiebt Elemente ausserhalb des Bildschirms an den Rand; Darstellung und Profile bleiben.
/// `true`: etwas geändert. C: osdInit (src/main/osd/osd.c:572)
pub fn fit(positions: &mut [u16; item::COUNT], cols: u8, rows: u8) -> bool {
    // C: `if (osdDisplayPort->cols && osdDisplayPort->rows)`
    if cols == 0 || rows == 0 {
        return false;
    }
    let mut changed = false;
    for slot in positions.iter_mut() {
        let pos = *slot;
        let mut x = osd_x(pos);
        let mut y = osd_y(pos);
        // C: `itemPos & (OSD_PROFILE_MASK | OSD_TYPE_MASK)`
        let profile_type = pos & (OSD_PROFILE_MASK | OSD_TYPE_MASK);
        let mut reset = false;
        if x >= cols {
            x = cols - 1;
            reset = true;
        }
        if y >= rows {
            y = rows - 1;
            reset = true;
        }
        if reset {
            *slot = profile_type | osd_pos(x, y);
            changed = true;
        }
    }
    changed
}

/// Schritt der Seite. C: `specState` in `osdDrawSpec` (src/main/osd/osd_elements.c:2663)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Rpm,
    Poles,
    Mixer,
    Thr,
    Motor,
    Bat,
    Ver,
}

/// Zustand der Seite vor dem Start. C: die statischen Variablen von `osdDrawSpec`
/// (src/main/osd/osd_elements.c:2662)
#[derive(Default)]
pub struct Prearm {
    /// C: `specState`
    step: Step,
    /// C: `currentRow`
    current_row: i32,
}

/// Schreibt eine Zeile mittig auf den Bildschirm.
/// C: `displayWrite(osdDisplayPort, midCol - (len / 2), currentRow++, DISPLAYPORT_SEVERITY_NORMAL, buff)`
/// (src/main/osd/osd_elements.c:2686); C rechnet in `int` und weist einem `uint8_t` zu,
/// darum laufen negative Spalten und Zeilen über.
fn write_line(screen: &mut dyn Screen, mid_col: u8, row: i32, text: &[u8]) {
    let len = text.len() as i32;
    let x = (i32::from(mid_col) - len / 2) as u8;
    screen.write(x, row as u8, severity::NORMAL, text);
}

impl Prearm {
    /// Schreibt eine Zeile; `true`: Die Seite ist fertig. C: osdDrawSpec
    /// (src/main/osd/osd_elements.c:2662). `USE_RPM_LIMIT` ist im Vergleichsbau
    /// eingeschaltet, darum gibt es die Zeilen RPM, POLES und MIXER.
    pub fn draw(
        &mut self,
        screen: &mut dyn Screen,
        size: (u8, u8),
        input: &Input,
        limits: &Limits,
        version: &str,
    ) -> bool {
        let mid_row = size.1 / 2;
        let mid_col = size.0 / 2;
        let mut text = Text::new();

        match self.step {
            Step::Rpm => {
                self.current_row = i32::from(mid_row) - 3;
                if limits.rpm_active {
                    text.print("RPM LIMIT ON  %d", &[Arg::I(i32::from(limits.rpm))]);
                } else {
                    text.print("%s", &[Arg::S("RPM LIMIT OFF")]);
                }
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = if limits.rpm_active {
                    Step::Poles
                } else {
                    Step::Thr
                };
            }
            Step::Poles => {
                text.print(
                    "KV %d   POLES %d",
                    &[
                        Arg::I(i32::from(limits.kv)),
                        Arg::I(i32::from(limits.poles)),
                    ],
                );
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = Step::Mixer;
            }
            Step::Mixer => {
                text.print(
                    "%d  %d  %d",
                    &[
                        Arg::I(i32::from(limits.rpm_pid[0])),
                        Arg::I(i32::from(limits.rpm_pid[1])),
                        Arg::I(i32::from(limits.rpm_pid[2])),
                    ],
                );
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = Step::Thr;
            }
            Step::Thr => {
                // C liest `lookupTableThrottleLimitType[type]` auch ausserhalb der
                // Tabelle; unbekannte Werte gelten hier wie 0 (OFF).
                let kind = match limits.throttle_kind {
                    1 => "SCALE",
                    2 => "CLIP",
                    _ => "OFF",
                };
                text.print("THR LIMIT %s", &[Arg::S(kind)]);
                if matches!(limits.throttle_kind, 1 | 2) {
                    // C: `tfp_sprintf(buff, "%s %d", buff, …)` hängt an den ganzen
                    // bisherigen Text an; `len` ist die Länge des ganzen Textes.
                    text.print(" %d", &[Arg::I(i32::from(limits.throttle_percent))]);
                }
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = Step::Motor;
            }
            Step::Motor => {
                text.print("MOTOR LIMIT %d", &[Arg::I(i32::from(limits.motor_percent))]);
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = Step::Bat;
            }
            Step::Bat => {
                let cell_voltage = i32::from(input.data.battery.average_cell_voltage());
                let lead = format::battery_symbol(input, cell_voltage);
                let voltage = f32::from(input.data.battery.voltage) / 100.0;
                format::float(&mut text, lead, voltage, "", 2, true, symbol::VOLT);
                write_line(screen, mid_col, self.current_row, text.as_bytes());
                self.current_row += 1;
                self.step = Step::Ver;
            }
            Step::Ver => {
                // C schreibt `FC_VERSION_STRING` direkt, nicht über den Elementpuffer
                let bytes = version.as_bytes();
                let len = bytes.iter().take_while(|c| **c != 0).count();
                write_line(
                    screen,
                    mid_col,
                    self.current_row,
                    bytes.get(..len).unwrap_or(&[]),
                );
                self.current_row += 1;
                self.step = Step::Rpm;
                return true;
            }
        }
        false
    }
}
