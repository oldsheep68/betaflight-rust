// SPDX-License-Identifier: GPL-3.0-or-later
//! T-925: `processRx` gegen den C-Code. 20 s Paketfolge (250 Hz CRSF) mit
//! Scharfschalten, Gas, Airmode und Signalverlust. Verglichen nach jedem
//! Paket: `rcData`, `throttleRaised`, `armingFlags`, `armingDisableFlags`,
//! `pidRuntime.zeroThrottleItermReset`, `pidRuntime.pidStabilisationEnabled`,
//! `launchControlState`, dazu `isAirmodeActive`, der ganze `failsafeState`,
//! `pidData[axis].I` und `getRssi()`. Das Scharfschalten setzt der Test auf
//! beiden Seiten durch direktes Schreiben der Flags.
//!
//! Weitere Tests decken die Grenzwerte und Verzweigungen ab, die die Folge
//! nicht erreicht: Failsafe-Überwachungsstart exakt nach 5 s, Airmode-
//! Verriegelung nur bei eingeschaltetem Airmode, Entschärfen per Schalter nur
//! im 3D-Betrieb, RSSI-Kanal (Grenze 1 und Index `Kanal - 1`) und
//! Startkontrolle (Auslösen, I-Reset, Trigger-Reset).

use bf_config::gen_pg::{
    FailsafeConfig, FeatureConfig, PidProfiles, RxChannelRangeConfigs, RxConfig, SystemConfig,
};
use bf_config::pg::Config;
use bf_core::arm::{ArmControl, LaunchState};
use bf_core::failsafe::Failsafe;
use bf_core::rx_process::{RxCtx, RxProcess, FAILSAFE_POWER_ON_DELAY_US};
use bf_flight::pid::Pid;
use bf_flight::rc_smoothing::RxRate;
use bf_flight::shared::{arming, feature, BoxId, BoxMask, DisarmReason, Shared};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::Fc;
use bf_rx::channels::Channels;
use bf_rx::frame::LinkReport;
use bf_rx::link::{Link, RssiSource};
use bf_rx::receiver::Receiver;
use bf_rx::signal::Signal;

const STEP_US: u64 = 4_000; // 250 Hz CRSF
const ARM_BIT: u64 = 1 << (BoxId::Arm as u64);
const AIRMODE_BIT: u64 = 1 << (BoxId::Airmode as u64);
const LAUNCH_BIT: u64 = 1 << (BoxId::LaunchControl as u64);

/// C: `pidData[axis].I` für [`Harness::set_iterm`] und den Vergleich.
const PID_I_FIELDS: [&str; 3] = ["pidData[0].I", "pidData[1].I", "pidData[2].I"];

/// C: `failsafeState_t` (`src/main/flight/failsafe.h:93`) bis einschließlich
/// `boxFailsafeSwitchWasOn`; ein optionales Rescue-Plan-Feld liegt dahinter
/// und wird nicht gelesen. Enums sind u8 (`-fshort-enums`).
#[repr(C)]
#[derive(Clone, Copy)]
struct CFailsafeState {
    events: i16,
    monitoring: bool,
    active: bool,
    rx_data_failure_period: u32,
    rx_data_recovery_period: u32,
    valid_rx_data_received_at: u32,
    valid_rx_data_failed_at: u32,
    throttle_low_period: u32,
    landing_should_be_finished_at: u32,
    receiving_rx_data_period: u32,
    receiving_rx_data_period_preset: u32,
    phase: u8,
    rx_link_state: u8,
    box_failsafe_switch_was_on: bool,
}

/// Beobachtete Zweige der Folge.
#[derive(Default, Debug)]
struct Seen {
    run_false: u32,
    run_true: u32,
    armed: u32,
    disarmed: u32,
    throttle_raised_set: u32,
    airmode_active: u32,
    iterm_reset_on: u32,
    iterm_reset_off: u32,
    stab_on: u32,
    stab_off: u32,
    failsafe_monitoring: u32,
    signal_lost: u32,
    signal_recovered: u32,
    launch_triggered: u32,
}

