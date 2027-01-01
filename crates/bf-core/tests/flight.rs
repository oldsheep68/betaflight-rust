// SPDX-License-Identifier: GPL-3.0-or-later
//! T-970: Der ganze Regelkreis am PC — Start, Scharfschalten über AUX1,
//! 2 s Gas, Entschärfen. Geprüft werden die Aufrufreihenfolge der Schritte
//! (Empfängeraufgabe mit ihren drei Zuständen, Scharfschalten wie C),
//! dass die Motoren nur scharf laufen und dass die Motorwerte plausibel
//! sind. Der Vergleich mit C über ganze Flüge ist T-980.
//!
//! Weitere Tests sichern die Verträge von `Flight::new` und den Schritten
//! gegen einzelne Fehler ab: Startwerte gegen das C-Original (`fc.boot`),
//! Feature-Maske, Anbieter- und RSSI-Wahl, Knüppel-Scharfschalten,
//! Signal-Timeout-Startwert, Drehzahlbegrenzer beim Boot, `disarmAt`,
//! „neue Daten" im Reglertakt und die Gier-Nullung in `subTaskRcCommand`.
//! Die Grenzfälle sichern die Verzweigungen in `flight.rs` selbst ab:
//! Regler-Initialisierung mit und ohne ACC, Startwert der Batteriespannung,
//! „neue Daten" vor dem ersten `updateRcCommands`, Abräumen der
//! Rahmen-Nachbearbeitung, Crashflip-Rücknahme auf beiden Pfaden
//! (`updateArmingStatus` im UPDATE-Schritt und in `tryArm` im MODES-Schritt)
//! mit und ohne Auto-Rearm, Gyro-Kalibrierung beim Scharfschalten und per
//! Knüppel, Dshot-Telemetrie-Befehle und die Beacon-Sperre an ihrer
//! Grenze (core.c:637). Die Grenztests sichern die Vergleichsoperatoren in
//! `flight.rs` selbst ab: Feature-Maske mit ANTI_GRAVITY/ESC_SENSOR,
//! Motorprotokoll-Sperre an der Grenze 8/9 (motor.c:156), Gier-Nullung genau
//! bei mincheck (core.c:1545, `<=`) und die Übergabe von `useDshotTelemetry`
//! an den Drehzahlbegrenzer (mixer.c:781).

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::{
    ArmingConfig, FailsafeConfig, FeatureConfig, MixerConfig, ModeActivationConditions,
    MotorConfig, PidProfiles, RxConfig, RxFailsafeChannelConfigs, SystemConfig,
};
use bf_config::pg::Config;
use bf_core::arm::{ArmEvent, BEEPER_ARMING, BEEPER_DISARMING};
use bf_core::failsafe::Phase;
use bf_core::flight::{Env, Flight, Order};
use bf_flight::imu_update::AccInput;
use bf_flight::shared::{
    arming, disable, feature, rc_us_to_norm, sensor, BoxId, ROLL, THROTTLE, YAW,
};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_rx::link::{LqSource, RssiSource};
use bf_rx::signal::RX_FAILSAFE_MODE_SET;

const STEP_US: u32 = 125; // Reglertakt 8 kHz
const FRAME_US: u32 = 4_000; // CRSF-Rahmen 250 Hz
const ATTITUDE_US: u32 = 10_000; // Lage 100 Hz
const FAILSAFE_US: u32 = 10_000; // Failsafe alle 10 ms

/// Treibt eine [`Flight`] wie der Scheduler (scheduler.c:575): Empfängerbytes,
/// Empfängeraufgabe, Lage, Failsafe, Reglertakt.
struct Rig {
    cfg: Config,
    flight: Flight,
    now_us: u32,
    orders: Vec<Order>,
    motors: [f32; 8],
}

impl Rig {
    fn new() -> Self {
        let cfg = test_config();
        let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        Self {
            cfg,
            flight,
            now_us: 0,
            orders: Vec::new(),
            motors: [0.0; 8],
        }
    }

    fn env(&self) -> Env {
        Env {
            now_us: self.now_us,
            now_ms: self.now_us / 1000,
            rssi_adc: None,
            gyro_calibrating: false,
            acc_calibrating: false,
            dshot_ready: true,
            configurator: false,
        }
    }

    /// Ein Zeitschrift weiter. Ohne Scharfschaltung muss jeder Motor exakt
    /// dem Disarm-Wert des Mixers entsprechen (C: `applyMixToMotors`,
    /// mixer.c:497).
    fn tick(&mut self, channels: &[u16; 16], gyro: [f32; 3]) {
        self.now_us += STEP_US;
        let env = self.env();
        if self.now_us.is_multiple_of(FRAME_US) {
            for b in crsf_rc_frame(channels) {
                self.flight.rx_byte(self.now_us, b);
            }
        }
        let mut emit = |o: Order| self.orders.push(o);
        while self.flight.rx_pending(&self.cfg, &env) {
            self.flight.rx_step(&self.cfg, &env, &mut emit);
        }
        if self.now_us.is_multiple_of(ATTITUDE_US) {
            self.flight.attitude_step(
                &env,
                gyro,
                &AccInput {
                    adc: [0.0, 0.0, 1.0],
                    magnitude: 1.0,
                    updated_once: true,
                },
            );
        }
        if self.now_us.is_multiple_of(FAILSAFE_US) {
            self.flight.failsafe_step(&self.cfg, &env);
        }
        self.motors = *self.flight.pid_step(&self.cfg, &env, gyro, &mut emit);
        if !self.flight.sh.armed() {
            assert_eq!(
                self.motors, self.flight.mixer.motor_disarmed,
                "Motorwerte ohne Scharfschaltung bei {}",
                self.now_us
            );
        } else {
            for m in self.motors {
                assert!(m.is_finite(), "Motorwert nicht endlich bei {}", self.now_us);
            }
        }
    }

    fn run_for(&mut self, us: u32, channels: &[u16; 16], gyro: [f32; 3]) {
        let end = self.now_us + us;
        while self.now_us < end {
            self.tick(channels, gyro);
        }
    }
}

/// Position des ersten Auftretens von `order` in `haystack`.
fn position(haystack: &[Order], order: &Order) -> Option<usize> {
    haystack.iter().position(|o| o == order)
}

/// Umgebung zu einer Zeit; `now_ms` ist hier wie im Rig aus `now_us`
/// abgeleitet (nur im Test, nie in der Firmware).
fn env_at(now_us: u32) -> Env {
    Env {
        now_us,
        now_ms: now_us / 1000,
        ..Env::default()
    }
}

/// Einen Rahmen einspielen und die Empfängeraufgabe abarbeiten
/// (CHECK, MODES, UPDATE), bis nichts mehr ansteht.
fn rahmen_ein(
    flight: &mut Flight,
    cfg: &Config,
    now_us: u32,
    ch: &[u16; 16],
    orders: &mut Vec<Order>,
) {
    let env = env_at(now_us);
    for b in crsf_rc_frame(ch) {
        flight.rx_byte(now_us, b);
    }
    let mut emit = |o: Order| orders.push(o);
    while flight.rx_pending(cfg, &env) {
        flight.rx_step(cfg, &env, &mut emit);
    }
}

