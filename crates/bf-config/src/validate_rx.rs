// SPDX-License-Identifier: GPL-3.0-or-later
//! Empfänger, Funktionen, Schalter und Ausgabegeräte aus
//! `validateAndFixConfig` (`src/main/config/config.c`), in C-Reihenfolge.
//! Aufrufreihenfolge (T-710): `validate_rx`, `validate_features`,
//! `validate_modes`, `validate_outputs`. Nur `cfg.get_mut::<…>()` /
//! `cfg.default_at::<…>()`; keine Panics auf beliebigen Konfigurationsbytes.
//! Ausgelassen: `isSerialConfigValid` / `serialRemovePort` /
//! `serialDropConflictingAssignments` / `serialResetFeatureAssignments`
//! (Schnittstellen, spätere Aufgabe), Softserial-Enable im
//! `configurationState == 0`-Zweig (kein Port im Oracle-Build),
//! `validateAndFixRatesSettings`, Batterieprofile, DisplayPort und Blackbox.

use crate::gen_pg::{
    AdcConfig, BatteryConfig, BeeperDevConfig, EscSensorConfig, FailsafeConfig, FeatureConfig,
    GpsConfig, GyroConfig, MixerConfig, ModeActivationConditions, MotorConfig, OsdConfig, RxConfig,
    RxSpiConfig, SystemConfig, VtxSettingsConfig, VtxTableConfig,
};
use crate::pg::Config;

// `src/main/config/feature.h` (`FEATURE_*`).
pub const FEATURE_RX_PPM: u32 = 1 << 0;
pub const FEATURE_RX_UDP: u32 = 1 << 1;
pub const FEATURE_RX_SERIAL: u32 = 1 << 3;
pub const FEATURE_MOTOR_STOP: u32 = 1 << 4;
pub const FEATURE_SOFTSERIAL: u32 = 1 << 6;
pub const FEATURE_GPS: u32 = 1 << 7;
pub const FEATURE_TELEMETRY: u32 = 1 << 10;
pub const FEATURE_3D: u32 = 1 << 12;
pub const FEATURE_RX_PARALLEL_PWM: u32 = 1 << 13;
pub const FEATURE_RX_MSP: u32 = 1 << 14;
pub const FEATURE_RSSI_ADC: u32 = 1 << 15;
pub const FEATURE_LED_STRIP: u32 = 1 << 16;
pub const FEATURE_OSD: u32 = 1 << 18;
pub const FEATURE_RX_SPI: u32 = 1 << 25;
pub const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// Unterstuetzte Funktionen des Boards JHEF405PRO
/// (`config/feature.c:featuresSupportedByBuild`).
pub const FEATURES_F405: u32 = 0x1877_f7bd;

// `src/main/config/config.c` / `src/main/rx/rx.h`.
const RX_MIN_CHECK_MAX: u16 = 1999;
const RX_MIN_CHECK_DEFAULT: u16 = 1050;
const RX_MAX_CHECK_DEFAULT: u16 = 1900;
const RX_MIN_USEC: u16 = 885;
const RX_MAX_USEC: u16 = 2115;

// `src/main/config/feature.h`: Standard-Empfaenger (`USE_SERIALRX`).
const DEFAULT_RX_FEATURE: u32 = FEATURE_RX_SERIAL;

// `src/main/drivers/motor_types.h`.
const MOTOR_PROTOCOL_BRUSHED: u8 = 4;
const MOTOR_PROTOCOL_DRONECAN: u8 = 11;

// `src/main/io/gps.h`: `GPS_MSP`, `GPS_VIRTUAL`, `GPS_DRONECAN` brauchen
// keinen seriellen Port (`GPS_PROVIDER_REQUIRES_NO_SERIAL_PORT`).
const GPS_MSP: u8 = 2;
const GPS_VIRTUAL: u8 = 3;
const GPS_DRONECAN: u8 = 4;
const SERIAL_PORT_NONE: i8 = -1;

