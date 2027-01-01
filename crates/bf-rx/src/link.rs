// SPDX-License-Identifier: GPL-3.0-or-later
//! Funkstärke (RSSI) und Verbindungsqualität, T-898.
//! Nach `rx.c`: Quellen werden in den `…Init`-Funktionen gewählt, danach
//! überschreibt `rxInit` mit ADC bzw. RSSI-Kanal. `updateRSSI` glättet
//! `rssi`/`rssiDbm`/`rsnr` gegen die Rohwerte.

use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_config::gen_pg::RxConfig;

use crate::frame::{LinkReport, Report, RSSI_MAX};

/// C: `rssiSource_e` (`rx.h:196`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RssiSource {
    /// `RSSI_SOURCE_NONE`
    None = 0,
    /// `RSSI_SOURCE_ADC`
    Adc = 1,
    /// `RSSI_SOURCE_RX_CHANNEL`
    RxChannel = 2,
    /// `RSSI_SOURCE_RX_PROTOCOL`
    RxProtocol = 3,
    /// `RSSI_SOURCE_MSP`
    Msp = 4,
    /// `RSSI_SOURCE_FRAME_ERRORS`
    FrameErrors = 5,
    /// `RSSI_SOURCE_RX_PROTOCOL_CRSF`
    Crsf = 6,
    /// `RSSI_SOURCE_RX_PROTOCOL_MAVLINK`
    Mavlink = 7,
}

/// C: `linkQualitySource_e` (`rx.h:210`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LqSource {
    /// `LQ_SOURCE_NONE`
    None = 0,
    /// `LQ_SOURCE_RX_PROTOCOL_CRSF`
    Crsf = 1,
    /// `LQ_SOURCE_RX_PROTOCOL_GHST`
    Ghst = 2,
    /// `LQ_SOURCE_RX_PROTOCOL_MAVLINK`
    Mavlink = 3,
}

// `serialrx_provider` (`rx.h`): 2 = SBUS, 9 = CRSF, 12 = FPORT, 13 = SRXL2,
// 14 = GHST, 15 = SPEKTRUM1024, 16 = MAVLINK.
const SERIALRX_SBUS: u8 = 2;
const SERIALRX_CRSF: u8 = 9;
const SERIALRX_FPORT: u8 = 12;
const SERIALRX_SRXL2: u8 = 13;
const SERIALRX_GHST: u8 = 14;
const SERIALRX_SPEKTRUM: u8 = 15;
const SERIALRX_MAVLINK: u8 = 16;

// `rxProvider_t` (`rx.h`): 3 = SERIAL, 4 = MSP, 5 = SPI.
const RX_PROVIDER_SERIAL: u8 = 3;
const RX_PROVIDER_MSP: u8 = 4;
const RX_PROVIDER_SPI: u8 = 5;

// `rx.h:33-34` bzw. `pg/rx.h:33-34`.
const PWM_RANGE_MIN: f32 = 1000.0;
const PWM_RANGE_MAX: f32 = 2000.0;
const FRAME_ERR_RESAMPLE_US: i32 = 100_000;
const RSSI_UPDATE_INTERVAL: u32 = 20_000; // 20 ms
const RSSI_ADC_DIVISOR: u16 = 4096 / 1024; // = 4
const DELAY_1500_MS: i32 = 1_500_000; // 1.5 s
const LINK_QUALITY_SAMPLE_COUNT: usize = 16;
const LINK_QUALITY_MAX_VALUE: f32 = 1023.0;
const CRSF_RSSI_MIN: i16 = -130;
const CRSF_SNR_MIN: i16 = -30;

fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: `src/main/common/maths.h:83`, `DEFINE_SCALE_FN`.
fn scale_fn(input: f32, src_from: f32, src_to: f32, dest_from: f32, dest_to: f32) -> f32 {
    let factor = (dest_to - dest_from) / (src_to - src_from);
    let offset = dest_from - factor * src_from;
    input * factor + offset
}