#[test]
fn start_scharf_gas_entschaerfen() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let high = rig.flight.mixer.rt.ends.high;
    assert!(high > disarm, "Motor-Endpunkte unplausibel");

    // Phase A: 6 s am Boden. Zwischendurch kurz AUX1 an (t = 1 s): die
    // Boot-Sperre (5 s, init.c:1050) und der RX-Failsafe müssen das
    // Scharfschalten noch verhindern.
    let mut channels = IDLE;
    rig.run_for(1_000_000, &channels, [0.0; 3]);
    assert!(!rig.flight.sh.armed());
    channels[4] = 2000; // AUX1 = ARM an
    rig.run_for(200_000, &channels, [0.0; 3]);
    assert!(!rig.flight.sh.armed(), "Boot-Sperre wirkt nicht");
    assert!(
        rig.flight.sh.arming_disabled & disable::BOOT_GRACE_TIME != 0,
        "Boot-Sperre fehlt"
    );
    channels[4] = 1000; // AUX1 wieder aus
    rig.run_for(4_800_000, &channels, [0.0; 3]);
    // C: `failsafeStartMonitoring` nach 5 s (core.c:903)
    assert!(rig.flight.failsafe.is_monitoring());
    assert!(
        rig.flight.sh.arming_disabled & disable::BOOT_GRACE_TIME == 0,
        "Boot-Sperre nach 5 s nicht abgelaufen"
    );
    // Ruhwert: ohne Scharfschaltung steht jeder Motor auf dem Disarm-Wert.
    assert_eq!(rig.flight.mixer.motor_disarmed[0], disarm);
    assert!(!rig
        .orders
        .contains(&Order::Arm(ArmEvent::Beep(BEEPER_ARMING))));

    // Phase B: Scharfschalten über AUX1 (Schalter, keine Knüppel).
    let mut arm_ch = IDLE;
    arm_ch[4] = 2000;
    let orders_before = rig.orders.len();
    rig.run_for(300_000, &arm_ch, [0.0; 3]);
    assert!(rig.flight.sh.armed(), "nicht scharfgeschaltet");
    // Aufrufreihenfolge wie C `tryArm` (core.c:637): erst die Folgen des
    // Dshot-Starts, dann Drehzahlbegrenzer, Headfree-Bezug, Arm-Ton.
    let arm_orders = &rig.orders[orders_before..];
    let rpm = position(arm_orders, &Order::Arm(ArmEvent::ResetRpmLimiter));
    let headfree = position(arm_orders, &Order::Arm(ArmEvent::HeadfreeOffset));
    let beep = position(arm_orders, &Order::Arm(ArmEvent::Beep(BEEPER_ARMING)));
    assert!(
        matches!((rpm, headfree, beep), (Some(r), Some(h), Some(b)) if r < h && h < b),
        "Reihenfolge des Scharfschaltens falsch: {arm_orders:?}"
    );
    // Die Lageberechnung wurde von den Betriebsarten angefragt (core.c:1330).
    assert!(arm_orders
        .iter()
        .any(|o| matches!(o, Order::AttitudeRate { .. })));

    // Phase C: 2 s Gas mit leichter Gyro-Bewegung.
    let mut fly_ch = arm_ch;
    fly_ch[2] = 1800; // Gas
    let mut max_motor: f32 = disarm;
    let end = rig.now_us + 2_000_000;
    while rig.now_us < end {
        rig.tick(&fly_ch, [8.0, -4.0, 2.0]);
        assert!(rig.flight.sh.armed(), "unter Gas entschärft");
        for m in rig.motors {
            if m > max_motor {
                max_motor = m;
            }
        }
    }
    assert!(
        max_motor > disarm + 0.25 * (high - disarm),
        "Motoren reagieren nicht auf Gas: max {max_motor}, disarm {disarm}, high {high}"
    );

    // Phase D: Entschärfen über AUX1 (core.c:574, rc_controls.c:184).
    let mut disarm_ch = fly_ch;
    disarm_ch[4] = 1000; // AUX1 aus
    disarm_ch[2] = 1000; // Gas zurück
    let orders_before = rig.orders.len();
    rig.run_for(500_000, &disarm_ch, [0.0; 3]);
    assert!(!rig.flight.sh.armed(), "nicht entschärft");
    // C: `disarm()` setzt WAS_EVER_ARMED (core.c:586).
    assert!(
        rig.flight.sh.arming_flags & arming::WAS_EVER_ARMED != 0,
        "WAS_EVER_ARMED fehlt nach dem Entschärfen"
    );
    let disarm_orders = &rig.orders[orders_before..];
    assert!(
        disarm_orders.contains(&Order::Arm(ArmEvent::Beep(BEEPER_DISARMING))),
        "Entschärf-Ton fehlt: {disarm_orders:?}"
    );
    // Nach dem Entschärfen stehen die Motoren wieder auf dem Ruhwert
    // (jeder Takt in `tick` geprüft); hier noch explizit:
    assert_eq!(rig.motors, rig.flight.mixer.motor_disarmed);
    assert_eq!(rig.motors[0], disarm);
}

/// Die Empfängeraufgabe macht je Aufruf genau einen Schritt wie
/// `taskUpdateRxMain` (tasks.c:219): CHECK verarbeitet das Paket, MODES die
/// Betriebsarten, UPDATE die Steuerwerte.
#[test]
fn rx_schritt_genau_einer_je_aufruf() {
    let mut rig = Rig::new();
    rig.run_for(100_000, &IDLE, [0.0; 3]);

    // Ein Rahmen mit Gas 1600 und AUX1 an.
    let mut ch = IDLE;
    ch[2] = 1600;
    ch[4] = 2000;
    rig.now_us += STEP_US;
    let env = rig.env();
    for b in crsf_rc_frame(&ch) {
        rig.flight.rx_byte(rig.now_us, b);
    }
    let mut emit = |o: Order| rig.orders.push(o);
    assert!(rig.flight.rx_pending(&rig.cfg, &env));

    let rc_data_before = rig.flight.sh.rc_data;
    let boxes_before = rig.flight.sh.boxes;
    let rc_command_before = rig.flight.sh.rc_command;

    // 1. Schritt: CHECK — das Paket ist verarbeitet (rcData), aber weder
    // Betriebsarten noch Steuerwerte haben sich geändert.
    rig.flight.rx_step(&rig.cfg, &env, &mut emit);
    assert_ne!(
        rig.flight.sh.rc_data, rc_data_before,
        "CHECK verarbeitet das Paket nicht"
    );
    assert_eq!(
        rig.flight.sh.boxes, boxes_before,
        "MODES lief schon im CHECK-Schritt"
    );
    assert_eq!(
        rig.flight.sh.rc_command, rc_command_before,
        "UPDATE lief schon im CHECK-Schritt"
    );

    // 2. Schritt: MODES — die Betriebsarten stehen, die Steuerwerte noch nicht.
    rig.flight.rx_step(&rig.cfg, &env, &mut emit);
    assert!(
        rig.flight.sh.box_active(BoxId::Arm),
        "MODES setzt die Betriebsarten nicht"
    );
    assert_eq!(
        rig.flight.sh.rc_command, rc_command_before,
        "UPDATE lief schon im MODES-Schritt"
    );

    // 3. Schritt: UPDATE — die Steuerwerte sind gerechnet.
    rig.flight.rx_step(&rig.cfg, &env, &mut emit);
    assert_ne!(
        rig.flight.sh.rc_command, rc_command_before,
        "UPDATE rechnet die Steuerwerte nicht"
    );
    assert!(rig.flight.sh.rc_command[THROTTLE] > 0.0);

    // Danach ist wieder CHECK dran und nichts mehr anzustossen.
    assert!(!rig.flight.rx_pending(&rig.cfg, &env));
}

/// Panik, Fehler, Neustart: `emergency_stop` rechnet nichts, entschärft und
/// liefert sofort den Ruhewert (REQ-MOT-002).
#[test]
fn notstopp_liefert_sofort_ruhewert() {
    let mut rig = Rig::new();
    let disarm = rig.flight.mixer.rt.ends.disarm;
    let motor_count = rig.flight.mixer.rt.motor_count;

    // Scharf mit laufenden Motoren (Zustand direkt gesetzt, wie andere Tests
    // die Flags setzen).
    rig.flight.sh.arming_flags |= arming::ARMED;
    for m in rig.flight.mixer.motor.iter_mut().take(motor_count) {
        *m = disarm + 500.0;
    }
    let motors = *rig.flight.emergency_stop();
    assert!(!rig.flight.sh.armed(), "Notstopp entschärft nicht");
    for (i, m) in motors.iter().enumerate() {
        if i < motor_count {
            assert_eq!(*m, disarm, "Motor {i} nicht auf Ruhwert");
        }
    }

    // Auch ohne Scharfschaltung sofort der Ruhewert.
    let mut rig = Rig::new();
    let motors = *rig.flight.emergency_stop();
    assert_eq!(motors, [disarm; 8]);
}

