// SPDX-License-Identifier: GPL-3.0-or-later
// Tests fuer T-185: MSP-Nachrichten fuer den Verbindungsaufbau der App
// (src/main/msp/msp.c). Laengen und Feldpositionen gegen
// contracts/golden/sitl-msp.toml, Ruhezustands-Werte gegen eine Tabelle.

use bf_common::sbuf::{Reader, Writer};
use bf_config::pg::{self, Config};
use bf_msp::encoder::MspResult;
use bf_msp::status::{
    reply, Action, Status, BOXES, MSP2_GET_TEXT, MSP_ANALOG, MSP_BATTERY_CONFIG, MSP_BATTERY_STATE,
    MSP_BLACKBOX_CONFIG, MSP_BOXNAMES, MSP_DATAFLASH_SUMMARY, MSP_FEATURE_CONFIG, MSP_NAME,
    MSP_SDCARD_SUMMARY, MSP_SET_ARMING_DISABLED, MSP_SET_RTC, MSP_STATUS, MSP_STATUS_EX,
};

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let bytes = hex.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let hi = (bytes[i] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (bytes[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    out
}

fn idle_status() -> Status<'static> {
    // Ruhezustand M1: keine Sensoren, keine Messungen, aber ein
    // Sperrgrund (arming_disable_flags != 0).
    Status {
        cycle_time_us: 0,
        i2c_errors: 0,
        sensors: 0,
        load_percent: 0,
        arming_disable_flags: 0x0000_0304,
        reboot_required: false,
        cpu_temp_c: 0,
        box_states: 0,
        craft_name: b"",
        pilot_name: b"",
    }
}

fn answer(
    cmd: u16,
    req: &[u8],
    st: &Status,
    cfg: &Config,
) -> (Option<(MspResult, Action)>, Vec<u8>) {
    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    let mut r = Reader::new(req);
    let result = reply(cmd, &mut r, st, cfg, &mut w);
    (result, w.as_slice().to_vec())
}

fn answer_with_buf_size(
    cmd: u16,
    req: &[u8],
    st: &Status,
    cfg: &Config,
    size: usize,
) -> (Option<(MspResult, Action)>, Vec<u8>) {
    let mut buf = vec![0u8; size];
    let mut w = Writer::new(&mut buf);
    let mut r = Reader::new(req);
    let result = reply(cmd, &mut r, st, cfg, &mut w);
    (result, w.as_slice().to_vec())
}

fn assert_ack(result: Option<(MspResult, Action)>) -> Action {
    match result {
        Some((MspResult::Ack, action)) => action,
        other => panic!("erwartet Ack, erhalten: {other:?}"),
    }
}

#[test]
fn message_ids_match_contract() {
    // spec/contracts/msp/messages.toml
    assert_eq!(MSP_NAME, 10);
    assert_eq!(MSP_BATTERY_CONFIG, 32);
    assert_eq!(MSP_FEATURE_CONFIG, 36);
    assert_eq!(MSP_DATAFLASH_SUMMARY, 70);
    assert_eq!(MSP_SDCARD_SUMMARY, 79);
    assert_eq!(MSP_BLACKBOX_CONFIG, 80);
    assert_eq!(MSP_SET_ARMING_DISABLED, 99);
    assert_eq!(MSP_STATUS, 101);
    assert_eq!(MSP_ANALOG, 110);
    assert_eq!(MSP_BOXNAMES, 116);
    assert_eq!(MSP_BATTERY_STATE, 130);
    assert_eq!(MSP_STATUS_EX, 150);
    assert_eq!(MSP_SET_RTC, 246);
    assert_eq!(MSP2_GET_TEXT, 12294);
}

#[test]
fn golden_lengths_and_idle_values() {
    let cfg = Config::new();
    let st = idle_status();
    // (cmd, golden hex, erwartete Laenge im Ruhezustand)
    // Golden aus contracts/golden/sitl-msp.toml. Ausnahmen:
    // MSP_STATUS / MSP_STATUS_EX / MSP_BATTERY_CONFIG / MSP_FEATURE_CONFIG
    // werden unten feldweise geprueft; MSP_BOXNAMES hat im Ruhezustand
    // nur die aus cfg/sensors ableitbaren Boxen und die beiden VTX-Modi (137 statt 287 Byte).
    let cases: &[(u16, &str, usize)] = &[
        (MSP_NAME, "", 0),
        (MSP_BATTERY_CONFIG, "212b23000000024a01ae015e01", 13),
        (MSP_FEATURE_CONFIG, "82004010", 4),
        (
            MSP_STATUS,
            "9a0300002700000000000000000000001e04030000000000040300",
            27,
        ),
        (
            MSP_STATUS_EX,
            "ab0300002700000000000000000400001e04030000000000040300",
            27,
        ),
        (MSP_ANALOG, "000000000000000000", 9),
        (MSP_BATTERY_STATE, "0000000000000000040000", 11),
        (MSP_DATAFLASH_SUMMARY, "00000000000000000000000000", 13),
        (MSP_SDCARD_SUMMARY, "0000000000000000000000", 11),
        (MSP_BLACKBOX_CONFIG, "0100010408000200000000", 11),
        (MSP_BOXNAMES, "", 137),
    ];
    for (cmd, _golden, len) in cases {
        let (result, bytes) = answer(*cmd, &[], &st, &cfg);
        assert_ack(result);
        assert_eq!(bytes.len(), *len, "cmd {cmd}: Laenge");
        if *len == 13 && *cmd == MSP_BATTERY_CONFIG {
            // Ruhezustand: Profilwerte 0, currentMeterSource 2 aus
            // batteryConfig-Template (PGN 11, Offset 4).
            assert_eq!(bytes, hex_to_bytes("00000000000002000000000000"));
        } else if *cmd == MSP_BATTERY_STATE {
            // Ruhezustand: 0 Zellen, 0 V, 0 mAh, 0 A, BATTERY_INIT (4).
            assert_eq!(bytes, hex_to_bytes("0000000000000000040000"));
        } else if *cmd == MSP_ANALOG {
            assert_eq!(bytes, hex_to_bytes("000000000000000000"));
        } else if *cmd == MSP_DATAFLASH_SUMMARY {
            assert_eq!(bytes, hex_to_bytes("00000000000000000000000000"));
        } else if *cmd == MSP_SDCARD_SUMMARY {
            assert_eq!(bytes, hex_to_bytes("0000000000000000000000"));
        } else if *cmd == MSP_BLACKBOX_CONFIG {
            // Nicht unterstuetzt: 11 Null-Byte (golden haette 1).
            assert_eq!(bytes, hex_to_bytes("0000000000000000000000"));
        } else if *cmd == MSP_FEATURE_CONFIG {
            // Laenge wie golden; Wert ist das generische Template
            // (RX_SERIAL, RX_MSP, ANTI_GRAVITY), nicht das SITL-
            // Target-Template (82004010).
            assert_eq!(bytes, hex_to_bytes("08004010"));
        }
    }
}

#[test]
fn status_field_positions() {
    let cfg = Config::new();
    let st = Status {
        cycle_time_us: 1000,
        i2c_errors: 7,
        sensors: 0x27,
        load_percent: 42,
        arming_disable_flags: 0x1234_5678,
        reboot_required: true,
        cpu_temp_c: 25,
        box_states: 1 | 1 << 8 | 1 << 9 | 1 << 47,
        craft_name: b"Betaflight",
        pilot_name: b"Pilot",
    };
    let (_, bytes) = answer(MSP_STATUS, &[], &st, &cfg);
    assert_eq!(bytes.len(), 27);
    assert_eq!(&bytes[0..2], &1000u16.to_le_bytes());
    assert_eq!(&bytes[2..4], &7u16.to_le_bytes());
    assert_eq!(&bytes[4..6], &0x27u16.to_le_bytes());
    // flightModeFlags: Bit j gehört zum j-ten Namen aus MSP_BOXNAMES; Box 9 (POS HOLD) ist nicht aktiv
    let names = String::from_utf8(answer(MSP_BOXNAMES, &[], &st, &cfg).1).unwrap();
    let bit = |name: &str| 1u32 << names.split(';').position(|n| n == name).unwrap();
    let modes = bit("ARM") | bit("FAILSAFE") | bit("READY");
    assert_eq!(&bytes[6..10], &modes.to_le_bytes());
    assert_eq!(bytes.get(10), Some(&0)); // pidProfileIndex
    assert_eq!(&bytes[11..13], &42u16.to_le_bytes()); // load
    assert_eq!(&bytes[13..15], &[0u8; 2]); // gyro cycle time
    assert_eq!(bytes.get(15), Some(&0)); // byteCount
    assert_eq!(bytes.get(16), Some(&30)); // ARMING_DISABLE_FLAGS_COUNT
    assert_eq!(&bytes[17..21], &0x1234_5678u32.to_le_bytes());
    assert_eq!(bytes.get(21), Some(&1)); // reboot_required
    assert_eq!(&bytes[22..24], &25u16.to_le_bytes());
    assert_eq!(bytes.get(24), Some(&4)); // CONTROL_RATE_PROFILE_COUNT
    assert_eq!(bytes.get(25), Some(&3)); // BATTERY_PROFILE_COUNT
    assert_eq!(bytes.get(26), Some(&0)); // batteryProfileIndex
}

#[test]
fn status_ex_field_positions() {
    let cfg = Config::new();
    let st = Status {
        cycle_time_us: 970,
        i2c_errors: 0,
        sensors: 0,
        load_percent: 0,
        arming_disable_flags: 1,
        reboot_required: false,
        cpu_temp_c: 0,
        box_states: 0,
        craft_name: b"",
        pilot_name: b"",
    };
    let (_, bytes) = answer(MSP_STATUS_EX, &[], &st, &cfg);
    assert_eq!(bytes.len(), 27);
    assert_eq!(&bytes[0..2], &970u16.to_le_bytes());
    assert_eq!(bytes.get(10), Some(&0)); // pidProfileIndex
    assert_eq!(&bytes[11..13], &0u16.to_le_bytes()); // load
    assert_eq!(bytes.get(13), Some(&4)); // PID_PROFILE_COUNT
    assert_eq!(bytes.get(14), Some(&0)); // rateProfileIndex
    assert_eq!(bytes.get(15), Some(&0)); // byteCount
    assert_eq!(bytes.get(16), Some(&30));
    assert_eq!(&bytes[17..21], &1u32.to_le_bytes());
    assert_eq!(bytes.get(21), Some(&0));
    assert_eq!(&bytes[22..24], &0u16.to_le_bytes());
    assert_eq!(bytes.get(24), Some(&4));
    assert_eq!(bytes.get(25), Some(&3));
    assert_eq!(bytes.get(26), Some(&0));
}

#[test]
fn status_load_is_clamped_to_100() {
    let cfg = Config::new();
    let st = Status {
        load_percent: 150,
        ..idle_status()
    };
    let (_, bytes) = answer(MSP_STATUS, &[], &st, &cfg);
    assert_eq!(&bytes[11..13], &100u16.to_le_bytes());
}

#[test]
fn status_uses_profile_indices_from_system_config() {
    let mut cfg = Config::new();
    let Some(sys) = pg::find(18) else {
        panic!("systemConfig fehlt");
    };
    cfg.set_u8(sys, 0, 2); // pidProfileIndex
    cfg.set_u8(sys, 1, 1); // activeRateProfile
    cfg.set_u8(sys, 16, 2); // activeBatteryProfile
    let st = idle_status();
    let (_, ex) = answer(MSP_STATUS_EX, &[], &st, &cfg);
    assert_eq!(ex.get(10), Some(&2));
    assert_eq!(ex.get(14), Some(&1));
    assert_eq!(ex.get(26), Some(&2));
    let (_, plain) = answer(MSP_STATUS, &[], &st, &cfg);
    assert_eq!(plain.get(10), Some(&2));
    assert_eq!(plain.get(26), Some(&2));
}

#[test]
fn battery_config_uses_active_profile_and_meter_sources() {
    let mut cfg = Config::new();
    let Some(profiles) = pg::find(561) else {
        panic!("batteryProfiles fehlt");
    };
    let Some(bcfg) = pg::find(11) else {
        panic!("batteryConfig fehlt");
    };
    cfg.set_u16(profiles, 0, 430); // vbatmaxcellvoltage
    cfg.set_u16(profiles, 2, 330); // vbatmincellvoltage
    cfg.set_u16(profiles, 4, 350); // vbatwarningcellvoltage
    cfg.set_u16(profiles, 8, 1234); // batteryCapacity
    cfg.set_u8(bcfg, 3, 1); // voltageMeterSource
    cfg.set_u8(bcfg, 4, 2); // currentMeterSource
    let st = idle_status();
    let (_, bytes) = answer(MSP_BATTERY_CONFIG, &[], &st, &cfg);
    assert_eq!(bytes.len(), 13);
    assert_eq!(bytes.first(), Some(&33)); // (330+5)/10
    assert_eq!(bytes.get(1), Some(&43)); // (430+5)/10
    assert_eq!(bytes.get(2), Some(&35)); // (350+5)/10
    assert_eq!(&bytes[3..5], &1234u16.to_le_bytes());
    assert_eq!(bytes.get(5), Some(&1));
    assert_eq!(bytes.get(6), Some(&2));
    assert_eq!(&bytes[7..9], &330u16.to_le_bytes());
    assert_eq!(&bytes[9..11], &430u16.to_le_bytes());
    assert_eq!(&bytes[11..13], &350u16.to_le_bytes());
}

#[test]
fn battery_state_capacity_comes_from_active_profile() {
    let mut cfg = Config::new();
    let Some(profiles) = pg::find(561) else {
        panic!("batteryProfiles fehlt");
    };
    cfg.set_u16(profiles, 8, 1234);
    let st = idle_status();
    let (_, bytes) = answer(MSP_BATTERY_STATE, &[], &st, &cfg);
    assert_eq!(bytes.len(), 11);
    assert_eq!(bytes.first(), Some(&0)); // cells
    assert_eq!(&bytes[1..3], &1234u16.to_le_bytes());
    assert_eq!(bytes.get(8), Some(&4)); // BATTERY_INIT
    assert_eq!(&bytes[9..11], &0u16.to_le_bytes()); // voltage
}

#[test]
fn feature_config_passes_enabled_features() {
    let mut cfg = Config::new();
    let Some(idx) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    cfg.set_u32(idx, 0, 0x1234_5678);
    let st = idle_status();
    let (_, bytes) = answer(MSP_FEATURE_CONFIG, &[], &st, &cfg);
    assert_eq!(bytes, 0x1234_5678u32.to_le_bytes().to_vec());
}

#[test]
fn name_returns_craft_name_without_length_prefix() {
    let cfg = Config::new();
    let st = Status {
        craft_name: b"Betaflight",
        ..idle_status()
    };
    let (_, bytes) = answer(MSP_NAME, &[], &st, &cfg);
    assert_eq!(bytes, b"Betaflight".to_vec());
    let (_, empty) = answer(MSP_NAME, &[], &idle_status(), &cfg);
    assert!(empty.is_empty());
}

#[test]
fn boxnames_idle_set_and_pages() {
    let cfg = Config::new();
    let st = idle_status();
    let (_, bytes) = answer(MSP_BOXNAMES, &[], &st, &cfg);
    assert_eq!(
        bytes,
        // AIRMODE ist im generischen Template gesetzt, daher keine
        // AIR MODE-Box (C: nur, wenn FEATURE_AIRMODE fehlt).
        b"ARM;FAILSAFE;BEEPER;OSD DISABLE;PREARM;VTX PIT MODE;PARALYZE;VTX CONTROL DISABLE;LAUNCH CONTROL;STICK COMMANDS DISABLE;BEEPER MUTE;READY;".to_vec()
    );
    let (_, page0) = answer(MSP_BOXNAMES, &[0], &st, &cfg);
    assert_eq!(page0, bytes);
    let (_, page1) = answer(MSP_BOXNAMES, &[1], &st, &cfg);
    assert!(page1.is_empty());
}

#[test]
fn boxnames_sensor_and_feature_boxes() {
    let mut cfg = Config::new();
    let Some(feature) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    // FEATURE_3D (1<<12) und FEATURE_SERVO_TILT (1<<5) dazu.
    cfg.set_u32(feature, 0, 0x1040_0008 | (1 << 12) | (1 << 5));
    let st = Status {
        sensors: 0x0001 | 0x0004, // ACC + MAG
        ..idle_status()
    };
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    for expected in [
        "ANGLE;",
        "HORIZON;",
        "MAG;",
        "HEADFREE;",
        "HEADADJ;",
        "3D DISABLE;",
        "CAMSTAB;",
        "FPV ANGLE MIX;",
    ] {
        assert!(text.contains(expected), "fehlt {expected} in {text}");
    }
}

#[test]
fn boxnames_custom_airplane_mixer() {
    let mut cfg = Config::new();
    let Some(mixer) = pg::find(20) else {
        panic!("mixerConfig fehlt");
    };
    cfg.set_u8(mixer, 0, 24); // MIXER_CUSTOM_AIRPLANE
    let st = idle_status();
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("PASSTHRU;"), "{text}");
    assert!(text.contains("SERVO1;"), "{text}");
    assert!(text.contains("SERVO2;"), "{text}");
    assert!(text.contains("SERVO3;"), "{text}");
}

