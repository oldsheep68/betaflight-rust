// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `feature`, `mixer`, `map`, `board_name`, `manufacturer_id`, `signature`
//! und `mcu_id` samt ihren Abschnitten in `dump` und `diff`.

use crate::print::{print, print_linefeed, Out};
use crate::section::{count_error, errorf_line, hash_line, parse_error, printf, printf_line, Dump};
use bf_config::gen_pg::{FeatureConfig, MixerConfig, PilotConfig, RxConfig};
use bf_config::gen_tables::{FEATURE_NAMES, MIXER_NAMES};
use bf_config::pg::Config;

/// C: `strncasecmp` mit der Länge des Arguments: nur die ersten `len` Zeichen
/// zählen, `len` darf die Länge des Vergleichswortes nicht überschreiten.
fn prefix_match(text: &str, pattern: &str, len: usize) -> bool {
    len <= pattern.len() && text.as_bytes()[..len].eq_ignore_ascii_case(&pattern.as_bytes()[..len])
}

/// C: `featuresSupportedByBuild` (`src/main/config/feature.c`). SITL-Target
/// (`crates/bf-oracle-fc/shim/target.h`) plus die Vorgaben von
/// `target/common_pre.h` und `target/common_post.h`: `USE_RX_PPM` und
/// `USE_RX_PWM` sind im SITL undefined, `USE_SERIALRX`, `USE_SOFTSERIAL`,
/// `USE_GPS`, `USE_RANGEFINDER`/`USE_OPTICALFLOW`, `USE_TELEMETRY`,
/// `USE_RX_MSP`, `USE_SERVOS`, `USE_LED_STRIP` und `USE_ESC_SENSOR`
/// sind gesetzt; `USE_SOFTSERIAL`, `USE_RANGEFINDER`/`USE_OPTICALFLOW`,
/// `USE_ADC`, `USE_TRANSPONDER` und `USE_RX_SPI` sind undefined;
/// `USE_DASHBOARD` und `USE_OSD` sind undefined und `ENABLE_RX_UDP` ist 0.
const FEATURES_SUPPORTED_BY_BUILD: u32 = (1 << 2)  // INFLIGHT_ACC_CAL
    | (1 << 3) // RX_SERIAL
    | (1 << 4) // MOTOR_STOP
    | (1 << 5) // SERVO_TILT
    | (1 << 7) // GPS
    | (1 << 10) // TELEMETRY
    | (1 << 12) // 3D
    | (1 << 14) // RX_MSP
    | (1 << 16) // LED_STRIP
    | (1 << 20) // CHANNEL_FORWARDING
    | (1 << 22) // AIRMODE
    | (1 << 27) // ESC_SENSOR
    | (1 << 28); // ANTI_GRAVITY

/// C: `printFeatureList`: Kopf, dann die gesetzten Namen; Trennzeichen nur,
/// wenn der Listenindex nicht 0 ist (nicht erst ab dem zweiten Namen), am
/// Ende eine Zeile.
fn print_feature_list(out: &mut dyn Out, header: &str, mask: u32) {
    print(out, header);
    for (i, name) in FEATURE_NAMES.iter().enumerate() {
        if !name.is_empty() && (mask & (1u32 << i)) != 0 {
            if i != 0 {
                print(out, " ");
            }
            print(out, name);
        }
    }
    print_linefeed(out);
}

