// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32g4xx.c
//! Analogwandler des STM32G474: bis zu vier Eingänge laufen ohne CPU im Kreis
//! über DMA1 in einen Puffer. Auf Wandler 1 folgen in derselben Folge die
//! internen Kanäle Temperatursensor und Spannungsreferenz, wie im C-Original.
//!
//! Registerlagen und Bits stehen in `regs`, gelesen aus `stm32-metapac` 21
//! (`src/chips/stm32g473ce/pac.rs`, `src/peripherals/adc_g4.rs`,
//! `adccommon_g4.rs`, `bdma_v1.rs`, `dmamux_v1.rs`); Kanäle und
//! Anforderungsnummern aus `ref/betaflight/lib/main/STM32G4/Drivers/` und
//! `ref/betaflight/src/platform/STM32/adc_stm32g4xx.c`.

use bf_hal_api::clock::Clock;

use crate::gpio::Pin;
use crate::mmio::Mmio;
use crate::regs::{
    ADC12_COMMON, ADC1_BASE, ADC2_BASE, ADC345_COMMON, ADC3_BASE, ADC4_BASE, ADC5_BASE,
    ADC_CCR_CKMODE, ADC_CCR_PRESC, ADC_CCR_PRESC_DIV4, ADC_CCR_VREFEN, ADC_CCR_VSENSEEN, ADC_CFGR,
    ADC_CFGR_ALIGN, ADC_CFGR_AUTDLY, ADC_CFGR_CONT, ADC_CFGR_DISCEN, ADC_CFGR_DMACFG,
    ADC_CFGR_DMAEN, ADC_CFGR_EXTEN, ADC_CFGR_EXTSEL, ADC_CFGR_OVRMOD, ADC_CFGR_RES, ADC_COMMON_CCR,
    ADC_CR, ADC_CR_ADCAL, ADC_CR_ADCALDIF, ADC_CR_ADDIS, ADC_CR_ADEN, ADC_CR_ADSTART, ADC_CR_ADSTP,
    ADC_CR_ADVREGEN, ADC_CR_DEEPPWD, ADC_DIFSEL, ADC_DR, ADC_ISR, ADC_ISR_ADRDY, ADC_ISR_EOC,
    ADC_ISR_EOS, ADC_ISR_OVR, ADC_SMPR1, ADC_SMPR2, ADC_SQR1, CAL_TEMPERATURE_110,
    CAL_TEMPERATURE_30, CAL_VREFINT, DMA1_CH1_CCR, DMA1_IFCR, DMAMUX_DMA1_CH1_CCR, DMA_CR_CIRC,
    DMA_CR_EN, DMA_CR_MINC, DMA_CR_MSIZE_16, DMA_CR_PL_MEDIUM, DMA_CR_PSIZE_16, RCC_AHB1ENR,
    RCC_AHB1ENR_DMA1, RCC_AHB1ENR_DMAMUX1, RCC_AHB2ENR, RCC_AHB2ENR_ADC12, RCC_AHB2ENR_ADC345,
    RCC_CCIPR, RCC_CCIPR_ADC12SEL, RCC_CCIPR_ADC12SEL_SYSCLK, RCC_CCIPR_ADC345SEL,
    RCC_CCIPR_ADC345SEL_SYSCLK,
};
use crate::spi_dma::dma_capable;

/// Eingänge im Kreis. C: `ADC_EXTERNAL_COUNT`
pub const INPUTS: usize = 4;

/// Interner Kanal des Temperatursensors auf Wandler 1.
/// C: `ADC_CHANNEL_TEMPSENSOR_ADC1` in stm32g4xx_hal_adc.h:670 (LL: Kanal 16)
pub const CHANNEL_TEMPSENSOR: u8 = 16;
/// Interner Kanal der Spannungsreferenz auf Wandler 1.
/// C: `ADC_CHANNEL_VREFINT` in stm32g4xx_hal_adc.h:669 (LL: Kanal 18)
pub const CHANNEL_VREFINT: u8 = 18;

/// Zahl der internen Kanäle hinter den externen Eingängen auf Wandler 1.
const INTERNAL: usize = 2;

/// Basisadressen der Wandler 1..=5, aus `regs`.
const BASES: [u32; 5] = [ADC1_BASE, ADC2_BASE, ADC3_BASE, ADC4_BASE, ADC5_BASE];