#[test]
fn set_arming_disabled_actions() {
    let cfg = Config::new();
    let st = idle_status();
    // Das zweite Byte schaltet den Schutz gegen wildes Abheben aus; ohne Byte liest C 0.
    for (data, disable, runaway_off) in [
        (&[1][..], true, false),
        (&[0], false, false),
        (&[1, 1], true, true),
        (&[0, 1], false, true),
        (&[0, 0], false, false),
        (&[], false, false),
    ] {
        let (result, bytes) = answer(MSP_SET_ARMING_DISABLED, data, &st, &cfg);
        assert!(bytes.is_empty());
        assert_eq!(
            assert_ack(result),
            Action::SetArmingDisabled {
                disable,
                runaway_off
            }
        );
    }
}

#[test]
fn set_rtc_reads_arguments_and_acks() {
    let cfg = Config::new();
    let st = idle_status();
    let (result, bytes) = answer(MSP_SET_RTC, &[0, 0, 0, 0, 0, 0], &st, &cfg);
    assert!(bytes.is_empty());
    assert_eq!(assert_ack(result), Action::None);
    let (result, _) = answer(MSP_SET_RTC, &[], &st, &cfg);
    assert_eq!(assert_ack(result), Action::None);
}

#[test]
fn get_text_names_and_errors() {
    let cfg = Config::new();
    let st = Status {
        craft_name: b"Betaflight",
        pilot_name: b"Pilot",
        ..idle_status()
    };
    let (result, bytes) = answer(MSP2_GET_TEXT, &[1], &st, &cfg);
    assert_ack(result);
    assert_eq!(bytes, vec![1, 5, b'P', b'i', b'l', b'o', b't']);
    let (result, bytes) = answer(MSP2_GET_TEXT, &[2], &st, &cfg);
    assert_ack(result);
    assert_eq!(
        bytes,
        vec![2, 10, b'B', b'e', b't', b'a', b'f', b'l', b'i', b'g', b'h', b't']
    );
    // Unbesetzte Profilnamen: leere pstring.
    for text_type in [3u8, 4, 11] {
        let (result, bytes) = answer(MSP2_GET_TEXT, &[text_type], &st, &cfg);
        assert_ack(result);
        assert_eq!(bytes, vec![text_type, 0]);
    }
    // buildKey / releaseName sind NULL, unbekannte Typen ebenso Fehler.
    for text_type in [0u8, 5, 6, 7, 99] {
        let (result, bytes) = answer(MSP2_GET_TEXT, &[text_type], &st, &cfg);
        assert!(bytes.is_empty(), "type {text_type}: {bytes:?}");
        match result {
            Some((MspResult::Error, Action::None)) => {}
            other => panic!("type {text_type}: erwartet Error, erhalten {other:?}"),
        }
    }
    let (result, bytes) = answer(MSP2_GET_TEXT, &[], &st, &cfg);
    assert!(bytes.is_empty());
    assert_eq!(result, Some((MspResult::Error, Action::None)));
}

