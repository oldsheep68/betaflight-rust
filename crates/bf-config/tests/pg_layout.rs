// SPDX-License-Identifier: GPL-3.0-or-later
// Layout-Test: liest die Verträge selbst und vergleicht sie mit der
// erzeugten Datei, ohne vom Generator zu importieren. Feldoffsets
// aller erzeugten Felder (inklusive Pads) stehen als
// `offset_of!`-Behauptungen in gen_pg.rs; hier werden Größen
// aller 98 Typen, PG_META und Stichproben der Feldoffsets geprüft.

use bf_config::gen_pg::{ResetKind, PG_META, PG_RAM_SIZE};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    // crates/bf-config -> crates -> Workspace-Wurzel
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("Workspace-Wurzel")
        .to_path_buf()
}

fn contracts_dir() -> PathBuf {
    root().join("spec/contracts/pg")
}

fn parse_toml(path: &Path) -> toml::Value {
    let text = std::fs::read_to_string(path).expect("Vertrag lesen");
    toml::from_str(&text).expect("TOML parsen")
}

fn get_str(value: &toml::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(toml::Value::as_str)
        .expect("String-Feld")
        .to_owned()
}

fn get_u(value: &toml::Value, key: &str) -> usize {
    value
        .get(key)
        .and_then(toml::Value::as_integer)
        .expect("Integer-Feld")
        .try_into()
        .expect("nicht-negativ")
}

fn get_array(value: &toml::Value, key: &str) -> Vec<toml::Value> {
    value
        .get(key)
        .and_then(toml::Value::as_array)
        .expect("Array-Feld")
        .clone()
}

fn align4(x: usize) -> usize {
    x.div_ceil(4) * 4
}

fn contract_path(name: &str) -> PathBuf {
    let suffix = format!("-{name}.toml");
    for entry in std::fs::read_dir(contracts_dir()).expect("Verträge lesen") {
        let path = entry.expect("Verzeichnis-Eintrag").path();
        if path
            .file_name()
            .map(|n| n.to_string_lossy().ends_with(&suffix))
            .unwrap_or(false)
        {
            return path;
        }
    }
    panic!("keine Vertragdatei für {name}");
}

fn decode_hex(hex: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chars = hex.chars();
    while let (Some(hi), Some(lo)) = (chars.next(), chars.next()) {
        bytes.push(u8::from_str_radix(&format!("{hi}{lo}"), 16).expect("Hex-Byte"));
    }
    bytes
}

