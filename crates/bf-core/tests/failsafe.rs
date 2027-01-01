// SPDX-License-Identifier: GPL-3.0-or-later
//! T-910: Failsafe-Ablauf gegen den C-Code, alle 10 ms Vergleich von
//! `phase`, `rxLinkState`, `active`, `armingFlags`, `armingDisableFlags`
//! und `flightModeFlags` bei derselben Zeit- und Ereignisfolge.

use bf_config::gen_pg::{FailsafeConfig, Flight3DConfig, RxConfig};
use bf_config::pg;
use bf_core::failsafe::{
    Failsafe, Phase, BEEPER_RX_LOST, BEEPER_RX_LOST_LANDING, MILLIS_PER_SECOND,
    MILLIS_PER_TENTH_SECOND, PERIOD_RXDATA_RECOVERY, PROCEDURE_AUTO_LANDING, PROCEDURE_DROP_IT,
    PROCEDURE_GPS_RESCUE, SWITCH_MODE_KILL, SWITCH_MODE_STAGE1, SWITCH_MODE_STAGE2,
};
use bf_core::rc_controls::throttle_low;
use bf_flight::shared::{arming, disable, mode, BoxId, DisarmReason, Shared, THROTTLE};
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

const HIGH: f32 = 1.0;
const LOW: f32 = -1.0;
const BOX_FAILSAFE_BIT: u64 = 1 << BoxId::Failsafe as u64;

/// Beobachtete Zweige der Folge: Phasenübergänge und Ereignisse.
#[derive(Default)]
struct Seen {
    transitions: Vec<(Phase, Phase)>,
    link_down: bool,
    link_up: bool,
    active: bool,
    events: bool,
    disarm: bool,
    beeper_lost: bool,
    beeper_landing: bool,
    rx_failsafe_disable: bool,
    failsafe_disable: bool,
}

impl Seen {
    fn transition(&self, from: Phase, to: Phase) -> bool {
        self.transitions.contains(&(from, to))
    }
}

struct Driver {
    fc: Fc,
    fs: Failsafe,
    sh: Shared,
    fcfs: FailsafeConfig,
    rx: RxConfig,
    f3d: Flight3DConfig,
    seen: Seen,
    prev_phase: Phase,
    prev_link_up: bool,
    prev_armed: bool,
}

impl Driver {
    fn setup(
        edit: impl FnOnce(&mut FailsafeConfig),
        armed: bool,
        throttle: f32,
        box_on: bool,
    ) -> Self {
        let mut cfg = test_config();
        edit(cfg.get_mut::<FailsafeConfig>());
        let fcfs = *cfg.get_mut::<FailsafeConfig>();
        let rx = *cfg.get_mut::<RxConfig>();
        let f3d = *cfg.get_mut::<Flight3DConfig>();
        let fc = Fc::new();
        fc.boot(&cfg);
        let idx = pg::find(1).expect("Failsafe-Gruppe");
        assert!(fc.set_pg(1, cfg.bytes(idx)), "Failsafe-Gruppe in C setzen");
        fc.call("failsafeReset");
        fc.call("failsafeStartMonitoring");
        fc.set_time(0);
        let mut fs = Failsafe::new(&fcfs);
        fs.start_monitoring();
        let mut sh = Shared::new();
        // Boot-Grace-Time etc. aus dem C-Boot einmalig übernehmen;
        // danach entstehen Differenzen nur durch den Failsafe-Ablauf.
        sh.arming_disabled = fc.arming_disable_flags();
        let mut driver = Self {
            fc,
            fs,
            sh,
            fcfs,
            rx,
            f3d,
            seen: Seen::default(),
            prev_phase: Phase::Idle,
            prev_link_up: false,
            prev_armed: false,
        };
        driver.set_armed(armed);
        driver.set_box(box_on);
        driver.set_throttle(throttle);
        driver
    }

    fn set_armed(&mut self, on: bool) {
        self.fc
            .write::<u8>("armingFlags", if on { arming::ARMED } else { 0 });
        if on {
            self.sh.arming_flags |= arming::ARMED;
        } else {
            self.sh.arming_flags &= !arming::ARMED;
        }
        self.prev_armed = on;
    }

