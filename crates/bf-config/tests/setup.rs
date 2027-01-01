// SPDX-License-Identifier: GPL-3.0-or-later
//! `setup.rs` (T-710): Laden, Pruefen, Zuruecksetzen, Speichern.
//!
//! Tests:
//! - `start` mit gueltigem, beschädigtem und leerem Abbild
//! - `reset` setzt Grund und Detail
//! - `prepare_save` setzt `configurationState` auf 1
//! - `prepare_save_unmodified` prueft nur
//! - `validate_all` zweimal gegen C fuer 50 zufaellige Konfigurationen

use std::mem::offset_of;

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::eeprom;
use bf_config::gen_pg::{
    AccelerometerConfig, BlackboxConfig, FeatureConfig, GyroConfig, MotorConfig, PidConfig,
    RxConfig, SdcardConfig, SystemConfig, PG_META,
};
use bf_config::pg::Config;
use bf_config::setup::{
    prepare_save, prepare_save_unmodified, reset, start, validate_all, ResetReason,
};
use bf_hal_api::storage::Storage;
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

    fn u16(&mut self) -> u16 {
        self.next() as u16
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

/// Speicher im RAM: `begin` loescht auf 0xFF.
struct RamStorage {
    data: Vec<u8>,
}

impl RamStorage {
    fn erased(size: usize) -> Self {
        Self {
            data: vec![0xFF; size],
        }
    }
}

impl Storage for RamStorage {
    type Error = ();

    fn image(&self) -> &[u8] {
        &self.data
    }

    fn begin(&mut self) -> Result<(), Self::Error> {
        self.data.fill(0xFF);
        Ok(())
    }

    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        let end = offset + 4;
        let Some(slot) = self.data.get_mut(offset..end) else {
            return Err(());
        };
        slot.copy_from_slice(&word.to_le_bytes());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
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

fn read_i16(bytes: &[u8], offset: usize) -> i16 {
    read_u16(bytes, offset) as i16
}

fn random_config(rng: &mut Rng) -> Config {
    let mut cfg = test_config();

    // Motor: Protokoll und Umordnung zufaellig.
    let motor = cfg.get_mut::<MotorConfig>();
    motor.dev_motorProtocol = rng.below(12) as u8;
    motor.dev_useContinuousUpdate = rng.below(2) as u8;
    motor.dev_useDshotTelemetry = rng.below(2) as u8;
    motor.dev_useDshotBitbang = rng.below(3) as u8;
    motor.dev_useBurstDshot = rng.below(2) as u8;
    for i in 0..8 {
        motor.dev_motorOutputReordering[i] = rng.below(10) as u8;
    }

    // Gyro: Filterwerte an den Grenzen.
    let gyro = cfg.get_mut::<GyroConfig>();
    gyro.gyro_lpf1_static_hz = match rng.below(4) {
        0 => 0,
        1 => 1000,
        2 => 1001,
        _ => rng.u16(),
    };
    gyro.gyro_soft_notch_hz_1 = rng.u16();
    gyro.gyro_soft_notch_cutoff_1 = rng.u16();

    // Features: zufaellig, aber nur C-sichere Bits.
    let mut features = 0u32;
    for bit in [
        1 << 3,  // FEATURE_RX_SERIAL
        1 << 7,  // FEATURE_GPS
        1 << 10, // FEATURE_TELEMETRY
        1 << 12, // FEATURE_3D
        1 << 14, // FEATURE_RX_MSP
        1 << 16, // FEATURE_LED_STRIP
        1 << 27, // FEATURE_ESC_SENSOR
    ] {
        if rng.below(2) == 0 {
            features |= bit;
        }
    }
    cfg.get_mut::<FeatureConfig>().enabledFeatures = features;

    // System: Profilindizes und configurationState.
    let system = cfg.get_mut::<SystemConfig>();
    system.pidProfileIndex = rng.below(6) as u8;
    system.activeRateProfile = rng.below(6) as u8;
    system.activeBatteryProfile = rng.below(6) as u8;
    system.configurationState = match rng.below(3) {
        0 => 0,
        1 => 1,
        _ => 2,
    };

    // PidConfig: pid_process_denom.
    cfg.get_mut::<PidConfig>().pid_process_denom = rng.below(20) as u8;

    // Akku-Profil: Spannungen an den Grenzen.
    for i in 0..cfg.count::<bf_config::gen_pg::BatteryProfiles>() {
        let profile = cfg.get_at_mut::<bf_config::gen_pg::BatteryProfiles>(i);
        profile.vbatmincellvoltage = match rng.below(4) {
            0 => 330,
            1 => 430,
            _ => rng.u16(),
        };
        profile.vbatmaxcellvoltage = match rng.below(4) {
            0 => 330,
            1 => 430,
            _ => rng.u16(),
        };
    }

    // Accelerometer: accZero-Werte.
    let acc = cfg.get_mut::<AccelerometerConfig>();
    acc.accZero_values_roll = rng.u16() as i16;
    acc.accZero_values_pitch = rng.u16() as i16;
    acc.accZero_values_yaw = rng.u16() as i16;
    acc.accZero_values_calibrationCompleted = 0;

    // Blackbox: Geraet.
    cfg.get_mut::<BlackboxConfig>().device = rng.below(4) as u8;

    // RxConfig: mincheck/maxcheck.
    let rx = cfg.get_mut::<RxConfig>();
    rx.mincheck = match rng.below(4) {
        0 => 1999,
        1 => 2000,
        _ => rng.u16(),
    };
    rx.maxcheck = match rng.below(4) {
        0 => 1050,
        1 => 1900,
        _ => rng.u16(),
    };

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

#[test]
fn start_valid_image_returns_true() {
    // Gueltiges Abbild: speichern, dann laden.
    let mut cfg = Config::with_board(&JHEF405PRO);
    let mut st = RamStorage::erased(16384);
    assert!(eeprom::save(&mut st, &mut cfg).is_ok());

    let mut loaded = Config::new();
    let valid = start(&mut loaded, st.image(), 8000);
    assert!(valid, "gueltiges Abbild muss true liefern");
}

#[test]
fn start_empty_image_resets_with_empty_reason() {
    let st = RamStorage::erased(16384);
    // Leeres (0xFF) Abbild.
    let mut cfg = Config::new();
    let valid = start(&mut cfg, st.image(), 8000);
    assert!(!valid, "leeres Abbild muss false liefern");
    let system = cfg.get::<SystemConfig>();
    assert_eq!(
        system.configResetReason,
        ResetReason::Empty as u8,
        "leerer Speicher muss Empty als Grund haben"
    );
}

#[test]
fn start_corrupt_image_resets_with_corrupt_reason() {
    // Gueltiges Abbild erzeugen und dann ein Byte Veraendern (CRC bricht).
    let mut cfg = Config::with_board(&JHEF405PRO);
    let mut st = RamStorage::erased(16384);
    assert!(eeprom::save(&mut st, &mut cfg).is_ok());
    let mut corrupted = st.image().to_vec();
    // Ein Byte im Nutzdatenbereich veraendern.
    if let Some(byte) = corrupted.get_mut(100) {
        *byte ^= 0xFF;
    }

    let mut loaded = Config::new();
    let valid = start(&mut loaded, &corrupted, 8000);
    assert!(!valid, "beschaedigtes Abbild muss false liefern");
    let system = loaded.get::<SystemConfig>();
    assert_eq!(
        system.configResetReason,
        ResetReason::Corrupt as u8,
        "CRC-Fehler muss Corrupt als Grund haben"
    );
}

#[test]
fn start_wrong_version_resets_with_version_reason() {
    // Gueltiges Abbild erzeugen und die Version veraendern.
    let mut cfg = Config::with_board(&JHEF405PRO);
    let mut st = RamStorage::erased(16384);
    assert!(eeprom::save(&mut st, &mut cfg).is_ok());
    let mut wrong_version = st.image().to_vec();
    wrong_version[0] = 0xFF; // EEPROM_CONF_VERSION ist 178

    let mut loaded = Config::new();
    let valid = start(&mut loaded, &wrong_version, 8000);
    assert!(!valid, "falsche Version muss false liefern");
    let system = loaded.get::<SystemConfig>();
    assert_eq!(
        system.configResetReason,
        ResetReason::Version as u8,
        "falsche Version muss Version als Grund haben"
    );
    assert_eq!(system.configResetDetail, 0xFF);
}

#[test]
fn reset_sets_reason_and_detail() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    reset(&mut cfg, ResetReason::Cli, 42);
    let system = cfg.get::<SystemConfig>();
    assert_eq!(system.configResetReason, ResetReason::Cli as u8);
    assert_eq!(system.configResetDetail, 42);
}

#[test]
fn prepare_save_sets_configuration_state() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<SystemConfig>().configurationState = 0;
    prepare_save(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<SystemConfig>().configurationState,
        1,
        "prepare_save muss configurationState auf 1 setzen"
    );
    assert!(
        cfg.is_dirty(),
        "bis zum Schreiben bleibt die Änderung offen"
    );
}

#[test]
fn prepare_save_unmodified_does_not_set_configuration_state() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<SystemConfig>().configurationState = 0;
    prepare_save_unmodified(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<SystemConfig>().configurationState,
        0,
        "prepare_save_unmodified darf configurationState nicht aendern"
    );
    assert!(
        cfg.is_dirty(),
        "bis zum Schreiben bleibt die Änderung offen"
    );
}

