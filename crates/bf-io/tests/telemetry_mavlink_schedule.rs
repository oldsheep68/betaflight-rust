// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleichstests für den MAVLink-Sendeplan gegen das C-Original sowie
//! Tests der C-FIX(F-109)-Korrekturen ohne C.
mod common;

use bf_common::mavlink::Encoder;
use bf_config::gen_pg::{MixerConfig, TelemetryConfig};
use bf_io::data::{sensors, state_flag, FlightData};
use bf_io::telemetry::mavlink::messages::OUTPUTS;
use bf_io::telemetry::mavlink::schedule::Schedule;
use bf_io::telemetry::mavlink::MavInput;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

/// Eingang für Rust aus derselben Uhr wie C: `micros()` und `millis()` des Shims.
fn input<'a>(us: u64, d: &'a FlightData, cfg: &'a TelemetryConfig, mixer_mode: u8) -> MavInput<'a> {
    MavInput {
        now_us: us as u32,
        now_ms: (us / 1000) as u32,
        data: d,
        cfg,
        mixer_mode,
        clock_ms: 0,
        uid: [0; 3],
    }
}

/// Nummer einer Nachricht aus ihrem Rahmen (drei Bytes ab Offset 7).
fn frame_id(frame: &[u8]) -> u32 {
    u32::from(frame[7]) | u32::from(frame[8]) << 8 | u32::from(frame[9]) << 16
}