#[test]
fn get_text_profile_names_from_config() {
    let mut cfg = Config::new();
    let Some(pid) = pg::find(14) else {
        panic!("pidProfiles fehlt");
    };
    for (i, byte) in b"PID1".iter().enumerate() {
        cfg.set_u8(pid, 113 + i, *byte);
    }
    let Some(rate) = pg::find(12) else {
        panic!("controlRateProfiles fehlt");
    };
    for (i, byte) in b"RATE1".iter().enumerate() {
        cfg.set_u8(rate, 20 + i, *byte);
    }
    let Some(battery) = pg::find(561) else {
        panic!("batteryProfiles fehlt");
    };
    for (i, byte) in b"BAT1".iter().enumerate() {
        cfg.set_u8(battery, 12 + i, *byte);
    }
    let st = idle_status();
    let (_, bytes) = answer(MSP2_GET_TEXT, &[3], &st, &cfg);
    assert_eq!(bytes, vec![3, 4, b'P', b'I', b'D', b'1']);
    let (_, bytes) = answer(MSP2_GET_TEXT, &[4], &st, &cfg);
    assert_eq!(bytes, vec![4, 5, b'R', b'A', b'T', b'E', b'1']);
    let (_, bytes) = answer(MSP2_GET_TEXT, &[11], &st, &cfg);
    assert_eq!(bytes, vec![11, 4, b'B', b'A', b'T', b'1']);
}

