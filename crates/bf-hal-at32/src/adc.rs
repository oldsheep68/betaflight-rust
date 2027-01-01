// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/adc_at32f43x.c
//! Analogwandler des AT32F435/F437: ADC1 wandelt die Eingänge und die internen
//! Kanäle (Temperatur, Referenz) in einer Folge im Kreis, ein Kanal von DMA1
//! trägt die Werte über den DMAMUX in einen Puffer.
//!
//! Anders als auf dem F405 laufen die internen Kanäle in derselben Folge mit,
//! darum ist `internal_busy` immer `false` und `start_internal` ohne Wirkung.
//! C: `adcInternalIsBusy` und `adcInternalStartConversion` in
//! src/platform/AT32/adc_at32f43x.c:445-457.

use bf_hal_api::clock::{micros_to_cycles, Clock};

use crate::gpio::Pin;
use crate::mmio::Mmio;
use crate::regs::{
    ADC1_CTRL1, ADC1_CTRL2, ADC1_ODT, ADC1_OSQ1, ADC1_OSQ3, ADC1_OVSP, ADC1_SPT1, ADC1_SPT2,
    ADC1_STS, ADCCOM_CCTRL, ADCCOM_CCTRL_ADCDIV, ADCCOM_CCTRL_ADCDIV4, ADCCOM_CCTRL_ITSRVEN,
    ADC_CTRL1_CRSEL, ADC_CTRL1_SQEN, ADC_CTRL2_ADCAL, ADC_CTRL2_ADCALINIT, ADC_CTRL2_ADCEN,
    ADC_CTRL2_DTALIGN, ADC_CTRL2_OCDMAEN, ADC_CTRL2_OCDRCEN, ADC_CTRL2_OCSWTRG, ADC_CTRL2_RPEN,
    ADC_STS_OCCO, ADC_STS_RDY, CRM_AHBEN1, CRM_AHBEN1_DMA1, CRM_APB2EN, CRM_APB2EN_ADC1,
    CRM_APB2RST, CRM_APB2RST_ADC, DMA1_CH1_CTRL, DMA1_CLR, DMA1_MUXC1CTRL, DMA1_MUXSEL,
    DMAMUX_ADC1,
};

/// Eingänge im Kreis. C: `ADC_EXTERNAL_COUNT`
pub const INPUTS: usize = 4;

/// Interne Kanäle an ADC1. C: `ADC_CHANNEL_TEMPSENSOR_ADC1` und `ADC_CHANNEL_VREFINT`
/// in src/platform/AT32/adc_at32f43x.c:94-95.
const CHANNEL_TEMPERATURE: u8 = 16;
const CHANNEL_VREFINT: u8 = 17;

/// Abtastzeit 640,5 Takte für alle Kanäle. C: `ADC_SAMPLETIME_640_5` in
/// src/platform/AT32/adc_at32f43x.c:308, Wert in at32f435_437_adc.h:218.
const SAMPLE_TIME: u32 = 7;

/// Zeitgrenze für jedes Warten auf ein Bit. In C fehlt sie
/// (src/platform/AT32/adc_at32f43x.c:417-422), Vorgabe der Aufgabe.
const WAIT_US: u32 = 1000;

/// `CTRL` des DMA-Kanals ohne CHEN: Kreisbetrieb, Speicher zählt, beide
/// Breiten Wort, tiefe Priorität, Richtung Wandler zu Speicher.
/// C: `dma_init_struct` in src/platform/AT32/adc_at32f43x.c:380-387, Bits in
/// at32f435_437_dma.h:583-596.
const DMA_CTRL_WERT: u32 = 1 << 5 | 1 << 7 | 2 << 8 | 2 << 10;
/// CHEN schaltet den DMA-Kanal ein. C: at32f435_437_dma.h:583.
const DMA_CHEN: u32 = 1;
/// Alle vier Merkerbits eines Kanals in `DMA1_STS`/`DMA1_CLR`.
const DMA_CH_FLAGS: u32 = 0xF;
/// Bits 0–6 in `DMA1_MUXC1CTRL`: Anfrageauswahl (reqsel).
const DMA_REQSEL: u32 = 0x7F;

/// Kanal von `pin` an Wandler `device` (1..3); `None`: Der Pin hat dort keinen Eingang.
/// C: `adcTagMap` in src/platform/AT32/adc_at32f43x.c:97-118
pub fn channel(pin: Pin, device: u8) -> Option<u8> {
    let (channel, on_adc3) = match (pin.port, pin.num) {
        (0, n @ 0..=3) => (n, true),
        (0, n @ 4..=7) => (n, false),
        (1, n @ 0..=1) => (8 + n, false),
        (2, n @ 0..=3) => (10 + n, true),
        (2, n @ 4..=5) => (10 + n, false),
        _ => return None,
    };
    match device {
        1 | 2 => Some(channel),
        3 if on_adc3 => Some(channel),
        _ => None,
    }
}

