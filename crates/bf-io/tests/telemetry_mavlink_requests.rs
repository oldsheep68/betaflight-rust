// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleichstests für Empfang, Anfragen und Antworten der MAVLink-Telemetrie
//! gegen das C-Original (T-1628, REQ-TLM-030).
mod common;

use bf_config::gen_pg::{GpsConfig, MixerConfig, TelemetryConfig};
use bf_io::data::{arming_flag, state_flag, FlightData};
use bf_io::telemetry::mavlink::commands::param_to_u32;
use bf_io::telemetry::mavlink::messages::OUTPUTS;
use bf_io::telemetry::mavlink::requests::Mavlink;
use bf_io::telemetry::mavlink::{mav_result, Action, MavInput};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::mavlink as c_mavlink;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

/// C: U_ID_0, U_ID_1, U_ID_2 des SITL-Ziels, mit dem der Vergleichsbau läuft
/// (ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h:72-74).
const UID: [u32; 3] = [0, 1, 2];

/// C: crc_accumulate (lib/modules/mavlink/checksum.h:35)
fn crc_accumulate(data: u8, crc: u16) -> u16 {
    let tmp = data ^ (crc & 0xFF) as u8;
    let tmp = tmp ^ (tmp << 4);
    (crc >> 8) ^ ((tmp as u16) << 8) ^ ((tmp as u16) << 3) ^ ((tmp as u16) >> 4)
}

/// Prüfsumme über einen Rahmenkörper (alles nach dem Startbyte) plus CRC-Zusatz.
/// C: crc_calculate + crc_accumulate_buffer + crc_accumulate(crc_extra)
fn frame_crc(body: &[u8], crc_extra: u8) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in body {
        crc = crc_accumulate(b, crc);
    }
    crc_accumulate(crc_extra, crc)
}

/// Baut einen Rahmen der Version 2 wie `mavlink_msg_…_pack` mit
/// `mavlink_msg_to_send_buffer`, aber mit frei wählbarem Absender, Laufnummer und
/// Nutzdatenlänge (auch abgeschnitten oder verlängert). Im Gegensatz zum Packen
/// wird nichts gekürzt. Das Ziel im Kopf bleibt 0; die Zielfelder stehen in den
/// Nutzdaten.
fn build_frame(seq: u8, sysid: u32, compid: u8, id: u32, crc_extra: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 16);
    f.push(0xFD);
    f.push(payload.len() as u8);
    // C: MAVLINK_IFLAG_SYSID32
    f.push(if sysid > u32::from(u8::MAX) { 0x02 } else { 0 });
    f.push(0); // compat
    f.push(seq);
    if sysid > u32::from(u8::MAX) {
        f.extend_from_slice(&sysid.to_le_bytes());
    } else {
        f.push(sysid as u8);
    }
    f.push(compid);
    let idb = id.to_le_bytes();
    if let Some(b) = idb.get(..3) {
        f.extend_from_slice(b);
    }
    f.extend_from_slice(payload);
    let crc = match f.get(1..) {
        Some(body) => frame_crc(body, crc_extra),
        None => 0,
    };
    f.push(crc as u8);
    f.push((crc >> 8) as u8);
    f
}

/// Nutzdaten eines PING: Zeit u64, Nummer u32, Zielsystem, Zielgerät.
/// C: mavlink_ping_t (lib/modules/mavlink/common/mavlink_msg_ping.h)
fn ping_payload(time_usec: u64, seq: u32, target_system: u8, target_component: u8) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&time_usec.to_le_bytes());
    p.extend_from_slice(&seq.to_le_bytes());
    p.push(target_system);
    p.push(target_component);
    p
}

/// Nutzdaten eines TIMESYNC: tc1 i64, ts1 i64, Zielsystem, Zielgerät.
/// C: mavlink_timesync_t (lib/modules/mavlink/common/mavlink_msg_timesync.h)
fn timesync_payload(tc1: i64, ts1: i64, target_system: u8, target_component: u8) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&tc1.to_le_bytes());
    p.extend_from_slice(&ts1.to_le_bytes());
    p.push(target_system);
    p.push(target_component);
    p
}

