// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/dshot_bitbang.c und
// src/platform/STM32/dshot_bitbang_ll.c (STM32G4-Fassung)
//! DShot über GPIO-Ports (Bitbang) am STM32G474: Ein DMA-Kanal je Port
//! schreibt die Pegel aller Motoren des Ports nach BSRR, getaktet von TIM1
//! oder TIM8, dessen Anforderung der DMAMUX auf den Kanal routet. Mit
//! Telemetrie tastet derselbe Kanal nach dem Paket den Port ab (16 Bit von
//! IDR). Fehler am Kanal (TEIF) und hängende Rahmen führen beim nächsten
//! `write` zum Neuladen.
//!
//! Gegenüber der F405-Fassung in `bf_hal_stm32::dshot_port` ist am Chip
//! anderes: Die GPIO-Ports liegen an AHB2 (0x4800_0000), der DMA hat Kanäle
//! statt Ströme und kein FIFO, CCR ist ein einziges Register, und CNDTR,
//! CPAR und CMAR lassen sich nur bei EN = 0 schreiben. Darum hält jeder Port
//! einen Register-Cache für Ausgabe und Empfang (C: `dmaRegOutput` und
//! `dmaRegInput`), und ohne Telemetrie lädt C auf dem G4 jeden Rahmen neu
//! (`#if defined(STM32G4)` in `bbUpdateComplete`), weil der Kanal nach einem
//! vollständigen Transfer CNDTR = 0 und ein weitergerücktes CMAR behält.

use core::sync::atomic::{compiler_fence, Ordering};

use crate::gpio::{Pin, LAST_PORT};
use crate::mmio::Mmio;
use crate::regs::{
    DMA1_CH1_CCR, DMA1_IFCR, DMA1_ISR, DMA2_CH1_CCR, DMA2_IFCR, DMA2_ISR, DMAMUX_DMA1_CH1_CCR,
    DMAMUX_DMA2_CH1_CCR, DMA_CR_DIR, DMA_CR_EN, DMA_CR_MINC, DMA_CR_MSIZE_16, DMA_CR_MSIZE_32,
    DMA_CR_PL_HIGH, DMA_CR_PL_VERY_HIGH, DMA_CR_PSIZE_16, DMA_CR_PSIZE_32, DMA_CR_TCIE,
    DMA_CR_TEIE, RCC_AHB1ENR, RCC_AHB1ENR_DMA1, RCC_AHB1ENR_DMA2, RCC_AHB1ENR_DMAMUX1, RCC_AHB2ENR,
    RCC_APB2ENR, RCC_APB2ENR_TIM1EN, RCC_APB2ENR_TIM8EN, TIM1_BASE, TIM8_BASE, TIM_ARR, TIM_CCER,
    TIM_CCMR1, TIM_CCR1, TIM_CR1, TIM_CR1_ARPE, TIM_CR1_CEN, TIM_CR2, TIM_DIER, TIM_EGR,
    TIM_EGR_UG, TIM_PSC, TIM_RCR,
};

pub use bf_hal_stm32::motor::{Protocol, MAX_MOTORS, MAX_PORTS};

/// GPIO-Ports liegen auf dem G4 an AHB2. C: `GPIOA_BASE` (stm32g474xx.h:1297).
const GPIO_BASE: u32 = 0x4800_0000;
/// GPIO MODER
const MODER: u32 = 0x00;
/// GPIO OTYPER
const OTYPER: u32 = 0x04;
/// GPIO OSPEEDR
const OSPEEDR: u32 = 0x08;
/// GPIO PUPDR
const PUPDR: u32 = 0x0C;
/// GPIO IDR, Quelle des Empfangskanals
const IDR: u32 = 0x10;
/// GPIO BSRR, Ziel des Ausgabekanals
const BSRR: u32 = 0x18;

/// Wörter je Ausgabepaket: 16 Bits zu 3 Zuständen plus 3 Haltezustände.
/// C: `MOTOR_DSHOT_BUF_LENGTH`
const OUTPUT_WORDS: u16 = 51;
/// Abtastwerte je Empfang. C: `DSHOT_BB_PORT_IP_BUF_LENGTH`
const INPUT_WORDS: u16 = 140;
/// Bits je Paket. C: `MOTOR_DSHOT_FRAME_BITS`
const FRAME_BITS: usize = 16;
/// Zustände je Bit. C: `MOTOR_DSHOT_STATE_PER_SYMBOL`
const STATES: usize = 3;
/// CCR Ausgabe ohne EN: Richtung zur Peripherie, MINC, je ein Wort,
/// höchster Vorrang, TCIE und TEIE. C: `bbDMAPreconfigure` mit
/// `outputDmaInit` (dshot_bitbang_ll.c:338-356) und `bbDMA_ITConfig`
/// (dshot_bitbang_ll.c:402-415, G4-Zweig)
const OUT_CCR: u32 = DMA_CR_DIR
    | DMA_CR_MINC
    | DMA_CR_PSIZE_32
    | DMA_CR_MSIZE_32
    | DMA_CR_PL_VERY_HIGH
    | DMA_CR_TCIE
    | DMA_CR_TEIE;
/// CCR Empfang ohne EN: Richtung zum Speicher, MINC, an der Peripherie und
/// im Speicher je ein Halbwort (der G4 braucht 16 Bit, dshot_bitbang_ll.c:
/// 398-400), hoher Vorrang, TCIE und TEIE. C: `bbDMAPreconfigure` mit
/// `inputDmaInit` (dshot_bitbang_ll.c:357-377)
const IN_CCR: u32 =
    DMA_CR_MINC | DMA_CR_PSIZE_16 | DMA_CR_MSIZE_16 | DMA_CR_PL_HIGH | DMA_CR_TCIE | DMA_CR_TEIE;
