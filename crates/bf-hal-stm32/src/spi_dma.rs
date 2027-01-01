// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/bus_spi_stdperiph.c

/// EN-Bit in `SxCR`.
const CR_EN: u32 = 1 << 0;
/// TEIE-Bit in `SxCR`.
const CR_TEIE: u32 = 1 << 2;
/// TCIE-Bit in `SxCR`.
const CR_TCIE: u32 = 1 << 4;
/// DIR-Bit in `SxCR` (Speicher -> Peripherie).
const CR_DIR: u32 = 1 << 6;
/// MINC-Bit in `SxCR`.
const CR_MINC: u32 = 1 << 10;
/// PL-Bits in `SxCR`: mittlere Prioritaet (1).
const CR_PL_MEDIUM: u32 = 1 << 16;
/// CHSEL-Bits in `SxCR` beginnen bei Bit 25.
const CR_CHSEL_SHIFT: u32 = 25;

/// TEIF-Bit im 6-Bit-Merkelfeld eines Stroms.
const FLAG_TEIF: u32 = 1 << 3;
/// TCIF-Bit im 6-Bit-Merkelfeld eines Stroms.
const FLAG_TCIF: u32 = 1 << 5;

/// Maximale Abfragen, bis EN beider Stroeme 0 liest.
const EN_POLL_LIMIT: u32 = 1000;
/// Maximale Abfragen, bis BSY aus ist.
const BSY_POLL_LIMIT: u32 = 10000;

/// Register eines DMA-Stroms.
///
/// C: `DMA_Stream_TypeDef` (`CR`, `NDTR`, `PAR`, `M0AR`, `FCR`) und
/// die Merker in `LISR`/`LIFCR` in `stm32f4xx.h`.
pub trait StreamRegs {
    /// C: `streamRegs->CR` lesen.
    fn read_cr(&self) -> u32;
    /// C: `streamRegs->CR` schreiben.
    fn write_cr(&self, v: u32);
    /// C: `DMA_Init` setzt `DMA_BufferSize` (`NDTR`).
    fn write_ndtr(&self, n: u16);
    /// C: `DMA_Init` setzt `DMA_PeripheralBaseAddr` (`PAR`).
    fn write_par(&self, a: u32);
    /// C: `DMA_Init` setzt `DMA_Memory0BaseAddr` (`M0AR`).
    fn write_m0ar(&self, a: u32);
    /// C: `DMA_Init` setzt das FIFO-Verhalten (`FCR`).
    fn write_fcr(&self, v: u32);
    /// Merker dieses Stroms, nach Bit 0 geschoben: FEIF 0, DMEIF 2,
    /// TEIF 3, HTIF 4, TCIF 5.
    fn flags(&self) -> u32;
    /// Alle 6 Bits dieses Stroms in `LIFCR` loeschen.
    fn clear_flags(&self);
}

/// Register eines SPI-Busses mit zwei DMA-Stroemen.
///
/// C: `bus->dmaTx`, `bus->dmaRx` und `busType_u.spi.instance`
/// (`SPI_TypeDef`) in `bus_spi_stdperiph.c`.
pub trait SpiDmaRegs {
    type Rx: StreamRegs;
    type Tx: StreamRegs;
    /// Empfangsstrom.
    fn rx(&self) -> &Self::Rx;
    /// Sendestrom.
    fn tx(&self) -> &Self::Tx;
    /// Adresse von `instance->DR`.
    fn dr_address(&self) -> u32;
    /// C: `SPI_I2S_DMACmd(..., SPI_I2S_DMAReq_Tx | SPI_I2S_DMAReq_Rx, ...)`.
    fn set_requests(&self, on: bool);
    /// C: `SPI_I2S_GetFlagStatus(instance, SPI_I2S_FLAG_BSY)`.
    fn spi_busy(&self) -> bool;
    /// C: `instance->DR` lesen, dann `instance->SR` lesen.
    fn drain(&self);
}