/// `now_ms` kommt vom Aufrufer und wird nie aus `now_us` berechnet: kurz vor
/// dem Überlauf von `micros()` (71 Minuten) mit kleiner `millis()`-Uhr darf
/// kein Failsafe entstehen (sonst würde `failsafeCheckDataFailurePeriod`
/// den RX-Verlust melden).
#[test]
fn millis_kommt_vom_aufrufer() {
    let mut rig = Rig::new();
    let start_us = 0xFFFF_0000u32;
    rig.now_us = start_us;
    for n in 0..20u32 {
        rig.now_us = rig.now_us.wrapping_add(STEP_US);
        let env = Env {
            now_us: rig.now_us,
            now_ms: 100 + n,
            ..Env::default()
        };
        rig.flight.failsafe_step(&rig.cfg, &env);
    }
    assert!(!rig.flight.sh.failsafe_active);
    assert_eq!(rig.flight.failsafe.phase, Phase::Idle);
    assert_eq!(
        rig.flight.sh.arming_disabled & disable::RX_FAILSAFE,
        0,
        "RX-Failsafe durch aus micros() gerechnete millis()"
    );
}

/// Start wie `fc.boot`: `rcData` bitgleich mit dem C-Original (rx.c:354),
/// Boot-Sperre gesetzt (init.c:1050), Failsafe noch nicht überwacht,
/// Akkuwerte auf Null vor der ersten Messung.
#[test]
fn startwerte_wie_c_boot() {
    let cfg = test_config();
    let fc = bf_oracle_fc::Fc::new();
    fc.boot(&cfg);
    let c_rc_data: [f32; 18] = fc.read("rcData");

    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    for (i, (c, r)) in c_rc_data.iter().zip(flight.sh.rc_data.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "rcData[{i}] weicht vom C-Original ab (C {c}, Rust {r})"
        );
    }
    assert_eq!(
        flight.sh.sag_cell_voltage, 0,
        "Sag-Spannung vor der ersten Messung"
    );
    assert_eq!(
        flight.battery_voltage, 0,
        "Batteriespannung vor der ersten Messung (getBatteryVoltage, mixer_init.c)"
    );
    assert_eq!(flight.sh.low_voltage_cutoff, None);
    assert!(
        flight.sh.arming_disabled & disable::BOOT_GRACE_TIME != 0,
        "Boot-Sperre fehlt"
    );
    assert!(!flight.failsafe.is_monitoring());
}

/// Startwert des Gases (rx.c:358): mit `FEATURE_3D` auf `midrc`, sonst auf
/// `rx_min_usec` — in beiden Fällen bitgleich mit dem C-Original.
#[test]
fn startwert_gas_mit_und_ohne_3d() {
    // Ohne 3D (Standard-Konfiguration): Gas auf rx_min_usec.
    let cfg = test_config();
    let rx = cfg.get::<RxConfig>();
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.rx_min_usec)).to_bits()
    );
    assert_ne!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.midrc)).to_bits(),
        "Gas startete auf midrc statt rx_min_usec"
    );

    // Mit 3D: Gas auf midrc, Vergleich gegen das C-Original.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::F3D;
    let fc = bf_oracle_fc::Fc::new();
    fc.boot(&cfg);
    let c_rc_data: [f32; 18] = fc.read("rcData");
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    for (i, (c, r)) in c_rc_data.iter().zip(flight.sh.rc_data.iter()).enumerate() {
        assert_eq!(
            r.to_bits(),
            c.to_bits(),
            "rcData[{i}] mit 3D weicht vom C-Original ab (C {c}, Rust {r})"
        );
    }
    let rx = cfg.get::<RxConfig>();
    assert_eq!(
        flight.sh.rc_data[THROTTLE].to_bits(),
        rc_us_to_norm(f32::from(rx.midrc)).to_bits()
    );
}

/// `Flight::new` filtert die konfigurierten Features auf die im Port
/// eingebauten (`featuresSupportedByBuild`, feature.c:37): MOTOR_STOP bleibt
/// auch ohne F3D erhalten, RSSI_ADC auch ohne AIRMODE; nicht eingebaute
/// Features (GPS) fallen heraus. Das OSD ist eingebaut und bleibt.
#[test]
fn feature_maske_nur_eingebautes() {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures =
        feature::RX_SERIAL | feature::MOTOR_STOP | feature::GPS | feature::OSD;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert!(flight.sh.has_feature(feature::RX_SERIAL));
    assert!(
        flight.sh.has_feature(feature::MOTOR_STOP),
        "MOTOR_STOP ohne F3D verlorengegangen"
    );
    assert!(!flight.sh.has_feature(feature::F3D));
    assert!(
        !flight.sh.has_feature(feature::GPS),
        "GPS ist nicht eingebaut"
    );
    assert!(flight.sh.has_feature(feature::OSD), "OSD verlorengegangen");

    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = feature::RX_SERIAL | feature::RSSI_ADC;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert!(
        flight.sh.has_feature(feature::RSSI_ADC),
        "RSSI_ADC ohne AIRMODE verlorengegangen"
    );
    assert_eq!(flight.link.rssi_source, RssiSource::Adc);
}

/// Anbieter-Wahl wie `rxInit` (rx.c:321) und RSSI-Quellen wie rx.c:435-444:
/// CRSF am seriellen Provider meldet RSSI und Linkqualität aus dem Protokoll,
/// `RSSI_ADC` überschreibt bedingungslos, nur MSP hat keine Protokoll-Quelle.
#[test]
fn empfaengeranbieter_und_rssi_quelle() {
    // Standard: CRSF an UART1, kein RSSI_ADC, kein RSSI-Kanal.
    let cfg = test_config();
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::Crsf);
    assert_eq!(flight.link.lq_source, LqSource::Crsf);

    // RSSI_ADC gewinnt immer (rx.c:435).
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::RSSI_ADC;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::Adc);

    // Nur RX_MSP (kein RX_SERIAL): Provider MSP, keine Protokoll-Quelle.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = feature::RX_MSP;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.link.rssi_source, RssiSource::None);
    assert_eq!(flight.link.lq_source, LqSource::None);
}

/// `isUsingSticksToArm` (rc_controls.c): keine ARM-Bedingung **und**
/// `enableStickArming` ungleich 0.
#[test]
fn knueppel_scharfschalten_nur_ohne_arm_schalter() {
    for (arm_vorhanden, stick_arming, erwartet) in [
        (true, 1u8, false),  // ARM-Schalter vorhanden -> niemals Knüppel
        (false, 0u8, false), // enableStickArming aus
        (false, 1u8, true),  // genau 1 zählt
        (false, 2u8, true),  // jeder Wert ungleich 0 zählt
    ] {
        let mut cfg = test_config();
        if !arm_vorhanden {
            let m = cfg.get_at_mut::<ModeActivationConditions>(0);
            m.range_endStep = m.range_startStep; // Bereich unbrauchbar
        }
        cfg.get_mut::<SystemConfig>().enableStickArming = stick_arming;
        let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        assert_eq!(
            flight.sticks.using_sticks_to_arm, erwartet,
            "arm_vorhanden={arm_vorhanden} enableStickArming={stick_arming}"
        );
    }
}

/// Startwert von `validRxSignalTimeout` ist `millis() + 300` bei der
/// Konstruktion (rx.c:355), beim Boot also 300. Ein nie gültiger Kanal hält
/// bis jetzt_ms 299 den letzten Wert und fällt ab 300 auf den Rxfail-Wert
/// zurück (rx.c:748) — der eine Millisekunden-Unterschied trennt die
/// Startwerte 0 und 1.
#[test]
fn signal_timeout_startwert_300_ms() {
    let mut cfg = test_config();
    // Rxfail für Roll auf SET 750 µs, damit Halten und Rxfail unterscheidbar
    // sind (Startwert und AUTO-Rxfail wären beide midrc).
    cfg.get_at_mut::<RxFailsafeChannelConfigs>(0).mode = RX_FAILSAFE_MODE_SET;
    cfg.get_at_mut::<RxFailsafeChannelConfigs>(0).step = 0; // 750 + 25 * 0

    // Ein CHECK-Schritt zur gegebenen Zeit, ohne dass je ein Rahmen kam.
    let check_bei = |now_ms: u32| {
        let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        let env = Env {
            now_us: now_ms * 1000,
            now_ms,
            ..Env::default()
        };
        let mut orders: Vec<Order> = Vec::new();
        let mut emit = |o: Order| orders.push(o);
        assert!(flight.rx_pending(&cfg, &env));
        flight.rx_step(&cfg, &env, &mut emit);
        (flight.sh.rc_data[ROLL], flight.sh.failsafe_active)
    };

    let initial = rc_us_to_norm(1500.0); // midrc, Startwert von Roll
    let (wert299, fs299) = check_bei(299);
    assert_eq!(
        wert299.to_bits(),
        initial.to_bits(),
        "Kanal hielt bei 299 ms nicht den Startwert"
    );
    assert!(!fs299);

    let (wert300, fs300) = check_bei(300);
    assert_eq!(
        wert300.to_bits(),
        rc_us_to_norm(750.0).to_bits(),
        "Kanal fiel bei 300 ms nicht auf den Rxfail-Wert 750 µs zurück"
    );
    assert!(!fs300, "Failsafe ohne Failsafe-Takt aktiv");
}