/// Nutzdaten eines COMMAND_LONG: sieben f32, Befehl u16, Zielsystem, Zielgerät,
/// Bestätigung. C: mavlink_command_long_t
fn command_long_payload(
    params: [f32; 7],
    command: u16,
    target_system: u8,
    target_component: u8,
) -> Vec<u8> {
    let mut p = Vec::new();
    for v in params {
        p.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    p.extend_from_slice(&command.to_le_bytes());
    p.push(target_system);
    p.push(target_component);
    p.push(0); // confirmation
    p
}

/// Nutzdaten eines COMMAND_INT: vier f32, x i32, y i32, z f32, Befehl u16,
/// Zielsystem, Zielgerät, frame, current, autocontinue. C: mavlink_command_int_t
fn command_int_payload(
    params: [f32; 4],
    x: i32,
    y: i32,
    z: f32,
    command: u16,
    target_system: u8,
    target_component: u8,
) -> Vec<u8> {
    let mut p = Vec::new();
    for v in params {
        p.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    p.extend_from_slice(&x.to_le_bytes());
    p.extend_from_slice(&y.to_le_bytes());
    p.extend_from_slice(&z.to_bits().to_le_bytes());
    p.extend_from_slice(&command.to_le_bytes());
    p.push(target_system);
    p.push(target_component);
    p.extend_from_slice(&[0, 0, 0]); // frame, current, autocontinue
    p
}

/// Schneidet die Nutzdaten mit Wahrscheinlichkeit 1/4 auf eine zufällige Länge
/// zu (abgeschnittene Rahmen) und hängt mit Wahrscheinlichkeit 1/8 ein paar
/// Bytes an (längere Rahmen als die Art vorsieht).
fn cut(rng: &mut Rng, payload: &[u8]) -> Vec<u8> {
    let mut out = payload.to_vec();
    if rng.next_u32().is_multiple_of(4) {
        let n = (rng.next_u32() as usize) % (out.len() + 1);
        out.truncate(n);
    } else if rng.next_u32().is_multiple_of(8) {
        for _ in 0..1 + rng.next_u32() % 8 {
            out.push(rng.next_u32() as u8);
        }
    }
    out
}

/// Nummer einer Nachricht aus ihrem Rahmen (drei Bytes ab Offset 7).
fn frame_id(frame: &[u8]) -> u32 {
    u32::from(frame[7]) | u32::from(frame[8]) << 8 | u32::from(frame[9]) << 16
}

/// Zerlegt einen Bytestrom in Rahmen: Länge im zweiten Byte, 10 Bytes Kopf
/// (bei gesetztem TARGET32-Flag 14) plus 2 Bytes Prüfsumme.
/// C: MAVLINK_IFLAG_TARGET32 = 0x04 (lib/modules/mavlink/mavlink_types.h)
fn frames(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        assert_eq!(bytes[at], 0xFD, "Startbyte bei Offset {at}");
        let head = if bytes[at + 2] & 0x04 != 0 { 14 } else { 10 };
        let end = at + head + 2 + usize::from(bytes[at + 1]);
        assert!(end <= bytes.len(), "Rahmen bei Offset {at} abgeschnitten");
        out.push(&bytes[at..end]);
        at = end;
    }
    out
}

/// GLOBAL_POSITION_INT (Nummer 33): C schreibt micros() statt millis() in
/// time_boot_ms (F-108). Zeitbytes (Nutzdaten 0..4) und Prüfsumme sind
/// ausgenommen. Unterschiedliche Längen sind erlaubt, weil die verschiedene
/// Zeit verschieden weit getrimmt wird; dann sind die Nutzbytes ab Index 4
/// auf beiden Seiten null.
fn compare_position(r: &[u8], c: &[u8], what: &str) {
    assert!(r.len() >= 12 && c.len() >= 12, "{what}: zu kurzer Rahmen");
    assert_eq!(r[0], c[0], "{what}: Startbyte");
    assert_eq!(&r[2..10], &c[2..10], "{what}: Kopf");
    let (lr, lc) = (r.len() - 12, c.len() - 12);
    for i in 4..lr.max(lc) {
        let byte = |f: &[u8], l: usize| -> u8 {
            if i < l {
                f[10 + i]
            } else {
                0
            }
        };
        assert_eq!(byte(r, lr), byte(c, lc), "{what}: Nutzbyte {i}");
    }
}

/// Vergleicht zwei Byteströme Rahmen für Rahmen; bei Nummer 33 ohne Zeit und
/// Prüfsumme (F-108).
fn compare_stream(rust: &[u8], c: &[u8], what: &str) {
    let r = frames(rust);
    let c = frames(c);
    assert_eq!(
        r.len(),
        c.len(),
        "{what}: {} gegen {} Rahmen",
        r.len(),
        c.len()
    );
    for (n, (&r, &c)) in r.iter().zip(c.iter()).enumerate() {
        let id = frame_id(c);
        let what = format!("{what}, Rahmen {n} (Nummer {id})");
        if id == 33 {
            compare_position(r, c, &what);
        } else {
            assert_bytes(r, c, &what);
        }
    }
}

/// Zerlegt den Bytestrom und liefert die COMMAND_ACK-Felder
/// (Befehl, Antwort, Zielsystem, Zielgerät). C: mavlink_command_ack_t.
/// Der Zerleger aus `bf_common` kennt die Nummer 77 nicht, darum wird hier von
/// Hand zerlegt; die Rahmen haben kein breites Ziel (Absender 1/1).
fn acks(bytes: &[u8]) -> Vec<(u16, u8, u8, u8)> {
    frames(bytes)
        .into_iter()
        .filter(|f| frame_id(f) == 77)
        .map(|f| {
            let len = usize::from(f[1]);
            let pl = f.get(10..10 + len).unwrap_or(&[]);
            let g = |i: usize| -> u8 { pl.get(i).copied().unwrap_or(0) };
            (u16::from_le_bytes([g(0), g(1)]), g(2), g(8), g(9))
        })
        .collect()
}

/// Eingang für Rust aus derselben Uhr wie C: `micros()` und `millis()` des Shims.
fn mav_input<'a>(
    us: u64,
    d: &'a FlightData,
    cfg: &'a TelemetryConfig,
    mixer_mode: u8,
) -> MavInput<'a> {
    MavInput {
        now_us: us as u32,
        now_ms: (us / 1000) as u32,
        data: d,
        cfg,
        mixer_mode,
        clock_ms: 0,
        uid: UID,
    }
}