// `src/main/sensors/voltage.h` / `src/main/sensors/current.h`.
const VOLTAGE_METER_ADC: u8 = 1;
const CURRENT_METER_ADC: u8 = 1;

// `src/main/drivers/accgyro/accgyro.h`, mit `USE_GYRO_DLPF_EXPERIMENTAL`.
const GYRO_HARDWARE_LPF_COUNT: u8 = 4;
const GYRO_HARDWARE_LPF_NORMAL: u8 = 0;

// `src/main/flight/failsafe.h`.
const FAILSAFE_PROCEDURE_DROP_IT: u8 = 1;
const FAILSAFE_PROCEDURE_GPS_RESCUE: u8 = 2;
const FAILSAFE_PROCEDURE_COUNT: u8 = 3;

// `src/main/flight/mixer.h`: `MIXER_FLYING_WING`, `MIXER_AIRPLANE`,
// `MIXER_CUSTOM_AIRPLANE`.
const MIXER_FLYING_WING: u8 = 8;
const MIXER_AIRPLANE: u8 = 14;
const MIXER_CUSTOM_AIRPLANE: u8 = 24;

// `src/main/fc/rc_modes.h`.
const BOXARM: u8 = 0;
const BOXGPSRESCUE: u8 = 10;
const BOXMSPOVERRIDE: u8 = 44;
const NON_AUX_CHANNEL_COUNT: u8 = 4;

// `src/main/rx/rx_spi.h`.
const RX_SPI_FRSKY_D: u8 = 8;

// `src/main/osd/osd.h`.
const OSD_TIMER_SRC_COUNT: u16 = 5;
const OSD_TIMER_PREC_COUNT: u16 = 3;

// `src/main/config/config.h`: `CONFIGURATION_STATE_UNCONFIGURED`.
const CONFIGURATION_STATE_UNCONFIGURED: u8 = 0;

fn feature_is_configured(cfg: &Config, mask: u32) -> bool {
    cfg.get::<FeatureConfig>().enabledFeatures & mask != 0
}

fn feature_enable(cfg: &mut Config, mask: u32) {
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= mask;
}

fn feature_disable(cfg: &mut Config, mask: u32) {
    cfg.get_mut::<FeatureConfig>().enabledFeatures &= !mask;
}

fn gps_provider_requires_no_serial_port(provider: u8) -> bool {
    provider == GPS_MSP || provider == GPS_VIRTUAL || provider == GPS_DRONECAN
}

fn mixer_mode_is_fixed_wing(mixer_mode: u8) -> bool {
    mixer_mode == MIXER_FLYING_WING
        || mixer_mode == MIXER_AIRPLANE
        || mixer_mode == MIXER_CUSTOM_AIRPLANE
}

fn is_motor_protocol_dronecan(cfg: &Config) -> bool {
    cfg.get::<MotorConfig>().dev_motorProtocol == MOTOR_PROTOCOL_DRONECAN
}

/// C: `isModeActivationConditionPresent` (src/main/fc/rc_modes.c) mit
/// `IS_RANGE_USABLE`: `startStep < endStep`.
pub fn is_mode_activation_condition_present(cfg: &Config, mode_id: u8) -> bool {
    for i in 0..cfg.count::<ModeActivationConditions>() {
        let mac = cfg.get_at::<ModeActivationConditions>(i);
        if mac.modeId == mode_id && (mac.range_startStep < mac.range_endStep || mac.linkedTo != 0) {
            return true;
        }
    }
    false
}

fn is_mode_activation_condition_linked(cfg: &Config, mode_id: u8) -> bool {
    for i in 0..cfg.count::<ModeActivationConditions>() {
        let mac = cfg.get_at::<ModeActivationConditions>(i);
        if mac.modeId == mode_id && mac.linkedTo != 0 {
            return true;
        }
    }
    false
}

