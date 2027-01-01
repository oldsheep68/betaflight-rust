// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::print::Out;
use bf_cli::value::{cmd_get, equals_default, write_range, write_value, Profiles};
use bf_config::gen_cli::{CliValue, Mode, Section, VarType, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{ResetKind, PG_META};
use bf_config::pg::Config;

struct Capture {
    buf: Vec<u8>,
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.buf.push(b);
    }
    fn flush(&mut self) {}
}

fn capture() -> Capture {
    Capture { buf: Vec::new() }
}

fn as_str(c: &Capture) -> &str {
    std::str::from_utf8(&c.buf).unwrap()
}

fn find_value(name: &str) -> &CliValue {
    CLI_VALUES.iter().find(|v| v.name == name).unwrap()
}

fn profiles() -> Profiles {
    Profiles {
        pid: 0,
        rate: 0,
        battery: 0,
    }
}

fn set_string(cfg: &mut Config, pg_idx: usize, offset: usize, text: &str) {
    if let Some(dst) = cfg.bytes_mut(pg_idx).get_mut(offset..offset + text.len()) {
        dst.copy_from_slice(text.as_bytes());
    }
}

fn set_bytes(cfg: &mut Config, pg_idx: usize, offset: usize, data: &[u8]) {
    if let Some(dst) = cfg.bytes_mut(pg_idx).get_mut(offset..offset + data.len()) {
        dst.copy_from_slice(data);
    }
}

#[test]
fn direct_two_and_default_equal() {
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 42);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "dyn_notch_min_hz");
    assert_eq!(
        as_str(&out),
        "dyn_notch_min_hz = 42\r\nAllowed range: 20 - 250\r\nDefault value: 100\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u16(80, 0, 0xffd3);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "align_board_roll");
    assert_eq!(
        as_str(&out),
        "align_board_roll = -45\r\nAllowed range: -180 - 360\r\nDefault value: 0\r\n"
    );

    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "dyn_notch_q");
    assert_eq!(
        as_str(&out),
        "dyn_notch_q = 300\r\nAllowed range: 1 - 1000\r\n"
    );
}

#[test]
fn direct_out_of_range_is_corrupted() {
    let mut cfg = Config::new();
    cfg.set_u16(75, 0, 999);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "dyn_notch_min_hz");
    assert_eq!(
        as_str(&out),
        "dyn_notch_min_hz = 999\r\n###ERROR IN get: CORRUPTED CONFIG: dyn_notch_min_hz = 999###\r\nAllowed range: 20 - 250\r\nDefault value: 100\r\n"
    );
}

#[test]
fn lookup_two_and_invalid_table_value() {
    let mut cfg = Config::new();
    cfg.set_u8(0, 4, 1);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_sample_rate");
    assert_eq!(
        as_str(&out),
        "blackbox_sample_rate = 1/2\r\nAllowed values: 1/1, 1/2, 1/4, 1/8, 1/16\r\nDefault value: 1/4\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u8(24, 6, 2);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "failsafe_switch_mode");
    assert_eq!(
        as_str(&out),
        "failsafe_switch_mode = STAGE2\r\nAllowed values: STAGE1, KILL, STAGE2\r\nDefault value: STAGE1\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u8(0, 4, 99);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_sample_rate");
    assert_eq!(
        as_str(&out),
        "blackbox_sample_rate = \r\n###ERROR IN get: CORRUPTED CONFIG: blackbox_sample_rate = 99###\r\nAllowed values: 1/1, 1/2, 1/4, 1/8, 1/16\r\nDefault value: 1/4\r\n"
    );

    let v = find_value("blackbox_sample_rate");
    let mut out = capture();
    write_value(&mut out, "get", v, &[99], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: blackbox_sample_rate = 99###"
    );
    let mut out = capture();
    write_value(&mut out, "get", v, &[2], false);
    assert_eq!(as_str(&out), "1/4");
    let mut out = capture();
    write_range(&mut out, v);
    assert_eq!(as_str(&out), "Allowed values: 1/1, 1/2, 1/4, 1/8, 1/16\r\n");
    assert!(LOOKUP.get(14).is_some());
}

#[test]
fn array_two_and_default_equal() {
    let mut cfg = Config::new();
    set_bytes(&mut cfg, 62, 1, &[10, 20, 30]);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "rpm_filter_weights");
    assert_eq!(
        as_str(&out),
        "rpm_filter_weights = 10,20,30\r\nArray length: 3\r\nDefault value: 100,100,100\r\n"
    );

    let mut cfg = Config::new();
    set_bytes(&mut cfg, 92, 1, &[1, 2, 3, 4]);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "spektrum_spi_mfg_id");
    assert_eq!(
        as_str(&out),
        "spektrum_spi_mfg_id = 1,2,3,4\r\nArray length: 4\r\nDefault value: 0,0,0,0\r\n"
    );

    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "rpm_filter_weights");
    assert_eq!(
        as_str(&out),
        "rpm_filter_weights = 100,100,100\r\nArray length: 3\r\n"
    );
}