/// Ergebnis der Behandlung der Empfangs-Interrupt.
/// C: Die Behandlung des DMA-Interrupts im Treiber (`dma_stm32f4xx.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaEvent {
    /// TCIF: Ubertragung abgeschlossen.
    Done,
    /// TEIF: Ubertragung fehlerhaft, abgebrochen.
    Failed,
    /// Kein TCIF und kein TEIF: nichts zu tun.
    Spurious,
}

/// DMA-Ubertragung eines SPI-Busses.
///
/// Empfang DMA2 Strom 2, Kanal 3. Senden auf Strom 3, oder auf Strom 5, wenn der Analogwandler 2 Strom 3 belegt.
/// Das C-Original waehlt jeweils den ersten freien Strom; auf dem
/// JHEF405PRO ist Strom 0 von ADC1 belegt (`ADC1_DMA_OPT 0`).
pub struct SpiDma<R: SpiDmaRegs> {
    pub regs: R,
    pub channel: u8,
}

impl<R: SpiDmaRegs> SpiDma<R> {
    /// Warte, bis EN beider Stroeme 0 liest (hoechstens 1000 Abfragen).
    fn wait_en_clear(&self) -> bool {
        for _ in 0..EN_POLL_LIMIT {
            let rx = self.regs.rx().read_cr();
            let tx = self.regs.tx().read_cr();
            if (rx & CR_EN) == 0 && (tx & CR_EN) == 0 {
                return true;
            }
        }
        false
    }

    /// Starte eine Ubertragung: Merker beider Stroeme loeschen, beide
    /// `CR = 0`, warten bis EN beider 0 liest, `FCR = 0`, NDTR, PAR
    /// und M0AR schreiben, dann `CR` schreiben. Empfang: Kanal,
    /// mittlere Prioritaet, MINC, TCIE, TEIE. Senden: Kanal, geringe
    /// Prioritaet, MINC, DIR, TEIE. Danach EN senden, dann EN
    /// empfangen, dann Anforderungen einschalten. `len == 0` startet
    /// nichts.
    ///
    /// C: `spiInternalStartDMA` in `bus_spi_stdperiph.c:232-330` mit
    /// `DMA_Init` (`DMA_Priority_Low`/`DMA_Priority_Medium`,
    /// `DMA_DIR_MemoryToPeripheral`/`DMA_DIR_PeripheralToMemory`,
    /// Normal-Modus, Byte-Groesse, Peripherie-Inkrement aus).
    pub fn start(&self, tx: u32, rx: u32, len: u16) {
        if len == 0 {
            return;
        }
        let rx_regs = self.regs.rx();
        let tx_regs = self.regs.tx();
        rx_regs.clear_flags();
        tx_regs.clear_flags();
        rx_regs.write_cr(0);
        tx_regs.write_cr(0);
        if !self.wait_en_clear() {
            return;
        }
        let dr = self.regs.dr_address();
        rx_regs.write_fcr(0);
        tx_regs.write_fcr(0);
        rx_regs.write_ndtr(len);
        rx_regs.write_par(dr);
        rx_regs.write_m0ar(rx);
        tx_regs.write_ndtr(len);
        tx_regs.write_par(dr);
        tx_regs.write_m0ar(tx);
        let chsel = u32::from(self.channel) << CR_CHSEL_SHIFT;
        let rx_cr = chsel | CR_PL_MEDIUM | CR_MINC | CR_TCIE | CR_TEIE;
        let tx_cr = chsel | CR_MINC | CR_DIR | CR_TEIE;
        rx_regs.write_cr(rx_cr);
        tx_regs.write_cr(tx_cr);
        tx_regs.write_cr(tx_cr | CR_EN);
        rx_regs.write_cr(rx_cr | CR_EN);
        self.regs.set_requests(true);
    }

