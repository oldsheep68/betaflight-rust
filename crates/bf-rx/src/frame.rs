// SPDX-License-Identifier: GPL-3.0-or-later
//! Gemeinsame Typen aller Empfängerprotokolle.
//!
//! Jeder Decoder hat dieselben Methoden:
//! `new(&RxConfig) -> Self`, `byte(now_us, u8)` (aus dem Empfangsinterrupt), `status(now_us, &mut LinkReport) -> u8`
//! (Bits aus [`status`]), `raw(kanal) -> f32` in µs, `frame_time_us() -> u32` (0 = unbekannt), Konstante `CHANNELS`.
//! `status` überträgt neue Aussagen zur Funkstrecke in den Bericht und lässt alle anderen Felder unverändert.

/// Rückgabe von `status`, wie `rxFrameState_e` in C. 0 heisst: nichts Neues.
pub mod status {
    pub const PENDING: u8 = 0;
    pub const COMPLETE: u8 = 1 << 0;
    pub const FAILSAFE: u8 = 1 << 1;
    pub const PROCESSING_REQUIRED: u8 = 1 << 2;
    pub const DROPPED: u8 = 1 << 3;
}

/// Höchster RSSI-Wert (`RSSI_MAX_VALUE`).
pub const RSSI_MAX: u16 = 1023;

/// Ein gemeldeter Wert: geglättet übernehmen (`setRssi…`) oder sofort setzen (`setRssi…Direct`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report<T> {
    Filtered(T),
    Direct(T),
}

/// Was ein Protokoll über die Funkstrecke sagt. `None`: keine neue Aussage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkReport {
    /// 0..=1023
    pub rssi: Option<Report<u16>>,
    /// dBm, negativ
    pub rssi_dbm: Option<Report<i16>>,
    /// Signal-Rausch-Abstand in dB
    pub rsnr: Option<Report<i16>>,
    /// Prozent
    pub link_quality: Option<u16>,
    pub rf_mode: Option<u8>,
    pub uplink_mw: Option<u16>,
    pub antenna: Option<u8>,
}

/// Einstellung der seriellen Schnittstelle, 8 Datenbits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerialSettings {
    pub baud: u32,
    /// Protokoll sendet auch (`MODE_RXTX`)
    pub tx: bool,
    pub two_stop_bits: bool,
    pub even_parity: bool,
    pub inverted: bool,
    /// Eindraht (`SERIAL_BIDIR`)
    pub half_duplex: bool,
    /// Gegentaktausgang im Eindrahtbetrieb (`SERIAL_BIDIR_PP`)
    pub push_pull: bool,
}
