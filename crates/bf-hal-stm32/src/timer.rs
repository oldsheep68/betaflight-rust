// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/timer_stdperiph.c, src/platform/STM32/io_stm32.c und der
// STM32F4xx Standard Peripherals Library (stm32f4xx_tim.c, stm32f4xx_dma.c)
//! Bausteine für alle Treiber mit Timer und DMA: Takt, Pin, Zeitbasis, Ausgang, Eingang, DMA-Strom.
//! Die Aufrufer prüfen die Pins vorher mit `Gpio::check`.

use crate::gpio::Pin;
use crate::mmio::Mmio;
use crate::motor::{timer_base, Line, Stream};

pub const CR1: u32 = 0x00;
pub const CR2: u32 = 0x04;
pub const DIER: u32 = 0x0C;
pub const EGR: u32 = 0x14;
const CCMR1: u32 = 0x18;
const CCER: u32 = 0x20;
pub const CNT: u32 = 0x24;
const PSC: u32 = 0x28;
pub const ARR: u32 = 0x2C;
const RCR: u32 = 0x30;
const BDTR: u32 = 0x44;
pub const DCR: u32 = 0x48;
pub const DMAR: u32 = 0x4C;

/// CR1: Zähler läuft
pub const CEN: u32 = 1;
/// CR1: ARR wirkt erst beim nächsten Überlauf
pub const ARPE: u32 = 1 << 7;
/// Alle Merker eines DMA-Stroms ab `Stream::shift`
pub const FLAGS: u32 = 0x3D;
/// Fertig-Merker ab `Stream::shift`
pub const DONE: u32 = 1 << 5;

const RCC_AHB1ENR: u32 = 0x4002_3830;
const RCC_APB1ENR: u32 = 0x4002_3840;
const RCC_APB2ENR: u32 = 0x4002_3844;

/// Nur TIM1 und TIM8 haben BDTR, RCR und Ruhepegel
fn advanced(tim: u8) -> bool {
    tim == 1 || tim == 8
}

/// Adresse von CCR1 bis CCR4
pub fn ccr(tim: u8, channel: u8) -> u32 {
    timer_base(tim) + 0x34 + 4 * u32::from(channel & 3)
}

/// Bit in DIER für die DMA-Anforderung eines Kanals. C: `timerDmaSource`
pub fn dma_source(channel: u8) -> u32 {
    1 << (9 + (channel & 3))
}

/// Takt eines Timers einschalten. C: `RCC_ClockCmd(timerRCC(tim), ENABLE)`
pub fn enable_clock(m: &impl Mmio, tim: u8) {
    let (register, bit) = match tim {
        1 => (RCC_APB2ENR, 0),
        8 => (RCC_APB2ENR, 1),
        9..=11 => (RCC_APB2ENR, tim + 7),
        2..=7 => (RCC_APB1ENR, tim - 2),
        12..=14 => (RCC_APB1ENR, tim - 6),
        _ => return,
    };
    m.modify(register, 0, 1 << bit);
}

/// Takt eines DMA-Controllers einschalten. C: `dmaEnable`
pub fn enable_dma_clock(m: &impl Mmio, stream: Stream) {
    m.modify(RCC_AHB1ENR, 0, 1 << (20 + (stream.controller & 3)));
}

/// Betriebsart, Gegentakt, Tempo 50 MHz (`fast`) oder 2 MHz, Widerstand. C: `IOConfigGPIO`
fn pad(m: &impl Mmio, pin: Pin, mode: u32, fast: bool, pull: u32) {
    let base = gpio_base(m, pin);
    let shift = 2 * u32::from(pin.num & 15);
    m.modify(base + 8, 3 << shift, u32::from(fast) << (shift + 1));
    m.modify(base + 4, 1 << (pin.num & 15), 0);
    m.modify(base, 3 << shift, mode << shift);
    m.modify(base + 12, 3 << shift, pull << shift);
}

/// Erste Adresse des Ports, sein Takt ist danach an
fn gpio_base(m: &impl Mmio, pin: Pin) -> u32 {
    m.modify(RCC_AHB1ENR, 0, 1 << (pin.port & 15));
    0x4002_0000 + u32::from(pin.port) * 0x400
}

/// Widerstand im Chip, Wert von PUPDR
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullTo {
    None = 0,
    High = 1,
    Low = 2,
}

/// Pin an den Timer legen; `fast`: 50 MHz statt 2 MHz. C: `IOConfigGPIOAF`
pub fn pin_to_timer(m: &impl Mmio, line: &Line, fast: bool, pull: PullTo) {
    let base = gpio_base(m, line.pin);
    let n = u32::from(line.pin.num & 15);
    let shift = 4 * (n & 7);
    m.modify(
        base + 0x20 + 4 * (n >> 3),
        15 << shift,
        u32::from(line.af & 15) << shift,
    );
    pad(m, line.pin, 2, fast, pull as u32);
}

/// Pin als Ausgang; der Pegel steht, bevor der Pin treibt
pub fn pin_to_output(m: &impl Mmio, pin: Pin, high: bool, pull: PullTo) {
    let base = gpio_base(m, pin);
    m.write(
        base + 0x18,
        1 << (u32::from(pin.num & 15) + if high { 0 } else { 16 }),
    );
    pad(m, pin, 1, true, pull as u32);
}