#[test]
fn profile_name_uses_exactly_nine_bytes() {
    // Profilname-Feld ist 9 Byte (MAX_*_NAME_LENGTH + 1). Ein volles
    // 9-Byte-Feld ohne Null muss genau 9 Byte liefern; das folgende
    // Feld-Byte darf nicht mitgezogen werden.
    let mut cfg = Config::new();
    let Some(pid) = pg::find(14) else {
        panic!("pidProfiles fehlt");
    };
    for (i, byte) in b"ABCDEFGHI".iter().enumerate() {
        cfg.set_u8(pid, 113 + i, *byte);
    }
    cfg.set_u8(pid, 122, b'Z'); // Byte hinter dem Namensfeld
    let st = idle_status();
    let (_, bytes) = answer(MSP2_GET_TEXT, &[3], &st, &cfg);
    assert_eq!(
        bytes,
        vec![3, 9, b'A', b'B', b'C', b'D', b'E', b'F', b'G', b'H', b'I']
    );
}

#[test]
fn anti_gravity_box_suppressed_by_feature_bit_28() {
    // C: FEATURE_ANTI_GRAVITY ist 1 << 28 (feature.h). Setzt das
    // Feature, muss die Anti-Gravity-Box trotz Gain ungleich 0
    // unterdrueckt sein; Bit 29 (entfernt) darf nicht zaehlen.
    let mut cfg = Config::new();
    let Some(feature) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    let Some(pid) = pg::find(14) else {
        panic!("pidProfiles fehlt");
    };
    cfg.set_u8(pid, 58, 2); // anti_gravity_gain, Profil 0
    let st = idle_status();
    cfg.set_u32(feature, 0, 1 << 28);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("ANTI GRAVITY;"), "{text}");
    cfg.set_u32(feature, 0, 1 << 29);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("ANTI GRAVITY;"), "{text}");
}

