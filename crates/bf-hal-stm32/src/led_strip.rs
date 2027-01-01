// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/light_ws2811strip_stdperiph.c und
// src/platform/common/stm32/ledstrip_ws2811_stm32.c
//! LED-Streifen (WS2811, WS2812, SK6812) über Timer und DMA: Der Strom schreibt die
//! Vergleichswerte des PWM-Kanals, ein Wort je Bit. Die Pause am Ende des Puffers
//! hält die Leitung lange genug niedrig, damit die LEDs die Daten übernehmen.

use crate::mmio::Mmio;
use crate::motor::{timer_base, Line, Stream};
use crate::timer::{self, PullTo};

/// 32 LEDs zu höchstens 32 Bit und 42 Wörter Pause. C: `WS2811_DMA_BUFFER_SIZE`
pub const WORDS: usize = 32 * 32 + 42;
/// Zahl der LEDs, ab der `set` ohne Wirkung bleibt. C: `WS2811_DATA_BUFFER_SIZE`
const LEDS: usize = 32;
/// CCER der Timer, in `timer` nicht öffentlich
const CCER: u32 = 0x20;
/// SxCR ohne EN, Kanal und TCIE: Richtung zur Peripherie, Speicher schrittweise,
/// je ein Wort beidseitig, Vorrang sehr hoch. C: `DMA_InitStructure` in
/// `ws2811LedStripHardwareInit` (DMA_DIR_MemoryToPeripheral, DMA_MemoryInc_Enable,
/// DMA_PeripheralDataSize_Word, DMA_MemoryDataSize_Word, DMA_Priority_VeryHigh)
const STREAM_CR: u32 = 1 << 6 | 1 << 10 | 2 << 11 | 2 << 13 | 3 << 16;
/// SxFCR nach `DMA_Init` mit FIFO aus und Schwelle viertelvoll: der Resetwert 0x21
/// ohne DMDIS und FTH. C: `DMA_StructInit` (DMA_FIFOMode_Disable,
/// DMA_FIFOThreshold_1QuarterFull)
const FIFO: u32 = 0x20;
/// SxCR: Interrupt bei Übertragungsende. C: `DMA_IT_TC`
const TCIE: u32 = 1 << 4;
/// Takt des Timers in MHz. C: `WS2811_TIMER_MHZ`
const TIMER_MHZ: u32 = 48;
/// Bitrate des Streifens in Hz. C: `WS2811_CARRIER_HZ`
const CARRIER_HZ: u32 = 800_000;

/// Farbreihenfolge des Streifens. C: `ledStripFormatRGB_e`, 0 bis 2
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    /// WS2812: Grün, Rot, Blau. C: `LED_GRB`
    Grb,
    /// WS2811: Rot, Grün, Blau. C: `LED_RGB`
    Rgb,
    /// SK6812: Grün, Rot, Blau, Weiss. C: `LED_GRBW`
    Grbw,
}

/// Ein eingerichteter LED-Streifen an einem Timer-Kanal. C: die Modulvariablen von
/// `light_ws2811strip_stdperiph.c` (`timer`, `dmaRef`, `BIT_COMPARE_0`, `BIT_COMPARE_1`)
/// und `ledstrip_ws2811_stm32.c` (`ws2811LedFormat`, `ledStripDMABuffer`,
/// `ws2811LedDataTransferInProgress`)
pub struct LedStrip<M: Mmio> {
    mmio: M,
    line: Line,
    /// Strom des Kanals. C: `dmaRef`
    stream: Stream,
    format: Format,
    /// Puffer mit den Vergleichswerten. C: `ledStripDMABuffer`
    buffer: &'static mut [u32; WORDS],
    /// Vergleichswert für ein 0-Bit. C: `BIT_COMPARE_0`
    bit0: u32,
    /// Vergleichswert für ein 1-Bit. C: `BIT_COMPARE_1`
    bit1: u32,
    /// Die vorige Übertragung läuft noch. C: `ws2811LedDataTransferInProgress`
    in_progress: bool,
}

/// Vorteiler nach Wunschtakt. C: `timerGetPrescalerByDesiredMhz` mit
/// `timerGetPrescalerByDesiredHertz` (src/platform/STM32/timer_stdperiph.c:975)
fn prescaler_by_mhz(clock_hz: u32, mhz: u32) -> u16 {
    let hz = mhz * 1_000_000;
    if hz == 0 || hz > clock_hz {
        return 0;
    }
    (((clock_hz + hz / 2) / hz) as u16).wrapping_sub(1)
}

