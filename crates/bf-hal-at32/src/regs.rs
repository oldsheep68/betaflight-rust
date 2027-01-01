// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/startup/at32f435_437.h und lib/main/AT32F43x/drivers/inc
//! Registeradressen und Bits. Verglichen mit `at32f4xx-pac` 0.4.0.
//! Adressen der GPIO-Ports stehen nur in `gpio`.

/// `GCCFG` des OTGFS1. C: `gccfg_bit.vbusig`.
pub const OTGFS1_GCCFG: u32 = 0x5000_0038;
/// USB-Spannung an PA9 nicht beachten.
pub const OTGFS1_GCCFG_VBUSIG: u32 = 1 << 21;

/// Chip-ID, drei Worte. C: `MCU_ID1` bis `MCU_ID3` in `src/platform/AT32/cdc_desc.h`.
pub const MCU_ID1: u32 = 0x1FFF_F7E8;

pub const PWC_CTRL: u32 = 0x4000_7000;
/// Schreibzugriff auf den batteriegepufferten Bereich.
pub const PWC_CTRL_BPWEN: u32 = 1 << 8;
pub const PWC_LDOOV: u32 = 0x4000_7010;

pub const ERTC_WP: u32 = 0x4000_2824;
/// Backup-Register 0, weitere in Schritten von 4 Byte.
pub const ERTC_BPR0: u32 = 0x4000_2850;

pub const SPI1_CTRL1: u32 = 0x4001_3000;
pub const SPI1_CTRL2: u32 = 0x4001_3004;
pub const SPI1_CTRL2_DMAREN: u32 = 1 << 0;
pub const SPI1_CTRL2_DMATEN: u32 = 1 << 1;
pub const SPI1_STS: u32 = 0x4001_3008;
pub const SPI_STS_RDBF: u32 = 1 << 0;
pub const SPI_STS_TDBE: u32 = 1 << 1;
pub const SPI_STS_ROERR: u32 = 1 << 6;
pub const SPI_STS_BF: u32 = 1 << 7;
pub const SPI1_DT: u32 = 0x4001_300C;
pub const SPI1_CPOLY: u32 = 0x4001_3010;
pub const SPI1_I2SCTRL: u32 = 0x4001_301C;

/// `SCFG_EXINTC1`, weitere drei in Schritten von 4 Byte.
pub const SCFG_EXINTC1: u32 = 0x4001_3808;

pub const EXINT_INTEN: u32 = 0x4001_3C00;
/// Steigende Flanke.
pub const EXINT_POLCFG1: u32 = 0x4001_3C08;
/// Fallende Flanke.
pub const EXINT_POLCFG2: u32 = 0x4001_3C0C;
pub const EXINT_INTSTS: u32 = 0x4001_3C14;

