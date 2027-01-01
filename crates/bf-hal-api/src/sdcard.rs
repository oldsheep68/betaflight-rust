// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/sdcard.h
//! Speicherkarte: Blöcke zu 512 Bytes, alle Vorgänge laufen im Hintergrund weiter.

pub const BLOCK: usize = 512;

/// C: `sdcardOperationStatus_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardStatus {
    /// Angenommen, das Ergebnis kommt mit [`Card::completion`]
    InProgress,
    /// Nicht angenommen, später nochmals versuchen
    Busy,
    Done,
    Failed,
}

/// Ein beendeter Vorgang. In C der Rückruf aus `sdcard_poll`, `ok == false` heisst dort `buffer == NULL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completion {
    pub write: bool,
    pub sector: u32,
    pub ok: bool,
}

/// Eine Karte bearbeitet höchstens einen Vorgang zugleich.
pub trait Card {
    /// Bringt den laufenden Vorgang voran. `true`: Die Karte nimmt Befehle an. C: `sdcard_poll`
    fn poll(&mut self) -> bool;

    /// Was der letzte Aufruf von [`Card::poll`] beendet hat, höchstens ein Vorgang, nur einmal.
    fn completion(&mut self) -> Option<Completion>;

    /// Die Daten nach einem gelungenen Lesen, gültig bis zum nächsten Befehl.
    fn block(&self) -> &[u8; BLOCK];

    /// `false`: nicht angenommen. C: `sdcard_readBlock`
    fn read(&mut self, sector: u32) -> bool;

    /// Kündigt `count` aufeinanderfolgende Blöcke an. C: `sdcard_beginWriteBlocks`
    fn begin_write(&mut self, sector: u32, count: u32) -> CardStatus;

    /// Kopiert `data`, der Aufrufer darf den Puffer sofort wieder ändern. C: `sdcard_writeBlock`
    fn write(&mut self, sector: u32, data: &[u8; BLOCK]) -> CardStatus;

    /// Karte steckt und arbeitet. C: `sdcard_isInserted() && sdcard_isFunctional()`
    fn is_working(&self) -> bool;

    /// Grösse in Blöcken, 0 vor der Einrichtung. C: `sdcard_getMetadata()->numBlocks`
    fn blocks(&self) -> u32;
}

/// SPI für eine Speicherkarte: CS bleibt tief von [`CardBus::write`] oder [`CardBus::read`] bis [`CardBus::release`].
pub trait CardBus {
    /// Höchster erlaubter Takt. C: `spiSetClkDivisor(dev, spiCalculateDivider(hz))`
    fn set_max_clock(&mut self, hz: u32);

    /// Taktet `bytes` Bytes 0xFF bei hohem CS. C: `IOHi(csnPin)` und Segment ohne CS in `sdcardSpi_init`
    fn idle_clocks(&mut self, bytes: usize);

    /// Zieht CS tief und sendet; was die Karte dabei sagt, entfällt.
    fn write(&mut self, data: &[u8]);

    /// Zieht CS tief, sendet 0xFF und liest.
    fn read(&mut self, data: &mut [u8]);

    /// Wie [`CardBus::write`] für einen ganzen Block, darf mit DMA vor dem Ende zurückkehren.
    /// C: `spiSequence` ohne `spiWait`
    fn start_block(&mut self, token: u8, data: &[u8; BLOCK]);

    /// Der mit [`CardBus::start_block`] begonnene Vorgang läuft noch. C: `spiIsBusy`
    fn busy(&mut self) -> bool;

    /// Wartet auf das Ende, dann 10 µs, dann CS hoch. C: `sdcard_deselect`
    fn release(&mut self);

    /// Die Karte steckt; ohne Pin immer `true`. C: `sdcard_isInserted`
    fn inserted(&self) -> bool;

    /// C: `millis()`
    fn now_ms(&self) -> u32;

    fn delay_ms(&mut self, ms: u32);
}
