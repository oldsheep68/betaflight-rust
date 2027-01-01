// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/spektrum_vtx_control.c

//! Steuerwort eines Spektrum-Senders für den Videosender: Band, Kanal, Leistung und Pit-Modus.
//!
//! Entfallene Zweige (Vorgabe): `USE_VTX_COMMON_FREQ_API` ist im Original auskommentiert,
//! `USE_SPEKTRUM_REGION_CODES` und `DEBUG_SET` sind nicht definiert; das Region-Bit
//! bleibt daher wie in C ohne Wirkung.

use bf_config::gen_pg::VtxSettingsConfig;

use super::table::VtxTable;
use super::VtxDevice;

/// C: `SPEKTRUM_VTX_CONTROL_FRAME_MASK` (src/main/io/spektrum_vtx_control.h:22)
const FRAME_MASK: u32 = 0xf000_f000;
/// C: `SPEKTRUM_VTX_CONTROL_FRAME` (src/main/io/spektrum_vtx_control.h:23)
const FRAME: u32 = 0xe000_e000;
/// C: `SPEKTRUM_VTX_BAND_MASK` (src/main/io/spektrum_vtx_control.h:29)
const BAND_MASK: u32 = 0x00e0_0000;
/// C: `SPEKTRUM_VTX_BAND_SHIFT` (src/main/io/spektrum_vtx_control.h:35)
const BAND_SHIFT: u32 = 21;
/// C: `SPEKTRUM_VTX_CHANNEL_MASK` (src/main/io/spektrum_vtx_control.h:30)
const CHANNEL_MASK: u32 = 0x000f_0000;
/// C: `SPEKTRUM_VTX_CHANNEL_SHIFT` (src/main/io/spektrum_vtx_control.h:36)
const CHANNEL_SHIFT: u32 = 16;
/// C: `SPEKTRUM_VTX_PIT_MODE_MASK` (src/main/io/spektrum_vtx_control.h:31)
const PIT_MODE_MASK: u32 = 0x0000_0010;
/// C: `SPEKTRUM_VTX_PIT_MODE_SHIFT` (src/main/io/spektrum_vtx_control.h:37)
const PIT_MODE_SHIFT: u32 = 4;
/// C: `SPEKTRUM_VTX_POWER_MASK` (src/main/io/spektrum_vtx_control.h:33), Schiebeweite 0
const POWER_MASK: u32 = 0x0000_0007;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const STATUS_PIT_MODE: u32 = 1 << 0;

/// C: `VTXDEV_RTC6705` (src/main/drivers/vtx_common.h:52)
const VTXDEV_RTC6705: u8 = 1;
/// C: `VTXDEV_SMARTAUDIO` (src/main/drivers/vtx_common.h:54)
const VTXDEV_SMARTAUDIO: u8 = 3;
/// C: `VTXDEV_TRAMP` (src/main/drivers/vtx_common.h:55)
const VTXDEV_TRAMP: u8 = 4;

/// C: `spek2commonBand` (src/main/io/spektrum_vtx_control.c:49-55): Spektrum-Band
/// 0 bis 4 auf die internen Bänder FS, RACE, E, B, A (src/main/drivers/vtx_common.h:61-66)
const SPEK2COMMON_BAND: [u8; 5] = [4, 5, 3, 2, 1];

/// C: `vtxRTC6705Pi` (src/main/io/spektrum_vtx_control.c:77-88)
const RTC6705_POWER: [u8; 8] = [1, 1, 1, 1, 2, 2, 2, 2];
/// C: `vtxSaPi` (src/main/io/spektrum_vtx_control.c:91-101)
const SMARTAUDIO_POWER: [u8; 8] = [1, 1, 1, 1, 2, 3, 4, 2];
/// C: `vtxTrampPi` (src/main/io/spektrum_vtx_control.c:62-75)
const TRAMP_POWER: [u8; 8] = [1, 1, 1, 2, 3, 4, 5, 3];