    fn set_box(&mut self, on: bool) {
        self.fc.write::<u64>(
            "rcModeActivationMask",
            if on { BOX_FAILSAFE_BIT } else { 0 },
        );
        self.sh.boxes.set(BoxId::Failsafe as u8, on);
    }

    fn set_throttle(&mut self, throttle: f32) {
        let mut rc = [0.0; 18];
        rc[THROTTLE] = throttle;
        self.fc.write::<[f32; 18]>("rcData", rc);
        self.sh.rc_data = rc;
    }

    /// Ein 10-ms-Takt: Ereignisse, dann `check_period` und `update` auf beiden Seiten.
    #[allow(clippy::too_many_arguments)]
    fn tick(
        &mut self,
        t: u32,
        valid: bool,
        failed: bool,
        throttle: f32,
        armed: Option<bool>,
        box_on: Option<bool>,
        crash: bool,
    ) {
        self.fc.set_time(u64::from(t) * 1000);
        if let Some(a) = armed {
            self.set_armed(a);
        }
        if let Some(b) = box_on {
            self.set_box(b);
        }
        self.set_throttle(throttle);
        self.fc.set_field(
            "pidRuntime.inCrashRecoveryMode",
            if crash { 1.0 } else { 0.0 },
        );
        if valid {
            self.fc.call("failsafeOnValidDataReceived");
            self.fs.on_valid_data(t, &mut self.sh);
        }
        if failed {
            self.fc.call("failsafeOnValidDataFailed");
            self.fs.on_failed_data(t, &mut self.sh);
        }
        self.fc.call("failsafeCheckDataFailurePeriod");
        self.fs.check_period(t, &mut self.sh);
        let tl = throttle_low(&self.sh, &self.rx, &self.f3d);
        self.fc.call("failsafeUpdateState");
        self.fs
            .update(t, &mut self.sh, &self.fcfs, tl, crash, false);
        self.compare(t);
    }

    fn compare(&mut self, t: u32) {
        // SAFETY: `failsafe.c:failsafeState` ist eine statische Variable;
        // Offsets laut `src/main/flight/failsafe.h`: events 0, active 3, phase 36, rxLinkState 37.
        let base = self.fc.addr("failsafe.c:failsafeState") as *const u8;
        let (c_events, c_phase, c_link, c_active) = unsafe {
            (
                *(base as *const i16),
                *base.add(36),
                *base.add(37),
                *base.add(3),
            )
        };
        assert_eq!(self.fs.events, c_events, "events bei t={t}");
        assert_eq!(self.fs.phase as u8, c_phase, "phase bei t={t}");
        assert_eq!(self.fs.link_up as u8, c_link, "rxLinkState bei t={t}");
        assert_eq!(self.sh.failsafe_active as u8, c_active, "active bei t={t}");
        assert_eq!(
            self.sh.arming_flags,
            self.fc.read::<u8>("armingFlags"),
            "armingFlags bei t={t}"
        );
        assert_eq!(
            self.sh.arming_disabled,
            self.fc.arming_disable_flags(),
            "armingDisableFlags bei t={t}"
        );
        assert_eq!(
            self.sh.flight_mode,
            self.fc.read::<u16>("flightModeFlags"),
            "flightModeFlags bei t={t}"
        );
        if self.fs.phase != self.prev_phase {
            self.seen.transitions.push((self.prev_phase, self.fs.phase));
        }
        if !self.prev_link_up && self.fs.link_up {
            self.seen.link_up = true;
        }
        if self.prev_link_up && !self.fs.link_up {
            self.seen.link_down = true;
        }
        if self.sh.failsafe_active {
            self.seen.active = true;
        }
        if self.fs.events > 0 {
            self.seen.events = true;
        }
        if self.prev_armed && !self.sh.armed() {
            self.seen.disarm = true;
        }
        if self.sh.beeper == 2 {
            self.seen.beeper_lost = true;
        }
        if self.sh.beeper == 3 {
            self.seen.beeper_landing = true;
        }
        if self.sh.arming_disabled & disable::RX_FAILSAFE != 0 {
            self.seen.rx_failsafe_disable = true;
        }
        if self.sh.arming_disabled & disable::FAILSAFE != 0 {
            self.seen.failsafe_disable = true;
        }
        self.prev_phase = self.fs.phase;
        self.prev_link_up = self.fs.link_up;
        self.prev_armed = self.sh.armed();
    }