struct Harness {
    fc: Fc,
    cfg: Config,
    // Rust-Zustand
    sh: Shared,
    signal: Signal,
    channels: Channels,
    link: Link,
    failsafe: Failsafe,
    arm: ArmControl,
    pid: Pid,
    rate: RxRate,
    process: RxProcess,
    receiver: Receiver,
    // Zeit
    now_us: u64,
    prev_us: u64,
    seen: Seen,
    prev_receiving: bool,
    prev_throttle_raised: bool,
    prev_launch: LaunchState,
}

impl Harness {
    fn new() -> Self {
        Self::with_config(|cfg| {
            // Gas-Schwellwert für Airmode auf 50 % setzen, damit die Folge ihn
            // sicher überschreitet.
            cfg.get_mut::<RxConfig>().airModeActivateThreshold = 50;
        })
    }

    fn with_config(edit: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = test_config();
        edit(&mut cfg);
        let fc = Fc::new();
        fc.boot(&cfg);

        let rx_cfg = *cfg.get::<RxConfig>();
        let failsafe_cfg = *cfg.get::<FailsafeConfig>();
        let system_cfg = *cfg.get::<SystemConfig>();
        let pid_profile = *cfg.get_at::<PidProfiles>(usize::from(system_cfg.pidProfileIndex));
        let ranges: [RxChannelRangeConfigs; 4] =
            std::array::from_fn(|i| *cfg.get_at::<RxChannelRangeConfigs>(i));

        // Initialwerte von C übernehmen.
        let features = fc.read::<u32>("runtimeFeatureMask");
        let arming_disabled = fc.arming_disable_flags();
        let rc_data = fc.read::<[f32; 18]>("rcData");
        let boot_us = fc.time();

        let mut sh = Shared::new();
        sh.features = features;
        sh.arming_disabled = arming_disabled;
        sh.rc_data = rc_data;

        let receiver = Receiver::new(&rx_cfg, features, boot_us as u32);
        let channel_count = receiver.channel_count();
        let channels = Channels::new(&rx_cfg, &ranges, channel_count);
        let signal = Signal::new((boot_us / 1000) as u32);
        let link = Link::new(&rx_cfg, 3 /* RX_PROVIDER_SERIAL */, false);
        let mut failsafe = Failsafe::new(&failsafe_cfg);
        // C-Startzustand übernehmen: Beim Laden der Konfiguration läuft
        // `resumeRxSignal()` → `failsafeOnRxResume()` (config.c:790), danach
        // gilt der Link als oben. `Failsafe::new` allein entspricht nur
        // `failsafeInit` + `failsafeReset`.
        let c_fs: CFailsafeState = fc.read("failsafe.c:failsafeState");
        failsafe.valid_rx_data_received_at = c_fs.valid_rx_data_received_at;
        failsafe.valid_rx_data_failed_at = c_fs.valid_rx_data_failed_at;
        failsafe.link_up = c_fs.rx_link_state == 1;
        let arm = ArmControl::new();
        let pid = Pid::new(&pid_profile, 125, true, rx_cfg.serialrx_provider);
        let rate = RxRate::new();
        let process = RxProcess::new();

        Self {
            fc,
            cfg,
            sh,
            signal,
            channels,
            link,
            failsafe,
            arm,
            pid,
            rate,
            process,
            receiver,
            now_us: boot_us,
            prev_us: boot_us,
            seen: Seen::default(),
            prev_receiving: false,
            prev_throttle_raised: false,
            prev_launch: LaunchState::Disabled,
        }
    }

    /// Schalterstellungen auf beiden Seiten setzen.
    fn set_boxes(&mut self, boxes: u64) {
        self.fc.write::<u64>("rcModeActivationMask", boxes);
        self.sh.boxes = BoxMask(boxes);
        // `airmodeEnabled` wird in C von `updateActivatedModes` gesetzt
        // (T-930); hier direkt, wie der Schalter es tun würde.
        let airmode = boxes & AIRMODE_BIT != 0 || self.sh.features & feature::AIRMODE != 0;
        self.fc.write::<bool>("rc_modes.c:airmodeEnabled", airmode);
        self.sh.airmode = airmode;
    }

    /// Scharfschalten auf beiden Seiten durch Setzen der Flags.
    fn set_armed(&mut self, on: bool) {
        let flags = if on { arming::ARMED } else { 0 };
        self.fc.write::<u8>("armingFlags", flags);
        self.sh.arming_flags = flags;
    }