/// Zustand der Spektrum-Videosender-Steuerung. C: die `static`-Variable
/// `prevVtxControl` (src/main/io/spektrum_vtx_control.c:156); das empfangene Wort
/// (`vtxControl_ipc`, …:167) reicht der Aufrufer bei jedem Aufruf neu ein.
#[derive(Default)]
pub struct SpektrumVtx {
    /// C: `prevVtxControl`, Anfangswert 0
    prev_word: u32,
}

impl SpektrumVtx {
    /// Ein Steuerwort des Senders in Band, Kanal, Leistung und Pit-Modus umsetzen.
    ///
    /// `word`: vom Empfänger gemeldetes Steuerwort, jedes nur einmal; `None`, wenn
    /// keins empfangen wurde. `true`: `settings` hat sich geändert, der Aufrufer
    /// speichert.
    ///
    /// C: src/main/io/spektrum_vtx_control.c:154 (`spektrumVtxControl`)
    pub fn process(
        &mut self,
        word: Option<u32>,
        dev: Option<&mut dyn VtxDevice>,
        table: &VtxTable,
        settings: &mut VtxSettingsConfig,
    ) -> bool {
        let Some(word) = word else {
            return false;
        };
        // C: die Prüfung auf ungültige Rahmen kommt vor dem Merken
        if word & FRAME_MASK != FRAME {
            return false;
        }
        // Dasselbe Wort noch einmal ignorieren; gesehen gilt es auch ohne Videosender
        if self.prev_word == word {
            return false;
        }
        self.prev_word = word;

        let pit_mode = ((word & PIT_MODE_MASK) >> PIT_MODE_SHIFT) as u8;
        let power = (word & POWER_MASK) as u8;
        let band = ((word & BAND_MASK) >> BAND_SHIFT) as u8;
        let channel = ((word & CHANNEL_MASK) >> CHANNEL_SHIFT) as u8;

        // C: `prevSettings` und `newSettings` (src/main/io/spektrum_vtx_control.c:186-196);
        // nur diese vier Felder können sich ändern, `lowPowerDisarm` bleibt unangetastet
        let prev = (
            settings.band,
            settings.channel,
            settings.freq,
            settings.power,
        );
        let mut new = prev;

        if let Some(dev) = dev {
            // C-FIX(F-106): Band über 4 oder Kanal über 7 lässt Band, Kanal und
            // Frequenz unverändert; in C liest `spek2commonBand` hinter der Tabelle
            // und die Frequenzsuche liefert für zu grosse Kanäle 0.
            if channel < 8 {
                if let Some(&common_band) = SPEK2COMMON_BAND.get(usize::from(band)) {
                    let channel = channel + 1; // 0-basiert zu 1-basiert
                    if prev.0 != common_band || prev.1 != channel {
                        new.0 = common_band;
                        new.1 = channel;
                        new.2 = table.frequency(common_band, channel);
                    }
                }
            }
            // C: `convertSpektrumVtxPowerIndex` (src/main/io/spektrum_vtx_control.c:103).
            // C-FIX(F-107): bei jedem anderen Gerät bleibt die Leistung unverändert,
            // in C speichert der Standardzweig eine 0.
            let power_table = match dev.kind() {
                VTXDEV_RTC6705 => Some(&RTC6705_POWER),
                VTXDEV_SMARTAUDIO => Some(&SMARTAUDIO_POWER),
                VTXDEV_TRAMP => Some(&TRAMP_POWER),
                _ => None,
            };
            if let Some(power_table) = power_table {
                // `power` ist durch die Maske auf 0 bis 7 begrenzt
                if let Some(&p) = power_table.get(usize::from(power)) {
                    if prev.3 != p {
                        new.3 = p;
                    }
                }
            }
            // Everyone seems to agree on what PIT ON/OFF means:
            // Pit-Modus nur setzen, wenn das Gerät einen Status liefert
            if let Some(status) = dev.status() {
                if status & STATUS_PIT_MODE != u32::from(pit_mode) {
                    dev.set_pit_mode(pit_mode);
                }
            }
        }

        if new != prev {
            settings.band = new.0;
            settings.channel = new.1;
            settings.freq = new.2;
            settings.power = new.3;
            return true;
        }
        false
    }
}