    /// Gültige Daten alle 10 ms von `from` bis `to` (inklusiv).
    fn feed_valid(&mut self, from: u32, to: u32, throttle: f32) {
        let mut t = from;
        while t <= to {
            self.tick(t, true, false, throttle, None, None, false);
            t += 10;
        }
    }

    /// Keine Daten von `from` bis `to` (inklusiv).
    fn no_feed(&mut self, from: u32, to: u32, throttle: f32) {
        let mut t = from;
        while t <= to {
            self.tick(t, false, false, throttle, None, None, false);
            t += 10;
        }
    }
}

fn default_cfg() -> FailsafeConfig {
    let mut cfg = test_config();
    *cfg.get_mut::<FailsafeConfig>()
}

#[test]
fn loss_throttle_high_lands_and_recovers_before_deadline() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0; // AUTO_LANDING
            c.failsafe_landing_time = 60;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    assert!(
        d.seen.link_up,
        "Link muss nach der Recovery-Periode oben sein"
    );
    d.no_feed(610, 3000, HIGH);
    assert!(d.seen.link_down, "Link muss fallen");
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    assert!(d.seen.beeper_landing, "LANDING-Piepton");
    d.feed_valid(3010, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::Landing, Phase::Idle),
        "LANDING -> IDLE durch Rückkehr"
    );
    assert!(!d.sh.failsafe_active);
    assert!(d.sh.armed(), "kein Abschalten bei Rückkehr vor Ablauf");
    assert_eq!(d.sh.flight_mode & mode::FAILSAFE, 0);
}

#[test]
fn loss_throttle_low_just_disarms() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 60;
        },
        true,
        LOW,
        false,
    );
    // Recovery (t=510) setzt throttleLowPeriod = 510 + 100 * 100 = 10510 ms.
    // JustDisarm braucht now > throttleLowPeriod in IDLE, also Link erst
    // danach verlieren.
    d.feed_valid(0, 12000, LOW);
    d.no_feed(12010, 14000, LOW);
    assert!(
        d.seen.transition(Phase::Idle, Phase::RxLossMonitoring),
        "JustDisarm -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten");
    assert!(d.seen.failsafe_disable, "disable::FAILSAFE");
    d.feed_valid(14010, 15000, LOW);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
    assert_eq!(d.sh.arming_disabled & disable::FAILSAFE, 0);
}

#[test]
fn landing_time_two_expires_then_recovers() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 2;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.no_feed(610, 6000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    assert!(
        d.seen.transition(Phase::Landing, Phase::RxLossMonitoring),
        "Ablauf -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten nach Ablauf");
    d.feed_valid(6010, 7000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
}

#[test]
fn landing_time_zero_disarms_immediately() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 0;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.no_feed(610, 3000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    assert!(
        d.seen.transition(Phase::Landing, Phase::RxLossMonitoring),
        "LANDING -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten");
    d.feed_valid(3010, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
}

#[test]
fn stage1_switch_drop_it_recovers_immediately() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_switch_mode = 0; // STAGE1
            c.failsafe_procedure = 1; // DROP_IT
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.tick(610, true, false, HIGH, None, Some(true), false);
    d.feed_valid(620, 1200, HIGH);
    d.no_feed(1210, 2800, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::RxLossMonitoring),
        "DROP_IT -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten");
    // Schalter war an: receivingRxDataPeriodPreset = 0, Rückkehr wirkt sofort.
    d.tick(2810, true, false, HIGH, None, Some(false), false);
    d.feed_valid(2820, 3500, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
}

#[test]
fn kill_switch_disarms_at_once() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_switch_mode = 1; // KILL
            c.failsafe_procedure = 1;
        },
        true,
        HIGH,
        false,
    );
    // Erst bis zur Rückkehr in IDLE (1020 ms: Monitoring-Periode aus dem
    // initialen DROP_IT), dann KILL-Schalter aus IDLE.
    d.feed_valid(0, 1100, HIGH);
    assert_eq!(d.fs.phase, Phase::Idle, "vor KILL in IDLE");
    assert!(d.fs.link_up, "vor KILL Link oben");
    let events_before = d.fs.events;
    // Wieder armieren (der initiale DROP_IT hatte abgeschaltet), dann KILL.
    d.tick(1110, true, false, HIGH, Some(true), Some(true), false);
    assert_eq!(d.fs.phase, Phase::RxLossMonitoring, "KILL -> MONITORING");
    assert!(d.sh.failsafe_active, "KILL setzt active");
    assert_eq!(d.fs.events, events_before + 1, "KILL zählt events");
    assert!(d.seen.disarm, "sofortiges Abschalten");
    assert!(d.seen.active, "active");
    d.feed_valid(1120, 2000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
}