    /// EN des Empfangsstroms.
    pub fn is_running(&self) -> bool {
        (self.regs.rx().read_cr() & CR_EN) != 0
    }

    /// Empfangs-Interrupt behandeln: TEIF -> `abort`, `Failed`;
    /// TCIF -> Merker loeschen, beide `CR = 0`, Anforderungen aus,
    /// `Done`; sonst `Spurious` ohne Aenderung an den `CR`.
    ///
    /// C: Die Rx-Interrupt-Behandlung in `dma_stm32f4xx.c` und
    /// `spiInternalStopDMA` in `bus_spi_stdperiph.c`.
    pub fn on_rx_interrupt(&self) -> DmaEvent {
        let rx_flags = self.regs.rx().flags();
        if (rx_flags & FLAG_TEIF) != 0 {
            self.abort();
            return DmaEvent::Failed;
        }
        if (rx_flags & FLAG_TCIF) != 0 {
            self.regs.rx().clear_flags();
            self.regs.tx().clear_flags();
            self.regs.rx().write_cr(0);
            self.regs.tx().write_cr(0);
            self.regs.set_requests(false);
            return DmaEvent::Done;
        }
        DmaEvent::Spurious
    }

    /// Abbruch wie `spiInternalAbortDMA`: beide `CR = 0`, Anforderungen
    /// aus, warten auf Ende von BSY (hoechstens 10000 Abfragen),
    /// `drain`, Merker loeschen.
    ///
    /// C: `spiInternalAbortDMA` in `bus_spi_stdperiph.c:302-330` mit
    /// `spiInternalStopDMA`.
    pub fn abort(&self) {
        self.regs.rx().write_cr(0);
        self.regs.tx().write_cr(0);
        self.regs.set_requests(false);
        for _ in 0..BSY_POLL_LIMIT {
            if !self.regs.spi_busy() {
                break;
            }
        }
        self.regs.drain();
        self.regs.rx().clear_flags();
        self.regs.tx().clear_flags();
    }
}

/// Ein Strom von DMA2 der STM32F4, 0 bis 7.
///
/// C: `DMA2_Stream0` bis `DMA2_Stream7` in `stm32f4xx.h`.
#[cfg(feature = "stm32f4")]
pub struct Dma2Stream(u8);

#[cfg(feature = "stm32f4")]
static DMA2_STREAM_2: Dma2Stream = Dma2Stream(2);

#[cfg(feature = "stm32f4")]
impl Dma2Stream {
    fn index(&self) -> usize {
        usize::from(self.0 & 7)
    }

    /// Verschiebung der Merker in `LISR`/`LIFCR` (Stroeme 0 bis 3) und `HISR`/`HIFCR` (4 bis 7).
    fn shift(&self) -> u32 {
        match self.0 & 3 {
            0 => 0,
            1 => 6,
            2 => 16,
            _ => 22,
        }
    }
}

#[cfg(feature = "stm32f4")]
impl StreamRegs for Dma2Stream {
    fn read_cr(&self) -> u32 {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        stm32_metapac::DMA2.st(self.index()).cr().read().0
    }

