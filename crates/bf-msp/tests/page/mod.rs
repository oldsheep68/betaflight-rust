// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich einer App-Seite mit dem C-Original: gleiche Befehle mit Zufallsdaten an beide, danach müssen Ergebnis,
//! Antwort und die ganze Konfiguration übereinstimmen.
#![allow(dead_code)]

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{DynNotchConfig, PidProfiles, RpmFilterConfig, PG_META};
use bf_config::pg::{Config, PgState};
use bf_msp::encoder::MspResult;
use bf_msp::pages::{self, Live};
use bf_oracle_fc::{flight::test_config, Fc};

pub struct Rng(pub u32);

impl Rng {
    pub fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 7) % n
    }
}

/// Woher die Nutzlast eines Setzbefehls kommt, bevor sie verändert wird.
#[derive(Clone, Copy)]
pub enum Payload {
    /// Antwort dieses Lesebefehls, wie sie die App zurückschickt
    Like(u16),
    /// Zufällige Bytes dieser Länge; das erste ist unter `first` (Nummer eines Eintrags)
    Random { first: u32, len: usize },
    /// `MSP_SET_OSD_CONFIG` mit diesem ersten Byte, der Rest zufällig
    Osd(u8),
    /// `MSP_SET_SERVO_CONFIGURATION` mit Pulslängen nahe den Grenzen
    Servo,
    /// Wie `Random`, aber alle Bytes bis höchstens `max`
    Small { first: u32, max: u32, len: usize },
}

/// Eine Seite: Lesebefehle, Setzbefehle und Gruppen, die vor dem Lesen Zufallswerte bekommen.
pub struct Page<'a> {
    pub read: &'a [u16],
    /// Lesebefehle mit Parametern
    pub query: &'a [(u16, Payload)],
    pub set: &'a [(u16, Payload)],
    /// Nummer der Gruppe und grösster Wert je Byte. Nur Gruppen, die C beim Lesen nicht als Zeiger oder Index braucht.
    pub scramble: &'a [(u16, u8)],
    /// Ändert die Ausgangskonfiguration
    pub prepare: fn(&mut Config),
}

fn code(r: MspResult) -> i32 {
    match r {
        MspResult::Ack => 1,
        MspResult::NoReply => 0,
        _ => -1,
    }
}

fn live(fc: &Fc) -> Live {
    Live {
        // SAFETY: Signaturen aus mixer.h, gyro_init.h
        motor_count: unsafe { fc.func::<extern "C" fn() -> u8>("getMotorCount")() },
        dshot_telemetry: fc.read::<u8>("useDshotTelemetry") != 0,
        gyro_detected: unsafe { fc.func::<extern "C" fn() -> u8>("getGyroDetectedFlags")() },
        gyro_rate_hz: fc.field("gyro.sampleRateHz") as u32,
        channels: fc.field("rxRuntimeState.channelCount") as u8,
        features: fc.read("runtimeFeatureMask"),
        armed: false,
        osd_flags: fc.msp(84, &[]).1[0],
        vtx_type: fc.msp(88, &[]).1[0],
        vtx_pit: fc.msp(88, &[]).1[4] != 0,
        vtx_ready: fc.msp(88, &[]).1[7] != 0,
        // Ohne Gerät ist die Antwort auf MSP2_GET_VTX_DEVICE_STATUS leer.
        vtx_status: Default::default(),
        vtx_status_len: 0,
        // SAFETY: Signaturen aus blackbox.h
        blackbox_rate_denom: unsafe { fc.func::<extern "C" fn() -> u8>("blackboxGetRateDenom")() },
        blackbox_p_ratio: unsafe { fc.func::<extern "C" fn() -> u16>("blackboxGetPRatio")() },
        // MSP2_COMMON_SERIAL_CONFIG: Anzahl, dann je Anschluss 9 Bytes mit der Nummer voran
        ports: fc.msp(4105, &[]).1[1..]
            .chunks(9)
            .map(|p| p[0] as i8)
            .collect::<Vec<_>>()
            .leak(),
    }
}