#[test]
fn acc_calibration_sets_completed_when_values_nonzero() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let acc = cfg.get_mut::<AccelerometerConfig>();
    acc.accZero_values_roll = 0;
    acc.accZero_values_pitch = 0;
    acc.accZero_values_yaw = 0;
    acc.accZero_values_calibrationCompleted = 0;
    validate_all(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<AccelerometerConfig>()
            .accZero_values_calibrationCompleted,
        0,
        "bei allen Null-Werten bleibt calibrationCompleted 0"
    );

    let mut cfg = Config::with_board(&JHEF405PRO);
    let acc = cfg.get_mut::<AccelerometerConfig>();
    acc.accZero_values_roll = 100;
    acc.accZero_values_pitch = 0;
    acc.accZero_values_yaw = 0;
    acc.accZero_values_calibrationCompleted = 0;
    validate_all(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<AccelerometerConfig>()
            .accZero_values_calibrationCompleted,
        1,
        "bei nicht-null Wert muss calibrationCompleted 1 werden"
    );
}

#[test]
fn motor_output_reordering_resets_invalid_lists() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let motor = cfg.get_mut::<MotorConfig>();
    // Doppelte Nummer: ungueltig.
    motor.dev_motorOutputReordering = [0, 0, 2, 3, 4, 5, 6, 7];
    validate_all(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorOutputReordering,
        [0, 1, 2, 3, 4, 5, 6, 7],
        "doppelte Nummer muss auf 0..=7 zurueckgesetzt werden"
    );

    let mut cfg = Config::with_board(&JHEF405PRO);
    let motor = cfg.get_mut::<MotorConfig>();
    // Wert ausserhalb 0..=7: ungueltig.
    motor.dev_motorOutputReordering = [0, 1, 2, 3, 4, 5, 6, 8];
    validate_all(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorOutputReordering,
        [0, 1, 2, 3, 4, 5, 6, 7],
        "Wert > 7 muss auf 0..=7 zurueckgesetzt werden"
    );

    let mut cfg = Config::with_board(&JHEF405PRO);
    let motor = cfg.get_mut::<MotorConfig>();
    // Gueltige Permutation: unveraendert.
    motor.dev_motorOutputReordering = [7, 6, 5, 4, 3, 2, 1, 0];
    validate_all(&mut cfg, 8000);
    assert_eq!(
        cfg.get::<MotorConfig>().dev_motorOutputReordering,
        [7, 6, 5, 4, 3, 2, 1, 0],
        "gueltige Permutation muss unveraendert bleiben"
    );
}