#[test]
fn anti_gravity_gain_one_triggers_box() {
    // C: anti_gravity_gain != ANTI_GRAVITY_GAIN_OFF (0). Der Wert 1
    // ist ungleich 0 und muss die Box ausloesen.
    let mut cfg = Config::new();
    let Some(feature) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    let Some(pid) = pg::find(14) else {
        panic!("pidProfiles fehlt");
    };
    cfg.set_u32(feature, 0, 0);
    // Alle Profile mit Gain 1: nur dann unterscheidet `!= 0` von
    // `!= 1` (ein einzelnes Profil mit Gain 1 wuerde bei `!= 1`
    // ueber ein anderes Profil mit Gain 0 trotzdem markieren).
    for profile in 0..4 {
        cfg.set_u8(pid, profile * 234 + 58, 1);
    }
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &idle_status(), &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("ANTI GRAVITY;"), "{text}");
}

#[test]
fn anti_gravity_gain_in_later_profile_triggers_box() {
    // Offset: Profil * 234 + 58 (elem_size 234, anti_gravity_gain
    // bei Offset 58). Nur Profil 1 hat einen Gain; Profil 0 bleibt 0.
    let mut cfg = Config::new();
    let Some(feature) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    let Some(pid) = pg::find(14) else {
        panic!("pidProfiles fehlt");
    };
    cfg.set_u32(feature, 0, 0);
    cfg.set_u8(pid, 234 + 58, 2);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &idle_status(), &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("ANTI GRAVITY;"), "{text}");
}