/// Anforderungsauswahl im DMAMUX-Kanalregister (DMAREQ_ID Bits 0–7).
/// C: `DMAMUX_CxCR_DMAREQ_ID` = 0xFF (stm32g474xx.h:3489); C löscht das
/// ganze Feld mit `MODIFY_REG` in `LL_DMA_SetPeriphRequest`
/// (stm32g4xx_ll_dma.h:1434)
const DMAMUX_REQ_MASK: u32 = 0xFF;
/// Merker, die den Interrupt auslösen (TCIF | TEIF). C: `bbDMAEventPending`
const DMA_EVENTS: u32 = 0xA;
/// Merker TEIF im 4-Bit-Feld des Kanals
const TEIF: u32 = 0x8;
/// Alle Merker eines Kanals, die C löscht (TCIF | HTIF | TEIF).
/// C: `BB_DMA_FLAGS` auf den kanalbasierten Controllern (G4)
const DMA_FLAGS: u32 = 0xE;
/// Höchstens so oft auf das Anhalten eines Kanals warten.
/// C: `BB_DMA_STOP_SPIN_LIMIT` (dshot_bitbang_impl.h:388)
const STOP_POLLS: u32 = 100;

/// Richtung des Ports. C: `DSHOT_BITBANG_DIRECTION_OUTPUT` und `DSHOT_BITBANG_DIRECTION_INPUT`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Output,
    Input,
}

/// DMA-Kanal: `controller` 1 oder 2, `channel` 1 bis 8.
///
/// C: `dmaResource_t` auf dem G4; DMA1-Kanal 1–8 hängt an DMAMUX-Kanal 0–7,
/// DMA2-Kanal 1–8 an 8–15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaChannel {
    pub controller: u8,
    pub channel: u8,
}

impl DmaChannel {
    /// Kanalnummer und Controller im erlaubten Bereich.
    fn valid(self) -> bool {
        matches!(self.controller, 1 | 2) && (1..=8).contains(&self.channel)
    }

    /// Adresse des CCR; dahinter +4 CNDTR, +8 CPAR, +12 CMAR.
    /// C: `DMA1_Channel1_BASE`/`DMA2_Channel1_BASE` (stm32g474xx.h:1254,1263),
    /// je Kanal 0x14 weiter (`DMA_Channel_TypeDef`, stm32g474xx.h:391-397)
    fn ccr(self) -> u32 {
        let base = if self.controller == 1 {
            DMA1_CH1_CCR
        } else {
            DMA2_CH1_CCR
        };
        base + 0x14 * u32::from(self.channel.saturating_sub(1))
    }

    /// ISR des Controllers. C: `DMA1_BASE`/`DMA2_BASE` (stm32g474xx.h:1245,1246)
    fn isr(self) -> u32 {
        if self.controller == 1 {
            DMA1_ISR
        } else {
            DMA2_ISR
        }
    }

    /// IFCR des Controllers; 8 Byte hinter dem ISR.
    fn ifcr(self) -> u32 {
        if self.controller == 1 {
            DMA1_IFCR
        } else {
            DMA2_IFCR
        }
    }

    /// Verschiebung des 4-Bit-Merkelfelds des Kanals in ISR/IFCR.
    /// C: `DMA_ISR_GIF1`.. (stm32g474xx.h:3223-3232), je Kanal 4 Bit
    fn shift(self) -> u32 {
        4 * u32::from(self.channel.saturating_sub(1))
    }

    /// DMAMUX-Kanalregister des Kanals. C: `LL_DMA_SetPeriphRequest`
    /// (stm32g4xx_ll_dma.h:603-608): DMA1-Kanal n an DMAMUX-Kanal n−1,
    /// DMA2-Kanal n an DMAMUX-Kanal 8+n−1
    fn mux(self) -> u32 {
        let base = if self.controller == 1 {
            DMAMUX_DMA1_CH1_CCR
        } else {
            DMAMUX_DMA2_CH1_CCR
        };
        base + 4 * u32::from(self.channel.saturating_sub(1))
    }

    /// Taktbit des Controllers in `RCC_AHB1ENR`.
    /// C: `RCC_AHB1ENR_DMA1EN`/`DMA2EN` (stm32g474xx.h:12095-12100)
    fn clock_bit(self) -> u32 {
        if self.controller == 1 {
            RCC_AHB1ENR_DMA1
        } else {
            RCC_AHB1ENR_DMA2
        }
    }
}

/// Taktgeber eines Ports: `tim` 1 oder 8, `channel` 0 bis 3 für CH1 bis CH4.
///
/// C: `bbPort_t` mit `bbTimerHardware` und `dmaResource`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacer {
    /// 0 = GPIOA
    pub port: u8,
    /// 1 oder 8
    pub tim: u8,
    /// 0 bis 3
    pub channel: u8,
    pub clock_hz: u32,
    pub dma: DmaChannel,
}

/// Vollständige Aufteilung für ein digitales Protokoll
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Reihenfolge der Motoren, nach `motorOutputReordering`
    pub pins: [Option<Pin>; MAX_MOTORS],
    pub protocol: Protocol,
    /// Der Regler antwortet auf derselben Leitung
    pub bidirectional: bool,
    /// In der Reihenfolge, in der die Ports bei den Motoren vorkommen
    pub pacers: [Option<Pacer>; MAX_PORTS],
}

/// Gespeicherte Register eines DMA-Kanals. C: `dmaRegCache_t` für den G4
/// (dshot_bitbang_impl.h:103-107): CCR, CNDTR, CPAR, CMAR
#[derive(Clone, Copy, Default)]
struct DmaRegs {
    ccr: u32,
    cndtr: u32,
    cpar: u32,
    cmar: u32,
}