#[test]
fn stage2_switch_forces_loss_with_throttle_high() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_switch_mode = 2; // STAGE2
            c.failsafe_procedure = 1;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.tick(610, true, false, HIGH, None, Some(true), false);
    assert!(
        d.seen.transition(Phase::Idle, Phase::RxLossMonitoring),
        "STAGE2 -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten");
    d.tick(620, true, false, HIGH, None, Some(false), false);
    d.feed_valid(630, 1500, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
}

#[test]
fn stage2_switch_with_throttle_low_just_disarms() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_switch_mode = 2;
            c.failsafe_procedure = 0;
        },
        true,
        LOW,
        false,
    );
    // Erst Link lange oben lassen (throttleLowPeriod = 10510 ms aus der
    // Recovery), dann STAGE2-Schalter: erzwungener Verlust + abgelaufene
    // Periode -> JustDisarm.
    d.feed_valid(0, 12000, LOW);
    d.tick(12010, true, false, LOW, None, Some(true), false);
    assert!(
        d.seen.transition(Phase::Idle, Phase::RxLossMonitoring),
        "JustDisarm -> MONITORING"
    );
    assert!(d.seen.disarm, "Abschalten");
    d.tick(12020, true, false, LOW, None, Some(false), false);
    d.feed_valid(12030, 13000, LOW);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
}

#[test]
fn drop_it_without_switch_waits_recovery_period() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 1; // DROP_IT
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.no_feed(610, 3000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::RxLossMonitoring),
        "IDLE -> MONITORING"
    );
    assert!(
        !d.seen.transition(Phase::Idle, Phase::Landing),
        "kein LANDING bei DROP_IT"
    );
    d.feed_valid(3010, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
    assert!(!d.sh.failsafe_active);
}

/// GPS Rescue ist noch nicht portiert: Rust landet dann genau wie C mit „Landen".
#[test]
fn gps_rescue_lands_like_auto_landing() {
    for back in [false, true] {
        let mut d = Driver::setup(
            |c| {
                c.failsafe_procedure = PROCEDURE_AUTO_LANDING;
                c.failsafe_landing_time = 2;
            },
            true,
            HIGH,
            false,
        );
        d.fcfs.failsafe_procedure = PROCEDURE_GPS_RESCUE;
        d.feed_valid(0, 1000, HIGH);
        d.no_feed(1010, 3000, HIGH);
        assert_eq!(d.fs.phase, Phase::Landing);
        assert_eq!(d.sh.flight_mode & mode::GPS_RESCUE, 0);
        if back {
            d.feed_valid(3010, 4000, HIGH);
            assert!(d.sh.armed() && d.fs.phase == Phase::Idle);
        } else {
            d.no_feed(3010, 6000, HIGH);
            assert!(!d.sh.armed(), "nach der Landezeit sind die Motoren aus");
        }
    }
}

/// Mit GPS Rescue schaltet C bei wenig Gas nicht sofort ab. Rust landet dann und schaltet nach der Landezeit ab.
#[test]
fn gps_rescue_at_low_throttle_lands_first() {
    let mut cfg = default_cfg();
    cfg.failsafe_procedure = PROCEDURE_GPS_RESCUE;
    cfg.failsafe_landing_time = 2;
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    for (now, phase, armed) in [
        (20_000, Phase::Landing, true),
        (22_000, Phase::Landing, true),
        (22_001, Phase::RxLossMonitoring, false),
    ] {
        fs.update(now, &mut sh, &cfg, true, false, false);
        assert_eq!((fs.phase, sh.armed()), (phase, armed), "bei {now} ms");
        assert!(sh.failsafe_active);
    }
}