    /// Startkontrollzustand auf beiden Seiten setzen (wie `tryArm()` es täte).
    fn set_launch(&mut self, state: LaunchState) {
        let v = match state {
            LaunchState::Disabled => 0u8,
            LaunchState::Active => 1,
            LaunchState::Triggered => 2,
        };
        self.fc.write::<u8>("core.c:launchControlState", v);
        self.arm.launch = state;
        self.sh.launch_control = state == LaunchState::Active;
    }

    /// I-Anteile auf beiden Seiten setzen (C: `pidData[axis].I`).
    fn set_iterm(&mut self, values: [f32; 3]) {
        for (axis, field) in PID_I_FIELDS.iter().enumerate() {
            self.fc.set_field(field, f64::from(values[axis]));
            if let Some(p) = self.sh.pid.get_mut(axis) {
                p.i = values[axis];
            }
        }
    }

    /// Ein Paket der Folge: Zeit um `STEP_US` weiter, beide Seiten laufen
    /// lassen, vergleichen.
    fn step(&mut self, feed: bool, channels: &[u16; 16], boxes: u64, armed: bool) {
        let now = self.now_us + STEP_US;
        self.step_at(now, feed, channels, boxes, armed);
    }

    /// Wie [`Harness::step`], aber mit absoluter Zeit (für Grenzwerte).
    fn step_at(&mut self, now_us: u64, feed: bool, channels: &[u16; 16], boxes: u64, armed: bool) {
        self.now_us = now_us;
        let now_us = self.now_us as u32;
        let delta = (self.now_us - self.prev_us) as i32;
        self.prev_us = self.now_us;

        self.fc.set_time(self.now_us);
        self.set_boxes(boxes);
        self.set_armed(armed);

        // --- C-Seite: Rahmen einspeisen, rxFrameCheck, processRx ---
        if feed {
            self.fc.serial_rx(0, &crsf_rc_frame(channels));
        }
        // SAFETY: Signatur aus rx.c.
        let check_fn = unsafe { self.fc.func::<extern "C" fn(u32, i32)>("rxFrameCheck") };
        check_fn(now_us, delta);
        // SAFETY: Signatur aus core.c.
        let process_fn = unsafe { self.fc.func::<extern "C" fn(u32) -> bool>("processRx") };
        let c_result = process_fn(now_us);

        // --- Rust-Seite: Bytes einspeisen, Status lesen, run ---
        if feed {
            let frame = crsf_rc_frame(channels);
            for &b in frame.iter() {
                self.receiver.byte(now_us, b);
            }
        }
        let mut link_report = LinkReport::default();
        let rust_status = self.receiver.status(now_us, &mut link_report);
        let new_frame = self.signal.check(now_us, rust_status);
        if new_frame {
            self.link.report(&link_report);
        }
        let frame_us = self.receiver.frame_time_us();

        let rust_result = {
            let mut ctx = RxCtx {
                sh: &mut self.sh,
                signal: &mut self.signal,
                channels: &mut self.channels,
                link: &mut self.link,
                failsafe: &mut self.failsafe,
                arm: &mut self.arm,
                pid: &mut self.pid,
                rate: &mut self.rate,
                rssi_adc: None,
            };
            self.process.run(
                &mut ctx,
                &self.receiver,
                &self.cfg,
                now_us,
                (self.now_us / 1000) as u32,
                frame_us,
            )
        };

        // Rückgabewerte müssen übereinstimmen.
        assert_eq!(
            c_result, rust_result,
            "processRx-Rückgabe bei now_us={}",
            self.now_us
        );

        if rust_result {
            self.seen.run_true += 1;
        } else {
            self.seen.run_false += 1;
        }

        self.compare();
        self.count_branches(armed);
    }