    fn write_cr(&self, v: u32) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        stm32_metapac::DMA2
            .st(self.index())
            .cr()
            .write_value(stm32_metapac::dma::regs::Cr(v));
    }

    fn write_ndtr(&self, n: u16) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        let mut ndtr = stm32_metapac::dma::regs::Ndtr(0);
        ndtr.set_ndt(n);
        stm32_metapac::DMA2
            .st(self.index())
            .ndtr()
            .write_value(ndtr);
    }

    fn write_par(&self, a: u32) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        stm32_metapac::DMA2.st(self.index()).par().write_value(a);
    }

    fn write_m0ar(&self, a: u32) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        stm32_metapac::DMA2.st(self.index()).m0ar().write_value(a);
    }

    fn write_fcr(&self, v: u32) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; der Strom
        // (0 bis 7) liegt im `DMA2`-Registerbereich.
        stm32_metapac::DMA2
            .st(self.index())
            .fcr()
            .write_value(stm32_metapac::dma::regs::Fcr(v));
    }

    fn flags(&self) -> u32 {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; je vier
        // Stroeme teilen sich ein Register.
        let raw = stm32_metapac::DMA2.isr(self.index() / 4).read().0;
        (raw >> self.shift()) & 0x3f
    }

    fn clear_flags(&self) {
        // SAFETY: DMA2 ist mit `enable_dma2()` getaktet; je vier
        // Stroeme teilen sich ein Register.
        stm32_metapac::DMA2
            .ifcr(self.index() / 4)
            .write_value(stm32_metapac::dma::regs::Ixr(0x3f << self.shift()));
    }
}

/// SPI1-DMA der STM32F4: Empfang DMA2 Strom 2, Senden DMA2 Strom 3 oder 5,
/// Kanal 3.
///
/// Kleiner Typ fuer Erzeugung in Interrupt und Hauptschleife. Zugriffe
/// nur ueber `stm32_metapac::DMA2` und `stm32_metapac::SPI1`.
///
/// C: `SPI1_DMA_Rx`/`SPI1_DMA_Tx` in `dma_reqmap_mcu.c:986-995`.
#[cfg(feature = "stm32f4")]
pub struct HwSpi1Dma {
    tx: Dma2Stream,
}

#[cfg(feature = "stm32f4")]
impl HwSpi1Dma {
    /// `tx_stream`: 3 oder 5, beide mit Kanal 3; alles andere gilt als 3.
    pub const fn new(tx_stream: u8) -> Self {
        Self {
            tx: Dma2Stream(if tx_stream == 5 { 5 } else { 3 }),
        }
    }
}

#[cfg(feature = "stm32f4")]
impl SpiDmaRegs for HwSpi1Dma {
    type Rx = Dma2Stream;
    type Tx = Dma2Stream;

    fn rx(&self) -> &Self::Rx {
        &DMA2_STREAM_2
    }

    fn tx(&self) -> &Self::Tx {
        &self.tx
    }

    fn dr_address(&self) -> u32 {
        // SAFETY: Adresse von `SPI1->DR`; die Hardware ist nur
        // ueber die Adresse zu erreichen, ein Lesen/Schreiben
        // erfolgt hier nicht.
        stm32_metapac::SPI1.dr().as_ptr() as u32
    }

    fn set_requests(&self, on: bool) {
        // SAFETY: SPI1 ist mit `enable_spi1()` getaktet.
        let mut cr2 = stm32_metapac::SPI1.cr2().read();
        cr2.set_txdmaen(on);
        cr2.set_rxdmaen(on);
        stm32_metapac::SPI1.cr2().write_value(cr2);
    }

    fn spi_busy(&self) -> bool {
        // SAFETY: SPI1 ist mit `enable_spi1()` getaktet.
        stm32_metapac::SPI1.sr().read().bsy()
    }

    fn drain(&self) {
        // SAFETY: SPI1 ist mit `enable_spi1()` getaktet; DR als
        // Byte lesen, sonst liest die Hardware 16 Bit.
        let ptr = stm32_metapac::SPI1.dr().as_ptr() as *const u8;
        unsafe { ptr.read_volatile() };
        let _ = stm32_metapac::SPI1.sr().read();
    }
}

/// DMA2-Takt ein.
///
/// C: `dmaEnable` in `dma_stm32f4xx.c:86-88`.
#[cfg(feature = "stm32f4")]
pub fn enable_dma2() {
    stm32_metapac::RCC.ahb1enr().modify(|r| r.set_dma2en(true));
    // Zuruecklesen: Der Takt braucht Zeit, bevor DMA2 annimmt.
    let _ = stm32_metapac::RCC.ahb1enr().read();
}
