// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/tasks.c (taskTelemetry) und src/main/telemetry/crsf.c

//! Telemetrie über die Schnittstelle des Empfängers. Angeschlossen ist CRSF (auch ELRS) mit fester Baudrate.
//!
//! Noch nicht angeschlossen: MSP und Menü über CRSF, Baudraten-Verhandlung (CRSF V3) und die übrigen Protokolle.

use bf_config::gen_pg::{FeatureConfig, GpsRescueConfig, SystemConfig, TelemetryConfig};
use bf_config::pg::Config;
use bf_flight::shared::feature;
use bf_io::data::FlightData;
use bf_io::telemetry::crsf_schedule::{CrsfTelemetry, Link};
use bf_io::telemetry::Frame;
use bf_rx::receiver::Receiver;

/// C: `TASK_PERIOD_HZ(500)` für CRSF (tasks.c:703)
pub const CRSF_PERIOD_US: i32 = 2_000;

pub struct Telemetry {
    crsf: Option<CrsfTelemetry>,
    /// C: `telemetryBuf`; geht erst im nächsten Durchgang hinaus.
    waiting: Option<Frame>,
}

impl Telemetry {
    /// C: `telemetryInit`, nur mit `FEATURE_TELEMETRY` (init.c:1046)
    pub fn new(cfg: &Config, receiver: &Receiver, data: &FlightData) -> Self {
        let wanted = cfg.get::<FeatureConfig>().enabledFeatures & feature::TELEMETRY != 0;
        let crsf = (wanted && matches!(receiver, Receiver::Crsf(_)))
            .then(|| CrsfTelemetry::new(data, cfg.get::<TelemetryConfig>()));
        Self {
            crsf,
            waiting: None,
        }
    }

    /// Der Task muss laufen.
    pub fn used(&self) -> bool {
        self.crsf.is_some()
    }

    /// Rahmen aus dem letzten Durchgang, jetzt zu senden. C: `crsfRxSendTelemetryData`
    pub fn take_waiting(&mut self) -> Option<Frame> {
        self.waiting.take()
    }

    /// Bereitet höchstens einen Rahmen vor. C: src/main/telemetry/crsf.c:1337 (`handleCrsfTelemetry`)
    pub fn prepare(&mut self, now_us: u32, cfg: &Config, receiver: &mut Receiver, d: &FlightData) {
        let Some(crsf) = &mut self.crsf else {
            return;
        };
        if let Receiver::Crsf(rx) = receiver {
            if rx.take_ping() {
                crsf.request_device_info();
            }
        }
        let board = &cfg.get::<SystemConfig>().boardIdentifier;
        let end = board.iter().position(|&b| b == 0).unwrap_or(board.len());
        let link = Link {
            busy: self.waiting.is_some(),
            // Beides erst nach einer Baudraten-Verhandlung (crsf.c:729)
            event_driven: false,
            v3: false,
            // Wirkt nur mit `FEATURE_GPS`; das GPS ist noch nicht angeschlossen.
            rescue_min_sats: Some(cfg.get::<GpsRescueConfig>().minSats),
            board: board.get(..end).unwrap_or(&[]),
        };
        if let Some(frame) = crsf.process(now_us, d, cfg.get::<TelemetryConfig>(), &link) {
            self.waiting = Some(frame);
        }
    }
}