fn rust_elem_size(name: &str) -> usize {
    match name {
        "blackboxConfig" => core::mem::size_of::<bf_config::gen_pg::BlackboxConfig>(),
        "usbDevConfig" => core::mem::size_of::<bf_config::gen_pg::UsbDevConfig>(),
        "serialPinConfig" => core::mem::size_of::<bf_config::gen_pg::SerialPinConfig>(),
        "spiPinConfig" => core::mem::size_of::<bf_config::gen_pg::SpiPinConfig>(),
        "motorConfig" => core::mem::size_of::<bf_config::gen_pg::MotorConfig>(),
        "timerIOConfig" => core::mem::size_of::<bf_config::gen_pg::TimerIOConfig>(),
        "customServoMixers" => core::mem::size_of::<bf_config::gen_pg::CustomServoMixers>(),
        "servoParams" => core::mem::size_of::<bf_config::gen_pg::ServoParams>(),
        "ledStripStatusModeConfig" => {
            core::mem::size_of::<bf_config::gen_pg::LedStripStatusModeConfig>()
        }
        "rxChannelRangeConfigs" => core::mem::size_of::<bf_config::gen_pg::RxChannelRangeConfigs>(),
        "adjustmentRanges" => core::mem::size_of::<bf_config::gen_pg::AdjustmentRanges>(),
        "rangefinderConfig" => core::mem::size_of::<bf_config::gen_pg::RangefinderConfig>(),
        "rcdeviceConfig" => core::mem::size_of::<bf_config::gen_pg::RcdeviceConfig>(),
        "rxFailsafeChannelConfigs" => {
            core::mem::size_of::<bf_config::gen_pg::RxFailsafeChannelConfigs>()
        }
        "throttleCorrectionConfig" => {
            core::mem::size_of::<bf_config::gen_pg::ThrottleCorrectionConfig>()
        }
        "telemetryConfig" => core::mem::size_of::<bf_config::gen_pg::TelemetryConfig>(),
        "mspConfig" => core::mem::size_of::<bf_config::gen_pg::MspConfig>(),
        "controlRateProfiles" => core::mem::size_of::<bf_config::gen_pg::ControlRateProfiles>(),
        "batteryProfiles" => core::mem::size_of::<bf_config::gen_pg::BatteryProfiles>(),
        "vtxTableConfig" => core::mem::size_of::<bf_config::gen_pg::VtxTableConfig>(),
        "gyroConfig" => core::mem::size_of::<bf_config::gen_pg::GyroConfig>(),
        "adcConfig" => core::mem::size_of::<bf_config::gen_pg::AdcConfig>(),
        "modeActivationConditions" => {
            core::mem::size_of::<bf_config::gen_pg::ModeActivationConditions>()
        }
        "escSensorConfig" => core::mem::size_of::<bf_config::gen_pg::EscSensorConfig>(),
        "failsafeConfig" => core::mem::size_of::<bf_config::gen_pg::FailsafeConfig>(),
        "accelerometerConfig" => core::mem::size_of::<bf_config::gen_pg::AccelerometerConfig>(),
        "gyroDeviceConfig" => core::mem::size_of::<bf_config::gen_pg::GyroDeviceConfig>(),
        "compassConfig" => core::mem::size_of::<bf_config::gen_pg::CompassConfig>(),
        "batteryConfig" => core::mem::size_of::<bf_config::gen_pg::BatteryConfig>(),
        "pidProfiles" => core::mem::size_of::<bf_config::gen_pg::PidProfiles>(),
        "gpsConfig" => core::mem::size_of::<bf_config::gen_pg::GpsConfig>(),
        "mcoConfig" => core::mem::size_of::<bf_config::gen_pg::McoConfig>(),
        "customMotorMixer" => core::mem::size_of::<bf_config::gen_pg::CustomMotorMixer>(),
        "beeperDevConfig" => core::mem::size_of::<bf_config::gen_pg::BeeperDevConfig>(),
        "flashConfig" => core::mem::size_of::<bf_config::gen_pg::FlashConfig>(),
        "rxSpiConfig" => core::mem::size_of::<bf_config::gen_pg::RxSpiConfig>(),
        "max7456Config" => core::mem::size_of::<bf_config::gen_pg::Max7456Config>(),
        "rxConfig" => core::mem::size_of::<bf_config::gen_pg::RxConfig>(),
        "vtxIOConfig" => core::mem::size_of::<bf_config::gen_pg::VtxIOConfig>(),
        "systemConfig" => core::mem::size_of::<bf_config::gen_pg::SystemConfig>(),
        "transponderConfig" => core::mem::size_of::<bf_config::gen_pg::TransponderConfig>(),
        "vtxConfig" => core::mem::size_of::<bf_config::gen_pg::VtxConfig>(),
        "vtxSettingsConfig" => core::mem::size_of::<bf_config::gen_pg::VtxSettingsConfig>(),
        "osdElementConfig" => core::mem::size_of::<bf_config::gen_pg::OsdElementConfig>(),
        "featureConfig" => core::mem::size_of::<bf_config::gen_pg::FeatureConfig>(),
        "dashboardConfig" => core::mem::size_of::<bf_config::gen_pg::DashboardConfig>(),
        "altHoldConfig" => core::mem::size_of::<bf_config::gen_pg::AltHoldConfig>(),
        "posHoldConfig" => core::mem::size_of::<bf_config::gen_pg::PosHoldConfig>(),
        "autopilotConfig" => core::mem::size_of::<bf_config::gen_pg::AutopilotConfig>(),
        "gpsRescueConfig" => core::mem::size_of::<bf_config::gen_pg::GpsRescueConfig>(),
        "sdcardConfig" => core::mem::size_of::<bf_config::gen_pg::SdcardConfig>(),
        "osdConfig" => core::mem::size_of::<bf_config::gen_pg::OsdConfig>(),
        "beeperConfig" => core::mem::size_of::<bf_config::gen_pg::BeeperConfig>(),
        "vcdProfile" => core::mem::size_of::<bf_config::gen_pg::VcdProfile>(),
        "pidConfig" => core::mem::size_of::<bf_config::gen_pg::PidConfig>(),
        "mixerConfig" => core::mem::size_of::<bf_config::gen_pg::MixerConfig>(),
        "i2cConfig" => core::mem::size_of::<bf_config::gen_pg::I2cConfig>(),
        "timeConfig" => core::mem::size_of::<bf_config::gen_pg::TimeConfig>(),
        "serialConfig" => core::mem::size_of::<bf_config::gen_pg::SerialConfig>(),
        "pinPulldownConfig" => core::mem::size_of::<bf_config::gen_pg::PinPulldownConfig>(),
        "pinPullupConfig" => core::mem::size_of::<bf_config::gen_pg::PinPullupConfig>(),
        "flight3DConfig" => core::mem::size_of::<bf_config::gen_pg::Flight3DConfig>(),
        "rpmFilterConfig" => core::mem::size_of::<bf_config::gen_pg::RpmFilterConfig>(),
        "pilotConfig" => core::mem::size_of::<bf_config::gen_pg::PilotConfig>(),
        "barometerConfig" => core::mem::size_of::<bf_config::gen_pg::BarometerConfig>(),
        "boardConfig" => core::mem::size_of::<bf_config::gen_pg::BoardConfig>(),
        "statsConfig" => core::mem::size_of::<bf_config::gen_pg::StatsConfig>(),
        "opticalflowConfig" => core::mem::size_of::<bf_config::gen_pg::OpticalflowConfig>(),
        "positionConfig" => core::mem::size_of::<bf_config::gen_pg::PositionConfig>(),
        "rcControlsConfig" => core::mem::size_of::<bf_config::gen_pg::RcControlsConfig>(),
        "pinioBoxConfig" => core::mem::size_of::<bf_config::gen_pg::PinioBoxConfig>(),
        "currentSensorVirtualConfig" => {
            core::mem::size_of::<bf_config::gen_pg::CurrentSensorVirtualConfig>()
        }
        "currentSensorADCConfig" => {
            core::mem::size_of::<bf_config::gen_pg::CurrentSensorADCConfig>()
        }
        "voltageSensorADCConfig" => {
            core::mem::size_of::<bf_config::gen_pg::VoltageSensorADCConfig>()
        }
        "modeActivationConfig" => core::mem::size_of::<bf_config::gen_pg::ModeActivationConfig>(),
        "dynNotchConfig" => core::mem::size_of::<bf_config::gen_pg::DynNotchConfig>(),
        "ledStripConfig" => core::mem::size_of::<bf_config::gen_pg::LedStripConfig>(),
        "rxExpressLrsSpiConfig" => core::mem::size_of::<bf_config::gen_pg::RxExpressLrsSpiConfig>(),
        "imuConfig" => core::mem::size_of::<bf_config::gen_pg::ImuConfig>(),
        "armingConfig" => core::mem::size_of::<bf_config::gen_pg::ArmingConfig>(),
        "boardAlignment" => core::mem::size_of::<bf_config::gen_pg::BoardAlignment>(),
        "schedulerConfig" => core::mem::size_of::<bf_config::gen_pg::SchedulerConfig>(),
        "servoConfig" => core::mem::size_of::<bf_config::gen_pg::ServoConfig>(),
        "gimbalConfig" => core::mem::size_of::<bf_config::gen_pg::GimbalConfig>(),
        "sonarConfig" => core::mem::size_of::<bf_config::gen_pg::SonarConfig>(),
        "displayPortProfileMsp" => core::mem::size_of::<bf_config::gen_pg::DisplayPortProfileMsp>(),
        "displayPortProfileMax7456" => {
            core::mem::size_of::<bf_config::gen_pg::DisplayPortProfileMax7456>()
        }
        "osdCustomTextConfig" => core::mem::size_of::<bf_config::gen_pg::OsdCustomTextConfig>(),
        "serialUartConfig" => core::mem::size_of::<bf_config::gen_pg::SerialUartConfig>(),
        "ppmConfig" => core::mem::size_of::<bf_config::gen_pg::PpmConfig>(),
        "pwmConfig" => core::mem::size_of::<bf_config::gen_pg::PwmConfig>(),
        "pinioConfig" => core::mem::size_of::<bf_config::gen_pg::PinioConfig>(),
        "spektrumConfig" => core::mem::size_of::<bf_config::gen_pg::SpektrumConfig>(),
        "flySkyConfig" => core::mem::size_of::<bf_config::gen_pg::FlySkyConfig>(),
        "rxCc2500SpiConfig" => core::mem::size_of::<bf_config::gen_pg::RxCc2500SpiConfig>(),
        "escSerialConfig" => core::mem::size_of::<bf_config::gen_pg::EscSerialConfig>(),
        "statusLedConfig" => core::mem::size_of::<bf_config::gen_pg::StatusLedConfig>(),
        "tricopterMixerConfig" => core::mem::size_of::<bf_config::gen_pg::TricopterMixerConfig>(),
        _ => panic!("unbekannte Gruppe {name}"),
    }
}