/// Ein GPIO-Port mit seinen Motoren. C: `bbPort_t`
#[derive(Clone, Copy)]
struct Port {
    /// Taktgeber des Ports. C: `timhw` mit `dmaResource`
    pacer: Pacer,
    /// DMAMUX-Anforderung des Timerkanals. C: `dmaChannel`
    request: u8,
    /// Zeile in `Buffers`. C: Index in `bbPorts`
    row: usize,
    /// Basisadresse des GPIO-Ports. C: `gpio`
    gpio: u32,
    /// MODER-Maske der Motorpins. C: `gpioModeMask`
    mode_mask: u32,
    /// MODER-Wert für Ausgabe. C: `gpioModeOutput`
    mode_output: u32,
    /// Ruhepegel als ganzes BSRR-Wort. C: `gpioIdleBSRR`, hier volle 32 Bit (`C-FIX(F-121)`)
    idle_bsrr: u32,
    /// ARR für die Ausgabe. C: `outputARR`
    output_arr: u16,
    /// ARR für den Empfang. C: `inputARR`
    input_arr: u16,
    /// Register-Cache für die Ausgabe. C: `dmaRegOutput`
    dma_output: DmaRegs,
    /// Register-Cache für den Empfang. C: `dmaRegInput`
    dma_input: DmaRegs,
    /// Richtung. C: `direction`
    direction: Direction,
    /// Ein Ausgaberahmen läuft, seine Fertigmeldung steht noch aus. C: `outputPending`
    output_pending: bool,
    /// Der Empfang läuft noch. C: `telemetryPending`
    telemetry_pending: bool,
    /// Der Empfang wurde nach der Wartezeit abgebrochen. C: `telemetryAborted`
    telemetry_aborted: bool,
    /// Der Kanal muss vor dem nächsten Paket neu geladen werden. C: `reinitRequired`
    reinit_required: bool,
    /// Der Fehler dieses Ports ist schon gezählt. C: `failureCounted`
    failure_counted: bool,
}

/// Ein Motor an einem Port. C: `bbMotor_t` ohne die Befehlsverwaltung
#[derive(Clone, Copy)]
struct Motor {
    /// Pin-Nummer im Port. C: `pinIndex`
    pin: u8,
    /// Zeile des Ports in `ports`
    row: usize,
}

/// Puffer für Ausgabe und Empfang je Port. C: `bbOutputBuffer` und `bbInputBuffer`
pub struct Buffers {
    /// Ausgabe: 51 Wörter je Port. C: `bbOutputBuffer`
    pub output: [[u32; OUTPUT_WORDS as usize]; MAX_PORTS],
    /// Empfang: 140 Halbwörter je Port. C: `bbInputBuffer`
    pub input: [[u16; INPUT_WORDS as usize]; MAX_PORTS],
}

impl Default for Buffers {
    /// Alles 0, von Hand (Arrays über 32 Elemente haben kein `Default`).
    fn default() -> Self {
        Self {
            output: [[0; OUTPUT_WORDS as usize]; MAX_PORTS],
            input: [[0; INPUT_WORDS as usize]; MAX_PORTS],
        }
    }
}

/// DShot über GPIO-Ports. C: `bbPorts` mit `bbPacers` und `bbMotors`
pub struct DshotPort<M: Mmio> {
    mmio: M,
    buffers: &'static mut Buffers,
    ports: [Option<Port>; MAX_PORTS],
    port_count: usize,
    motors: [Option<Motor>; MAX_MOTORS],
    /// Der Regler antwortet auf derselben Leitung. C: `useDshotTelemetry`
    bidirectional: bool,
    /// Wartezeit für den Empfang in µs. C: `bbTelemetryTimeoutUs`
    telemetry_timeout_us: u32,
    /// Zeit, nach der ein gesendetes Paket als hängend gilt. C: `bbOutputTimeoutUs`
    output_timeout_us: u32,
    /// Zeitpunkt des letzten Sendens. C: `lastSendUs`
    last_send_us: u32,
    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    failures: u32,
    /// Taktgeber mit ihren gesammelten DMA-Anforderungen. C: `bbPacers`
    pacers: [(u8, u32); MAX_PORTS],
    pacer_count: usize,
}

/// Erster Adresse des GPIO-Ports. C: `GPIOA_BASE + (port << 10)`; auf dem G4
/// liegt GPIO an AHB2 (stm32g474xx.h:1297-1299)
fn gpio_base(port: u8) -> u32 {
    GPIO_BASE + u32::from(port) * 0x400
}

/// Erste Adresse der Register eines Timers, 0 für eine unbekannte Nummer.
/// C: `TIM1_BASE`/`TIM8_BASE` (stm32g474xx.h:1223,1225)
fn timer_base(tim: u8) -> u32 {
    match tim {
        1 => TIM1_BASE,
        8 => TIM8_BASE,
        _ => 0,
    }
}

/// Pins, die nie Motorausgänge sein dürfen: PA11 und PA12 (USB) sowie
/// PA13 und PA14 (SWD). C: die Pintabellen in `src/platform/STM32/io_stm32.c`;
/// die Sperre ist die Vorgabe der Aufgabe
fn forbidden(pin: Pin) -> bool {
    pin.port == 0 && matches!(pin.num, 11..=14)
}

/// DMAMUX-Anforderungsnummer des Timerkanals.
///
/// C: `DMA_REQUEST_TIM1_CH1`..`TIM1_CH4` und `DMA_REQUEST_TIM8_CH1`..`TIM8_CH4`
/// in lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Inc/stm32g4xx_hal_dma.h:249-260
pub fn dmamux_request(tim: u8, channel: u8) -> Option<u8> {
    Some(match (tim, channel) {
        (1, 0) => 42,
        (1, 1) => 43,
        (1, 2) => 44,
        (1, 3) => 45,
        (8, 0) => 49,
        (8, 1) => 50,
        (8, 2) => 51,
        (8, 3) => 52,
        _ => return None,
    })
}

/// Takt eines Timers einschalten. C: `RCC_ClockCmd(timerRCC(tim), ENABLE)`
fn enable_timer_clock(m: &impl Mmio, tim: u8) {
    let bit = match tim {
        1 => RCC_APB2ENR_TIM1EN,
        8 => RCC_APB2ENR_TIM8EN,
        _ => return,
    };
    m.modify(RCC_APB2ENR, 0, bit);
}

/// Bit in DIER für die DMA-Anforderung eines Kanals. C: `timerDmaSource`
fn dma_source(channel: u8) -> u32 {
    1 << (9 + (channel & 3))
}

