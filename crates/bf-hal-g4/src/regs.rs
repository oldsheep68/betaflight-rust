// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, lib/main/STM32G4/Drivers/CMSIS/Device/ST/STM32G4xx/Include/stm32g474xx.h
//! Registeradressen und Bits. Verglichen mit `stm32-metapac` 21 (`stm32g473ce`).
//! Adressen der GPIO-Ports stehen nur in `gpio`.

/// Automatische Nachregelung des HSI48 auf den USB-Rahmentakt.
pub const CRS_CR: u32 = 0x4000_2000;
pub const CRS_CR_CEN: u32 = 1 << 5;
pub const CRS_CR_AUTOTRIMEN: u32 = 1 << 6;
/// RELOAD Bits 0–15, FELIM 16–23, SYNCDIV 24–26, SYNCSRC 28–29 (2 = USB), SYNCPOL 31.
pub const CRS_CFGR: u32 = 0x4000_2004;

/// Backup-Register 0, weitere in Schritten von 4 Byte.
pub const TAMP_BKP0R: u32 = 0x4000_2500;

pub const PWR_CR1: u32 = 0x4000_7000;
/// Schreibzugriff auf den batteriegepufferten Bereich.
pub const PWR_CR1_DBP: u32 = 1 << 8;
pub const PWR_CR3: u32 = 0x4000_7008;
/// 1: Pull-down der USB-C-Logik an PB4 aus.
pub const PWR_CR3_UCPD_DBDIS: u32 = 1 << 14;
pub const PWR_CR5: u32 = 0x4000_7080;
/// 0: Spannungsbereich 1 mit Boost (über 150 MHz nötig).
pub const PWR_CR5_R1MODE: u32 = 1 << 8;

/// MEM_MODE Bits 0–2: 1 = ROM-Bootloader an Adresse 0.
pub const SYSCFG_MEMRMP: u32 = 0x4001_0000;
/// Weitere drei in Schritten von 4 Byte.
pub const SYSCFG_EXTICR1: u32 = 0x4001_0008;

pub const EXTI_IMR1: u32 = 0x4001_0400;
pub const EXTI_RTSR1: u32 = 0x4001_0408;
pub const EXTI_FTSR1: u32 = 0x4001_040C;
/// 1 schreiben löscht.
pub const EXTI_PR1: u32 = 0x4001_0414;

pub const SPI1_CR1: u32 = 0x4001_3000;
pub const SPI1_CR2: u32 = 0x4001_3004;
pub const SPI_CR2_RXDMAEN: u32 = 1 << 0;
pub const SPI_CR2_TXDMAEN: u32 = 1 << 1;
/// DS Bits 8–11: 7 = 8 Bit.
pub const SPI_CR2_DS_8BIT: u32 = 7 << 8;
/// RXNE schon ab einem Byte.
pub const SPI_CR2_FRXTH: u32 = 1 << 12;
pub const SPI1_SR: u32 = 0x4001_3008;
pub const SPI_SR_RXNE: u32 = 1 << 0;
pub const SPI_SR_TXE: u32 = 1 << 1;
pub const SPI_SR_OVR: u32 = 1 << 6;
pub const SPI_SR_BSY: u32 = 1 << 7;
/// Nur mit 8-Bit-Zugriffen, sonst sendet der Chip zwei Byte.
pub const SPI1_DR: u32 = 0x4001_300C;

/// Basisadressen der fünf Wandler; zwischen ADC2 und ADC3 liegt der
/// gemeinsame Block, darum ist das Raster nicht gleichmässig.
/// Aus `stm32-metapac` 21, `src/chips/stm32g473ce/pac.rs` (ADC1..ADC5).
pub const ADC1_BASE: u32 = 0x5000_0000;
pub const ADC2_BASE: u32 = 0x5000_0100;
pub const ADC3_BASE: u32 = 0x5000_0400;
pub const ADC4_BASE: u32 = 0x5000_0500;
pub const ADC5_BASE: u32 = 0x5000_0600;
/// Gemeinsame Register der Wandler 1 und 2 bzw. 3 bis 5.
pub const ADC12_COMMON: u32 = 0x5000_0300;
pub const ADC345_COMMON: u32 = 0x5000_0700;

