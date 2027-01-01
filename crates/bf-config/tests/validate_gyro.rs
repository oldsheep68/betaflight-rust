// SPDX-License-Identifier: GPL-3.0-or-later
//! `validate_gyro` / `validate_motor` gegen C: 300 zufaellige
//! Konfigurationen, neue `Fc` je Konfiguration, `fc.boot(&cfg)` und
//! Vergleich der behandelten Felder ueber `fc.pg(...)`. Dazu
//! Grenzwerte, Idempotenz auf zufaellig gefuellten Gruppen und der
//! DSHOT600-Fall mit eigenen Zahlen (im Orakel fehlt
//! `USE_PID_DENOM_CHECK` / die N-Kanal-Pruefung bzw. die
//! `USE_PID_DENOM_OVERCLOCK_LEVEL`-Grenze).

use std::mem::offset_of;

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{
    BatteryProfiles, BeeperConfig, ControlRateProfiles, GyroConfig, MotorConfig, PidConfig,
    PidProfiles, SystemConfig, PG_META,
};
use bf_config::pg::Config;
use bf_config::validate_gyro::{
    is_dshot, validate_gyro, validate_motor, MOTOR_PROTOCOL_BRUSHED, MOTOR_PROTOCOL_DSHOT150,
    MOTOR_PROTOCOL_DSHOT300, MOTOR_PROTOCOL_DSHOT600, MOTOR_PROTOCOL_ONESHOT125,
    MOTOR_PROTOCOL_PROSHOT1000, MOTOR_PROTOCOL_PWM,
};
use bf_oracle_fc::{flight::test_config, Fc};

/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }

    fn u16(&mut self) -> u16 {
        self.next() as u16
    }

    fn u32(&mut self) -> u32 {
        self.next()
    }

    fn bytes(&mut self, buf: &mut [u8]) {
        let mut word = 0u32;
        let mut remaining = 0u32;
        for byte in buf.iter_mut() {
            if remaining == 0 {
                word = self.next();
                remaining = 4;
            }
            *byte = (word & 0xFF) as u8;
            word >>= 8;
            remaining -= 1;
        }
    }
}

/// Filterwerte an den Grenzen von `LPF_MAX_HZ` (1000) bevorzugen.
fn biased_u16(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => 999,
        3 => 1000,
        4 => 1001,
        5 => u16::MAX,
        _ => rng.u16(),
    }
}

/// `motorPwmRate` an `BRUSHLESS_MOTORS_PWM_RATE` (480) bevorzugen.
fn biased_pwm_rate(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 0,
        1 => 479,
        2 => 480,
        3 => 481,
        4 => 1000,
        5 => u16::MAX,
        _ => rng.u16(),
    }
}

/// `pid_process_denom` an den Grenzen bevorzugen.
fn biased_denom(rng: &mut Rng) -> u8 {
    match rng.below(8) {
        0 => 1,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 16,
        5 => 17,
        6 => u8::MAX,
        _ => rng.byte(),
    }
}

/// Profilnummern an den Profil-Anzahlen bevorzugen.
fn biased_profile(rng: &mut Rng) -> u8 {
    match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => 3,
        3 => 4,
        4 => 5,
        5 => u8::MAX,
        _ => rng.byte(),
    }
}