/// Kanalregister aus dem Cache laden in der Reihenfolge von `bbLoadDMARegs`
/// (dshot_bitbang_ll.c:129-152, G4-Zweig): CCR, CNDTR, CPAR, CMAR. Im Cache
/// steht EN = 0, darum sind die folgenden Schreibzugriffe erlaubt.
fn load_dma(m: &impl Mmio, dma: DmaChannel, regs: DmaRegs) {
    let ccr = dma.ccr();
    m.write(ccr, regs.ccr);
    m.write(ccr + 4, regs.cndtr);
    m.write(ccr + 8, regs.cpar);
    m.write(ccr + 12, regs.cmar);
}

/// Zeitbasis aufwärts zählend mit PSC 0, ARPE an und Update-Ereignis.
/// C: `bbTIM_TimeBaseInit` (dshot_bitbang_ll.c:379-390) mit `LL_TIM_Init`
/// (stm32g4xx_ll_tim.c:274-336)
fn time_base(m: &impl Mmio, tim: u8, reload: u16) {
    let base = timer_base(tim);
    // DIR, CMS und CKD löschen. C: MODIFY_REG in LL_TIM_Init
    m.modify(base + TIM_CR1, 0x370, 0);
    m.write(base + TIM_ARR, u32::from(reload));
    m.write(base + TIM_PSC, 0);
    // RCR gibt es bei TIM1 und TIM8, das sind hier alle.
    m.write(base + TIM_RCR, 0);
    // Update-Ereignis, damit PSC und RCR sofort wirken.
    // C: LL_TIM_GenerateEvent_UPDATE
    m.write(base + TIM_EGR, TIM_EGR_UG);
    // ARPE. C: MODIFY_REG(CR1, TIM_CR1_ARPE, ...) in bbTIM_TimeBaseInit
    m.modify(base + TIM_CR1, 0, TIM_CR1_ARPE);
}

/// Kanal des Taktgebers: PWM-Modus 1, Polarität low, Vergleichswert 10,
/// Ruhepegel high, Preload an, Zähler läuft danach. Die LL-Fassung aktiviert
/// den Preload (dshot_bitbang_ll.c:103-104), die StdPeriph-Fassung des F4
/// nicht; auf dem G4 hat jeder Kanal auch einen Gegenausgang (CCxNE/CCxNP,
/// OISxN) und OCxM ein viertes Bit bei Bit 16 bzw. 24 des CCMR-Registers
/// (stm32g474xx.h:14915-14921,15137-15146).
///
/// C: `bbTimerChannelInit` (dshot_bitbang_ll.c:84-116) mit `LL_TIM_OC_Init`
/// (stm32g4xx_ll_tim.c:799-866)
fn pacer_channel(m: &impl Mmio, tim: u8, channel: u8) {
    let base = timer_base(tim);
    let ch = u32::from(channel & 3);
    let shift = 4 * ch;
    let ccmr = base + TIM_CCMR1 + 4 * (ch / 2);
    // Timer anhalten. C: LL_TIM_DisableCounter
    m.modify(base + TIM_CR1, TIM_CR1_CEN, 0);
    // Kanal sperren. C: CLEAR_BIT(CCER, CCxE) in OCxConfig
    m.modify(base + TIM_CCER, 1 << shift, 0);
    // Ruhepegel high, Gegenausgang aus; auf dem G4 hat auch CH4 einen
    // Gegenausgang (OIS4N bei Bit 15). C: OISx/OISxN in OCxConfig
    let ois = 1 << (8 + 2 * ch);
    let oisn = 1 << (9 + 2 * ch);
    m.modify(base + TIM_CR2, ois | oisn, ois);
    // CCxS und OCxM löschen (auf dem G4 vier Bits, das vierte bei Bit 16
    // des unteren bzw. Bit 24 des oberen Kanals), PWM-Modus 1 setzen.
    // C: CLEAR_BIT(CCxS) und MODIFY_REG(OCxM) in OCxConfig
    let (clear, set) = if ch % 2 == 0 {
        (0x0001_0073, 0x60)
    } else {
        (0x0100_7300, 0x6000)
    };
    m.modify(ccmr, clear, set);
    // Vergleichswert 10. C: `CompareValue = 10`
    m.write(base + TIM_CCR1 + 4 * ch, 10);
    // Ausgang an, Polarität low, Gegenausgang aus.
    // C: CCxE/CCxP/CCxNE/CCxNP in OCxConfig
    m.modify(base + TIM_CCER, 0xF << shift, 0x3 << shift);
    // Preload an. C: LL_TIM_OC_EnablePreload — nur in der LL-Fassung
    m.modify(ccmr, 0, 1 << (3 + 8 * (ch % 2)));
    // Timer weiterlaufen lassen. C: LL_TIM_EnableCounter
    m.modify(base + TIM_CR1, 0, TIM_CR1_CEN);
}

/// Puffer liegen außerhalb des CCM, den DMA1 und DMA2 nicht erreichen.
/// Am Host liegen die Adressen anders, darum prüft nur der Chip.
/// C: `dma_capable` in `spi_dma` (aus `IS_CCM` in bus_spi_ll.c:79)
#[cfg(target_arch = "arm")]
fn buffers_dma_capable(buffers: &Buffers) -> bool {
    use crate::spi_dma::dma_capable;
    let output_ok = buffers
        .output
        .iter()
        .all(|row| dma_capable(core::ptr::from_ref(row).addr() as u32, OUTPUT_WORDS * 4));
    let input_ok = buffers
        .input
        .iter()
        .all(|row| dma_capable(core::ptr::from_ref(row).addr() as u32, INPUT_WORDS * 2));
    output_ok && input_ok
}

/// Am Host liegt der Speicher anders; die CCM-Prüfung läuft nur am Chip.
#[cfg(not(target_arch = "arm"))]
fn buffers_dma_capable(_buffers: &Buffers) -> bool {
    true
}