/// Wartezeit nach dem Einschalten des Spannungsreglers; Vorgabe der Aufgabe
/// (RM0440: t_ADCVREG_STUP höchstens 20 µs). Das HAL wartet hier nur
/// `LL_ADC_DELAY_INTERNAL_REGUL_STAB_US` = 10 µs (stm32g4xx_ll_adc.h:1518).
const REGULATOR_US: u32 = 20;

/// Zeitgrenze für jedes Warten auf ein Bit; Vorgabe der Aufgabe.
const TIMEOUT_US: u32 = 1_000;

/// Abtastzeit 640,5 Takte für jeden Kanal (= 7 im SMPR-Feld).
/// C: `ADC_SAMPLETIME_640CYCLES_5` in adc_stm32g4xx.c:330 und :385
const SAMPLE_TIME: u32 = 7;

/// Höchstens so oft auf das Anhalten eines DMA-Kanals warten (EN = 0).
const STOP_POLLS: u32 = 10_000;

/// Anforderungsauswahl im DMAMUX-Kanalregister (DMAREQ_ID Bits 0–6).
const DMAMUX_REQ_MASK: u32 = 0x7F;

/// Alle vier Merkerbits eines Kanals in `DMA1_ISR`/`DMA1_IFCR`.
const DMA_FLAGS: u32 = 0xF;

/// `CCR` des DMA-Kanals ohne EN: mittlere Priorität, Speicher zählt,
/// Peripherie und Speicher je 16 Bit, im Kreis, Peripherie → Speicher.
/// C: `DmaHandle.Init` in adc_stm32g4xx.c:443-450
const DMA_CCR_WERT: u32 =
    DMA_CR_PL_MEDIUM | DMA_CR_MSIZE_16 | DMA_CR_PSIZE_16 | DMA_CR_MINC | DMA_CR_CIRC;

/// Felder in `CFGR`, die `start` setzt oder räumt; `DMAEN` folgt erst beim Start.
const CFGR_MASK: u32 = ADC_CFGR_DMAEN
    | ADC_CFGR_DMACFG
    | ADC_CFGR_RES
    | ADC_CFGR_EXTSEL
    | ADC_CFGR_EXTEN
    | ADC_CFGR_OVRMOD
    | ADC_CFGR_CONT
    | ADC_CFGR_AUTDLY
    | ADC_CFGR_ALIGN
    | ADC_CFGR_DISCEN;
/// 12 Bit, Software-Start, rechtsbündig, fortlaufend, Überlauf überschreibt
/// das Ergebnis, DMA-Anforderungen im Kreis.
/// C: `hadc->Init` in `adcInitDevice` (adc_stm32g4xx.c:211-232)
const CFGR_WERT: u32 = ADC_CFGR_DMACFG | ADC_CFGR_OVRMOD | ADC_CFGR_CONT;

/// Kanal von `pin` an Wandler `device` (1..=5); `None`: Der Pin hat dort
/// keinen Eingang.
///
/// C: `adcTagMap` in src/platform/STM32/adc_stm32g4xx.c:108-175; die
/// Gerätemasken stehen in src/platform/common/stm32/platform/adc_impl.h:111-119
/// (dort ist ADCDEV_1 = 0, darum Bit = Wandler-Nummer − 1).
pub fn channel(pin: Pin, device: u8) -> Option<u8> {
    if !(1..=5).contains(&device) {
        return None;
    }
    let bit = 1u8 << (device - 1);
    // (Port, Pin, Gerätemaske, Kanal) in der Reihenfolge der C-Tabelle;
    // Port 0 = A. Pins mit zwei Eingängen stehen zweimal darin.
    const MAP: &[(u8, u8, u8, u8)] = &[
        (0, 0, 0x03, 1),
        (0, 1, 0x03, 2),
        (0, 2, 0x01, 3),
        (0, 3, 0x01, 4),
        (0, 4, 0x02, 17),
        (0, 5, 0x02, 13),
        (0, 6, 0x02, 3),
        (0, 7, 0x02, 4),
        (0, 8, 0x10, 1),
        (0, 9, 0x10, 2),
        (1, 0, 0x01, 15),
        (1, 0, 0x04, 12),
        (1, 1, 0x01, 12),
        (1, 1, 0x04, 1),
        (1, 2, 0x02, 12),
        (1, 11, 0x03, 14),
        (1, 12, 0x01, 11),
        (1, 12, 0x08, 3),
        (1, 13, 0x10, 3),
        (1, 14, 0x01, 5),
        (1, 14, 0x08, 4),
        (1, 15, 0x02, 15),
        (1, 15, 0x08, 5),
        (2, 0, 0x03, 6),
        (2, 1, 0x03, 7),
        (2, 2, 0x03, 8),
        (2, 3, 0x03, 9),
        (2, 4, 0x02, 5),
        (2, 5, 0x02, 11),
        (3, 8, 0x02, 15),
        (3, 8, 0x08, 12),
        (3, 9, 0x08, 12),
        (3, 9, 0x10, 13),
        (3, 10, 0x1C, 7),
        (3, 11, 0x1C, 8),
        (3, 12, 0x1C, 9),
        (3, 13, 0x1C, 10),
        (3, 14, 0x1C, 11),
        (4, 7, 0x04, 4),
        (4, 8, 0x1C, 6),
        (4, 9, 0x04, 2),
        (4, 10, 0x1C, 14),
        (4, 11, 0x1C, 15),
        (4, 12, 0x1C, 16),
        (4, 13, 0x04, 3),
        (4, 14, 0x08, 1),
        (4, 15, 0x08, 2),
    ];
    MAP.iter()
        .find(|e| e.0 == pin.port && e.1 == pin.num && e.2 & bit != 0)
        .map(|e| e.3)
}