#[test]
fn user_box_name_with_first_byte_one_is_used() {
    // C: serializeBoxNameFn prueft `*name` (Null-Byte). Ein erstes
    // Byte 1 ist ungleich 0 und muss als benutzerdefinierter Name
    // verwendet werden, nicht als Standardname.
    let mut cfg = Config::new();
    let Some(pinio) = pg::find(530) else {
        panic!("pinioBoxConfig fehlt");
    };
    let Some(mode) = pg::find(553) else {
        panic!("modeActivationConfig fehlt");
    };
    cfg.set_u8(pinio, 0, 40); // permanentId 40 = BOXUSER1
    cfg.set_u8(mode, 0, 1);
    cfg.set_u8(mode, 1, b'X');
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &idle_status(), &cfg);
    assert!(bytes.windows(3).any(|w| w == [1, b'X', b';']), "{bytes:?}");
    assert!(
        !String::from_utf8_lossy(&bytes).contains("USER1;"),
        "{bytes:?}"
    );
}

#[test]
fn battery_state_capacity_uses_profile_1_stride() {
    // batteryCapacity bei Profil * 22 + 8. Profil 1: Offset 30.
    // Ein abweichender Stride liest die falsche u16.
    let mut cfg = Config::new();
    let Some(sys) = pg::find(18) else {
        panic!("systemConfig fehlt");
    };
    let Some(profiles) = pg::find(561) else {
        panic!("batteryProfiles fehlt");
    };
    cfg.set_u8(sys, 16, 1); // activeBatteryProfile
    cfg.set_u16(profiles, 22 + 8, 1234);
    let (_, bytes) = answer(MSP_BATTERY_STATE, &[], &idle_status(), &cfg);
    assert_eq!(bytes.len(), 11);
    assert_eq!(&bytes[1..3], &1234u16.to_le_bytes());
}

#[test]
fn unknown_command_is_not_answered() {
    let cfg = Config::new();
    let st = idle_status();
    let (result, bytes) = answer(999, &[], &st, &cfg);
    assert_eq!(result, None);
    assert!(bytes.is_empty());
}

#[test]
fn boxnames_calib_requires_feature_bit_2_and_acc_sensor() {
    // C: BOXCALIB nur, wenn sensors(SENSOR_ACC) und
    // FEATURE_INFLIGHT_ACC_CAL (1 << 2, feature.h) gesetzt sind.
    // Das benachbarte Bit 3 darf nicht zaehlen, und ohne ACC
    // darf das Feature allein die Box nicht ausloesen.
    let mut cfg = Config::new();
    let Some(feature) = pg::find(19) else {
        panic!("featureConfig fehlt");
    };
    let st_acc = Status {
        sensors: 0x0001,
        ..idle_status()
    };
    cfg.set_u32(feature, 0, 1 << 2);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st_acc, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("CALIB;"), "{text}");
    cfg.set_u32(feature, 0, 1 << 3);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &st_acc, &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("CALIB;"), "{text}");
    cfg.set_u32(feature, 0, 1 << 2);
    let (_, bytes) = answer(MSP_BOXNAMES, &[0], &idle_status(), &cfg);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("CALIB;"), "{text}");
}

#[test]
fn battery_config_vbatmin_rounding_boundary() {
    // C: `(vbatmincellvoltage + 5) / 10` als u8. Bei Werten
    // mit Rest 4 mod 10 kippt das Ergebnis, wenn statt +5 ein
    // +6 verwendet wird: 34 -> 3 (nicht 4), 334 -> 33 (nicht 34),
    // 434 -> 43 (nicht 44).
    let mut cfg = Config::new();
    let Some(profiles) = pg::find(561) else {
        panic!("batteryProfiles fehlt");
    };
    let st = idle_status();
    for (value, expected) in [(34u16, 3u8), (334, 33), (434, 43), (44, 4)] {
        cfg.set_u16(profiles, 2, value); // vbatmincellvoltage, Profil 0
        let (_, bytes) = answer(MSP_BATTERY_CONFIG, &[], &st, &cfg);
        assert_eq!(bytes.len(), 13);
        assert_eq!(
            bytes.first(),
            Some(&expected),
            "vbatmin {value}: (value + 5) / 10"
        );
    }
}