    /// Alle Vergleichswerte nach einem Paket.
    fn compare(&self) {
        let t = self.now_us;
        // rcData
        let c_rc = self.fc.read::<[f32; 18]>("rcData");
        for (i, (&c, &r)) in c_rc.iter().zip(self.sh.rc_data.iter()).enumerate() {
            assert_eq!(
                c.to_bits(),
                r.to_bits(),
                "rcData[{i}] bei now_us={t}: C={c:e} Rust={r:e}"
            );
        }
        // throttleRaised
        assert_eq!(
            self.fc.read::<bool>("core.c:throttleRaised"),
            self.sh.throttle_raised,
            "throttleRaised bei now_us={t}"
        );
        // armingFlags
        assert_eq!(
            self.fc.read::<u8>("armingFlags"),
            self.sh.arming_flags,
            "armingFlags bei now_us={t}"
        );
        // armingDisableFlags
        assert_eq!(
            self.fc.arming_disable_flags(),
            self.sh.arming_disabled,
            "armingDisableFlags bei now_us={t}"
        );
        // pidRuntime.zeroThrottleItermReset
        let c_iterm_reset = self.fc.field("pidRuntime.zeroThrottleItermReset") != 0.0;
        assert_eq!(
            c_iterm_reset, self.pid.rt.zero_throttle_iterm_reset,
            "zeroThrottleItermReset bei now_us={t}"
        );
        // pidRuntime.pidStabilisationEnabled
        let c_stab = self.fc.field("pidRuntime.pidStabilisationEnabled") != 0.0;
        assert_eq!(
            c_stab, self.pid.rt.pid_stabilisation_enabled,
            "pidStabilisationEnabled bei now_us={t}"
        );
        // launchControlState
        let c_launch = self.fc.read::<u8>("core.c:launchControlState");
        let rust_launch = match self.arm.launch {
            LaunchState::Disabled => 0,
            LaunchState::Active => 1,
            LaunchState::Triggered => 2,
        };
        assert_eq!(c_launch, rust_launch, "launchControlState bei now_us={t}");
        // isAirmodeActive (static in processRx)
        assert_eq!(
            self.fc.read::<bool>("isAirmodeActive"),
            self.process.is_airmode_active(),
            "isAirmodeActive bei now_us={t}"
        );
        // failsafeState vollständig
        let c_fs: CFailsafeState = self.fc.read("failsafe.c:failsafeState");
        let fs = &self.failsafe;
        assert_eq!(c_fs.events, fs.events, "failsafe.events bei now_us={t}");
        assert_eq!(
            c_fs.monitoring,
            fs.is_monitoring(),
            "failsafe.monitoring bei now_us={t}"
        );
        assert_eq!(
            c_fs.active, self.sh.failsafe_active,
            "failsafe.active bei now_us={t}"
        );
        assert_eq!(
            c_fs.rx_data_failure_period, fs.rx_data_failure_period,
            "failsafe.rxDataFailurePeriod bei now_us={t}"
        );
        assert_eq!(
            c_fs.rx_data_recovery_period, fs.rx_data_recovery_period,
            "failsafe.rxDataRecoveryPeriod bei now_us={t}"
        );
        assert_eq!(
            c_fs.valid_rx_data_received_at, fs.valid_rx_data_received_at,
            "failsafe.validRxDataReceivedAt bei now_us={t}"
        );
        assert_eq!(
            c_fs.valid_rx_data_failed_at, fs.valid_rx_data_failed_at,
            "failsafe.validRxDataFailedAt bei now_us={t}"
        );
        assert_eq!(
            c_fs.throttle_low_period, fs.throttle_low_period,
            "failsafe.throttleLowPeriod bei now_us={t}"
        );
        assert_eq!(
            c_fs.landing_should_be_finished_at, fs.landing_should_be_finished_at,
            "failsafe.landingShouldBeFinishedAt bei now_us={t}"
        );
        assert_eq!(
            c_fs.receiving_rx_data_period, fs.receiving_rx_data_period,
            "failsafe.receivingRxDataPeriod bei now_us={t}"
        );
        assert_eq!(
            c_fs.receiving_rx_data_period_preset, fs.receiving_rx_data_period_preset,
            "failsafe.receivingRxDataPeriodPreset bei now_us={t}"
        );
        assert_eq!(c_fs.phase, fs.phase as u8, "failsafe.phase bei now_us={t}");
        assert_eq!(
            c_fs.rx_link_state == 1,
            fs.is_receiving(),
            "failsafe.rxLinkState bei now_us={t}"
        );
        assert_eq!(
            c_fs.box_failsafe_switch_was_on, fs.box_failsafe_switch_was_on,
            "failsafe.boxFailsafeSwitchWasOn bei now_us={t}"
        );
        // pidData[axis].I (C: pidResetIterm setzt genau diese)
        for (axis, field) in PID_I_FIELDS.iter().enumerate() {
            let c_i = self.fc.field(field) as f32;
            let r_i = self.sh.pid[axis].i;
            assert_eq!(
                c_i.to_bits(),
                r_i.to_bits(),
                "pidData[{axis}].I bei now_us={t}: C={c_i:e} Rust={r_i:e}"
            );
        }
        // getRssi()
        // SAFETY: Signatur aus rx.c.
        let c_rssi = unsafe { self.fc.func::<extern "C" fn() -> u16>("getRssi")() };
        assert_eq!(
            c_rssi,
            self.link.rssi(self.cfg.get::<RxConfig>()),
            "getRssi bei now_us={t}"
        );
    }

