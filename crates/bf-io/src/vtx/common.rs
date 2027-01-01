// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/vtx_common.c

use bf_common::sbuf::Writer;

use super::table::VtxTable;
use super::VtxDevice;

/// C: `VTXDEV_SMARTAUDIO` (src/main/drivers/vtx_common.h)
const VTXDEV_SMARTAUDIO: u8 = 3;

/// Geräteunabhängige Wahl von Band, Kanal und Frequenz und Meldung des Zustands an die App.
///
/// C hält die Wahl in den Modulvariablen `selectedBand` und `selectedChannel`
/// (src/main/drivers/vtx_common.c:37-38); hier sind sie Felder, der Aufrufer besitzt die Struktur.
#[derive(Default)]
pub struct VtxCommon {
    /// Zuletzt gewähltes Band, 0 = unbekannt. C: `selectedBand` (src/main/drivers/vtx_common.c:37)
    selected_band: u8,
    /// Zuletzt gewählter Kanal, 0 = unbekannt. C: `selectedChannel` (src/main/drivers/vtx_common.c:38)
    selected_channel: u8,
}

impl VtxCommon {
    /// Band und Kanal am Gerät einstellen. SmartAudio bekommt bei eigenen Bändern nur die Frequenz.
    ///
    /// C: src/main/drivers/vtx_common.c:79 (`vtxCommonSetBandAndChannel`)
    pub fn set_band_and_channel(
        &mut self,
        dev: &mut dyn VtxDevice,
        table: &VtxTable,
        band: u8,
        channel: u8,
    ) {
        // band and channel are 1 origin
        let freq = table.frequency(band, channel);
        if freq != 0 {
            self.selected_channel = channel;
            self.selected_band = band;
            let is_smart_audio = dev.kind() == VTXDEV_SMARTAUDIO;
            let is_factory_band = table.is_factory_band(band);
            if !is_smart_audio || is_factory_band {
                dev.set_band_and_channel(table, band, channel);
            }
            if !is_factory_band {
                dev.set_frequency(freq);
            }
        }
    }

    /// Leistungsstufe nach Index einstellen.
    ///
    /// C: src/main/drivers/vtx_common.c:97 (`vtxCommonSetPowerByIndex`)
    pub fn set_power_by_index(&self, dev: &mut dyn VtxDevice, table: &VtxTable, index: u8) {
        // index is one origin, zero = unknown power level
        if index <= table.power_level_count() {
            dev.set_power_by_index(table, index);
        }
    }

    /// Frequenz in MHz einstellen; die gemerkte Band/Kanal-Wahl wird verworfen.
    ///
    /// C: src/main/drivers/vtx_common.c:110 (`vtxCommonSetFrequency`)
    pub fn set_frequency(&mut self, dev: &mut dyn VtxDevice, freq: u16) {
        self.selected_band = 0;
        self.selected_channel = 0;
        dev.set_frequency(freq);
    }

    /// Band und Kanal vom Gerät lesen.
    ///
    /// Meldet das Gerät nichts oder (0, 0) (freie Frequenz) und ist eine eigene Bandwahl
    /// gemerkt, greift C auf die Gerätefrequenz und die Rückwärtsauflösung zurück.
    ///
    /// C: src/main/drivers/vtx_common.c:117 (`vtxCommonGetBandAndChannel`)
    pub fn band_and_channel(&self, dev: &dyn VtxDevice, table: &VtxTable) -> Option<(u8, u8)> {
        let mut result = dev.band_and_channel(table);
        if (result.is_none() || result == Some((0, 0)))
            && self.selected_band != 0
            && self.selected_channel != 0
            && !table.is_factory_band(self.selected_band)
        {
            // C: `result = vtxCommonGetFrequency(...)`; bei Erfolg folgt die Rückwärtsauflösung.
            result = dev
                .frequency(table)
                .map(|freq| table.band_and_channel(freq));
        }
        result
    }

    /// Antwort auf MSP2_GET_VTX_DEVICE_STATUS. Fehlende Werte sind 0, das Gültigkeitsbyte
    /// davor sagt es.
    ///
    /// C: src/main/drivers/vtx_common.c:260 (`vtxCommonSerializeDeviceStatus`)
    pub fn serialize_status(&self, dev: &dyn VtxDevice, table: &VtxTable, out: &mut Writer) {
        let vtx_type = dev.kind();
        let device_ready = dev.is_ready();

        let (band_and_channel_available, band, channel) = match self.band_and_channel(dev, table) {
            Some((band, channel)) => (true, band, channel),
            None => (false, 0, 0),
        };

        let (power_index_available, power_index) = match dev.power_index(table) {
            Some(index) => (true, index),
            None => (false, 0),
        };

        let (frequency_available, frequency) = match dev.frequency(table) {
            Some(freq) => (true, freq),
            None => (false, 0),
        };

        // pitmode and/or locked
        let (vtx_status_available, vtx_status) = match dev.status() {
            Some(status) => (true, status),
            None => (false, 0),
        };

        out.u8(vtx_type);
        out.u8(u8::from(device_ready));

        out.u8(u8::from(band_and_channel_available));
        out.u8(band);
        out.u8(channel);

        out.u8(u8::from(power_index_available));
        out.u8(power_index);

        out.u8(u8::from(frequency_available));
        out.u16(frequency);

        out.u8(u8::from(vtx_status_available));
        out.u32(vtx_status);

        serialize_power_levels(dev, out);
        // C: vtxCommonSerializeCustomDeviceStatus (src/main/drivers/vtx_common.c:234):
        // eigene Angaben des Geräts oder ein Byte 0, siehe `VtxDevice::custom_status`.
        dev.custom_status(out);
    }
}

/// Leistungsstufen an das Statusbild anhängen.
///
/// C: src/main/drivers/vtx_common.c:245 (`vtxCommonSerializePowerLevels`)
fn serialize_power_levels(dev: &dyn VtxDevice, out: &mut Writer) {
    let mut levels = [0u16; 8];
    let mut powers = [0u16; 8];
    let power_level_count = dev.power_levels(&mut levels, &mut powers);

    out.u8(power_level_count);

    for i in 0..usize::from(power_level_count) {
        // C liest bei mehr Stufen als VTX_TABLE_MAX_POWER_LEVELS (8) ausserhalb der
        // Felder; hier endet die Ausgabe an der Feldgrenze.
        if let (Some(&level), Some(&power)) = (levels.get(i), powers.get(i)) {
            out.u16(level);
            out.u16(power);
        }
    }
}