pub const CRM_CTRL: u32 = 0x4002_3800;
pub const CRM_CTRL_HICKEN: u32 = 1 << 0;
pub const CRM_CTRL_HICKSTBL: u32 = 1 << 1;
pub const CRM_CTRL_HEXTEN: u32 = 1 << 16;
pub const CRM_CTRL_HEXTSTBL: u32 = 1 << 17;
pub const CRM_CTRL_PLLEN: u32 = 1 << 24;
pub const CRM_CTRL_PLLSTBL: u32 = 1 << 25;
/// ms Bits 0–3, ns Bits 6–14, fr Bits 16–18, Quelle HEXT Bit 22.
pub const CRM_PLLCFG: u32 = 0x4002_3804;
/// sclksel Bits 0–1, sclksts Bits 2–3, ahbdiv 4–7, apb1div 10–12, apb2div 13–15.
pub const CRM_CFG: u32 = 0x4002_3808;
pub const CRM_CLKINT: u32 = 0x4002_380C;
pub const CRM_AHBRST2: u32 = 0x4002_3814;
pub const CRM_APB2RST: u32 = 0x4002_3824;
/// Reset aller drei Wandler gemeinsam, Bit in `CRM_APB2RST`. C: `CRM_ADC_PERIPH_RESET`
/// in `at32f435_437_crm.h:303`.
pub const CRM_APB2RST_ADC: u32 = 1 << 8;
pub const CRM_AHBEN1: u32 = 0x4002_3830;
/// Takt von DMA1. C: `CRM_DMA1_PERIPH_CLOCK` in `at32f435_437_crm.h:113`.
pub const CRM_AHBEN1_DMA1: u32 = 1 << 22;
/// Takt von DMA2. C: `CRM_DMA2_PERIPH_CLOCK` in `at32f435_437_crm.h:114`.
pub const CRM_AHBEN1_DMA2: u32 = 1 << 24;
pub const CRM_AHBEN2: u32 = 0x4002_3834;
/// Gleiches Bit in `CRM_AHBRST2`.
pub const CRM_AHBEN2_OTGFS1: u32 = 1 << 7;
pub const CRM_APB1EN: u32 = 0x4002_3840;
pub const CRM_APB1EN_PWC: u32 = 1 << 28;
/// C: `CRM_APB1_USART2_PER_MASK` bis `CRM_APB1_UART8_PER_MASK` in
/// `at32f435_437_rcc_periph.h:55-67`, gegengeprüft mit RM AT32F435/437 Rev 2.06,
/// Register `CRM_APB1EN`.
pub const CRM_APB1EN_USART2: u32 = 1 << 17;
pub const CRM_APB1EN_USART3: u32 = 1 << 18;
pub const CRM_APB1EN_UART4: u32 = 1 << 19;
pub const CRM_APB1EN_UART5: u32 = 1 << 20;
pub const CRM_APB1EN_UART7: u32 = 1 << 30;
pub const CRM_APB1EN_UART8: u32 = 1 << 31;
pub const CRM_APB2EN: u32 = 0x4002_3844;
/// Takt der Wandler, je ein Bit. C: `CRM_ADC1_PERIPH_CLOCK` bis
/// `CRM_ADC3_PERIPH_CLOCK` in `at32f435_437_crm.h:156-158`.
pub const CRM_APB2EN_ADC1: u32 = 1 << 8;
pub const CRM_APB2EN_ADC2: u32 = 1 << 9;
pub const CRM_APB2EN_ADC3: u32 = 1 << 10;
/// Gleiches Bit in `CRM_APB2RST`.
pub const CRM_APB2EN_SPI1: u32 = 1 << 12;
pub const CRM_APB2EN_SCFG: u32 = 1 << 14;
/// C: `CRM_APB2_USART1_PER_MASK` und `CRM_APB2_USART6_PER_MASK` in
/// `at32f435_437_rcc_periph.h:71-72`, gegengeprüft mit RM AT32F435/437 Rev 2.06,
/// Register `CRM_APB2EN`.
pub const CRM_APB2EN_USART1: u32 = 1 << 4;
pub const CRM_APB2EN_USART6: u32 = 1 << 5;
pub const CRM_CTRLSTS: u32 = 0x4002_3874;
/// Reset-Merker löschen.
pub const CRM_CTRLSTS_RSTFC: u32 = 1 << 24;
pub const CRM_CTRLSTS_SWRSTF: u32 = 1 << 28;
/// Quelle des USB-Takts: `hick_to_usb`, 0 = PLL.
pub const CRM_MISC1: u32 = 0x4002_38A0;
/// auto_step_en Bits 4–5, usbdiv Bits 12–15.
pub const CRM_MISC2: u32 = 0x4002_38A4;

pub const FLASH_UNLOCK: u32 = 0x4002_3C04;
pub const FLASH_STS: u32 = 0x4002_3C0C;
pub const FLASH_STS_OBF: u32 = 1 << 0;
pub const FLASH_STS_PRGMERR: u32 = 1 << 2;
pub const FLASH_STS_EPPERR: u32 = 1 << 4;
pub const FLASH_STS_ODF: u32 = 1 << 5;
pub const FLASH_CTRL: u32 = 0x4002_3C10;
pub const FLASH_CTRL_FPRGM: u32 = 1 << 0;
pub const FLASH_CTRL_SECERS: u32 = 1 << 1;
pub const FLASH_CTRL_ERSTR: u32 = 1 << 6;
pub const FLASH_CTRL_OPLK: u32 = 1 << 7;
pub const FLASH_ADDR: u32 = 0x4002_3C14;
/// fdiv Bits 0–1.
pub const FLASH_DIVR: u32 = 0x4002_3C60;

/// `DMA2_STS`: je Kanal 4 Bit, Kanal 1 ab Bit 0: GL, FDT, HDT, DTERR.
pub const DMA2_STS: u32 = 0x4002_6600;
pub const DMA2_CLR: u32 = 0x4002_6604;
/// Kanal 1; je Kanal 0x14 weiter. Reihenfolge: CTRL, DTCNT, PADDR, MADDR.
pub const DMA2_CH1_CTRL: u32 = 0x4002_6608;
/// Bit 0 schaltet den DMAMUX ein.
pub const DMA2_MUXSEL: u32 = 0x4002_6700;
/// Kanal 1; je Kanal 4 Byte weiter. reqsel Bits 0–6.
pub const DMA2_MUXC1CTRL: u32 = 0x4002_6704;
pub const DMAMUX_SPI1_RX: u32 = 0x0A;
pub const DMAMUX_SPI1_TX: u32 = 0x0B;