fn random_config(rng: &mut Rng) -> Config {
    let mut cfg = test_config();

    {
        let gyro = cfg.get_mut::<GyroConfig>();
        gyro.gyro_lpf1_static_hz = biased_u16(rng);
        gyro.gyro_lpf2_static_hz = biased_u16(rng);
        gyro.gyro_soft_notch_hz_1 = biased_u16(rng);
        gyro.gyro_soft_notch_cutoff_1 = biased_u16(rng);
        gyro.gyro_soft_notch_hz_2 = biased_u16(rng);
        gyro.gyro_soft_notch_cutoff_2 = biased_u16(rng);
        gyro.gyro_lpf1_dyn_min_hz = biased_u16(rng);
        gyro.gyro_lpf1_dyn_max_hz = biased_u16(rng);
    }

    // Protokolle 0..=9, dazu DRONECAN (10) und eine beschadigte
    // Nummer (255). `dev_ioTags` bleibt Default: die N-Kanal-Pruefung
    // von C haengt an der Timer-Hardware, hier `n_channel = false`.
    const PROTOCOLS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 255];
    let protocol = PROTOCOLS[rng.below(12) as usize];
    {
        let motor = cfg.get_mut::<MotorConfig>();
        motor.dev_motorProtocol = protocol;
        motor.dev_motorPwmRate = biased_pwm_rate(rng);
        motor.dev_useContinuousUpdate = rng.below(3) as u8;
        motor.dev_useBurstDshot = match rng.below(4) {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => u8::MAX,
        };
        motor.dev_useDshotTelemetry = rng.below(3) as u8;
        motor.dev_useDshotBitbang = match rng.below(4) {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => u8::MAX,
        };
        motor.mincommand = match rng.below(6) {
            0 => 0,
            1 => 999,
            2 => 1000,
            3 => 1001,
            _ => rng.u16(),
        };
        // PROSHOT1000 mit Telemetrie und Bitbang ON: im Orakel ist
        // `USE_DSHOT_BITBANG` aufgehoben, die C-Fix greift dort
        // nicht. Daher Bitbang hier nicht ON lassen; der Fall wird
        // unten mit eigenen Zahlen geprueft.
        if protocol == MOTOR_PROTOCOL_PROSHOT1000
            && motor.dev_useDshotTelemetry != 0
            && motor.dev_useDshotBitbang == 1
        {
            motor.dev_useDshotBitbang = 2;
        }
    }

    cfg.get_mut::<PidConfig>().pid_process_denom = biased_denom(rng);

    {
        let system = cfg.get_mut::<SystemConfig>();
        system.pidProfileIndex = biased_profile(rng);
        system.activeRateProfile = biased_profile(rng);
        system.activeBatteryProfile = biased_profile(rng);
        // `USE_PID_DENOM_OVERCLOCK_LEVEL` (2) gilt im Orakel, in
        // Rust nicht: nur 0/1, damit der Vergleich die
        // DSHOT600-Herabsetzung uebernimmt. Der Fall mit
        // `cpu_overclock >= 2` wird unten mit eigenen Zahlen geprueft.
        system.cpu_overclock = rng.below(2) as u8;
    }

    {
        let beeper = cfg.get_mut::<BeeperConfig>();
        beeper.beeper_off_flags = match rng.below(6) {
            0 => 0,
            1 => 0x007F_FFFF,
            2 => 0x0080_0000,
            _ => rng.u32(),
        };
        beeper.dshotBeaconTone = match rng.below(8) {
            0 => 0,
            1 => 1,
            2 => 5,
            3 => 6,
            4 => u8::MAX,
            _ => rng.byte(),
        };
        beeper.dshotBeaconOffFlags = match rng.below(6) {
            0 => 0,
            1 => 514,
            2 => 515,
            3 => 0xFFFF_FFFF,
            _ => rng.u32(),
        };
    }
    cfg
}

/// Kopiert die Bytes aller Gruppen von `src` in eine neue Konfiguration.
fn copy_config(src: &Config) -> Config {
    let mut dst = test_config();
    for idx in 0..PG_META.len() {
        dst.bytes_mut(idx).copy_from_slice(src.bytes(idx));
    }
    dst
}

fn read_u8(bytes: &[u8], offset: usize) -> u8 {
    *bytes.get(offset).expect("Offset ausserhalb der Gruppe")
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    let pair = bytes
        .get(offset..offset + 2)
        .expect("Offset ausserhalb der Gruppe");
    u16::from_le_bytes([pair[0], pair[1]])
}

