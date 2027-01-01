// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/config.c und
// src/main/config/config_eeprom.c

use crate::eeprom::{self, Invalid};
use crate::gen_pg::{
    AccelerometerConfig, BlackboxConfig, MotorConfig, SdcardConfig, SystemConfig, PG_META,
};
use crate::pg::Config;
use crate::validate;
use crate::validate_gyro;
use crate::validate_rx;

/// C: `configResetReason_e` in src/main/config/config.h:34.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum ResetReason {
    None = 0,
    Empty = 1,
    Corrupt = 2,
    Version = 3,
    PgMissing = 4,
    PgVersion = 5,
    Board = 6,
    Cli = 7,
    Msp = 8,
    Button = 9,
    Serial = 10,
    PgSize = 11,
}

// C: `CONFIGURATION_STATE_CONFIGURED` in src/main/config/config.h:30.
const CONFIGURATION_STATE_CONFIGURED: u8 = 1;

// C: `BLACKBOX_DEVICE_NONE` und `BLACKBOX_DEVICE_SDCARD` in
// src/main/blackbox/blackbox.h:29-31.
const BLACKBOX_DEVICE_NONE: u8 = 0;
const BLACKBOX_DEVICE_SDCARD: u8 = 2;

// C: `MAX_SUPPORTED_MOTORS` in src/main/target/common_defaults_post.h:434.
const MAX_SUPPORTED_MOTORS: usize = 8;

/// C: `validateAndFixBlackBox` (src/main/config/config.c:759).
/// Wie auf jedem Board mit `USE_FLASHFS` und `USE_SDCARD`: Der Flash-Chip
/// bleibt eingestellt, auch wenn keiner gefunden wurde; die SD-Karte nur,
/// wenn ihr Anschluss eingerichtet ist.
fn validate_blackbox(cfg: &mut Config) {
    let sdcard = cfg.get::<SdcardConfig>().mode != 0;
    let device = cfg.get::<BlackboxConfig>().device;
    if device == BLACKBOX_DEVICE_SDCARD && !sdcard {
        cfg.get_mut::<BlackboxConfig>().device = BLACKBOX_DEVICE_NONE;
    }
}

/// C: `validateAndfixMotorOutputReordering` (src/main/drivers/dshot.c:443).
/// Die Liste muss jede Nummer 0..=7 genau einmal enthalten, sonst 0..=7.
fn validate_motor_output_reordering(cfg: &mut Config) {
    let motor = cfg.get_mut::<MotorConfig>();
    let reordering = &mut motor.dev_motorOutputReordering;

    let mut invalid = false;
    for i in 0..MAX_SUPPORTED_MOTORS {
        if let Some(&v) = reordering.get(i) {
            if v as usize >= MAX_SUPPORTED_MOTORS {
                invalid = true;
                break;
            }
        }
    }

    if !invalid {
        let mut seen = [false; MAX_SUPPORTED_MOTORS];
        for i in 0..MAX_SUPPORTED_MOTORS {
            if let Some(&v) = reordering.get(i) {
                let idx = v as usize;
                if idx < MAX_SUPPORTED_MOTORS {
                    if seen[idx] {
                        invalid = true;
                        break;
                    }
                    seen[idx] = true;
                }
            }
        }
    }

    if invalid {
        for (i, slot) in reordering.iter_mut().enumerate() {
            *slot = i as u8;
        }
    }
}

/// C: `validateAndFixConfig` (src/main/config/config.c:343-350),
/// `accZero`-Teil. Sind die drei Werte nicht alle 0, wird
/// `calibrationCompleted` 1.
fn validate_acc_calibration(cfg: &mut Config) {
    let acc = cfg.get_mut::<AccelerometerConfig>();
    if acc.accZero_values_roll != 0 || acc.accZero_values_pitch != 0 || acc.accZero_values_yaw != 0
    {
        acc.accZero_values_calibrationCompleted = 1;
    }
}

/// C: `validateAndFixConfig` (src/main/config/config.c:214).
/// Ganze Pruefung in der Reihenfolge von C, ein Durchlauf.
pub fn validate_all(cfg: &mut Config, gyro_rate_hz: u32) {
    validate::validate_mixer(cfg);
    validate_rx::validate_rx(cfg);
    validate::validate_pid_profiles(cfg);
    validate_gyro::validate_motor(cfg, false);
    validate_gyro::validate_gyro(cfg, gyro_rate_hz);
    validate_rx::validate_features(cfg, validate_rx::FEATURES_F405);
    validate_rx::validate_modes(cfg);
    validate_rx::validate_outputs(cfg);
    validate::validate_rates(cfg);
    validate::validate_battery_profiles(cfg);
    validate_blackbox(cfg);
    validate_motor_output_reordering(cfg);
    validate_acc_calibration(cfg);
}

/// C: `diagnoseEEPROM` (src/main/config/config_eeprom.c:451).
/// Bildet den `Invalid`-Fehler aus `eeprom.rs` auf Grund und Detail ab.
/// Wie in C entscheidet zuerst das Magic-Byte: Ist es nicht 0xBE, ist der
/// Speicher leer (`Empty`), wenn Version und Magic beide 0xFF oder beide
/// 0x00 sind, sonst `Corrupt`. Erst bei passendem Magic gelten die
/// übrigen `Invalid`-Fälle.
fn diagnose(invalid: Invalid, image: &[u8]) -> (ResetReason, u16) {
    // C: `MAGIC_BE` in src/main/config/config_eeprom.c:60.
    const MAGIC_BE: u8 = 0xBE;
    let magic = image.get(1).copied();
    if magic != Some(MAGIC_BE) {
        let erased = image.first().copied() == magic && matches!(magic, Some(0xFF) | Some(0x00));
        return if erased {
            (ResetReason::Empty, 0)
        } else {
            (ResetReason::Corrupt, 0)
        };
    }
    match invalid {
        Invalid::Version(v) => (ResetReason::Version, v as u16),
        Invalid::Magic | Invalid::Structure | Invalid::Crc => (ResetReason::Corrupt, 0),
    }
}

