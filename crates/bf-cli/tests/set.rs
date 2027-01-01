// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::print::Out;
use bf_cli::set::cmd_set;
use bf_cli::value::Profiles;
use bf_config::gen_pg::PG_META;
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

fn profiles() -> Profiles {
    Profiles {
        pid: 0,
        rate: 0,
        battery: 0,
    }
}

fn run(cfg: &mut Config, args: &str) -> String {
    let mut out = capture();
    cmd_set(cfg, &profiles(), &mut out, args);
    as_str(&out).to_owned()
}

fn run_with(cfg: &mut Config, prof: &Profiles, args: &str) -> String {
    let mut out = capture();
    cmd_set(cfg, prof, &mut out, args);
    as_str(&out).to_owned()
}

// Function-Gruppen (Unported im frischen Config) per `load` auf
// `Loaded` bringen, damit `cmd_set` die Wertpruefung erreicht.
fn load_group(cfg: &mut Config, idx: usize) {
    let meta = PG_META.get(idx).unwrap();
    let size = (meta.count as usize) * (meta.elem_size as usize);
    assert!(cfg.load(idx, &vec![0u8; size], meta.version));
}

fn u16_at(cfg: &Config, pg: usize, off: usize) -> u16 {
    cfg.u16_at(pg, off)
}

fn i16_at(cfg: &Config, pg: usize, off: usize) -> i16 {
    cfg.u16_at(pg, off) as i16
}

fn i8_at(cfg: &Config, pg: usize, off: usize) -> i8 {
    cfg.u8_at(pg, off) as i8
}

fn byte_at(cfg: &Config, pg: usize, off: usize) -> u8 {
    cfg.u8_at(pg, off)
}

fn bytes_at(cfg: &Config, pg: usize, off: usize, len: usize) -> Vec<u8> {
    cfg.bytes(pg).get(off..off + len).unwrap().to_vec()
}

#[test]
fn direct_u16_boundaries_and_text() {
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 20"),
        "dyn_notch_min_hz set to 20"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 20);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 250"),
        "dyn_notch_min_hz set to 250"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 250);

    // Grenze minus 1 und plus 1: unveraendert.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 19"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 20 - 250\r\n"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 100);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 251"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 20 - 250\r\n"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 100);

    // Text statt Zahl: atoi("abc") = 0, unter der Untergrenze.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = abc"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 20 - 250\r\n"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 100);

    // Rest nach den Ziffern wird ignoriert.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 100xyz"),
        "dyn_notch_min_hz set to 100"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 100);

    // Ueberlauf saettigt statt Panic und ist ungueltig.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz = 99999999999999999999"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 20 - 250\r\n"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 100);

    // Leerzeichen um '=' und Gross-/Kleinschreibung.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "DYN_NOTCH_MIN_HZ=42"),
        "dyn_notch_min_hz set to 42"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 42);
}

#[test]
fn direct_u8_and_i8_and_i16_boundaries() {
    // dyn_notch_count: U8, 0..=7
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_count = 7"),
        "dyn_notch_count set to 7"
    );
    assert_eq!(byte_at(&cfg, 75, 6), 7);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_count = 8"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 0 - 7\r\n"
    );
    assert_eq!(byte_at(&cfg, 75, 6), 3); // Default

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_count = -1"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: 0 - 7\r\n"
    );
    assert_eq!(byte_at(&cfg, 75, 6), 3);

    // frsky_spi_offset: I8, -127..=127
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "frsky_spi_offset = -127"),
        "frsky_spi_offset set to -127"
    );
    assert_eq!(i8_at(&cfg, 94, 4), -127);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "frsky_spi_offset = 127"),
        "frsky_spi_offset set to 127"
    );
    assert_eq!(i8_at(&cfg, 94, 4), 127);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "frsky_spi_offset = 128"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: -127 - 127\r\n"
    );
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "frsky_spi_offset = -128"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: -127 - 127\r\n"
    );

    // align_board_roll: I16, -180..=360
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "align_board_roll = -180"),
        "align_board_roll set to -180"
    );
    assert_eq!(i16_at(&cfg, 80, 0), -180);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "align_board_roll = 360"),
        "align_board_roll set to 360"
    );
    assert_eq!(i16_at(&cfg, 80, 0), 360);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "align_board_roll = 361"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: -180 - 360\r\n"
    );
    assert_eq!(
        run(&mut cfg, "align_board_roll = -181"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed range: -180 - 360\r\n"
    );
}