#[test]
fn bitset_two_and_default_equal() {
    let mut cfg = Config::new();
    cfg.set_u32(0, 0, 1);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_disable_pids");
    assert_eq!(
        as_str(&out),
        "blackbox_disable_pids = ON\r\nAllowed values: OFF, ON\r\nDefault value: OFF\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u32(0, 0, 0x80);
    let mut out = capture();
    // Teiltextsuche: "blackbox_disable_gyro" trifft auch
    // "blackbox_disable_gyrounfilt" (C: strcasestr).
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_disable_gyro");
    assert_eq!(
        as_str(&out),
        "blackbox_disable_gyro = ON\r\nAllowed values: OFF, ON\r\nDefault value: OFF\r\n\r\nblackbox_disable_gyrounfilt = OFF\r\nAllowed values: OFF, ON\r\n"
    );

    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_disable_rc");
    assert_eq!(
        as_str(&out),
        "blackbox_disable_rc = OFF\r\nAllowed values: OFF, ON\r\n"
    );
}

#[test]
fn string_two_and_default_equal() {
    let mut cfg = Config::new();
    set_string(&mut cfg, 63, 0, "Beta");
    let mut out = capture();
    // Teiltextsuche: "craft_name" trifft auch "osd_craft_name_pos".
    cmd_get(&cfg, &profiles(), &mut out, "get", "craft_name");
    assert_eq!(
        as_str(&out),
        "osd_craft_name_pos = 0\r\nAllowed range: 0 - 65535\r\n\r\ncraft_name = Beta\r\nString length: 1 - 16\r\nDefault value: -\r\n"
    );

    let mut cfg = Config::new();
    set_string(&mut cfg, 63, 17, "Pilot");
    let mut out = capture();
    // Teiltextsuche: "pilot_name" trifft auch "osd_pilot_name_pos".
    cmd_get(&cfg, &profiles(), &mut out, "get", "pilot_name");
    assert_eq!(
        as_str(&out),
        "osd_pilot_name_pos = 0\r\nAllowed range: 0 - 65535\r\n\r\npilot_name = Pilot\r\nString length: 1 - 16\r\nDefault value: -\r\n"
    );

    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "craft_name");
    assert_eq!(
        as_str(&out),
        "osd_craft_name_pos = 0\r\nAllowed range: 0 - 65535\r\n\r\ncraft_name = -\r\nString length: 1 - 16\r\n"
    );
}

#[test]
fn no_match_and_case_insensitive_search() {
    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "no_such_name");
    assert_eq!(
        as_str(&out),
        "###ERROR IN get: INVALID NAME: no_such_name###\r\n"
    );

    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "DYN_NOTCH_MIN");
    assert_eq!(
        as_str(&out),
        "dyn_notch_min_hz = 100\r\nAllowed range: 20 - 250\r\n"
    );
}