#[test]
fn pg_meta_matches_contracts_and_layout() {
    let index = parse_toml(&contracts_dir().join("index.toml"));
    let entries = get_array(&index, "pg");
    assert_eq!(entries.len(), 98, "98 Gruppen in index.toml");
    assert_eq!(PG_META.len(), 98, "98 Einträge in PG_META");

    let mut expected_offset = 0usize;
    let mut payload_sum = 0usize;
    for (i, entry) in entries.iter().enumerate() {
        let name = get_str(entry, "name");
        let pgn = get_u(entry, "pgn");
        let version = get_u(entry, "version");
        let length = get_u(entry, "length");
        let element_size = get_u(entry, "element_size");
        let reset = get_str(entry, "reset");
        let meta = PG_META.get(i).expect("PG_META-Eintrag");

        assert_eq!(meta.pgn as usize, pgn, "{name}: pgn");
        assert_eq!(meta.version as usize, version, "{name}: version");
        assert_eq!(meta.name, name, "{name}: name");
        assert_eq!(meta.count as usize, length, "{name}: count");
        assert_eq!(meta.elem_size as usize, element_size, "{name}: elem_size");
        assert_eq!(meta.offset as usize, expected_offset, "{name}: offset");

        let contract = parse_toml(&contract_path(&name));
        assert_eq!(get_str(&contract, "name"), name, "{name}: Vertrag-Name");
        assert_eq!(get_u(&contract, "pgn"), pgn, "{name}: Vertrag-pgn");
        assert_eq!(
            get_u(&contract, "version"),
            version,
            "{name}: Vertrag-version"
        );
        assert_eq!(get_u(&contract, "length"), length, "{name}: Vertrag-length");
        assert_eq!(
            get_u(&contract, "element_size"),
            element_size,
            "{name}: Vertrag-element_size"
        );
        assert_eq!(
            get_u(&contract, "total_size"),
            length * element_size,
            "{name}: total_size"
        );
        assert_eq!(get_str(&contract, "reset"), reset, "{name}: Vertrag-reset");

        match reset.as_str() {
            "template" => {
                let expected = decode_hex(&get_str(&contract, "reset_bytes"));
                assert_eq!(expected.len(), length * element_size, "{name}: reset_bytes");
                match meta.reset {
                    ResetKind::Template(bytes) => {
                        assert_eq!(bytes, expected, "{name}: Template-Bytes")
                    }
                    _ => panic!("{name}: reset ist kein Template"),
                }
            }
            "zero" => assert!(matches!(meta.reset, ResetKind::Zero), "{name}: Zero"),
            "function" => assert!(
                matches!(meta.reset, ResetKind::Function),
                "{name}: Function"
            ),
            _ => panic!("{name}: unbekanntes reset {reset}"),
        }

        assert_eq!(
            rust_elem_size(&name),
            element_size,
            "{name}: Grösse der erzeugten Struktur"
        );

        payload_sum += length * element_size;
        expected_offset = align4(expected_offset + length * element_size);
    }

    assert_eq!(payload_sum, 4166, "Summe der Nutzdaten");
    assert_eq!(PG_RAM_SIZE, expected_offset, "PG_RAM_SIZE");
}