/// Register je Wandler als Offset zur Basis. Aus `stm32-metapac` 21,
/// `src/peripherals/adc_g4.rs`.
pub const ADC_ISR: u32 = 0x00;
pub const ADC_CR: u32 = 0x08;
pub const ADC_CFGR: u32 = 0x0C;
pub const ADC_SMPR1: u32 = 0x14;
pub const ADC_SMPR2: u32 = 0x18;
pub const ADC_SQR1: u32 = 0x30;
pub const ADC_DR: u32 = 0x40;
pub const ADC_DIFSEL: u32 = 0xB0;
/// `CCR` bei den gemeinsamen Registern (`ADC12_COMMON`/`ADC345_COMMON` + 0x08).
pub const ADC_COMMON_CCR: u32 = 0x08;

/// Bits in `ISR`; Merker löschen mit einer geschriebenen 1.
/// Aus `stm32g474xx.h` (`ADC_ISR_*_Pos`).
pub const ADC_ISR_ADRDY: u32 = 1 << 0;
pub const ADC_ISR_EOC: u32 = 1 << 2;
pub const ADC_ISR_EOS: u32 = 1 << 3;
pub const ADC_ISR_OVR: u32 = 1 << 4;
/// Bits in `CR`. ADEN, ADDIS, ADSTART, ADCAL sind "read-set": eine
/// geschriebene 1 setzt, eine 0 lässt den Bitstand.
pub const ADC_CR_ADEN: u32 = 1 << 0;
pub const ADC_CR_ADDIS: u32 = 1 << 1;
pub const ADC_CR_ADSTART: u32 = 1 << 2;
/// Laufende Messung anhalten; der Chip löscht das Bit, sobald sie steht. C: `ADC_CR_ADSTP`
pub const ADC_CR_ADSTP: u32 = 1 << 4;
pub const ADC_CR_ADVREGEN: u32 = 1 << 28;
pub const ADC_CR_DEEPPWD: u32 = 1 << 29;
pub const ADC_CR_ADCALDIF: u32 = 1 << 30;
pub const ADC_CR_ADCAL: u32 = 1 << 31;
/// Bits in `CFGR`: RES Bits 3–4 (0 = 12 Bit), EXTSEL Bits 5–9, EXTEN Bits 10–11
/// (0 = Software-Start), AUTODLY Bit 14, ALIGN Bit 15 (0 = rechtsbündig),
/// DISCEN Bit 16.
pub const ADC_CFGR_DMAEN: u32 = 1 << 0;
pub const ADC_CFGR_DMACFG: u32 = 1 << 1;
pub const ADC_CFGR_RES: u32 = 0x3 << 3;
pub const ADC_CFGR_EXTSEL: u32 = 0x1F << 5;
pub const ADC_CFGR_EXTEN: u32 = 0x3 << 10;
pub const ADC_CFGR_OVRMOD: u32 = 1 << 12;
pub const ADC_CFGR_CONT: u32 = 1 << 13;
pub const ADC_CFGR_AUTDLY: u32 = 1 << 14;
pub const ADC_CFGR_ALIGN: u32 = 1 << 15;
pub const ADC_CFGR_DISCEN: u32 = 1 << 16;
/// Bits im gemeinsamen `CCR`: CKMODE Bits 16–17 (0 = asynchroner Takt),
/// PRESC Bits 18–21 (2 = Teiler 4), VREFEN Bit 22, VSENSEEN Bit 23.
pub const ADC_CCR_CKMODE: u32 = 0x3 << 16;
pub const ADC_CCR_PRESC: u32 = 0xF << 18;
pub const ADC_CCR_PRESC_DIV4: u32 = 2 << 18;
pub const ADC_CCR_VREFEN: u32 = 1 << 22;
pub const ADC_CCR_VSENSEEN: u32 = 1 << 23;