impl<M: Mmio> DshotPort<M> {
    /// Pins als Ausgang auf low, sofort nach dem Start. Verbotene und
    /// ungültige Pins (USB PA11/PA12, SWD PA13/PA14) fasst die Funktion nie
    /// an. Der Pegel steht vor der Richtung, damit kein Störimpuls entsteht.
    ///
    /// C: `dshotBitbangDevInit` mit `IOConfigGPIO` (dshot_bitbang.c:846-928),
    /// `C-FIX(F-119)`: Ruhepegel low in beiden Fällen. Das Setup trägt kein
    /// Inversionskennzeichen; wie auf dem F405 folgt der Widerstand der
    /// Leitung, hier als nicht invertiert angenommen (Pull-up).
    pub fn hold_low(mmio: &M, setup: &Setup) {
        for pin in setup.pins.iter().flatten() {
            if pin.port > LAST_PORT || pin.num > 15 || forbidden(*pin) {
                continue;
            }
            let base = gpio_base(pin.port);
            let n = u32::from(pin.num);
            let pair = 2 * n;
            // Takt des Ports an. C: RCC_ClockCmd in IOConfigGPIOAF
            mmio.modify(RCC_AHB2ENR, 0, 1 << u32::from(pin.port));
            // Pegel zuerst auf low. C-FIX(F-119)
            mmio.write(base + BSRR, 1 << (n + 16));
            // Gegentakt, langsame Flanken.
            // C: IO_CONFIG(GPIO_MODE_OUTPUT_PP, GPIO_SPEED_FREQ_LOW, …)
            mmio.modify(base + OTYPER, 1 << n, 0);
            mmio.modify(base + OSPEEDR, 3 << pair, 0);
            // Pull-up, siehe oben.
            mmio.modify(base + PUPDR, 3 << pair, 1 << pair);
            // Ausgang
            mmio.modify(base + MODER, 3 << pair, 1 << pair);
        }
    }