#[test]
fn direct_u32_boundaries() {
    // flysky_spi_tx_id: U32, 0..=4294967295
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "flysky_spi_tx_id = 4294967295"),
        "flysky_spi_tx_id set to 4294967295"
    );
    assert_eq!(cfg.u32_at(93, 0), 4294967295);

    // `unsigned long` hat auf dem STM32 32 Bit: `strtoul` saettigt auf
    // `ULONG_MAX`, und ein Minus negiert modulo 2^32.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "flysky_spi_tx_id = 4294967296"),
        "flysky_spi_tx_id set to 4294967295"
    );
    assert_eq!(cfg.u32_at(93, 0), u32::MAX);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "flysky_spi_tx_id = -1"),
        "flysky_spi_tx_id set to 4294967295"
    );
    assert_eq!(cfg.u32_at(93, 0), u32::MAX);
}

#[test]
fn lookup_case_insensitive_and_invalid() {
    // blackbox_sample_rate: Tabelle 14, pg 0, Offset 4
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "blackbox_sample_rate = 1/2"),
        "blackbox_sample_rate set to 1/2"
    );
    assert_eq!(byte_at(&cfg, 0, 4), 1);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "blackbox_sample_rate = 1/16"),
        "blackbox_sample_rate set to 1/16"
    );
    assert_eq!(byte_at(&cfg, 0, 4), 4);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "blackbox_sample_rate = 1/3"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed values: 1/1, 1/2, 1/4, 1/8, 1/16\r\n"
    );
    assert_eq!(byte_at(&cfg, 0, 4), 2); // Default 1/4

    // yaw_control_reversed: I8 Lookup OFF/ON, pg 69, Offset 2
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "yaw_control_reversed = on"),
        "yaw_control_reversed set to ON"
    );
    assert_eq!(i8_at(&cfg, 69, 2), 1);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "yaw_control_reversed = YES"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed values: OFF, ON\r\n"
    );
}

#[test]
fn bitset_preserves_other_bits() {
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "blackbox_disable_pids = ON"),
        "blackbox_disable_pids set to ON"
    );
    assert_eq!(cfg.u32_at(0, 0), 1);

    let mut cfg = Config::new();
    cfg.set_u32(0, 0, 0x2);
    assert_eq!(
        run(&mut cfg, "blackbox_disable_pids = ON"),
        "blackbox_disable_pids set to ON"
    );
    assert_eq!(cfg.u32_at(0, 0), 0x3);

    let mut cfg = Config::new();
    cfg.set_u32(0, 0, 0x3);
    assert_eq!(
        run(&mut cfg, "blackbox_disable_rc = OFF"),
        "blackbox_disable_rc set to OFF"
    );
    assert_eq!(cfg.u32_at(0, 0), 0x1);

    let mut cfg = Config::new();
    cfg.set_u32(0, 0, 0x3);
    assert_eq!(
        run(&mut cfg, "blackbox_disable_pids = YES"),
        "###ERROR IN set: INVALID VALUE###\r\nAllowed values: OFF, ON\r\n"
    );
    assert_eq!(cfg.u32_at(0, 0), 0x3);
}

#[test]
fn array_valid_too_many_missing_and_range() {
    // rpm_filter_weights: U8, len 3, pg 62, Offset 1
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 10,20,30"),
        "rpm_filter_weights set to 10,20,30"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![10, 20, 30]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 10, 20 ,30"),
        "rpm_filter_weights set to 10,20,30"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![10, 20, 30]);

    // Zu viele Werte.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,2,3,4"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    // Fehlende Elemente.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,2"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    // Grenze plus 1 fuer U8 und negatives Element.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 255,0,0"),
        "rpm_filter_weights set to 255,0,0"
    );
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 256,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = -1,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );

    // Abschliessendes Komma und leeres Token.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,2,3,"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,,3"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
}

