// SPDX-License-Identifier: GPL-3.0-or-later
//! `validate_rx`/`validate_features`/`validate_modes`/`validate_outputs`
//! gegen C: 300 zufaellige Konfigurationen, neue `Fc` je Konfiguration,
//! `fc.boot(&cfg)` und Vergleich der behandelten Felder ueber `fc.pg(...)`.
//! Dazu Idempotenz auf zufaellig gefuellten Gruppen und Rust-only-Faelle
//! fuer Schalter, die in der Oracle-Build (`USE_ADC`/`USE_OSD`/`USE_RX_SPI`
//! aus) nicht aktiv sind.

use std::mem::offset_of;

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{
    AdcConfig, BatteryConfig, BeeperConfig, BeeperDevConfig, EscSensorConfig, FailsafeConfig,
    FeatureConfig, GpsConfig, GyroConfig, MixerConfig, ModeActivationConditions, MotorConfig,
    OsdConfig, RxConfig, RxSpiConfig, SystemConfig, VtxSettingsConfig, VtxTableConfig, PG_META,
};
use bf_config::pg::Config;
use bf_config::validate_gyro::validate_motor;
use bf_config::validate_rx::{
    validate_features, validate_modes, validate_outputs, validate_rx, FEATURES_F405,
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

// `FEATURE_*` wie in `validate_rx.rs` (src/main/config/feature.h).
const FEATURE_RX_PPM: u32 = 1 << 0;
const FEATURE_RX_SERIAL: u32 = 1 << 3;
const FEATURE_GPS: u32 = 1 << 7;
const FEATURE_TELEMETRY: u32 = 1 << 10;
const FEATURE_3D: u32 = 1 << 12;
const FEATURE_RX_PARALLEL_PWM: u32 = 1 << 13;
const FEATURE_RX_MSP: u32 = 1 << 14;
const FEATURE_RSSI_ADC: u32 = 1 << 15;
const FEATURE_LED_STRIP: u32 = 1 << 16;
const FEATURE_OSD: u32 = 1 << 18;
const FEATURE_RX_SPI: u32 = 1 << 25;
const FEATURE_ESC_SENSOR: u32 = 1 << 27;
const FEATURE_RX_UDP: u32 = 1 << 1;

/// RX-Funktionen, die die Oracle-Build unterstuetzt (SITL-Shim: `USE_ADC`,
/// `USE_OSD`, `USE_RX_SPI`, `USE_RX_PPM`, `USE_RX_PWM` aus; `ENABLE_RX_UDP`
/// 0). PPM/Parallel-PWM/SPI/UDP und RSSI_ADC/OSD werden nur Rust-only
/// getestet.
const C_SAFE_FEATURES: [u32; 12] = [
    FEATURE_RX_SERIAL,
    1 << 5, // FEATURE_SERVO_TILT
    FEATURE_GPS,
    FEATURE_TELEMETRY,
    FEATURE_LED_STRIP,
    FEATURE_RX_MSP,
    FEATURE_ESC_SENSOR,
    1 << 28, // FEATURE_ANTI_GRAVITY
    1 << 22, // FEATURE_AIRMODE
    1 << 20, // FEATURE_CHANNEL_FORWARDING
    1 << 2,  // FEATURE_INFLIGHT_ACC_CAL
    FEATURE_3D,
];

/// `mincheck`/`maxcheck` an den Grenzen 1999/1050/1900 bevorzugen.
fn biased_check(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 1999,
        1 => 2000,
        2 => 1050,
        3 => 1900,
        4 => 0,
        5 => u16::MAX,
        _ => rng.u16(),
    }
}

/// `rx_min_usec`/`rx_max_usec` an den Grenzen 885/2115 bevorzugen.
fn biased_usec(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 885,
        1 => 2115,
        2 => 884,
        3 => 2116,
        4 => 0,
        5 => u16::MAX,
        _ => rng.u16(),
    }
}

/// `failsafe_procedure` an den Grenzen 0..=2 und darueber bevorzugen.
fn biased_procedure(rng: &mut Rng) -> u8 {
    match rng.below(6) {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 255,
        _ => rng.byte(),
    }
}

/// `modeId` der Schalter auf die behandelten Boxen bevorzugen.
fn biased_mode_id(rng: &mut Rng) -> u8 {
    match rng.below(10) {
        0 => 0,  // BOXARM
        1 => 10, // BOXGPSRESCUE
        2 => 44, // BOXMSPOVERRIDE
        3 => 1,
        4 => 24,
        5 => 31,
        6 => 8,
        7 => 2,
        _ => rng.below(51) as u8,
    }
}