#[test]
fn unported_group_and_profile_sections() {
    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "gyro_lpf1_static_hz");
    assert_eq!(
        as_str(&out),
        "gyro_lpf1_static_hz = 0\r\nAllowed range: 0 - 1000\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u8(17, 64, 55);
    let mut out = capture();
    cmd_get(
        &cfg,
        &Profiles {
            pid: 1,
            rate: 2,
            battery: 1,
        },
        &mut out,
        "get",
        "thr_mid",
    );
    assert_eq!(
        as_str(&out),
        "thr_mid = 55\r\nrateprofile 2\r\nAllowed range: 0 - 100\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u16(18, 30, 4200);
    let mut out = capture();
    cmd_get(
        &cfg,
        &Profiles {
            pid: 1,
            rate: 2,
            battery: 1,
        },
        &mut out,
        "get",
        "bat_capacity",
    );
    assert_eq!(
        as_str(&out),
        "bat_capacity = 4200\r\nbattery_profile 1\r\nAllowed range: 0 - 20000\r\n"
    );

    let mut cfg = Config::new();
    cfg.set_u8(29, 242, 42);
    let mut out = capture();
    cmd_get(
        &cfg,
        &Profiles {
            pid: 1,
            rate: 2,
            battery: 1,
        },
        &mut out,
        "get",
        "p_roll",
    );
    assert_eq!(
        as_str(&out),
        "p_roll = 42\r\nprofile 1\r\nAllowed range: 0 - 250\r\n"
    );
}

#[test]
fn write_value_full_and_f007_i32() {
    // Auf F405 gibt es keinen I32-Parameter, die Tabelle wird
    // daher im Test selbst gebaut (Vorgabe).
    let v = CliValue {
        name: "test_i32",
        ty: VarType::I32,
        section: Section::Master,
        mode: Mode::Direct {
            min: -100,
            max: 100,
        },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &v, &[42, 0, 0, 0], true);
    assert_eq!(as_str(&out), "42 0 100");

    let mut out = capture();
    write_value(&mut out, "get", &v, &[42, 0, 0, 0], false);
    assert_eq!(as_str(&out), "42");

    let mut out = capture();
    write_value(&mut out, "get", &v, &[200, 0, 0, 0], true);
    assert_eq!(
        as_str(&out),
        "200\r\n###ERROR IN get: CORRUPTED CONFIG: test_i32 = 200###"
    );

    let mut out = capture();
    write_value(&mut out, "get", &v, &[0x9b, 255, 255, 255], false);
    assert_eq!(
        as_str(&out),
        "-101\r\n###ERROR IN get: CORRUPTED CONFIG: test_i32 = -101###"
    );

    let mut out = capture();
    write_range(&mut out, &v);
    assert_eq!(as_str(&out), "Allowed range: -100 - 100\r\n");

    let v32 = CliValue {
        name: "test_u32",
        ty: VarType::U32,
        section: Section::Master,
        mode: Mode::Direct { min: 0, max: 10 },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &v32, &[5, 0, 0, 0], true);
    assert_eq!(as_str(&out), "5 0 10");

    let mut out = capture();
    write_value(&mut out, "get", &v32, &[11, 0, 0, 0], true);
    assert_eq!(
        as_str(&out),
        "11\r\n###ERROR IN get: CORRUPTED CONFIG: test_u32 = 11###"
    );

    let mut out = capture();
    write_range(&mut out, &v32);
    assert_eq!(as_str(&out), "Allowed range: 0 - 10\r\n");
}

#[test]
fn identifier_prints_port_name() {
    let v = CliValue {
        name: "test_id",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Identifier { kind: 0 },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &v, &[51], false);
    assert_eq!(as_str(&out), "UART1");
    for (raw, name) in [
        (20, "VCP"),
        (52, "UART2"),
        (53, "UART3"),
        (54, "UART4"),
        (55, "UART5"),
        (56, "UART6"),
    ] {
        let mut out = capture();
        write_value(&mut out, "get", &v, &[raw], false);
        assert_eq!(as_str(&out), name);
    }
    let mut out = capture();
    write_value(&mut out, "get", &v, &[57], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: test_id = 57###"
    );

    let mut out = capture();
    write_value(&mut out, "get", &v, &[0xff], false);
    assert_eq!(as_str(&out), "NONE");

    let mut out = capture();
    write_range(&mut out, &v);
    assert_eq!(as_str(&out), "");
}

#[test]
fn equals_default_unit() {
    let bitset = CliValue {
        name: "test_bit",
        ty: VarType::U32,
        section: Section::Master,
        mode: Mode::Bitset { bit: 1 },
        pg: 0,
        offset: 0,
    };
    assert!(!equals_default(&bitset, &[0x02, 0, 0, 0], &[0x00, 0, 0, 0]));
    // Nur das Bit zaehlt; andere Bits werden wie im C ignoriert.
    assert!(equals_default(&bitset, &[0x01, 0, 0, 0], &[0x00, 0, 0, 0]));

    let array = CliValue {
        name: "test_arr",
        ty: VarType::U8,
        section: Section::Master,
        mode: Mode::Array { len: 3 },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&array, &[1, 2, 3], &[1, 2, 3]));
    assert!(!equals_default(&array, &[1, 2, 4], &[1, 2, 3]));

    let direct = CliValue {
        name: "test_direct",
        ty: VarType::U16,
        section: Section::Master,
        mode: Mode::Direct { min: 0, max: 100 },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&direct, &[100, 0], &[100, 0]));
    assert!(!equals_default(&direct, &[42, 0], &[100, 0]));

    // Strings: C vergleicht nur das erste Byte (Elementcount 1).
    let string = CliValue {
        name: "test_str",
        ty: VarType::U8,
        section: Section::Master,
        mode: Mode::String {
            min: 1,
            max: 16,
            flags: 0,
        },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&string, b"AB", b"AC"));
    assert!(!equals_default(&string, b"A", b"B"));
}

