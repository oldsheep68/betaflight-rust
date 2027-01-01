// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c
//! Verarbeitung eines Empfängerpakets, Teil 1: `processRx` aus `core.c`.
//! Kanäle lesen, Signalverlust anwenden, Failsafe melden, Funkstärke
//! glätten, Gasüberwachung und Regler-Freigabe. Die Betriebsarten
//! (`processRxModes`) sind nicht Teil dieser Aufgabe (T-930).
//!
//! `isFixedWing()` und `launchWingHoldsIterm()` gelten hier als falsch
//! (Oberflächenmodelle sind nicht portiert), wie in `arm.rs`.

use bf_config::gen_pg::{
    FailsafeConfig, Flight3DConfig, PidConfig, PidProfiles, RxConfig, RxFailsafeChannelConfigs,
    SystemConfig,
};
use bf_config::pg::Config;
use bf_flight::pid::Pid;
use bf_flight::rc_smoothing::RxRate;
use bf_flight::shared::{feature, rc_norm_to_us, BoxId, DisarmReason, Shared};
use bf_rx::channels::Channels;
use bf_rx::link::Link;
use bf_rx::receiver::Receiver;
use bf_rx::signal::{Signal, SignalConfig};

use crate::arm::{ArmControl, LaunchState};
use crate::failsafe::Failsafe;
use crate::rc_controls::{throttle_low, throttle_percent};

/// C: `FAILSAFE_POWER_ON_DELAY_US` (`src/main/flight/failsafe.h:25`)
pub const FAILSAFE_POWER_ON_DELAY_US: u32 = 5 * 1000 * 1000;

/// Alles, was `processRx` anfasst.
pub struct RxCtx<'a> {
    pub sh: &'a mut Shared,
    pub signal: &'a mut Signal,
    pub channels: &'a mut Channels,
    pub link: &'a mut Link,
    pub failsafe: &'a mut Failsafe,
    pub arm: &'a mut ArmControl,
    pub pid: &'a mut Pid,
    pub rate: &'a mut RxRate,
    /// 12-Bit-Rohwert des RSSI-Eingangs, wenn es einen gibt. C: `adcGetValue(ADC_RSSI)`
    pub rssi_adc: Option<u16>,
}

/// Zustand von `processRx` (`src/main/fc/core.c:882`).
pub struct RxProcess {
    /// C: `static bool isAirmodeActive` in `processRx`.
    is_airmode_active: bool,
}

impl RxProcess {
    pub fn new() -> Self {
        Self {
            is_airmode_active: false,
        }
    }

    /// C: `isAirmodeActive` aus `processRx`, für Diagnose und Tests.
    pub fn is_airmode_active(&self) -> bool {
        self.is_airmode_active
    }

