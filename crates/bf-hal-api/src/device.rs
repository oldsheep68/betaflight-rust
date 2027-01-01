// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/bus.c (Registerzugriffe für Barometer und Kompass)

/// Anschluss des Bausteins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusKind {
    I2c,
    Spi,
}

/// Ein Baustein mit Registern an I2C oder SPI, blockierend für die Einrichtung und nicht blockierend im Betrieb.
/// Rückgabe `bool` wie in C: Der Baustein hat geantwortet oder der Vorgang hat begonnen.
pub trait DeviceBus {
    fn kind(&self) -> BusKind;

    /// I2C-Adresse, 0 = nicht eingestellt; der Treiber setzt dann seine Standardadresse.
    ///
    /// C: `dev->busType_u.i2c.address`
    fn address(&self) -> u8;
    fn set_address(&mut self, address: u8);

    /// CS als Ausgang und höchster erlaubter SPI-Takt. Nur bei [`BusKind::Spi`] aufrufen.
    ///
    /// C: `IOConfigGPIO(csnPin, …)`, `spiSetClkDivisor(dev, spiCalculateDivider(hz))`
    fn set_max_clock(&mut self, hz: u32);

    /// Gibt CS nach erfolgloser Suche wieder frei. Nur bei [`BusKind::Spi`] aufrufen.
    ///
    /// C: `ioPreinitByIO(csnPin, IOCFG_IPU, PREINIT_PIN_STATE_HIGH)`
    fn release_cs(&mut self);

    /// Schreibt ohne Änderung an `reg`.
    ///
    /// C: `busRawWriteRegister`
    fn raw_write_reg(&mut self, reg: u8, value: u8) -> bool;

    /// Liest ohne Änderung an `reg`. Bei `false` bleibt `buf` unverändert.
    ///
    /// C: `busRawReadRegisterBuffer`
    fn raw_read_regs(&mut self, reg: u8, buf: &mut [u8]) -> bool;

    /// Beginnt zu schreiben; Ende mit [`DeviceBus::busy`] abfragen.
    ///
    /// C: `busRawWriteRegisterStart`
    fn raw_start_write(&mut self, reg: u8, value: u8) -> bool;

    /// Beginnt zu lesen; die Bytes holt nach dem Ende [`DeviceBus::finish_read`].
    ///
    /// C: `busRawReadRegisterBufferStart`
    fn raw_start_read(&mut self, reg: u8, len: u8) -> bool;

    /// `true`: Der letzte Vorgang läuft noch. Ist er zu Ende, sagt `error`, ob er fehlschlug; sonst bleibt `error`
    /// unverändert. SPI ist nie beschäftigt.
    ///
    /// C: `busBusy(dev, &error)`
    fn busy(&mut self, error: &mut bool) -> bool;

    /// Kopiert die Bytes des beendeten Lesevorgangs nach `buf`. `false`: keine neuen Bytes, `buf` unverändert.
    /// In C schreibt der Bustreiber selbst in den Puffer, den `…Start` bekommen hat.
    fn finish_read(&mut self, buf: &mut [u8]) -> bool;

    /// C: `delayMicroseconds`, `delay` (1 ms = 1000)
    fn delay_us(&mut self, us: u32);

    /// C: `millis()`
    fn now_ms(&mut self) -> u32;

    /// C: `delay`
    fn delay_ms(&mut self, ms: u32) {
        self.delay_us(ms.saturating_mul(1000));
    }

    /// C: `busWriteRegister`; an SPI ist Bit 7 gelöscht
    fn write_reg(&mut self, reg: u8, value: u8) -> bool {
        let reg = write_address(self.kind(), reg);
        self.raw_write_reg(reg, value)
    }

    /// C: `busWriteRegisterStart`
    fn start_write(&mut self, reg: u8, value: u8) -> bool {
        let reg = write_address(self.kind(), reg);
        self.raw_start_write(reg, value)
    }

    /// C: `busReadRegisterBuffer`; an SPI ist Bit 7 gesetzt
    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) -> bool {
        let reg = read_address(self.kind(), reg);
        self.raw_read_regs(reg, buf)
    }

    /// C: `busReadRegisterBufferStart`
    fn start_read(&mut self, reg: u8, len: u8) -> bool {
        let reg = read_address(self.kind(), reg);
        self.raw_start_read(reg, len)
    }

    /// Liest ein Register, 0 bei einem Fehler.
    ///
    /// C: `busReadRegister`
    fn read_reg(&mut self, reg: u8) -> u8 {
        let mut buf = [0u8; 1];
        self.read_regs(reg, &mut buf);
        buf[0]
    }
}

fn write_address(kind: BusKind, reg: u8) -> u8 {
    match kind {
        BusKind::Spi => reg & 0x7F,
        BusKind::I2c => reg,
    }
}

fn read_address(kind: BusKind, reg: u8) -> u8 {
    match kind {
        BusKind::Spi => reg | 0x80,
        BusKind::I2c => reg,
    }
}