/// C: `printFeature`. `mask` ist die gedumpte Konfiguration, `defaultMask`
/// der Standardwert; `h` die noch fehlende Überschrift.
#[inline(never)]
pub fn print_feature(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let mask = cfg.get::<FeatureConfig>().enabledFeatures;
    let default_mask = d
        .default_of::<FeatureConfig>(cfg, 0)
        .map(|c| c.enabledFeatures)
        .unwrap_or(mask);
    let mut h = d.heading(h, false);
    for (i, name) in FEATURE_NAMES.iter().enumerate() {
        if !name.is_empty() {
            let bit = 1u32 << i;
            let equal = ((!default_mask | mask) & bit) != 0;
            h = d.heading(h, !equal);
            d.default_line(
                (default_mask | !mask) & bit != 0,
                format_args!("feature -{}", name),
            );
            d.line(equal, format_args!("feature -{}", name));
        }
    }
    for (i, name) in FEATURE_NAMES.iter().enumerate() {
        if !name.is_empty() {
            let bit = 1u32 << i;
            if (default_mask & bit) != 0 {
                d.default_line(
                    (!default_mask | mask) & bit != 0,
                    format_args!("feature {}", name),
                );
            }
            if (mask & bit) != 0 {
                let equal = (default_mask | !mask) & bit != 0;
                h = d.heading(h, !equal);
                d.line(equal, format_args!("feature {}", name));
            }
        }
    }
}

/// C: `cliFeature`
#[inline(never)]
pub fn cmd_feature(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    let mask = cfg.get::<FeatureConfig>().enabledFeatures;
    if len == 0 || prefix_match(args, "list", len) {
        print_feature_list(out, "Enabled: ", mask);
        print_feature_list(out, "Available: ", !mask & FEATURES_SUPPORTED_BY_BUILD);
        print_feature_list(out, "Unavailable: ", !FEATURES_SUPPORTED_BY_BUILD);
        return;
    }
    let (remove, text, len) = if let Some(stripped) = args.strip_prefix('-') {
        (true, stripped, len - 1)
    } else {
        (false, args, len)
    };
    let mut feature_idx = None;
    for (i, feature_name) in FEATURE_NAMES.iter().enumerate() {
        if !feature_name.is_empty() && prefix_match(text, feature_name, len) {
            feature_idx = Some(i);
            break;
        }
    }
    match feature_idx {
        Some(idx) => {
            let feature = 1u32 << idx;
            let verb;
            if (feature & FEATURES_SUPPORTED_BY_BUILD) == 0 {
                verb = "Unavailable";
            } else if remove {
                cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature;
                verb = if (mask & feature) != 0 {
                    "Disabled"
                } else {
                    "AlreadyDisabled"
                };
            } else {
                cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature;
                verb = if (mask & feature) != 0 {
                    "AlreadyEnabled"
                } else {
                    "Enabled"
                };
            }
            printf_line(out, format_args!("{} {}", verb, FEATURE_NAMES[idx]));
        }
        None => {
            errorf_line(out, name, format_args!("INVALID NAME: {}", text));
        }
    }
}

/// C: `mixerNames[mixerMode - 1]`, leer, wenn der Modus nicht in der Liste steht.
fn mixer_name(mixer_mode: u8) -> &'static str {
    MIXER_NAMES
        .get(mixer_mode.wrapping_sub(1) as usize)
        .map_or("", |n| *n)
}

/// C: `printMixer` (`cli.c` im `dump`-Abschnitt „mixer“).
#[inline(never)]
pub fn print_mixer(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let mode = cfg.get::<MixerConfig>().mixerMode;
    let default_mode = d.default_of::<MixerConfig>(cfg, 0).map(|c| c.mixerMode);
    let equal = default_mode.map(|dm| dm == mode).unwrap_or(false);
    d.heading(h, !equal);
    if let Some(dm) = default_mode {
        d.default_line(equal, format_args!("mixer {}", mixer_name(dm)));
    }
    d.line(equal, format_args!("mixer {}", mixer_name(mode)));
}