/// `DMA1_ISR`: je Kanal 4 Bit, Kanal 1 ab Bit 0: GIF, TCIF, HTIF, TEIF.
pub const DMA1_ISR: u32 = 0x4002_0000;
pub const DMA1_IFCR: u32 = 0x4002_0004;
/// Kanal 1; je Kanal 0x14 weiter. Reihenfolge: CCR, CNDTR, CPAR, CMAR.
pub const DMA1_CH1_CCR: u32 = 0x4002_0008;
/// DMAMUX-Kanal zu DMA1-Kanal 1; je Kanal 4 Byte weiter. DMAREQ_ID Bits 0–6.
pub const DMAMUX_DMA1_CH1_CCR: u32 = 0x4002_0800;
/// Bits im `CCR` der DMA-Kanäle. Aus `stm32-metapac` 21, `src/peripherals/bdma_v1.rs`.
pub const DMA_CR_EN: u32 = 1 << 0;
/// Fertig- und Fehler-Interrupt. C: `DMA_CCR_TCIE`/`DMA_CCR_TEIE`
/// (stm32g474xx.h:3422,3428).
pub const DMA_CR_TCIE: u32 = 1 << 1;
pub const DMA_CR_TEIE: u32 = 1 << 3;
/// Richtung: 1 = Speicher zur Peripherie. C: `DMA_CCR_DIR` (stm32g474xx.h:3431).
pub const DMA_CR_DIR: u32 = 1 << 4;
pub const DMA_CR_CIRC: u32 = 1 << 5;
pub const DMA_CR_MINC: u32 = 1 << 7;
/// PSIZE Bits 8–9, MSIZE Bits 10–11: 1 = 16 Bit, 2 = 32 Bit.
pub const DMA_CR_PSIZE_16: u32 = 1 << 8;
pub const DMA_CR_PSIZE_32: u32 = 2 << 8;
pub const DMA_CR_MSIZE_16: u32 = 1 << 10;
pub const DMA_CR_MSIZE_32: u32 = 2 << 10;
/// PL Bits 12–13: 1 = mittlere Priorität, 2 = hohe, 3 = höchste.
/// C: `DMA_CCR_PL_0`/`PL_1`/`PL` (stm32g474xx.h:3458-3461).
pub const DMA_CR_PL_MEDIUM: u32 = 1 << 12;
pub const DMA_CR_PL_HIGH: u32 = 2 << 12;
pub const DMA_CR_PL_VERY_HIGH: u32 = 3 << 12;

/// `DMA2_ISR`: je Kanal 4 Bit, Kanal 1 ab Bit 0: GIF, TCIF, HTIF, TEIF.
pub const DMA2_ISR: u32 = 0x4002_0400;
pub const DMA2_IFCR: u32 = 0x4002_0404;
/// Kanal 1; je Kanal 0x14 weiter. Reihenfolge: CCR, CNDTR, CPAR, CMAR.
pub const DMA2_CH1_CCR: u32 = 0x4002_0408;
/// DMAMUX-Kanal zu DMA2-Kanal 1; je Kanal 4 Byte weiter. DMAREQ_ID Bits 0–6.
pub const DMAMUX_DMA2_CH1_CCR: u32 = 0x4002_0820;
pub const DMAMUX_SPI1_RX: u32 = 10;
pub const DMAMUX_SPI1_TX: u32 = 11;

/// Basisadressen der Timer 1 und 8. C: `TIM1_BASE`/`TIM8_BASE`
/// (stm32g474xx.h:1223,1225): APB2PERIPH_BASE + 0x2C00 bzw. + 0x3400.
pub const TIM1_BASE: u32 = 0x4001_2C00;
pub const TIM8_BASE: u32 = 0x4001_3400;

/// Register eines Timers als Offset zur Basis. Aus `TIM_TypeDef`
/// (stm32g474xx.h:862-894); DCR und DMAR liegen auf dem G4 bei 0x3DC/0x3E0.
pub const TIM_CR1: u32 = 0x00;
pub const TIM_CR2: u32 = 0x04;
pub const TIM_DIER: u32 = 0x0C;
pub const TIM_EGR: u32 = 0x14;
pub const TIM_CCMR1: u32 = 0x18;
pub const TIM_CCER: u32 = 0x20;
pub const TIM_CNT: u32 = 0x24;
pub const TIM_PSC: u32 = 0x28;
pub const TIM_ARR: u32 = 0x2C;
pub const TIM_RCR: u32 = 0x30;
pub const TIM_CCR1: u32 = 0x34;
/// Bits in `CR1`. C: `TIM_CR1_CEN`/`TIM_CR1_ARPE` (stm32g474xx.h:14594,14616).
pub const TIM_CR1_CEN: u32 = 1 << 0;
pub const TIM_CR1_ARPE: u32 = 1 << 7;
/// Update-Ereignis in `EGR`. C: `TIM_EGR_UG` (stm32g474xx.h:14872).
pub const TIM_EGR_UG: u32 = 1 << 0;
/// DMA-Anforderung der Kanäle 1 bis 4 in `DIER`, Kanal 1 ab Bit 9.
/// C: `TIM_DIER_CC1DE`..`CC4DE` (stm32g474xx.h:14778-14788).
pub const TIM_DIER_CC1DE: u32 = 1 << 9;