/// DMAMUX-Anforderungsnummer des Wandlers `device` (1..=5).
///
/// C: `DMA_REQUEST_ADC1`..`DMA_REQUEST_ADC5` in
/// lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Inc/stm32g4xx_hal_dma.h:187-238
pub fn dma_request(device: u8) -> Option<u8> {
    Some(match device {
        1 => 5,
        2 => 36,
        3 => 37,
        4 => 38,
        5 => 39,
        _ => return None,
    })
}

/// Kalibrierwerte von Referenz und Temperatursensor (30 °C und 110 °C)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    pub vrefint: u16,
    pub temperature_30: u16,
    pub temperature_110: u16,
}

/// Liest die Werte aus dem Systemspeicher, je 16 Bit.
///
/// C: `adcInitCalibrationValues` in adc_stm32g4xx.c:246-251
pub fn factory_calibration(mmio: &impl Mmio) -> Calibration {
    Calibration {
        vrefint: read_u16(mmio, CAL_VREFINT),
        temperature_30: read_u16(mmio, CAL_TEMPERATURE_30),
        temperature_110: read_u16(mmio, CAL_TEMPERATURE_110),
    }
}

/// Halbwort aus dem Speicher, Byte für Byte über `Mmio`; so bleibt jeder
/// Zugriff innerhalb des Halbworts, auch wenn der DMA dazwischen schreibt.
/// C: `*(uint16_t *)VREFINT_CAL_ADDR` in adc_stm32g4xx.c:248
fn read_u16(mmio: &impl Mmio, addr: u32) -> u16 {
    u16::from_le_bytes([mmio.read8(addr), mmio.read8(addr.wrapping_add(1))])
}

/// Wartet mindestens `us` Mikrosekunden; `clock` muss laufen.
/// C: Warteschleife nach `LL_ADC_EnableInternalRegulator` in `HAL_ADC_Init`
/// (stm32g4xx_hal_adc.c)
fn wait_us(clock: &impl Clock, us: u32) {
    let start = clock.micros();
    while clock.micros().wrapping_sub(start) < us {
        let _ = clock.cycles();
    }
}

/// Wartet, bis `(Wert & mask) == value`, höchstens `TIMEOUT_US` Mikrosekunden.
/// `false`: Die Zeitgrenze ist abgelaufen.
/// C: Warteschleifen in `HAL_ADCEx_Calibration_Start` und `ADC_Enable`
/// (stm32g4xx_hal_adc.c, stm32g4xx_hal_adc_ex.c), dort ohne Zeitgrenze in µs.
fn wait_bit(m: &impl Mmio, clock: &impl Clock, addr: u32, mask: u32, value: u32) -> bool {
    let start = clock.micros();
    loop {
        if m.read(addr) & mask == value {
            return true;
        }
        if clock.micros().wrapping_sub(start) >= TIMEOUT_US {
            return false;
        }
        let _ = clock.cycles();
    }
}