/// `mixerResetRpmLimiter` beim Boot (mixer_init.c:407): die Batteriespannung
/// ist vor der ersten Messung 0, `motorEstimateMaxRpm(kv, 0)` ist 0 (motor.c:368),
/// die Division läuft über und `constrainf` begrenzt auf 1.
#[test]
fn drehzahlbegrenzer_bei_boot_spannung_null() {
    let mut cfg = test_config();
    // Kleiner Limitwert, damit eine Spannung von 1 V statt 0 sichtbar
    // abweicht (10 / 18,5 ≈ 0,54 statt 1).
    cfg.get_mut::<MixerConfig>().rpm_limit_value = 10;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(
        flight.mixer.rt.rpm_limiter_throttle_scale.to_bits(),
        1.0f32.to_bits(),
        "Drehzahlbegrenzer skaliert bei Boot-Spannung 0 nicht auf 1"
    );
    assert_eq!(
        flight.mixer.rt.rpm_limiter_initial_throttle_scale.to_bits(),
        1.0f32.to_bits()
    );
}

/// `processRxModes` verlängert `disarmAt` in jedem Lauf (core.c:1025). Der
/// Wert muss aus dem geliehenen Host in `ArmControl` zurückgeschrieben
/// werden, solange nicht im selben Lauf scharfgeschaltet wurde.
#[test]
fn disarm_at_aus_dem_modes_schritt() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(flight.arm.disarm_at_us, 0);

    let now = 100_000u32;
    let mut orders: Vec<Order> = Vec::new();
    rahmen_ein(&mut flight, &cfg, now, &IDLE, &mut orders);

    let delay_us = (f32::from(cfg.get::<ArmingConfig>().auto_disarm_delay) * 1e6f32) as u32;
    assert!(!flight.sh.armed(), "unerwartet scharfgeschaltet");
    assert_eq!(
        flight.arm.disarm_at_us,
        now.wrapping_add(delay_us),
        "disarmAt wurde aus dem MODES-Schritt nicht übernommen"
    );
}

/// `updateRcCommands` merkt „neue Daten" für den nächsten Reglertakt
/// (rc.c:635): erst dann rechnet `processRcCommand` Sollraten, Ausschlag und
/// Vorsteuerung aus den Steuerwerten; ohne neues Paket bleiben sie stehen.
#[test]
fn reglertakt_rechnet_erst_mit_neuen_daten() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    let now = 4_000u32;
    let mut ch = IDLE;
    ch[0] = 1800; // Roll
    let mut orders: Vec<Order> = Vec::new();
    rahmen_ein(&mut flight, &cfg, now, &ch, &mut orders);

    // Erster Reglertakt nach UPDATE: die neuen Daten sind dran.
    let env = env_at(now);
    let mut emit = |o: Order| orders.push(o);
    flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
    assert!(
        flight.rc.raw_setpoint[ROLL] != 0.0,
        "Sollrate wurde im Takt nach UPDATE nicht gerechnet"
    );
    assert!(flight.rc.rc_deflection[ROLL] != 0.0);
    let ff = flight.rc.feedforward_raw;
    let rs = flight.rc.raw_setpoint;

    // Ohne neues Paket bleiben Sollraten und Vorsteuerung bitgleich stehen.
    for _ in 0..8 {
        flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
    }
    for axis in 0..3 {
        assert_eq!(
            flight.rc.feedforward_raw[axis].to_bits(),
            ff[axis].to_bits(),
            "Vorsteuerung Achse {axis} veränderte sich ohne neues Paket"
        );
        assert_eq!(
            flight.rc.raw_setpoint[axis].to_bits(),
            rs[axis].to_bits(),
            "Sollrate Achse {axis} veränderte sich ohne neues Paket"
        );
    }
}

/// `subTaskRcCommand` (core.c:1537): bei Knüppel-Scharfschalten und Gas an
/// der Untergrenze wird die Gier vor `processRcCommand` genullt, damit die
/// Motoren beim Scharfschalten nicht anlaufen — außer bei Fläche und
/// Nurflügel. Mit Schalter-Scharfschalten oder Gas darüber bleibt die
/// Gier-Sollrate stehen.
#[test]
fn gier_reset_nur_bei_knueppel_scharfschalten_und_gas_unten() {
    // Knüppel-Scharfschalten vorbereiten: ARM-Bedingung unbrauchbar.
    let sticks_cfg = |gas_hoch: bool| {
        let mut cfg = test_config();
        let m = cfg.get_at_mut::<ModeActivationConditions>(0);
        m.range_endStep = m.range_startStep;
        cfg.get_mut::<SystemConfig>().enableStickArming = 1;
        (cfg, gas_hoch)
    };

    // Fall 1: Knüppel, Gas unten, Gier rechts, Quad -> Gier wird genullt.
    let (cfg, _) = sticks_cfg(false);
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert!(flight.sticks.using_sticks_to_arm);
    let now = 4_000u32;
    let mut ch = IDLE;
    ch[3] = 2000; // Gier (R) rechts
    let mut orders: Vec<Order> = Vec::new();
    rahmen_ein(&mut flight, &cfg, now, &ch, &mut orders);
    assert!(
        flight.sh.rc_command[YAW] != 0.0,
        "Gier-Steuerwert fehlt vor dem Reglertakt"
    );
    let env = env_at(now);
    let mut emit = |o: Order| orders.push(o);
    flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
    assert!(!flight.sh.armed(), "unerwartet scharfgeschaltet");
    assert_eq!(
        flight.rc.raw_setpoint[YAW].to_bits(),
        0.0f32.to_bits(),
        "Gier wurde bei Knüppel-Scharfschalten und Gas unten nicht genullt"
    );

    // Fall 2: Knüppel, aber Gas über mincheck -> kein Reset.
    let (cfg, _) = sticks_cfg(true);
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    let mut ch = IDLE;
    ch[2] = 1800; // Gas hoch
    ch[3] = 2000;
    let mut orders: Vec<Order> = Vec::new();
    rahmen_ein(&mut flight, &cfg, now, &ch, &mut orders);
    let env = env_at(now);
    let mut emit = |o: Order| orders.push(o);
    flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
    assert!(
        flight.rc.raw_setpoint[YAW].abs() > 100.0,
        "Gier wurde bei Gas über mincheck zu Unrecht genullt: {:?}",
        flight.rc.raw_setpoint
    );

    // Fall 3: Schalter-Scharfschalten (Standard), Gas unten, Gier rechts
    // -> kein Reset, die Gier-Sollrate bleibt stehen.
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert!(!flight.sticks.using_sticks_to_arm);
    let mut ch = IDLE;
    ch[3] = 2000;
    let mut orders: Vec<Order> = Vec::new();
    rahmen_ein(&mut flight, &cfg, now, &ch, &mut orders);
    let env = env_at(now);
    let mut emit = |o: Order| orders.push(o);
    flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
    assert!(
        flight.rc.raw_setpoint[YAW].abs() > 100.0,
        "Gier wurde bei Schalter-Scharfschalten zu Unrecht genullt: {:?}",
        flight.rc.raw_setpoint
    );
}

/// Spelot einen CRSF-Rahmen zu `now_us` ein (nur das Einspielen, ohne Aufgabe).
fn rahmen(flight: &mut Flight, now_us: u32, ch: &[u16; 16]) {
    for b in crsf_rc_frame(ch) {
        flight.rx_byte(now_us, b);
    }
}

