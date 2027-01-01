// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/failsafe.c und src/main/flight/failsafe.h
//! Failsafe-Ablauf: Wartezeit, Landen oder Abschalten, Rückkehr der Verbindung.

use bf_config::gen_pg::FailsafeConfig;
use bf_flight::shared::{disable, mode, BoxId, DisarmReason, Shared};

/// C: `PERIOD_RXDATA_RECOVERY` (`src/main/flight/failsafe.h:34`)
pub const PERIOD_RXDATA_RECOVERY: u32 = 100;
/// C: `MILLIS_PER_TENTH_SECOND` (`src/main/flight/failsafe.h:26`)
pub const MILLIS_PER_TENTH_SECOND: u32 = 100;
/// C: `MILLIS_PER_SECOND` (`src/main/flight/failsafe.h:27`)
pub const MILLIS_PER_SECOND: u32 = 1000;

/// C: `failsafePhase_e` (`src/main/flight/failsafe.h:63`), gleiche Reihenfolge und Werte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Idle = 0,
    RxLossDetected = 1,
    Landing = 2,
    Landed = 3,
    RxLossMonitoring = 4,
    RxLossRecovered = 5,
    GpsRescue = 6,
    Autopilot = 7,
}

/// C: `FAILSAFE_PROCEDURE_AUTO_LANDING` (`src/main/flight/failsafe.h:77`).
pub const PROCEDURE_AUTO_LANDING: u8 = 0;
/// C: `FAILSAFE_PROCEDURE_DROP_IT` (`src/main/flight/failsafe.h:78`).
pub const PROCEDURE_DROP_IT: u8 = 1;
/// C: `FAILSAFE_PROCEDURE_GPS_RESCUE` (`src/main/flight/failsafe.h:80`).
pub const PROCEDURE_GPS_RESCUE: u8 = 2;

/// C: `FAILSAFE_SWITCH_MODE_STAGE1` (`src/main/flight/failsafe.h:87`).
pub const SWITCH_MODE_STAGE1: u8 = 0;
/// C: `FAILSAFE_SWITCH_MODE_KILL` (`src/main/flight/failsafe.h:88`).
pub const SWITCH_MODE_KILL: u8 = 1;
/// C: `FAILSAFE_SWITCH_MODE_STAGE2` (`src/main/flight/failsafe.h:89`).
pub const SWITCH_MODE_STAGE2: u8 = 2;

/// C: `BEEPER_RX_LOST` (`src/main/io/beeper.h:40`).
pub const BEEPER_RX_LOST: u8 = 2;
/// C: `BEEPER_RX_LOST_LANDING` (`src/main/io/beeper.h:41`).
pub const BEEPER_RX_LOST_LANDING: u8 = 3;