/// Zerlegt einen Bytestrom in Rahmen: Länge im zweiten Byte, 12 Bytes Rand
/// (10 Bytes Kopf, 2 Bytes Prüfsumme).
fn frames(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        assert_eq!(bytes[at], 0xFD, "Startbyte bei Offset {at}");
        let end = at + 12 + usize::from(bytes[at + 1]);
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

/// Laufendes Intervall in ms aus `interval_us`; -1 (aus) wird zu `u32::MAX`.
/// Gilt für die kleinen Intervalle, die die Vergleichstests verwenden.
fn to_ms(us: i32) -> u32 {
    if us < 0 {
        u32::MAX
    } else {
        us as u32 / 1000
    }
}

/// C: getMessageUpdateInterval (src/main/telemetry/mavlink.c:1483)
fn c_interval_us(fc: &Fc, id: u32) -> i32 {
    // SAFETY: Signatur aus dem C-Quelltext.
    unsafe { fc.func::<extern "C" fn(u32) -> i32>("mavlink.c:getMessageUpdateInterval")(id) }
}

/// C: setMessageUpdateInterval (src/main/telemetry/mavlink.c:1504)
fn c_set_interval(fc: &Fc, id: u32, ms: u32) -> bool {
    // SAFETY: Signatur aus dem C-Quelltext.
    unsafe {
        fc.func::<extern "C" fn(u32, u32) -> bool>("mavlink.c:setMessageUpdateInterval")(id, ms)
    }
}

/// Telemetrie-Konfiguration ohne C: Raten in der Reihenfolge der Config-Felder
/// (extended_status, rc_channels, position, extra1, extra2, extra3).
fn tcfg(rates: [u8; 6], min_txbuff: u8) -> TelemetryConfig {
    let mut config = test_config();
    let t = config.get_mut::<TelemetryConfig>();
    t.mavlink_extended_status_rate = rates[0];
    t.mavlink_rc_channels_rate = rates[1];
    t.mavlink_position_rate = rates[2];
    t.mavlink_extra1_rate = rates[3];
    t.mavlink_extra2_rate = rates[4];
    t.mavlink_extra3_rate = rates[5];
    t.mavlink_min_txbuff = min_txbuff;
    *config.get::<TelemetryConfig>()
}

/// C und Rust mit gleicher Konfiguration und Uhr für die Vergleichstests.
struct Rig {
    fc: Fc,
    cfg: TelemetryConfig,
    mixer_mode: u8,
    sched: Schedule,
    encoder: Encoder,
    pipe: Pipe,
    us: u64,
}

impl Rig {
    /// Startet C mit MAVLink auf UART3 und den Raten `rates`, ruft
    /// `configureMAVLinkOutputMessagesIntervals` zur selben Zeit wie
    /// `Schedule::new` auf und stellt die C-Merker auf 0.
    fn new(rates: [u8; 6], min_txbuff: u8, t0: u64) -> Self {
        let (fc, config) = boot_telemetry(5, |cfg| {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.mavlink_extended_status_rate = rates[0];
            t.mavlink_rc_channels_rate = rates[1];
            t.mavlink_position_rate = rates[2];
            t.mavlink_extra1_rate = rates[3];
            t.mavlink_extra2_rate = rates[4];
            t.mavlink_extra3_rate = rates[5];
            t.mavlink_min_txbuff = min_txbuff;
        });
        let tcfg = *config.get::<TelemetryConfig>();
        let mixer_mode = config.get::<MixerConfig>().mixerMode;
        fc.set_time(t0);
        fc.call("mavlink.c:configureMAVLinkOutputMessagesIntervals");
        fc.write("mavlink.c:lastMavlinkMessageTime", 0u32);
        fc.write("mavlink.c:lastArmingDisableFlags", 0u32);
        Self {
            fc,
            cfg: tcfg,
            mixer_mode,
            sched: Schedule::new(&tcfg, (t0 / 1000) as u32),
            encoder: Encoder::default(),
            pipe: Pipe::default(),
            us: t0,
        }
    }

    /// Stellt den Sendeplan beider Seiten auf die jetzige Zeit und die Merker auf 0.
    fn resync(&mut self) {
        self.fc.set_time(self.us);
        self.fc
            .call("mavlink.c:configureMAVLinkOutputMessagesIntervals");
        self.fc.write("mavlink.c:lastMavlinkMessageTime", 0u32);
        self.fc.write("mavlink.c:lastArmingDisableFlags", 0u32);
        self.sched = Schedule::new(&self.cfg, (self.us / 1000) as u32);
    }

    /// Ein Schritt um `advance_us`: Flugzustand und Pufferstand an beide Seiten,
    /// dann `handleMAVLinkTelemetry` gegen `Schedule::process` vergleichen.
    /// Liefert die Nummern der gesendeten Rahmen.
    fn step(
        &mut self,
        advance_us: u64,
        d: &FlightData,
        tx_free: Option<u8>,
        what: &str,
    ) -> Vec<u32> {
        self.us += advance_us;
        apply(&self.fc, d);
        self.fc.set_time(self.us);
        match tx_free {
            Some(free) => {
                self.fc.write("mavlink.c:txbuff_valid", true);
                self.fc.write("mavlink.c:txbuff_free", free);
            }
            None => self.fc.write("mavlink.c:txbuff_valid", false),
        }
        self.fc.call("handleMAVLinkTelemetry");
        let c = self.fc.serial_tx(PORT);
        let inp = input(self.us, d, &self.cfg, self.mixer_mode);
        self.sched
            .process(&inp, tx_free, &mut self.encoder, &mut self.pipe);
        compare_stream(&self.pipe.tx, &c, what);
        let ids = frames(&self.pipe.tx).iter().map(|f| frame_id(f)).collect();
        self.pipe.tx.clear();
        ids
    }
}

/// Ein STATUSTEXT-Schritt: Startsperren `flags` setzen und vergleichen.
fn status_step(rig: &mut Rig, d: &FlightData, flags: u32, what: &str) -> Vec<u32> {
    let mut d = *d;
    d.arming_disable_flags = flags;
    rig.step(10_000, &d, Some(100), what)
}

/// Lässt den Plan ohne C einen Durchgang bei `us` laufen; liefert die Nummern
/// der gesendeten Rahmen.
fn run(
    sched: &mut Schedule,
    cfg: &TelemetryConfig,
    d: &FlightData,
    us: u64,
    tx_free: Option<u8>,
    encoder: &mut Encoder,
    pipe: &mut Pipe,
) -> Vec<u32> {
    let inp = input(us, d, cfg, 3);
    sched.process(&inp, tx_free, encoder, pipe);
    let ids = frames(&pipe.tx).iter().map(|f| frame_id(f)).collect();
    pipe.tx.clear();
    ids
}

/// 60 s Flug in Schritten von 1 bis 15 ms gegen C: gesendete Bytes und
/// Intervalle müssen gleich sein. Mit und ohne tx_free-Meldung, Puffergrenze
/// 0, 33 und 100, Raten je Gruppe zufällig 0 bis 60.
#[test]
fn flight_60s_matches_c() {
    let mut rng = Rng::new(1626);
    for (with_tx_free, min_txbuff) in [
        (false, 0u8),
        (false, 33),
        (false, 100),
        (true, 0),
        (true, 33),
        (true, 100),
    ] {
        let rates = [
            (rng.next_u32() % 61) as u8,
            (rng.next_u32() % 61) as u8,
            (rng.next_u32() % 61) as u8,
            (rng.next_u32() % 61) as u8,
            (rng.next_u32() % 61) as u8,
            (rng.next_u32() % 61) as u8,
        ];
        let t0 = 1_000_000u64;
        let mut rig = Rig::new(rates, min_txbuff, t0);
        let mut sent = 0usize;
        while rig.us < t0 + 60_000_000 {
            let advance = 1_000 + u64::from(rng.next_u32() % 14_001);
            let d = random_data(&mut rng);
            let tx_free = with_tx_free.then(|| (rng.next_u32() % 101) as u8);
            let what = format!(
                "tx_free {with_tx_free}, Minimum {min_txbuff}, Raten {rates:?}, {} µs",
                rig.us + advance
            );
            sent += rig.step(advance, &d, tx_free, &what).len();
        }
        if with_tx_free && min_txbuff == 100 {
            // Freier Puffer höchstens 100 %: nie mehr als das Minimum
            assert_eq!(sent, 0, "Minimum 100 muss alles sperren");
        } else {
            assert!(
                sent > 0,
                "tx_free {with_tx_free}, Minimum {min_txbuff}: nichts gesendet"
            );
        }
    }
}

/// `interval_us` für alle Nummern und 999 gegen C; `set_interval` mit 0, 1, 19,
/// 20, 500 und u32::MAX gegen C. Sendzeitpunkte werden nur verglichen, wenn das
/// neue Intervall nicht kürzer ist als das laufende (C-FIX(F-109) ändert das
/// Verhalten sonst absichtlich).
#[test]
fn intervals_match_c() {
    // Intervalle je Gruppe: 1000, 500, 200, 100, 20 ms und aus
    let rates = [1u8, 2, 5, 10, 50, 0];
    let mut rig = Rig::new(rates, 0, 1_000_000);
    // Mit GPS-Sensor und Fix senden alle zehn Nachrichten auch etwas
    let d = FlightData {
        motor_count: 4,
        sensors: sensors::GPS,
        state_flags: state_flag::GPS_FIX | state_flag::GPS_FIX_HOME,
        ..Default::default()
    };

    for id in OUTPUTS.iter().copied().chain([999u32]) {
        assert_eq!(
            rig.sched.interval_us(id),
            c_interval_us(&rig.fc, id),
            "Nummer {id}"
        );
    }

    for id in OUTPUTS.iter().copied().chain([999u32]) {
        for v in [0u32, 1, 19, 20, 500, u32::MAX] {
            rig.us += 10_000_000; // 10 s vergehen lassen
            rig.resync();
            // 100 ms ohne Senden vergehen lassen: der Phasenversatz 3*i aus
            // der Neukonfiguration ist dann verbraucht und beide Seiten
            // halten denselben nächsten Zeitpunkt.
            rig.us += 100_000;
            let now_ms = (rig.us / 1000) as u32;
            let before_ms = to_ms(rig.sched.interval_us(id));
            let rust_ok = rig.sched.set_interval(id, v, &rig.cfg, now_ms);
            let c_ok = c_set_interval(&rig.fc, id, v);
            assert_eq!(rust_ok, c_ok, "Nummer {id}, Wert {v}: Rückgabe");
            let after_us = rig.sched.interval_us(id);
            assert_eq!(
                after_us,
                c_interval_us(&rig.fc, id),
                "Nummer {id}, Wert {v}: Intervall"
            );
            if to_ms(after_us) >= before_ms {
                // Nicht kürzer als das laufende Intervall: die Sendzeitpunkte
                // müssen mit C übereinstimmen (1500 ms in 10-ms-Schritten).
                let mut seen = false;
                for _ in 0..150 {
                    let ids = rig.step(10_000, &d, Some(100), &format!("Nummer {id}, Wert {v}"));
                    seen |= ids.contains(&id);
                }
                if to_ms(after_us) != u32::MAX && id != 999 {
                    assert!(seen, "Nummer {id}, Wert {v}: in 1500 ms nicht gesendet");
                }
            }
        }
    }
}

/// STATUSTEXT für jede der 30 Sperren einzeln, 500 zufällige Kombinationen und
/// alle zusammen gegen C; nur bei geänderten Sperren, nicht wenn alle weg sind.
#[test]
fn statustext_matches_c() {
    let mut rng = Rng::new(1627);
    // Alle Raten 0: außer STATUSTEXT wird nichts gesendet
    let mut rig = Rig::new([0; 6], 0, 1_000_000);
    let d = random_data(&mut rng);

    for bit in 0..30u32 {
        let ids = status_step(&mut rig, &d, 1u32 << bit, &format!("Sperre {bit}"));
        assert_eq!(ids, [253], "Sperre {bit}: genau ein STATUSTEXT");
        assert!(
            status_step(&mut rig, &d, 0, &format!("Sperre {bit} weg")).is_empty(),
            "Sperre {bit} weg: nichts senden"
        );
    }
    // Unveränderte Sperren senden nichts
    status_step(&mut rig, &d, 0b101, "Kombination 5");
    assert!(
        status_step(&mut rig, &d, 0b101, "Kombination 5 erneut").is_empty(),
        "unveränderte Sperren senden nichts"
    );
    // 500 zufällige Kombinationen der 30 Sperren
    for n in 0..500 {
        let flags = rng.next_u32() & 0x3FFF_FFFF;
        status_step(&mut rig, &d, flags, &format!("Kombination {n}"));
    }
    // Alle zusammen: der Text wird auf 49 Zeichen gekürzt
    let ids = status_step(&mut rig, &d, 0x3FFF_FFFF, "alle zusammen");
    assert_eq!(ids, [253], "alle zusammen: genau ein STATUSTEXT");
    assert!(
        status_step(&mut rig, &d, 0, "alle weg").is_empty(),
        "alle weg: nichts senden"
    );
    // Bits ohne Namen lösen trotzdem eine Meldung aus (Text bleibt der Vorspann)
    let ids = status_step(&mut rig, &d, 1u32 << 31, "Bit 31");
    assert_eq!(ids, [253], "Bit 31: genau ein STATUSTEXT");
}

/// C-FIX(F-109) ohne C: von 10 Minuten auf 1 s verkürzt kommt die nächste
/// Nachricht nach 1 s, nicht nach dem alten Intervall.
#[test]
fn shorten_interval_pulls_next_forward() {
    let cfg = tcfg([0, 0, 0, 0, 1, 0], 0); // extra2 = 1 Hz -> 1000 ms
    let d = FlightData::default();
    let mut sched = Schedule::new(&cfg, 0);
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();

    // HEARTBEAT (Nummer 0) auf 10 Minuten stellen; der bereits geplante Termin
    // aus der Konfiguration bleibt (nur vorziehen, nie hinaus schieben)
    assert!(sched.set_interval(0, 600_000, &cfg, 0));
    assert_eq!(sched.interval_us(0), 600_000_000);
    // VFR_HUD (74) teilt den Strom extra2; abschalten, damit nur Nummer 0 sendet
    assert!(sched.set_interval(74, u32::MAX, &cfg, 0));

    // Erster Termin aus der Konfiguration: 1000 ms plus Phase 3*7 = 1021 ms
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        1_020_000,
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            1_021_000,
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );
    // Danach läge der nächste Termin 10 Minuten voraus (601_021 ms)

    // Verkürzen auf 1 s zur Zeit 2000 ms: der Termin wird auf 3000 ms vorgezogen
    assert!(sched.set_interval(0, 1000, &cfg, 2000));
    assert_eq!(sched.interval_us(0), 1_000_000);
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        2_999_000,
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            3_000_000,
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0],
        "nächste Nachricht 1 s nach dem Verkürzen"
    );
}