/// `linkedTo` auf Boxen bevorzugen; 51 und darueber nur Rust-only.
fn biased_linked_to(rng: &mut Rng) -> u8 {
    match rng.below(10) {
        0 => 0,
        1 => 0,
        2 => 0,
        3 => 1,
        4 => 10,
        5 => 44,
        6 => 24,
        _ => rng.below(51) as u8,
    }
}

fn random_config(rng: &mut Rng) -> Config {
    let mut cfg = test_config();

    // Empfaenger: nur die von validate_rx behandelten Felder.
    let rx = cfg.get_mut::<RxConfig>();
    rx.mincheck = biased_check(rng);
    rx.maxcheck = biased_check(rng);
    rx.rx_min_usec = biased_usec(rng);
    rx.rx_max_usec = biased_usec(rng);
    rx.rssi_channel = match rng.below(4) {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => rng.below(11) as u8,
    };
    rx.rssi_src_frame_errors = rng.below(2) as u8;
    rx.msp_override_channels_mask = rng.u32();

    // Funktionen: nur C-sichere Bits, immer FEATURE_3D (Oracle: ohne
    // USE_GPS_RESCUE ist die GPS-Rescue-Bedingung immer wahr).
    let mut features = FEATURE_3D;
    for bit in C_SAFE_FEATURES {
        if rng.below(2) == 0 {
            features |= bit;
        }
    }
    cfg.get_mut::<FeatureConfig>().enabledFeatures = features;

    // GPS: Provider und UART (serialRemovePort ist ausgenommen).
    let gps = cfg.get_mut::<GpsConfig>();
    gps.provider = match rng.below(6) {
        0 => 0,
        1 => 1,
        2 => 2, // GPS_MSP
        3 => 3, // GPS_VIRTUAL
        4 => 4, // GPS_DRONECAN
        _ => rng.below(6) as u8,
    };
    gps.gps_uart = match rng.below(5) {
        0 => -1,
        _ => rng.below(4) as i8,
    };

    // ESC-Sensor: UART -1 oder gesetzt, Protokoll nur DSHOT150/300
    // (kein DroneCAN, kein PROSHOT1000).
    cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = match rng.below(3) {
        0 => -1,
        _ => rng.below(2) as i8,
    };
    let motor = cfg.get_mut::<MotorConfig>();
    motor.dev_motorProtocol = match rng.below(4) {
        0 => 5, // MOTOR_PROTOCOL_DSHOT150
        1 => 6, // MOTOR_PROTOCOL_DSHOT300
        2 => 5,
        _ => 6,
    };
    motor.dev_useContinuousUpdate = rng.below(2) as u8;
    motor.dev_useBurstDshot = match rng.below(4) {
        0 => 0,
        1 => 1, // DSHOT_DMAR_ON
        _ => rng.below(3) as u8,
    };
    motor.dev_useDshotTelemetry = rng.below(2) as u8;
    motor.dev_useDshotBitbang = match rng.below(4) {
        0 => 0, // DSHOT_BITBANG_OFF
        1 => 1, // DSHOT_BITBANG_ON
        _ => rng.below(3) as u8,
    };

    // Failsafe, Gyro, Batterie-Quelle, Mischer.
    cfg.get_mut::<FailsafeConfig>().failsafe_procedure = biased_procedure(rng);
    cfg.get_mut::<GyroConfig>().gyro_hardware_lpf = match rng.below(6) {
        0 => 0,
        1 => 3,
        2 => 4, // >= GYRO_HARDWARE_LPF_COUNT
        3 => 255,
        _ => rng.byte(),
    };
    let battery = cfg.get_mut::<BatteryConfig>();
    battery.voltageMeterSource = rng.below(3) as u8;
    battery.currentMeterSource = rng.below(3) as u8;
    cfg.get_mut::<MixerConfig>().mixerMode = match rng.below(4) {
        0 => 3,  // QUADX
        1 => 8,  // FLYING_WING
        2 => 14, // AIRPLANE
        _ => 24, // CUSTOM_AIRPLANE
    };
    // Nie 0 (nicht konfiguriert): die Oracle-Build kennt kein FEATURE_OSD.
    cfg.get_mut::<SystemConfig>().configurationState = match rng.below(2) {
        0 => 1,
        _ => 2,
    };

    // Schalter: alle 20 Eintraege; auxChannelIndex <= 27, damit
    // `1 << (aux + 4)` in C definiert bleibt.
    for i in 0..cfg.count::<ModeActivationConditions>() {
        let mac = cfg.get_at_mut::<ModeActivationConditions>(i);
        mac.modeId = biased_mode_id(rng);
        mac.auxChannelIndex = rng.below(28) as u8;
        mac.range_startStep = rng.below(11) as u8;
        mac.range_endStep = rng.below(11) as u8;
        mac.modeLogic = rng.below(3) as u8;
        mac.linkedTo = biased_linked_to(rng);
    }

    // Beeper und Beeper-Frequenz (ioTag 0: kein Timer).
    let beeper = cfg.get_mut::<BeeperConfig>();
    beeper.beeper_off_flags = rng.u32();
    beeper.dshotBeaconOffFlags = match rng.below(5) {
        0 => 0,
        1 => 0x202,
        2 => 0x203,
        _ => rng.u32(),
    };
    beeper.dshotBeaconTone = match rng.below(6) {
        0 => 0,
        1 => 1,
        2 => 5,
        3 => 6,
        _ => rng.byte(),
    };
    let dev = cfg.get_mut::<BeeperDevConfig>();
    dev.ioTag = 0;
    dev.frequency = match rng.below(4) {
        0 => 0,
        1 => 1000,
        _ => rng.u16(),
    };

    // VTX-Tabelle und VTX-Einstellungen.
    let table = cfg.get_mut::<VtxTableConfig>();
    table.bands = rng.below(4) as u8;
    table.channels = rng.below(4) as u8;
    table.powerLevels = rng.below(4) as u8;
    let vtx = cfg.get_mut::<VtxSettingsConfig>();
    vtx.band = rng.below(6) as u8;
    vtx.channel = rng.below(6) as u8;
    vtx.power = rng.below(6) as u8;
    vtx.freq = rng.u16();

    // OSD-Timer und RX-SPI-Protokoll: nur Treiber fuer Rust-only-Faelle,
    // in C wird nichts davon geprueft (USE_OSD/USE_RX_SPI aus).
    let osd = cfg.get_mut::<OsdConfig>();
    osd.timers[0] = rng.u16();
    osd.timers[1] = rng.u16();
    cfg.get_mut::<RxSpiConfig>().rx_spi_protocol = rng.below(10) as u8;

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

fn validate_all(cfg: &mut Config) {
    validate_rx(cfg);
    validate_motor(cfg, false);
    validate_features(cfg, FEATURES_F405);
    validate_modes(cfg);
    validate_outputs(cfg);
}

/// Wie `validate_all`, aber mit allen Bits als unterstuetzt: Die
/// Idempotenz gilt nur in dieser Domäne, weil `~supported` in C
/// (Zeile 472, nach den Empfängern) z. B. ein SPI-only-Bit löschen
/// kann und der zweite Lauf dann den Standard-Empfänger aktiviert.
fn validate_all_all_supported(cfg: &mut Config) {
    validate_rx(cfg);
    validate_motor(cfg, false);
    validate_features(cfg, u32::MAX);
    validate_modes(cfg);
    validate_outputs(cfg);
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

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let quad = bytes
        .get(offset..offset + 4)
        .expect("Offset ausserhalb der Gruppe");
    u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]])
}