fn assert_gyro_matches(rust: &Config, c: &[u8]) {
    let gyro = rust.get::<GyroConfig>();
    assert_eq!(
        gyro.gyro_lpf1_static_hz,
        read_u16(c, offset_of!(GyroConfig, gyro_lpf1_static_hz)),
        "gyro_lpf1_static_hz"
    );
    assert_eq!(
        gyro.gyro_lpf2_static_hz,
        read_u16(c, offset_of!(GyroConfig, gyro_lpf2_static_hz)),
        "gyro_lpf2_static_hz"
    );
    assert_eq!(
        gyro.gyro_soft_notch_hz_1,
        read_u16(c, offset_of!(GyroConfig, gyro_soft_notch_hz_1)),
        "gyro_soft_notch_hz_1"
    );
    assert_eq!(
        gyro.gyro_soft_notch_cutoff_1,
        read_u16(c, offset_of!(GyroConfig, gyro_soft_notch_cutoff_1)),
        "gyro_soft_notch_cutoff_1"
    );
    assert_eq!(
        gyro.gyro_soft_notch_hz_2,
        read_u16(c, offset_of!(GyroConfig, gyro_soft_notch_hz_2)),
        "gyro_soft_notch_hz_2"
    );
    assert_eq!(
        gyro.gyro_soft_notch_cutoff_2,
        read_u16(c, offset_of!(GyroConfig, gyro_soft_notch_cutoff_2)),
        "gyro_soft_notch_cutoff_2"
    );
    assert_eq!(
        gyro.gyro_lpf1_dyn_min_hz,
        read_u16(c, offset_of!(GyroConfig, gyro_lpf1_dyn_min_hz)),
        "gyro_lpf1_dyn_min_hz"
    );
    assert_eq!(
        gyro.gyro_lpf1_dyn_max_hz,
        read_u16(c, offset_of!(GyroConfig, gyro_lpf1_dyn_max_hz)),
        "gyro_lpf1_dyn_max_hz"
    );
}

fn assert_motor_matches(rust: &Config, c: &[u8]) {
    let motor = rust.get::<MotorConfig>();
    assert_eq!(
        motor.dev_motorProtocol,
        read_u8(c, offset_of!(MotorConfig, dev_motorProtocol)),
        "dev_motorProtocol"
    );
    assert_eq!(
        motor.dev_motorPwmRate,
        read_u16(c, offset_of!(MotorConfig, dev_motorPwmRate)),
        "dev_motorPwmRate"
    );
    assert_eq!(
        motor.dev_useContinuousUpdate,
        read_u8(c, offset_of!(MotorConfig, dev_useContinuousUpdate)),
        "dev_useContinuousUpdate"
    );
    assert_eq!(
        motor.dev_useBurstDshot,
        read_u8(c, offset_of!(MotorConfig, dev_useBurstDshot)),
        "dev_useBurstDshot"
    );
    assert_eq!(
        motor.dev_useDshotTelemetry,
        read_u8(c, offset_of!(MotorConfig, dev_useDshotTelemetry)),
        "dev_useDshotTelemetry"
    );
    assert_eq!(
        motor.dev_useDshotBitbang,
        read_u8(c, offset_of!(MotorConfig, dev_useDshotBitbang)),
        "dev_useDshotBitbang"
    );
    assert_eq!(
        motor.mincommand,
        read_u16(c, offset_of!(MotorConfig, mincommand)),
        "mincommand"
    );
}

fn assert_pid_matches(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<PidConfig>().pid_process_denom,
        read_u8(c, offset_of!(PidConfig, pid_process_denom)),
        "pid_process_denom"
    );
}

fn assert_system_matches(rust: &Config, c: &[u8]) {
    let system = rust.get::<SystemConfig>();
    assert_eq!(
        system.pidProfileIndex,
        read_u8(c, offset_of!(SystemConfig, pidProfileIndex)),
        "pidProfileIndex"
    );
    assert_eq!(
        system.activeRateProfile,
        read_u8(c, offset_of!(SystemConfig, activeRateProfile)),
        "activeRateProfile"
    );
    assert_eq!(
        system.activeBatteryProfile,
        read_u8(c, offset_of!(SystemConfig, activeBatteryProfile)),
        "activeBatteryProfile"
    );
}