/// C-FIX(F-109) ohne C: lange Intervalle meldet `interval_us` in 64 Bit auf
/// i32::MAX begrenzt; C würde hier in 32 Bit überlaufen.
#[test]
fn long_interval_reports_i32_max() {
    let cfg = tcfg([0; 6], 0);
    let mut sched = Schedule::new(&cfg, 0);

    // 80 Minuten
    assert!(sched.set_interval(0, 4_800_000, &cfg, 0));
    assert_eq!(sched.interval_us(0), i32::MAX);
    // Grenze: 2_147_483 ms * 1000 passt noch in i32, 2_147_484 ms nicht mehr
    assert!(sched.set_interval(0, 2_147_483, &cfg, 0));
    assert_eq!(sched.interval_us(0), 2_147_483_000);
    assert!(sched.set_interval(0, 2_147_484, &cfg, 0));
    assert_eq!(sched.interval_us(0), i32::MAX);
    // Unbekannte Nummer und abgeschaltet
    assert_eq!(sched.interval_us(999), 0);
    assert!(sched.set_interval(0, u32::MAX, &cfg, 0));
    assert_eq!(sched.interval_us(0), -1);
    assert!(!sched.set_interval(999, 20, &cfg, 0));
}

/// C-FIX(F-109) ohne C: Fälligkeit und Vorziehen über den Überlauf von now_ms
/// hinweg sowie die 20-ms-Sperre über den Überlauf von now_us hinweg.
#[test]
fn now_overflow() {
    let cfg = tcfg([0; 6], 0);
    let d = FlightData::default();
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    let at = |ms: u32| u64::from(ms) * 1000;

    // Einschalten kurz vor dem Überlauf: next = (MAX-10) + 20 = 9 (überlaufen)
    let mut sched = Schedule::new(&cfg, 0);
    assert!(sched.set_interval(0, 20, &cfg, u32::MAX - 10));
    // Vor dem Überlauf ist 9 noch Zukunft: nicht fällig
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        at(u32::MAX - 5),
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        at(5),
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    // Nach dem Überlauf bei 9 fällig, dann alle 20 ms
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            at(9),
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        at(25),
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            at(29),
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );

    // Vorziehen über den Überlauf: next = (MAX-10) + 100 = 89, verkürzt zur
    // Zeit MAX-5 auf 20 ms -> Kandidat (MAX-5)+20 = 14, also von 89 auf 14
    let mut sched = Schedule::new(&cfg, 0);
    assert!(sched.set_interval(0, 100, &cfg, u32::MAX - 10));
    assert!(sched.set_interval(0, 20, &cfg, u32::MAX - 5));
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        at(u32::MAX - 5),
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        at(13),
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            at(14),
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );

    // Ohne tx_free gilt die 20-ms-Sperre auch über den Überlauf von now_us
    // hinweg. HEARTBEAT (0) fällig bei 4_294_950 ms, ATTITUDE (30) bei
    // 4_294_955 ms; die Uhr in µs läuft bei 4_294_967_296 über.
    let mut sched = Schedule::new(&cfg, 0);
    assert!(sched.set_interval(0, 20, &cfg, 4_294_930));
    assert!(sched.set_interval(30, 20, &cfg, 4_294_935));
    // Sperre offen (letzte Sendung bei 0), nur HEARTBEAT fällig
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            4_294_950_000,
            None,
            &mut encoder,
            &mut pipe
        ),
        [0]
    );
    // now_us = 1000 (übergelaufen), now_ms = 4_294_968: ATTITUDE wäre fällig,
    // aber seit der letzten Sendung sind erst 18_296 µs vergangen -> Sperre zu
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        4_294_968_296,
        None,
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    // now_us = 3000: 20_296 µs seit der letzten Sendung -> Sperre offen,
    // beide fällig; ATTITUDE (Index 6) kommt vor HEARTBEAT (Index 7)
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            4_294_970_296,
            None,
            &mut encoder,
            &mut pipe
        ),
        [30, 0]
    );
}