/// Ein Wandler mit bis zu [`INPUTS`] externen Eingängen und, auf Wandler 1,
/// den internen Messungen von Referenz und Temperatursensor in derselben
/// DMA-Folge. Der DMA schreibt im Kreis in den Puffer des Aufrufers.
pub struct Adc<M> {
    mmio: M,
    /// Basisadresse des Wandlers
    base: u32,
    /// Gemeinsame Register (ADC12_COMMON oder ADC345_COMMON)
    common: u32,
    device: u8,
    dma_channel: u8,
    /// Adresse des Puffers mit den Werten zu 16 Bit
    buffer: u32,
    /// Kanäle der Folge: externe Eingänge, auf Wandler 1 dann Temperatursensor
    /// und Referenz
    sequence: [u8; INPUTS + INTERNAL],
    /// Zahl der externen Eingänge
    external: u8,
    /// Länge der Folge
    count: u8,
    /// Neustarts, weil der DMA einen Wert verpasst hat
    pub overruns: u32,
}

impl<M: Mmio> Adc<M> {
    /// Prüft die Angaben und erstellt einen Wandler, ohne Register zu schreiben.
    ///
    /// `device` ist die Wandler-Nummer 1..=5, `dma_channel` ein Kanal von DMA1
    /// (1..=8; DMA2 ist für Gyro und SPI reserviert), `channels` die externen
    /// Kanäle in der Reihenfolge im Puffer, höchstens [`INPUTS`] — am besten
    /// aus [`channel`]. Auf Wandler 1 folgen in der Folge noch Temperatursensor
    /// und Referenz (Quellenordnung `adcSource_e` in C). `buffer` muss
    /// ausserhalb des CCM liegen ([`dma_capable`]) und so lange leben wie der
    /// Wandler.
    ///
    /// `None`: eine Angabe ist unbrauchbar, der Puffer liegt (teilweise) im
    /// CCM oder der Wandler hätte keine Kanäle.
    ///
    /// C: Zuordnung der Eingänge in `adcInit` (adc_stm32g4xx.c:275-312)
    pub fn new(mmio: M, device: u8, dma_channel: u8, channels: &[u8], buffer: u32) -> Option<Self> {
        if !(1..=5).contains(&device)
            || !(1..=8).contains(&dma_channel)
            || channels.len() > INPUTS
            || channels.iter().any(|c| *c > 18)
        {
            return None;
        }
        let external = channels.len() as u8;
        let internal = if device == 1 { INTERNAL as u8 } else { 0 };
        let count = external + internal;
        if count == 0 || !dma_capable(buffer, 2 * u16::from(count)) {
            return None;
        }
        let base = *BASES.get(usize::from(device - 1))?;
        let mut sequence = [0u8; INPUTS + INTERNAL];
        for (slot, channel) in sequence.iter_mut().zip(channels) {
            *slot = *channel;
        }
        if device == 1 {
            // Hinter den externen Eingängen: Temperatursensor, dann Referenz.
            if let Some(slot) = sequence.get_mut(usize::from(external)) {
                *slot = CHANNEL_TEMPSENSOR;
            }
            if let Some(slot) = sequence.get_mut(usize::from(external) + 1) {
                *slot = CHANNEL_VREFINT;
            }
        }
        Some(Self {
            mmio,
            base,
            common: if device <= 2 {
                ADC12_COMMON
            } else {
                ADC345_COMMON
            },
            device,
            dma_channel,
            buffer,
            sequence,
            external,
            count,
            overruns: 0,
        })
    }