#[test]
fn disarm_during_landing_goes_to_monitoring() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 60;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.no_feed(610, 3000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    d.tick(3010, false, false, HIGH, Some(false), None, false);
    assert!(
        d.seen.transition(Phase::Landing, Phase::RxLossMonitoring),
        "LANDING -> MONITORING"
    );
    d.feed_valid(3020, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
}

#[test]
fn crash_recovery_during_landing_goes_to_monitoring() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 60;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.no_feed(610, 3000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    d.tick(3010, false, false, HIGH, None, None, true);
    assert!(
        d.seen.transition(Phase::Landing, Phase::RxLossMonitoring),
        "LANDING -> MONITORING"
    );
    d.feed_valid(3020, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::RxLossMonitoring, Phase::Idle),
        "MONITORING -> IDLE"
    );
}

#[test]
fn suspend_failed_and_resume_shift_the_drop() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 60;
            c.failsafe_delay = 15;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    // suspend: validRxDataReceivedAt += 200 ms, Drop erst bei 2310 statt 2110.
    // SAFETY: Signatur aus failsafe.h.
    unsafe { d.fc.func::<extern "C" fn(u32)>("failsafeOnRxSuspend")(200_000) };
    d.fs.suspend(200_000);
    let mut t = 610;
    while t <= 2300 {
        d.tick(t, false, false, HIGH, None, None, false);
        t += 10;
    }
    assert!(!d.seen.link_down, "kein Drop vor 2310 wegen suspend");
    d.tick(2310, false, false, HIGH, None, None, false);
    assert!(d.seen.link_down, "Drop bei 2310");
    // failed-Daten halten den Link unten; Rückkehr braucht die Recovery-Periode.
    let mut t = 2320;
    while t <= 2600 {
        d.tick(t, false, true, HIGH, None, None, false);
        t += 10;
    }
    let mut t = 2610;
    while t <= 3200 {
        d.tick(t, true, false, HIGH, None, None, false);
        t += 10;
    }
    assert!(
        d.seen.transition(Phase::Landing, Phase::Idle),
        "LANDING -> IDLE"
    );
}

