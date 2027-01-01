// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/bus_spi.c (blockierende Registerzugriffe)

/// Zugriff auf einen Sensor mit Registern an SPI, für Erkennung und Einrichtung.
/// Jeder Aufruf ist eine vollständige Übertragung: CS low, Registeradresse, Daten, CS high.
pub trait SensorBus {
    /// Höchster erlaubter Takt; die Hardware wählt den nächsten Teiler, der ihn nicht überschreitet.
    ///
    /// C: `spiSetClkDivisor(dev, spiCalculateDivider(hz))`
    fn set_max_clock(&mut self, hz: u32);

    /// C: `spiWriteReg`
    fn write_reg(&mut self, reg: u8, value: u8);

    /// Schreibt `data` in einer Übertragung ab `reg`.
    ///
    /// C: `spiWriteRegBuf`
    fn write_regs(&mut self, reg: u8, data: &[u8]);

    /// Liest ab `reg | 0x80`. `buf` erhält alle Bytes nach der Registeradresse.
    ///
    /// C: `spiReadRegMskBufRB`
    fn read_regs(&mut self, reg: u8, buf: &mut [u8]);

    /// Setzt nur CS, ohne Übertragung.
    ///
    /// C: `IOHi`/`IOLo` auf `csnPin`
    fn set_cs(&mut self, high: bool);

    /// C: `delayMicroseconds`, `delay` (1 ms = 1000)
    fn delay_us(&mut self, us: u32);

    /// Liest ein Register.
    ///
    /// C: `spiReadRegMsk`
    fn read_reg(&mut self, reg: u8) -> u8 {
        let mut buf = [0u8; 1];
        self.read_regs(reg, &mut buf);
        buf[0]
    }

    /// C: `delay`
    fn delay_ms(&mut self, ms: u32) {
        self.delay_us(ms.saturating_mul(1000));
    }
}