    /// Zweigabdeckung zählen.
    fn count_branches(&mut self, armed: bool) {
        if armed {
            self.seen.armed += 1;
        } else {
            self.seen.disarmed += 1;
        }
        if self.sh.throttle_raised && !self.prev_throttle_raised {
            self.seen.throttle_raised_set += 1;
        }
        self.prev_throttle_raised = self.sh.throttle_raised;
        if self.pid.rt.zero_throttle_iterm_reset {
            self.seen.iterm_reset_on += 1;
        } else {
            self.seen.iterm_reset_off += 1;
        }
        if self.pid.rt.pid_stabilisation_enabled {
            self.seen.stab_on += 1;
        } else {
            self.seen.stab_off += 1;
        }
        if self.failsafe.is_monitoring() {
            self.seen.failsafe_monitoring += 1;
        }
        if self.prev_receiving && !self.signal.receiving {
            self.seen.signal_lost += 1;
        }
        if !self.prev_receiving && self.signal.receiving {
            self.seen.signal_recovered += 1;
        }
        self.prev_receiving = self.signal.receiving;
        if self.prev_launch == LaunchState::Active && self.arm.launch == LaunchState::Triggered {
            self.seen.launch_triggered += 1;
        }
        self.prev_launch = self.arm.launch;
        if self.process.is_airmode_active() {
            self.seen.airmode_active += 1;
        }
    }
}

#[test]
fn process_rx_matches_c() {
    let mut h = Harness::new();

    // Kanalbelegung: A E T R AUX1 AUX2 ...
    // AUX1 (Index 4) = ARM-Schalter, AUX3 (Index 6) = AIRMODE.
    let mut chans = IDLE;

    // Phase 1: 0-2 s — disarmed, idle.
    for _ in 0..500 {
        h.step(true, &chans, 0, false);
    }

    // Phase 2: 2-5 s — weiter disarmed, Failsafe-Überwachung startet bei 5 s.
    for _ in 0..750 {
        h.step(true, &chans, 0, false);
    }

    // Phase 3: 5-6 s — scharfschalten (ARM-Schalter an, Flag gesetzt).
    chans[4] = 2000; // AUX1 = ARM an
    for _ in 0..250 {
        h.step(true, &chans, ARM_BIT, true);
    }

    // Phase 4: 6-10 s — Gas hochfahren über die Airmode-Schwelle.
    for i in 0..1000 {
        // Gas von 1000 auf 2000 µs über die Phase verteilen (1 µs je Schritt).
        chans[2] = 1000 + i as u16;
        h.step(true, &chans, ARM_BIT, true);
    }

    // Phase 5: 10-12 s — Airmode einschalten.
    chans[6] = 2000; // AUX3 = AIRMODE an
    for _ in 0..500 {
        h.step(true, &chans, ARM_BIT | AIRMODE_BIT, true);
    }

    // Phase 6: 12-14 s — Signalverlust (keine Rahmen mehr).
    for _ in 0..500 {
        h.step(false, &chans, ARM_BIT | AIRMODE_BIT, true);
    }

    // Phase 7: 14-16 s — Signal kehrt zurück.
    for _ in 0..500 {
        h.step(true, &chans, ARM_BIT | AIRMODE_BIT, true);
    }

    // Phase 8: 16-18 s — Gas zurück, Airmode aus.
    chans[2] = 1000;
    chans[6] = 1000;
    for _ in 0..500 {
        h.step(true, &chans, ARM_BIT, true);
    }

    // Phase 9: 18-20 s — entschärfen.
    chans[4] = 1000; // AUX1 = ARM aus
    for _ in 0..500 {
        h.step(true, &chans, 0, false);
    }

    // Zweigabdeckung prüfen.
    let s = &h.seen;
    assert!(s.run_true > 0, "mindestens ein Paket verarbeitet: {:?}", s);
    assert!(s.armed > 0, "Scharfschalten vorkommt: {:?}", s);
    assert!(s.disarmed > 0, "Entschärft vorkommt: {:?}", s);
    assert!(
        s.throttle_raised_set > 0,
        "throttleRaised wurde gesetzt: {:?}",
        s
    );
    assert!(s.airmode_active > 0, "isAirmodeActive wurde aktiv: {:?}", s);
    assert!(s.iterm_reset_on > 0, "I-Reset ein vorkommt: {:?}", s);
    assert!(s.iterm_reset_off > 0, "I-Reset aus vorkommt: {:?}", s);
    assert!(s.stab_on > 0, "Stabilisierung ein vorkommt: {:?}", s);
    assert!(
        s.failsafe_monitoring > 0,
        "Failsafe-Überwachung aktiv: {:?}",
        s
    );
    assert!(s.signal_lost > 0, "Signalverlust vorkommt: {:?}", s);
    assert!(s.signal_recovered > 0, "Signalwiederkehr vorkommt: {:?}", s);
}