/// Nutzlast vor der Veränderung
fn build(fc: &Fc, rng: &mut Rng, payload: Payload) -> Vec<u8> {
    let (first, max, len) = match payload {
        Payload::Like(get) => return fc.msp(get, &[]).1,
        Payload::Random { first, len } => (first, 255, len),
        Payload::Osd(kind) => {
            let len = if kind == 255 { 27 } else { 4 };
            let mut d: Vec<u8> = (0..len).map(|_| rng.below(256) as u8).collect();
            d[0] = kind;
            d[1] = rng.below(5) as u8;
            return d;
        }
        Payload::Servo => {
            let mut d = vec![rng.below(9) as u8];
            for (from, range) in [(480, 1000), (1500, 1020), (900, 1200)] {
                d.extend(((from + rng.below(range)) as u16).to_le_bytes());
            }
            d.push((rng.below(250) as u8).wrapping_sub(125));
            d.extend((0..5).map(|_| rng.below(256) as u8));
            return d;
        }
        Payload::Small { first, max, len } => (first, max, len),
    };
    let mut d: Vec<u8> = (0..len).map(|_| rng.below(max + 1) as u8).collect();
    if let Some(b) = d.first_mut() {
        *b = rng.below(first) as u8;
    }
    d
}

fn compare_config(fc: &Fc, cfg: &Config, what: &str) {
    for (i, meta) in PG_META.iter().enumerate() {
        if cfg.state(i) == PgState::Unported {
            continue;
        }
        let rust = cfg.bytes(i);
        let Some(c) = fc.pg(meta.pgn).filter(|c| c.len() == rust.len()) else {
            continue;
        };
        if let Some(at) = c.iter().zip(rust).position(|(a, b)| a != b) {
            panic!(
                "{what}: Gruppe {} ab Byte {at}: C {:?}, Rust {:?}",
                meta.pgn,
                &c[at..(at + 8).min(c.len())],
                &rust[at..(at + 8).min(rust.len())]
            );
        }
    }
}

fn compare_reply(fc: &Fc, live: &Live, cfg: &Config, cmd: u16, data: &[u8]) {
    let (result, expected) = fc.msp(cmd, data);
    let mut buf = [0u8; 2048];
    let mut w = Writer::new(&mut buf);
    let rust = pages::reply(cmd, &mut Reader::new(data), live, cfg, &mut w)
        .unwrap_or_else(|| panic!("Lesebefehl {cmd} fehlt"));
    assert_eq!(code(rust), result, "Ergebnis von {cmd} mit {data:?}");
    if result == 1 {
        assert_eq!(w.as_slice(), expected, "Antwort auf {cmd} mit {data:?}");
    }
}

/// Verändert einzelne Bytes und kürzt manchmal.
fn mutate(rng: &mut Rng, data: &mut Vec<u8>) {
    let changes = [0, 1, 2, 4, data.len() as u32][rng.below(5) as usize];
    for _ in 0..changes {
        if data.is_empty() {
            break;
        }
        let at = rng.below(data.len() as u32) as usize;
        data[at] = match rng.below(6) {
            0 => rng.below(256) as u8,
            1 => rng.below(8) as u8,
            2 => data[at].wrapping_add(1),
            3 => data[at].wrapping_sub(1),
            4 => 0,
            _ => 255,
        };
    }
    if rng.below(5) == 0 {
        data.truncate(rng.below(data.len() as u32 + 1) as usize);
    }
}