fn assert_rx_matches(rust: &Config, c: &[u8]) {
    let rx = rust.get::<RxConfig>();
    assert_eq!(
        rx.mincheck,
        read_u16(c, offset_of!(RxConfig, mincheck)),
        "mincheck"
    );
    assert_eq!(
        rx.maxcheck,
        read_u16(c, offset_of!(RxConfig, maxcheck)),
        "maxcheck"
    );
    assert_eq!(
        rx.rx_min_usec,
        read_u16(c, offset_of!(RxConfig, rx_min_usec)),
        "rx_min_usec"
    );
    assert_eq!(
        rx.rx_max_usec,
        read_u16(c, offset_of!(RxConfig, rx_max_usec)),
        "rx_max_usec"
    );
    assert_eq!(
        rx.rssi_channel,
        read_u8(c, offset_of!(RxConfig, rssi_channel)),
        "rssi_channel"
    );
    assert_eq!(
        rx.rssi_src_frame_errors,
        read_u8(c, offset_of!(RxConfig, rssi_src_frame_errors)),
        "rssi_src_frame_errors"
    );
    assert_eq!(
        rx.msp_override_channels_mask,
        read_u32(c, offset_of!(RxConfig, msp_override_channels_mask)),
        "msp_override_channels_mask"
    );
}