fn assert_beeper_matches(rust: &Config, c: &[u8]) {
    let beeper = rust.get::<BeeperConfig>();
    assert_eq!(
        beeper.beeper_off_flags,
        read_u32(c, offset_of!(BeeperConfig, beeper_off_flags)),
        "beeper_off_flags"
    );
    assert_eq!(
        beeper.dshotBeaconTone,
        read_u8(c, offset_of!(BeeperConfig, dshotBeaconTone)),
        "dshotBeaconTone"
    );
    assert_eq!(
        beeper.dshotBeaconOffFlags,
        read_u32(c, offset_of!(BeeperConfig, dshotBeaconOffFlags)),
        "dshotBeaconOffFlags"
    );
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let quad = bytes
        .get(offset..offset + 4)
        .expect("Offset ausserhalb der Gruppe");
    u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]])
}

fn validate_all(cfg: &mut Config) {
    // Reihenfolge wie im C-Boot: `validateAndFixConfig` wendet zuerst
    // die Motor-/Telemetrie-Folgen an, dann `validateAndFixGyroConfig`
    // (in `initPhase3` mit erkanntem Gyro, 8000 Hz). Die Gyro-Pruefung
    // sieht daher bereits geloeschte `useDshotTelemetry` und
    // `useContinuousUpdate`.
    validate_motor(cfg, false);
    validate_gyro(cfg, 8000);
}

#[test]
fn validate_matches_c_on_300_random_configs() {
    let mut rng = Rng::new(1);
    let mut gyro_reset = 0;
    let mut denom_raised = 0;
    let mut downgraded = 0;
    let mut telemetry_dropped = 0;
    let mut continuous_cleared = 0;
    let mut pwm_capped = 0;

    for _ in 0..300 {
        let input = random_config(&mut rng);
        let mut rust = copy_config(&input);
        validate_all(&mut rust);

        if input.get::<GyroConfig>().gyro_lpf1_static_hz > 1000
            && rust.get::<GyroConfig>().gyro_lpf1_static_hz == 1000
        {
            gyro_reset += 1;
        }
        if rust.get::<PidConfig>().pid_process_denom > input.get::<PidConfig>().pid_process_denom {
            denom_raised += 1;
        }
        if input.get::<MotorConfig>().dev_motorProtocol == MOTOR_PROTOCOL_DSHOT600
            && rust.get::<MotorConfig>().dev_motorProtocol == MOTOR_PROTOCOL_DSHOT300
        {
            downgraded += 1;
        }
        if input.get::<MotorConfig>().dev_useDshotTelemetry != 0
            && rust.get::<MotorConfig>().dev_useDshotTelemetry == 0
        {
            telemetry_dropped += 1;
        }
        if input.get::<MotorConfig>().dev_useContinuousUpdate != 0
            && rust.get::<MotorConfig>().dev_useContinuousUpdate == 0
        {
            continuous_cleared += 1;
        }
        if input.get::<MotorConfig>().dev_motorPwmRate > 480
            && rust.get::<MotorConfig>().dev_motorPwmRate == 480
        {
            pwm_capped += 1;
        }

        let fc = Fc::new();
        fc.set_defaults(&Config::with_board(&JHEF405PRO));
        fc.boot(&input);
        let gyro = fc.pg(10).expect("GyroConfig fehlt in C");
        let motor = fc.pg(6).expect("MotorConfig fehlt in C");
        let pid = fc.pg(504).expect("PidConfig fehlt in C");
        let system = fc.pg(18).expect("SystemConfig fehlt in C");
        let beeper = fc.pg(502).expect("BeeperConfig fehlt in C");

        assert_gyro_matches(&rust, &gyro);
        assert_motor_matches(&rust, &motor);
        assert_pid_matches(&rust, &pid);
        assert_system_matches(&rust, &system);
        assert_beeper_matches(&rust, &beeper);
    }

    assert!(gyro_reset > 0, "Gyro-Filter-Reset nicht getroffen");
    assert!(
        denom_raised > 0,
        "pid_process_denom-Erhöhung nicht getroffen"
    );
    assert!(downgraded > 0, "DSHOT600 -> DSHOT300 nicht getroffen");
    assert!(
        telemetry_dropped > 0,
        "useDshotTelemetry-Fall nicht getroffen"
    );
    assert!(
        continuous_cleared > 0,
        "useContinuousUpdate-Löschung nicht getroffen"
    );
    assert!(pwm_capped > 0, "PWM-Deckel nicht getroffen");
}