#[test]
fn bitset_boundary_bits_31_and_32() {
    // Bit 31 ist das hoechste gueltige Bit; andere Bits zaehlen nicht.
    let bit31 = CliValue {
        name: "test_bit31",
        ty: VarType::U32,
        section: Section::Master,
        mode: Mode::Bitset { bit: 31 },
        pg: 0,
        offset: 0,
    };
    assert!(!equals_default(&bit31, &[0, 0, 0, 0x80], &[0, 0, 0, 0]));
    assert!(equals_default(&bit31, &[1, 0, 0, 0], &[0, 0, 0, 0]));
    assert!(equals_default(&bit31, &[0, 0, 0, 0x80], &[0, 0, 0, 0x80]));

    let mut out = capture();
    write_value(&mut out, "get", &bit31, &[0, 0, 0, 0x80], false);
    assert_eq!(as_str(&out), "ON");
    let mut out = capture();
    write_value(&mut out, "get", &bit31, &[1, 0, 0, 0], false);
    assert_eq!(as_str(&out), "OFF");

    // Bit 32 existiert nicht: die Fallback-Maske in `equals_default`
    // vergleicht das ganze Wort, und `write_value` zeigt immer OFF.
    let bit32 = CliValue {
        name: "test_bit32",
        ty: VarType::U32,
        section: Section::Master,
        mode: Mode::Bitset { bit: 32 },
        pg: 0,
        offset: 0,
    };
    assert!(!equals_default(&bit32, &[1, 0, 0, 0], &[0, 0, 0, 0]));
    assert!(!equals_default(&bit32, &[0, 0, 0, 0x80], &[0, 0, 0, 0]));
    assert!(equals_default(
        &bit32,
        &[0xff, 0xff, 0xff, 0xff],
        &[0xff, 0xff, 0xff, 0xff]
    ));
    assert!(equals_default(&bit32, &[0, 0, 0, 0], &[0, 0, 0, 0]));

    let mut out = capture();
    write_value(&mut out, "get", &bit32, &[0xff, 0xff, 0xff, 0xff], false);
    assert_eq!(as_str(&out), "OFF");
    let mut out = capture();
    write_value(&mut out, "get", &bit32, &[0, 0, 0, 0x80], false);
    assert_eq!(as_str(&out), "OFF");
}

#[test]
fn equals_default_truncated_inputs() {
    let u16 = CliValue {
        name: "test_u16",
        ty: VarType::U16,
        section: Section::Master,
        mode: Mode::Direct { min: 0, max: 100 },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&u16, &[42, 0], &[42, 0]));
    assert!(!equals_default(&u16, &[42], &[42, 0]));
    assert!(!equals_default(&u16, &[42, 0], &[42]));
    assert!(!equals_default(&u16, &[], &[0, 0]));
    assert!(!equals_default(&u16, &[0, 0], &[]));

    let u32 = CliValue {
        name: "test_u32_trunc",
        ty: VarType::U32,
        section: Section::Master,
        mode: Mode::Direct { min: 0, max: 100 },
        pg: 0,
        offset: 0,
    };
    assert!(!equals_default(&u32, &[1, 0, 0], &[1, 0, 0, 0]));
    assert!(!equals_default(&u32, &[1, 0, 0, 0], &[1, 0, 0]));

    let array = CliValue {
        name: "test_arr_trunc",
        ty: VarType::U8,
        section: Section::Master,
        mode: Mode::Array { len: 3 },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&array, &[1, 2, 3], &[1, 2, 3]));
    assert!(!equals_default(&array, &[1, 2], &[1, 2, 3]));
    assert!(!equals_default(&array, &[1, 2, 3], &[1, 2]));
    assert!(!equals_default(&array, &[], &[1, 2, 3]));

    let array16 = CliValue {
        name: "test_arr16_trunc",
        ty: VarType::U16,
        section: Section::Master,
        mode: Mode::Array { len: 2 },
        pg: 0,
        offset: 0,
    };
    assert!(!equals_default(&array16, &[1, 0], &[1, 0, 2, 0]));
    assert!(!equals_default(&array16, &[1, 0, 2, 0], &[1, 0]));
}