    /// Schaltet den Wandler ein und startet die laufende Messung über DMA1.
    /// Der Wandler muss dafür aus sein; bei laufender Messung passiert nichts
    /// und `start` meldet `false`.
    ///
    /// Reihenfolge wie in C (`adcInit` in adc_stm32g4xx.c:260-545 mit
    /// `HAL_ADC_Init`, `HAL_ADCEx_Calibration_Start`, `HAL_ADC_ConfigChannel`,
    /// `HAL_ADC_Start_DMA`): Takte an, Tiefschlaf verlassen, Spannungsregler
    /// ein und mindestens 20 µs warten, Abgleich, Kanäle und DMA einstellen,
    /// einschalten, starten. Jedes Warten auf ein Bit endet nach
    /// `TIMEOUT_US`; läuft eine Frist ab, bleibt der Wandler aus und `start`
    /// meldet `false`. `clock` liefert die Zeit für die Wartezeiten.
    ///
    /// Wandler 1 zuerst starten: Die gemeinsamen Register (interne Messpfade)
    /// lassen sich nur ändern, solange kein Wandler der Gruppe läuft.
    ///
    /// C: `adcInit` in src/platform/STM32/adc_stm32g4xx.c:260-545
    pub fn start(&mut self, clock: &impl Clock) -> bool {
        let m = &self.mmio;
        let base = self.base;
        if m.read(base + ADC_CR) & ADC_CR_ADEN != 0 {
            return false;
        }
        // Taktquelle SYSCLK; nach dem Reset hat der Wandler keinen Takt.
        // C: `Adc12ClockSelection`, `Adc345ClockSelection` (system_stm32g4xx.c:455-456)
        let (select, sysclk) = if self.device <= 2 {
            (RCC_CCIPR_ADC12SEL, RCC_CCIPR_ADC12SEL_SYSCLK)
        } else {
            (RCC_CCIPR_ADC345SEL, RCC_CCIPR_ADC345SEL_SYSCLK)
        };
        m.modify(RCC_CCIPR, select, sysclk);
        // Takte: Wandler, DMA1 und DMAMUX1.
        // C: `RCC_ClockCmd` in adc_stm32g4xx.c:315 und `dmaEnable` in :463
        m.modify(
            RCC_AHB2ENR,
            0,
            if self.device <= 2 {
                RCC_AHB2ENR_ADC12
            } else {
                RCC_AHB2ENR_ADC345
            },
        );
        m.modify(RCC_AHB1ENR, 0, RCC_AHB1ENR_DMA1 | RCC_AHB1ENR_DMAMUX1);

        // Tiefschlaf verlassen, Spannungsregler ein, mindestens 20 µs warten.
        // C: `LL_ADC_DisableDeepPowerDown` und `LL_ADC_EnableInternalRegulator`
        // in HAL_ADC_Init (stm32g4xx_hal_adc.c)
        m.modify(base + ADC_CR, ADC_CR_DEEPPWD, 0);
        m.modify(base + ADC_CR, 0, ADC_CR_ADVREGEN);
        wait_us(clock, REGULATOR_US);

        // Gemeinsamer Takt: asynchron durch 4.
        // C: `ADC_CLOCK_ASYNC_DIV4` in adcInitDevice (adc_stm32g4xx.c:210)
        m.modify(
            self.common + ADC_COMMON_CCR,
            ADC_CCR_CKMODE | ADC_CCR_PRESC,
            ADC_CCR_PRESC_DIV4,
        );

        // 12 Bit, rechtsbündig, Software-Start, fortlaufend, Überlauf
        // überschreibt, DMA im Kreis. C: `hadc->Init` in adcInitDevice
        // (adc_stm32g4xx.c:211-232)
        m.modify(base + ADC_CFGR, CFGR_MASK, CFGR_WERT);

        // Abgleich single-ended und auf sein Ende warten.
        // C: `HAL_ADCEx_Calibration_Start` in adcInitDevice (adc_stm32g4xx.c:234)
        m.modify(base + ADC_CR, ADC_CR_ADCALDIF, ADC_CR_ADCAL);
        if !wait_bit(m, clock, base + ADC_CR, ADC_CR_ADCAL, 0) {
            return false;
        }

        self.configure_channels();

        // DMA: Anforderung des Wandlers auf den Kanal routen, Kanal einstellen.
        // C: `DmaHandle.Init` und DMAMUX in adc_stm32g4xx.c:404-470
        let Some(request) = dma_request(self.device) else {
            return false;
        };
        m.modify(self.dma_mux(), DMAMUX_REQ_MASK, u32::from(request));
        if !self.configure_dma() {
            return false;
        }

        // Einschalten und auf Bereitschaft warten.
        // C: `ADC_Enable` in HAL_ADC_Start_DMA (stm32g4xx_hal_adc.c)
        m.modify(base + ADC_CR, 0, ADC_CR_ADEN);
        if !wait_bit(m, clock, base + ADC_ISR, ADC_ISR_ADRDY, ADC_ISR_ADRDY) {
            // Wandler wieder ausschalten.
            m.modify(base + ADC_CR, 0, ADC_CR_ADDIS);
            return false;
        }

        // Merker löschen, DMA-Anforderung an, Kanal und Wandler starten.
        // C: `HAL_ADC_Start_DMA` (stm32g4xx_hal_adc.c)
        m.write(base + ADC_ISR, ADC_ISR_EOC | ADC_ISR_EOS | ADC_ISR_OVR);
        m.modify(base + ADC_CFGR, 0, ADC_CFGR_DMAEN);
        self.enable_dma();
        m.modify(base + ADC_CR, 0, ADC_CR_ADSTART);
        true
    }