/// Schickt beiden Seiten genau diese Setzbefehle und vergleicht Ergebnis und Konfiguration.
#[allow(dead_code)]
pub fn check_exact(cases: &[(u16, Vec<u8>)]) {
    let mut cfg = test_config();
    let fc = Fc::full();
    fc.boot(&cfg);
    for (i, meta) in PG_META.iter().enumerate() {
        if let Some(c) = fc.pg(meta.pgn).filter(|c| c.len() == cfg.bytes(i).len()) {
            cfg.bytes_mut(i).copy_from_slice(&c);
        }
    }
    let live = live(&fc);
    for (cmd, data) in cases {
        let rust = pages::set(*cmd, &mut Reader::new(data), &live, &mut cfg).map(code);
        assert_eq!(rust, Some(fc.msp(*cmd, data).0), "{cmd} mit {data:?}");
        compare_config(&fc, &cfg, &format!("{cmd} mit {data:?}"));
    }
}

/// Vergleicht `rounds` zufällige Befehlsfolgen.
pub fn check(page: &Page, rounds: u32) {
    for round in 0..rounds {
        let mut rng = Rng(0x9E37_79B9 ^ (round + 1).wrapping_mul(0x0101_0107));
        let mut cfg = test_config();
        (page.prepare)(&mut cfg);
        let fc = Fc::full();
        fc.boot(&cfg);
        // C berichtigt beim Start einiges; von dort an laufen beide gleich
        for (i, meta) in PG_META.iter().enumerate() {
            if cfg.state(i) != PgState::Unported {
                // Einzelne Gruppen sind im Orakel anders aufgebaut als auf dem Board
                if let Some(c) = fc.pg(meta.pgn).filter(|c| c.len() == cfg.bytes(i).len()) {
                    cfg.bytes_mut(i).copy_from_slice(&c);
                }
            }
        }
        let live = live(&fc);
        for step in 0..60 {
            // Jede zweite Runde ohne Zufallswerte, sonst lehnt C viele zurückgeschickte Werte ab
            if round % 2 == 0 && (page.set.is_empty() || rng.below(4) == 0) {
                for &(pgn, max) in page.scramble {
                    let i = PG_META.iter().position(|m| m.pgn == pgn).expect("Gruppe");
                    for b in cfg.bytes_mut(i) {
                        *b = rng.below(max as u32 + 1) as u8;
                    }
                    if pgn == 14 {
                        // C schreibt mit mehr als drei Stufen über `feedforwardDeltaAvg` hinaus (rc.c:909);
                        // App und Befehlszeile lassen solche Werte nicht zu.
                        for p in 0..4 {
                            cfg.get_at_mut::<PidProfiles>(p).feedforward_averaging %= 4;
                        }
                    }
                    // Ebenso überschreibt C mit mehr Oberwellen oder Kerben als vorgesehen fremden Speicher
                    if pgn == 544 {
                        cfg.get_mut::<RpmFilterConfig>().rpm_filter_harmonics %= 4;
                    }
                    if pgn == 554 {
                        cfg.get_mut::<DynNotchConfig>().dyn_notch_count %= 8;
                    }
                    assert!(fc.set_pg(pgn, cfg.bytes(i)));
                }
            }
            for &cmd in page.read {
                compare_reply(&fc, &live, &cfg, cmd, &[]);
            }
            for &(cmd, payload) in page.query {
                let mut data = build(&fc, &mut rng, payload);
                mutate(&mut rng, &mut data);
                compare_reply(&fc, &live, &cfg, cmd, &data);
            }
            if page.set.is_empty() {
                continue;
            }
            let (cmd, payload) = page.set[rng.below(page.set.len() as u32) as usize];
            let mut data = build(&fc, &mut rng, payload);
            mutate(&mut rng, &mut data);
            let what = format!("Runde {round}, Schritt {step}, Setzbefehl {cmd} mit {data:?}");
            let (result, _) = fc.msp(cmd, &data);
            let rust = pages::set(cmd, &mut Reader::new(&data), &live, &mut cfg)
                .unwrap_or_else(|| panic!("Setzbefehl {cmd} fehlt"));
            assert_eq!(code(rust), result, "{what}: Ergebnis");
            compare_config(&fc, &cfg, &what);
        }
    }
}