    /// Ports, Timer und Kanäle einrichten, nichts senden.
    /// `None`: Proshot, ungültiger oder verbotener Pin, Port ohne Taktgeber,
    /// zwei Ports mit demselben DMA-Kanal oder Timerkanal, Puffer im CCM
    /// (nur am Chip geprüft), Kanal hält nicht an.
    ///
    /// C: `bbPostInit` mit `bbMotorConfig` (dshot_bitbang.c:450-529,816-828)
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self> {
        if setup.protocol == Protocol::Proshot1000 {
            return None;
        }
        if !buffers_dma_capable(buffers) {
            return None;
        }
        let bidirectional = setup.bidirectional;
        // C: `getDshotBaseFrequency` und `bbTimebaseSetup` (dshot_bitbang.c:
        // 289-300,425-448); die Raten sind nie 0
        let output_freq = setup.protocol.bit_rate() * 3;
        let input_freq = setup.protocol.bit_rate() * 3 * 5 * 2 * 3 / 24;
        let telemetry_timeout_us = (u32::from(INPUT_WORDS) * 1_000_000 / input_freq) * 5 / 4;
        let output_timeout_us = u32::from(OUTPUT_WORDS) * 1_000_000 / output_freq * 2;

        let mut ports: [Option<Port>; MAX_PORTS] = [None; MAX_PORTS];
        let mut motors: [Option<Motor>; MAX_MOTORS] = [None; MAX_MOTORS];
        let mut port_count = 0usize;
        for (i, pin) in setup.pins.iter().enumerate() {
            let Some(pin) = pin else { continue };
            // Ungültige und verbotene Pins ablehnen, bevor ein Register
            // geschrieben wird.
            if pin.port > LAST_PORT || pin.num > 15 || forbidden(*pin) {
                return None;
            }
            // Zeile des Ports finden oder neu anlegen.
            // C: `bbFindMotorPort` und `bbAllocateMotorPort`
            let mut row = None;
            for (r, p) in ports.iter().take(port_count).enumerate() {
                if matches!(p, Some(p) if p.pacer.port == pin.port) {
                    row = Some(r);
                    break;
                }
            }
            let row = match row {
                Some(r) => r,
                None => {
                    if port_count >= MAX_PORTS {
                        return None;
                    }
                    // Port ohne Taktgeber bleibt unbenutzbar.
                    // C: `DSHOT_BITBANG_STATUS_NO_PACER`
                    let pacer = setup.pacers.iter().flatten().find(|p| p.port == pin.port)?;
                    // Taktgeber prüfen: TIM1 oder TIM8, Kanal 0 bis 3,
                    // DMA1 oder DMA2 mit Kanal 1 bis 8.
                    if !matches!(pacer.tim, 1 | 8) || pacer.channel > 3 || !pacer.dma.valid() {
                        return None;
                    }
                    let request = dmamux_request(pacer.tim, pacer.channel)?;
                    // Zwei Ports mit demselben DMA-Kanal oder demselben
                    // Timerkanal sind nicht erlaubt.
                    for p in ports.iter().take(port_count).flatten() {
                        if p.pacer.dma == pacer.dma
                            || (p.pacer.tim == pacer.tim && p.pacer.channel == pacer.channel)
                        {
                            return None;
                        }
                    }
                    let slot = ports.get_mut(port_count)?;
                    *slot = Some(Port {
                        pacer: *pacer,
                        request,
                        row: port_count,
                        gpio: gpio_base(pin.port),
                        mode_mask: 0,
                        mode_output: 0,
                        idle_bsrr: 0,
                        output_arr: 0,
                        input_arr: 0,
                        dma_output: DmaRegs::default(),
                        dma_input: DmaRegs::default(),
                        direction: Direction::Output,
                        output_pending: false,
                        telemetry_pending: false,
                        telemetry_aborted: false,
                        reinit_required: false,
                        failure_counted: false,
                    });
                    port_count += 1;
                    port_count - 1
                }
            };
            let pin_num = pin.num & 15;
            if let Some(slot) = motors.get_mut(i) {
                *slot = Some(Motor { pin: pin_num, row });
            }
            if let Some(Some(p)) = ports.get_mut(row) {
                p.mode_mask |= 3 << (2 * pin_num);
                p.mode_output |= 1 << (2 * pin_num);
                // Ruhepegel: mit Telemetrie high, sonst low. C: `bbGpioSetup`
                // (dshot_bitbang_ll.c:52-79)
                p.idle_bsrr |= if bidirectional {
                    1 << pin_num
                } else {
                    1 << (pin_num + 16)
                };
            }
        }

        // Timer, Kanäle und DMA je Port. C: `bbMotorConfig` für einen neuen
        // Port (dshot_bitbang.c:450-529)
        for row in 0..port_count {
            let Some(p) = ports.get(row).copied().flatten() else {
                continue;
            };
            let pacer = p.pacer;
            // C: `bbTimebaseSetup`: PSC 0, ARR aus Takt und Rate
            let output_arr = (pacer.clock_hz / output_freq).wrapping_sub(1) as u16;
            let input_arr = (pacer.clock_hz / input_freq).wrapping_sub(1) as u16;
            if let Some(Some(p)) = ports.get_mut(row) {
                p.output_arr = output_arr;
                p.input_arr = input_arr;
            }
            // Takte: GPIO-Port, Timer, DMA-Controller und DMAMUX.
            mmio.modify(RCC_AHB2ENR, 0, 1 << u32::from(pacer.port));
            enable_timer_clock(&mmio, pacer.tim);
            mmio.modify(RCC_AHB1ENR, 0, pacer.dma.clock_bit() | RCC_AHB1ENR_DMAMUX1);
            // Zeitbasis. C: `bbTIM_TimeBaseInit`. Hängen zwei Ports am
            // selben Timer, richten beide sie mit denselben Werten ein
            // (ein Protokoll, ein Takt); ARR gehört dem Timer, darum wirkt
            // das Umschalten eines Ports auf Empfang auch auf die Periode
            // des anderen — so machen es C und die F405-Fassung.
            time_base(&mmio, pacer.tim, output_arr);
            pacer_channel(&mmio, pacer.tim, pacer.channel);
            // Anforderung des Timerkanals auf den DMAMUX-Kanal routen.
            // C: `LL_DMA_SetPeriphRequest` in `bbDMAPreconfigure`
            mmio.modify(pacer.dma.mux(), DMAMUX_REQ_MASK, u32::from(p.request));
            // Register-Cache für Ausgabe und Empfang.
            // C: `bbDMAPreconfigure` mit `bbSaveDMARegs`
            // (dshot_bitbang_ll.c:267-377,154-178)
            let out_mar = match buffers.output.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            let in_mar = match buffers.input.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            let dma_output = DmaRegs {
                ccr: OUT_CCR,
                cndtr: u32::from(OUTPUT_WORDS),
                cpar: p.gpio + BSRR,
                cmar: out_mar,
            };
            let dma_input = DmaRegs {
                ccr: IN_CCR,
                cndtr: u32::from(INPUT_WORDS),
                cpar: p.gpio + IDR,
                cmar: in_mar,
            };
            if let Some(Some(p)) = ports.get_mut(row) {
                p.dma_output = dma_output;
                p.dma_input = dma_input;
            }
            // Wie in C nach den beiden `bbDMAPreconfigure`: zuletzt steht
            // die Eingabe im Kanal; `switch_to_output` am Ende von `new`
            // stellt die Ausgabe wieder her.
            load_dma(&mmio, pacer.dma, dma_output);
            load_dma(&mmio, pacer.dma, dma_input);
        }

        // Ausgabepuffer einmal vorbereiten. C: `bbOutputDataInit` je Motor
        // (dshot_bitbang.c:143-177)
        for motor in motors.iter().flatten() {
            let Some(p) = ports.get(motor.row).copied().flatten() else {
                continue;
            };
            // Umkehrung nur nach `bidirectional`. C: `DSHOT_BITBANG_INVERTED`
            // bei Telemetrie
            let (set_mask, reset_mask) = if bidirectional {
                (1u32 << (motor.pin + 16), 1u32 << motor.pin)
            } else {
                (1u32 << motor.pin, 1u32 << (motor.pin + 16))
            };
            if let Some(row) = buffers.output.get_mut(p.row) {
                for symbol in 0..FRAME_BITS {
                    let base = symbol * STATES;
                    if let Some(w) = row.get_mut(base) {
                        *w |= set_mask;
                    }
                    if let Some(w) = row.get_mut(base + 1) {
                        *w = 0;
                    }
                    if let Some(w) = row.get_mut(base + 2) {
                        *w |= reset_mask;
                    }
                }
                // Ein Haltebit, das den Ruhepegel hält, damit der Regler das
                // letzte Bit abtasten kann. C: `hold_bit_index`
                let hold = FRAME_BITS * STATES;
                if let Some(w) = row.get_mut(hold) {
                    *w |= reset_mask;
                }
                if let Some(w) = row.get_mut(hold + 1) {
                    *w = 0;
                }
                if let Some(w) = row.get_mut(hold + 2) {
                    *w = 0;
                }
            }
        }

        // Taktgeber mit ihren gesammelten DMA-Anforderungen.
        // C: `bbFindMotorPacer` (dshot_bitbang.c:204-222)
        let mut pacers: [(u8, u32); MAX_PORTS] = [(0, 0); MAX_PORTS];
        let mut pacer_count = 0usize;
        for p in ports.iter().take(port_count).flatten() {
            let source = dma_source(p.pacer.channel);
            let mut found = false;
            for entry in pacers.iter_mut().take(pacer_count) {
                if entry.0 == p.pacer.tim {
                    entry.1 |= source;
                    found = true;
                    break;
                }
            }
            if !found {
                if let Some(entry) = pacers.get_mut(pacer_count) {
                    *entry = (p.pacer.tim, source);
                    pacer_count += 1;
                }
            }
        }

        let mut d = Self {
            mmio,
            buffers,
            ports,
            port_count,
            motors,
            bidirectional,
            telemetry_timeout_us,
            output_timeout_us,
            last_send_us: 0,
            failures: 0,
            pacers,
            pacer_count,
        };
        // C: `bbSwitchToOutput` je Motor; der Endzustand je Port ist der gleiche
        for row in 0..d.port_count {
            if !d.switch_to_output(row) {
                return None;
            }
        }
        Some(d)
    }