/// Gegenprüfung T-5626: Tor-Vergleiche an der exakten Grenze gegen C.
/// Ohne tx_free öffnet die 20-ms-Sperre ab genau 20_000 µs (>=, nicht >),
/// mit tx_free sendet C ab genau `Minimum + 1` (frei > Minimum, nicht >=).
#[test]
fn gate_boundaries_match_c() {
    let d = |flags: u32| FlightData {
        motor_count: 4,
        arming_disable_flags: flags,
        ..Default::default()
    };
    // Ohne tx_free: Sperre ab genau 20_000 µs seit der letzten Sendung
    let mut rig = Rig::new([0; 6], 0, 1_000_000);
    assert_eq!(rig.step(30_000, &d(1), None, "30 ms: Tor auf"), [253]);
    assert!(
        rig.step(19_999, &d(2), None, "19_999 µs: Tor zu")
            .is_empty(),
        "19_999 µs darf nicht senden"
    );
    assert_eq!(rig.step(1, &d(2), None, "20_000 µs: Tor auf"), [253]);
    // Mit tx_free: frei > Minimum, nicht >=
    let mut rig = Rig::new([0; 6], 33, 1_000_000);
    assert!(
        rig.step(30_000, &d(1), Some(33), "frei == Minimum: Tor zu")
            .is_empty(),
        "frei == Minimum darf nicht senden"
    );
    assert_eq!(
        rig.step(10_000, &d(1), Some(34), "frei == Minimum + 1: Tor auf"),
        [253]
    );
}