    /// Stellt Abtastzeit und Folgeplatz je Kanal ein; auf Wandler 1 auch die
    /// internen Messpfade.
    ///
    /// C: `HAL_ADC_ConfigChannel` in der Schleife von `adcInit`
    /// (adc_stm32g4xx.c:371-392) mit `ADC_SAMPLETIME_640CYCLES_5`,
    /// `ADC_SINGLE_ENDED` und `ADC_OFFSET_NONE`
    fn configure_channels(&self) {
        let m = &self.mmio;
        let base = self.base;
        let mut difsel = 0u32;
        for (rank, channel) in self
            .sequence
            .iter()
            .enumerate()
            .take(usize::from(self.count))
        {
            let channel = u32::from(*channel);
            difsel |= 1 << channel;
            // 640,5 Takte Abtastzeit; Kanal 0..9 in SMPR1, 10..18 in SMPR2.
            let (register, shift) = if channel < 10 {
                (base + ADC_SMPR1, 3 * channel)
            } else {
                (base + ADC_SMPR2, 3 * (channel - 10))
            };
            m.modify(register, 0x7 << shift, SAMPLE_TIME << shift);
            // Folgeplatz: Rank 1..4 in SQR1 ab Bit 6, Rank 5..8 in SQR2 ab Bit 0.
            let (register, shift) = if rank < 4 {
                (base + ADC_SQR1, 6 + 6 * (rank as u32))
            } else {
                (base + ADC_SQR1 + 4, 6 * (rank as u32 - 4))
            };
            m.modify(register, 0x1F << shift, channel << shift);
        }
        // Länge der Folge: L = count − 1 in SQR1 Bits 0..3.
        m.modify(base + ADC_SQR1, 0xF, u32::from(self.count - 1));
        // Alle Kanäle single-ended.
        m.modify(base + ADC_DIFSEL, difsel, 0);
        // Interne Messpfade nur auf Wandler 1.
        // C: `LL_ADC_SetCommonPathInternalCh` in HAL_ADC_ConfigChannel
        // (stm32g4xx_hal_adc.c)
        if self.device == 1 {
            m.modify(
                self.common + ADC_COMMON_CCR,
                0,
                ADC_CCR_VREFEN | ADC_CCR_VSENSEEN,
            );
        }
    }

    /// `CCR` des DMA-Kanals: `DMA1_CH1_CCR + 0x14 * (Kanal − 1)`.
    /// C: Registerlayout `DMA_Channel_TypeDef` (stm32g474xx.h)
    fn dma_ccr(&self) -> u32 {
        DMA1_CH1_CCR + 0x14 * u32::from(self.dma_channel - 1)
    }

    /// DMAMUX-Kanal zum DMA-Kanal: `DMAMUX_DMA1_CH1_CCR + 4 * (Kanal − 1)`.
    /// C: Registerlayout `DMAMUX_Channel_TypeDef` (stm32g474xx.h)
    fn dma_mux(&self) -> u32 {
        DMAMUX_DMA1_CH1_CCR + 4 * u32::from(self.dma_channel - 1)
    }

    /// Verschiebung des 4-Bit-Merkelfelds des Kanals in `DMA1_ISR`/`DMA1_IFCR`.
    /// C: Registerlayout `DMA_TypeDef` (stm32g474xx.h)
    fn dma_shift(&self) -> u32 {
        4 * u32::from(self.dma_channel - 1)
    }