/// Nach `config.c:759-776` mit `USE_FLASHFS` und `USE_SDCARD` wie auf den Boards. Das Oracle hat beides nicht, darum
/// stehen die erwarteten Werte hier.
#[test]
fn blackbox_device_survives_saving() {
    // (Gerät, Betriebsart der SD-Karte, danach)
    for (device, sdcard, want) in [
        (0, 0, 0),
        (1, 0, 1),
        (1, 1, 1),
        (2, 0, 0),
        (2, 1, 2),
        (3, 0, 3),
    ] {
        let mut cfg = Config::with_board(&JHEF405PRO);
        cfg.get_mut::<BlackboxConfig>().device = device;
        cfg.get_mut::<SdcardConfig>().mode = sdcard;
        validate_all(&mut cfg, 8000);
        assert_eq!(
            cfg.get::<BlackboxConfig>().device,
            want,
            "Gerät {device}, SD-Karte {sdcard}"
        );
    }
}

#[test]
fn validate_all_matches_c_on_50_random_configs() {
    let mut rng = Rng::new(1);
    let mut changes = 0;

    for _ in 0..50 {
        let input = random_config(&mut rng);
        let mut rust = copy_config(&input);

        // Erste Pruefung.
        validate_all(&mut rust, 8000);
        // Zweite Pruefung (F-022: verknüpfte Schalter ruecken nach).
        validate_all(&mut rust, 8000);

        // C: einzelne Schritte statt fc.boot, wie in validate_rx.rs.
        let fc = Fc::new();
        fc.set_defaults(&Config::with_board(&JHEF405PRO));
        fc.call("initPhase1");
        fc.set_config(&input);
        fc.call("writeUnmodifiedConfigToEEPROM");
        // Gyrotakt wie nach der Erkennung: `gyroInit` (`initPhase3`) setzt
        // `gyro.sampleRateHz`, das erste Feld von `gyro_t` (gyro.h). Erst
        // danach prueft C mit 8000 Hz, wie `validate_all(&mut rust, 8000)`.
        // Ohne diesen Schritt waere `gyro.sampleRateHz` 0 und C wuerde den
        // Takt-Teil von `validateAndFixGyroConfig` ueberspringen.
        fc.write("gyro", 8000u16);
        // SAFETY: Signatur aus config/config.h.
        assert!(unsafe { fc.func::<extern "C" fn() -> bool>("readEEPROM")() });

        // Vergleich der Gruppen, die validate_all bearbeitet.
        // Bekannte Unterschiede (mit Begruendung):
        // - ADC (510): Oracle-Build hat USE_ADC aus
        // - Features (19): Oracle-Build hat andere unterstuetzte Features
        // - Raten 0 (12): rcRates 0 -> 1 (F-017)
        // - Schnittstellen (13): nicht portiert

        let motor = fc.pg(6).expect("MotorConfig fehlt in C");
        let gyro = fc.pg(10).expect("GyroConfig fehlt in C");
        let pid = fc.pg(504).expect("PidConfig fehlt in C");
        let system = fc.pg(18).expect("SystemConfig fehlt in C");
        let acc = fc.pg(35).expect("AccelerometerConfig fehlt in C");
        let rx = fc.pg(24).expect("RxConfig fehlt in C");

        // MotorConfig: dev_motorOutputReordering (Offset 19, 8 Bytes).
        let rust_reordering = rust.get::<MotorConfig>().dev_motorOutputReordering;
        let c_reordering: [u8; 8] = {
            let mut arr = [0u8; 8];
            for (i, slot) in arr.iter_mut().enumerate() {
                *slot = read_u8(
                    &motor,
                    offset_of!(MotorConfig, dev_motorOutputReordering) + i,
                );
            }
            arr
        };
        assert_eq!(
            rust_reordering, c_reordering,
            "motorOutputReordering weicht ab"
        );

        // GyroConfig: gyro_lpf1_static_hz.
        assert_eq!(
            rust.get::<GyroConfig>().gyro_lpf1_static_hz,
            read_u16(&gyro, offset_of!(GyroConfig, gyro_lpf1_static_hz)),
            "gyro_lpf1_static_hz weicht ab"
        );

        // PidConfig: pid_process_denom.
        assert_eq!(
            rust.get::<PidConfig>().pid_process_denom,
            read_u8(&pid, offset_of!(PidConfig, pid_process_denom)),
            "pid_process_denom weicht ab"
        );

        // SystemConfig: Profilindizes.
        assert_eq!(
            rust.get::<SystemConfig>().pidProfileIndex,
            read_u8(&system, offset_of!(SystemConfig, pidProfileIndex)),
            "pidProfileIndex weicht ab"
        );
        assert_eq!(
            rust.get::<SystemConfig>().activeRateProfile,
            read_u8(&system, offset_of!(SystemConfig, activeRateProfile)),
            "activeRateProfile weicht ab"
        );
        assert_eq!(
            rust.get::<SystemConfig>().activeBatteryProfile,
            read_u8(&system, offset_of!(SystemConfig, activeBatteryProfile)),
            "activeBatteryProfile weicht ab"
        );

        // AccelerometerConfig: accZero_values_calibrationCompleted.
        assert_eq!(
            rust.get::<AccelerometerConfig>()
                .accZero_values_calibrationCompleted,
            read_i16(
                &acc,
                offset_of!(AccelerometerConfig, accZero_values_calibrationCompleted)
            ),
            "accZero_values_calibrationCompleted weicht ab"
        );

        // RxConfig: mincheck/maxcheck.
        assert_eq!(
            rust.get::<RxConfig>().mincheck,
            read_u16(&rx, offset_of!(RxConfig, mincheck)),
            "mincheck weicht ab"
        );
        assert_eq!(
            rust.get::<RxConfig>().maxcheck,
            read_u16(&rx, offset_of!(RxConfig, maxcheck)),
            "maxcheck weicht ab"
        );

        // Zaehlen, ob sich etwas geaendert hat.
        if rust.get::<MotorConfig>().dev_motorOutputReordering
            != input.get::<MotorConfig>().dev_motorOutputReordering
        {
            changes += 1;
        }
    }

    assert!(
        changes > 0,
        "motorOutputReordering-Aenderung nicht getroffen"
    );
}