fn assert_features_match(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<FeatureConfig>().enabledFeatures,
        read_u32(c, offset_of!(FeatureConfig, enabledFeatures)),
        "enabledFeatures"
    );
}

fn assert_modes_match(rust: &Config, c: &[u8]) {
    let elem = core::mem::size_of::<ModeActivationConditions>();
    for i in 0..rust.count::<ModeActivationConditions>() {
        let base = i * elem;
        let mac = rust.get_at::<ModeActivationConditions>(i);
        assert_eq!(
            mac.modeId,
            read_u8(c, base + offset_of!(ModeActivationConditions, modeId)),
            "modeId[{i}]"
        );
        assert_eq!(
            mac.auxChannelIndex,
            read_u8(
                c,
                base + offset_of!(ModeActivationConditions, auxChannelIndex)
            ),
            "auxChannelIndex[{i}]"
        );
        assert_eq!(
            mac.range_startStep,
            read_u8(
                c,
                base + offset_of!(ModeActivationConditions, range_startStep)
            ),
            "range_startStep[{i}]"
        );
        assert_eq!(
            mac.range_endStep,
            read_u8(
                c,
                base + offset_of!(ModeActivationConditions, range_endStep)
            ),
            "range_endStep[{i}]"
        );
        assert_eq!(
            mac.modeLogic,
            read_u8(c, base + offset_of!(ModeActivationConditions, modeLogic)),
            "modeLogic[{i}]"
        );
        assert_eq!(
            mac.linkedTo,
            read_u8(c, base + offset_of!(ModeActivationConditions, linkedTo)),
            "linkedTo[{i}]"
        );
    }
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

fn assert_beeper_dev_matches(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<BeeperDevConfig>().frequency,
        read_u16(c, offset_of!(BeeperDevConfig, frequency)),
        "beeperDevConfig.frequency"
    );
}

fn assert_motor_matches(rust: &Config, c: &[u8]) {
    let motor = rust.get::<MotorConfig>();
    assert_eq!(
        motor.dev_useContinuousUpdate,
        read_u8(c, offset_of!(MotorConfig, dev_useContinuousUpdate)),
        "dev_useContinuousUpdate"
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
}

fn assert_vtx_matches(rust: &Config, c: &[u8]) {
    let vtx = rust.get::<VtxSettingsConfig>();
    assert_eq!(
        vtx.band,
        read_u8(c, offset_of!(VtxSettingsConfig, band)),
        "band"
    );
    assert_eq!(
        vtx.channel,
        read_u8(c, offset_of!(VtxSettingsConfig, channel)),
        "channel"
    );
    assert_eq!(
        vtx.power,
        read_u8(c, offset_of!(VtxSettingsConfig, power)),
        "power"
    );
    assert_eq!(
        vtx.freq,
        read_u16(c, offset_of!(VtxSettingsConfig, freq)),
        "freq"
    );
}

fn assert_gyro_matches(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<GyroConfig>().gyro_hardware_lpf,
        read_u8(c, offset_of!(GyroConfig, gyro_hardware_lpf)),
        "gyro_hardware_lpf"
    );
}

fn assert_failsafe_matches(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<FailsafeConfig>().failsafe_procedure,
        read_u8(c, offset_of!(FailsafeConfig, failsafe_procedure)),
        "failsafe_procedure"
    );
}