    /// Ein Durchgang von `bbTelemetryWait`: true, wenn alle Antworten da oder
    /// überfällig sind. `waited_us` zählt ab dem ersten Aufruf; über der
    /// Wartezeit wird der Empfang abgebrochen. Der Aufrufer fragt vor `reply`
    /// und `write` so lange.
    ///
    /// C: `bbTelemetryWait` (dshot_bitbang.c:531-574)
    pub fn ready(&mut self, waited_us: u32) -> bool {
        let n = self.port_count;
        let pending = self
            .ports
            .iter()
            .take(n)
            .flatten()
            .any(|p| p.telemetry_pending);
        if !pending {
            return true;
        }
        if waited_us as i32 > self.telemetry_timeout_us as i32 {
            for p in self.ports.iter_mut().take(n).flatten() {
                if p.telemetry_pending {
                    p.telemetry_aborted = true;
                }
            }
            return true;
        }
        false
    }

    /// Abtastwerte und Bitnummer eines Motors, `None`: abgebrochen oder ohne
    /// Telemetrie. Vor `write` aufrufen, das den Abbruchvermerk aufräumt.
    ///
    /// C: die Lesezugriffe in `bbDecodeTelemetry` (dshot_bitbang.c:583-645)
    pub fn reply(&self, motor: usize) -> Option<(&[u16], u8)> {
        if !self.bidirectional {
            return None;
        }
        let motor = self.motors.get(motor).copied().flatten()?;
        let port = self.ports.get(motor.row).copied().flatten()?;
        if port.telemetry_aborted {
            return None;
        }
        // Puffer vor dem Lesen sichtbar machen
        compiler_fence(Ordering::SeqCst);
        let row = self.buffers.input.get(motor.row)?;
        Some((row.as_slice(), motor.pin))
    }