pub const RCC_CR: u32 = 0x4002_1000;
pub const RCC_CR_HSION: u32 = 1 << 8;
pub const RCC_CR_HSIRDY: u32 = 1 << 10;
pub const RCC_CR_HSEON: u32 = 1 << 16;
pub const RCC_CR_HSERDY: u32 = 1 << 17;
pub const RCC_CR_PLLON: u32 = 1 << 24;
pub const RCC_CR_PLLRDY: u32 = 1 << 25;
/// SW Bits 0–1, SWS 2–3 (1 HSI, 3 PLL), HPRE 4–7, PPRE1 8–10, PPRE2 11–13.
pub const RCC_CFGR: u32 = 0x4002_1008;
/// PLLSRC Bits 0–1 (2 HSI, 3 HSE), PLLM − 1 Bits 4–7, PLLN 8–14, PLLREN 24, PLLR 25–26 (0 = Teiler 2).
pub const RCC_PLLCFGR: u32 = 0x4002_100C;
pub const RCC_APB1RSTR1: u32 = 0x4002_1038;
pub const RCC_APB2RSTR: u32 = 0x4002_1040;
pub const RCC_AHB1ENR: u32 = 0x4002_1048;
pub const RCC_AHB1ENR_DMA1: u32 = 1 << 0;
pub const RCC_AHB1ENR_DMA2: u32 = 1 << 1;
pub const RCC_AHB1ENR_DMAMUX1: u32 = 1 << 2;
/// GPIO-Ports: Bit = Portnummer. Dazu ADC12 (Bit 13) und ADC345 (Bit 14).
pub const RCC_AHB2ENR: u32 = 0x4002_104C;
pub const RCC_AHB2ENR_ADC12: u32 = 1 << 13;
pub const RCC_AHB2ENR_ADC345: u32 = 1 << 14;
/// Freigabe in `RCC_APB1ENR1`, Reset an derselben Stelle in `RCC_APB1RSTR1`.
pub const RCC_APB1ENR1: u32 = 0x4002_1058;
pub const RCC_APB1_CRS: u32 = 1 << 8;
pub const RCC_APB1_RTCAPB: u32 = 1 << 10;
/// Serielle Schnittstellen USART2..UART5.
pub const RCC_APB1ENR1_USART2: u32 = 1 << 17;
pub const RCC_APB1ENR1_USART3: u32 = 1 << 18;
pub const RCC_APB1ENR1_UART4: u32 = 1 << 19;
pub const RCC_APB1ENR1_UART5: u32 = 1 << 20;
pub const RCC_APB1_USB: u32 = 1 << 23;
pub const RCC_APB1_PWR: u32 = 1 << 28;
/// Freigabe in `RCC_APB2ENR`, Reset an derselben Stelle in `RCC_APB2RSTR`.
pub const RCC_APB2ENR: u32 = 0x4002_1060;
pub const RCC_APB2_SYSCFG: u32 = 1 << 0;
/// Takt der Timer 1 und 8. C: `RCC_APB2ENR_TIM1EN`/`TIM8EN`
/// (stm32g474xx.h:12252,12258).
pub const RCC_APB2ENR_TIM1EN: u32 = 1 << 11;
pub const RCC_APB2ENR_TIM8EN: u32 = 1 << 13;
pub const RCC_APB2_SPI1: u32 = 1 << 12;
/// Serielle Schnittstelle USART1.
pub const RCC_APB2ENR_USART1: u32 = 1 << 14;
pub const RCC_CCIPR: u32 = 0x4002_1088;
/// 0: USB aus HSI48.
pub const RCC_CCIPR_CLK48SEL: u32 = 3 << 26;
/// Taktquelle je serieller Schnittstelle, 2 Bits; 0 = PCLK.
pub const RCC_CCIPR_USART1SEL: u32 = 3;
/// Taktquelle der Wandler 1/2 und 3/4/5; 2 = SYSCLK, nach dem Reset 0 = kein Takt.
/// C: `RCC_CCIPR_ADC12SEL`, `RCC_CCIPR_ADC345SEL` (stm32g474xx.h:12572-12582)
pub const RCC_CCIPR_ADC12SEL: u32 = 3 << 28;
pub const RCC_CCIPR_ADC12SEL_SYSCLK: u32 = 2 << 28;
pub const RCC_CCIPR_ADC345SEL: u32 = 3 << 30;
pub const RCC_CCIPR_ADC345SEL_SYSCLK: u32 = 2 << 30;
pub const RCC_CCIPR_USART2SEL: u32 = 3 << 2;
pub const RCC_CCIPR_USART3SEL: u32 = 3 << 4;
pub const RCC_CCIPR_UART4SEL: u32 = 3 << 6;
pub const RCC_CCIPR_UART5SEL: u32 = 3 << 8;
pub const RCC_BDCR: u32 = 0x4002_1090;
pub const RCC_BDCR_RTCEN: u32 = 1 << 15;
pub const RCC_CSR: u32 = 0x4002_1094;
/// Löscht die Reset-Merker.
pub const RCC_CSR_RMVF: u32 = 1 << 23;
pub const RCC_CSR_SFTRSTF: u32 = 1 << 28;
pub const RCC_CRRCR: u32 = 0x4002_1098;
pub const RCC_CRRCR_HSI48ON: u32 = 1 << 0;
pub const RCC_CRRCR_HSI48RDY: u32 = 1 << 1;