/// C: `findEEPROM` (src/main/config/config_eeprom.c:408): erster Datensatz
/// der PGN mit Klassifikation SYSTEM. Gibt Version und Nutzdatenlänge
/// zurück. Spiegelt `eeprom::find_record`, das privat ist.
fn find_record(image: &[u8], pgn: u16) -> Option<(u8, usize)> {
    // C: Kopfgrösse und Klassifikationsmaske in config_eeprom.c:63 und :46.
    const RECORD_HEADER_SIZE: usize = 6;
    const CR_CLASSIFICATION_MASK: u8 = 0x3;
    let mut pos = 2usize;
    loop {
        let size_bytes = image.get(pos..pos.checked_add(2)?)?;
        if size_bytes.len() != 2 {
            return None;
        }
        let size = u16::from_le_bytes([size_bytes[0], size_bytes[1]]) as usize;
        if size == 0 {
            return None;
        }
        if size < RECORD_HEADER_SIZE {
            return None;
        }
        let end = pos.checked_add(size)?;
        image.get(pos..end)?;
        let record_pgn = u16::from_le_bytes([*image.get(pos + 2)?, *image.get(pos + 3)?]);
        let version = *image.get(pos + 4)?;
        let flags = *image.get(pos + 5)?;
        if record_pgn == pgn && (flags & CR_CLASSIFICATION_MASK) == 0 {
            return Some((version, size - RECORD_HEADER_SIZE));
        }
        pos = end;
    }
}

/// C: Gruppen-Schleife von `diagnoseEEPROM` (src/main/config/config_eeprom.c:466-477).
/// Erste Gruppe in Registry-Reihenfolge mit anderer Version (`PgVersion`) oder bei
/// Arrays anderer Grösse (`PgSize`); das Detail ist die PGN.
///
/// Abweichung: Eine fehlende Gruppe ist kein Fehler (C: `PgMissing`). Welche Gruppen es
/// gibt, hängt in C von den Schaltern des Baus ab; Rust kennt mehr als der C-Bau fürs
/// gleiche Board. Mit der Regel aus C verlöre jeder Wechsel von C zu Rust alle
/// Einstellungen. Die fehlende Gruppe behält ihre Standardwerte.
fn diagnose_pg_fault(image: &[u8]) -> Option<(ResetReason, u16)> {
    PG_META.iter().find_map(|meta| {
        let (version, data_len) = find_record(image, meta.pgn)?;
        if version != meta.version {
            return Some((ResetReason::PgVersion, meta.pgn));
        }
        let size = usize::from(meta.count) * usize::from(meta.elem_size);
        (meta.count > 1 && data_len != size).then_some((ResetReason::PgSize, meta.pgn))
    })
}

/// C: `resetEEPROM` (src/main/config/config.c:819).
/// `resetConfig` und Grund eintragen. Das Speichern und Markieren
/// uebernimmt der Aufrufer (`prepare_save_unmodified`).
pub fn reset(cfg: &mut Config, reason: ResetReason, detail: u16) {
    cfg.reset_all();
    let system = cfg.get_mut::<SystemConfig>();
    system.configResetReason = reason as u8;
    system.configResetDetail = detail;
}

/// C: `readEEPROM` (src/main/config/config.c:777) mit dem Reset bei Ladefehler
/// aus `init` (src/main/fc/init.c:413-423).
/// Nach dem Einschalten: Abbild laden, pruefen. `true`: Abbild war gueltig.
/// Bei ungueltigem Abbild wird mit dem diagnostizierten Grund zurueckgesetzt;
/// das gilt auch, wenn die Struktur steht, aber eine Gruppe nicht passt
/// (`loadEEPROM` meldet dann Fehlschlag, `init` ruft `resetEEPROMOnLoadFault`).
/// Fehlt nur eine Gruppe, bleibt der Rest gültig, siehe `diagnose_pg_fault`.
pub fn start(cfg: &mut Config, image: &[u8], gyro_rate_hz: u32) -> bool {
    match eeprom::load(image, cfg) {
        Ok(complete) => {
            if let Some((reason, detail)) = (!complete).then(|| diagnose_pg_fault(image)).flatten()
            {
                reset(cfg, reason, detail);
                prepare_save_unmodified(cfg, gyro_rate_hz);
                return false;
            }
            validate_all(cfg, gyro_rate_hz);
            true
        }
        Err(invalid) => {
            let (reason, detail) = diagnose(invalid, image);
            reset(cfg, reason, detail);
            prepare_save_unmodified(cfg, gyro_rate_hz);
            false
        }
    }
}

/// C: `writeEEPROM` (src/main/config/config.c:803).
/// `writeUnmodifiedConfigToEEPROM` ohne das Schreiben: pruefen und als
/// eingerichtet markieren. Danach `eeprom::save`.
pub fn prepare_save(cfg: &mut Config, gyro_rate_hz: u32) {
    cfg.get_mut::<SystemConfig>().configurationState = CONFIGURATION_STATE_CONFIGURED;
    validate_all(cfg, gyro_rate_hz);
}

/// C: `writeUnmodifiedConfigToEEPROM` (src/main/config/config.c:791).
/// Ohne das Schreiben: nur pruefen. Als unveraendert gilt die Konfiguration erst nach `eeprom::save`,
/// sonst schreibt `save` nichts.
pub fn prepare_save_unmodified(cfg: &mut Config, gyro_rate_hz: u32) {
    validate_all(cfg, gyro_rate_hz);
}