#[test]
fn validate_is_idempotent_on_random_bytes() {
    let mut rng = Rng::new(2);
    for _ in 0..2000 {
        let mut cfg = Config::with_board(&JHEF405PRO);
        for idx in 0..PG_META.len() {
            rng.bytes(cfg.bytes_mut(idx));
        }
        validate_all(&mut cfg);
        let snapshot: Vec<Vec<u8>> = (0..PG_META.len())
            .map(|idx| cfg.bytes(idx).to_vec())
            .collect();
        validate_all(&mut cfg);
        for (idx, before) in snapshot.iter().enumerate() {
            assert_eq!(cfg.bytes(idx), *before, "zweiter Lauf aendert Gruppe {idx}");
        }
    }
}

#[test]
fn is_dshot_only_dshot_protocols() {
    for protocol in 5..=8 {
        assert!(is_dshot(protocol), "Protokoll {protocol} muss DShot sein");
    }
    for protocol in [0, 1, 2, 3, 4, 9, 10, 255] {
        assert!(
            !is_dshot(protocol),
            "Protokoll {protocol} darf kein DShot sein"
        );
    }
}

#[test]
fn gyro_rate_zero_skips_clock_check() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT600;
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 1;
    cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = 1;
    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = 5000;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    cfg.get_mut::<GyroConfig>().gyro_lpf1_static_hz = 2000;
    validate_gyro(&mut cfg, 0);
    // Filter wird trotzdem berichtigt, Takt-Pruefung entfällt:
    assert_eq!(cfg.get::<GyroConfig>().gyro_lpf1_static_hz, 1000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorProtocol,
        MOTOR_PROTOCOL_DSHOT600
    );
    assert_eq!(cfg.get::<MotorConfig>().dev_motorPwmRate, 5000);
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 1);
    // Profilnummern werden auch ohne Sensor berichtigt:
    cfg.get_mut::<SystemConfig>().activeRateProfile = cfg.count::<ControlRateProfiles>() as u8;
    validate_gyro(&mut cfg, 0);
    assert_eq!(cfg.get::<SystemConfig>().activeRateProfile, 0);
}

#[test]
fn dshot600_with_telemetry_at_8khz_becomes_dshot300() {
    // Eigene Zahlen: Im Orakel definiert `USE_PID_DENOM_OVERCLOCK_LEVEL`
    // (2), sodass C bei `cpu_overclock >= 2` die Herabsetzung
    // ueberspringt. Die Aufgabe gibt vor, dass die Uebersteuerung
    // auf dem F405 nicht gilt: 8 kHz ergibt DSHOT300 und Teiler 2.
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT600;
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 1;
    cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = 0;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    cfg.get_mut::<SystemConfig>().cpu_overclock = 255;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorProtocol,
        MOTOR_PROTOCOL_DSHOT300
    );
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 2);

    // Ohne Telemetrie bleibt DSHOT600:
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT600;
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 0;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorProtocol,
        MOTOR_PROTOCOL_DSHOT600
    );
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 1);
}

#[test]
fn denom_calculation_boundaries() {
    // PWM ohne Telemetrie: 1/480 / (1/8000) = 16.666 -> Teiler 16
    // (abgeschnitten, aufrunden, Deckel MAX_PID_PROCESS_DENOM).
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_PWM;
    cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = 0;
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 0;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 16);

    // DSHOT150 mit Telemetrie: 0.00025 * 2 / (1/8000) = 4.0 exakt,
    // kein Aufrunden.
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT150;
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 1;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 4);

    // DSHOT300 mit Telemetrie: 0.0001 * 2 / (1/8000) = 1.6 -> Teiler 2.
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300;
    cfg.get_mut::<PidConfig>().pid_process_denom = 1;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(cfg.get::<PidConfig>().pid_process_denom, 2);
}