/// Periodenwert zum Vorteiler. C: `timerGetPeriodByPrescaler`
/// (src/platform/STM32/timer_stdperiph.c:980)
fn period_by_prescaler(clock_hz: u32, prescaler: u16, hz: u32) -> u16 {
    if hz == 0 {
        return 0;
    }
    (clock_hz / (u32::from(prescaler) + 1) / hz) as u16
}

/// Kanal freigeben, erst löschen dann setzen wie in C. C: `TIM_CCxCmd` beziehungsweise
/// `TIM_CCxNCmd` mit `TIM_CCx_Enable`
fn ccer_enable(m: &impl Mmio, line: &Line) {
    let bit = (if line.complementary { 4u32 } else { 1 }) << (4 * u32::from(line.channel & 3));
    let addr = timer_base(line.tim) + CCER;
    m.modify(addr, bit, 0);
    m.modify(addr, 0, bit);
}

impl<M: Mmio> LedStrip<M> {
    /// Richtet Pin, Timer und Strom ein, sendet nichts. `None`: kein Timer oder Strom am
    /// Pin oder der Strom hält nicht an.
    ///
    /// C: `ws2811LedStripInit` (src/platform/common/stm32/ledstrip_ws2811_stm32.c:56) und
    /// `ws2811LedStripHardwareInit` (src/platform/STM32/light_ws2811strip_stdperiph.c:80)
    pub fn new(
        mmio: M,
        line: &Line,
        format: Format,
        buffer: &'static mut [u32; WORDS],
    ) -> Option<Self> {
        let stream = line.stream?;
        if timer_base(line.tim) == 0 {
            return None;
        }
        // C: memset(ledStripDMABuffer, 0, sizeof(ledStripDMABuffer)) in ws2811LedStripInit
        buffer.fill(0);
        // C: IOConfigGPIOAF mit GPIO_Speed_50MHz und GPIO_PuPd_UP
        timer::pin_to_timer(&mmio, line, true, PullTo::High);
        timer::enable_clock(&mmio, line.tim);
        let base = timer_base(line.tim);
        // C: TIM_Cmd(timer, DISABLE)
        mmio.modify(base + timer::CR1, timer::CEN, 0);
        let prescaler = prescaler_by_mhz(line.clock_hz, TIMER_MHZ);
        let period = period_by_prescaler(line.clock_hz, prescaler, CARRIER_HZ);
        let bit0 = u32::from(period / 3);
        let bit1 = u32::from(period / 3 * 2);
        // C: ws2811LedStripClearTransferBuffer (ledstrip_ws2811_stm32.c:68)
        if let Some(vorn) = buffer.get_mut(..LEDS * 32) {
            vorn.fill(bit0);
        }
        // C: TIM_TimeBaseInit mit TIM_Period = period und TIM_Prescaler = prescaler
        timer::time_base(&mmio, line.tim, prescaler, period);
        // C: timerOCInit (PWM1, Puls 0) und timerOCPreloadConfig
        timer::output_channel(&mmio, line, false, 0);
        // C: TIM_CtrlPWMOutputs(timer, ENABLE)
        timer::enable_outputs(&mmio, line.tim);
        // C: TIM_ARRPreloadConfig(timer, ENABLE)
        mmio.modify(base + timer::CR1, 0, timer::ARPE);
        ccer_enable(&mmio, line);
        // C: TIM_Cmd(timer, ENABLE)
        mmio.modify(base + timer::CR1, 0, timer::CEN);
        // C: dmaEnable(dmaGetIdentifier(dmaRef))
        timer::enable_dma_clock(&mmio, stream);
        // C: xDMA_DeInit, xDMA_Cmd(DISABLE), xDMA_DeInit und xDMA_Init mit
        // DMA_BufferSize = WS2811_DMA_BUFFER_SIZE, Ziel timerCCR(tim, channel)
        let memory = core::ptr::from_ref(&*buffer).addr() as u32;
        if !timer::setup_stream(
            &mmio,
            stream,
            STREAM_CR,
            FIFO,
            WORDS as u16,
            timer::ccr(line.tim, line.channel),
            memory,
        ) {
            return None;
        }
        // C: TIM_DMACmd(timer, timerDmaSource(timerHardware->channel), ENABLE)
        mmio.modify(base + timer::DIER, 0, timer::dma_source(line.channel));
        // C: xDMA_ITConfig(dmaRef, DMA_IT_TC, ENABLE)
        mmio.modify(stream.registers(), 0, TCIE);
        Some(Self {
            mmio,
            line: *line,
            stream,
            format,
            buffer,
            bit0,
            bit1,
            in_progress: false,
        })
    }