/// Gegenprüfung T-5626: `interval_us` an der i32::MAX-Grenze gegen C.
/// Bis 4_294_967 ms rechnet C ohne 32-Bit-Überlauf und stimmt mit Rust
/// überein; darüber läuft C über (C-FIX(F-109), hier nicht verglichen).
#[test]
fn interval_us_large_matches_c() {
    let mut rig = Rig::new([1, 2, 5, 10, 50, 0], 0, 1_000_000);
    for ms in [2_147_483u32, 2_147_484, 3_000_000, 4_294_967] {
        assert!(rig.sched.set_interval(0, ms, &rig.cfg, 1_000));
        assert!(c_set_interval(&rig.fc, 0, ms));
        assert_eq!(
            rig.sched.interval_us(0),
            c_interval_us(&rig.fc, 0),
            "Intervall {ms} ms"
        );
    }
}

/// Gegenprüfung T-5626 ohne C: das grösste Intervall, das der Wrap-Vergleich
/// noch planen kann (2^31 - 1 ms), hält den alten Termin und wiederholt sich
/// erst nach vollem Intervall.
#[test]
fn max_representable_interval_schedules() {
    let cfg = tcfg([0, 0, 0, 0, 1, 0], 0);
    let d = FlightData::default();
    let mut sched = Schedule::new(&cfg, 0);
    let mut encoder = Encoder::default();
    let mut pipe = Pipe::default();
    assert!(sched.set_interval(0, 2_147_483_647, &cfg, 0));
    assert!(sched.set_interval(74, u32::MAX, &cfg, 0));
    // Alter Termin aus der Konfiguration (1021 ms) bleibt stehen
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        1_020_000,
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            1_021_000,
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );
    // Danach erst nach vollem Intervall wieder (1021 + 2^31 - 1 ms)
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        500_000_000,
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert!(run(
        &mut sched,
        &cfg,
        &d,
        2_147_484_667_000,
        Some(100),
        &mut encoder,
        &mut pipe
    )
    .is_empty());
    assert_eq!(
        run(
            &mut sched,
            &cfg,
            &d,
            2_147_484_668_000,
            Some(100),
            &mut encoder,
            &mut pipe
        ),
        [0]
    );
}