#[test]
fn new_starts_with_airmode_inactive() {
    // C: `static bool isAirmodeActive` in `processRx` ist BSS-null.
    assert!(!RxProcess::new().is_airmode_active());
}

#[test]
fn failsafe_monitoring_starts_after_power_on_delay() {
    // C: `if (currentTimeUs > FAILSAFE_POWER_ON_DELAY_US && !failsafeIsMonitoring())`
    // — strikt größer, und die Verzögerung ist 5 s.
    assert_eq!(FAILSAFE_POWER_ON_DELAY_US, 5_000_000);
    let mut h = Harness::new();
    // Vor der Grenze darf die Überwachung nicht starten (compare() prüft
    // jeden Schritt gegen C, monitoring inklusive).
    for &t in &[1_000_000u64, 2_000_000, 4_996_000, 5_000_000] {
        h.step_at(t, true, &IDLE, 0, false);
        assert!(!h.failsafe.is_monitoring(), "Rust: Start schon bei {t} us");
    }
    // Ein Mikrosekunde drüber startet sie.
    h.step_at(5_000_004, true, &IDLE, 0, false);
    assert!(h.failsafe.is_monitoring(), "Rust: kein Start nach 5 s");
}

#[test]
fn airmode_active_only_when_airmode_enabled() {
    // C: `if (isAirmodeEnabled() && !launchControlActive) isAirmodeActive = throttleRaised;`
    // Ohne FEATURE_AIRMODE und ohne AIRMODE-Schalter darf `isAirmodeActive`
    // der Gas-Verriegelung nicht folgen.
    let mut h = Harness::with_config(|cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature::AIRMODE;
        cfg.get_mut::<RxConfig>().airModeActivateThreshold = 50;
    });
    assert!(!h.sh.has_feature(feature::AIRMODE));
    let mut chans = IDLE;
    chans[4] = 2000; // ARM-Schalter an (Flags setzt der Test)
                     // Gas über die Airmode-Schwelle fahren: `throttleRaised` verriegelt.
    for i in 0..600u16 {
        chans[2] = 1000 + i;
        h.step(true, &chans, ARM_BIT, true);
    }
    assert!(h.sh.throttle_raised, "Gas-Verriegelung muss greifen");
    assert!(
        !h.process.is_airmode_active(),
        "Airmode aus: isAirmodeActive bleibt false"
    );
    // Gas zurück: ohne Airmode muss der I-Reset greifen (C: else-Zweig).
    chans[2] = 1000;
    for _ in 0..10 {
        h.step(true, &chans, ARM_BIT, true);
    }
    assert!(
        h.pid.rt.zero_throttle_iterm_reset,
        "I-Reset bei Gas unten ohne Airmode"
    );
}