#[test]
fn validate_rx_matches_c_on_300_random_configs() {
    let mut rng = Rng::new(1);
    let mut rx_clamped = 0;
    let mut features_changed = 0;
    let mut modes_changed = 0;
    let mut beeper_changed = 0;
    let mut motor_changed = 0;
    let mut vtx_changed = 0;
    let mut gyro_clamped = 0;
    let mut failsafe_changed = 0;

    for _ in 0..300 {
        let input = random_config(&mut rng);
        let mut rust = copy_config(&input);
        // Speichern und Laden prüfen je einmal. `initPhase3` speichert manchmal noch einmal,
        // darum hier nicht `Fc::boot`.
        let fc = Fc::new();
        fc.set_defaults(&Config::with_board(&JHEF405PRO));
        fc.call("initPhase1");
        fc.set_config(&input);
        fc.call("writeUnmodifiedConfigToEEPROM");
        validate_all(&mut rust);
        assert_modes_match(&rust, &fc.pg(41).expect("Schalter fehlen in C"));
        // SAFETY: Signatur aus config/config.h.
        assert!(unsafe { fc.func::<extern "C" fn() -> bool>("readEEPROM")() });
        validate_all(&mut rust);

        if input.get::<RxConfig>().mincheck != rust.get::<RxConfig>().mincheck
            || input.get::<RxConfig>().maxcheck != rust.get::<RxConfig>().maxcheck
            || input.get::<RxConfig>().rx_min_usec != rust.get::<RxConfig>().rx_min_usec
            || input.get::<RxConfig>().rx_max_usec != rust.get::<RxConfig>().rx_max_usec
        {
            rx_clamped += 1;
        }
        if input.get::<FeatureConfig>().enabledFeatures
            != rust.get::<FeatureConfig>().enabledFeatures
        {
            features_changed += 1;
        }
        if input.get::<MotorConfig>().dev_useDshotTelemetry
            != rust.get::<MotorConfig>().dev_useDshotTelemetry
            || input.get::<MotorConfig>().dev_useContinuousUpdate
                != rust.get::<MotorConfig>().dev_useContinuousUpdate
        {
            motor_changed += 1;
        }
        if input.get::<BeeperConfig>().beeper_off_flags
            != rust.get::<BeeperConfig>().beeper_off_flags
            || input.get::<BeeperConfig>().dshotBeaconTone
                != rust.get::<BeeperConfig>().dshotBeaconTone
            || input.get::<BeeperConfig>().dshotBeaconOffFlags
                != rust.get::<BeeperConfig>().dshotBeaconOffFlags
        {
            beeper_changed += 1;
        }
        if input.get::<VtxSettingsConfig>().band != rust.get::<VtxSettingsConfig>().band
            || input.get::<VtxSettingsConfig>().channel != rust.get::<VtxSettingsConfig>().channel
            || input.get::<VtxSettingsConfig>().power != rust.get::<VtxSettingsConfig>().power
            || input.get::<VtxSettingsConfig>().freq != rust.get::<VtxSettingsConfig>().freq
        {
            vtx_changed += 1;
        }
        if input.get::<GyroConfig>().gyro_hardware_lpf != rust.get::<GyroConfig>().gyro_hardware_lpf
        {
            gyro_clamped += 1;
        }
        if input.get::<FailsafeConfig>().failsafe_procedure
            != rust.get::<FailsafeConfig>().failsafe_procedure
        {
            failsafe_changed += 1;
        }
        for i in 0..input.count::<ModeActivationConditions>() {
            let before = input.get_at::<ModeActivationConditions>(i);
            let after = rust.get_at::<ModeActivationConditions>(i);
            if before.modeId != after.modeId
                || before.auxChannelIndex != after.auxChannelIndex
                || before.range_startStep != after.range_startStep
                || before.range_endStep != after.range_endStep
                || before.modeLogic != after.modeLogic
                || before.linkedTo != after.linkedTo
            {
                modes_changed += 1;
                break;
            }
        }

        let rx = fc.pg(24).expect("RxConfig fehlt in C");
        let features = fc.pg(19).expect("FeatureConfig fehlt in C");
        let modes = fc.pg(41).expect("ModeActivationConditions fehlt in C");
        let beeper = fc.pg(502).expect("BeeperConfig fehlt in C");
        let beeper_dev = fc.pg(503).expect("BeeperDevConfig fehlt in C");
        let motor = fc.pg(6).expect("MotorConfig fehlt in C");
        let vtx = fc.pg(259).expect("VtxSettingsConfig fehlt in C");
        let gyro = fc.pg(10).expect("GyroConfig fehlt in C");
        let failsafe = fc.pg(1).expect("FailsafeConfig fehlt in C");

        assert_rx_matches(&rust, &rx);
        assert_features_match(&rust, &features);
        assert_modes_match(&rust, &modes);
        assert_beeper_matches(&rust, &beeper);
        assert_beeper_dev_matches(&rust, &beeper_dev);
        assert_motor_matches(&rust, &motor);
        assert_vtx_matches(&rust, &vtx);
        assert_gyro_matches(&rust, &gyro);
        assert_failsafe_matches(&rust, &failsafe);
    }

    assert!(rx_clamped > 0, "RX-Clamp nicht getroffen");
    assert!(features_changed > 0, "Funktionen nicht geaendert");
    assert!(modes_changed > 0, "Schalter nicht geaendert");
    assert!(beeper_changed > 0, "Beeper nicht geaendert");
    assert!(motor_changed > 0, "Motor nicht geaendert");
    assert!(vtx_changed > 0, "VTX nicht geaendert");
    assert!(gyro_clamped > 0, "Gyro-LPF nicht zurueckgesetzt");
    assert!(failsafe_changed > 0, "Failsafe nicht geaendert");
}