#[test]
fn validate_all_converges_on_random_bytes() {
    // F-022: verknuepfte Schalter ruecken nach; ein zweiter Lauf kann
    // noch etwas aendern. Hier wird bis zum Fixpunkt iteriert.
    let mut rng = Rng::new(2);
    for _ in 0..500 {
        let mut cfg = Config::with_board(&JHEF405PRO);
        for idx in 0..PG_META.len() {
            rng.bytes(cfg.bytes_mut(idx));
        }
        let mut converged = false;
        for _ in 0..25 {
            let snapshot: Vec<Vec<u8>> = (0..PG_META.len())
                .map(|idx| cfg.bytes(idx).to_vec())
                .collect();
            validate_all(&mut cfg, 8000);
            if (0..PG_META.len()).all(|idx| cfg.bytes(idx) == snapshot[idx]) {
                converged = true;
                break;
            }
        }
        assert!(converged, "kein Fixpunkt nach 25 Laeufen");
    }
}

// --- Gegenpruefung T-4710: Beweistests gegen das C-Original ---

/// Pflanzt `image` in das EEPROM des C-Oracle (`eepromData`, EEPROM_SIZE 32768).
fn c_plant(fc: &Fc, image: &[u8]) {
    let ptr = fc.addr("eepromData") as *mut u8;
    // SAFETY: `eepromData` ist das EEPROM des C-Builds (32768 Byte, SITL/target.h:70)
    // und lebt so lange wie die Bibliothek.
    unsafe {
        std::ptr::write_bytes(ptr, 0xFF, 32768);
        std::ptr::copy_nonoverlapping(image.as_ptr(), ptr, image.len());
    }
}