/// Feste Kalibrierwerte von Referenz und Temperatursensor. Der AT32F435 hat
/// keine Abgleichwerte im Systemspeicher; C rechnet mit Konstanten aus dem
/// Datenblatt.
///
/// C: `setScalingFactors` in src/platform/AT32/adc_at32f43x.c:178-194 mit den
/// Konstanten für AT32F435 in
/// src/platform/common/stm32/platform/adc_impl.h:227-233.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    /// Rohwert der 1,2-V-Referenz bei 3,3 V. C: `adcVREFINTCAL` =
    /// `VREFINT_EXPECTED` = 1489 (adc_impl.h:228, adc_at32f43x.c:181).
    pub vrefint: u16,
    /// Rohwert des Temperatursensors bei 25 °C und 3,3 V. C: `adcTSCAL1` =
    /// (1,27 V · 4095) / 3,3 V = 1575, in C als `int32_t` abgeschnitten
    /// (adc_at32f43x.c:185, adc_impl.h:231-232).
    pub temperature_25: u16,
    /// Steigung in mK je Rohwert. C: `adcTSSlopeK` =
    /// lrintf(-3300 · 1000 / 4095 / -4,13) = 195 (adc_at32f43x.c:193,
    /// adc_impl.h:233).
    pub slope_mk: i32,
}

/// Die festen Werte aus C; es gibt nichts im Systemspeicher zu lesen.
///
/// C: `setScalingFactors` in src/platform/AT32/adc_at32f43x.c:178-194.
pub fn factory_calibration() -> Calibration {
    Calibration {
        vrefint: 1489,
        temperature_25: 1575,
        slope_mk: 195,
    }
}

/// Wandler ADC1 mit bis zu [`INPUTS`] Eingängen und den internen Messungen.
///
/// Wie im C-Original läuft alles auf ADC1 (src/platform/AT32/adc_at32f43x.c:201
/// „This code only uses ADC1“); die DMA-Kanäle 2 und 3 von DMA2 gehören dem
/// Gyro (`spi_dma`), der Wandler nimmt allein Kanäle von DMA1.
pub struct Adc<M> {
    mmio: M,
    /// Kanal von DMA1 (1..=7), über den die Werte in den Puffer laufen.
    dma_channel: u8,
    /// Adresse des Puffers mit `count + 2` Worten zu 32 Bit: erst die Eingänge,
    /// dann Temperatur und Referenz. C: `adcConversionBuffer` in
    /// src/platform/AT32/adc_at32f43x.c:123.
    buffer: u32,
    /// Kanäle der Eingänge in der Reihenfolge der Folge.
    channels: [u8; INPUTS],
    /// Zahl der Eingänge; dahinter liegen Temperatur und Referenz.
    count: u8,
    /// Neustarts, weil der Wandler einen Wert verpasst hat.
    pub overruns: u32,
}

impl<M: Mmio> Adc<M> {
    /// Legt den Wandler an, ohne Register zu beschreiben. `channels` sind die
    /// Eingänge in der Reihenfolge der Folge (im C-Original die Reihenfolge der
    /// Quellen Batterie, Strom, extern, RSSI); `start` hängt dahinter die
    /// internen Kanäle Temperatur (16) und Referenz (17) an, wie `adcInit` sie
    /// stets frei gibt (src/platform/AT32/adc_at32f43x.c:260-309).
    /// `dma_channel` ist ein Kanal von DMA1 (1..=7). `buffer` muss `count + 2`
    /// Worte zu 32 Bit im SRAM bereit halten und so lange leben wie der
    /// Wandler. Die Pins konfiguriert der Aufrufer vorher auf `Mode::Analog`,
    /// wie auf dem F405.
    ///
    /// C: `adcInit` in src/platform/AT32/adc_at32f43x.c:233-427.
    pub fn new(mmio: M, dma_channel: u8, channels: &[u8], buffer: u32) -> Option<Self> {
        if !(1..=7).contains(&dma_channel)
            || channels.len() > INPUTS
            || channels.iter().any(|c| *c > 15)
        {
            return None;
        }
        let mut stored = [0; INPUTS];
        for (slot, c) in stored.iter_mut().zip(channels) {
            *slot = *c;
        }
        Some(Self {
            mmio,
            dma_channel,
            buffer,
            channels: stored,
            count: channels.len() as u8,
            overruns: 0,
        })
    }