#[test]
fn unarmed_switch_toggles_failsafe_mode() {
    let mut d = Driver::setup(
        |c| {
            c.failsafe_switch_mode = 0;
        },
        false,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    assert_eq!(d.sh.flight_mode & mode::FAILSAFE, 0);
    d.tick(610, true, false, HIGH, None, Some(true), false);
    assert_eq!(
        d.sh.flight_mode & mode::FAILSAFE,
        mode::FAILSAFE,
        "Schalter an, unarmed"
    );
    d.tick(620, true, false, HIGH, None, Some(false), false);
    assert_eq!(
        d.sh.flight_mode & mode::FAILSAFE,
        0,
        "Schalter aus, unarmed"
    );
    assert!(!d.sh.failsafe_active);
}

#[test]
fn all_branches_seen() {
    // Eine Folge mit Verlust, Landen, Ablauf, Rückkehr, STAGE2 und KILL.
    let mut d = Driver::setup(
        |c| {
            c.failsafe_procedure = 0;
            c.failsafe_landing_time = 2;
            c.failsafe_switch_mode = 2;
        },
        true,
        HIGH,
        false,
    );
    d.feed_valid(0, 600, HIGH);
    d.tick(610, true, false, HIGH, None, Some(true), false);
    d.no_feed(620, 4000, HIGH);
    assert!(
        d.seen.transition(Phase::Idle, Phase::Landing),
        "IDLE -> LANDING"
    );
    d.feed_valid(4010, 5000, HIGH);
    assert!(
        d.seen.transition(Phase::Landing, Phase::Idle),
        "LANDING -> IDLE"
    );
    assert!(d.seen.link_down && d.seen.link_up);
    assert!(d.seen.active && d.seen.events && d.seen.disarm);
    assert!(d.seen.beeper_lost && d.seen.beeper_landing);
    assert!(d.seen.rx_failsafe_disable && d.seen.failsafe_disable);
}

#[test]
fn update_before_monitoring_is_noop() {
    let cfg = default_cfg();
    let mut fs = Failsafe::new(&cfg);
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    sh.failsafe_active = true;
    fs.update(1000, &mut sh, &cfg, false, false, false);
    assert_eq!(fs.phase, Phase::Idle);
    assert!(sh.failsafe_active && sh.armed());
    assert_eq!(sh.flight_mode, 0);
}

#[test]
fn configurator_suppresses_beeper() {
    let cfg = default_cfg();
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    sh.rc_data[THROTTLE] = HIGH;
    fs.update(1000, &mut sh, &cfg, false, false, true);
    assert_eq!(sh.beeper, 0, "configurator unterdrückt Piepton");
    fs.update(1010, &mut sh, &cfg, false, false, false);
    assert_eq!(sh.beeper, 2, "ohne configurator BEEPER_RX_LOST");
}

#[test]
fn update_terminates_from_every_phase() {
    let cfg = default_cfg();
    for phase in [
        Phase::Idle,
        Phase::RxLossDetected,
        Phase::Landing,
        Phase::Landed,
        Phase::RxLossMonitoring,
        Phase::RxLossRecovered,
        Phase::GpsRescue,
        Phase::Autopilot,
    ] {
        let mut fs = Failsafe::new(&cfg);
        fs.start_monitoring();
        fs.phase = phase;
        fs.link_up = true;
        let mut sh = Shared::new();
        sh.arming_flags |= arming::ARMED;
        sh.rc_data[THROTTLE] = HIGH;
        fs.update(1000, &mut sh, &cfg, false, false, false);
        assert!(
            matches!(
                fs.phase,
                Phase::Idle | Phase::Landing | Phase::RxLossMonitoring
            ),
            "update endete in {phase:?} -> {:?}",
            fs.phase
        );
    }
}

#[test]
fn constants_match_c_enums_and_periods() {
    assert_eq!(PERIOD_RXDATA_RECOVERY, 100);
    assert_eq!(MILLIS_PER_TENTH_SECOND, 100);
    assert_eq!(MILLIS_PER_SECOND, 1000);
    assert_eq!(Phase::Idle as u8, 0);
    assert_eq!(Phase::RxLossDetected as u8, 1);
    assert_eq!(Phase::Landing as u8, 2);
    assert_eq!(Phase::Landed as u8, 3);
    assert_eq!(Phase::RxLossMonitoring as u8, 4);
    assert_eq!(Phase::RxLossRecovered as u8, 5);
    assert_eq!(Phase::GpsRescue as u8, 6);
    assert_eq!(Phase::Autopilot as u8, 7);
    assert_eq!(PROCEDURE_AUTO_LANDING, 0);
    assert_eq!(PROCEDURE_DROP_IT, 1);
    assert_eq!(PROCEDURE_GPS_RESCUE, 2);
    assert_eq!(SWITCH_MODE_STAGE1, 0);
    assert_eq!(SWITCH_MODE_KILL, 1);
    assert_eq!(SWITCH_MODE_STAGE2, 2);
    assert_eq!(BEEPER_RX_LOST, 2);
    assert_eq!(BEEPER_RX_LOST_LANDING, 3);
}

#[test]
fn reset_clamps_periods_and_clears_state_fields() {
    let mut cfg = default_cfg();
    cfg.failsafe_delay = 0;
    cfg.failsafe_recovery_delay = 0;
    let mut fs = Failsafe::new(&cfg);
    fs.events = 5;
    fs.monitoring = true;
    fs.rx_data_failure_period = 999;
    fs.rx_data_recovery_period = 999;
    fs.valid_rx_data_received_at = 999;
    fs.valid_rx_data_failed_at = 999;
    fs.throttle_low_period = 999;
    fs.landing_should_be_finished_at = 999;
    fs.receiving_rx_data_period = 999;
    fs.receiving_rx_data_period_preset = 999;
    fs.phase = Phase::GpsRescue;
    fs.link_up = true;
    fs.box_failsafe_switch_was_on = true;
    fs.reset(&cfg);
    assert_eq!(fs.rx_data_failure_period, 100, "delay 0 klemmt auf 100");
    assert_eq!(fs.rx_data_recovery_period, 100, "recovery 0 klemmt auf 100");
    assert_eq!(fs.valid_rx_data_received_at, 0);
    assert_eq!(fs.valid_rx_data_failed_at, 0);
    assert_eq!(fs.throttle_low_period, 0);
    assert_eq!(fs.landing_should_be_finished_at, 0);
    assert_eq!(fs.receiving_rx_data_period, 0);
    assert_eq!(fs.receiving_rx_data_period_preset, 100);
    assert_eq!(fs.phase, Phase::Idle);
    assert!(!fs.link_up);
    assert!(!fs.box_failsafe_switch_was_on);
    assert_eq!(fs.events, 5, "reset setzt events nicht zurück");
    cfg.failsafe_delay = 1;
    cfg.failsafe_recovery_delay = 1;
    fs.reset(&cfg);
    assert_eq!(
        fs.rx_data_failure_period, 100,
        "delay 1 = 100, nicht geklemmt"
    );
    assert_eq!(fs.rx_data_recovery_period, 100, "recovery 1 = 100");
    cfg.failsafe_delay = 2;
    cfg.failsafe_recovery_delay = 2;
    fs.reset(&cfg);
    assert_eq!(fs.rx_data_failure_period, 200);
    assert_eq!(fs.rx_data_recovery_period, 200);
}

#[test]
fn recovery_and_failure_boundaries_are_strictly_greater() {
    let mut cfg = default_cfg();
    cfg.failsafe_delay = 0;
    cfg.failsafe_recovery_delay = 0;
    let mut fs = Failsafe::new(&cfg);
    let mut sh = Shared::new();
    fs.on_valid_data(1000, &mut sh);
    assert!(!fs.link_up);
    fs.on_valid_data(1100, &mut sh);
    assert!(!fs.link_up, "100 ms genau: noch nicht > 100");
    fs.on_valid_data(1101, &mut sh);
    assert!(fs.link_up, "101 ms: > 100");
    let mut fs2 = Failsafe::new(&cfg);
    fs2.on_valid_data(2000, &mut sh);
    fs2.on_valid_data(2101, &mut sh);
    assert!(fs2.link_up, "Link erst durch Recovery hoch");
    fs2.check_period(2201, &mut sh);
    assert!(fs2.link_up, "2201: cmp 100 nicht > 100, Link bleibt");
    fs2.check_period(2202, &mut sh);
    assert!(!fs2.link_up, "2202: cmp 101 > 100, Link fällt");
}

#[test]
fn just_disarm_counts_events_by_one() {
    let mut cfg = default_cfg();
    cfg.failsafe_procedure = PROCEDURE_AUTO_LANDING;
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    fs.link_up = false;
    fs.throttle_low_period = 100;
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    fs.update(200, &mut sh, &cfg, true, false, false);
    assert_eq!(fs.events, 1, "JustDisarm zählt genau eins");
    assert!(sh.failsafe_active);
    assert_eq!(fs.phase, Phase::RxLossMonitoring);
    assert_eq!(sh.disarm_event, Some(DisarmReason::Failsafe));
    assert_eq!(sh.arming_disabled & disable::FAILSAFE, disable::FAILSAFE);
}

#[test]
fn switch_triggered_detection_sets_zero_recovery_preset() {
    let mut cfg = default_cfg();
    cfg.failsafe_procedure = PROCEDURE_AUTO_LANDING;
    cfg.failsafe_switch_mode = SWITCH_MODE_STAGE1;
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    fs.link_up = false;
    fs.throttle_low_period = 1000;
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    sh.boxes.set(BoxId::Failsafe as u8, true);
    fs.update(100, &mut sh, &cfg, false, false, false);
    assert_eq!(fs.phase, Phase::Landing);
    assert_eq!(fs.events, 1);
    assert_eq!(fs.receiving_rx_data_period_preset, 0, "Schalter: preset 0");
}

#[test]
fn silence_preserves_previous_beeper_value() {
    let cfg = default_cfg();
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    fs.link_up = true;
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    sh.beeper = BEEPER_RX_LOST_LANDING;
    fs.update(1000, &mut sh, &cfg, false, false, false);
    assert_eq!(
        sh.beeper, BEEPER_RX_LOST_LANDING,
        "kein Piepton: Wert bleibt"
    );
    sh.beeper = BEEPER_RX_LOST;
    fs.update(1010, &mut sh, &cfg, false, false, true);
    assert_eq!(sh.beeper, BEEPER_RX_LOST, "configurator: Wert bleibt");
}

/// Grenzen und Sperren aus den Datenereignissen, die im Takt von 10 ms nicht auffallen.
#[test]
fn data_events_set_and_clear_the_arming_block() {
    let mut cfg = default_cfg();
    cfg.failsafe_delay = 2;
    cfg.failsafe_recovery_delay = 2;
    let blocked = |sh: &Shared| sh.arming_disabled & disable::RX_FAILSAFE != 0;
    let mut fs = Failsafe::new(&cfg);
    let mut sh = Shared::new();
    // Die ersten gültigen Daten sperren, bis sie lange genug kommen
    fs.on_valid_data(1000, &mut sh);
    assert!(blocked(&sh) && !fs.link_up);
    fs.on_valid_data(1200, &mut sh);
    assert!(blocked(&sh) && !fs.link_up);
    fs.on_valid_data(1201, &mut sh);
    assert!(!blocked(&sh) && fs.link_up);
    // Ausfall: sofort gesperrt, die Verbindung gilt erst nach der Wartezeit als weg
    fs.on_failed_data(1401, &mut sh);
    assert!(blocked(&sh) && fs.link_up);
    fs.on_failed_data(1402, &mut sh);
    assert!(blocked(&sh) && !fs.link_up);
    // `resume` stellt sie sofort her, `suspend` verschiebt den letzten Empfang um ganze ms
    fs.resume(5000);
    assert!(fs.link_up);
    fs.suspend(10_999);
    sh.set_arming_disabled(disable::RX_FAILSAFE, false);
    fs.check_period(5210, &mut sh);
    assert!(fs.link_up && !blocked(&sh));
    fs.check_period(5211, &mut sh);
    assert!(!fs.link_up && blocked(&sh));
}

/// Nach der Rückkehr zählt die Zeit für „Gas unten" neu, mit der eingestellten Dauer.
#[test]
fn recovery_restarts_the_low_throttle_time() {
    let mut cfg = default_cfg();
    cfg.failsafe_throttle_low_delay = 3;
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    fs.phase = Phase::RxLossRecovered;
    fs.link_up = true;
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    sh.failsafe_active = true;
    fs.update(1000, &mut sh, &cfg, true, false, false);
    assert_eq!((fs.phase, sh.failsafe_active), (Phase::Idle, false));
    assert_eq!(fs.throttle_low_period, 1300);
}

/// Die Zeit für „Gas unten" läuft nur scharf und ab dem letzten Gasgeben; unscharf gilt sie als abgelaufen.
#[test]
fn low_throttle_time_starts_with_the_last_throttle() {
    let mut cfg = default_cfg();
    cfg.failsafe_throttle_low_delay = 3;
    let mut fs = Failsafe::new(&cfg);
    fs.start_monitoring();
    fs.link_up = true;
    let mut sh = Shared::new();
    sh.arming_flags |= arming::ARMED;
    fs.update(1000, &mut sh, &cfg, false, false, false);
    assert_eq!(fs.throttle_low_period, 1300);
    fs.update(1010, &mut sh, &cfg, true, false, false);
    assert_eq!(fs.throttle_low_period, 1300);
    sh.arming_flags = 0;
    fs.update(1020, &mut sh, &cfg, true, false, false);
    assert_eq!(fs.throttle_low_period, 0);
    // Rückkehr und Ruhezustand laufen im selben Takt
    fs.phase = Phase::RxLossRecovered;
    fs.update(1030, &mut sh, &cfg, true, false, false);
    assert_eq!((fs.phase, fs.throttle_low_period), (Phase::Idle, 0));
}