#[test]
fn continuous_update_caps_non_dshot_pwm_rate() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_ONESHOT125;
    cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = 1;
    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = 5000;
    validate_gyro(&mut cfg, 8000);
    // lrintf(1 / 0.0005) = 2000
    assert_eq!(cfg.get::<MotorConfig>().dev_motorPwmRate, 2000);
    assert_eq!(cfg.get::<MotorConfig>().dev_useContinuousUpdate, 1);

    // DShot: Gyro setzt die Rate nicht, `validate_motor` loescht
    // `useContinuousUpdate`.
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300;
    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = 5000;
    validate_gyro(&mut cfg, 8000);
    assert_eq!(cfg.get::<MotorConfig>().dev_motorPwmRate, 5000);
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().dev_useContinuousUpdate, 0);
}

#[test]
fn gyro_filter_boundaries() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let gyro = cfg.get_mut::<GyroConfig>();
    gyro.gyro_lpf1_static_hz = 1000;
    gyro.gyro_lpf2_static_hz = 1001;
    gyro.gyro_soft_notch_hz_1 = 100;
    gyro.gyro_soft_notch_cutoff_1 = 100;
    gyro.gyro_soft_notch_hz_2 = 2000;
    gyro.gyro_soft_notch_cutoff_2 = 1001;
    gyro.gyro_lpf1_dyn_min_hz = 500;
    gyro.gyro_lpf1_dyn_max_hz = 499;
    let _ = gyro;
    validate_gyro(&mut cfg, 8000);
    let gyro = cfg.get::<GyroConfig>();
    assert_eq!(gyro.gyro_lpf1_static_hz, 1000);
    assert_eq!(gyro.gyro_lpf2_static_hz, 1000);
    // cutoff >= hz -> hz = 0
    assert_eq!(gyro.gyro_soft_notch_hz_1, 0);
    // cutoff 1001 -> 0, dann hz 1000 (Reset) und cutoff < hz
    assert_eq!(gyro.gyro_soft_notch_hz_2, 1000);
    assert_eq!(gyro.gyro_soft_notch_cutoff_2, 0);
    // dyn_min > dyn_max -> dyn_min = 0
    assert_eq!(gyro.gyro_lpf1_dyn_min_hz, 0);
    assert_eq!(gyro.gyro_lpf1_dyn_max_hz, 499);
}

#[test]
fn profile_indices_reset_when_invalid() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<SystemConfig>().activeRateProfile = cfg.count::<ControlRateProfiles>() as u8;
    cfg.get_mut::<SystemConfig>().pidProfileIndex = cfg.count::<PidProfiles>() as u8;
    cfg.get_mut::<SystemConfig>().activeBatteryProfile = cfg.count::<BatteryProfiles>() as u8;
    validate_gyro(&mut cfg, 0);
    let system = cfg.get::<SystemConfig>();
    assert_eq!(system.activeRateProfile, 0);
    assert_eq!(system.pidProfileIndex, 0);
    assert_eq!(system.activeBatteryProfile, 0);

    // Gueltige (letzte) Indizes bleiben:
    cfg.get_mut::<SystemConfig>().activeRateProfile =
        (cfg.count::<ControlRateProfiles>() - 1) as u8;
    cfg.get_mut::<SystemConfig>().pidProfileIndex = (cfg.count::<PidProfiles>() - 1) as u8;
    cfg.get_mut::<SystemConfig>().activeBatteryProfile = (cfg.count::<BatteryProfiles>() - 1) as u8;
    validate_gyro(&mut cfg, 0);
    let system = cfg.get::<SystemConfig>();
    assert_eq!(
        system.activeRateProfile,
        (cfg.count::<ControlRateProfiles>() - 1) as u8
    );
    assert_eq!(
        system.pidProfileIndex,
        (cfg.count::<PidProfiles>() - 1) as u8
    );
    assert_eq!(
        system.activeBatteryProfile,
        (cfg.count::<BatteryProfiles>() - 1) as u8
    );
}