    /// Ein Paket je Motor: Puffer beschreiben, letzte Runde prüfen, Kanäle
    /// starten. C: `bbUpdateInit`, `bbWriteInt` und `bbUpdateComplete`
    /// (dshot_bitbang.c:576-581,647-677,722-789)
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) {
        let n = self.port_count;
        // Mittlere Wörter je Port in einem Durchgang: Bit gesetzt für jeden Motor, dessen Paketbit 0 ist.
        // C: `bbUpdateInit` mit `bbOutputDataClear`, danach `bbWriteInt` mit `bbOutputDataSet`
        let shift = if self.bidirectional { 0 } else { 16 };
        for p in self.ports.iter().take(n).flatten() {
            let Some(row) = self.buffers.output.get_mut(p.row) else {
                continue;
            };
            let mut middles = [0u32; FRAME_BITS];
            for (motor, packet) in self.motors.iter().zip(packets) {
                let Some(motor) = motor.as_ref().filter(|m| m.row == p.row) else {
                    continue;
                };
                let mut value = !u32::from(*packet);
                for middle in &mut middles {
                    *middle |= (value >> 15 & 1) << (motor.pin + shift);
                    value <<= 1;
                }
            }
            for (bit, middle) in row.chunks_exact_mut(STATES).zip(middles) {
                if let Some(word) = bit.get_mut(1) {
                    *word = middle;
                }
            }
        }
        // Puffer vor dem Start der Kanäle sichtbar machen
        compiler_fence(Ordering::SeqCst);
        // Letzte Runde prüfen. C: `bbCheckLastFrame` (dshot_bitbang.c:690-720)
        for p in self.ports.iter_mut().take(n).flatten() {
            if self.bidirectional
                && p.direction == Direction::Output
                && p.output_pending
                && now_us.wrapping_sub(self.last_send_us) as i32 > self.output_timeout_us as i32
            {
                // Der Rahmen ist hängend: aufgeben, bevor der Interrupt ihn
                // als fertig meldet, und den Kanal neu laden.
                p.output_pending = false;
                p.reinit_required = true;
            }
            if (p.telemetry_aborted || p.reinit_required) && !p.failure_counted {
                p.failure_counted = true;
                self.failures += 1;
            }
        }
        // Kanäle starten. C: `bbUpdateComplete` (dshot_bitbang.c:722-789)
        for row in 0..n {
            let reinit = matches!(self.ports.get(row), Some(Some(p)) if p.reinit_required);
            if reinit {
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = false;
                }
                // Hält der Kanal nicht an, bleibt alles wie es ist und der
                // nächste Aufruf versucht es wieder.
                if !self.switch_to_output(row) {
                    continue;
                }
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.reinit_required = false;
                }
            }
            let input =
                matches!(self.ports.get(row), Some(Some(p)) if p.direction == Direction::Input);
            if self.bidirectional {
                if input && !self.switch_to_output(row) {
                    // Kanal hält nicht an: Pin bleibt Eingang, Paket entfällt
                    continue;
                }
            } else if !self.switch_to_output(row) {
                // Auf dem G4 lädt C ohne Telemetrie jeden Rahmen neu
                // (`#if defined(STM32G4)` in `bbUpdateComplete`), weil der
                // Kanal nach einem vollständigen Transfer CNDTR = 0 und ein
                // weitergerücktes CMAR behält.
                continue;
            }
            if self.bidirectional {
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = true;
                }
            }
            let Some(p) = self.ports.get(row).copied().flatten() else {
                continue;
            };
            // Kanal starten. C: `bbDMA_Cmd(ENABLE)`
            self.mmio.modify(p.pacer.dma.ccr(), 0, DMA_CR_EN);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.failure_counted = false;
            }
        }
        // Zeitpunkt des Sendens merken. C: `lastSendUs = micros()`
        self.last_send_us = now_us;
        // Alle Kanäle eines Taktgebers in einem Zugriff.
        // C: `bbTIM_DMACmd` je Pacer
        let pacer_count = self.pacer_count;
        for entry in self.pacers.iter().take(pacer_count) {
            self.mmio.modify(timer_base(entry.0) + TIM_DIER, 0, entry.1);
        }
        // Abgebrochene Empfänge sind behandelt. C: `bbDecodeTelemetry` räumt auf
        for p in self.ports.iter_mut().take(n).flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Ein ausgelassener Takt (Befehlspause): nichts senden, nur den Abbruchvermerk aufräumen, damit
    /// eine verspätete Antwort im nächsten Takt zählt. Nach `reply` aufrufen, statt `write`.
    ///
    /// C: `bbDecodeTelemetry` räumt in jedem Takt auf, auch wenn `bbUpdateComplete` nichts sendet
    /// (dshot_bitbang.c:583-645)
    pub fn skip(&mut self) {
        for p in self.ports.iter_mut().flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Interrupt eines Kanals. C: `bbDMAIrqHandler` (dshot_bitbang.c:317-371)
    pub fn on_interrupt(&mut self, dma: DmaChannel) {
        if !dma.valid() {
            return;
        }
        let shift = dma.shift();
        // Nur Fertig- oder Fehler-Merker interessieren. C: `bbDMAEventPending`
        if self.mmio.read(dma.isr()) & (DMA_EVENTS << shift) == 0 {
            return;
        }
        let n = self.port_count;
        let mut row = None;
        for (r, p) in self.ports.iter().take(n).enumerate() {
            if matches!(p, Some(p) if p.pacer.dma == dma) {
                row = Some(r);
                break;
            }
        }
        let Some(row) = row else { return };
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        let ccr = dma.ccr();
        // Kanal und Anforderung aus. C: `bbDMA_Cmd(DISABLE)` und
        // `bbTIM_DMACmd(DISABLE)`
        self.mmio.modify(ccr, DMA_CR_EN, 0);
        let source = dma_source(p.pacer.channel);
        self.mmio
            .modify(timer_base(p.pacer.tim) + TIM_DIER, source, 0);
        // Merker bedienen. C: `bbDMAServiceFlags`: nur TEIF bedeutet Abbruch
        let error = self.mmio.read(dma.isr()) & (TEIF << shift) != 0;
        self.mmio.write(dma.ifcr(), DMA_FLAGS << shift);
        if error {
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.reinit_required = true;
            }
            return;
        }
        if !self.bidirectional {
            return;
        }
        if p.direction == Direction::Input {
            // Empfang ist komplett. C: Zweig `direction == DSHOT_BITBANG_DIRECTION_INPUT`
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = false;
            }
            self.mmio.modify(ccr, DMA_CR_EN, 0);
        } else {
            if !p.output_pending {
                // Von `write` aufgegebenes Paket: keine Antwort aufzufangen
                return;
            }
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.output_pending = false;
            }
            self.switch_to_input(row);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = true;
            }
            self.mmio
                .modify(timer_base(p.pacer.tim) + TIM_DIER, 0, source);
        }
    }

    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Wechsel zur Ausgabe. `false`: Der Kanal hält nicht an, dann wird
    /// nichts umgeschrieben und der Pin bleibt Eingang. C: `bbSwitchToOutput`
    /// (dshot_bitbang_ll.c:180-227)
    fn switch_to_output(&mut self, row: usize) -> bool {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return false;
        };
        let dma = p.pacer.dma;
        let ccr = dma.ccr();
        // Kanal anhalten und warten, bevor irgendetwas umgebaut wird.
        // C: `bbDMA_Cmd(DISABLE)` und `bbDMAWaitStopped`
        self.mmio.modify(ccr, DMA_CR_EN, 0);
        if !self.mmio.wait(ccr, DMA_CR_EN, 0, STOP_POLLS) {
            return false;
        }
        // C: `bbDMAWaitStopped` räumt auf: Merker löschen, Empfang abmelden
        self.mmio.write(dma.ifcr(), DMA_FLAGS << dma.shift());
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.telemetry_pending = false;
        }
        // Ruhepegel vor dem Umschalten, als ganzes Wort nach BSRR.
        // C-FIX(F-121)
        self.mmio.write(p.gpio + BSRR, p.idle_bsrr);
        // MODER in einem Zugriff für alle Pins des Ports.
        // C: `MODIFY_REG(gpio->MODER, gpioModeMask, gpioModeOutput)`
        self.mmio.modify(p.gpio + MODER, p.mode_mask, p.mode_output);
        // Kanal mit den Ausgabe-Werten laden. C: `bbLoadDMARegs(dmaRegOutput)`
        load_dma(&self.mmio, dma, p.dma_output);
        // Periode für die Ausgabe. C: `ARR = outputARR`. ARR gehört dem
        // Timer: Hängen zwei Ports am selben Timer, ändert das Umschalten
        // eines Ports die Periode des anderen (wie in C und auf dem F405).
        self.mmio
            .write(timer_base(p.pacer.tim) + TIM_ARR, u32::from(p.output_arr));
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Output;
        }
        true
    }

    /// Wechsel zum Empfang. C: `bbSwitchToInput` (dshot_bitbang_ll.c:229-265);
    /// die LL-Fassung schreibt anders als die StdPeriph-Fassung des F4 den
    /// Zähler nicht auf 0 und setzt die Richtung vor dem Einschalten.
    fn switch_to_input(&mut self, row: usize) {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        let dma = p.pacer.dma;
        // MODER auf Eingang. C: `MODIFY_REG(gpio->MODER, gpioModeMask, gpioModeInput)`
        self.mmio.modify(p.gpio + MODER, p.mode_mask, 0);
        // Kanal mit den Empfangs-Werten laden. C: `bbLoadDMARegs(dmaRegInput)`
        load_dma(&self.mmio, dma, p.dma_input);
        // Periode für den Empfang. C: `ARR = inputARR`
        self.mmio
            .write(timer_base(p.pacer.tim) + TIM_ARR, u32::from(p.input_arr));
        // Richtung vor dem Einschalten. C: Richtung vor `bbDMA_Cmd`
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Input;
        }
        // Kanal starten. C: `bbDMA_Cmd(ENABLE)`
        self.mmio.modify(dma.ccr(), 0, DMA_CR_EN);
    }
}