/// Ein Schritt der Empfängeraufgabe zu einem eigenen Zeitpunkt, wie der
/// Scheduler die Aufgabe aufruft: vor dem Schritt läuft der Rahmen-Check
/// (`rx_pending`). `dshot_ready` ist gesetzt wie im `Rig`, `now_ms` folgt
/// hier wie in `env_at` aus `now_us` (nur im Test). Liefert `false`, wenn
/// nichts anstand.
fn schritt(flight: &mut Flight, cfg: &Config, orders: &mut Vec<Order>, now_us: u32) -> bool {
    let env = Env {
        now_us,
        now_ms: now_us / 1000,
        dshot_ready: true,
        ..Env::default()
    };
    if !flight.rx_pending(cfg, &env) {
        return false;
    }
    let mut emit = |o: Order| orders.push(o);
    flight.rx_step(cfg, &env, &mut emit);
    true
}

/// `pidInitConfig` (pid_init.c:404): den Startwinkel-Grenzwert der
/// Startkontrolle übernimmt der Regler nur mit ACC-Sensor, sonst bleibt
/// er auf 0. `Flight::new` reicht `sensors & sensor::ACC != 0` durch.
#[test]
fn regler_init_mit_und_ohne_beschleunigung() {
    let mut cfg = test_config();
    cfg.get_at_mut::<PidProfiles>(0).launchControlAngleLimit = 30;

    let mit_acc = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert_eq!(
        mit_acc.pid.rt.launch_control_angle_limit, 30,
        "Grenzwert mit ACC nicht aus dem Profil übernommen"
    );

    let ohne_acc = Flight::new(&cfg, 0, STEP_US, sensor::GYRO);
    assert_eq!(
        ohne_acc.pid.rt.launch_control_angle_limit, 0,
        "Grenzwert ohne ACC nicht auf 0"
    );
}

/// „Neue Daten" (`new_rc_data`) starten auf `false`: vor dem ersten
/// `updateRcCommands` hat es keine gegeben. Der Reglertakt darf dann nicht
/// aus `rcCommand` rechnen — in C ändert sich `rcCommand` nur in
/// `updateRcCommands` (rc.c:706), darum ist das dort egal.
#[test]
fn reglertakt_vor_erstem_update_rechnet_nicht() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // rcCommand direkt setzen, wie es nach einem updateRcCommands stünde.
    flight.sh.rc_command = [0.5, -0.25, 0.75, 0.25];

    let mut orders: Vec<Order> = Vec::new();
    let mut emit = |o: Order| orders.push(o);
    flight.pid_step(&cfg, &env_at(STEP_US), [0.0; 3], &mut emit);

    assert_eq!(
        flight.rc.raw_setpoint, [0.0; 3],
        "Sollrate ohne neue Daten gerechnet"
    );
    assert_eq!(
        flight.rc.rc_deflection, [0.0; 3],
        "Ausschlag ohne neue Daten gerechnet"
    );
    assert_eq!(
        flight.sh.rc_deflection_abs, [0.0; 3],
        "Ausschlag-Betrag ohne neue Daten gerechnet"
    );
}

/// Der CHECK-Schritt räumt eine anstehende Rahmen-Nachbearbeitung ab
/// (`aux_required`, rx.c:836: SRXL2/GHST-Antwort über `rcProcessFrameFn`).
/// Bleibt das Flag stehen, läuft die Empfängeraufgabe endlos.
#[test]
fn rahmen_nachbearbeitung_wird_abgeraeumt() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // Von einem Protokoll mit Nachbearbeitung gemeldet (status::PROCESSING_REQUIRED).
    flight.signal.aux_required = true;

    let env = Env {
        now_us: 0,
        now_ms: 0,
        dshot_ready: true,
        ..Env::default()
    };
    assert!(flight.rx_pending(&cfg, &env));
    let mut orders: Vec<Order> = Vec::new();
    let mut emit = |o: Order| orders.push(o);
    flight.rx_step(&cfg, &env, &mut emit);

    assert!(
        !flight.signal.aux_required,
        "aux_required wurde im CHECK-Schritt nicht abgeräumt"
    );
    assert!(
        !flight.rx_pending(&cfg, &env),
        "Empfängeraufgabe bleibt nach dem Abräumen stehen"
    );
}

/// Crashflip-Rücknahme mit Auto-Rearm (`crashflip_auto_rearm != 0`,
/// core.c:381): im UPDATE-Schritt läuft `updateArmingStatus`; sie stellt
/// nur die Drehrichtung zurück (`setMotorSpinDirection(NORMAL)`) und
/// entschärft nicht.
#[test]
fn crashflip_auto_rearm_stellt_nur_drehrichtung_zurueck() {
    let mut cfg = test_config();
    cfg.get_mut::<MixerConfig>().crashflip_auto_rearm = 1;
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    // Zustand wie nach dem Scharfschalten mit aktivem Crashflip;
    // der Crashflip-Schalter (AUX5) ist aus.
    flight.sh.arming_flags |= arming::ARMED;
    flight.sh.crash_flip = true;

    let mut orders: Vec<Order> = Vec::new();
    rahmen(&mut flight, 100_000, &IDLE);
    assert!(schritt(&mut flight, &cfg, &mut orders, 100_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, &mut orders, 130_000)); // MODES
    assert!(schritt(&mut flight, &cfg, &mut orders, 160_000)); // UPDATE

    assert!(flight.sh.armed(), "Auto-Rearm darf nicht entschärfen");
    assert!(!flight.sh.crash_flip, "Crashflip bleibt aktiv");
    assert!(
        orders.contains(&Order::Arm(ArmEvent::SpinDirection { reversed: false })),
        "Drehrichtung wurde nicht zurückgestellt"
    );
    assert!(
        !orders.contains(&Order::Arm(ArmEvent::SpinDirection { reversed: true })),
        "Drehrichtung wurde umgekehrt statt zurückgestellt"
    );
    assert!(
        !orders.contains(&Order::Arm(ArmEvent::Beep(BEEPER_DISARMING))),
        "Auto-Rearm hat entschärft"
    );
}

/// Crashflip-Rücknahme von Hand (`crashflip_auto_rearm = 0`, core.c:381):
/// `updateArmingStatus` im UPDATE-Schritt entschärft, sperrt über
/// `ARMING_DISABLED_CRASHFLIP` und meldet `clear_user_disarm` — der
/// Disarmwunsch aus dem MODES-Schritt muss gelöscht werden.
#[test]
fn crashflip_handbetrieb_entschaerft_und_loescht_disarmwunsch() {
    let cfg = test_config(); // crashflip_auto_rearm = 0
    assert_eq!(cfg.get::<MixerConfig>().crashflip_auto_rearm, 0);
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    flight.sh.arming_flags |= arming::ARMED;
    flight.sh.crash_flip = true;

    let mut orders: Vec<Order> = Vec::new();
    rahmen(&mut flight, 100_000, &IDLE);
    assert!(schritt(&mut flight, &cfg, &mut orders, 100_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, &mut orders, 130_000)); // MODES: ARM aus merkt Disarmwunsch
    assert!(flight.sticks.disarm_requested);
    assert!(schritt(&mut flight, &cfg, &mut orders, 160_000)); // UPDATE

    assert!(!flight.sh.armed(), "Handbetrieb hat nicht entschärft");
    assert!(
        flight.sh.arming_disabled & disable::CRASHFLIP != 0,
        "ARMING_DISABLED_CRASHFLIP fehlt"
    );
    assert!(
        !flight.sticks.disarm_requested,
        "clear_user_disarm wurde nicht angewendet"
    );
    assert!(
        orders.contains(&Order::Arm(ArmEvent::Beep(BEEPER_DISARMING))),
        "Entschärf-Ton fehlt"
    );
}