/// C: `cliMixer`
#[inline(never)]
pub fn cmd_mixer(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    if len == 0 {
        printf_line(
            out,
            format_args!("Mixer: {}", mixer_name(cfg.get::<MixerConfig>().mixerMode)),
        );
        return;
    }
    if prefix_match(args, "list", len) {
        print(out, "Available:");
        for mixer_name in MIXER_NAMES {
            printf(out, format_args!(" {}", mixer_name));
        }
        print_linefeed(out);
        return;
    }
    for (i, mixer) in MIXER_NAMES.iter().enumerate() {
        if prefix_match(args, mixer, len) {
            cfg.get_mut::<MixerConfig>().mixerMode = (i + 1) as u8;
            printf_line(
                out,
                format_args!("Mixer: {}", mixer_name(cfg.get::<MixerConfig>().mixerMode)),
            );
            return;
        }
    }
    errorf_line(out, name, format_args!("INVALID NAME: {}", args));
}

/// C: `rcChannelLetters` (`src/main/rx/rx.c`), `RX_MAPPABLE_CHANNEL_COUNT` ist 8.
const RC_CHANNEL_LETTERS: &str = "AERT12345678abcdefgh";
const RX_MAPPABLE_CHANNEL_COUNT: usize = 8;

/// C: `buf[rcmap[i]] = rcChannelLetters[i]` für `i < RX_MAPPABLE_CHANNEL_COUNT`;
/// der Text endet am ersten NUL-Byte. `buf` wird von der aufrufenden Funktion
/// bereitgestellt, damit der Text ohne Heap entsteht.
fn map_fill(rcmap: &[u8; 8], buf: &mut [u8; 16]) -> usize {
    buf.fill(0);
    for i in 0..RX_MAPPABLE_CHANNEL_COUNT {
        if (rcmap[i] as usize) < buf.len() {
            buf[rcmap[i] as usize] = RC_CHANNEL_LETTERS.as_bytes()[i];
        }
    }
    buf[..RX_MAPPABLE_CHANNEL_COUNT]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(RX_MAPPABLE_CHANNEL_COUNT)
}

/// C: `printMap`
#[inline(never)]
pub fn print_map(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let rcmap = cfg.get::<RxConfig>().rcmap;
    let default_rcmap = d.default_of::<RxConfig>(cfg, 0).map(|c| c.rcmap);
    let h = d.heading(h, false);
    let equal = default_rcmap.map(|dm| dm == rcmap).unwrap_or(true);
    d.heading(h, !equal);
    if let Some(dm) = default_rcmap {
        let mut buf = [0u8; 16];
        let len = map_fill(&dm, &mut buf);
        d.default_line(
            equal,
            format_args!("map {}", core::str::from_utf8(&buf[..len]).unwrap_or("")),
        );
    }
    let mut buf = [0u8; 16];
    let len = map_fill(&rcmap, &mut buf);
    d.line(
        equal,
        format_args!("map {}", core::str::from_utf8(&buf[..len]).unwrap_or("")),
    );
}

/// C: `parseRcChannels`: nur Zeichen aus den ersten `RX_MAPPABLE_CHANNEL_COUNT`
/// Buchstaben setzen `rcmap` (Buchstaben-Index → Position im Eingabetext).
fn parse_rc_channels(cfg: &mut Config, input: &[u8]) {
    for (position, &c) in input.iter().enumerate() {
        if let Some(index) = RC_CHANNEL_LETTERS.as_bytes().iter().position(|&b| b == c) {
            if index < RX_MAPPABLE_CHANNEL_COUNT {
                cfg.get_mut::<RxConfig>().rcmap[index] = position as u8;
            }
        }
    }
}