/// C: `rx.c:910`, `DEFINE_SCALE_FN(scaleRangePwmRssi, PWM_RANGE_MIN, PWM_RANGE_MAX, 0, RSSI_MAX_VALUE)`.
fn scale_pwm_rssi(input: f32) -> u16 {
    scale_fn(input, PWM_RANGE_MIN, PWM_RANGE_MAX, 0.0, RSSI_MAX as f32) as u16
}

/// C: `rx.c:1023`, `DEFINE_SCALE_FN(scaleRangeRssiPercent, 0, RSSI_MAX_VALUE, 0, 100)`.
fn scale_rssi_percent(input: u16) -> u8 {
    scale_fn(input as f32, 0.0, RSSI_MAX as f32, 0.0, 100.0) as u8
}

/// C: `rx.c:1075`, `DEFINE_SCALE_FN(scaleRangeLinkQuality, 0, LINK_QUALITY_MAX_VALUE, 0, 100)`.
fn scale_link_quality(input: u16) -> u16 {
    scale_fn(input as f32, 0.0, LINK_QUALITY_MAX_VALUE, 0.0, 100.0) as u16
}

pub struct Link {
    pub rssi_source: RssiSource,
    pub lq_source: LqSource,
    pub rf_mode: u8,
    pub uplink_mw: u16,
    pub antenna: u8,
    /// Protokoll aus `serialrx_provider`, für `report`.
    serialrx: u8,
    rssi: u16,
    rssi_raw: u16,
    rssi_dbm: i16,
    rssi_dbm_raw: i16,
    rsnr: i16,
    rsnr_raw: i16,
    link_quality: u16,
    last_smoothing_us: u32,
    last_msp_us: u32,
    adc_update_at: u32,
    frame_err_filter: Pt1Filter,
    rssi_filter: Pt1Filter,
    rssi_dbm_filter: Pt1Filter,
    rsnr_filter: Pt1Filter,
    lq_samples: [u16; LINK_QUALITY_SAMPLE_COUNT],
    lq_sample_index: u8,
    lq_sum: u16,
    fe_sum: u16,
    fe_count: u16,
    fe_resample_us: i32,
}

impl Link {
    /// C: die `…Init`-Funktionen (`crsf.c:693`, `ghst.c:446`, `fport.c:414`,
    /// `srxl2.c:519`, `mavlink.c:231`, `cyrf6936_spektrum.c:339`,
    /// `sbus.c:219`) gefolgt von `rxInit` (`rx.c:435-444`).
    /// `provider` ist `RX_PROVIDER_*`; bei `RX_PROVIDER_SERIAL` entscheidet
    /// `rx.serialrx_provider`, bei `RX_PROVIDER_SPI` Spektrum.
    pub fn new(rx: &RxConfig, provider: u8, rssi_adc: bool) -> Self {
        let serialrx = if provider == RX_PROVIDER_MSP && provider != rx.serialrx_provider {
            0
        } else if provider == RX_PROVIDER_SPI && provider != rx.serialrx_provider {
            SERIALRX_SPEKTRUM
        } else if provider == RX_PROVIDER_SERIAL {
            rx.serialrx_provider
        } else if provider >= 2 {
            provider
        } else {
            0
        };
        let mut rssi_source = RssiSource::None;
        let mut lq_source = LqSource::None;
        match serialrx {
            SERIALRX_CRSF => {
                if rssi_source == RssiSource::None {
                    rssi_source = RssiSource::Crsf;
                }
                if lq_source == LqSource::None {
                    lq_source = LqSource::Crsf;
                }
            }
            SERIALRX_GHST => {
                if rssi_source == RssiSource::None {
                    rssi_source = RssiSource::RxProtocol;
                }
                if lq_source == LqSource::None {
                    lq_source = LqSource::Ghst;
                }
            }
            SERIALRX_FPORT | SERIALRX_SRXL2 | SERIALRX_SPEKTRUM => {
                if rssi_source == RssiSource::None {
                    rssi_source = RssiSource::RxProtocol;
                }
            }
            SERIALRX_MAVLINK => {
                if rssi_source == RssiSource::None {
                    rssi_source = RssiSource::Mavlink;
                }
                if lq_source == LqSource::None {
                    lq_source = LqSource::Mavlink;
                }
            }
            SERIALRX_SBUS if rx.rssi_src_frame_errors != 0 => {
                rssi_source = RssiSource::FrameErrors;
            }
            _ => {}
        }
        // `rxInit` überschreibt bedingungslos: ADC gewinnt immer, sonst der Kanal.
        if rssi_adc {
            rssi_source = RssiSource::Adc;
        } else if rx.rssi_channel > 0 {
            rssi_source = RssiSource::RxChannel;
        }
        // `rx.c:444`: `GET_FRAME_ERR_LPF_FREQUENCY(period) = 10.0f / period`.
        let frame_err_filter = Pt1Filter::new(pt1_filter_gain(
            10.0 / rx.rssi_src_frame_lpf_period as f32,
            FRAME_ERR_RESAMPLE_US as f32 * 1e-6,
        ));
        let k = (256.0 - rx.rssi_smoothing as f32) / 256.0;
        Self {
            rssi_source,
            lq_source,
            rf_mode: 0,
            uplink_mw: 0,
            antenna: 0,
            serialrx,
            rssi: 0,
            rssi_raw: 0,
            rssi_dbm: CRSF_RSSI_MIN,
            rssi_dbm_raw: CRSF_RSSI_MIN,
            rsnr: CRSF_SNR_MIN,
            rsnr_raw: CRSF_SNR_MIN,
            link_quality: 0,
            last_smoothing_us: 0,
            last_msp_us: 0,
            adc_update_at: 0,
            frame_err_filter,
            rssi_filter: Pt1Filter::new(k),
            rssi_dbm_filter: Pt1Filter::new(k),
            rsnr_filter: Pt1Filter::new(k),
            lq_samples: [0; LINK_QUALITY_SAMPLE_COUNT],
            lq_sample_index: 0,
            lq_sum: 0,
            fe_sum: 0,
            fe_count: 0,
            fe_resample_us: 0,
        }
    }