#[test]
fn disarm_by_switch_only_in_3d() {
    // C: `if (featureIsEnabled(FEATURE_3D)) { if (!IS_RC_MODE_ACTIVE(BOXARM)) disarm(...); }`
    let mut h = Harness::with_config(|cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::F3D;
    });
    assert!(h.sh.has_feature(feature::F3D));
    let mut chans = IDLE;
    chans[4] = 2000; // ARM-Schalter an
                     // Schalter an: bleibt scharf (compare() prüft armingFlags je Schritt).
    for _ in 0..10 {
        h.step(true, &chans, ARM_BIT, true);
    }
    assert!(h.sh.armed(), "3D mit ARM-Schalter an: bleibt scharf");
    // Schalter aus: sofort entschärfen.
    chans[4] = 1000;
    h.step(true, &chans, 0, true);
    assert!(!h.sh.armed(), "3D ohne ARM-Schalter: entschärft");
    assert_eq!(h.sh.disarm_event, Some(DisarmReason::Switch));
    // Ohne 3D entschärft der ARM-Schalter in `processRx` nicht.
    let mut h2 = Harness::new();
    let chans2 = IDLE; // ARM-Schalter aus
    for _ in 0..10 {
        h2.step(true, &chans2, 0, true);
    }
    assert!(
        h2.sh.armed(),
        "ohne 3D: ARM-Schalter aus entschärft nicht in processRx"
    );
}

#[test]
fn rssi_channel_matches_c() {
    // Grenze `rssi_channel > 0` (Kanal 1) und Index `rssi_channel - 1`
    // (Kanal 5). compare() vergleicht `getRssi()` nach jedem Paket.
    for channel in [1u8, 5] {
        let mut h = Harness::with_config(|cfg| {
            cfg.get_mut::<RxConfig>().rssi_channel = channel;
        });
        assert_eq!(h.link.rssi_source, RssiSource::RxChannel, "Kanal {channel}");
        assert_eq!(h.fc.read::<u8>("rssiSource"), 2, "C-Quelle Kanal {channel}");
        let mut chans = IDLE;
        // Alle Kandidaten für einen falschen Index unterschiedlich belegen.
        chans[0] = 1700; // Roll (Index 0)
        chans[2] = 1000; // Gas (Index 2)
        chans[3] = 1200; // Yaw (Index 3)
        chans[4] = 1800; // AUX1 (Index 4)
        chans[5] = 1400; // AUX2 (Index 5)
        chans[6] = 1600; // AUX3 (Index 6)
        let mut non_zero = 0;
        for i in 0..200u32 {
            // RSSI-Kanal über den ganzen Bereich sweeping.
            let us = (1000 + (i * 7) % 1001) as u16;
            if channel == 1 {
                chans[0] = us;
            } else {
                chans[4] = us;
            }
            h.step(true, &chans, 0, false);
            if h.link.rssi(h.cfg.get::<RxConfig>()) != 0 {
                non_zero += 1;
            }
        }
        assert!(non_zero > 0, "RSSI-Kanal {channel} wurde gelesen");
    }
}

#[test]
fn launch_control_trigger_and_reset() {
    // C: Auslösen bei `launchControlActive && throttlePercent > launchControlThrottlePercent`
    // mit `pidResetIterm()`; Trigger-Reset im entschärften Zustand nur bei
    // `launchControlAllowTriggerReset && !IS_RC_MODE_ACTIVE(BOXLAUNCHCONTROL)`.
    for allow_reset in [0u8, 1] {
        let mut h = Harness::with_config(|cfg| {
            let idx = usize::from(cfg.get::<SystemConfig>().pidProfileIndex);
            let p = cfg.get_at_mut::<PidProfiles>(idx);
            p.launchControlThrottlePercent = 10;
            p.launchControlAllowTriggerReset = allow_reset;
        });
        let mut chans = IDLE;
        chans[4] = 2000; // ARM-Schalter an (Flags setzt der Test)

        // 1) Startkontrolle aktiv, Gas unter der Schwelle: nichts passiert,
        //    die I-Anteile bleiben stehen.
        h.set_launch(LaunchState::Active);
        h.set_iterm([11.0, 22.0, 33.0]);
        chans[2] = 1000; // 0 % < 10 %
        h.step(true, &chans, ARM_BIT | LAUNCH_BIT, true);
        assert_eq!(
            h.arm.launch,
            LaunchState::Active,
            "allow_reset={allow_reset}: noch aktiv"
        );
        assert_eq!(
            h.sh.pid[0].i.to_bits(),
            11.0f32.to_bits(),
            "allow_reset={allow_reset}: I-Anteil unverändert"
        );

        // 2) Gas über der Schwelle: auslösen und I-Anteile resetten
        //    (C: `pidResetIterm()`).
        chans[2] = 1500; // ~47 % > 10 %
        h.step(true, &chans, ARM_BIT | LAUNCH_BIT, true);
        assert_eq!(
            h.arm.launch,
            LaunchState::Triggered,
            "allow_reset={allow_reset}: ausgelöst"
        );
        assert_eq!(
            h.sh.pid[0].i.to_bits(),
            0.0f32.to_bits(),
            "allow_reset={allow_reset}: I-Anteil geresettet"
        );

        // 3) Entschärft mit ausgelöster Startkontrolle und Schalter aus:
        //    Reset nur bei `launchControlAllowTriggerReset != 0`.
        h.set_launch(LaunchState::Triggered);
        h.set_iterm([5.0, 6.0, 7.0]);
        chans[2] = 1000;
        h.step(true, &chans, 0, false);
        let want = if allow_reset != 0 {
            LaunchState::Disabled
        } else {
            LaunchState::Triggered
        };
        assert_eq!(
            h.arm.launch, want,
            "allow_reset={allow_reset}: Trigger-Reset"
        );
        assert_eq!(
            h.sh.pid[0].i.to_bits(),
            5.0f32.to_bits(),
            "allow_reset={allow_reset}: I-Anteil bleibt ohne Auslöser"
        );
    }
}