/// ADC1; ADC2 und ADC3 folgen je 0x100 weiter. C: `ADC1_BASE` bis `ADC3_BASE`
/// in `at32f435_437.h:509-511` (APB2PERIPH_BASE = 0x4001_0000).
pub const ADC1_BASE: u32 = 0x4001_2000;
/// `STS` von ADC1, Offset 0x00. C: `at32f435_437_adc.h:414`.
pub const ADC1_STS: u32 = ADC1_BASE;
/// `CTRL1`, Offset 0x04. C: `at32f435_437_adc.h:433`.
pub const ADC1_CTRL1: u32 = ADC1_BASE + 0x04;
/// `CTRL2`, Offset 0x08. C: `at32f435_437_adc.h:460`.
pub const ADC1_CTRL2: u32 = ADC1_BASE + 0x08;
/// `SPT1`, Abtastzeiten der Kanäle 10 bis 18, Offset 0x0C. C: `at32f435_437_adc.h:490`.
pub const ADC1_SPT1: u32 = ADC1_BASE + 0x0C;
/// `SPT2`, Abtastzeiten der Kanäle 0 bis 9, Offset 0x10. C: `at32f435_437_adc.h:511`.
pub const ADC1_SPT2: u32 = ADC1_BASE + 0x10;
/// `OSQ1`, Folgenplätze 13 bis 16 und Länge, Offset 0x2C. C: `at32f435_437_adc.h:611`.
pub const ADC1_OSQ1: u32 = ADC1_BASE + 0x2C;
/// `OSQ2`, Folgenplätze 7 bis 12, Offset 0x30. C: `at32f435_437_adc.h:628`.
pub const ADC1_OSQ2: u32 = ADC1_BASE + 0x30;
/// `OSQ3`, Folgenplätze 1 bis 6, Offset 0x34. C: `at32f435_437_adc.h:646`.
pub const ADC1_OSQ3: u32 = ADC1_BASE + 0x34;
/// `ODT`, Ergebnis der gewöhnlichen Gruppe, Offset 0x4C. C: `at32f435_437_adc.h:733`.
pub const ADC1_ODT: u32 = ADC1_BASE + 0x4C;
/// `OVSP`, Übersampling, Offset 0x80. C: `at32f435_437_adc.h:748`.
pub const ADC1_OVSP: u32 = ADC1_BASE + 0x80;
/// Merker in `ADC1_STS`: 5 OCCO (Wert verpasst), 6 RDY (bereit).
/// C: `ADC_OCCO_FLAG`, `ADC_RDY_FLAG` in `at32f435_437_adc.h:70-71`.
pub const ADC_STS_OCCO: u32 = 1 << 5;
pub const ADC_STS_RDY: u32 = 1 << 6;
/// `SQEN` in `ADC1_CTRL1`: Folge mehrerer Kanäle. C: `at32f435_437_adc.h:444`.
pub const ADC_CTRL1_SQEN: u32 = 1 << 8;
/// `CRSEL` in `ADC1_CTRL1`, Bits 25:24; 0 = 12 Bit. C: `at32f435_437_adc.h:453`,
/// `ADC_RESOLUTION_12B` in `at32f435_437_adc.h:165`.
pub const ADC_CTRL1_CRSEL: u32 = 3 << 24;
/// Bits in `ADC1_CTRL2`. C: `at32f435_437_adc.h:467-484`.
pub const ADC_CTRL2_ADCEN: u32 = 1 << 0;
pub const ADC_CTRL2_RPEN: u32 = 1 << 1;
pub const ADC_CTRL2_ADCAL: u32 = 1 << 2;
pub const ADC_CTRL2_ADCALINIT: u32 = 1 << 3;
pub const ADC_CTRL2_OCDMAEN: u32 = 1 << 8;
pub const ADC_CTRL2_OCDRCEN: u32 = 1 << 9;
pub const ADC_CTRL2_DTALIGN: u32 = 1 << 11;
pub const ADC_CTRL2_OCSWTRG: u32 = 1 << 30;
/// Gemeinsame Register der Wandler (`ADCCOM`). C: `ADCCOM_BASE` in
/// `at32f435_437.h:512`, `adccom_type` in `at32f435_437_adc.h:786`.
pub const ADCCOM_BASE: u32 = 0x4001_2300;
/// `CCTRL`, Offset 0x04. C: `at32f435_437_adc.h:823`.
pub const ADCCOM_CCTRL: u32 = ADCCOM_BASE + 0x04;
/// `ADCDIV` in `ADCCOM_CCTRL`, Bits 19:16; 2 = HCLK/4. C: `at32f435_437_adc.h:836`,
/// `ADC_HCLK_DIV_4` in `at32f435_437_adc.h:88`.
pub const ADCCOM_CCTRL_ADCDIV: u32 = 0xF << 16;
pub const ADCCOM_CCTRL_ADCDIV4: u32 = 2 << 16;
/// `ITSrven` in `ADCCOM_CCTRL`: Temperatursensor und Referenz einschalten.
/// C: `at32f435_437_adc.h:839`.
pub const ADCCOM_CCTRL_ITSRVEN: u32 = 1 << 23;