/// Die C-Variablen, deren Änderung ein Befehl auslöst (wie im Vergleichstest
/// der Befehle, T-1630).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Effects {
    /// C: `rc_modes.c:rcModeExternalOverride`
    override_mask: u64,
    /// C: `GPS_home_llh`
    home: [i32; 3],
    /// C: `stateFlags`
    state_flags: u8,
    /// C: `armingFlags`
    arming_flags: u8,
    /// C: `mavlink.c:mavlinkRebootPending`
    reboot_pending: bool,
    /// C: `mavlink.c:mavlinkRebootToBootloader`
    reboot_bootloader: bool,
}

fn read_effects(fc: &Fc) -> Effects {
    Effects {
        override_mask: fc.read("rc_modes.c:rcModeExternalOverride"),
        home: fc.read("GPS_home_llh"),
        state_flags: fc.read("stateFlags"),
        arming_flags: fc.read("armingFlags"),
        reboot_pending: fc.read("mavlink.c:mavlinkRebootPending"),
        reboot_bootloader: fc.read("mavlink.c:mavlinkRebootToBootloader"),
    }
}

/// Die Wirkung, die der Aufrufer mit der Handlung auslöst; C hat sie im Befehl
/// schon getan. Wie im Vergleichstest der Befehle (T-1630).
fn expected_effect(
    before: &Effects,
    d: &FlightData,
    action: Action,
    min_sats: u8,
    home_once: bool,
) -> Effects {
    let mut e = *before;
    match action {
        Action::Disarm => {
            // C: disarm() (fc/core.c:574) räumt die Override auf und merkt sich
            // WAS_EVER_ARMED beim Entwaffnen.
            e.override_mask = 0;
            if (before.arming_flags & arming_flag::ARMED) != 0 {
                e.arming_flags =
                    (before.arming_flags | arming_flag::WAS_EVER_ARMED) & !arming_flag::ARMED;
            }
        }
        Action::ClearMode => {
            // C: rcModeClearExternalOverrides
            e.override_mask = 0;
        }
        Action::ForceMode(box_id) => {
            // C: rcModeClearExternalOverrides, dann rcModeSetExternalOverride(box, true)
            e.override_mask = 1u64 << box_id;
        }
        Action::HomeHere => {
            // C: GPS_reset_home_position (io/gps.c:3018)
            if ((before.state_flags & state_flag::GPS_FIX_HOME) == 0 || !home_once)
                && (before.state_flags & state_flag::GPS_FIX) != 0
                && d.gps.num_sat >= min_sats
            {
                e.home = [d.gps.lat, d.gps.lon, d.gps.alt_cm];
                e.state_flags |= state_flag::GPS_FIX_HOME;
            }
        }
        Action::Home { lat, lon, alt_cm } => {
            // C: GPS_home_llh setzen und ENABLE_STATE(GPS_FIX_HOME)
            e.home = [lat, lon, alt_cm];
            e.state_flags |= state_flag::GPS_FIX_HOME;
        }
        Action::Reboot { bootloader } => {
            // C: mavlinkRebootPending = true, mavlinkRebootToBootloader = bootloader
            e.reboot_pending = true;
            e.reboot_bootloader = bootloader;
        }
    }
    e
}

/// C und Rust mit gleicher Konfiguration, Uhr und Flugzustand.
struct Rig {
    fc: Fc,
    cfg: TelemetryConfig,
    mixer_mode: u8,
    mav: Mavlink,
    pipe: Pipe,
    us: u64,
    /// C: `gnssGetMinSats()`
    min_sats: u8,
    /// C: getMessageUpdateInterval (src/main/telemetry/mavlink.c:1483)
    c_interval: extern "C" fn(u32) -> i32,
    /// Zusammen gezählte Antwortbytes und ACK-Ergebnisse (Deckung)
    answer_bytes: usize,
    results: [usize; 4],
    actions: [usize; 6],
}

impl Rig {
    /// Startet C mit MAVLink auf UART3 und den Raten `rates` sowie Rust dazu.
    /// GPS läuft als NMEA, damit `GPS_reset_home_position` in C keinen
    /// NULL-Zeiger schreibt (wie im Vergleichstest der Befehle).
    fn new(rates: [u8; 6], t0: u64) -> Self {
        let (fc, config) = boot_telemetry(5, |cfg| {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.mavlink_extended_status_rate = rates[0];
            t.mavlink_rc_channels_rate = rates[1];
            t.mavlink_position_rate = rates[2];
            t.mavlink_extra1_rate = rates[3];
            t.mavlink_extra2_rate = rates[4];
            t.mavlink_extra3_rate = rates[5];
            let g = cfg.get_mut::<GpsConfig>();
            g.provider = 0; // GPS_NMEA
            g.gps_set_home_point_once = 0;
        });
        let tcfg = *config.get::<TelemetryConfig>();
        let mixer_mode = config.get::<MixerConfig>().mixerMode;
        // SAFETY: Signaturen aus io/gps.h und telemetry/mavlink.c.
        let min_sats = unsafe { fc.func::<extern "C" fn() -> u8>("gnssGetMinSats")() };
        let c_interval =
            unsafe { fc.func::<extern "C" fn(u32) -> i32>("mavlink.c:getMessageUpdateInterval") };
        // Die Sendezeiten plant C zur Boot-Zeit; für den Vergleich müssen sie
        // zu t0 stehen wie in `Mavlink::new` (wie im Sendeplan-Test).
        fc.set_time(t0);
        fc.call("mavlink.c:configureMAVLinkOutputMessagesIntervals");
        fc.write("mavlink.c:lastMavlinkMessageTime", 0u32);
        fc.write("mavlink.c:lastArmingDisableFlags", 0u32);
        Self {
            fc,
            cfg: tcfg,
            mixer_mode,
            mav: Mavlink::new(&tcfg, (t0 / 1000) as u32),
            pipe: Pipe::default(),
            us: t0,
            min_sats,
            c_interval,
            answer_bytes: 0,
            results: [0; 4],
            actions: [0; 6],
        }
    }