    /// Stellt den DMA-Kanal ein, ohne ihn einzuschalten.
    /// `false`: Der Kanal lässt sich nicht anhalten.
    ///
    /// C: `HAL_DMA_Init` in adc_stm32g4xx.c:466-468
    fn configure_dma(&self) -> bool {
        let m = &self.mmio;
        let ccr = self.dma_ccr();
        m.write(ccr, 0);
        if !m.wait(ccr, DMA_CR_EN, 0, STOP_POLLS) {
            return false;
        }
        // Merker des Kanals löschen; `DMA1_IFCR` direkt schreiben.
        m.write(DMA1_IFCR, DMA_FLAGS << self.dma_shift());
        m.write(ccr + 4, u32::from(self.count)); // CNDTR
        m.write(ccr + 8, self.base + ADC_DR); // CPAR
        m.write(ccr + 12, self.buffer); // CMAR
        m.write(ccr, DMA_CCR_WERT);
        true
    }

    /// Schaltet den eingestellten DMA-Kanal ein.
    ///
    /// C: `HAL_DMA_Start_IT` in `HAL_ADC_Start_DMA` (stm32g4xx_hal_adc.c)
    fn enable_dma(&self) {
        let ccr = self.dma_ccr();
        self.mmio.write(ccr, DMA_CCR_WERT | DMA_CR_EN);
    }

    /// Rohwert des externen Eingangs `index` aus dem Puffer; 0, wenn es den
    /// Eingang nicht gibt.
    ///
    /// C: `adcGetChannelValues` in adc_stm32g4xx.c:547-556
    pub fn value(&self, index: usize) -> u16 {
        if index >= usize::from(self.external) {
            return 0;
        }
        read_u16(&self.mmio, self.buffer.wrapping_add(2 * index as u32))
    }

    /// Setzt die Messung fort, wenn ein Wert verloren ging (OVR): Wandler
    /// anhalten, Kanal neu einstellen, Merker löschen, neu starten. Ohne
    /// Anhalten nimmt der Chip die Änderung an `DMAEN` nicht an (RM0440: nur bei
    /// ADSTART = 0), und die Reihenfolge im Puffer bliebe verschoben. Hält er
    /// nicht an, bleibt der Merker stehen und der nächste Aufruf versucht es wieder.
    ///
    /// C: Auf dem G4 prüft das Original den Überlauf nicht (adc_stm32g4xx.c:482-545).
    pub fn supervise(&mut self) {
        let base = self.base;
        let m = &self.mmio;
        if m.read(base + ADC_ISR) & ADC_ISR_OVR == 0 {
            return;
        }
        self.overruns = self.overruns.wrapping_add(1);
        if m.read(base + ADC_CR) & ADC_CR_ADSTART != 0 {
            m.modify(base + ADC_CR, 0, ADC_CR_ADSTP);
        }
        if !m.wait(base + ADC_CR, ADC_CR_ADSTART | ADC_CR_ADSTP, 0, STOP_POLLS) {
            return;
        }
        m.modify(base + ADC_CFGR, ADC_CFGR_DMAEN, 0);
        if self.configure_dma() {
            m.write(base + ADC_ISR, ADC_ISR_EOC | ADC_ISR_EOS | ADC_ISR_OVR);
            m.modify(base + ADC_CFGR, 0, ADC_CFGR_DMAEN);
            self.enable_dma();
            m.modify(base + ADC_CR, 0, ADC_CR_ADSTART);
        }
    }

    /// Auf dem G4 laufen die internen Kanäle in der regelmässigen Folge mit;
    /// es gibt keine einzelne interne Messung, auf die zu warten wäre.
    ///
    /// C: `adcInternalIsBusy` in adc_stm32g4xx.c:482 (dort immer `false`)
    pub fn internal_busy(&self) -> bool {
        false
    }

    /// Nichts zu starten: die internen Kanäle laufen mit der Folge.
    ///
    /// C: `adcInternalStartConversion` in adc_stm32g4xx.c:487 (dort leer)
    pub fn start_internal(&self) {}

    /// Letzte Rohwerte der Referenz und des Temperatursensors aus dem Puffer.
    /// Auf Wandler 1 liegen sie hinter den externen Eingängen, Temperatur
    /// zuerst (Quellenordnung `adcSource_e` in C); auf anderen Wandlern (0, 0).
    ///
    /// C: `adcInternalRead` in adc_stm32g4xx.c:495-512
    pub fn internal(&self) -> (u16, u16) {
        if self.device != 1 {
            return (0, 0);
        }
        let at = u32::from(self.external);
        let temperature = read_u16(&self.mmio, self.buffer.wrapping_add(2 * at));
        let vrefint = read_u16(&self.mmio, self.buffer.wrapping_add(2 * at + 2));
        (vrefint, temperature)
    }
}