#[test]
fn boxnames_exact_fit_at_buffer_end_is_written() {
    // C: ein Name wird nur abgebrochen, wenn `free() < len + 1`
    // (Name plus ';'). Passt Name plus ';' exakt in den Rest,
    // muss er geschrieben werden.
    let cfg = Config::new();
    let st = idle_status();
    // Genau "ARM;" (3 + 1 Byte).
    let (result, bytes) = answer_with_buf_size(MSP_BOXNAMES, &[0], &st, &cfg, 4);
    assert_ack(result);
    assert_eq!(bytes, b"ARM;".to_vec());
    // Genau "ARM;" + "FAILSAFE;" (4 + 9 Byte).
    let (result, bytes) = answer_with_buf_size(MSP_BOXNAMES, &[0], &st, &cfg, 13);
    assert_ack(result);
    assert_eq!(bytes, b"ARM;FAILSAFE;".to_vec());
    // Ein Byte zu wenig fuer "ARM;" schneidet die Seite ab.
    let (result, bytes) = answer_with_buf_size(MSP_BOXNAMES, &[0], &st, &cfg, 3);
    assert_ack(result);
    assert!(bytes.is_empty());
}

#[test]
fn get_text_battery_profile_name_uses_stride_22() {
    // C: batteryProfile_t hat 22 Byte; der Name liegt bei
    // Profil * 22 + 12. Profil 1 liest also ab Offset 34,
    // Profil 2 ab Offset 56. Ein Stride 23 liest ein Byte
    // zu weit und liefert den Namen versetzt.
    for (index, name) in [(1usize, b"BAT2"), (2, b"BAT3")] {
        let mut cfg = Config::new();
        let Some(sys) = pg::find(18) else {
            panic!("systemConfig fehlt");
        };
        let Some(battery) = pg::find(561) else {
            panic!("batteryProfiles fehlt");
        };
        cfg.set_u8(sys, 16, index as u8); // activeBatteryProfile
        let start = index * 22 + 12;
        for (i, byte) in name.iter().enumerate() {
            cfg.set_u8(battery, start + i, *byte);
        }
        cfg.set_u8(battery, start + name.len(), 0); // Abschluss-Null
        let (_, bytes) = answer(MSP2_GET_TEXT, &[11], &idle_status(), &cfg);
        let mut expected = vec![11, name.len() as u8];
        expected.extend_from_slice(name);
        assert_eq!(bytes, expected, "Profil {index}");
    }
}

fn c_source(path: &str) -> String {
    let root = std::env::var("BF_REF").unwrap_or_else(|_| "../../ref/betaflight".into());
    std::fs::read_to_string(format!("{root}/src/main/{path}")).unwrap()
}

/// Nummer, Name und permanente ID jeder Box gegen `boxId_e` und `boxes[]` im C-Original.
#[test]
fn boxes_match_c_source() {
    let modes = c_source("fc/rc_modes.h");
    let body = modes.split("typedef enum {").nth(1).unwrap();
    let body = body.split('}').next().unwrap();
    let mut numbers = std::collections::HashMap::new();
    let mut next = 0u8;
    for line in body.lines() {
        let item = line.split("//").next().unwrap().trim();
        let item = item.trim_end_matches(',');
        if item.is_empty() {
            continue;
        }
        let (name, value) = item.split_once(" = ").unwrap_or((item, ""));
        if !value.is_empty() {
            next = value.parse().unwrap_or_else(|_| numbers[value]);
        }
        numbers.insert(name.to_string(), next);
        next += 1;
    }
    assert_eq!(numbers["CHECKBOX_ITEM_COUNT"] as usize, BOXES.len());

    let mut expected = Vec::new();
    for line in c_source("msp/msp_box.c").lines() {
        let Some(rest) = line.trim().strip_prefix("{ .boxId = ") else {
            continue;
        };
        let (id, rest) = rest.split_once(", .boxName = ").unwrap();
        let (name, rest) = rest.split_once(", .permanentId = ").unwrap();
        let name = match name.strip_prefix("BOX_USER") {
            Some(user) => format!("USER{}", &user[..1]),
            None => name.trim_matches('"').to_string(),
        };
        let permanent = rest.split(|c: char| !c.is_ascii_digit()).next().unwrap();
        expected.push((numbers[id], name, permanent.parse::<u8>().unwrap()));
    }
    expected.sort();
    let actual: Vec<_> = BOXES
        .iter()
        .map(|(id, name, permanent)| (*id, name.to_string(), *permanent))
        .collect();
    assert_eq!(actual, expected);
}

