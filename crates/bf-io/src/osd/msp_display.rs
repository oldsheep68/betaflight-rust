// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/displayport_msp.c

//! Bildschirm einer digitalen Brille, die über MSP angebunden ist.
//!
//! Entfallene Zweige (Vorgabe): die Anpassung des Videosystems in
//! `displayPortMspInit` (`USE_OSD_SD` und `USE_OSD_HD` sind beide eingebaut),
//! die Schriftzeichenübertragung (`USE_MSP_DISPLAYPORT_FONT` ist nicht
//! definiert, damit auch `checkReady`), `txBytesFree`, CMS und die Port-Wahl;
//! der Aufrufer reicht den Port durch. Jede Meldung geht als MSP V1 mit
//! Befehl `MSP_DISPLAYPORT` und Richtung `>` hinaus, wie `mspSerialPush`
//! mit `MSP_DIRECTION_REPLY` sie kodiert.

use bf_config::gen_pg::{DisplayPortProfileMsp, OsdConfig, VcdProfile};
use bf_hal_api::serial::Serial;
use bf_msp::encoder::{encode, MspResult};
use bf_msp::parser::Version;

use super::{Display, Screen};

/// C: `MSP_DISPLAYPORT` (src/main/msp/msp_protocol.h:228)
const MSP_DISPLAYPORT: u16 = 182;

/// C: `displayportMspCommand_e` (src/main/io/displayport_msp.h:31)
const MSP_DP_HEARTBEAT: u8 = 0;
const MSP_DP_RELEASE: u8 = 1;
const MSP_DP_CLEAR_SCREEN: u8 = 2;
const MSP_DP_WRITE_STRING: u8 = 3;
const MSP_DP_DRAW_SCREEN: u8 = 4;
const MSP_DP_SYS: u8 = 6;

/// C: `DISPLAYPORT_MSP_ATTR_BLINK` und `DISPLAYPORT_MSP_ATTR_FONT`
/// (src/main/io/displayport_msp.h:46-47)
const DISPLAYPORT_MSP_ATTR_BLINK: u8 = 1 << 6;
const DISPLAYPORT_MSP_ATTR_FONT: u8 = (1 << 0) | (1 << 1);

/// C: `DISPLAYPORT_BLINK` (src/main/drivers/display.h:52)
const DISPLAYPORT_BLINK: u8 = 0x80;

/// C: `MSP_OSD_MAX_STRING_LENGTH` (src/main/io/displayport_msp.c:102)
const MAX_STRING_LENGTH: usize = 30;

/// C: `VIDEO_LINES_PAL`, `VIDEO_LINES_NTSC`, `VIDEO_COLUMNS_SD`
/// (src/main/drivers/display.h:28-30); `OSD_FB_ENABLE_SMALLFONT` ist nicht gesetzt.
const VIDEO_LINES_PAL: u8 = 16;
const VIDEO_LINES_NTSC: u8 = 13;
const VIDEO_COLUMNS_SD: u8 = 30;

/// C: `videoSystem_e` (src/main/drivers/osd.h:42)
const VIDEO_SYSTEM_PAL: u8 = 1;
const VIDEO_SYSTEM_HD: u8 = 3;

/// Zeilen und Spalten nach dem Videosystem. C: `displayPortMspInit`
/// (src/main/io/displayport_msp.c:241)
///
/// Bei HD kommen beide Werte aus der OSD-Konfiguration, sonst sind es die
/// Zeilen des Videosystems und die SD-Spalten, jeweils plus die Anpassung aus
/// dem Profil. C rechnet in `uint8_t`, negative Anpassungen laufen über.
pub fn canvas(vcd: &VcdProfile, osd: &OsdConfig, profile: &DisplayPortProfileMsp) -> (u8, u8) {
    if vcd.video_system == VIDEO_SYSTEM_HD {
        (osd.canvas_cols, osd.canvas_rows)
    } else {
        let display_rows = if vcd.video_system == VIDEO_SYSTEM_PAL {
            VIDEO_LINES_PAL
        } else {
            VIDEO_LINES_NTSC
        };
        (
            VIDEO_COLUMNS_SD.wrapping_add(profile.colAdjust as u8),
            display_rows.wrapping_add(profile.rowAdjust as u8),
        )
    }
}