    /// C: `rx.c:884`, `setRssi`.
    fn set_rssi(&mut self, value: u16, source: RssiSource) {
        if source != self.rssi_source {
            return;
        }
        if source == RssiSource::FrameErrors {
            self.rssi_raw = self.frame_err_filter.apply(value as f32) as u16;
        } else {
            self.rssi_raw = value;
        }
    }

    /// C: `rx.c:874`, `setRssiDirect`.
    fn set_rssi_direct(&mut self, value: u16, source: RssiSource) {
        if source != self.rssi_source {
            return;
        }
        self.rssi = value;
        self.rssi_raw = value;
    }

    /// C: `rx.c:1015`, `setRssiDbm`.
    fn set_rssi_dbm(&mut self, value: i16, source: RssiSource) {
        if source != self.rssi_source {
            return;
        }
        self.rssi_dbm_raw = value;
    }

    /// C: `rx.c:1024`, `setRssiDbmDirect`.
    fn set_rssi_dbm_direct(&mut self, value: i16, source: RssiSource) {
        if source != self.rssi_source {
            return;
        }
        self.rssi_dbm = value;
        self.rssi_dbm_raw = value;
    }

    /// C: `rx.c:1053`, `setRsnr`.
    fn set_rsnr(&mut self, value: i16) {
        self.rsnr_raw = value;
    }

    /// C: `rx.c:1059`, `setRsnrDirect`.
    fn set_rsnr_direct(&mut self, value: i16) {
        self.rsnr = value;
        self.rsnr_raw = value;
    }

    /// C: `rx.c:544`, `setLinkQualityDirect`.
    fn set_link_quality_direct(&mut self, value: u16) {
        self.link_quality = value;
    }

    /// C: `rx.c:499`, `updateLinkQualitySamples`.
    fn update_link_quality_samples(&mut self, value: u16) -> u16 {
        let idx = self.lq_sample_index as usize;
        self.lq_sum = self
            .lq_sum
            .wrapping_add(value)
            .wrapping_sub(self.lq_samples[idx]);
        self.lq_samples[idx] = value;
        self.lq_sample_index = (self.lq_sample_index + 1) % LINK_QUALITY_SAMPLE_COUNT as u8;
        self.lq_sum / LINK_QUALITY_SAMPLE_COUNT as u16
    }