    /// Ein Rahmen an beide Seiten; vergleicht die Antworten, die Intervalle
    /// aller Nummern und die Wirkung der Handlung. Liefert die Handlungen.
    fn step(&mut self, d: &FlightData, frame: &[u8], what: &str) -> Vec<Action> {
        apply(&self.fc, d);
        let before = read_effects(&self.fc);
        self.fc.set_time(self.us);
        assert!(
            self.fc.serial_rx(PORT, frame),
            "{what}: C nimmt den Rahmen nicht"
        );
        self.pipe.rx.extend(frame.iter().copied());
        self.fc.call("handleMAVLinkTelemetry");
        let c = self.fc.serial_tx(PORT);
        let after = read_effects(&self.fc);
        let mut actions = Vec::new();
        let input = mav_input(self.us, d, &self.cfg, self.mixer_mode);
        self.mav
            .process(&input, &mut self.pipe, &mut |a| actions.push(a));
        assert_bytes(&self.pipe.tx, &c, what);
        self.answer_bytes += c.len();
        for (_, result, _, _) in acks(&c) {
            if let Some(slot) = self.results.get_mut(usize::from(result)) {
                *slot += 1;
            }
        }
        self.pipe.tx.clear();
        for id in OUTPUTS.iter().copied().chain([4u32, 148, 999]) {
            assert_eq!(
                self.mav.schedule.interval_us(id),
                (self.c_interval)(id),
                "{what}: Intervall der Nummer {id}"
            );
        }
        let expected = match actions.as_slice() {
            [] => before,
            [a] => expected_effect(&before, d, *a, self.min_sats, false),
            _ => panic!("{what}: mehr als eine Handlung pro Nachricht"),
        };
        assert_eq!(after, expected, "{what}: Wirkung der Handlung");
        for a in &actions {
            let slot = match a {
                Action::Disarm => 0,
                Action::ClearMode => 1,
                Action::ForceMode(_) => 2,
                Action::HomeHere => 3,
                Action::Home { .. } => 4,
                Action::Reboot { .. } => 5,
            };
            if let Some(s) = self.actions.get_mut(slot) {
                *s += 1;
            }
        }
        actions
    }
}

/// Der eigene Rahmenbau muss der C-Bibliothek entsprechen: je Art ein Rahmen
/// mit Absender 1/1 gegen `bf_oracle_fc::mavlink::pack` auf Kanal 1 (der die
/// Laufnummer der Antworten auf Kanal 0 unberührt lässt).
#[test]
fn builder_matches_c_library() {
    let (fc, _cfg) = boot_telemetry(5, |_| {});
    let cases: [(u32, u8, Vec<u8>); 4] = [
        (
            4,
            237,
            ping_payload(0x1122_3344_5566_7788, 0x99AA_BBCC, 1, 2),
        ),
        (111, 34, timesync_payload(-5, 42, 1, 1)),
        (
            76,
            152,
            command_long_payload([1.0, -2.0, 3.5, 0.25, 52.5, 13.25, 100.0], 179, 1, 1),
        ),
        (
            75,
            158,
            command_int_payload([1.0, 2.0, 3.0, 4.0], -7, 8, 90.5, 179, 1, 1),
        ),
    ];
    for (id, crc_extra, payload) in cases {
        let c = c_mavlink::pack(&fc, 1, id, crc_extra, 0, &payload);
        // pack kürzt Nullen am Ende; Länge und Laufnummer kommen aus dem C-Rahmen
        let len = usize::from(c[1]);
        let seq = c[4];
        let rust = build_frame(seq, 1, 1, id, crc_extra, &payload[..len]);
        assert_bytes(&rust, &c, &format!("Rahmen Nummer {id}"));
    }
}