/// Derselbe Handbetrieb, aber über `tryArm` im MODES-Schritt (core.c:637:
/// `tryArm` ruft zuerst `updateArmingStatus`): der ARM-Schalter ist an,
/// `clear_user_disarm` kommt über den geliehenen Host zurück und muss im
/// MODES-Schritt angewendet werden.
#[test]
fn crashflip_handbetrieb_im_modes_schritt() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    flight.sh.arming_flags |= arming::ARMED;

    let mut orders: Vec<Order> = Vec::new();
    let mut ch = IDLE;
    ch[4] = 2000; // AUX1 = ARM an
                  // Erster Rahmen: die ARM-Box wird im MODES-Schritt aktiv und merkt
                  // dabei den Disarmwunsch (Schalter war vorher aus).
    rahmen(&mut flight, 100_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 100_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, &mut orders, 130_000)); // MODES
    assert!(schritt(&mut flight, &cfg, &mut orders, 160_000)); // UPDATE
    assert!(flight.sh.box_active(BoxId::Arm));
    assert!(flight.sticks.disarm_requested);

    // Crashflip jetzt aktiv, Schalter (AUX5) weiter aus; ARM bleibt an.
    flight.sh.crash_flip = true;
    rahmen(&mut flight, 200_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 200_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, &mut orders, 230_000)); // MODES: tryArm
    assert!(schritt(&mut flight, &cfg, &mut orders, 260_000)); // UPDATE

    assert!(!flight.sh.armed(), "Handbetrieb hat nicht entschärft");
    assert!(
        !flight.sticks.disarm_requested,
        "clear_user_disarm wurde im MODES-Schritt nicht angewendet"
    );
    assert!(
        orders.contains(&Order::Arm(ArmEvent::Beep(BEEPER_DISARMING))),
        "Entschärf-Ton fehlt"
    );
}

/// `tryArm` (core.c:639) meldet `gyroStartCalibration(true)` vor der
/// Statusprüfung — nur wenn `gyro_cal_on_first_arm` konfiguriert ist.
#[test]
fn gyrokalibrierung_beim_scharfschalten_nur_wenn_konfiguriert() {
    // Zwei Rahmen mit ARM an: der erste aktiviert die ARM-Box, der
    // zweite ruft `tryArm` im MODES-Schritt.
    let drive = |cfg: &Config| -> Vec<Order> {
        let mut flight = Flight::new(cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        let mut orders: Vec<Order> = Vec::new();
        let mut ch = IDLE;
        ch[4] = 2000;
        for t in [100_000u32, 200_000] {
            rahmen(&mut flight, t, &ch);
            assert!(schritt(&mut flight, cfg, &mut orders, t));
            assert!(schritt(&mut flight, cfg, &mut orders, t + 30_000));
            assert!(schritt(&mut flight, cfg, &mut orders, t + 60_000));
        }
        orders
    };

    // Standard: gyro_cal_on_first_arm = 0 -> kein Kalibrierungsauftrag.
    let cfg = test_config();
    assert_eq!(cfg.get::<ArmingConfig>().gyro_cal_on_first_arm, 0);
    let orders = drive(&cfg);
    assert!(
        !orders
            .iter()
            .any(|o| matches!(o, Order::GyroCalibration { .. })),
        "Unerwarteter Kalibrierungsauftrag"
    );

    // Konfiguriert: Auftrag mit first_arm = true (core.c:639).
    let mut cfg = test_config();
    cfg.get_mut::<ArmingConfig>().gyro_cal_on_first_arm = 1;
    let orders = drive(&cfg);
    assert!(
        orders.contains(&Order::GyroCalibration { first_arm: true }),
        "Kalibrierungsauftrag beim Scharfschalten fehlt"
    );
    assert!(
        !orders.contains(&Order::GyroCalibration { first_arm: false }),
        "Kalibrierungsauftrag mit falschem first_arm"
    );
}

/// Knüppelkombination STICK_GYRO_CAL (rc_controls.c): Gas unten, Gier
/// links, Nick vorn, Roll mittig — der Auftrag ist `gyroStartCalibration(false)`,
/// nicht das Kalibrieren beim ersten Scharfschalten.
#[test]
fn gyrokalibrierung_per_kneuipel_ist_nicht_first_arm() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    let mut orders: Vec<Order> = Vec::new();
    let mut ch = IDLE;
    ch[1] = 1000; // Nick vorn (unter mincheck)
    ch[3] = 1000; // Gier links
                  // Gas (ch[2]) und Roll (ch[0]) stehen in IDLE schon richtig.
                  // Die Kombination muss über die MODES-Schritte hinweg stehen bleiben,
                  // damit rcDelayMs über STICK_DELAY_MS wächst.
    let mut t = 100_000u32;
    for _ in 0..4 {
        rahmen(&mut flight, t, &ch);
        assert!(schritt(&mut flight, &cfg, &mut orders, t)); // CHECK
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 30_000)); // MODES
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 60_000)); // UPDATE
        t += 90_000;
    }

    assert!(
        orders.contains(&Order::GyroCalibration { first_arm: false }),
        "Kalibrierungsauftrag der Knüppelkombination fehlt"
    );
    assert!(
        !orders.contains(&Order::GyroCalibration { first_arm: true }),
        "Knüppel-Kalibrierung als first_arm gemeldet"
    );
}

/// `tryArm` mit Dshot und aktivierter Telemetrie (core.c:637): vor dem
/// Scharfschalten räumt `dshotCleanTelemetryData()` auf und bei EDT
/// folgt `DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE` — in C-Reihenfolge vor
/// dem Arm-Ton.
#[test]
fn dshot_telemetrie_befehle_beim_scharfschalten() {
    let mut cfg = test_config();
    {
        let motor = cfg.get_mut::<MotorConfig>();
        motor.dev_useDshotTelemetry = 1;
        motor.dev_useDshotEdt = 1;
    }
    // Ohne ACC-Sensor ist isUpright() immer true (imu.c), die Lage-
    // berechnung braucht nicht angestoßen zu werden.
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO);
    assert!(!flight.sh.has_feature(feature::ESC_SENSOR));

    let mut orders: Vec<Order> = Vec::new();
    let mut ch = IDLE;
    // Einschaltphase: Boot-Sperre (5 s) ablaufen lassen und Empfang
    // aufbauen, damit die ARM-Box nicht über NOT_DISARMED sperrt.
    let mut t = 100_000u32;
    while t < 5_200_000 {
        rahmen(&mut flight, t, &ch);
        assert!(schritt(&mut flight, &cfg, &mut orders, t));
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 30_000));
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 60_000));
        t += 100_000;
    }
    assert_eq!(
        flight.sh.arming_disabled & disable::BOOT_GRACE_TIME,
        0,
        "Boot-Sperre nach 5 s nicht abgelaufen"
    );

    // Scharfschalten über AUX1: der erste Rahmen aktiviert die ARM-Box,
    // frühestens der zweite ruft tryArm.
    ch[4] = 2000;
    for _ in 0..4 {
        rahmen(&mut flight, t, &ch);
        assert!(schritt(&mut flight, &cfg, &mut orders, t));
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 30_000));
        assert!(schritt(&mut flight, &cfg, &mut orders, t + 60_000));
        t += 100_000;
        if flight.sh.armed() {
            break;
        }
    }
    assert!(flight.sh.armed(), "nicht scharfgeschaltet");

    let clean = position(&orders, &Order::Arm(ArmEvent::CleanTelemetry));
    let edt = position(&orders, &Order::Arm(ArmEvent::EnableEdt));
    let beep = position(&orders, &Order::Arm(ArmEvent::Beep(BEEPER_ARMING)));
    assert!(
        matches!((clean, edt, beep), (Some(c), Some(e), Some(b)) if c < e && e < b),
        "Dshot-Telemetrie-Befehle fehlen oder stehen in falscher Reihenfolge"
    );
}