fn box_names(cfg: &Config) -> String {
    let (_, bytes) = answer(MSP_BOXNAMES, &[], &idle_status(), cfg);
    String::from_utf8(bytes).unwrap()
}

#[test]
fn boxnames_follow_mixer_airmode_and_piniobox() {
    let mixer = pg::find(20).unwrap();
    for (mode, passthru) in [(3, false), (8, true), (9, false), (14, true), (24, true)] {
        let mut cfg = Config::new();
        cfg.set_u8(mixer, 0, mode);
        assert_eq!(box_names(&cfg).contains("PASSTHRU;"), passthru, "{mode}");
        assert_eq!(box_names(&cfg).contains("SERVO"), mode == 24, "{mode}");
    }

    let mut cfg = Config::new();
    cfg.set_u32(pg::find(19).unwrap(), 0, 0);
    assert!(box_names(&cfg).contains("OSD DISABLE;AIR MODE;PREARM;"));

    // Permanente IDs 40..=43 sind USER1..USER4, je mit eigenem Namen (16 Byte).
    let (pinio, modes) = (pg::find(530).unwrap(), pg::find(553).unwrap());
    for user in 0..4u8 {
        let mut cfg = Config::new();
        cfg.set_u8(pinio, user as usize, 40 + user);
        let text = box_names(&cfg);
        assert!(text.contains(&format!("PARALYZE;USER{};", user + 1)));
        assert_eq!(text.matches("USER").count(), 1);
        for i in 0..16 {
            cfg.set_u8(modes, user as usize * 16 + i, b'a' + user);
        }
        let name = String::from_utf8(vec![b'a' + user; 16]).unwrap();
        assert!(box_names(&cfg).contains(&format!("PARALYZE;{name};VTX CONTROL DISABLE;LAUNCH")));
    }
}

#[test]
fn battery_config_reads_all_cells_of_each_profile() {
    let (sys, profiles) = (pg::find(18).unwrap(), pg::find(561).unwrap());
    for index in 0..3usize {
        let mut cfg = Config::new();
        cfg.set_u8(sys, 16, index as u8);
        for (offset, value) in [(0, 434u16), (2, 334), (4, 354)] {
            cfg.set_u16(profiles, index * 22 + offset, value);
        }
        let (_, bytes) = answer(MSP_BATTERY_CONFIG, &[], &idle_status(), &cfg);
        assert_eq!(&bytes[..3], &[33, 43, 35], "min, max, warnung");
        assert_eq!(&bytes[7..13], &[78, 1, 178, 1, 98, 1]);
    }
}

/// Nummern und Namen der Boxen gehören paarweise zusammen; die zweite Seite ist hier leer.
#[test]
fn box_ids_follow_box_names() {
    let (cfg, st) = (Config::new(), idle_status());
    let (result, names) = answer(MSP_BOXNAMES, &[], &st, &cfg);
    assert_ack(result);
    let (result, ids) = answer(bf_msp::status::MSP_BOXIDS, &[], &st, &cfg);
    assert_ack(result);
    let names = String::from_utf8(names).unwrap();
    let expected: Vec<u8> = names
        .split_terminator(';')
        .map(|n| BOXES.iter().find(|b| b.1 == n).expect("Name").2)
        .collect();
    assert!(expected.len() > 5);
    assert_eq!(ids, expected);
    assert!(answer(bf_msp::status::MSP_BOXIDS, &[1], &st, &cfg)
        .1
        .is_empty());
}

/// Aktive Modi gegen das Original mit allen Bausteinen; was fehlt, steht hier mit Grund.
#[test]
fn modes_match_c_except_unported_features() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = bf_oracle_fc::Fc::full();
    fc.boot(&cfg);
    // SAFETY: Signatur aus msp_box.c
    let active = unsafe { fc.func::<extern "C" fn(i32) -> bool>("activeBoxIdGet") };
    let st = Status {
        sensors: 1,
        ..idle_status()
    };
    let (_, bytes) = answer(MSP_BOXNAMES, &[], &st, &cfg);
    let ours = String::from_utf8(bytes).unwrap();
    let ours: Vec<&str> = ours.split_terminator(';').collect();
    let missing: Vec<&str> = BOXES
        .iter()
        .filter(|b| active(i32::from(b.0)) && !ours.contains(&b.1))
        .map(|b| b.1)
        .collect();
    let extra: Vec<&str> = BOXES
        .iter()
        .filter(|b| !active(i32::from(b.0)) && ours.contains(&b.1))
        .map(|b| b.1)
        .collect();
    // MAG und die Halteflüge brauchen Sensoren, die `st` nicht meldet
    assert_eq!(
        missing,
        [
            "MAG",
            "ALTHOLD",
            "POS HOLD",
            "BLACKBOX",
            "CAMERA CONTROL 1",
            "CAMERA CONTROL 2",
            "CAMERA CONTROL 3"
        ]
    );
    assert_eq!(extra, [""; 0]);
}
