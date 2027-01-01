// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/displayport_max7456.c

//! Der OSD-Baustein MAX7456 oder AT7456E als Bildschirm. Ohne DMA: Jeder Schritt sendet höchstens wenige Zeichen.

use bf_config::gen_pg::{DisplayPortProfileMax7456, Max7456Config, OsdConfig, VcdProfile};
use bf_config::pg::Config;
use bf_drivers::max7456::{Config as ChipConfig, Max7456, VideoSystem};
use bf_flight::shared::feature;
use bf_hal_api::spi::SpiDevice;
use bf_io::osd::{Display, Screen};

/// C: `videoSystem_e`
const VIDEO_SYSTEM_PAL: u8 = 1;
const VIDEO_SYSTEM_NTSC: u8 = 2;
const VIDEO_SYSTEM_HD: u8 = 3;
/// C: `osdDisplayPortDevice_e` (osd.h:350)
const DEVICE_AUTO: u8 = 1;
const DEVICE_MAX7456: u8 = 2;

/// Die Einstellungen verlangen den Baustein. C: src/main/fc/init.c:951
pub fn wanted(cfg: &Config) -> bool {
    crate::flight::runtime_features(cfg) & feature::OSD != 0
        && cfg.get::<VcdProfile>().video_system != VIDEO_SYSTEM_HD
        && matches!(
            cfg.get::<OsdConfig>().displayPortDevice,
            DEVICE_AUTO | DEVICE_MAX7456
        )
}

pub struct OsdScreen<B> {
    chip: Max7456,
    bus: B,
    size: (u8, u8),
    invert: bool,
    black: u8,
    white: u8,
}

impl<B: SpiDevice> OsdScreen<B> {
    /// `None`: Der Baustein antwortet nicht. Braucht gut 50 ms.
    ///
    /// C: `max7456DisplayPortInit`
    pub fn detect(mut bus: B, cfg: &Config) -> Option<Self> {
        let vcd = cfg.get::<VcdProfile>();
        let profile = cfg.get::<DisplayPortProfileMax7456>();
        let chip = Max7456::init(
            &mut bus,
            &ChipConfig {
                clock: cfg.get::<Max7456Config>().clockConfig,
                video: match vcd.video_system {
                    VIDEO_SYSTEM_PAL => VideoSystem::Pal,
                    VIDEO_SYSTEM_NTSC => VideoSystem::Ntsc,
                    _ => VideoSystem::Auto,
                },
                h_offset: vcd.h_offset,
                v_offset: vcd.v_offset,
            },
        )?;
        // Mit AUTO steht hier wie in C noch NTSC; die Fläche bleibt danach gleich.
        let rows = match vcd.video_system {
            VIDEO_SYSTEM_PAL => 16,
            VIDEO_SYSTEM_NTSC => 13,
            _ => chip.rows(),
        };
        Some(Self {
            chip,
            bus,
            size: (
                30u8.wrapping_add_signed(profile.colAdjust),
                rows.wrapping_add_signed(profile.rowAdjust),
            ),
            invert: profile.invert != 0,
            black: profile.blackBrightness,
            white: profile.whiteBrightness,
        })
    }
}

impl<B: SpiDevice> Screen for OsdScreen<B> {
    fn write(&mut self, x: u8, y: u8, _attr: u8, text: &[u8]) {
        self.chip.write(x, y, text);
    }
    fn system(&mut self, _x: u8, _y: u8, _system: u8) {}
    fn device_blink(&self) -> bool {
        false
    }
}

impl<B: SpiDevice> Display for OsdScreen<B> {
    fn size(&self) -> (u8, u8) {
        self.size
    }
    fn clear(&mut self, _wait: bool) {
        self.chip.invert(&mut self.bus, self.invert);
        self.chip.brightness(&mut self.bus, self.black, self.white);
        self.chip.clear();
    }
    fn begin(&mut self) {}
    fn commit(&mut self) {}
    /// Dauert einige Millisekunden. Läuft nur einmal beim Start, da ist noch nichts scharf.
    fn redraw(&mut self) {
        self.chip.refresh_all(&mut self.bus);
    }
    fn draw(&mut self) -> bool {
        self.chip.draw_screen(&mut self.bus)
    }
    /// Ohne DMA ist jede Übertragung beim Rücksprung fertig.
    fn busy(&self) -> bool {
        false
    }
    fn ready(&mut self) -> bool {
        true
    }
    fn heartbeat(&mut self) -> bool {
        self.chip.reinit_if_required(&mut self.bus, false)
    }
    /// Das Menü ist noch nicht angeschlossen.
    fn grabbed(&self) -> bool {
        false
    }
}