/// C: `diagnoseEEPROM` (src/main/config/config_eeprom.c:451) auf dem gepflanzten
/// Abbild. Liefert (Grund, Detail) wie `resetEEPROMOnLoadFault` sie eintragen wuerde.
fn c_diagnose(fc: &Fc) -> (u8, u16) {
    let mut detail: u16 = 0;
    // SAFETY: Signatur aus config_eeprom.c:451 (`configResetReason_e diagnoseEEPROM(uint16_t*)`).
    let reason = unsafe { fc.func::<extern "C" fn(*mut u16) -> u8>("diagnoseEEPROM")(&mut detail) };
    (reason, detail)
}

/// Gueltiges Abbild aus Rust-Sicht mit Marker: `configurationState = 1`.
/// Nach einem Zuruecksetzen muss der Marker auf den Standardwert 0 zurueck sein.
fn valid_image() -> Vec<u8> {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<SystemConfig>().configurationState = 1;
    let mut st = RamStorage::erased(16384);
    assert!(eeprom::save(&mut st, &mut cfg).is_ok());
    st.image().to_vec()
}

/// Baut ein Abbild mit veraenderten Datensaetzen und neuer CRC:
/// `drop_pgn` entfernt den Datensatz, `version_pgn` erhoeht sein Versionsbyte,
/// `resize_pgn` kuerzt seine Nutzdaten um ein Byte.
fn rebuild(
    image: &[u8],
    drop_pgn: Option<u16>,
    version_pgn: Option<u16>,
    resize_pgn: Option<u16>,
) -> Vec<u8> {
    let mut records: Vec<(u16, u8, u8, Vec<u8>)> = Vec::new();
    let mut pos = 2usize;
    loop {
        let size = u16::from_le_bytes([image[pos], image[pos + 1]]) as usize;
        if size == 0 {
            break;
        }
        let pgn = u16::from_le_bytes([image[pos + 2], image[pos + 3]]);
        records.push((
            pgn,
            image[pos + 4],
            image[pos + 5],
            image[pos + 6..pos + size].to_vec(),
        ));
        pos += size;
    }
    let mut out: Vec<u8> = vec![image[0], image[1]];
    for (pgn, version, flags, data) in &records {
        if Some(*pgn) == drop_pgn {
            continue;
        }
        let data = if Some(*pgn) == resize_pgn {
            data[..data.len() - 1].to_vec()
        } else {
            data.clone()
        };
        let size = (6 + data.len()) as u16;
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&pgn.to_le_bytes());
        let v = if Some(*pgn) == version_pgn {
            version.wrapping_add(1)
        } else {
            *version
        };
        out.push(v);
        out.push(*flags);
        out.extend_from_slice(&data);
    }
    out.extend_from_slice(&[0, 0]);
    // Gespeicherte CRC so waehlen, dass die Pruefsumme ueber alles 0x1D0F ergibt
    // (CRC_CHECK_VALUE, config_eeprom.c:52).
    let crc = bf_common::crc::crc16_ccitt_update(0xFFFF, &out);
    let mut stored: Option<u16> = None;
    for candidate in 0..=u16::MAX {
        if bf_common::crc::crc16_ccitt_update(crc, &candidate.to_le_bytes()) == 0x1D0F {
            stored = Some(candidate);
            break;
        }
    }
    out.extend_from_slice(&stored.expect("keine CRC gefunden").to_le_bytes());
    out
}