#[test]
fn clock_overflow_keeps_the_link() {
    // Nach 71,6 Minuten läuft `micros()` über, `millis()` nicht.
    let mut h = Harness::new();
    h.now_us = 0xFFFF_FFFF - 1_000_000;
    h.prev_us = h.now_us;
    let mut chans = IDLE;
    chans[2] = 1600;
    for _ in 0..500 {
        h.step(true, &chans, ARM_BIT | AIRMODE_BIT, true);
    }
    assert!(h.now_us > 0x1_0000_0000);
    assert!(h.failsafe.is_receiving() && !h.sh.failsafe_active);
}

#[test]
fn launch_control_keeps_airmode_and_drives_pid() {
    // C: `isAirmodeActive` bleibt stehen, solange die Startkontrolle aktiv ist; sie allein hält I-Anteile und
    // Regler an.
    let mut h = Harness::with_config(|cfg| {
        cfg.get_mut::<RxConfig>().airModeActivateThreshold = 20;
        let idx = usize::from(cfg.get::<SystemConfig>().pidProfileIndex);
        let p = cfg.get_at_mut::<PidProfiles>(idx);
        p.launchControlThrottlePercent = 60;
        p.pidAtMinThrottle = 0;
    });
    let boxes = ARM_BIT | AIRMODE_BIT | LAUNCH_BIT;
    h.set_launch(LaunchState::Active);
    h.step(true, &IDLE, boxes, true);
    assert!(h.pid.rt.pid_stabilisation_enabled && !h.pid.rt.zero_throttle_iterm_reset);
    let mut chans = IDLE;
    chans[2] = 1500;
    h.step(true, &chans, boxes, true);
    assert!(h.sh.throttle_raised && !h.process.is_airmode_active());
    chans[2] = 1000;
    h.set_launch(LaunchState::Disabled);
    h.step(true, &chans, ARM_BIT, false);
    h.step(true, &chans, ARM_BIT, true);
    assert!(!h.pid.rt.pid_stabilisation_enabled && h.pid.rt.zero_throttle_iterm_reset);
}

#[test]
fn rssi_from_the_adc() {
    let mut h = Harness::new();
    h.link.rssi_source = RssiSource::Adc;
    let mut ctx = RxCtx {
        sh: &mut h.sh,
        signal: &mut h.signal,
        channels: &mut h.channels,
        link: &mut h.link,
        failsafe: &mut h.failsafe,
        arm: &mut h.arm,
        pid: &mut h.pid,
        rate: &mut h.rate,
        rssi_adc: Some(4000),
    };
    for i in 1..200u32 {
        ctx.signal.processing_required = true;
        let now = h.now_us as u32 + i * 100_000;
        assert!(h
            .process
            .run(&mut ctx, &h.receiver, &h.cfg, now, now / 1000, now));
    }
    assert!(h.link.rssi(h.cfg.get::<RxConfig>()) > 900);
}