#[test]
fn motor_telemetry_drop_matrix() {
    // (Protokoll, Bitbang, Burst, n_channel, Telemetrie bleibt?)
    let cases: [(u8, u8, u8, bool, bool); 8] = [
        (MOTOR_PROTOCOL_PWM, 0, 1, false, false),
        (MOTOR_PROTOCOL_DSHOT300, 0, 1, false, false),
        (MOTOR_PROTOCOL_DSHOT300, 0, 0, true, false),
        (MOTOR_PROTOCOL_DSHOT300, 1, 1, false, true),
        (MOTOR_PROTOCOL_DSHOT300, 2, 1, false, true),
        // Nicht-DShot: Telemetrie faellt bedingungslos weg.
        (MOTOR_PROTOCOL_PWM, 1, 1, false, false),
        (MOTOR_PROTOCOL_DSHOT300, 0, 0, false, true),
        (MOTOR_PROTOCOL_DSHOT150, 0, 2, false, true),
    ];
    for (protocol, bitbang, burst, n_channel, keep) in cases {
        let mut cfg = Config::with_board(&JHEF405PRO);
        let motor = cfg.get_mut::<MotorConfig>();
        motor.dev_motorProtocol = protocol;
        motor.dev_useDshotTelemetry = 1;
        motor.dev_useDshotBitbang = bitbang;
        motor.dev_useBurstDshot = burst;
        let _ = motor;
        validate_motor(&mut cfg, n_channel);
        assert_eq!(
            cfg.get::<MotorConfig>().dev_useDshotTelemetry,
            if keep { 1 } else { 0 },
            "Protokoll {protocol}, Bitbang {bitbang}, Burst {burst}, n_channel {n_channel}"
        );
    }
}

#[test]
fn proshot_bitbang_becomes_auto() {
    // Eigene Zahlen: Im Orakel ist `USE_DSHOT_BITBANG` aufgehoben,
    // die C-Fix greift dort nicht.
    let mut cfg = Config::with_board(&JHEF405PRO);
    let motor = cfg.get_mut::<MotorConfig>();
    motor.dev_motorProtocol = MOTOR_PROTOCOL_PROSHOT1000;
    motor.dev_useDshotTelemetry = 1;
    motor.dev_useDshotBitbang = 1;
    let _ = motor;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().dev_useDshotBitbang, 2);
    assert_eq!(cfg.get::<MotorConfig>().dev_useDshotTelemetry, 1);

    // Ohne Telemetrie bleibt Bitbang ON:
    cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry = 0;
    cfg.get_mut::<MotorConfig>().dev_useDshotBitbang = 1;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().dev_useDshotBitbang, 1);
}

#[test]
fn motor_pwm_cap_and_brushed_mincommand() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_PWM;
    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = 481;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().dev_motorPwmRate, 480);

    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_BRUSHED;
    cfg.get_mut::<MotorConfig>().mincommand = 999;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().mincommand, 1000);

    // Nicht-PWM: keine Deckelung der Rate.
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300;
    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = 1000;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<MotorConfig>().dev_motorPwmRate, 1000);
}

#[test]
fn beeper_boundaries() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<BeeperConfig>().dshotBeaconTone = 0;
    cfg.get_mut::<BeeperConfig>().dshotBeaconOffFlags = 515;
    cfg.get_mut::<BeeperConfig>().beeper_off_flags = 0x0080_0000;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<BeeperConfig>().dshotBeaconTone, 1);
    assert_eq!(cfg.get::<BeeperConfig>().dshotBeaconOffFlags, 514);
    assert_eq!(cfg.get::<BeeperConfig>().beeper_off_flags, 0);

    cfg.get_mut::<BeeperConfig>().dshotBeaconTone = 5;
    cfg.get_mut::<BeeperConfig>().dshotBeaconOffFlags = 514;
    cfg.get_mut::<BeeperConfig>().beeper_off_flags = 0x007F_FFFF;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<BeeperConfig>().dshotBeaconTone, 5);
    assert_eq!(cfg.get::<BeeperConfig>().dshotBeaconOffFlags, 514);
    assert_eq!(cfg.get::<BeeperConfig>().beeper_off_flags, 0x007F_FFFF);

    cfg.get_mut::<BeeperConfig>().dshotBeaconTone = 6;
    validate_motor(&mut cfg, false);
    assert_eq!(cfg.get::<BeeperConfig>().dshotBeaconTone, 1);
}