/// Was über einen Aufruf hinaus bleibt. C: `mspDisplayPort` ohne die
/// CMS-Felder (src/main/io/displayport_msp.c:44)
#[derive(Clone, Copy, Debug, Default)]
pub struct MspDisplayState {
    pub cols: u8,
    pub rows: u8,
    /// C: `grabCount`
    pub grab_count: i8,
    /// C: `useDeviceBlink`
    pub device_blink: bool,
}

/// Bildschirm während eines Durchlaufs. C: `displayPort_t` mit der
/// MSP-Tabelle (src/main/io/displayport_msp.c:216)
pub struct MspDisplay<'a> {
    state: &'a mut MspDisplayState,
    /// C: `displayPortProfileMsp()`
    profile: &'a DisplayPortProfileMsp,
    /// C: `displayPortSerial`, der Aufrufer reicht den offenen Port durch
    port: &'a mut dyn Serial,
}

impl<'a> MspDisplay<'a> {
    pub fn new(
        state: &'a mut MspDisplayState,
        profile: &'a DisplayPortProfileMsp,
        port: &'a mut dyn Serial,
    ) -> Self {
        Self {
            state,
            profile,
            port,
        }
    }

    /// Eine Meldung hinaus: Kopf, Daten, Schluss. C: `output`
    /// (src/main/io/displayport_msp.c:57), das `mspSerialPush` mit
    /// `MSP_DIRECTION_REPLY` und `MSP_V1` aufruft
    /// (src/main/msp/msp_serial.c:718); `result` 0 ergibt die Richtung `>`,
    /// `flags` ist 0.
    fn output(&mut self, payload: &[u8]) {
        let frame = encode(
            Version::V1,
            MSP_DISPLAYPORT,
            0,
            MspResult::NoReply,
            false,
            payload,
        );
        self.port.write_all(frame.header());
        self.port.write_all(payload);
        self.port.write_all(frame.trailer());
    }

    /// C: `heartbeat` (src/main/io/displayport_msp.c:65)
    fn send_heartbeat(&mut self) {
        // heartbeat is used to:
        // a) ensure display is not released by MW OSD software
        // b) prevent OSD Slave boards from displaying a 'disconnected' status.
        self.output(&[MSP_DP_HEARTBEAT]);
    }

    /// Grösse, Blinken und die Meldungen beim Start. C: `displayPortMspInit`
    /// mit `displayInit` (src/main/io/displayport_msp.c:233,
    /// src/main/drivers/display.c:247)
    pub fn init(&mut self, vcd: &VcdProfile, osd: &OsdConfig) {
        // C: displayInit setzt grabCount auf 0 und ruft displayClearScreen
        // (DISPLAY_CLEAR_WAIT) auf; begin/commitTransaction fehlen in der
        // MSP-Tabelle und tun nichts.
        self.state.grab_count = 0;
        self.clear(true);
        // C: nur einschalten, nie zurücknehmen (src/main/io/displayport_msp.c:238)
        if self.profile.useDeviceBlink != 0 {
            self.state.device_blink = true;
        }
        let (cols, rows) = canvas(vcd, osd, self.profile);
        self.state.cols = cols;
        self.state.rows = rows;
        // C: redraw(&mspDisplayPort) am Ende von displayPortMspInit
        self.redraw();
    }

    /// C: `displayGrab` (src/main/drivers/display.c:63)
    pub fn grab(&mut self) {
        // C: vTable->grab ist heartbeat, danach clearScreen (DISPLAY_CLEAR_WAIT)
        self.send_heartbeat();
        self.clear(true);
        self.state.grab_count = self.state.grab_count.wrapping_add(1);
    }

    /// C: `displayRelease` (src/main/drivers/display.c:70)
    pub fn release(&mut self) {
        self.output(&[MSP_DP_RELEASE]);
        self.state.grab_count = self.state.grab_count.wrapping_sub(1);
    }

    /// C: `displayReleaseAll` (src/main/drivers/display.c:76)
    pub fn release_all(&mut self) {
        self.output(&[MSP_DP_RELEASE]);
        self.state.grab_count = 0;
    }
}