/// Die Beacon-Sperre in `tryArm` (core.c: `cmpTimeUs(currentTimeUs,
/// getLastDshotBeaconCommandTimeUs()) < DSHOT_BEACON_GUARD_DELAY_US`)
/// blockiert das Scharfschalten für 1,2 s nach dem letzten Beacon-Befehl.
/// Ohne gesendeten Befehl ist das C-`static` 0; die Sperre endet genau
/// bei 1_200_000 µs (Grenze exklusiv).
#[test]
fn beacon_sperre_endet_genau_bei_1_2_s() {
    let mut cfg = test_config();
    cfg.get_mut::<SystemConfig>().powerOnArmingGraceTime = 0;
    // Kurze Recovery-Zeit, damit die RX_FAILSAFE-Sperre aus dem ersten
    // gültigen Rahmen (failsafeOnValidDataReceived) schon vor dem
    // Einschalten von AUX1 abgebaut ist: Sonst rastet ARM_SWITCH ein
    // (core.c: "arming disabled and the ARM switch is on") und blockiert
    // das Scharfschalten unabhängig von der Beacon-Sperre.
    cfg.get_mut::<FailsafeConfig>().failsafe_recovery_delay = 0;
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO);
    let mut orders: Vec<Order> = Vec::new();
    let mut ch = IDLE;

    // Empfang aufbauen (hadRx) und Boot-Sperre abbauen (grace = 0).
    rahmen(&mut flight, 100_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 100_000));
    assert!(schritt(&mut flight, &cfg, &mut orders, 130_000));
    assert!(schritt(&mut flight, &cfg, &mut orders, 160_000));
    // ARM-Box aktivieren (AUX1 an), nachdem die RX_FAILSAFE-Sperre bei
    // now_ms > 200 abgebaut ist; tryArm läuft frühestens im nächsten
    // MODES-Schritt.
    ch[4] = 2000;
    rahmen(&mut flight, 400_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 400_000));
    assert!(schritt(&mut flight, &cfg, &mut orders, 430_000));
    assert!(schritt(&mut flight, &cfg, &mut orders, 460_000));
    assert!(flight.sh.box_active(BoxId::Arm));
    assert_eq!(
        flight.sh.arming_disabled, 0,
        "Sperren stehen noch vor dem Scharfschalten"
    );

    // Kurz vor der Grenze: die Sperre blockiert noch.
    rahmen(&mut flight, 1_196_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 1_196_000));
    assert!(schritt(&mut flight, &cfg, &mut orders, 1_199_999)); // MODES: tryArm
    assert!(
        !flight.sh.armed(),
        "Beacon-Sperre wirkte bei 1_199_999 µs nicht"
    );
    assert!(schritt(&mut flight, &cfg, &mut orders, 1_200_000)); // UPDATE

    // Genau an der Grenze (1_200_000 µs) ist sie abgelaufen.
    rahmen(&mut flight, 1_200_000, &ch);
    assert!(schritt(&mut flight, &cfg, &mut orders, 1_200_000)); // CHECK
    assert!(schritt(&mut flight, &cfg, &mut orders, 1_200_000)); // MODES: tryArm
    assert!(
        flight.sh.armed(),
        "Beacon-Sperre wirkte bei genau 1_200_000 µs noch"
    );
}

/// CRSF-Rahmen mit Adresse, Typ und Nutzdaten; CRC über Typ und Nutzdaten
/// wie `crsfFrameCRC` (crsf.c).
fn crsf_frame(address: u8, frame_type: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![address, (payload.len() + 2) as u8, frame_type];
    frame.extend_from_slice(payload);
    let crc = crc8_dvb_s2_update(0, &frame[2..]);
    frame.push(crc);
    frame
}

/// CRSF-Linkstatistik (`handleCrsfLinkStatisticsFrame`, crsf.c:230, aus
/// `crsfDataReceive` crsf.c:464): C übernimmt RSSI und Linkqualität, sobald
/// der Statistikrahmen komplett ist — unabhängig davon, ob gleichzeitig ein
/// RC-Rahmen fertig wird. Auch der Timeout in `crsfCheckRssi` (crsf.c:313)
/// wirkt bei jedem `rxFrameCheck`. `rx_pending` muss den Decoder-Bericht
/// darum bei jedem Rahmen-Check anwenden, nicht nur bei einem neuen
/// RC-Rahmen; sonst gehen die Werte verloren.
#[test]
fn crsf_linkstatistik_und_timeout_ohne_rc_rahmen() {
    let cfg = test_config();
    // Statistikrahmen 0x14 an die FC-Adresse: RSSI 40/55 dBm, LQ 80 %.
    let payload = [40u8, 55, 80, (-12i8) as u8, 1, 2, 5, 60, 70, (-8i8) as u8];
    let frame = crsf_frame(0xC8, 0x14, &payload);

    // C-Seite: der Statistikrahmen wirkt sofort im Empfangsinterrupt.
    let fc = bf_oracle_fc::Fc::new();
    fc.boot(&cfg);
    fc.set_time(10_000);
    assert!(
        fc.serial_rx(0, &frame),
        "C nimmt den Statistikrahmen nicht an"
    );
    let c_lq = fc.read::<u16>("linkQuality");
    let c_rssi_raw = fc.read::<u16>("rssiRaw");
    assert_eq!(c_lq, 80, "C hat die Linkqualität nicht übernommen");
    assert_ne!(c_rssi_raw, 0, "C hat den RSSI nicht übernommen");

    // Rust-Seite: gleiche Bytes, ein Rahmen-Check ohne RC-Rahmen.
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    for &b in frame.iter() {
        flight.rx_byte(10_000, b);
    }
    let _ = flight.rx_pending(&cfg, &env_at(10_000));
    assert_eq!(
        flight.link.link_quality(),
        c_lq,
        "Linkqualität aus der Linkstatistik ohne RC-Rahmen verloren"
    );
    assert_eq!(
        flight.link.rssi_raw(),
        c_rssi_raw,
        "RSSI aus der Linkstatistik ohne RC-Rahmen verloren"
    );

    // Timeout (crsf.c:313): nach 250 ms ohne Statistik setzt C RSSI und
    // Linkqualität bei jedem rxFrameCheck auf 0 — auch ohne RC-Rahmen.
    let later = 10_000u32 + 300_000;
    fc.set_time(u64::from(later));
    // SAFETY: Signatur aus rx.c.
    let check = unsafe { fc.func::<extern "C" fn(u32, i32)>("rxFrameCheck") };
    check(later, 125);
    assert_eq!(fc.read::<u16>("linkQuality"), 0, "C-Timeout wirkt nicht");
    assert_eq!(fc.read::<u16>("rssiRaw"), 0, "C-Timeout wirkt nicht");

    let _ = flight.rx_pending(&cfg, &env_at(later));
    assert_eq!(
        flight.link.link_quality(),
        0,
        "Timeout-Nullung der Linkqualität ohne RC-Rahmen verloren"
    );
    assert_eq!(
        flight.link.rssi_raw(),
        0,
        "Timeout-Nullung des RSSI ohne RC-Rahmen verloren"
    );
}

/// C-FIX(F-123) an der Lageberechnung: ein nicht endlicher Gyrowert darf
/// nicht in den Filterzustand von `imuCalculateEstimatedAttitude` laufen,
/// sonst vergiftet er Quaternionen und `cos_tilt`. Ohne die Sperre in
/// `attitude_step` scheitert dieser Test.
#[test]
fn lage_bleibt_bei_unendlichem_gyro_endlich() {
    let cfg = test_config();
    let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    let acc = AccInput {
        adc: [0.0, 0.0, 1.0],
        magnitude: 1.0,
        updated_once: true,
    };

    // Gültige Schritte, damit die Lage etabliert ist.
    let mut now = 0u32;
    for _ in 0..10 {
        now += ATTITUDE_US;
        flight.attitude_step(&env_at(now), [1.0, -2.0, 0.5], &acc);
    }
    assert!(flight.attitude.imu.established, "Lage nicht etabliert");
    let cos_vorher = flight.attitude.imu.cos_tilt();
    let q_vorher = flight.attitude.imu.q;
    assert!(
        cos_vorher.is_finite(),
        "cos_tilt vor dem Test nicht endlich"
    );

    // NaN und Unendlich im Gyro: Lage und cos_tilt bleiben unverändert endlich.
    for gyro in [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ] {
        now += ATTITUDE_US;
        flight.attitude_step(&env_at(now), gyro, &acc);
        assert!(
            flight.attitude.imu.cos_tilt().is_finite(),
            "cos_tilt nicht endlich bei {gyro:?}"
        );
        assert_eq!(
            flight.attitude.imu.cos_tilt().to_bits(),
            cos_vorher.to_bits(),
            "cos_tilt veränderte sich bei {gyro:?}"
        );
        assert_eq!(
            flight.attitude.imu.q, q_vorher,
            "Quaternion veränderte sich bei {gyro:?}"
        );
    }

    // Danach läuft die Lageberechnung normal weiter.
    now += ATTITUDE_US;
    flight.attitude_step(&env_at(now), [1.0, -2.0, 0.5], &acc);
    assert!(
        flight.attitude.imu.cos_tilt().is_finite(),
        "cos_tilt nach gültigem Schritt nicht endlich"
    );
}