#[test]
fn equals_default_signed_i8_i16_i32() {
    let i8 = CliValue {
        name: "test_i8",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Direct {
            min: -128,
            max: 127,
        },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&i8, &[0x80], &[0x80])); // -128 == -128
    assert!(!equals_default(&i8, &[0x80], &[0x7f])); // -128 != 127
    assert!(!equals_default(&i8, &[0xff], &[0x00])); // -1 != 0
    assert!(equals_default(&i8, &[0xff], &[0xff]));
    assert!(!equals_default(&i8, &[0x01], &[0x02]));
    assert!(equals_default(&i8, &[0x01], &[0x01]));

    let i8_array = CliValue {
        name: "test_i8_arr",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Array { len: 2 },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&i8_array, &[0xff, 0x80], &[0xff, 0x80]));
    assert!(!equals_default(&i8_array, &[0xff, 0x80], &[0xff, 0x7f]));
    assert!(!equals_default(&i8_array, &[0xff, 0x80], &[0x00, 0x80]));

    let i16 = CliValue {
        name: "test_i16",
        ty: VarType::I16,
        section: Section::Master,
        mode: Mode::Direct {
            min: -32768,
            max: 32767,
        },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&i16, &[0x00, 0x80], &[0x00, 0x80])); // -32768
    assert!(!equals_default(&i16, &[0x00, 0x80], &[0xff, 0x7f])); // -32768 != 32767
    assert!(!equals_default(&i16, &[0xff, 0xff], &[0x00, 0x00])); // -1 != 0

    let i32 = CliValue {
        name: "test_i32_eq",
        ty: VarType::I32,
        section: Section::Master,
        mode: Mode::Direct {
            min: -100,
            max: 100,
        },
        pg: 0,
        offset: 0,
    };
    assert!(equals_default(&i32, &[42, 0, 0, 0], &[42, 0, 0, 0]));
    assert!(!equals_default(&i32, &[42, 0, 0, 0], &[43, 0, 0, 0]));
    assert!(!equals_default(
        &i32,
        &[0xff, 0xff, 0xff, 0xff],
        &[0, 0, 0, 0]
    )); // -1 != 0
}

#[test]
fn empty_search_matches_all_and_suffix_boundary() {
    // C: strcasestr(name, "") trifft jeden Eintrag.
    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "");
    assert!(as_str(&out).starts_with(
        "gyro_hardware_lpf = NORMAL\r\nAllowed values: NORMAL, OPTION_1, OPTION_2, EXPERIMENTAL\r\n\r\ngyro_lpf1_type = PT1\r\n"
    ));
    assert!(!as_str(&out).contains("INVALID NAME"));

    // Treffer am Ende des Namens (letztes Fenster der Suche).
    let cfg = Config::new();
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "NOTCH_MIN_HZ");
    assert_eq!(
        as_str(&out),
        "dyn_notch_min_hz = 100\r\nAllowed range: 20 - 250\r\n"
    );

    // Suchbegriff laenger als jeder Name: kein Treffer.
    let cfg = Config::new();
    let mut out = capture();
    cmd_get(
        &cfg,
        &profiles(),
        &mut out,
        "get",
        "gyro_hardware_lpf_zzzzzz",
    );
    assert_eq!(
        as_str(&out),
        "###ERROR IN get: INVALID NAME: gyro_hardware_lpf_zzzzzz###\r\n"
    );
}