// `src/main/fc/rc_modes.c:removeModeActivationCondition` (gleiche
// Verschiebung und `offset`-Logik).
fn remove_mode_activation_condition(cfg: &mut Config, mode_id: u8) {
    let count = cfg.count::<ModeActivationConditions>();
    let mut offset = 0usize;
    for i in 0..count {
        if cfg.get_at::<ModeActivationConditions>(i).modeId == mode_id && offset == 0 {
            offset += 1;
        }
        if offset != 0 {
            while i + offset < count
                && cfg.get_at::<ModeActivationConditions>(i + offset).modeId == mode_id
            {
                offset += 1;
            }
            if i + offset < count {
                let replacement = *cfg.get_at::<ModeActivationConditions>(i + offset);
                *cfg.get_at_mut::<ModeActivationConditions>(i) = replacement;
            } else {
                *cfg.get_at_mut::<ModeActivationConditions>(i) = ModeActivationConditions {
                    modeId: 0,
                    auxChannelIndex: 0,
                    range_startStep: 0,
                    range_endStep: 0,
                    modeLogic: 0,
                    linkedTo: 0,
                };
            }
        }
    }
}

/// Empfaengergrenzen und GPS ohne Port (`config.c:240-275`).
pub fn validate_rx(cfg: &mut Config) {
    {
        let rx = cfg.get_mut::<RxConfig>();
        if rx.mincheck > RX_MIN_CHECK_MAX {
            rx.mincheck = RX_MIN_CHECK_MAX;
        }
    }
    {
        let rx = cfg.get_mut::<RxConfig>();
        if rx.mincheck >= rx.maxcheck {
            rx.mincheck = RX_MIN_CHECK_DEFAULT;
            rx.maxcheck = RX_MAX_CHECK_DEFAULT;
        }
    }
    {
        let rx = cfg.get_mut::<RxConfig>();
        if rx.rx_min_usec >= rx.rx_max_usec {
            rx.rx_min_usec = RX_MIN_USEC;
            rx.rx_max_usec = RX_MAX_USEC;
        }
    }

    // `isSerialConfigValid` / `serialDropConflictingAssignments` /
    // `serialResetFeatureAssignments` / `configResetReason` (Schnittstellen,
    // nicht portiert).
    {
        let gps = cfg.get::<GpsConfig>();
        let provider = gps.provider;
        let gps_uart = gps.gps_uart;
        // `serialRemovePort(gpsSerial)` bei Provider ohne Port und gesetzt.
        if !gps_provider_requires_no_serial_port(provider) && gps_uart == SERIAL_PORT_NONE {
            feature_disable(cfg, FEATURE_GPS);
        }
    }
}