#[test]
fn field_offsets_spot_checks() {
    use bf_config::gen_pg::{
        AccelerometerConfig, BlackboxConfig, BoardAlignment, CompassConfig, ControlRateProfiles,
        CustomServoMixers, FailsafeConfig, GpsConfig, GyroConfig, GyroDeviceConfig, MotorConfig,
        OsdConfig, PidProfiles, PilotConfig, RcControlsConfig, TelemetryConfig, UsbDevConfig,
        VtxConfig,
    };

    assert_eq!(std::mem::offset_of!(BoardAlignment, rollDegrees), 0);
    assert_eq!(std::mem::offset_of!(BoardAlignment, pitchDegrees), 4);
    assert_eq!(std::mem::offset_of!(BoardAlignment, yawDegrees), 8);
    assert_eq!(
        std::mem::offset_of!(FailsafeConfig, failsafe_recovery_delay),
        8
    );
    assert_eq!(
        std::mem::offset_of!(FailsafeConfig, failsafe_stick_threshold),
        10
    );
    assert_eq!(std::mem::offset_of!(GyroConfig, gyro_lpf1_static_hz), 4);
    assert_eq!(std::mem::offset_of!(GyroConfig, _pad3), 3);
    assert_eq!(std::mem::offset_of!(GyroConfig, gyro_enabled_bitmask), 35);
    assert_eq!(std::mem::offset_of!(UsbDevConfig, r#type), 0);
    assert_eq!(std::mem::offset_of!(CustomServoMixers, r#box), 6);
    assert_eq!(
        std::mem::offset_of!(AccelerometerConfig, accZero_values_roll),
        4
    );
    assert_eq!(
        std::mem::offset_of!(AccelerometerConfig, accelerometerTrims_values_pitch),
        14
    );
    assert_eq!(
        std::mem::offset_of!(CompassConfig, mag_customAlignment_yaw),
        20
    );
    assert_eq!(
        std::mem::offset_of!(GyroDeviceConfig, customAlignment_pitch),
        10
    );
    assert_eq!(
        std::mem::offset_of!(TelemetryConfig, providers_0_protocol),
        44
    );
    assert_eq!(std::mem::offset_of!(TelemetryConfig, providers_2_baud), 52);
    assert_eq!(std::mem::offset_of!(OsdConfig, timers), 6);
    assert_eq!(std::mem::offset_of!(OsdConfig, profile), 34);
    assert_eq!(std::mem::offset_of!(MotorConfig, dev_ioTags), 8);
    assert_eq!(std::mem::offset_of!(MotorConfig, _pad27), 27);
    assert_eq!(std::mem::offset_of!(PilotConfig, message), 34);
    assert_eq!(
        std::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_power),
        57
    );
    assert_eq!(std::mem::offset_of!(PidProfiles, profileName), 113);
    assert_eq!(std::mem::offset_of!(PidProfiles, spa_center), 170);
    assert_eq!(std::mem::offset_of!(BlackboxConfig, _pad10), 10);
    assert_eq!(
        std::mem::offset_of!(RcControlsConfig, yaw_control_reversed),
        2
    );
    assert_eq!(std::mem::offset_of!(GpsConfig, nmeaCustomCommands), 13);
    assert_eq!(std::mem::offset_of!(GpsConfig, gps_baud), 79);
    assert_eq!(std::mem::offset_of!(ControlRateProfiles, rate_limit), 14);
}
