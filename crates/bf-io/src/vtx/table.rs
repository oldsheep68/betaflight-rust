// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/vtx_table.c und vtx_common.c

use bf_config::gen_pg::VtxTableConfig;

/// Bänder, Kanäle und Leistungsstufen aus der Konfiguration. Bänder, Kanäle und Stufen zählen ab 1, 0 heisst unbekannt.
///
/// In C kopiert `vtxTableInit` die Konfiguration beim Start in eigene Felder.
pub struct VtxTable<'a> {
    cfg: &'a VtxTableConfig,
}

impl<'a> VtxTable<'a> {
    pub fn new(cfg: &'a VtxTableConfig) -> Self {
        Self { cfg }
    }

    pub fn band_count(&self) -> u8 {
        self.cfg.bands
    }

    pub fn channel_count(&self) -> u8 {
        self.cfg.channels
    }

    pub fn power_level_count(&self) -> u8 {
        self.cfg.powerLevels
    }

    /// `index` ab 0, wenn `number` zwischen 1 und `count` liegt
    fn index(number: u8, count: u8) -> Option<usize> {
        (1..=count.min(8))
            .contains(&number)
            .then(|| usize::from(number) - 1)
    }

    /// 0, wenn es das Band oder den Kanal nicht gibt.
    ///
    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupFrequency`)
    pub fn frequency(&self, band: u8, channel: u8) -> u16 {
        let find = || {
            let band = Self::index(band, self.cfg.bands)?;
            let channel = Self::index(channel, self.cfg.channels)?;
            self.cfg.frequency.get(band * 8 + channel).copied()
        };
        find().unwrap_or(0)
    }

    /// Band und Kanal zu `freq`, höchstes Band zuerst; (0, 0), wenn es sie nicht gibt.
    ///
    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupBandChan`)
    pub fn band_and_channel(&self, freq: u16) -> (u8, u8) {
        (1..=self.cfg.bands.min(8))
            .rev()
            .flat_map(|band| (1..=self.cfg.channels.min(8)).map(move |channel| (band, channel)))
            .find(|(band, channel)| self.frequency(*band, *channel) == freq)
            .unwrap_or((0, 0))
    }

    /// C: `vtxTableIsFactoryBand[band - 1]`
    pub fn is_factory_band(&self, band: u8) -> bool {
        Self::index(band, 8)
            .and_then(|i| self.cfg.isFactoryBand.get(i))
            .is_some_and(|v| *v != 0)
    }

    /// Wert, der an das Gerät geht.
    ///
    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupPowerValue`)
    pub fn power_value(&self, index: u8) -> Option<u16> {
        let i = Self::index(index, self.cfg.powerLevels)?;
        self.cfg.powerValues.get(i).copied()
    }

    /// Alle Gerätewerte der eingerichteten Stufen
    pub fn power_values(&self) -> &[u16] {
        self.cfg
            .powerValues
            .get(..self.cfg.powerLevels.into())
            .unwrap_or(&self.cfg.powerValues)
    }

    /// Text bis zur ersten 0. C: src/main/drivers/vtx_common.c (`vtxCommonLookupBandName`)
    pub fn band_name(&self, band: u8) -> &[u8] {
        Self::text(&self.cfg.bandNames, 9, Self::index(band, self.cfg.bands))
    }

    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupBandLetter`)
    pub fn band_letter(&self, band: u8) -> u8 {
        Self::index(band, self.cfg.bands)
            .and_then(|i| self.cfg.bandLetters.get(i))
            .copied()
            .unwrap_or(b'?')
    }

    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupChannelName`)
    pub fn channel_name(&self, channel: u8) -> &[u8] {
        Self::text(
            &self.cfg.channelNames,
            2,
            Self::index(channel, self.cfg.channels),
        )
    }

    /// C: src/main/drivers/vtx_common.c (`vtxCommonLookupPowerName`)
    pub fn power_name(&self, index: u8) -> &[u8] {
        Self::text(
            &self.cfg.powerLabels,
            4,
            Self::index(index, self.cfg.powerLevels),
        )
    }

    fn text(all: &[u8], width: usize, index: Option<usize>) -> &[u8] {
        let field = index.and_then(|i| all.chunks(width).nth(i));
        field.map_or(b"?", |f| f.split(|c| *c == 0).next().unwrap_or(f))
    }
}