    /// Bericht eines Decoders. C: `handleCrsfLinkStatisticsFrame` (`crsf.c:233`),
    /// `ghst.c:283`, `fport.c:274`, `srxl2.c`, `mavlink.c:138`.
    /// Bei CRSF wird der ganze Bericht verworfen, wenn `rssi_source` nicht
    /// `Crsf` ist; `rssi…` wirkt nur, wenn die Quelle zum Protokoll passt.
    pub fn report(&mut self, r: &LinkReport) {
        let (proto_rssi, proto_lq) = match self.serialrx {
            SERIALRX_CRSF => (Some(RssiSource::Crsf), Some(LqSource::Crsf)),
            SERIALRX_GHST => (Some(RssiSource::RxProtocol), Some(LqSource::Ghst)),
            SERIALRX_FPORT | SERIALRX_SRXL2 | SERIALRX_SPEKTRUM => {
                (Some(RssiSource::RxProtocol), None)
            }
            SERIALRX_MAVLINK => (Some(RssiSource::Mavlink), Some(LqSource::Mavlink)),
            _ => (None, None),
        };
        if self.serialrx == SERIALRX_CRSF && self.rssi_source != RssiSource::Crsf {
            return;
        }
        if let Some(source) = proto_rssi {
            if let Some(report) = r.rssi {
                match report {
                    Report::Filtered(v) => self.set_rssi(v, source),
                    Report::Direct(v) => self.set_rssi_direct(v, source),
                }
            }
            if let Some(report) = r.rssi_dbm {
                match report {
                    Report::Filtered(v) => self.set_rssi_dbm(v, source),
                    Report::Direct(v) => self.set_rssi_dbm_direct(v, source),
                }
            }
            if let Some(report) = r.rsnr {
                match report {
                    Report::Filtered(v) => self.set_rsnr(v),
                    Report::Direct(v) => self.set_rsnr_direct(v),
                }
            }
        }
        if let Some(v) = r.link_quality {
            if proto_lq == Some(self.lq_source) {
                self.set_link_quality_direct(v);
            }
        }
        if let Some(v) = r.rf_mode {
            self.rf_mode = v;
        }
        if let Some(v) = r.uplink_mw {
            self.uplink_mw = v;
        }
        if let Some(v) = r.antenna {
            self.antenna = v;
        }
    }

    /// C: `rx.c:515`, `setLinkQuality`. Läuft bei jeder Abfrage.
    pub fn frame(&mut self, valid: bool, delta_us: i32) {
        if self.lq_source == LqSource::None {
            self.link_quality = self.update_link_quality_samples(if valid { RSSI_MAX } else { 0 });
        }
        if self.rssi_source == RssiSource::FrameErrors {
            self.fe_resample_us += delta_us;
            self.fe_sum = self.fe_sum.wrapping_add(if valid { RSSI_MAX } else { 0 });
            self.fe_count = self.fe_count.wrapping_add(1);
            if self.fe_resample_us >= FRAME_ERR_RESAMPLE_US {
                let avg = self.fe_sum / self.fe_count;
                self.set_rssi(avg, RssiSource::FrameErrors);
                self.fe_sum = 0;
                self.fe_count = 0;
                self.fe_resample_us -= FRAME_ERR_RESAMPLE_US;
            }
        }
    }

    /// C: `rx.c:899`, `setRssiMsp`.
    pub fn msp_rssi(&mut self, now_us: u32, value: u8) {
        if self.rssi_source == RssiSource::None {
            self.rssi_source = RssiSource::Msp;
        }
        if self.rssi_source == RssiSource::Msp {
            self.rssi = (value as u16) << 2;
            self.last_msp_us = now_us;
        }
    }