#[test]
fn string_set_clear_and_too_long() {
    // craft_name: pg 63, Offset 0, 1..=16
    let mut cfg = Config::new();
    assert_eq!(run(&mut cfg, "craft_name = Beta"), "craft_name set to Beta");
    assert_eq!(
        bytes_at(&cfg, 63, 0, 16),
        b"Beta\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()
    );

    let mut cfg = Config::new();
    assert_eq!(run(&mut cfg, "craft_name = -"), "craft_name set to -");
    assert_eq!(bytes_at(&cfg, 63, 0, 16), vec![0u8; 16]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "craft_name = ThisNameIsTooLong"),
        "###ERROR IN set: STRING MUST BE 1-16 CHARACTERS OR '-' FOR EMPTY###\r\n###ERROR IN set: INVALID VALUE###\r\nString length: 1 - 16\r\n"
    );
    assert_eq!(bytes_at(&cfg, 63, 0, 16), vec![0u8; 16]);
}

#[test]
fn unknown_name_and_no_equals_and_listing() {
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "no_such_name = 1"),
        "###ERROR IN set: INVALID NAME: no_such_name = 1###\r\n"
    );

    // Ohne '=' wird cmd_get aufgerufen.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz"),
        "dyn_notch_min_hz = 100\r\nAllowed range: 20 - 250\r\n"
    );

    // Leer: Aufzaehlung ohne Bereichswerte.
    let mut cfg = Config::new();
    let out = run(&mut cfg, "");
    assert!(out.starts_with("Current settings: \r\n"));
    assert!(out.contains("dyn_notch_min_hz = 100\r\n"));

    // '*': Aufzaehlung mit Bereichswerten.
    let mut cfg = Config::new();
    let out = run(&mut cfg, "*");
    assert!(out.starts_with("Current settings: \r\n"));
    assert!(out.contains("dyn_notch_min_hz = 100 20 250\r\n"));
}

#[test]
fn unported_is_rejected_and_identifier_takes_names() {
    // gyro_lpf1_static_hz liegt in pg 20 (Function/Unported).
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "gyro_lpf1_static_hz = 500"),
        "###ERROR IN set: NOT AVAILABLE IN THIS BUILD###\r\n"
    );
    assert_eq!(u16_at(&cfg, 20, 4), 0);

    // blackbox_uart: Identifier, pg 0, Offset 8
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "blackbox_uart = 51"),
        "###ERROR IN set: INVALID VALUE###\r\n"
    );
    assert_eq!(byte_at(&cfg, 0, 8), 0xff); // Default unveraendert
    assert_eq!(
        run(&mut cfg, "blackbox_uart = uart6"),
        "blackbox_uart set to UART6"
    );
    assert_eq!(byte_at(&cfg, 0, 8), 56);
    run(&mut cfg, "blackbox_uart = none");
    assert_eq!(byte_at(&cfg, 0, 8), 0xff);
}

#[test]
fn array_trailing_comma_followed_by_space_is_accepted() {
    // C: cliParseArrayValue bricht nach dem abschliessenden Komma
    // erst nach dem Leerzeichen-UEberspringen ab; `p - 1` ist dann
    // ein Leerzeichen, nicht das Komma, also gilt der Wert.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,2,3, "),
        "rpm_filter_weights set to 1,2,3"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![1, 2, 3]);
}

#[test]
fn unsigned_array_sign_only_token_is_rejected() {
    // `strtoul` ohne Ziffern liefert endptr == p: ungültig.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = +,1,2"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);
}