#[test]
fn empty_bytes_i8_is_zero() {
    let v = CliValue {
        name: "test_i8_empty",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Direct {
            min: -128,
            max: 127,
        },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &v, &[], false);
    assert_eq!(as_str(&out), "0");
    let mut out = capture();
    write_value(&mut out, "get", &v, &[], true);
    assert_eq!(as_str(&out), "0 -128 127");
    let mut out = capture();
    write_value(&mut out, "get", &v, &[0x80], false);
    assert_eq!(as_str(&out), "-128");
    let mut out = capture();
    write_value(&mut out, "get", &v, &[0x7f], false);
    assert_eq!(as_str(&out), "127");

    let id = CliValue {
        name: "test_id_empty",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Identifier { kind: 0 },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &id, &[], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: test_id_empty = 0###"
    );
}

#[test]
fn lookup_value_at_table_end_is_corrupted() {
    // Tabelle von blackbox_sample_rate hat 5 Eintraege: 4 ist
    // der letzte gueltige, 5 ist der erste ungueltige Wert.
    let v = find_value("blackbox_sample_rate");
    let mut out = capture();
    write_value(&mut out, "get", v, &[4], false);
    assert_eq!(as_str(&out), "1/16");
    let mut out = capture();
    write_value(&mut out, "get", v, &[5], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: blackbox_sample_rate = 5###"
    );

    let mut cfg = Config::new();
    cfg.set_u8(0, 4, 5);
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", "blackbox_sample_rate");
    assert_eq!(
        as_str(&out),
        "blackbox_sample_rate = \r\n###ERROR IN get: CORRUPTED CONFIG: blackbox_sample_rate = 5###\r\nAllowed values: 1/1, 1/2, 1/4, 1/8, 1/16\r\nDefault value: 1/4\r\n"
    );

    // Negativer Lookup-Index ist ebenfalls ungueltig: -1 (0xff als I8).
    let neg = CliValue {
        name: "test_lookup_neg",
        ty: VarType::I8,
        section: Section::Master,
        mode: Mode::Lookup { table: 14 },
        pg: 0,
        offset: 0,
    };
    let mut out = capture();
    write_value(&mut out, "get", &neg, &[0xff], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: test_lookup_neg = -1###"
    );
    let mut out = capture();
    write_value(&mut out, "get", &neg, &[4], false);
    assert_eq!(as_str(&out), "1/16");
    let mut out = capture();
    write_value(&mut out, "get", &neg, &[5], false); // == Tabellenlaenge
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: test_lookup_neg = 5###"
    );

    // Leerer Eintrag in der Tabelle (vtx_type, Index 2) ist ungueltig.
    let vtx = find_value("vtx_type");
    let mut out = capture();
    write_value(&mut out, "get", vtx, &[1], false);
    assert_eq!(as_str(&out), "RTC6705");
    let mut out = capture();
    write_value(&mut out, "get", vtx, &[2], false);
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: vtx_type = 2###"
    );
    let mut out = capture();
    write_value(&mut out, "get", vtx, &[6], false); // == Tabellenlaenge
    assert_eq!(
        as_str(&out),
        "\r\n###ERROR IN get: CORRUPTED CONFIG: vtx_type = 6###"
    );
}

// Gruppen mit Reset-Funktion: Standardwert unbekannt, auch nach dem Laden.
#[test]
fn loaded_function_group_has_no_default_line() {
    let v = CLI_VALUES
        .iter()
        .find(|v| {
            matches!(v.mode, Mode::Direct { min: 0, .. })
                && matches!(PG_META[v.pg as usize].reset, ResetKind::Function)
        })
        .unwrap();
    let meta = &PG_META[v.pg as usize];
    let mut cfg = Config::new();
    let data = vec![1u8; meta.count as usize * meta.elem_size as usize];
    assert!(cfg.load(v.pg as usize, &data, meta.version));
    let mut out = capture();
    cmd_get(&cfg, &profiles(), &mut out, "get", v.name);
    assert!(as_str(&out).contains("Allowed range: "));
    assert!(!as_str(&out).contains("Default value"));
}

// Fehlermeldungen nennen den aufrufenden Befehl, wie `cmdName` in C.
#[test]
fn errors_name_the_calling_command() {
    let mut out = capture();
    cmd_get(&Config::new(), &profiles(), &mut out, "set", "nope");
    assert_eq!(as_str(&out), "###ERROR IN set: INVALID NAME: nope###\r\n");
}