/// 20000 zufällige Nachrichten aller vier Arten gegen C: Ziele 0/0, 1/1, 1/2,
/// 2/1, bekannte und unbekannte Befehle, Grenzwerte in param1 und param2,
/// abgeschnittene Nutzdaten, verschiedene Absender (auch breiter als 8 Bit).
/// Antworten, Intervalle und Wirkungen müssen gleich sein. Neustart-Befehle
/// (246 mit 1 oder 3) gehen nicht an C, das sonst wirklich neu startete.
#[test]
fn random_messages_match_c() {
    let mut rng = Rng::new(1628);
    let mut rig = Rig::new([0; 6], 1_000_000);
    /// Absender: meist 1/1, auch andere und breiter als 8 Bit (SYSID32).
    const SENDERS: [(u32, u8); 7] = [
        (1, 1),
        (2, 1),
        (42, 190),
        (255, 2),
        (256, 1),
        (0x1234_5678, 3),
        (0, 1),
    ];
    const TARGETS: [(u8, u8); 4] = [(0, 0), (1, 1), (1, 2), (2, 1)];
    /// Bekannte und unbekannte Befehle. C: MAV_CMD_…
    const COMMANDS: [u16; 11] = [520, 512, 511, 400, 176, 20, 179, 246, 999, 0, 31];
    /// param1: Nummern der Antworten, Ausgabenummern, 0, 1, 2, 999, -1, NaN.
    const PARAM1: [f32; 25] = [
        4.0,
        111.0,
        77.0,
        148.0,
        300.0,
        395.0,
        435.0,
        437.0,
        244.0,
        1.0,
        35.0,
        24.0,
        33.0,
        49.0,
        242.0,
        30.0,
        0.0,
        74.0,
        147.0,
        0.0,
        1.0,
        2.0,
        999.0,
        -1.0,
        f32::NAN,
    ];
    /// param2: 0 bis 9, -1, 999, 1000, 50000, 1e7 (endlich, damit C definiert bleibt).
    const PARAM2: [f32; 15] = [
        0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, -1.0, 999.0, 1000.0, 50000.0, 1e7,
    ];
    /// param3/param4 werden von keinem Handler gelesen.
    const PARAM34: [f32; 5] = [0.0, 1.0, -1.0, 2.5, f32::NAN];
    /// param5/param6: Grad, |Wert| klein genug, dass C beim Runden definiert bleibt.
    const PARAM56: [f32; 11] = [
        0.0,
        1.0,
        -1.0,
        52.5,
        -52.5,
        13.25,
        180.0,
        -180.0,
        0.005,
        f32::NAN,
        f32::INFINITY,
    ];
    /// param7 und z: Meter, ebenso im definierten Bereich.
    const PARAM7: [f32; 10] = [
        0.0,
        1.0,
        -1.0,
        100.0,
        5000.0,
        -500.0,
        0.005,
        -0.005,
        f32::NAN,
        f32::NEG_INFINITY,
    ];
    let pick = |rng: &mut Rng, n: usize| -> usize { (rng.next_u32() as usize) % n };

    let mut compared = 0usize;
    let mut kinds = [0usize; 4];
    let mut targets = [0usize; 4];
    while compared < 20_000 {
        rig.us += u64::from(rng.next_u32() % 20_001);
        let mut d = random_data(&mut rng);
        d.arming_disable_flags = 0;
        let (sysid, compid) = SENDERS[pick(&mut rng, SENDERS.len())];
        let ti = pick(&mut rng, TARGETS.len());
        let (ts, tc) = TARGETS[ti];
        let seq = rng.next_u32() as u8;
        let kind = pick(&mut rng, 4);
        let mut what =
            format!("Nachricht {compared}: Art {kind}, Absender {sysid}/{compid}, Ziel {ts}/{tc}");
        let frame = match kind {
            0 => {
                let time_usec = (u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32());
                let seq_no = rng.next_u32();
                let payload = cut(&mut rng, &ping_payload(time_usec, seq_no, ts, tc));
                build_frame(seq, sysid, compid, 4, 237, &payload)
            }
            1 => {
                // Meist eine Anfrage (tc1 = 0), manchmal eine Antwort (ignoriert).
                let tc1 = if rng.next_u32().is_multiple_of(4) {
                    i64::from(rng.next_u32())
                } else {
                    0
                };
                let ts1 = (i64::from(rng.next_u32()) << 32) | i64::from(rng.next_u32());
                let payload = cut(&mut rng, &timesync_payload(tc1, ts1, ts, tc));
                build_frame(seq, sysid, compid, 111, 34, &payload)
            }
            2 => {
                let command = COMMANDS[pick(&mut rng, COMMANDS.len())];
                let param1 = PARAM1[pick(&mut rng, PARAM1.len())];
                let param2 = PARAM2[pick(&mut rng, PARAM2.len())];
                if command == 246 && (param1 == 1.0 || param1 == 3.0) {
                    // Neustart nicht an C schicken
                    continue;
                }
                if command == 511
                    && param_to_u32(param1, u32::MAX).is_some_and(|id| OUTPUTS.contains(&id))
                    && param2.is_finite()
                    && param2 > 0.0
                {
                    // C-FIX(F-109): C sendet eine frisch eingeschaltete Nachricht
                    // zu ihrem veralteten Termin, Rust nach einem Intervall —
                    // absichtlich verschieden, darum nicht byteweise vergleichbar.
                    continue;
                }
                let params = [
                    param1,
                    param2,
                    PARAM34[pick(&mut rng, PARAM34.len())],
                    PARAM34[pick(&mut rng, PARAM34.len())],
                    PARAM56[pick(&mut rng, PARAM56.len())],
                    PARAM56[pick(&mut rng, PARAM56.len())],
                    PARAM7[pick(&mut rng, PARAM7.len())],
                ];
                what.push_str(&format!(", Befehl {command}, param1 {param1:e}"));
                let payload = cut(&mut rng, &command_long_payload(params, command, ts, tc));
                build_frame(seq, sysid, compid, 76, 152, &payload)
            }
            _ => {
                let command = COMMANDS[pick(&mut rng, COMMANDS.len())];
                let param1 = PARAM1[pick(&mut rng, PARAM1.len())];
                if command == 246 && (param1 == 1.0 || param1 == 3.0) {
                    continue;
                }
                let params = [
                    param1,
                    PARAM2[pick(&mut rng, PARAM2.len())],
                    PARAM34[pick(&mut rng, PARAM34.len())],
                    PARAM34[pick(&mut rng, PARAM34.len())],
                ];
                let x = rng.next_u32() as i32;
                let y = rng.next_u32() as i32;
                let z = PARAM7[pick(&mut rng, PARAM7.len())];
                what.push_str(&format!(
                    ", Befehl {command}, param1 {param1:e}, x {x}, y {y}"
                ));
                let payload = cut(
                    &mut rng,
                    &command_int_payload(params, x, y, z, command, ts, tc),
                );
                build_frame(seq, sysid, compid, 75, 158, &payload)
            }
        };
        rig.step(&d, &frame, &what);
        kinds[kind] += 1;
        targets[ti] += 1;
        compared += 1;
    }
    assert!(
        kinds.iter().all(|&n| n > 0),
        "nicht jede Art kam vor: {kinds:?}"
    );
    assert!(
        targets.iter().all(|&n| n > 0),
        "nicht jedes Ziel kam vor: {targets:?}"
    );
    // Deckung: es wurden wirklich geantwortet, alle vier Ergebnisse und alle
    // Handlungen außer dem Neustart (der nicht an C geht) kamen vor.
    assert!(
        rig.answer_bytes > 100_000,
        "kaum Antworten: {}",
        rig.answer_bytes
    );
    assert!(
        rig.results.iter().all(|&n| n > 0),
        "nicht jedes Ergebnis kam vor: {:?}",
        rig.results
    );
    assert!(
        rig.actions[..5].iter().all(|&n| n > 0),
        "nicht jede Handlung kam vor: {:?}",
        rig.actions
    );
}