    /// Startet die laufende Messung mit der Folge aus [`Adc::new`]. Jedes
    /// Warten auf ein Bit endet nach [`WAIT_US`] Mikrosekunden; läuft eine
    /// Zeitgrenze ab, bleibt der Wandler aus und `start` meldet `false`.
    ///
    /// C: `adcInit` in src/platform/AT32/adc_at32f43x.c:320-424.
    pub fn start(&mut self, clock: &impl Clock) -> bool {
        let total = u32::from(self.count) + 2;

        // adc_reset: Reset über CRM_APB2RST setzen und lösen.
        // C: adc_at32f43x.c:320 mit crm_periph_reset in at32f435_437_crm.c:249-261.
        self.mmio.modify(CRM_APB2RST, 0, CRM_APB2RST_ADC);
        self.mmio.modify(CRM_APB2RST, CRM_APB2RST_ADC, 0);

        // Takt von ADC1 einschalten. C: adc_at32f43x.c:323-328.
        self.mmio.modify(CRM_APB2EN, 0, CRM_APB2EN_ADC1);

        // adc_common_config: unabhängiger Betrieb, HCLK/4 (72 MHz bei 288 MHz
        // HCLK), kein gemeinsamer DMA, 5 Takte Abstand, Temperatursensor und
        // Referenz ein, VBAT aus.
        // C: adc_at32f43x.c:334-341 mit den Vorgaben aus at32f435_437_adc.c:144-153,
        // Bits in at32f435_437_adc.h:823-841.
        self.mmio.modify(
            ADCCOM_CCTRL,
            0x1F        // mssel: unabhängiger Betrieb
                | 0xF << 8  // asisel: 5 Takte
                | 1 << 13   // msdrcen: keine Wiederholung
                | 3 << 14   // msdmasel_l: kein gemeinsamer DMA
                | ADCCOM_CCTRL_ADCDIV
                | 1 << 22   // vbaten: aus
                | ADCCOM_CCTRL_ITSRVEN
                | 1 << 28, // msdmasel_h
            ADCCOM_CCTRL_ADCDIV4 | ADCCOM_CCTRL_ITSRVEN,
        );

        // adcInitDevice: Folge und Kreisbetrieb, Rechtsausrichtung, Länge, 12 Bit.
        // C: adc_at32f43x.c:134-146 mit adc_base_config und adc_resolution_set in
        // at32f435_437_adc.c:99-106 und 224-227.
        self.mmio.modify(ADC1_CTRL1, ADC_CTRL1_SQEN, ADC_CTRL1_SQEN);
        self.mmio.modify(
            ADC1_CTRL2,
            ADC_CTRL2_RPEN | ADC_CTRL2_DTALIGN,
            ADC_CTRL2_RPEN,
        );
        self.mmio.modify(ADC1_OSQ1, 0xF << 20, (total - 1) << 20);
        self.mmio.modify(ADC1_CTRL1, ADC_CTRL1_CRSEL, 0);

        // Übersampling: Faktor 4, Schiebe 2.
        // C: adc_at32f43x.c:357-358 mit at32f435_437_adc.c:1109-1112 und 1156-1159.
        self.mmio.modify(ADC1_OVSP, 1, 1);
        self.mmio
            .modify(ADC1_OVSP, 7 << 2 | 0xF << 5, 1 << 2 | 2 << 5);

        // DMA1: Takt und DMAMUX einschalten.
        // C: dmaEnable in src/platform/AT32/dma_at32f43x.c:75-79.
        self.mmio.modify(CRM_AHBEN1, 0, CRM_AHBEN1_DMA1);
        self.mmio.modify(DMA1_MUXSEL, 0, 1);
        self.dma_reset_channel();
        self.dma_init_channel();
        // DMAMUX: Anforderungen von ADC1 auf den Kanal legen.
        // C: dmaMuxEnable in dma_at32f43x.c:90-94, Nummer in at32f435_437_dma.h:195.
        self.mmio.modify(self.dma_mux(), DMA_REQSEL, DMAMUX_ADC1);
        self.dma_enable_channel();
        // C: adc_dma_mode_enable und adc_dma_request_repeat_enable,
        // adc_at32f43x.c:397-398.
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_OCDMAEN);
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_OCDRCEN);

        // Folge: die Eingänge in der gegebenen Reihenfolge, dahinter Temperatur
        // und Referenz; höchstens INPUTS + 2 = 6 Plätze, alle in OSQ3.
        // C: adc_at32f43x.c:401-414 mit adc_ordinary_channel_set in
        // at32f435_437_adc.c:461-570.
        let folge = self
            .channels
            .iter()
            .take(usize::from(self.count))
            .copied()
            .chain([CHANNEL_TEMPERATURE, CHANNEL_VREFINT]);
        for (platz, kanal) in folge.enumerate() {
            self.set_channel(u32::from(kanal), platz as u32 + 1);
        }

        // adc_enable und Warten auf Bereitschaft. C: adc_at32f43x.c:416-417.
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_ADCEN);
        if !self.wait_bit(clock, ADC1_STS, ADC_STS_RDY, true) {
            self.stop();
            return false;
        }
        // Abgleich: Register initialisieren, auf das Ende warten, dann den
        // Abgleich starten und wieder warten. C: adc_at32f43x.c:419-422.
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_ADCALINIT);
        if !self.wait_bit(clock, ADC1_CTRL2, ADC_CTRL2_ADCALINIT, false) {
            self.stop();
            return false;
        }
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_ADCAL);
        if !self.wait_bit(clock, ADC1_CTRL2, ADC_CTRL2_ADCAL, false) {
            self.stop();
            return false;
        }
        // Messung starten. C: adc_at32f43x.c:424.
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_OCSWTRG);
        true
    }

    /// Setzt die Messung fort, wenn der Wandler einen Wert verpasst hat (OCCO):
    /// DMA-Anforderung aus, Kanal neu laden, Merker löschen, Anforderung an,
    /// neu triggern; wie `supervise` auf dem F405. C prüft den Merker nicht.
    ///
    /// C: Merker `ADC_OCCO_FLAG` in at32f435_437_adc.h:70, Löschen mit
    /// `adc_flag_clear` in at32f435_437_adc.c:1095-1098.
    pub fn supervise(&mut self) {
        if self.mmio.read(ADC1_STS) & ADC_STS_OCCO == 0 {
            return;
        }
        self.overruns = self.overruns.wrapping_add(1);
        self.mmio.modify(ADC1_CTRL2, ADC_CTRL2_OCDMAEN, 0);
        self.dma_reset_channel();
        self.dma_init_channel();
        self.dma_enable_channel();
        // Merker löschen: ihn mit 0 und alle übrigen mit 1 schreiben.
        self.mmio.write(ADC1_STS, !ADC_STS_OCCO);
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_OCDMAEN);
        self.mmio.modify(ADC1_CTRL2, 0, ADC_CTRL2_OCSWTRG);
    }

    /// Rohwert des Eingangs `index` aus dem Puffer, in der Reihenfolge von
    /// [`Adc::new`]; `None` außerhalb der Eingänge. Genommen wird das untere
    /// Halbwort des Worts, wie C bei `uint16_t = uint32_t` abschneidet.
    ///
    /// C: `adcGetChannelValues` in src/platform/AT32/adc_at32f43x.c:431-437.
    pub fn value(&self, index: usize) -> Option<u16> {
        if index >= usize::from(self.count) {
            return None;
        }
        Some(self.mmio.read(self.buffer + 4 * index as u32) as u16)
    }

    /// Nie bezig: die internen Kanäle laufen in derselben Folge wie die
    /// Eingänge. C: `adcInternalIsBusy` in
    /// src/platform/AT32/adc_at32f43x.c:445-449.
    pub fn internal_busy(&mut self) -> bool {
        false
    }

    /// Ohne Wirkung, der Wandler läuft frei. C: `adcInternalStartConversion`
    /// in src/platform/AT32/adc_at32f43x.c:453-457.
    pub fn start_internal(&mut self) {}

    /// Letzte Rohwerte der Referenz und des Temperatursensors aus dem Puffer;
    /// hinter den Eingängen liegen Temperatur (Kanal 16) und Referenz
    /// (Kanal 17). C: `adcInternalRead` in
    /// src/platform/AT32/adc_at32f43x.c:461-468.
    pub fn internal(&self) -> (u16, u16) {
        let base = self.buffer + 4 * u32::from(self.count);
        (self.mmio.read(base + 4) as u16, self.mmio.read(base) as u16)
    }

    /// Wartet höchstens [`WAIT_US`] Mikrosekunden, bis das Bitfeld `mask` in
    /// `addr` den Zustand `set` hat. `false`: Zeitgrenze abgelaufen.
    /// C: die Warteschleifen in `adcInit` (adc_at32f43x.c:417-422) ohne Grenze.
    fn wait_bit(&self, clock: &impl Clock, addr: u32, mask: u32, set: bool) -> bool {
        let start = clock.cycles();
        let timeout = micros_to_cycles(WAIT_US, clock.cycles_per_us());
        loop {
            if (self.mmio.read(addr) & mask != 0) == set {
                return true;
            }
            if clock.cycles().wrapping_sub(start) >= timeout {
                return false;
            }
        }
    }

    /// Schaltet den Wandler aus, weil eine Zeitgrenze abgelaufen ist:
    /// ADCEN und DMA-Anforderung aus, DMA-Kanal anhalten.
    /// C: fehlt; Vorgabe der Aufgabe („bleibt der Wandler aus“).
    fn stop(&mut self) {
        self.mmio
            .modify(ADC1_CTRL2, ADC_CTRL2_ADCEN | ADC_CTRL2_OCDMAEN, 0);
        self.mmio.write(self.dma_ctrl(), 0);
    }

    /// Setzt Abtastzeit und Folgenplatz eines Kanals. Die Folge hat höchstens
    /// [`INPUTS`] + 2 = 6 Plätze, alle in OSQ3.
    /// C: `adc_ordinary_channel_set` in at32f435_437_adc.c:461-570.
    fn set_channel(&self, kanal: u32, platz: u32) {
        // Abtastzeit: Kanäle 0–9 in SPT2, 10–18 in SPT1, je 3 Bit.
        let (register, schub) = if kanal < 10 {
            (ADC1_SPT2, 3 * kanal)
        } else {
            (ADC1_SPT1, 3 * (kanal - 10))
        };
        self.mmio
            .modify(register, SAMPLE_TIME << schub, SAMPLE_TIME << schub);
        // Folgenplatz 1–6 in OSQ3, je 5 Bit.
        let schub = 5 * (platz - 1);
        self.mmio.modify(ADC1_OSQ3, 0x1F << schub, kanal << schub);
    }

    /// Setzt den DMA-Kanal zurück.
    /// C: `xDMA_DeInit` (`dma_reset` in at32f435_437_dma.c:62-84) in
    /// adc_at32f43x.c:376; C schreibt `CTRL` dort zweimal mit gleicher Wirkung.
    fn dma_reset_channel(&self) {
        self.mmio.write(self.dma_ctrl(), 0);
        self.mmio.write(self.dma_dtcnt(), 0);
        self.mmio.write(self.dma_paddr(), 0);
        self.mmio.write(self.dma_maddr(), 0);
        self.mmio.write(DMA1_CLR, DMA_CH_FLAGS << self.dma_shift());
    }

    /// Lädt Zähler und Adressen des DMA-Kanals.
    /// C: `xDMA_Init` (`dma_init` in at32f435_437_dma.c:314-329) in
    /// adc_at32f43x.c:392.
    fn dma_init_channel(&self) {
        self.mmio.write(self.dma_ctrl(), DMA_CTRL_WERT);
        self.mmio.write(self.dma_dtcnt(), u32::from(self.count) + 2);
        self.mmio.write(self.dma_paddr(), ADC1_ODT);
        self.mmio.write(self.dma_maddr(), self.buffer);
    }

    /// Schaltet den DMA-Kanal ein.
    /// C: `xDMA_Cmd` (`dma_channel_enable` in at32f435_437_dma.c:195-198) in
    /// adc_at32f43x.c:395.
    fn dma_enable_channel(&self) {
        self.mmio.write(self.dma_ctrl(), DMA_CTRL_WERT | DMA_CHEN);
    }

    /// `CTRL` des DMA-Kanals: `DMA1_CH1_CTRL + 0x14 * (Kanal - 1)`.
    fn dma_ctrl(&self) -> u32 {
        DMA1_CH1_CTRL + 0x14 * u32::from(self.dma_channel - 1)
    }

    fn dma_dtcnt(&self) -> u32 {
        self.dma_ctrl() + 4
    }

    fn dma_paddr(&self) -> u32 {
        self.dma_ctrl() + 8
    }

    fn dma_maddr(&self) -> u32 {
        self.dma_ctrl() + 12
    }

    /// `DMA1_MUXC1CTRL` des Kanals: `+ 4 * (Kanal - 1)`.
    fn dma_mux(&self) -> u32 {
        DMA1_MUXC1CTRL + 4 * u32::from(self.dma_channel - 1)
    }

    /// Verschiebung des 4-Bit-Merkelfelds des Kanals in `DMA1_STS`/`DMA1_CLR`.
    fn dma_shift(&self) -> u32 {
        4 * u32::from(self.dma_channel - 1)
    }
}