/// C: `cliMap`
#[inline(never)]
pub fn cmd_map(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    if len == RX_MAPPABLE_CHANNEL_COUNT {
        let mut buf = [0u8; RX_MAPPABLE_CHANNEL_COUNT];
        for (slot, input) in buf.iter_mut().zip(args.as_bytes().iter()) {
            *slot = input.to_ascii_uppercase();
        }
        for i in 0..RX_MAPPABLE_CHANNEL_COUNT {
            let valid =
                RC_CHANNEL_LETTERS.as_bytes().contains(&buf[i]) && !buf[i + 1..].contains(&buf[i]);
            if !valid {
                parse_error(out, name);
                return;
            }
        }
        parse_rc_channels(cfg, &buf);
        // C: der Eingabetext bleibt die Basis, `buf[rcmap[i]]` wird dann
        // mit `rcChannelLetters[i]` überschrieben.
        for i in 0..RX_MAPPABLE_CHANNEL_COUNT {
            let target = cfg.get::<RxConfig>().rcmap[i] as usize;
            if target < buf.len() {
                buf[target] = RC_CHANNEL_LETTERS.as_bytes()[i];
            }
        }
        printf_line(
            out,
            format_args!("map {}", core::str::from_utf8(&buf).unwrap_or("")),
        );
        return;
    } else if len > 0 {
        count_error(out, name);
        return;
    }
    let mut buf = [0u8; 16];
    let len = map_fill(&cfg.get::<RxConfig>().rcmap, &mut buf);
    printf_line(
        out,
        format_args!("map {}", core::str::from_utf8(&buf[..len]).unwrap_or("")),
    );
}

/// C: `printCraftName`
#[inline(never)]
pub fn print_craft_name(d: &mut Dump, cfg: &Config) {
    let craft_name = cfg.get::<PilotConfig>().craftName;
    let end = craft_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(craft_name.len());
    let equals_default = end == 0;
    if !(d.diff && equals_default) {
        print(d.out, "\r\n# name: ");
        if equals_default {
            print(d.out, "-");
        } else {
            for &b in &craft_name[..end] {
                d.out.put(b);
            }
        }
        print_linefeed(d.out);
    }
}

/// C: `getBoardName` / `getManufacturerId` / `getSignature` / `getUid` des
/// Boards. In C fallen diese auf `boardConfig()` zurück, wenn `BOARD_NAME`
/// nicht definiert ist; hier sind sie Teil des `Board`.
#[derive(Clone, Copy)]
pub struct Board<'a> {
    pub name: &'a str,
    pub manufacturer: &'a str,
    pub signature: Option<[u8; 32]>,
    pub uid: [u32; 3],
}

/// C: `printBoardName`: in `diff` nur bei nichtleerem Namen.
#[inline(never)]
pub fn print_board_name(d: &mut Dump, b: &Board) {
    if !d.diff || !b.name.is_empty() {
        printf_line(d.out, format_args!("board_name {}", b.name));
    }
}

/// C: `cliBoardName` (`setBoardName` schlägt fehl, solange ein Name gesetzt ist;
/// `boardInformationIsSet` entspricht hier einem nichtleeren Namen).
#[inline(never)]
pub fn cmd_board_name(b: &Board, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    if len > 0 && !b.name.is_empty() && (len != b.name.len() || !b.name.starts_with(args)) {
        errorf_line(
            out,
            name,
            format_args!("BOARD_NAME CANNOT BE CHANGED. CURRENT VALUE: '{}'", b.name),
        );
    } else if len > 0 && b.name.is_empty() {
        // Nicht gesetzt: `setBoardName` gelingt, dann wird der neue Name gedruckt.
        hash_line(out, "Set board_name.");
        printf_line(out, format_args!("board_name {}", args));
    } else {
        let mut d = Dump::command(out);
        print_board_name(&mut d, b);
    }
}

/// C: `printManufacturerId`: in `diff` nur bei nichtleerem Hersteller.
#[inline(never)]
pub fn print_manufacturer(d: &mut Dump, b: &Board) {
    if !d.diff || !b.manufacturer.is_empty() {
        printf_line(d.out, format_args!("manufacturer_id {}", b.manufacturer));
    }
}