    /// C: `processRx` (`src/main/fc/core.c:882`).
    /// `false`: nichts zu tun. `now_ms` ist `millis()`, eine eigene Uhr: Aus `now_us` berechnet,
    /// spränge sie nach 71 Minuten zurück und löste Failsafe aus. `frame_us` = Rahmenzeit des Empfängers
    /// (`rxRuntimeState.lastRcFrameTimeUs`, 0 = unbekannt).
    ///
    /// Der Aufrufer hat vor diesem Aufruf `rxFrameCheck` nachgebildet:
    /// `rx.status()` gelesen, `signal.check()` aufgerufen und bei neuem
    /// Rahmen `link.report()` ausgeführt. `signal.processing_required`
    /// zeigt an, ob ein Paket zu verarbeiten ist.
    pub fn run(
        &mut self,
        c: &mut RxCtx,
        rx: &Receiver,
        cfg: &Config,
        now_us: u32,
        now_ms: u32,
        frame_us: u32,
    ) -> bool {
        // C: `calculateRxChannelsAndUpdateFailsafe` (`src/main/rx/rx.c:834`)
        if !c.signal.processing_required {
            return false;
        }

        let rx_cfg = cfg.get::<RxConfig>();
        let failsafe_cfg = cfg.get::<FailsafeConfig>();
        let f3d_cfg = cfg.get::<Flight3DConfig>();

        // C: `rxFailsafeChannelConfigs(channel)` für alle 18 Kanäle.
        let mut rxfail = [RxFailsafeChannelConfigs { mode: 0, step: 0 }; 18];
        for (i, slot) in rxfail.iter_mut().enumerate() {
            *slot = *cfg.get_at::<RxFailsafeChannelConfigs>(i);
        }

        // C: `readRxChannelsApplyRanges` (`src/main/rx/rx.c:722`)
        c.channels.read(rx_cfg, |ch| rx.raw(ch));

        // C: `detectAndApplySignalLossBehaviour` (`src/main/rx/rx.c:748`)
        let signal_cfg = SignalConfig {
            rx: rx_cfg,
            rxfail: &rxfail,
            failsafe: failsafe_cfg,
            flight3d: f3d_cfg,
        };
        c.signal
            .apply(now_ms, c.sh, &c.channels.raw, c.channels.count, &signal_cfg);

        // C: `failsafeOnValidDataReceived` / `failsafeOnValidDataFailed`
        // (`src/main/rx/rx.c:826-832`)
        if c.signal.flight_channels_valid {
            c.failsafe.on_valid_data(now_ms, c.sh);
        } else {
            c.failsafe.on_failed_data(now_ms, c.sh);
        }

        // C: `updateRcRefreshRate` (`src/main/fc/rc.c:280`)
        c.rate.update(now_us, c.signal.receiving, frame_us);

        // C: in 3D mode, we need to be able to disarm by switch at any time
        if c.sh.has_feature(feature::F3D) && !c.sh.box_active(BoxId::Arm) {
            c.sh.disarm(DisarmReason::Switch);
        }

        // C: `updateRSSI` (`src/main/rx/rx.c:940`).
        // Der RSSI-Kanal wird aus `rcData` gelesen wie in
        // `updateRSSIPWM` (`src/main/rx/rx.c:912`).
        let channel_us = if rx_cfg.rssi_channel > 0 {
            let index = usize::from(rx_cfg.rssi_channel - 1);
            // C: `int16_t pwmRssi = rcNormToUs(rcData[...])` (`rx.c:915`) —
            // die Zuweisung an `int16_t` schneidet die µs auf ganze Zahlen ab.
            f32::from(rc_norm_to_us(c.sh.rc_data.get(index).copied().unwrap_or(0.0)) as i16)
        } else {
            0.0
        };
        c.link.update(now_us, rx_cfg, c.rssi_adc, channel_us);

        // C: `failsafeStartMonitoring` nach der Einschaltverzögerung
        if now_us > FAILSAFE_POWER_ON_DELAY_US && !c.failsafe.is_monitoring() {
            c.failsafe.start_monitoring();
        }

        // C: `calculateThrottleStatus` / `calculateThrottlePercentAbs`
        let throttle_active = !throttle_low(c.sh, rx_cfg, f3d_cfg);
        let throttle_percent = throttle_percent(c.sh, rx_cfg, f3d_cfg).unsigned_abs();

        // C: `isLaunchControlActive()` — vor `launch_update` gelesen, wie in C.
        let launch_control_active = c.sh.launch_control;

        if c.sh.armed() {
            if throttle_percent >= rx_cfg.airModeActivateThreshold {
                // Latch true until disarm
                c.sh.throttle_raised = true;
            }
            if c.sh.airmode && !launch_control_active {
                self.is_airmode_active = c.sh.throttle_raised;
            }
        } else {
            c.sh.throttle_raised = false;
            self.is_airmode_active = false;
        }

        // Note: If Airmode is enabled, on arming, iTerm and PIDs will be off
        // until throttle exceeds the threshold (OFF while disarmed).
        // If not, iTerm will be off at low throttle, with
        // pidStabilisationState determining whether PIDs will be active.
        let system_cfg = cfg.get::<SystemConfig>();
        let pid_profile = cfg.get_at::<PidProfiles>(usize::from(system_cfg.pidProfileIndex));

        if c.sh.armed() && (self.is_airmode_active || throttle_active || launch_control_active) {
            // `isFixedWing()` und `launchWingHoldsIterm()` sind falsch.
            c.pid.set_iterm_reset(false);
            c.pid.set_stabilisation(true);
        } else {
            c.pid.set_iterm_reset(true);
            c.pid.set_stabilisation(pid_profile.pidAtMinThrottle != 0);
        }

        // C: Runaway-Deaktivierungsabschnitt (`src/main/fc/core.c:936`)
        let pid_cfg = cfg.get::<PidConfig>();
        c.arm
            .runaway_deactivate(c.sh, pid_cfg, now_us, throttle_percent, throttle_active);

        // C: Launch-Control-Abschnitt (`src/main/fc/core.c:1000`).
        // `pidResetIterm()` beim Auslösen übernimmt dieser Aufrufer.
        let previous_launch = c.arm.launch;
        c.arm.launch_update(
            c.sh,
            throttle_percent,
            pid_profile.launchControlThrottlePercent,
            pid_profile.launchControlAllowTriggerReset != 0,
        );
        if previous_launch == LaunchState::Active && c.arm.launch == LaunchState::Triggered {
            // C: `pidResetIterm()` (`src/main/flight/pid.c:320`)
            for axis in 0..3 {
                if let Some(p) = c.sh.pid.get_mut(axis) {
                    p.i = 0.0;
                }
            }
        }

        true
    }
}

impl Default for RxProcess {
    fn default() -> Self {
        Self::new()
    }
}
