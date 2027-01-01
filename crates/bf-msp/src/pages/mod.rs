// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Einstellungsseiten der Betaflight App: je Seite eine Datei mit `reply` (Lesen) und `set` (Setzen).

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_cli::LOOKUP;
use bf_config::pg::Config;

use crate::encoder::MspResult;

pub mod filter;
pub mod gps;
pub mod led;
pub mod modes;
pub mod osd;
pub mod pid;
pub mod power;
pub mod receiver;
pub mod servo;
pub mod setup;
pub mod simplified;
pub mod system;
pub mod vtx;

/// Werte, die nicht in der Konfiguration stehen; der Aufrufer füllt sie.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    /// C: `getMotorCount()`
    pub motor_count: u8,
    /// C: `useDshotTelemetry`
    pub dshot_telemetry: bool,
    /// C: `getGyroDetectedFlags()`
    pub gyro_detected: u8,
    /// C: `gyro.sampleRateHz`
    pub gyro_rate_hz: u32,
    /// C: `rxRuntimeState.channelCount`
    pub channels: u8,
    /// C: `featureIsEnabled`: die beim Start übernommenen Funktionen, nicht die gespeicherten
    pub features: u32,
    /// C: `ARMING_FLAG(ARMED)`
    pub armed: bool,
    /// C: erstes Byte von `MSP_OSD_CONFIG` (`osdFlags`, msp.c:1029)
    pub osd_flags: u8,
    /// C: `vtxCommonGetDeviceType`, ohne Gerät `VTXDEV_UNKNOWN`
    pub vtx_type: u8,
    /// C: `vtxStatus & VTX_STATUS_PIT_MODE`
    pub vtx_pit: bool,
    /// C: `vtxCommonDeviceIsReady`
    pub vtx_ready: bool,
    /// Fertige Antwort auf `MSP2_GET_VTX_DEVICE_STATUS`; ohne Gerät Länge 0.
    pub vtx_status: VtxStatusBytes,
    pub vtx_status_len: u8,
    /// C: `blackboxGetRateDenom()`
    pub blackbox_rate_denom: u8,
    /// C: `blackboxGetPRatio()`
    pub blackbox_p_ratio: u16,
    /// C: `serialPortIdentifiers`, soweit `serialIsPortAvailable`
    pub ports: &'static [i8],
}

/// Puffer für [`Live::vtx_status`]; Felder dieser Länge haben kein `Default`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VtxStatusBytes(pub [u8; 64]);

impl Default for VtxStatusBytes {
    fn default() -> Self {
        Self([0; 64])
    }
}

type Reply = fn(u16, &mut Reader, &Live, &Config, &mut Writer) -> Option<MspResult>;
type Set = fn(u16, &mut Reader, &Live, &mut Config) -> Option<MspResult>;

/// Beantwortet einen Lesebefehl; `r` sind seine Parameter. `None`: gehört zu keiner Seite.
pub fn reply(
    cmd: u16,
    r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    const PAGES: [Reply; 13] = [
        power::reply,
        setup::reply,
        receiver::reply,
        modes::reply,
        pid::reply,
        filter::reply,
        simplified::reply,
        system::reply,
        vtx::reply,
        osd::reply,
        led::reply,
        gps::reply,
        servo::reply,
    ];
    PAGES.iter().find_map(|page| page(cmd, r, live, cfg, w))
}

/// Führt einen Setzbefehl aus. `None`: gehört zu keiner Seite.
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    const PAGES: [Set; 13] = [
        power::set,
        setup::set,
        receiver::set,
        modes::set,
        pid::set,
        filter::set,
        simplified::set,
        system::set,
        vtx::set,
        osd::set,
        led::set,
        gps::set,
        servo::set,
    ];
    PAGES.iter().find_map(|page| page(cmd, r, live, cfg))
}

/// C: `sbufReadU8Constrained` (msp.c:366)
pub(crate) fn u8_in(r: &mut Reader, min: u8, max: u8) -> u8 {
    r.u8().clamp(min, max)
}

/// C: `sbufReadU16Constrained` (msp.c:371)
pub(crate) fn u16_in(r: &mut Reader, min: u16, max: u16) -> u16 {
    r.u16().clamp(min, max)
}

/// C: `sbufReadS8Constrained` (msp.c:376)
#[allow(dead_code)]
pub(crate) fn i8_in(r: &mut Reader, min: i8, max: i8) -> i8 {
    (r.u8() as i8).clamp(min, max)
}

/// C: `sbufReadS16Constrained` (msp.c:381)
pub(crate) fn i16_in(r: &mut Reader, min: i16, max: i16) -> i16 {
    (r.u16() as i16).clamp(min, max)
}

/// C: `sbufReadLookupIndex` (msp.c:387). `table` ist die Nummer aus `Mode::Lookup { table }` der
/// zugehörigen Einstellung in `bf_config::gen_cli::CLI_VALUES`.
pub(crate) fn lookup(r: &mut Reader, table: usize) -> u8 {
    let count = LOOKUP.get(table).map_or(0, |t| t.len());
    r.u8().min(count.saturating_sub(1) as u8)
}