impl Screen for MspDisplay<'_> {
    /// C: `displayWrite` mit `writeString` (src/main/drivers/display.c:110,
    /// src/main/io/displayport_msp.c:101)
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        // C: strlen endet bei der ersten 0; leerer Text sendet nichts.
        let len = text
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(text.len())
            .min(MAX_STRING_LENGTH);
        if len == 0 {
            // No point sending a message to do nothing
            return;
        }
        let mut buf = [0u8; 4 + MAX_STRING_LENGTH];
        buf[0] = MSP_DP_WRITE_STRING;
        buf[1] = y;
        buf[2] = x;
        // C: fontSelection[attr & (DISPLAYPORT_SEVERITY_COUNT - 1)] & DISPLAYPORT_MSP_ATTR_FONT
        buf[3] = self
            .profile
            .fontSelection
            .get(usize::from(attr & 3))
            .copied()
            .unwrap_or(0)
            & DISPLAYPORT_MSP_ATTR_FONT;
        if attr & DISPLAYPORT_BLINK != 0 {
            buf[3] |= DISPLAYPORT_MSP_ATTR_BLINK;
        }
        buf[4..4 + len].copy_from_slice(&text[..len]);
        self.output(&buf[..4 + len]);
    }

    /// C: `displaySys` mit `writeSys` (src/main/drivers/display.c:96,
    /// src/main/io/displayport_msp.c:126)
    fn system(&mut self, x: u8, y: u8, system: u8) {
        self.output(&[MSP_DP_SYS, y, x, system]);
    }

    /// C: `useDeviceBlink` aus `displayPortMspInit`
    /// (src/main/io/displayport_msp.c:238)
    fn device_blink(&self) -> bool {
        self.state.device_blink
    }
}

impl Display for MspDisplay<'_> {
    /// C: `rows` und `cols` aus `displayPortMspInit`
    fn size(&self) -> (u8, u8) {
        (self.state.cols, self.state.rows)
    }

    /// C: `displayClearScreen` mit `clearScreen`
    /// (src/main/drivers/display.c:36, src/main/io/displayport_msp.c:80);
    /// `options` wertet die MSP-Tabelle nicht aus.
    fn clear(&mut self, _wait: bool) {
        self.output(&[MSP_DP_CLEAR_SCREEN]);
    }

    /// C: `displayBeginTransaction`; die MSP-Tabelle hat kein
    /// `beginTransaction` (src/main/drivers/display.c:207)
    fn begin(&mut self) {}

    /// C: `displayCommitTransaction`; die MSP-Tabelle hat kein
    /// `commitTransaction` (src/main/drivers/display.c:214)
    fn commit(&mut self) {}

    /// C: `displayRedraw` mit `redraw`, das `drawScreen` aufruft
    /// (src/main/drivers/display.c:131, src/main/io/displayport_msp.c:95)
    fn redraw(&mut self) {
        self.output(&[MSP_DP_DRAW_SCREEN]);
    }

    /// C: `displayDrawScreen` mit `drawScreen`
    /// (src/main/drivers/display.c:41, src/main/io/displayport_msp.c:88)
    fn draw(&mut self) -> bool {
        self.output(&[MSP_DP_DRAW_SCREEN]);
        false
    }

    /// C: `displayIsTransferInProgress` mit `isTransferInProgress`
    /// (src/main/io/displayport_msp.c:116)
    fn busy(&self) -> bool {
        false
    }

    /// C: `displayCheckReady`; ohne `USE_MSP_DISPLAYPORT_FONT` fehlt
    /// `checkReady` in der Tabelle und C meldet bereit
    /// (src/main/drivers/display.c:200)
    fn ready(&mut self) -> bool {
        true
    }

    /// C: `displayHeartbeat` mit `heartbeat`
    /// (src/main/drivers/display.c:126, src/main/io/displayport_msp.c:65)
    fn heartbeat(&mut self) -> bool {
        self.send_heartbeat();
        false
    }

    /// C: `displayIsGrabbed` (src/main/drivers/display.c:82)
    fn grabbed(&self) -> bool {
        self.state.grab_count > 0
    }
}