/// Rust-Seite: `start` auf `image`, liefert (gueltig, Grund, Detail, Marker).
fn rust_start(image: &[u8]) -> (bool, u8, u16, u8) {
    let mut cfg = Config::new();
    let valid = start(&mut cfg, image, 8000);
    let sys = cfg.get::<SystemConfig>();
    (
        valid,
        sys.configResetReason,
        sys.configResetDetail,
        sys.configurationState,
    )
}

/// C setzt bei einer fehlenden Gruppe alles zurück (`PgMissing`). Rust behält den Rest,
/// sonst gingen beim Wechsel von C zu Rust alle Einstellungen verloren.
#[test]
fn start_keeps_settings_when_pg_record_is_missing() {
    // Datensatz der RxConfig (PGN 24) fehlt, Struktur und CRC stimmen.
    let image = rebuild(&valid_image(), Some(24), None, None);
    let fc = Fc::new();
    c_plant(&fc, &image);
    assert_eq!(c_diagnose(&fc), (ResetReason::PgMissing as u8, 24));

    let mut full = Config::new();
    assert!(start(&mut full, &valid_image(), 8000));
    let mut cfg = Config::new();
    assert!(start(&mut cfg, &image, 8000));
    let (valid, reason, detail, marker) = rust_start(&image);
    let (_, _, _, expected) = rust_start(&valid_image());
    assert_eq!((valid, reason, detail), (true, 0, 0));
    assert_ne!(
        expected, 0,
        "das Abbild muss sich vom Standard unterscheiden"
    );
    assert_eq!(marker, expected);
}

/// Echte Abbilder des JHEF405PRO, geschrieben von der C-Firmware 2026.12.2: Der C-Bau
/// kennt sieben Gruppen weniger als Rust.
#[test]
fn start_keeps_settings_written_by_c_on_real_board() {
    for file in ["T-360/config-c.bin", "T-525/config-nach-c.bin"] {
        let path = format!("{}/../../spec/evidence/{file}", env!("CARGO_MANIFEST_DIR"));
        let image = std::fs::read(&path).expect("Abbild vom Board");
        let mut cfg = Config::new();
        assert!(start(&mut cfg, &image, 8000), "{file}");
        let system = cfg.get::<SystemConfig>();
        assert_eq!(system.configurationState, 1, "{file}: eingerichtet");
        // Unverändert übernommen, soweit die Prüfung nichts anpasst; auch der Grund eines früheren Zurücksetzens
        let mut raw = Config::new();
        bf_config::eeprom::load(&image, &mut raw).expect("gültiges Abbild");
        validate_all(&mut raw, 8000);
        for (idx, meta) in bf_config::gen_pg::PG_META.iter().enumerate() {
            assert_eq!(cfg.bytes(idx), raw.bytes(idx), "{file}: PGN {}", meta.pgn);
        }
    }
}