/// Zeitbasis aufwärts zählend, sofort übernommen. `reload` ist der Wert für ARR, `prescaler` der für PSC.
/// C: `TIM_TimeBaseInit`
pub fn time_base(m: &impl Mmio, tim: u8, prescaler: u16, reload: u16) {
    let base = timer_base(tim);
    // DIR und CMS gibt es nur bei TIM1 bis TIM5 und TIM8
    let clear = if matches!(tim, 1..=5 | 8) {
        0x370
    } else {
        0x300
    };
    m.modify(base + CR1, clear, 0);
    m.write(base + ARR, reload.into());
    m.write(base + PSC, prescaler.into());
    if advanced(tim) {
        m.write(base + RCR, 0);
    }
    m.write(base + EGR, 1);
}

/// Kanal als PWM-Ausgang (PWM-Modus 1) mit dem Vergleichswert `pulse`, Preload an. `invert` kehrt `line.inverted` um.
/// C: `timerOCInit` und `timerOCPreloadConfig`
pub fn output_channel(m: &impl Mmio, line: &Line, invert: bool, pulse: u32) {
    let (base, ch) = (timer_base(line.tim), u32::from(line.channel & 3));
    let ccer = 4 * ch;
    let ccmr = base + CCMR1 + 4 * (ch / 2);
    let half = 8 * (ch % 2);
    m.modify(ccmr, 1 << (3 + half), 0);
    m.modify(base + CCER, 1 << ccer, 0);
    let low = u32::from(line.inverted != invert);
    let (mut clear, mut set) = (1 << 1, 0);
    // Der vierte Kanal hat keinen Gegenausgang
    let has_n = advanced(line.tim) && ch < 3;
    if has_n {
        clear |= 1 << 2 | 1 << 3;
    }
    match (line.complementary, has_n) {
        (true, true) => set |= 1 << 2 | low << 3,
        (true, false) => {}
        (false, _) => set |= 1 | low << 1,
    }
    if advanced(line.tim) {
        let idle = 1 << (8 + 2 * ch);
        let idle_n = if has_n { idle << 1 } else { 0 };
        m.modify(
            base + CR2,
            idle | idle_n,
            if line.complementary { 0 } else { idle },
        );
    }
    m.modify(ccmr, 0x73 << half, 0x60 << half);
    m.write(ccr(line.tim, line.channel), pulse);
    m.modify(base + CCER, clear << ccer, set << ccer);
    m.modify(ccmr, 0, 1 << (3 + half));
}

/// Kanal hält beide Flanken fest, Filter 2. C: `TIM_ICInit` mit `icInitStruct`
pub fn input_channel(m: &impl Mmio, line: &Line) {
    let (base, ch) = (timer_base(line.tim), u32::from(line.channel & 3));
    let (ccer, half) = (4 * ch, 8 * (ch % 2));
    m.modify(base + CCER, 1 << ccer, 0);
    m.modify(base + CCMR1 + 4 * (ch / 2), 0xFF << half, 0x21 << half);
    m.modify(base + CCER, 0xA << ccer, 0xB << ccer);
}

/// Ausgänge von TIM1 und TIM8 freigeben, bei den anderen ohne Wirkung. C: `TIM_CtrlPWMOutputs(tim, ENABLE)`
pub fn enable_outputs(m: &impl Mmio, tim: u8) {
    if advanced(tim) {
        m.modify(timer_base(tim) + BDTR, 0, 1 << 15);
    }
}

/// Merker eines Stroms löschen. C: `DMA_CLEAR_FLAG`
pub fn clear_flags(m: &impl Mmio, stream: Stream) {
    m.write(stream.status() + 8, FLAGS << stream.shift());
}

/// Strom anhalten und warten, bis er steht. `false`: Er steht nach 100 Abfragen noch nicht. C: `bbDMAWaitStopped`
pub fn stop(m: &impl Mmio, stream: Stream) -> bool {
    m.modify(stream.registers(), 1, 0);
    m.wait(stream.registers(), 1, 0, 100)
}

/// Strom anhalten, löschen und neu einrichten; er steht danach. `control` ist SxCR ohne EN und ohne Kanal, `fifo` SxFCR.
/// `false`: Der Strom hält nicht an, dann bleibt alles wie es ist. C: `xDMA_DeInit` und `xDMA_Init`
pub fn setup_stream(
    m: &impl Mmio,
    stream: Stream,
    control: u32,
    fifo: u32,
    count: u16,
    peripheral: u32,
    memory: u32,
) -> bool {
    if !stop(m, stream) {
        return false;
    }
    let base = stream.registers();
    m.write(base, 0);
    clear_flags(m, stream);
    m.write(base, control & !1 | u32::from(stream.channel & 7) << 25);
    m.write(base + 20, fifo);
    m.write(base + 4, count.into());
    m.write(base + 8, peripheral);
    m.write(base + 12, memory);
    m.write(base + 16, 0);
    true
}