/// Die Feature-Maske `BUILT_IN_FEATURES` (feature.c:37 filtert auf die im
/// Build vorhandenen Features) enthält auch ANTI_GRAVITY und ESC_SENSOR.
/// Ein `&` statt `|` an diesen beiden Stellen ließe die Bits weg, weil sich
/// die Bitpositionen nicht überlappen.
#[test]
fn feature_maske_enthaelt_anti_gravity_und_esc_sensor() {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::ANTI_GRAVITY | feature::ESC_SENSOR;
    let flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
    assert!(
        flight.sh.has_feature(feature::ANTI_GRAVITY),
        "ANTI_GRAVITY fiel aus der Feature-Maske"
    );
    assert!(
        flight.sh.has_feature(feature::ESC_SENSOR),
        "ESC_SENSOR fiel aus der Feature-Maske"
    );
}

/// `checkMotorProtocolEnabled` (motor.c:156): PWM bis PROSHOT1000 (0..=8)
/// sind freigegeben, DISABLED (9) und DRONECAN (10, nicht im Build) nicht.
/// `updateArmingStatus` setzt daraus ARMING_DISABLED_MOTOR_PROTOCOL
/// (core.c:381) — die Sperre muss an der Grenze 8/9 kippen.
#[test]
fn motorprotokoll_sperre_an_der_grenze_8_9() {
    for (protokoll, gesperrt) in [(8u8, false), (9u8, true), (10u8, true)] {
        let mut cfg = test_config();
        cfg.get_mut::<MotorConfig>().dev_motorProtocol = protokoll;
        let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        let mut orders: Vec<Order> = Vec::new();
        rahmen(&mut flight, 100_000, &IDLE);
        assert!(schritt(&mut flight, &cfg, &mut orders, 100_000)); // CHECK
        assert!(schritt(&mut flight, &cfg, &mut orders, 130_000)); // MODES
        assert!(schritt(&mut flight, &cfg, &mut orders, 160_000)); // UPDATE: updateArmingStatus
        assert_eq!(
            flight.sh.arming_disabled & disable::MOTOR_PROTOCOL != 0,
            gesperrt,
            "Protokoll {protokoll}: MOTOR_PROTOCOL-Sperre falsch"
        );
    }
}

/// `subTaskRcCommand` (core.c:1545): die Gier-Nullung bei Knüppel-Scharf-
/// schalten gilt bis **einschließlich** `rcUsToNorm(mincheck)` (`<=` in C).
/// Genau an der Grenze muss die Gier genullt werden, einen Mikroschritt
/// darüber nicht. Das Gas wird hier direkt auf den Vergleichswert gesetzt,
/// weil der CRSF-Rahmen die µs-Werte quantisiert.
#[test]
fn gier_reset_grenze_genau_bei_mincheck() {
    let stick_cfg = || {
        let mut cfg = test_config();
        let m = cfg.get_at_mut::<ModeActivationConditions>(0);
        m.range_endStep = m.range_startStep; // ARM-Bedingung unbrauchbar
        cfg.get_mut::<SystemConfig>().enableStickArming = 1;
        cfg
    };

    // Ein Reglertakt mit Gier rechts und Gas auf dem gegebenen rcData-Wert;
    // liefert die Gier-Sollrate nach dem Takt.
    let sollraten_gier = |gas: f32| -> f32 {
        let cfg = stick_cfg();
        let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        assert!(flight.sticks.using_sticks_to_arm);
        let now = 4_000u32;
        let mut ch = IDLE;
        ch[3] = 2000; // Gier rechts
        let mut orders: Vec<Order> = Vec::new();
        rahmen_ein(&mut flight, &cfg, now, &ch, &mut orders);
        assert!(flight.sh.rc_command[YAW] != 0.0, "Gier-Steuerwert fehlt");
        flight.sh.rc_data[THROTTLE] = gas;
        let env = env_at(now);
        let mut emit = |o: Order| orders.push(o);
        flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
        flight.rc.raw_setpoint[YAW]
    };

    let cfg = stick_cfg();
    let mincheck = cfg.get::<RxConfig>().mincheck;
    let grenze = rc_us_to_norm(f32::from(mincheck));

    // Genau an der Grenze: Reset (C: `<=`).
    assert_eq!(
        sollraten_gier(grenze).to_bits(),
        0.0f32.to_bits(),
        "Gier bei Gas genau mincheck nicht genullt (Grenze muss einschließend sein)"
    );
    // Einen Mikroschritt darüber: kein Reset.
    let darueber = rc_us_to_norm(f32::from(mincheck.saturating_add(1)));
    assert!(
        sollraten_gier(darueber).abs() > 100.0,
        "Gier über mincheck zu Unrecht genullt"
    );
}

/// `mixTable` (mixer.c:781): der Drehzahlbegrenzer läuft nur mit
/// `useDshotTelemetry` — `pid_step` muss das Konfigurationsbit deshalb
/// richtig in `MixInput::dshot_telemetry` übersetzen (`!= 0`). Mit
/// Telemetrie werden die Motoren bei überhöhter Drehzahl begrenzt, ohne
/// nicht. Dyn-Idle ist hier aus konfiguriert, damit sich die beiden Läufe
/// nur in dieser einen Übergabe unterscheiden (mixer_init.c:202 nutzt das
/// Bit sonst nur für Dyn-Idle).
#[test]
fn drehzahlbegrenzer_nur_mit_dshot_telemetrie() {
    // Liefert (Motorwerte, Disarm-Wert, High-Wert) nach 40 Reglertakten.
    let flug = |telemetry: u8| -> ([f32; 8], f32, f32) {
        let mut cfg = test_config();
        {
            let mixer = cfg.get_mut::<MixerConfig>();
            mixer.rpm_limit = 100;
            mixer.rpm_limit_value = 500;
            mixer.rpm_limit_p = 250;
            mixer.rpm_limit_i = 0;
            mixer.rpm_limit_d = 0;
        }
        cfg.get_at_mut::<PidProfiles>(0).dyn_idle_min_rpm = 0;
        {
            let motor = cfg.get_mut::<MotorConfig>();
            motor.dev_motorProtocol = 7; // DSHOT600
            motor.dev_useDshotTelemetry = telemetry;
            motor.kv = 1700;
        }
        let mut flight = Flight::new(&cfg, 0, STEP_US, sensor::GYRO | sensor::ACC);
        let disarm = flight.mixer.rt.ends.disarm;
        let high = flight.mixer.rt.ends.high;
        let mut orders: Vec<Order> = Vec::new();
        let mut ch = IDLE;
        ch[2] = 1800; // Gas
        rahmen_ein(&mut flight, &cfg, 4_000, &ch, &mut orders);
        flight.sh.arming_flags |= arming::ARMED;
        flight.sh.motor_rpm_average = 100_000.0; // weit über dem Limit
        flight.battery_voltage = 1600;
        let mut motors = [0.0; 8];
        let mut emit = |o: Order| orders.push(o);
        for n in 0..40u32 {
            let env = env_at(4_000 + n * STEP_US);
            motors = *flight.pid_step(&cfg, &env, [0.0; 3], &mut emit);
        }
        (motors, disarm, high)
    };

    let (mit, _, _) = flug(1);
    let (ohne, disarm, high) = flug(0);
    assert!(
        ohne[0] > disarm + 0.25 * (high - disarm),
        "Gas reagiert ohne Telemetrie nicht: {ohne:?}, disarm {disarm}, high {high}"
    );
    for m in mit.iter().chain(ohne.iter()) {
        assert!(m.is_finite(), "Motorwert nicht endlich");
    }
    assert!(
        mit[0] < ohne[0],
        "Drehzahlbegrenzer wirkt nicht nur mit Telemetrie: mit {mit:?}, ohne {ohne:?}"
    );
}