pub const FLASH_ACR: u32 = 0x4002_2000;
pub const FLASH_ACR_ICEN: u32 = 1 << 9;
pub const FLASH_ACR_DCEN: u32 = 1 << 10;
pub const FLASH_ACR_ICRST: u32 = 1 << 11;
pub const FLASH_ACR_DCRST: u32 = 1 << 12;
pub const FLASH_KEYR: u32 = 0x4002_2008;
/// Merker löschen durch Schreiben einer 1.
pub const FLASH_SR: u32 = 0x4002_2010;
pub const FLASH_SR_EOP: u32 = 1 << 0;
pub const FLASH_SR_WRPERR: u32 = 1 << 4;
/// OPERR, PROGERR, WRPERR, PGAERR, SIZERR, PGSERR, MISERR, FASTERR, RDERR, OPTVERR.
pub const FLASH_SR_ERRORS: u32 = 0xC3FA;
pub const FLASH_SR_BSY: u32 = 1 << 16;
pub const FLASH_CR: u32 = 0x4002_2014;
pub const FLASH_CR_PG: u32 = 1 << 0;
pub const FLASH_CR_PER: u32 = 1 << 1;
/// Seitennummer ab Bit 3.
pub const FLASH_CR_PNB: u32 = 0x7F << 3;
pub const FLASH_CR_BKER: u32 = 1 << 11;
pub const FLASH_CR_STRT: u32 = 1 << 16;
pub const FLASH_CR_LOCK: u32 = 1 << 31;
pub const FLASH_OPTR: u32 = 0x4002_2020;
/// 1: zwei Bänke mit 2-KiB-Seiten, 0: eine Bank mit 4-KiB-Seiten.
pub const FLASH_OPTR_DBANK: u32 = 1 << 22;

/// Endpunkt 0, je Endpunkt 4 Byte weiter, acht Endpunkte.
pub const USB_EP0R: u32 = 0x4000_5C00;
/// Ein Paket vom PC ist angekommen.
pub const USB_EPR_CTR_RX: u32 = 1 << 15;
pub const USB_ISTR: u32 = 0x4000_5C44;
pub const USB_ISTR_RESET: u32 = 1 << 10;
pub const USB_ISTR_SUSP: u32 = 1 << 11;
pub const USB_ISTR_WKUP: u32 = 1 << 12;
/// Eine Übertragung ist fertig.
pub const USB_ISTR_CTR: u32 = 1 << 15;

/// Chip-ID, drei Worte. C: `UID_BASE` (stm32g474xx.h:1328).
pub const UID_BASE: u32 = 0x1FFF_7590;

/// Werksabgleich von Referenz und Temperatursensor, je 16 Bit.
/// C: `VREFINT_CAL_ADDR`, `TEMPSENSOR_CAL1_ADDR`, `TEMPSENSOR_CAL2_ADDR`
/// in `lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Inc/stm32g4xx_ll_adc.h:341-345`.
pub const CAL_VREFINT: u32 = 0x1FFF_75AA;
pub const CAL_TEMPERATURE_30: u32 = 0x1FFF_75A8;
pub const CAL_TEMPERATURE_110: u32 = 0x1FFF_75CA;