#[test]
fn validate_rx_converges_on_random_bytes() {
    // Die `linkedTo`-Entfernung verschiebt die Liste und ueberspringt
    // einen Eintrag; ein weiterer Lauf kann ihn entfernen. Hier wird bis zum Fixpunkt iteriert.
    let mut rng = Rng::new(2);
    for _ in 0..2000 {
        let mut cfg = Config::with_board(&JHEF405PRO);
        for idx in 0..PG_META.len() {
            rng.bytes(cfg.bytes_mut(idx));
        }
        let mut converged = false;
        for _ in 0..25 {
            let snapshot: Vec<Vec<u8>> = (0..PG_META.len())
                .map(|idx| cfg.bytes(idx).to_vec())
                .collect();
            validate_all_all_supported(&mut cfg);
            if (0..PG_META.len()).all(|idx| cfg.bytes(idx) == snapshot[idx]) {
                converged = true;
                break;
            }
        }
        assert!(converged, "kein Fixpunkt nach 25 Laeufen");
    }
}

#[test]
fn validate_features_rssi_adc_only_rust() {
    // Oracle: USE_ADC aus. JHEF405PRO: RSSI_ADC setzt rssi_channel und
    // rssi_src_frame_errors auf 0 und schaltet ADC-RSSI ein.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_RSSI_ADC;
    cfg.get_mut::<RxConfig>().rssi_channel = 3;
    cfg.get_mut::<RxConfig>().rssi_src_frame_errors = 1;
    validate_features(&mut cfg, FEATURES_F405);
    assert_eq!(cfg.get::<RxConfig>().rssi_channel, 0);
    assert_eq!(cfg.get::<RxConfig>().rssi_src_frame_errors, 0);
    assert_eq!(cfg.get::<AdcConfig>().rssi_enabled, 1);
}

#[test]
fn validate_features_adc_releases_only_rust() {
    // Oracle: USE_ADC aus. ADC-Freigaben aus Batteriemessungen und
    // FrSky-D-SPI.
    let mut cfg = test_config();
    cfg.get_mut::<BatteryConfig>().voltageMeterSource = 1; // VOLTAGE_METER_ADC
    cfg.get_mut::<BatteryConfig>().currentMeterSource = 1; // CURRENT_METER_ADC
                                                           // Nur SPI: sonst deaktiviert die SERIAL-Exklusivität SPI.
    cfg.get_mut::<FeatureConfig>().enabledFeatures = FEATURE_RX_SPI;
    cfg.get_mut::<RxSpiConfig>().rx_spi_protocol = 8; // RX_SPI_FRSKY_D
    validate_features(&mut cfg, u32::MAX);
    let adc = cfg.get::<AdcConfig>();
    assert_eq!(adc.vbat_enabled, 1);
    assert_eq!(adc.current_enabled, 1);
    assert_eq!(adc.rssi_enabled, 1);

    let mut cfg = test_config();
    cfg.get_mut::<BatteryConfig>().voltageMeterSource = 0;
    cfg.get_mut::<BatteryConfig>().currentMeterSource = 2;
    cfg.get_mut::<RxSpiConfig>().rx_spi_protocol = 0;
    validate_features(&mut cfg, u32::MAX);
    let adc = cfg.get::<AdcConfig>();
    assert_eq!(adc.vbat_enabled, 0);
    assert_eq!(adc.current_enabled, 0);
    assert_eq!(adc.rssi_enabled, 0);
}