/// Funktionen (`config.c:340-480`): Standard-Empfaenger, Exklusivitaet,
/// RSSI, GPS-Rescue, ESC-Sensor, ADC-Freigaben, Gyro-LPF, `supported`,
/// unkonfiguriert.
pub fn validate_features(cfg: &mut Config, supported: u32) {
    // `config.c:322`: 3D gibt es nicht mit Bürstenmotoren. Steht in C vor den Features.
    if cfg.get::<MotorConfig>().dev_motorProtocol == MOTOR_PROTOCOL_BRUSHED {
        feature_disable(cfg, FEATURE_3D);
    }

    let has_configured_rx_feature = feature_is_configured(cfg, FEATURE_RX_PARALLEL_PWM)
        || feature_is_configured(cfg, FEATURE_RX_PPM)
        || feature_is_configured(cfg, FEATURE_RX_SERIAL)
        || feature_is_configured(cfg, FEATURE_RX_MSP)
        || feature_is_configured(cfg, FEATURE_RX_SPI);
    // `ENABLE_RX_UDP` ist 0: `FEATURE_RX_UDP` zaehlt nicht.
    if !has_configured_rx_feature {
        feature_enable(cfg, DEFAULT_RX_FEATURE);
    }

    if feature_is_configured(cfg, FEATURE_RX_PPM) {
        feature_disable(
            cfg,
            FEATURE_RX_SERIAL
                | FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_MSP
                | FEATURE_RX_SPI
                | FEATURE_RX_UDP,
        );
    }
    if feature_is_configured(cfg, FEATURE_RX_MSP) {
        feature_disable(
            cfg,
            FEATURE_RX_SERIAL
                | FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_PPM
                | FEATURE_RX_SPI
                | FEATURE_RX_UDP,
        );
    }
    if feature_is_configured(cfg, FEATURE_RX_SERIAL) {
        feature_disable(
            cfg,
            FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_MSP
                | FEATURE_RX_PPM
                | FEATURE_RX_SPI
                | FEATURE_RX_UDP,
        );
    }
    if feature_is_configured(cfg, FEATURE_RX_SPI) {
        feature_disable(
            cfg,
            FEATURE_RX_SERIAL
                | FEATURE_RX_PARALLEL_PWM
                | FEATURE_RX_PPM
                | FEATURE_RX_MSP
                | FEATURE_RX_UDP,
        );
    }
    if feature_is_configured(cfg, FEATURE_RX_PARALLEL_PWM) {
        feature_disable(
            cfg,
            FEATURE_RX_SERIAL | FEATURE_RX_MSP | FEATURE_RX_PPM | FEATURE_RX_SPI | FEATURE_RX_UDP,
        );
    }

    if feature_is_configured(cfg, FEATURE_RSSI_ADC) {
        let rx = cfg.get_mut::<RxConfig>();
        rx.rssi_channel = 0;
        rx.rssi_src_frame_errors = 0;
    } else if cfg.get::<RxConfig>().rssi_channel != 0
        || feature_is_configured(cfg, FEATURE_RX_PPM)
        || feature_is_configured(cfg, FEATURE_RX_PARALLEL_PWM)
    {
        cfg.get_mut::<RxConfig>().rssi_src_frame_errors = 0;
    }

    // `USE_GPS_RESCUE` und `USE_GPS` sind aktiv, `USE_WING` ist aus:
    // die Bedingung ist `FEATURE_3D || !FEATURE_GPS || Festfluegel`.
    if feature_is_configured(cfg, FEATURE_3D)
        || !feature_is_configured(cfg, FEATURE_GPS)
        || mixer_mode_is_fixed_wing(cfg.get::<MixerConfig>().mixerMode)
    {
        let procedure = cfg.get::<FailsafeConfig>().failsafe_procedure;
        if procedure == FAILSAFE_PROCEDURE_GPS_RESCUE || procedure >= FAILSAFE_PROCEDURE_COUNT {
            cfg.get_mut::<FailsafeConfig>().failsafe_procedure = FAILSAFE_PROCEDURE_DROP_IT;
        }
        if is_mode_activation_condition_present(cfg, BOXGPSRESCUE) {
            remove_mode_activation_condition(cfg, BOXGPSRESCUE);
        }
    }

    // `USE_ESC_SENSOR`: nur ein serieller Sensor braucht einen Port.
    if cfg.get::<EscSensorConfig>().esc_sensor_uart == SERIAL_PORT_NONE
        && !is_motor_protocol_dronecan(cfg)
    {
        feature_disable(cfg, FEATURE_ESC_SENSOR);
    }

    // `USE_ADC` (Oracle-Build aus; hier immer, wie im C-Port).
    let vbat_enabled = cfg.get::<BatteryConfig>().voltageMeterSource == VOLTAGE_METER_ADC;
    let current_enabled = cfg.get::<BatteryConfig>().currentMeterSource == CURRENT_METER_ADC;
    let mut rssi_enabled = feature_is_configured(cfg, FEATURE_RSSI_ADC);
    // `USE_RX_SPI`: FrSky-D-SPI liefert RSSI als A2.
    if feature_is_configured(cfg, FEATURE_RX_SPI)
        && cfg.get::<RxSpiConfig>().rx_spi_protocol == RX_SPI_FRSKY_D
    {
        rssi_enabled = true;
    }
    {
        let adc = cfg.get_mut::<AdcConfig>();
        adc.vbat_enabled = vbat_enabled as u8;
        adc.current_enabled = current_enabled as u8;
        adc.rssi_enabled = rssi_enabled as u8;
    }

    if cfg.get::<GyroConfig>().gyro_hardware_lpf >= GYRO_HARDWARE_LPF_COUNT {
        cfg.get_mut::<GyroConfig>().gyro_hardware_lpf = GYRO_HARDWARE_LPF_NORMAL;
    }

    feature_disable(cfg, !supported);

    if cfg.get::<SystemConfig>().configurationState == CONFIGURATION_STATE_UNCONFIGURED {
        // Softserial-Enable uebersprungen (kein Port im Oracle-Build).
        feature_enable(
            cfg,
            (FEATURE_TELEMETRY | FEATURE_OSD | FEATURE_LED_STRIP) & supported,
        );
    }
}

