// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/bus_spi.c (Segmentlisten für Speicher- und OSD-Bausteine)

/// Ein Baustein am SPI, bei dem ganze CS-Phasen zählen (Flash-Speicher, OSD). Für Register mit einem Byte gibt es
/// [`crate::device::DeviceBus`].
pub trait SpiDevice {
    /// Höchster erlaubter Takt für alle folgenden Vorgänge.
    ///
    /// C: `spiSetClkDivisor(dev, spiCalculateDivider(hz))`
    fn set_max_clock(&mut self, hz: u32);

    /// Eine CS-Phase: sendet alle Teile von `tx` nacheinander, dann liest sie `rx.len()` Bytes. Wartet vorher auf den
    /// laufenden Vorgang und kehrt erst am Ende zurück.
    ///
    /// C: `spiWait`, `spiSequence` mit `negateCS` nur am letzten Segment, `spiWait`
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]);

    /// Eine CS-Phase nur zum Senden. Kopiert die Daten (höchstens [`MAX_WRITE`] Bytes, der Rest entfällt) und darf
    /// zurückkehren, bevor sie gesendet sind. Ende mit [`SpiDevice::busy`] abfragen.
    ///
    /// C: `spiSequence` ohne `spiWait`
    fn start_write(&mut self, tx: &[&[u8]]);

    /// Der mit [`SpiDevice::start_write`] begonnene Vorgang läuft noch.
    ///
    /// C: `spiIsBusy`
    fn busy(&mut self) -> bool;

    /// Wartet auf das Ende des laufenden Vorgangs, mit begrenzter Dauer.
    ///
    /// C: `spiWait`
    fn wait(&mut self);

    /// Der Bus sendet mit DMA, [`SpiDevice::start_write`] kehrt also sofort zurück.
    ///
    /// C: `spiUseSDO_DMA`
    fn has_dma(&self) -> bool;

    fn delay_us(&mut self, us: u32);

    /// C: `delay`
    fn delay_ms(&mut self, ms: u32) {
        self.delay_us(ms.saturating_mul(1000));
    }

    /// C: `millis()`
    fn now_ms(&mut self) -> u32;

    /// C: `micros()`
    fn now_us(&mut self) -> u32;
}

/// Grösster Vorgang mit [`SpiDevice::start_write`]: 5 Bytes Befehl und eine Seite mit 256 Bytes. In C begrenzen ihn
/// der Schreibpuffer des Dateisystems (128) und der des OSD (250).
pub const MAX_WRITE: usize = 261;