#[test]
fn validate_features_rx_exclusivity_only_rust() {
    // Oracle: PPM/Parallel-PWM/SPI/UDP nicht unterstuetzt; die
    // Reihenfolge der C-Blöcke entscheidet den Gewinner.
    let cases: [(u32, u32); 5] = [
        // Alle gesetzt: PPM-Block zuerst, danach sind die anderen weg.
        (
            FEATURE_RX_PPM
                | FEATURE_RX_SERIAL
                | FEATURE_RX_MSP
                | FEATURE_RX_SPI
                | FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_UDP,
            FEATURE_RX_PPM,
        ),
        // MSP und Parallel: MSP-Block zuerst.
        (FEATURE_RX_MSP | FEATURE_RX_PARALLEL_PWM, FEATURE_RX_MSP),
        // Serial und Parallel: Serial-Block zuerst.
        (
            FEATURE_RX_SERIAL | FEATURE_RX_PARALLEL_PWM,
            FEATURE_RX_SERIAL,
        ),
        // SPI und Parallel: SPI-Block zuerst.
        (FEATURE_RX_SPI | FEATURE_RX_PARALLEL_PWM, FEATURE_RX_SPI),
        // Nur UDP: `ENABLE_RX_UDP` ist 0, UDP zählt nicht als
        // konfigurierter Empfänger -> Standard-Empfänger (SERIAL).
        (FEATURE_RX_UDP, FEATURE_RX_SERIAL),
    ];
    for (input, expected) in cases {
        let mut cfg = test_config();
        cfg.get_mut::<FeatureConfig>().enabledFeatures = input;
        validate_features(&mut cfg, u32::MAX);
        let got = cfg.get::<FeatureConfig>().enabledFeatures;
        assert_eq!(
            got & (FEATURE_RX_PPM
                | FEATURE_RX_SERIAL
                | FEATURE_RX_MSP
                | FEATURE_RX_SPI
                | FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_UDP),
            expected,
            "input {input:#x}"
        );
    }
}

#[test]
fn validate_features_unconfigured_only_rust() {
    // Oracle: FEATURE_OSD nicht unterstuetzt. Unkonfiguriert schaltet
    // TELEMETRY/OSD/LED_STRIP ein, begrenzt auf `supported`.
    let mut cfg = test_config();
    cfg.get_mut::<SystemConfig>().configurationState = 0;
    cfg.get_mut::<FeatureConfig>().enabledFeatures = 0;
    validate_features(
        &mut cfg,
        FEATURE_TELEMETRY | FEATURE_OSD | FEATURE_LED_STRIP,
    );
    assert_eq!(
        cfg.get::<FeatureConfig>().enabledFeatures,
        FEATURE_TELEMETRY | FEATURE_OSD | FEATURE_LED_STRIP
    );

    let mut cfg = test_config();
    cfg.get_mut::<SystemConfig>().configurationState = 0;
    cfg.get_mut::<FeatureConfig>().enabledFeatures = 0;
    validate_features(&mut cfg, FEATURE_TELEMETRY | FEATURE_LED_STRIP);
    assert_eq!(
        cfg.get::<FeatureConfig>().enabledFeatures,
        FEATURE_TELEMETRY | FEATURE_LED_STRIP
    );
}

#[test]
fn validate_outputs_osd_timers_only_rust() {
    // Oracle: USE_OSD aus. Quelle >= 5 oder Praezision >= 3 -> Default.
    let mut cfg = Config::with_board(&JHEF405PRO);
    let default = cfg
        .default_at::<OsdConfig>(0)
        .expect("OsdConfig-Default fehlt");
    let osd = cfg.get_mut::<OsdConfig>();
    osd.timers[0] = 5; // Quelle 5, Praezision 0
    osd.timers[1] = 3 << 4; // Quelle 0, Praezision 3
    validate_outputs(&mut cfg);
    assert_eq!(cfg.get::<OsdConfig>().timers[0], default.timers[0]);
    assert_eq!(cfg.get::<OsdConfig>().timers[1], default.timers[1]);

    let mut cfg = Config::with_board(&JHEF405PRO);
    let osd = cfg.get_mut::<OsdConfig>();
    osd.timers[0] = 4 | (2 << 4); // Quelle 4, Praezision 2: gueltig
    osd.timers[1] = 0;
    validate_outputs(&mut cfg);
    assert_eq!(cfg.get::<OsdConfig>().timers[0], 4 | (2 << 4));
    assert_eq!(cfg.get::<OsdConfig>().timers[1], 0);
}

#[test]
fn brushed_motors_disable_3d_before_gps_rescue_is_checked() {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = FEATURE_3D | FEATURE_GPS;
    cfg.get_mut::<MixerConfig>().mixerMode = 3; // MIXER_QUADX
    cfg.get_mut::<FailsafeConfig>().failsafe_procedure = 2; // GPS Rescue
    let mut brushed = copy_config(&cfg);
    brushed.get_mut::<MotorConfig>().dev_motorProtocol = 4;
    validate_features(&mut cfg, FEATURES_F405);
    validate_features(&mut brushed, FEATURES_F405);
    assert_ne!(cfg.get::<FeatureConfig>().enabledFeatures & FEATURE_3D, 0);
    assert_eq!(cfg.get::<FailsafeConfig>().failsafe_procedure, 1);
    assert_eq!(
        brushed.get::<FeatureConfig>().enabledFeatures & FEATURE_3D,
        0
    );
    assert_eq!(brushed.get::<FailsafeConfig>().failsafe_procedure, 2);
}