/// Schalter (`config.c:449-458`, `565-592`): `linkedTo`-Entfernung,
/// MSP-Override.
/// C-COMPAT(F-022): Das Löschen verschiebt die Liste, der nachgerückte Eintrag wird
/// in diesem Lauf nicht geprüft. Erst ein weiterer Lauf entfernt ihn.
pub fn validate_modes(cfg: &mut Config) {
    for i in 0..cfg.count::<ModeActivationConditions>() {
        let mac = cfg.get_at::<ModeActivationConditions>(i);
        if mac.linkedTo != 0
            && (mac.modeId == BOXARM || is_mode_activation_condition_linked(cfg, mac.linkedTo))
        {
            remove_mode_activation_condition(cfg, mac.modeId);
        }
    }

    if cfg.get::<RxConfig>().msp_override_channels_mask == 0 {
        remove_mode_activation_condition(cfg, BOXMSPOVERRIDE);
    }
    for i in 0..cfg.count::<ModeActivationConditions>() {
        let mac = cfg.get_at::<ModeActivationConditions>(i);
        // In C waere `1 << (aux + 4)` fuer `aux >= 28` undefiniert;
        // Rust ueberspringt den Eintrag.
        if mac.modeId == BOXMSPOVERRIDE && mac.auxChannelIndex < 28 {
            let bit = 1u32 << (mac.auxChannelIndex + NON_AUX_CHANNEL_COUNT);
            if cfg.get::<RxConfig>().msp_override_channels_mask & bit != 0 {
                cfg.get_mut::<RxConfig>().msp_override_channels_mask &= !bit;
            }
        }
    }
}

/// Ausgabegeräte (`config.c:484-545`): Pieperfrequenz, OSD-Uhren, VTX.
/// Pieper-Flags und Motorprotokoll prüft `validate_gyro::validate_motor`,
/// die Umordnung der Motoren `setup.rs` (T-710).
pub fn validate_outputs(cfg: &mut Config) {
    // `ioTag` 0 hat nie einen Timer. Andere Pins ohne Timer kennt diese Schicht nicht.
    let beeper = cfg.get_mut::<BeeperDevConfig>();
    if beeper.ioTag == 0 {
        beeper.frequency = 0;
    }

    if let Some(default) = cfg.default_at::<OsdConfig>(0) {
        let osd = cfg.get_mut::<OsdConfig>();
        for (t, d) in osd.timers.iter_mut().zip(default.timers) {
            if (*t & 0x0F) >= OSD_TIMER_SRC_COUNT || ((*t >> 4) & 0x0F) >= OSD_TIMER_PREC_COUNT {
                *t = d;
            }
        }
    }

    // `USE_VTX_COMMON` / `USE_VTX_TABLE`.
    let table = cfg.get::<VtxTableConfig>();
    let (bands, channels, power_levels) = (table.bands, table.channels, table.powerLevels);
    let vtx = cfg.get_mut::<VtxSettingsConfig>();
    if vtx.channel > channels {
        vtx.channel = 0;
        if vtx.band > 0 {
            vtx.freq = 0;
        }
    }
    if vtx.band > bands {
        vtx.band = 0;
        vtx.freq = 0;
    }
    if vtx.power > power_levels {
        vtx.power = 0;
    }
}