    /// C: `rx.c:940`, `updateRSSI`. `adc` = 12-Bit-Rohwert, `channel_us` =
    /// Wert des RSSI-Kanals.
    pub fn update(&mut self, now_us: u32, rx: &RxConfig, adc: Option<u16>, channel_us: f32) {
        match self.rssi_source {
            RssiSource::RxChannel => {
                // `rx.c:912`, `updateRSSIPWM`.
                self.set_rssi_direct(
                    scale_pwm_rssi(channel_us.clamp(PWM_RANGE_MIN, PWM_RANGE_MAX)),
                    RssiSource::RxChannel,
                );
            }
            RssiSource::Adc => {
                // `rx.c:921`, `updateRSSIADC`.
                if let Some(sample) = adc {
                    if cmp_time_us(now_us, self.adc_update_at) >= 0 {
                        self.adc_update_at = now_us.wrapping_add(RSSI_UPDATE_INTERVAL);
                        self.set_rssi(sample / RSSI_ADC_DIVISOR, RssiSource::Adc);
                    }
                }
            }
            // `rx.c:950`, 1.5 s ohne `setRssiMsp`.
            RssiSource::Msp if cmp_time_us(now_us, self.last_msp_us) > DELAY_1500_MS => {
                self.rssi = 0;
            }
            _ => {}
        }
        // `rx.c:958`: mehr als 250 ms nur die Zeit merken, Filterzustand bleibt.
        if cmp_time_us(now_us, self.last_smoothing_us) > 250_000 {
            self.last_smoothing_us = now_us;
        } else if self.last_smoothing_us != now_us {
            let k = (256.0 - rx.rssi_smoothing as f32) / 256.0;
            let factor =
                (now_us.wrapping_sub(self.last_smoothing_us) as f32 / 1_000_000.0) / (1.0 / 4.0);
            let k2 = (k * factor) / ((k * factor) - k + 1.0);
            if self.rssi != self.rssi_raw {
                self.rssi_filter.set_k(k2);
                self.rssi = self.rssi_filter.apply(self.rssi_raw as f32) as u16;
            }
            if self.rssi_dbm != self.rssi_dbm_raw {
                self.rssi_dbm_filter.set_k(k2);
                self.rssi_dbm = self.rssi_dbm_filter.apply(self.rssi_dbm_raw as f32) as i16;
            }
            if self.rsnr != self.rsnr_raw {
                self.rsnr_filter.set_k(k2);
                self.rsnr = self.rsnr_filter.apply(self.rsnr_raw as f32) as i16;
            }
            self.last_smoothing_us = now_us;
        }
    }

    /// C: `rx.c:989`, `getRssi`.
    pub fn rssi(&self, rx: &RxConfig) -> u16 {
        let mut value = self.rssi;
        if rx.rssi_invert != 0 {
            value = RSSI_MAX - value;
        }
        (rx.rssi_scale as f32 / 100.0 * value as f32 + rx.rssi_offset as f32 * (1024.0 / 100.0))
            as u16
    }

    /// C: `rx.c:1005`, `getRssiPercent`.
    pub fn rssi_percent(&self, rx: &RxConfig) -> u8 {
        scale_rssi_percent(self.rssi(rx))
    }

    /// C: `rx.c:1010`, `getRssiDbm`.
    pub fn rssi_dbm(&self) -> i16 {
        self.rssi_dbm
    }

    /// C: `rx.c:1047`, `getRsnr`.
    pub fn rsnr(&self) -> i16 {
        self.rsnr
    }

    /// C: `rx.c:1064`, `rxGetLinkQuality`.
    pub fn link_quality(&self) -> u16 {
        self.link_quality
    }

    /// C: `rx.c:1077`, `rxGetLinkQualityPercent`.
    pub fn link_quality_percent(&self) -> u16 {
        if self.lq_source == LqSource::None {
            scale_link_quality(self.link_quality)
        } else {
            self.link_quality
        }
    }

    pub fn rssi_raw(&self) -> u16 {
        self.rssi_raw
    }

    pub fn rssi_dbm_raw(&self) -> i16 {
        self.rssi_dbm_raw
    }

    pub fn rsnr_raw(&self) -> i16 {
        self.rsnr_raw
    }
}