/// 200 Bytes auf einmal: beide Seiten lesen höchstens 64 Bytes je Aufruf, die
/// Antworten müssen je Aufruf gleich sein. Der Strom endet mitten in einem
/// Rahmen, der auf den nächsten Aufruf wartet.
#[test]
fn budget_64_per_call() {
    let mut rng = Rng::new(1629);
    let mut rig = Rig::new([0; 6], 1_000_000);
    let mut d = random_data(&mut rng);
    d.arming_disable_flags = 0;

    // Strom aus nachrichtlichen Rahmen ohne Handlungen, zusammen über 200 Bytes
    let mut stream = Vec::new();
    let builders: [fn(&mut Rng) -> Vec<u8>; 5] = [
        |rng| {
            let payload = ping_payload(
                (u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32()),
                rng.next_u32(),
                0,
                0,
            );
            build_frame(rng.next_u32() as u8, 1, 1, 4, 237, &payload)
        },
        |rng| {
            let payload = timesync_payload(0, i64::from(rng.next_u32()), 0, 0);
            build_frame(rng.next_u32() as u8, 1, 1, 111, 34, &payload)
        },
        |rng| {
            let payload = command_long_payload([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 520, 1, 1);
            build_frame(rng.next_u32() as u8, 2, 1, 76, 152, &payload)
        },
        |rng| {
            let payload = command_long_payload([999.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 999, 1, 1);
            build_frame(rng.next_u32() as u8, 1, 1, 76, 152, &payload)
        },
        |rng| {
            let payload = command_int_payload([0.0, 0.0, 0.0, 0.0], 0, 0, 0.0, 999, 1, 1);
            build_frame(rng.next_u32() as u8, 1, 1, 75, 158, &payload)
        },
    ];
    let mut n = 0usize;
    while stream.len() < 200 {
        stream.extend_from_slice(&builders[n % builders.len()](&mut rng));
        n += 1;
    }
    stream.truncate(200);

    apply(&rig.fc, &d);
    assert!(rig.fc.serial_rx(PORT, &stream));
    rig.pipe.rx.extend(stream.iter().copied());
    // 200 Bytes in vier Aufrufen: 64 + 64 + 64 + 8
    for call in 0..4 {
        rig.us += 5_000;
        rig.fc.set_time(rig.us);
        rig.fc.call("handleMAVLinkTelemetry");
        let c = rig.fc.serial_tx(PORT);
        let input = mav_input(rig.us, &d, &rig.cfg, rig.mixer_mode);
        rig.mav.process(&input, &mut rig.pipe, &mut |_| {});
        assert_bytes(&rig.pipe.tx, &c, &format!("Aufruf {call}"));
        rig.pipe.tx.clear();
        let remaining = 200usize.saturating_sub(64 * (call + 1));
        assert_eq!(
            rig.pipe.rx.len(),
            remaining,
            "Aufruf {call}: Rust hat {} Bytes gelesen statt {}",
            200 - remaining - rig.pipe.rx.len(),
            64.min(remaining + 64)
        );
    }
    assert!(
        rig.pipe.rx.is_empty(),
        "nach vier Aufrufen ist der Strom leer"
    );
}

/// Eine Anfrage, die den Sendeplan nicht aus dem Takt bringt: PING und
/// TIMESYNC, Fähigkeiten und Nachrichten anfordern, das Intervall auf den
/// Konfigurationswert stellen (param2 = 0; kürzere Intervalle würde der
/// C-FIX(F-109) absichtlich anders behandeln) oder ein unbekannter Befehl.
fn request_frame(rng: &mut Rng) -> Vec<u8> {
    let seq = rng.next_u32() as u8;
    match rng.next_u32() % 8 {
        0 => {
            let payload = ping_payload(
                (u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32()),
                rng.next_u32(),
                0,
                0,
            );
            build_frame(seq, 1, 1, 4, 237, &payload)
        }
        1 => {
            let payload = ping_payload(7, 9, 1, 1); // Antwort, wird nicht wiederholt
            build_frame(seq, 1, 1, 4, 237, &payload)
        }
        2 => {
            let payload = timesync_payload(0, i64::from(rng.next_u32()), 0, 0);
            build_frame(seq, 1, 1, 111, 34, &payload)
        }
        3 => {
            let param1 = [0.0f32, 1.0][(rng.next_u32() % 2) as usize];
            let payload = command_long_payload([param1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 520, 1, 1);
            build_frame(seq, 1, 1, 76, 152, &payload)
        }
        4 => {
            let ids = [148.0f32, 300.0, 395.0, 435.0, 437.0, 244.0, 999.0, 4.0];
            let param1 = ids[(rng.next_u32() as usize) % ids.len()];
            let param2 = [0.0f32, 1.0, 9.0][(rng.next_u32() % 3) as usize];
            let payload =
                command_long_payload([param1, param2, 0.0, 0.0, 0.0, 0.0, 0.0], 512, 1, 1);
            build_frame(seq, 1, 1, 76, 152, &payload)
        }
        5 => {
            let param1 = OUTPUTS[(rng.next_u32() as usize) % OUTPUTS.len()] as f32;
            // param2 = 0: Rate aus der Konfiguration, also keine Änderung
            let payload = command_long_payload([param1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 511, 1, 1);
            build_frame(seq, 1, 1, 76, 152, &payload)
        }
        6 => {
            let payload = command_long_payload([0.0; 7], 999, 1, 1);
            build_frame(seq, 1, 1, 76, 152, &payload)
        }
        _ => {
            let payload = command_int_payload([0.0; 4], 0, 0, 0.0, 999, 1, 1);
            build_frame(seq, 1, 1, 75, 158, &payload)
        }
    }
}

/// Raten eingeschaltet, 5 s Betrieb mit Anfragen dazwischen: gleiche
/// Reihenfolge der Rahmen (Nummer 33 ohne Zeit, F-108).
#[test]
fn rates_with_requests_match_c() {
    let mut rng = Rng::new(1630);
    let mut rig = Rig::new([50, 25, 10, 50, 25, 10], 1_000_000);
    let t0 = rig.us;
    let t_end = t0 + 5_000_000;
    while rig.us < t_end {
        rig.us += 1_000 + u64::from(rng.next_u32() % 14_001);
        let mut d = random_data(&mut rng);
        d.arming_disable_flags = 0;
        apply(&rig.fc, &d);
        // Anfragen erst, wenn der Phasenversatz aus der Konfiguration verbraucht
        // ist (sonst zöge der C-FIX(F-109) den nächsten Termin vor)
        let frame =
            (rig.us > t0 + 100_000 && rng.next_u32() % 10 < 3).then(|| request_frame(&mut rng));
        rig.fc.set_time(rig.us);
        if let Some(f) = &frame {
            assert!(rig.fc.serial_rx(PORT, f));
            rig.pipe.rx.extend(f.iter().copied());
        }
        rig.fc.call("handleMAVLinkTelemetry");
        let c = rig.fc.serial_tx(PORT);
        let input = mav_input(rig.us, &d, &rig.cfg, rig.mixer_mode);
        rig.mav.process(&input, &mut rig.pipe, &mut |_| {});
        compare_stream(&rig.pipe.tx, &c, &format!("5 s Betrieb bei {} µs", rig.us));
        rig.pipe.tx.clear();
    }
}

/// Ohne C: ein nicht endliches param2 in 511 wird abgelehnt (C-FIX(F-109),
/// auch -unendlich und NaN), ein endliches wird angenommen, und der Neustart
/// liefert die Handlung zusammen mit der Antwort.
#[test]
fn fixes_without_c() {
    let mut config = test_config();
    {
        let t = config.get_mut::<TelemetryConfig>();
        t.mavlink_extended_status_rate = 0;
        t.mavlink_rc_channels_rate = 0;
        t.mavlink_position_rate = 0;
        t.mavlink_extra1_rate = 0;
        t.mavlink_extra2_rate = 0;
        t.mavlink_extra3_rate = 0;
    }
    let cfg = *config.get::<TelemetryConfig>();
    let d = FlightData::default(); // nicht scharf, Neustart erlaubt
    let mut mav = Mavlink::new(&cfg, 0);
    let mut pipe = Pipe::default();
    let mut actions: Vec<Action> = Vec::new();

    let run =
        |mav: &mut Mavlink, pipe: &mut Pipe, actions: &mut Vec<Action>, frame: &[u8], us: u64| {
            pipe.rx.extend(frame.iter().copied());
            let input = mav_input(us, &d, &cfg, 3);
            mav.process(&input, pipe, &mut |a| actions.push(a));
        };

    // param2 unendlich, -unendlich und NaN in 511: DENIED, Intervall bleibt aus
    for param2 in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let payload = command_long_payload([0.0, param2, 0.0, 0.0, 0.0, 0.0, 0.0], 511, 1, 1);
        let frame = build_frame(0, 1, 1, 76, 152, &payload);
        run(&mut mav, &mut pipe, &mut actions, &frame, 1_000_000);
        assert_eq!(
            acks(&pipe.tx),
            [(511, mav_result::DENIED, 1, 1)],
            "param2 {param2:?} muss abgelehnt werden"
        );
        assert!(actions.is_empty(), "param2 {param2:?}: keine Handlung");
        assert_eq!(
            mav.schedule.interval_us(0),
            -1,
            "param2 {param2:?}: Intervall unverändert"
        );
        pipe.tx.clear();
    }

    // Endliches param2 wird angenommen: 1e7 ms/1000 = 10000 ms
    let payload = command_long_payload([0.0, 1e7, 0.0, 0.0, 0.0, 0.0, 0.0], 511, 1, 1);
    let frame = build_frame(0, 1, 1, 76, 152, &payload);
    run(&mut mav, &mut pipe, &mut actions, &frame, 1_000_000);
    assert_eq!(acks(&pipe.tx), [(511, mav_result::ACCEPTED, 1, 1)]);
    assert_eq!(mav.schedule.interval_us(0), 10_000_000);
    pipe.tx.clear();

    // Neustart als COMMAND_LONG und COMMAND_INT: Handlung und Antwort
    for (param1, bootloader) in [(1.0f32, false), (3.0f32, true)] {
        let payload = command_long_payload([param1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 246, 1, 1);
        let frame = build_frame(0, 1, 1, 76, 152, &payload);
        run(&mut mav, &mut pipe, &mut actions, &frame, 1_000_000);
        assert_eq!(actions, [Action::Reboot { bootloader }], "param1 {param1}");
        assert_eq!(acks(&pipe.tx), [(246, mav_result::ACCEPTED, 1, 1)]);
        actions.clear();
        pipe.tx.clear();
    }
    let payload = command_int_payload([1.0, 0.0, 0.0, 0.0], 0, 0, 0.0, 246, 1, 1);
    let frame = build_frame(0, 1, 1, 75, 158, &payload);
    run(&mut mav, &mut pipe, &mut actions, &frame, 1_000_000);
    assert_eq!(actions, [Action::Reboot { bootloader: false }]);
    assert_eq!(acks(&pipe.tx), [(246, mav_result::ACCEPTED, 1, 1)]);
}

/// Rahmen der Version 1 (0xFE): Länge, Laufnummer, System, Gerät, Nummer
/// (ein Byte), Nutzdaten, Prüfsumme. C: mavlink_parse_char, Zweig IN_MAVLINK1.
fn build_v1(seq: u8, sysid: u8, compid: u8, id: u8, crc_extra: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0xFE, payload.len() as u8, seq, sysid, compid, id];
    f.extend_from_slice(payload);
    let crc = frame_crc(&f[1..], crc_extra);
    f.push(crc as u8);
    f.push((crc >> 8) as u8);
    f
}

/// Rahmen der Version 1 erreichen die Handler wie Rahmen der Version 2, und
/// die Antworten bleiben Version 2 (C setzt OUT_MAVLINK1 nirgends,
/// mavlink_helpers.h:1119). Neuer Deckungsbereich: die übrigen Tests bauen
/// nur Rahmen der Version 2.
#[test]
fn v1_frames_match_c() {
    let mut rng = Rng::new(1633);
    let mut d = random_data(&mut rng);
    d.arming_disable_flags = 0;
    let cases: [(&str, Vec<u8>); 3] = [
        (
            "v1 PING Anfrage 0/0",
            build_v1(0, 1, 1, 4, 237, &ping_payload(7, 9, 0, 0)),
        ),
        (
            "v1 COMMAND_LONG 999",
            build_v1(0, 1, 1, 76, 152, &command_long_payload([0.0; 7], 999, 1, 1)),
        ),
        (
            "v1 TIMESYNC Anfrage 0/0",
            build_v1(0, 1, 1, 111, 34, &timesync_payload(0, 42, 0, 0)),
        ),
    ];
    for (what, frame) in cases {
        let mut rig = Rig::new([0; 6], 1_000_000);
        apply(&rig.fc, &d);
        rig.fc.set_time(rig.us);
        assert!(
            rig.fc.serial_rx(PORT, &frame),
            "{what}: C nimmt den Rahmen nicht"
        );
        rig.pipe.rx.extend(frame.iter().copied());
        rig.fc.call("handleMAVLinkTelemetry");
        let c = rig.fc.serial_tx(PORT);
        let input = mav_input(rig.us, &d, &rig.cfg, rig.mixer_mode);
        rig.mav.process(&input, &mut rig.pipe, &mut |_| {});
        assert_bytes(&rig.pipe.tx, &c, what);
    }
}