#[test]
fn array_filling_group_to_the_end() {
    // flysky_spi_rf_channels: 16 U8 ab Offset 4 in einer 20-Byte-
    // Gruppe, also genau bis ans Gruppenende.
    let mut cfg = Config::new();
    assert_eq!(
        run(
            &mut cfg,
            "flysky_spi_rf_channels = 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16"
        ),
        "flysky_spi_rf_channels set to 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16"
    );
    assert_eq!(
        bytes_at(&cfg, 93, 4, 16),
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
}

#[test]
fn signed_array_invalid_tokens() {
    // acc_calibration: I16, len 4, pg 25, Offset 4.
    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = abc,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    // Ueber i32::MAX: strtol-Wert ausserhalb der i32-Grenze.
    assert_eq!(
        run(&mut cfg, "acc_calibration = 9999999999,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    // Nur ein Vorzeichen, keine Ziffern.
    assert_eq!(
        run(&mut cfg, "acc_calibration = +,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    // Genau -2^63: strtol saettigt auf i64::MIN, ausserhalb i32.
    assert_eq!(
        run(&mut cfg, "acc_calibration = -9223372036854775808,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);
}

#[test]
fn i16_array_boundaries() {
    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = 1,2,3,4"),
        "acc_calibration set to 1,2,3,4"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![1, 0, 2, 0, 3, 0, 4, 0]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    // Untergrenze i16: -32768 ist gueltig.
    assert_eq!(
        run(&mut cfg, "acc_calibration = -32768,0,0,0"),
        "acc_calibration set to -32768,0,0,0"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0x00, 0x80, 0, 0, 0, 0, 0, 0]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    // Obergrenze i16: 32767 ist gueltig.
    assert_eq!(
        run(&mut cfg, "acc_calibration = 32767,0,0,0"),
        "acc_calibration set to 32767,0,0,0"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0xff, 0x7f, 0, 0, 0, 0, 0, 0]);

    // Grenze plus und minus 1: ungültig, unveraendert.
    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = 32768,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = -32769,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);
}

#[test]
fn i8_array_boundaries() {
    // osd_rcchannels: I8, len 4, pg 51, Offset 93.
    let mut cfg = Config::new();
    load_group(&mut cfg, 51);
    assert_eq!(
        run(&mut cfg, "osd_rcchannels = 127,-128,0,0"),
        "osd_rcchannels set to 127,-128,0,0"
    );
    assert_eq!(bytes_at(&cfg, 51, 93, 4), vec![127, 0x80, 0, 0]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 51);
    assert_eq!(
        run(&mut cfg, "osd_rcchannels = 128,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 51, 93, 4), vec![0u8; 4]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 51);
    assert_eq!(
        run(&mut cfg, "osd_rcchannels = -129,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 51, 93, 4), vec![0u8; 4]);
}

#[test]
fn rateprofile_offset_uses_element_size_times_index() {
    // thr_mid: U8, RateProfile, pg 17, Offset 0, elem_size 32.
    // Mit rate = 2 muss Offset 64 geschrieben werden.
    let mut cfg = Config::new();
    load_group(&mut cfg, 17);
    let prof = Profiles {
        pid: 0,
        rate: 2,
        battery: 0,
    };
    assert_eq!(
        run_with(&mut cfg, &prof, "thr_mid = 42"),
        "thr_mid set to 42"
    );
    assert_eq!(byte_at(&cfg, 17, 64), 42);
    assert_eq!(byte_at(&cfg, 17, 34), 0);
}

#[test]
fn array_plus_sign_is_not_negative() {
    // `strtol`/`strtoul` mit `+`: Wert bleibt positiv.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = +5,+6,+7"),
        "rpm_filter_weights set to 5,6,7"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![5, 6, 7]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = +1,+2,+3,+4"),
        "acc_calibration set to 1,2,3,4"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![1, 0, 2, 0, 3, 0, 4, 0]);
}

#[test]
fn string_overwrite_nonempty_value() {
    // WRITEONCE ist nicht gesetzt (flags 0): ein vorhandener
    // String darf durch einen anderen ersetzt werden.
    let mut cfg = Config::new();
    assert_eq!(run(&mut cfg, "craft_name = Beta"), "craft_name set to Beta");
    assert_eq!(
        run(&mut cfg, "craft_name = Gamma"),
        "craft_name set to Gamma"
    );
    assert_eq!(
        bytes_at(&cfg, 63, 0, 16),
        b"Gamma\0\0\0\0\0\0\0\0\0\0\0".to_vec()
    );
}

#[test]
fn array_trailing_garbage_after_number_is_rejected() {
    // C: cliParseArrayValue akzeptiert nach einer Zahl nur Leerzeichen,
    // Komma oder Stringende. Rest macht den ganzen Wert ungueltig.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1x,2,3"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,2,3x"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 12, 20y,30"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    // Gleicher Rest nach einer Zahl im signierten Array.
    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration = 1x,0,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 4\r\n"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![0u8; 8]);
}

#[test]
fn batteryprofile_offset_uses_element_size_times_index() {
    // bat_capacity: U16, BatteryProfile, pg 18, Offset 8,
    // elem_size 22. Mit battery = 1 muss Offset 30, mit
    // battery = 2 Offset 52 geschrieben werden.
    let mut cfg = Config::new();
    load_group(&mut cfg, 18);
    let prof = Profiles {
        pid: 0,
        rate: 0,
        battery: 1,
    };
    assert_eq!(
        run_with(&mut cfg, &prof, "bat_capacity = 1234"),
        "bat_capacity set to 1234"
    );
    assert_eq!(u16_at(&cfg, 18, 30), 1234);
    assert_eq!(u16_at(&cfg, 18, 8), 0);
    assert_eq!(u16_at(&cfg, 18, 52), 0);

    let mut cfg = Config::new();
    load_group(&mut cfg, 18);
    let prof = Profiles {
        pid: 0,
        rate: 0,
        battery: 2,
    };
    assert_eq!(
        run_with(&mut cfg, &prof, "bat_capacity = 5678"),
        "bat_capacity set to 5678"
    );
    assert_eq!(u16_at(&cfg, 18, 52), 5678);
    assert_eq!(u16_at(&cfg, 18, 30), 0);
    assert_eq!(u16_at(&cfg, 18, 8), 0);

    // U8 in derselben Gruppe: cbat_alert_percent, Offset 11 -> 33.
    let mut cfg = Config::new();
    load_group(&mut cfg, 18);
    let prof = Profiles {
        pid: 0,
        rate: 0,
        battery: 1,
    };
    assert_eq!(
        run_with(&mut cfg, &prof, "cbat_alert_percent = 42"),
        "cbat_alert_percent set to 42"
    );
    assert_eq!(byte_at(&cfg, 18, 33), 42);
    assert_eq!(byte_at(&cfg, 18, 11), 0);
}

#[test]
fn leading_form_feed_is_whitespace_for_numbers() {
    // C: strtol/strtoul ueberspringen fuehrende Whitespace, darunter
    // auch Form Feed (0x0c). Nur ' ' wird vor dem '='-Wert
    // abgeschnitten; der Rest muss im Parser ueberspringen.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "dyn_notch_min_hz =\u{000c}20"),
        "dyn_notch_min_hz set to 20"
    );
    assert_eq!(u16_at(&cfg, 75, 0), 20);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "frsky_spi_offset =\u{000c}-127"),
        "frsky_spi_offset set to -127"
    );
    assert_eq!(i8_at(&cfg, 94, 4), -127);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "flysky_spi_tx_id =\u{000c}4294967295"),
        "flysky_spi_tx_id set to 4294967295"
    );
    assert_eq!(cfg.u32_at(93, 0), 4294967295);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights =\u{000c}10,20,30"),
        "rpm_filter_weights set to 10,20,30"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![10, 20, 30]);

    let mut cfg = Config::new();
    load_group(&mut cfg, 25);
    assert_eq!(
        run(&mut cfg, "acc_calibration =\u{000c}1,2,3,4"),
        "acc_calibration set to 1,2,3,4"
    );
    assert_eq!(bytes_at(&cfg, 25, 4, 8), vec![1, 0, 2, 0, 3, 0, 4, 0]);
}

#[test]
fn unsigned_array_whitespace_before_negative_is_rejected() {
    // Vor einem negativen Element steht hier ein Tab, nicht ' ':
    // die Vorpruefung auf '-' sieht das Zeichen nicht, strtoul
    // muss es ueberspringen und liefert einen Wert > UINT32_MAX.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights =\t-12,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 0,\t-12,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights =\u{000c}-12,0,0"),
        "###ERROR IN set: INVALID VALUE###\r\nArray length: 3\r\n"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![100, 100, 100]);

    // `-0` ist die Ausnahme: strtoul liefert 0, also gueltig.
    // Ein Parser, der nach '-' eine Ziffer zu viel ueberspringt,
    // findet hier keine Ziffer und lehnt den Wert ab.
    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights =\t-0,0,0"),
        "rpm_filter_weights set to 0,0,0"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![0, 0, 0]);

    let mut cfg = Config::new();
    assert_eq!(
        run(&mut cfg, "rpm_filter_weights = 1,\t-0,2"),
        "rpm_filter_weights set to 1,0,2"
    );
    assert_eq!(bytes_at(&cfg, 62, 1, 3), vec![1, 0, 2]);
}
