// SPDX-License-Identifier: GPL-3.0-or-later
//! C-Seite der Spektrum-Telemetrie: Empfänger SRXL oder SRXL2 an UART3 mit Telemetrie und Videosender über MSP.

use super::{vtx_table, PORT, UART};
use bf_config::gen_pg::{FeatureConfig, RxConfig, VtxSettingsConfig, VtxTableConfig};
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::c_void;

pub const SRXL: u8 = 10;
pub const SRXL2: u8 = 13;

pub struct CSrxl {
    pub fc: Fc,
    pub cfg: Config,
}

impl CSrxl {
    /// `provider`: [`SRXL`] oder [`SRXL2`]; `vtx_type`: 0 keiner, 3 SmartAudio, 4 Tramp, 5 MSP.
    /// `change` ändert die Konfiguration vor dem Start.
    pub fn new(provider: u8, vtx_type: u8, change: impl Fn(&mut Config)) -> Self {
        let mut cfg = test_config();
        let rx = cfg.get_mut::<RxConfig>();
        (rx.serialrx_provider, rx.rx_uart) = (provider, UART);
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 10 | 1 << 7; // TELEMETRY, GPS
        let v = cfg.get_mut::<VtxSettingsConfig>();
        (v.vtx_type, v.vtx_uart) = (vtx_type, 54);
        vtx_table(
            cfg.get_mut::<VtxTableConfig>(),
            [u8::from(vtx_type == 3); 5],
            [25, 100, 200, 400],
        );
        change(&mut cfg);
        let fc = Fc::full();
        fc.boot(&cfg);
        fc.serial_tx(PORT);
        assert!(fc.read::<bool>("srxl.c:srxlTelemetryEnabled"));
        Self { fc, cfg }
    }

    /// Ein Aufruf der Telemetrie zur Zeit `us`. `Some`: die 16 Byte Nutzdaten des Rahmens (nur [`SRXL`]).
    pub fn next(&self, us: u32) -> Option<[u8; 16]> {
        let f = self.frame(us)?;
        Some(f[3..19].try_into().unwrap())
    }

    /// Ein Aufruf der Telemetrie zur Zeit `us`. `Some`: der ganze Rahmen mit Prüfsumme (nur [`SRXL`]).
    pub fn frame(&self, us: u32) -> Option<Vec<u8>> {
        self.fc.set_time(us.into());
        // SAFETY: Signatur aus telemetry/srxl.h.
        unsafe { self.fc.func::<extern "C" fn(u32)>("handleSrxlTelemetry")(us) };
        let len: u8 = self.fc.read("spektrum.c:telemetryBufLen");
        self.fc.write("spektrum.c:telemetryBufLen", 0u8);
        let buf: [u8; 21] = self.fc.read("spektrum.c:telemetryBuf");
        (len > 0).then(|| buf[..len.into()].to_vec())
    }

    /// Ein Aufruf mit [`SRXL2`], als hätte der Empfänger gerade gefragt. `Some`: der ganze Rahmen.
    pub fn frame2(&self, us: u32) -> Option<Vec<u8>> {
        self.fc.set_time(us.into());
        self.fc.write("srxl2.c:telemetryRequested", true);
        // SAFETY: Signatur aus telemetry/srxl.h.
        unsafe { self.fc.func::<extern "C" fn(u32)>("handleSrxlTelemetry")(us) };
        let len: u8 = self.fc.read("srxl2.c:writeBufferIdx");
        self.fc.write("srxl2.c:writeBufferIdx", 0u8);
        let buf: [u8; 80] = self.fc.read("srxl2.c:writeBuffer");
        (len > 0).then(|| buf[..len.into()].to_vec())
    }

    /// Schreibt ein Zeichen in den Text für den Sender. C: `spektrumTmTextGenPutChar`
    pub fn put(&self, col: u8, row: u8, c: u8) {
        // SAFETY: Signatur aus telemetry/srxl.h.
        unsafe {
            self.fc
                .func::<extern "C" fn(u8, u8, i8) -> i32>("spektrumTmTextGenPutChar")(
                col, row, c as i8,
            )
        };
    }

    /// Löscht den Text und schreibt die Kopfzeile. `grabbed`: ein Menü ist offen. C: `srxlClearScreen`
    pub fn clear(&self, grabbed: bool) {
        // SAFETY: Signaturen aus drivers/display.h; `grabCount` setzt `srxlGrab` auf 1.
        unsafe {
            let port = self.fc.addr("srxlDisplayPort");
            if grabbed {
                self.fc
                    .func::<extern "C" fn(*mut c_void) -> i32>("displayport_srxl.c:srxlGrab")(
                    port
                );
                self.fc.func::<extern "C" fn(*mut c_void, i32) -> i32>(
                    "displayport_srxl.c:srxlClearScreen",
                )(port, 0);
            } else {
                self.fc
                    .func::<extern "C" fn(*mut c_void) -> i32>("displayport_srxl.c:srxlRelease")(
                    port,
                );
            }
        }
    }

    /// Ein Menü ist auf dem Sender offen. C: `cmsInMenu` und `pCurrentDisplay`
    pub fn menu(&self, open: bool) {
        self.fc.write("cmsInMenu", open);
        self.fc
            .write("pCurrentDisplay", self.fc.addr("srxlDisplayPort"));
    }

    /// Setzt, was der Videosender in C meldet. `band` 1..=5 und `channel` 1..=8, 0: unbekannt;
    /// `power`: Stufe 1..=4 der Tabelle (25, 100, 200, 400), 0: unbekannt.
    pub fn vtx(&self, band: u8, channel: u8, power: u8, pit: bool) {
        let value = [0u16, 25, 100, 200, 400][usize::from(power)];
        let fc = &self.fc;
        match self.cfg.get::<VtxSettingsConfig>().vtx_type {
            3 => {
                let ch = (band * 8 + channel).wrapping_sub(9);
                // C: smartAudioDevice_t; ohne Band gilt SA_MODE_GET_FREQ_BY_FREQ
                fc.write(
                    "saDevice",
                    [2, ch, power, u8::from(pit) << 1 | u8::from(band == 0)],
                );
            }
            4 => {
                fc.write("vtx_tramp.c:trampStatus", 3u8);
                fc.write("vtx_common.c:selectedBand", band);
                fc.write("vtx_common.c:selectedChannel", channel);
                let t = self.cfg.get::<VtxTableConfig>();
                let i = usize::from(band * 8 + channel).wrapping_sub(9);
                let freq = t.frequency.get(i).copied().unwrap_or(0);
                fc.write("vtx_tramp.c:trampCurFreq", u32::from(freq));
                fc.write("vtx_tramp.c:trampConfPower", value);
                fc.write("vtx_tramp.c:trampConfPitMode", u8::from(pit));
            }
            5 => {
                fc.write("mspVtxStatus", 1u32); // MSP_VTX_STATUS_READY
                fc.write("vtx_msp.c:mspConfBand", band);
                fc.write("vtx_msp.c:mspConfChannel", channel);
                fc.write("vtx_msp.c:mspConfPower", value);
                fc.write("vtx_msp.c:mspConfPitMode", u8::from(pit));
            }
            t => panic!("kein Videosender eingestellt: {t}"),
        }
    }
}