#[test]
fn start_resets_like_c_when_pg_record_version_differs() {
    let image = rebuild(&valid_image(), None, Some(24), None);
    let fc = Fc::new();
    c_plant(&fc, &image);
    let c = c_diagnose(&fc);
    assert_eq!(
        c,
        (ResetReason::PgVersion as u8, 24),
        "C muss PgVersion/24 melden"
    );

    let (valid, reason, detail, marker) = rust_start(&image);
    assert!(!valid);
    assert_eq!(
        (reason, detail),
        c,
        "Rust muss wie C mit PgVersion/24 zuruecksetzen"
    );
    assert_eq!(
        marker, 0,
        "Zuruecksetzen muss die Konfiguration auf Standard bringen"
    );
}

#[test]
fn start_resets_like_c_when_array_record_size_differs() {
    // PGN 12 ist eine Array-Gruppe (count > 1); ein Byte fehlt in den Nutzdaten.
    let image = rebuild(&valid_image(), None, None, Some(12));
    let fc = Fc::new();
    c_plant(&fc, &image);
    let c = c_diagnose(&fc);
    assert_eq!(
        c,
        (ResetReason::PgSize as u8, 12),
        "C muss PgSize/12 melden"
    );

    let (valid, reason, detail, marker) = rust_start(&image);
    assert!(!valid);
    assert_eq!(
        (reason, detail),
        c,
        "Rust muss wie C mit PgSize/12 zuruecksetzen"
    );
    assert_eq!(
        marker, 0,
        "Zuruecksetzen muss die Konfiguration auf Standard bringen"
    );
}

#[test]
fn diagnose_matches_c_on_erased_and_corrupt_headers() {
    let valid = valid_image();
    let mut hdr_ff = vec![0x00; 16384];
    hdr_ff[0] = 0xFF;
    hdr_ff[1] = 0xFF;
    let mut wrong_magic = valid.clone();
    wrong_magic[1] = 0x00;
    let mut both_wrong = valid.clone();
    both_wrong[0] = 0x12;
    both_wrong[1] = 0x34;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("all_ff", vec![0xFF; 16384]),
        ("all_00", vec![0x00; 16384]),
        ("hdr_ff_ff_rest_00", hdr_ff),
        ("wrong_magic", wrong_magic),
        ("version_und_magic_falsch", both_wrong),
    ];
    for (name, image) in &cases {
        let fc = Fc::new();
        c_plant(&fc, image);
        let c = c_diagnose(&fc);
        let (valid, reason, detail, _) = rust_start(image);
        assert!(!valid, "{name}: Abbild muss ungueltig sein");
        assert_eq!(
            (reason, detail),
            c,
            "{name}: Rust muss denselben Grund wie C eintragen"
        );
    }
}

#[test]
fn wrong_version_with_broken_crc_differs_from_c() {
    // Dokumentierte Abweichung (spec/evidence/review/T-710.md): C prueft in
    // `diagnoseEEPROM` die Struktur vor der Version und meldet hier Corrupt;
    // `eeprom::check` prueft die Version zuerst, darum meldet Rust Version.
    // Innerhalb der Vorgaben nicht behebbar: eeprom.rs liegt ausserhalb der
    // Pfade, und der bestehende Test `start_wrong_version_resets_with_version_reason`
    // legt das Rust-Verhalten fest.
    let mut image = valid_image();
    image[0] = 0xFF;
    let fc = Fc::new();
    c_plant(&fc, &image);
    let c = c_diagnose(&fc);
    assert_eq!(c, (ResetReason::Corrupt as u8, 0), "C meldet Corrupt");
    let (valid, reason, detail, _) = rust_start(&image);
    assert!(!valid);
    assert_eq!(
        (reason, detail),
        (ResetReason::Version as u8, 0xFF),
        "Rust meldet Version (dokumentierte Abweichung)"
    );
}