    /// Eine Farbe an Platz `index` in den Puffer schreiben; ab 32 ohne Wirkung.
    /// Während einer Übertragung darf das laufen, wie in C.
    ///
    /// C: `ws2811LedStripUpdateTransferBuffer`
    /// (src/platform/common/stm32/ledstrip_ws2811_stm32.c:75)
    pub fn set(&mut self, index: usize, rgb: [u8; 3]) {
        if index >= LEDS {
            return;
        }
        let (packed, bits) = match self.format {
            // C: LED_GRB, WS2812-Treiber nutzen GRB
            Format::Grb => (
                u32::from(rgb[1]) << 16 | u32::from(rgb[0]) << 8 | u32::from(rgb[2]),
                24usize,
            ),
            // C: LED_RGB, WS2811-Treiber nutzen RGB
            Format::Rgb => (
                u32::from(rgb[0]) << 16 | u32::from(rgb[1]) << 8 | u32::from(rgb[2]),
                24usize,
            ),
            // C: LED_GRBW; Weiss aus dem Minimum der drei Kanäle, damit die Helligkeit
            // etwas nichtlinear wird, das ist für diesen Anwendungsfall in Ordnung
            Format::Grbw => {
                let white = rgb[0].min(rgb[1]).min(rgb[2]);
                (
                    u32::from(rgb[1]) << 24
                        | u32::from(rgb[0]) << 16
                        | u32::from(rgb[2]) << 8
                        | u32::from(white),
                    32usize,
                )
            }
        };
        let Some(start) = index.checked_mul(bits) else {
            return;
        };
        let Some(row) = self.buffer.get_mut(start..start + bits) else {
            return;
        };
        // C: von hohem zu niedrigem Bit, höchstes Bit zuerst im Puffer
        for (offset, slot) in row.iter_mut().enumerate() {
            let bit = bits - 1 - offset;
            *slot = if packed & (1u32 << bit) != 0 {
                self.bit1
            } else {
                self.bit0
            };
        }
    }

    /// Übertragung starten. `false`: Die vorige läuft noch, dann bleibt alles unverändert.
    ///
    /// C: `ws2811LedStripStartTransfer` (src/platform/STM32/light_ws2811strip_stdperiph.c:211),
    /// die Wartebedingung steht in `ws2811UpdateStrip` (src/main/drivers/light_ws2811strip.c:136)
    pub fn start(&mut self) -> bool {
        if self.in_progress {
            return false;
        }
        let base = timer_base(self.line.tim);
        // C: xDMA_SetCurrDataCounter(dmaRef, WS2811_DMA_BUFFER_SIZE)
        self.mmio.write(self.stream.registers() + 4, WORDS as u32);
        // C: TIM_SetCounter(timer, 0)
        self.mmio.write(base + timer::CNT, 0);
        // C: TIM_Cmd(timer, ENABLE)
        self.mmio.modify(base + timer::CR1, 0, timer::CEN);
        // C: xDMA_Cmd(dmaRef, ENABLE)
        self.mmio.modify(self.stream.registers(), 0, 1);
        self.in_progress = true;
        true
    }

    /// Interrupt des Stroms: Übertragung ist fertig, Strom abstellen und Merker löschen.
    /// Rust löscht alle Merker mit `clear_flags`, C nur TCIF; der Test gleicht das auf
    /// der C-Seite aus.
    ///
    /// C: `WS2811_DMA_IRQHandler` (src/platform/STM32/light_ws2811strip_stdperiph.c:54)
    pub fn on_interrupt(&mut self) {
        // C: DMA_GET_FLAG_STATUS(descriptor, DMA_IT_TCIF)
        if self.mmio.read(self.stream.status()) & (timer::DONE << self.stream.shift()) == 0 {
            return;
        }
        self.in_progress = false;
        // C: xDMA_Cmd(descriptor->ref, DISABLE)
        self.mmio.modify(self.stream.registers(), 1, 0);
        timer::clear_flags(&self.mmio, self.stream);
    }
}