/// C: `cmp32` (`src/main/common/utils.h:128`), Vorzeichenvergleich auf `uint32_t`.
fn cmp32(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `failsafeState_t` (`src/main/flight/failsafe.h:93`). Die Reihenfolge der Felder
/// ist die der C-Struktur. `active` steht in `Shared::failsafe_active`, dort liest es der übrige Flugcode;
/// geschrieben wird es nur in [`Failsafe::update`].
#[derive(Clone, Debug)]
pub struct Failsafe {
    /// C: `events`
    pub events: i16,
    /// C: `monitoring`
    pub monitoring: bool,
    /// C: `rxDataFailurePeriod`
    pub rx_data_failure_period: u32,
    /// C: `rxDataRecoveryPeriod`
    pub rx_data_recovery_period: u32,
    /// C: `validRxDataReceivedAt`
    pub valid_rx_data_received_at: u32,
    /// C: `validRxDataFailedAt`
    pub valid_rx_data_failed_at: u32,
    /// C: `throttleLowPeriod`
    pub throttle_low_period: u32,
    /// C: `landingShouldBeFinishedAt`
    pub landing_should_be_finished_at: u32,
    /// C: `receivingRxDataPeriod`
    pub receiving_rx_data_period: u32,
    /// C: `receivingRxDataPeriodPreset`
    pub receiving_rx_data_period_preset: u32,
    /// C: `phase`
    pub phase: Phase,
    /// C: `rxLinkState`: `true` = `FAILSAFE_RXLINK_UP`.
    pub link_up: bool,
    /// C: `boxFailsafeSwitchWasOn`
    pub box_failsafe_switch_was_on: bool,
}

impl Failsafe {
    /// `failsafeInit` + `failsafeReset`.
    pub fn new(cfg: &FailsafeConfig) -> Self {
        let mut fs = Self {
            events: 0,
            monitoring: false,
            rx_data_failure_period: 0,
            rx_data_recovery_period: 0,
            valid_rx_data_received_at: 0,
            valid_rx_data_failed_at: 0,
            throttle_low_period: 0,
            landing_should_be_finished_at: 0,
            receiving_rx_data_period: 0,
            receiving_rx_data_period_preset: 0,
            phase: Phase::Idle,
            link_up: false,
            box_failsafe_switch_was_on: false,
        };
        fs.reset(cfg);
        fs
    }

    /// C: `failsafeReset`. `active` bleibt dabei wie in C stehen.
    pub fn reset(&mut self, cfg: &FailsafeConfig) {
        self.rx_data_failure_period = u32::from(cfg.failsafe_delay) * MILLIS_PER_TENTH_SECOND;
        if self.rx_data_failure_period < PERIOD_RXDATA_RECOVERY {
            self.rx_data_failure_period = PERIOD_RXDATA_RECOVERY;
        }
        self.rx_data_recovery_period =
            u32::from(cfg.failsafe_recovery_delay) * MILLIS_PER_TENTH_SECOND;
        if self.rx_data_recovery_period < PERIOD_RXDATA_RECOVERY {
            self.rx_data_recovery_period = PERIOD_RXDATA_RECOVERY;
        }
        self.valid_rx_data_received_at = 0;
        self.valid_rx_data_failed_at = 0;
        self.throttle_low_period = 0;
        self.landing_should_be_finished_at = 0;
        self.receiving_rx_data_period = 0;
        self.receiving_rx_data_period_preset = self.rx_data_recovery_period;
        self.phase = Phase::Idle;
        self.link_up = false;
        self.box_failsafe_switch_was_on = false;
    }

    /// C: `failsafeStartMonitoring`.
    pub fn start_monitoring(&mut self) {
        self.monitoring = true;
    }

    /// C: `failsafeIsMonitoring`.
    pub fn is_monitoring(&self) -> bool {
        self.monitoring
    }

    /// C: `failsafeIsReceivingRxData`.
    pub fn is_receiving(&self) -> bool {
        self.link_up
    }

    /// C: `failsafeOnRxSuspend`.
    pub fn suspend(&mut self, us: u32) {
        self.valid_rx_data_received_at = self.valid_rx_data_received_at.wrapping_add(us / 1000);
    }

    /// C: `failsafeOnRxResume`.
    pub fn resume(&mut self, now_ms: u32) {
        self.valid_rx_data_received_at = now_ms;
        self.link_up = true;
    }

    /// C: `failsafeOnValidDataReceived`.
    pub fn on_valid_data(&mut self, now_ms: u32, sh: &mut Shared) {
        self.valid_rx_data_received_at = now_ms;
        if self.valid_rx_data_failed_at == 0 {
            self.valid_rx_data_failed_at = self.valid_rx_data_received_at;
            sh.set_arming_disabled(disable::RX_FAILSAFE, true);
        }
        if cmp32(self.valid_rx_data_received_at, self.valid_rx_data_failed_at)
            > self.receiving_rx_data_period_preset as i32
        {
            self.link_up = true;
            sh.set_arming_disabled(disable::RX_FAILSAFE, false);
        }
    }

    /// C: `failsafeOnValidDataFailed`.
    pub fn on_failed_data(&mut self, now_ms: u32, sh: &mut Shared) {
        sh.set_arming_disabled(disable::RX_FAILSAFE, true);
        self.valid_rx_data_failed_at = now_ms;
        if cmp32(self.valid_rx_data_failed_at, self.valid_rx_data_received_at)
            > self.rx_data_failure_period as i32
        {
            self.link_up = false;
        }
    }

    /// C: `failsafeCheckDataFailurePeriod`, alle 10 ms.
    pub fn check_period(&mut self, now_ms: u32, sh: &mut Shared) {
        if cmp32(now_ms, self.valid_rx_data_received_at) > self.rx_data_failure_period as i32 {
            self.link_up = false;
            sh.set_arming_disabled(disable::RX_FAILSAFE, true);
        }
    }

    /// C: `failsafeStartProcedure`.
    ///
    /// Die Rettung per GPS ist noch nicht portiert. Ihre Phase hat keine Zeitgrenze: Ohne den Regler dahinter flöge
    /// das Fluggerät weiter, bis der Akku leer ist. Darum wird wie in C ohne eingerichtete Rettung gelandet.
    fn start_procedure(
        &mut self,
        procedure: u8,
        now_ms: u32,
        sh: &mut Shared,
        cfg: &FailsafeConfig,
    ) {
        match procedure {
            PROCEDURE_AUTO_LANDING | PROCEDURE_GPS_RESCUE => {
                sh.set_mode(mode::FAILSAFE, true);
                self.phase = Phase::Landing;
                self.landing_should_be_finished_at =
                    now_ms.wrapping_add(u32::from(cfg.failsafe_landing_time) * MILLIS_PER_SECOND);
            }
            _ => {
                sh.set_mode(mode::FAILSAFE, true);
                self.phase = Phase::Landed;
            }
        }
    }

    /// C: `failsafeUpdateState`, alle 10 ms. `crash_recovery` ist
    /// `crashRecoveryModeActive()`, `configurator` `mspSerialIsConfiguratorActive()`.
    /// `throttle_low` ist `calculateThrottleStatus() == THROTTLE_LOW`.
    pub fn update(
        &mut self,
        now_ms: u32,
        sh: &mut Shared,
        cfg: &FailsafeConfig,
        throttle_low: bool,
        crash_recovery: bool,
        configurator: bool,
    ) {
        if !self.monitoring {
            return;
        }
        let mut receiving_rx_data = self.link_up;
        let armed = sh.armed();
        let mut beeper_mode: u8 = 0;
        if sh.box_active(BoxId::Failsafe) && cfg.failsafe_switch_mode == SWITCH_MODE_STAGE2 {
            receiving_rx_data = false;
        }
        if !receiving_rx_data && !configurator {
            beeper_mode = BEEPER_RX_LOST;
        }

        let mut reprocess = true;
        let mut iterations = 0u32;
        while reprocess {
            reprocess = false;
            iterations += 1;
            if iterations > 8 {
                // Strukturell höchstens 5 Durchläufe (Idle -> RxLossDetected ->
                // Landed -> RxLossMonitoring -> RxLossRecovered -> Idle).
                break;
            }
            match self.phase {
                Phase::Idle => {
                    self.box_failsafe_switch_was_on = sh.box_active(BoxId::Failsafe);
                    if armed {
                        if !throttle_low {
                            self.throttle_low_period = now_ms.wrapping_add(
                                u32::from(cfg.failsafe_throttle_low_delay)
                                    * MILLIS_PER_TENTH_SECOND,
                            );
                        }
                        if self.box_failsafe_switch_was_on
                            && cfg.failsafe_switch_mode == SWITCH_MODE_KILL
                        {
                            sh.failsafe_active = true;
                            self.events = self.events.wrapping_add(1);
                            sh.set_mode(mode::FAILSAFE, true);
                            self.phase = Phase::Landed;
                            self.receiving_rx_data_period_preset = self.rx_data_recovery_period;
                            reprocess = true;
                        } else if !receiving_rx_data {
                            if now_ms > self.throttle_low_period
                                && cfg.failsafe_procedure != PROCEDURE_GPS_RESCUE
                            {
                                sh.failsafe_active = true;
                                self.events = self.events.wrapping_add(1);
                                sh.set_mode(mode::FAILSAFE, true);
                                self.phase = Phase::Landed;
                                self.receiving_rx_data_period_preset = self.rx_data_recovery_period;
                            } else {
                                self.phase = Phase::RxLossDetected;
                            }
                            reprocess = true;
                        }
                    } else {
                        if self.box_failsafe_switch_was_on {
                            sh.set_mode(mode::FAILSAFE, true);
                        } else {
                            sh.set_mode(mode::FAILSAFE, false);
                        }
                        self.throttle_low_period = 0;
                    }
                }
                Phase::RxLossDetected => {
                    if receiving_rx_data {
                        self.phase = Phase::RxLossRecovered;
                    } else {
                        sh.failsafe_active = true;
                        self.events = self.events.wrapping_add(1);
                        self.start_procedure(cfg.failsafe_procedure, now_ms, sh, cfg);
                        if self.box_failsafe_switch_was_on {
                            self.receiving_rx_data_period_preset = 0;
                        } else {
                            self.receiving_rx_data_period_preset = self.rx_data_recovery_period;
                        }
                    }
                    reprocess = true;
                }
                Phase::Landing => {
                    if receiving_rx_data {
                        self.phase = Phase::RxLossRecovered;
                        reprocess = true;
                    } else {
                        if armed {
                            beeper_mode = BEEPER_RX_LOST_LANDING;
                        }
                        if now_ms > self.landing_should_be_finished_at || crash_recovery || !armed {
                            self.phase = Phase::Landed;
                            reprocess = true;
                        }
                    }
                }
                Phase::Landed => {
                    sh.disarm(DisarmReason::Failsafe);
                    sh.set_arming_disabled(disable::FAILSAFE, true);
                    self.receiving_rx_data_period =
                        now_ms.wrapping_add(self.receiving_rx_data_period_preset);
                    self.phase = Phase::RxLossMonitoring;
                    reprocess = true;
                }
                Phase::RxLossMonitoring => {
                    if receiving_rx_data {
                        if now_ms > self.receiving_rx_data_period {
                            self.phase = Phase::RxLossRecovered;
                            reprocess = true;
                        }
                    } else {
                        self.receiving_rx_data_period =
                            now_ms.wrapping_add(self.receiving_rx_data_period_preset);
                    }
                }
                Phase::RxLossRecovered => {
                    self.throttle_low_period = now_ms.wrapping_add(
                        u32::from(cfg.failsafe_throttle_low_delay) * MILLIS_PER_TENTH_SECOND,
                    );
                    self.phase = Phase::Idle;
                    sh.failsafe_active = false;
                    sh.set_mode(mode::GPS_RESCUE, false);
                    sh.set_mode(mode::FAILSAFE, false);
                    sh.set_arming_disabled(disable::FAILSAFE, false);
                    reprocess = true;
                }
                // Noch nicht portiert und nicht erreichbar; sicherheitshalber landen statt weiterfliegen
                Phase::GpsRescue | Phase::Autopilot => {
                    self.start_procedure(PROCEDURE_AUTO_LANDING, now_ms, sh, cfg);
                    reprocess = true;
                }
            }
        }
        if beeper_mode != 0 {
            sh.beeper = beeper_mode;
        }
    }
}