/// C: `cliManufacturerId` (`setManufacturerId` schlägt fehl, solange ein
/// Hersteller gesetzt ist; `boardInformationIsSet` entspricht hier einem
/// nichtleeren Namen).
#[inline(never)]
pub fn cmd_manufacturer(b: &Board, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    if len > 0
        && !b.name.is_empty()
        && !b.manufacturer.is_empty()
        && (len != b.manufacturer.len() || !b.manufacturer.starts_with(args))
    {
        errorf_line(
            out,
            name,
            format_args!(
                "MANUFACTURER_ID CANNOT BE CHANGED. CURRENT VALUE: '{}'",
                b.manufacturer
            ),
        );
    } else if len > 0 && b.manufacturer.is_empty() {
        // Nicht gesetzt: `setManufacturerId` gelingt, dann wird der neue
        // Hersteller gedruckt.
        hash_line(out, "Set manufacturer_id.");
        printf_line(out, format_args!("manufacturer_id {}", args));
    } else {
        let mut d = Dump::command(out);
        print_manufacturer(&mut d, b);
    }
}

/// C: `writeSignature`: `"%02x"` je Byte, Kleinschreibung.
fn signature_hex(signature: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    for (i, &byte) in signature.iter().enumerate() {
        out[2 * i] = HEX[(byte >> 4) as usize];
        out[2 * i + 1] = HEX[(byte & 0xf) as usize];
    }
    out
}

/// C: `strtoul(temp, &end, 16)` über zwei Zeichen: `end` zeigt auf das erste
/// ungültige Zeichen; `Some` ist der erste ungültige Byte, `None` ein gültiges Paar.
fn hex_pair(pair: &[u8]) -> Result<u8, u8> {
    let value = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    match (value(pair[0]), value(pair[1])) {
        (Some(hi), Some(lo)) => Ok((hi << 4) | lo),
        (None, _) => Err(pair[0]),
        _ => Err(pair[1]),
    }
}

/// C: `cliSignature` (`SIGNATURE_LENGTH` ist 32). `signature` gesetzt
/// entspricht hier `signatureIsSet()`; ein `None` ist noch nicht gesetzt.
/// Ein erfolgreites Setzen mutiert den `Board` wie C `setSignature` den
/// globalen Zustand.
#[inline(never)]
pub fn cmd_signature(b: &mut Board, out: &mut dyn Out, name: &str, args: &str) {
    let len = args.len();
    let mut signature = [0u8; 32];
    if len > 0 {
        if len != 64 {
            errorf_line(
                out,
                name,
                format_args!("INVALID LENGTH: {} (EXPECTED: 64)", len),
            );
            return;
        }
        for (slot, pair) in signature.iter_mut().zip(args.as_bytes().chunks_exact(2)) {
            match hex_pair(pair) {
                Ok(byte) => *slot = byte,
                Err(byte) => {
                    errorf_line(
                        out,
                        name,
                        format_args!("INVALID CHARACTER FOUND: {}", byte as char),
                    );
                    return;
                }
            }
        }
    }
    match b.signature {
        Some(current) if len > 0 && signature != current => {
            errorf_line(
                out,
                name,
                format_args!(
                    "SIGNATURE CANNOT BE CHANGED. CURRENT VALUE: '{}'",
                    core::str::from_utf8(&signature_hex(&current)).unwrap_or("")
                ),
            );
        }
        Some(current) => {
            printf_line(
                out,
                format_args!(
                    "signature {}",
                    core::str::from_utf8(&signature_hex(&current)).unwrap_or("")
                ),
            );
        }
        None => {
            if len > 0 {
                // Nicht gesetzt: `setSignature` gelingt.
                b.signature = Some(signature);
                hash_line(out, "Set signature.");
                printf_line(
                    out,
                    format_args!(
                        "signature {}",
                        core::str::from_utf8(&signature_hex(&signature)).unwrap_or("")
                    ),
                );
            } else {
                print(out, "signature ");
                print_linefeed(out);
            }
        }
    }
}

/// C: `cliMcuId`: drei `"%08x"` hintereinander, auch im `dump`.
#[inline(never)]
pub fn cmd_mcu_id(b: &Board, out: &mut dyn Out) {
    printf_line(
        out,
        format_args!("mcu_id {:08x}{:08x}{:08x}", b.uid[0], b.uid[1], b.uid[2]),
    );
}