/// `DMA1_STS`: je Kanal 4 Bit, Kanal 1 ab Bit 0: GL, FDT, HDT, DTERR.
/// C: `DMA1_BASE` in `at32f435_437.h:529`, `dma_type` in `at32f435_437_dma.h:416`.
pub const DMA1_STS: u32 = 0x4002_6400;
pub const DMA1_CLR: u32 = 0x4002_6404;
/// Kanal 1; je Kanal 0x14 weiter. Reihenfolge: CTRL, DTCNT, PADDR, MADDR.
/// C: `DMA1_CHANNEL1_BASE` in `at32f435_437.h:530`, `dma_channel_type`
/// in `at32f435_437_dma.h:576-627`.
pub const DMA1_CH1_CTRL: u32 = 0x4002_6408;
/// Bit 0 schaltet den DMAMUX ein (`tblsel`). C: `at32f435_437_dma.h:501-508`.
pub const DMA1_MUXSEL: u32 = 0x4002_6500;
/// Kanal 1; je Kanal 4 Byte weiter. reqsel Bits 0–6.
/// C: `DMA1MUX_CHANNEL1_BASE` in `at32f435_437.h:539`, `dmamux_channel_type`
/// in `at32f435_437_dma.h:638-655`.
pub const DMA1_MUXC1CTRL: u32 = 0x4002_6504;
/// Anforderungsnummern der Wandler am DMAMUX. C: `DMAMUX_DMAREQ_ID_ADC1` bis
/// `DMAMUX_DMAREQ_ID_ADC3` in `at32f435_437_dma.h:195-197`.
pub const DMAMUX_ADC1: u32 = 0x05;
pub const DMAMUX_ADC2: u32 = 0x24;
pub const DMAMUX_ADC3: u32 = 0x25;

/// Basis von DMA1. C: `DMA1_BASE` in `at32f435_437.h:494`.
pub const DMA1_BASE: u32 = 0x4002_6400;
/// Basis von DMA2. C: `DMA2_BASE` in `at32f435_437.h:517`.
pub const DMA2_BASE: u32 = 0x4002_6600;
/// Basis von TMR1. C: `TMR1_BASE` in `at32f435_437.h:481`.
pub const TMR1_BASE: u32 = 0x4001_0000;
/// Basis von TMR8. C: `TMR8_BASE` in `at32f435_437.h:480`.
pub const TMR8_BASE: u32 = 0x4001_0400;
/// Takt von TMR1 in `CRM_APB2EN`. C: `tmr1en` in `at32f435_437_crm.h:1216`.
pub const CRM_APB2EN_TMR1: u32 = 1 << 0;
/// Takt von TMR8 in `CRM_APB2EN`. C: `tmr8en` in `at32f435_437_crm.h:1217`.
pub const CRM_APB2EN_TMR8: u32 = 1 << 1;
/// Anforderung von TMR1 Kanal 1 am DMAMUX; Kanal 2 bis 4 folgen je +1.
/// C: `DMAMUX_DMAREQ_ID_TMR1_CH1` bis `DMAMUX_DMAREQ_ID_TMR1_CH4` in
/// `at32f435_437_dma.h:240-243`.
pub const DMAMUX_TMR1_CH1: u32 = 0x2A;
/// Anforderung von TMR8 Kanal 1 am DMAMUX; Kanal 2 bis 4 folgen je +1.
/// C: `DMAMUX_DMAREQ_ID_TMR8_CH1` bis `DMAMUX_DMAREQ_ID_TMR8_CH4` in
/// `at32f435_437_dma.h:247-250`.
pub const DMAMUX_TMR8_CH1: u32 = 0x31;