#[test]
fn gps_rescue_needs_gps_and_a_multirotor() {
    // Ohne USE_GPS_RESCUE im Orakel: eigene Fälle. (GPS, Mischer, Verfahren, erwartet, Schalter bleibt)
    for (gps, mixer, procedure, expected, keeps) in [
        (true, 3, 2, 2, true),
        (true, 3, 3, 3, true), // C prüft den Bereich nur in diesem Zweig
        (false, 3, 2, 1, false),
        (true, 8, 2, 1, false),
        (true, 14, 2, 1, false),
        (true, 24, 2, 1, false),
        (false, 3, 0, 0, false),
        (false, 3, 3, 1, false),
    ] {
        let mut cfg = test_config();
        cfg.get_mut::<FeatureConfig>().enabledFeatures = if gps { FEATURE_GPS } else { 0 };
        cfg.get_mut::<MixerConfig>().mixerMode = mixer;
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = procedure;
        let mac = cfg.get_at_mut::<ModeActivationConditions>(3);
        mac.modeId = 10; // BOXGPSRESCUE
        mac.range_startStep = 1;
        mac.range_endStep = 2;
        validate_features(&mut cfg, FEATURES_F405);
        let what = format!("gps={gps} mixer={mixer} procedure={procedure}");
        assert_eq!(
            cfg.get::<FailsafeConfig>().failsafe_procedure,
            expected,
            "{what}"
        );
        let kept = (0..cfg.count::<ModeActivationConditions>())
            .any(|i| cfg.get_at::<ModeActivationConditions>(i).modeId == 10);
        assert_eq!(kept, keeps, "{what}");
    }
}

#[test]
fn linked_removal_skips_the_entry_that_moves_up() {
    // C-COMPAT(F-022)
    let mut cfg = test_config();
    for i in 0..cfg.count::<ModeActivationConditions>() {
        *cfg.get_at_mut::<ModeActivationConditions>(i) = ModeActivationConditions {
            modeId: if i < 2 { [2, 27][i] } else { 0 },
            auxChannelIndex: 0,
            range_startStep: 0,
            range_endStep: 0,
            modeLogic: 0,
            linkedTo: if i < 2 { [2, 27][i] } else { 0 },
        };
    }
    validate_modes(&mut cfg);
    assert_eq!(cfg.get_at::<ModeActivationConditions>(0).modeId, 27);
    validate_modes(&mut cfg);
    assert_eq!(cfg.get_at::<ModeActivationConditions>(0).modeId, 0);
}

#[test]
fn validate_modes_aux_shift_guard_only_rust() {
    // auxChannelIndex >= 28: `1 << (aux + 4)` waere in C undefiniert.
    // Rust ueberspringt den Eintrag ohne Panic.
    let mut cfg = test_config();
    let mac = cfg.get_at_mut::<ModeActivationConditions>(0);
    mac.modeId = 44; // BOXMSPOVERRIDE
    mac.auxChannelIndex = 28;
    cfg.get_mut::<RxConfig>().msp_override_channels_mask = u32::MAX;
    validate_modes(&mut cfg);
    assert_eq!(
        cfg.get::<RxConfig>().msp_override_channels_mask,
        u32::MAX,
        "Maske darf fuer aux >= 28 nicht geaendert werden"
    );
}

#[test]
fn validate_features_gyro_lpf_and_gps_uart() {
    let mut cfg = test_config();
    cfg.get_mut::<GyroConfig>().gyro_hardware_lpf = 4;
    validate_features(&mut cfg, FEATURES_F405);
    assert_eq!(cfg.get::<GyroConfig>().gyro_hardware_lpf, 0);

    // GPS ohne Serielle-Port und Provider mit Port: FEATURE_GPS aus.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
    cfg.get_mut::<GpsConfig>().provider = 0;
    cfg.get_mut::<GpsConfig>().gps_uart = -1;
    validate_rx(&mut cfg);
    assert_eq!(cfg.get::<FeatureConfig>().enabledFeatures & FEATURE_GPS, 0);

    // Provider ohne Serielle-Port (MSP): FEATURE_GPS bleibt.
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
    cfg.get_mut::<GpsConfig>().provider = 2; // GPS_MSP
    cfg.get_mut::<GpsConfig>().gps_uart = -1;
    validate_rx(&mut cfg);
    assert_ne!(cfg.get::<FeatureConfig>().enabledFeatures & FEATURE_GPS, 0);
}
