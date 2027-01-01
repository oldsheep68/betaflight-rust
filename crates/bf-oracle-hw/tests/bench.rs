// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüfstand: Die C-Treiber laufen, das Modell sieht ihre Zugriffe.
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{MotorConfig, TimerIOConfig};
use bf_config::pg::Config;
use bf_oracle_hw::*;

/// DShot600 an vier Motoren des JHEF405PRO oder des JHEF411
fn start(chip: Chip, burst: bool, bidir: bool, bitbang: bool) -> Hw {
    let mut cfg = Config::with_board(&JHEF405PRO);
    if chip == Chip::F411 {
        let pins = [(0x18, 1, 1), (0x19, 1, 1), (0x1A, 1, 1), (0x20, 2, 0)];
        for (i, (tag, index, dmaopt)) in pins.into_iter().enumerate() {
            *cfg.get_at_mut::<TimerIOConfig>(i) = TimerIOConfig {
                ioTag: tag,
                index,
                dmaopt,
            };
            cfg.get_mut::<MotorConfig>().dev_ioTags[i] = tag;
        }
    }
    let m = cfg.get_mut::<MotorConfig>();
    m.dev_motorProtocol = if bidir { 6 } else { 7 };
    m.dev_useBurstDshot = burst.into();
    m.dev_useDshotTelemetry = bidir.into();
    m.dev_useDshotBitbang = bitbang.into();
    let mut hw = Hw::new(
        chip,
        if chip == Chip::F405 {
            168_000_000
        } else {
            96_000_000
        },
    );
    hw.config(&cfg);
    hw.motor_init(4);
    hw.set("bf_time", 1000u32);
    hw.motor_post_init();
    hw.motor_enable();
    assert!((0..4).all(|i| hw.motor_enabled(i)));
    hw
}

fn streams() -> impl Iterator<Item = (u8, u8)> {
    (1..=2).flat_map(|c| (0..8).map(move |s| (c, s)))
}

const VALUES: [f32; 8] = [1000.0, 1100.0, 1200.0, 1300.0, 0.0, 0.0, 0.0, 0.0];

/// 16 Bits, höchstes zuerst: Wert, Telemetriebit, Prüfsumme
fn packet(value: u32, inverted: bool) -> Vec<bool> {
    let p = value << 1;
    let sum = (p ^ p >> 4 ^ p >> 8 ^ if inverted { 15 } else { 0 }) & 15;
    (0..16)
        .rev()
        .map(|i| (p << 4 | sum) >> i & 1 == 1)
        .collect()
}

#[test]
fn every_mode_sends_the_values() {
    for chip in [Chip::F405, Chip::F411] {
        for (burst, bitbang) in [(false, false), (true, false), (false, true)] {
            let mut hw = start(chip, burst, false, bitbang);
            assert_eq!(hw.regs.faults(), []);
            for round in 1..4 {
                hw.set("bf_time", 1000u32 + round * 125);
                hw.motor_write(&VALUES);
                let sent: Vec<Transfer> = streams().filter_map(|(c, s)| hw.finish(c, s)).collect();
                assert_eq!(hw.regs.faults(), []);
                // Je Motor die Bits aus allen Übertragungen suchen
                for v in &VALUES[..4] {
                    let want = packet(*v as u32, false);
                    let found = sent.iter().any(|t| match t.words.len() {
                        18 => (0..16).all(|i| t.words[i] == if want[i] { 14 } else { 7 }),
                        72 => (0..4).any(|c| {
                            (0..16).all(|i| t.words[i * 4 + c] == if want[i] { 14 } else { 7 })
                        }),
                        // Mitte eines Bits: 0 wird schon hier zurückgesetzt
                        51 => (16..32).any(|p| {
                            t.words[2] >> p & 1 == 1
                                && (0..16).all(|i| (t.words[i * 3 + 1] >> p & 1 == 0) == want[i])
                        }),
                        n => panic!("{n} Wörter"),
                    });
                    assert!(found, "{chip:?} {v} fehlt: {sent:x?}");
                }
            }
        }
    }
}

#[test]
fn telemetry_arrives() {
    for chip in [Chip::F405, Chip::F411] {
        for bitbang in [false, true] {
            let mut hw = start(chip, false, true, bitbang);
            hw.on_micros(1, None);
            let mut time = 1000u32;
            for _ in 0..3 {
                time += 500;
                hw.set("bf_time", time);
                hw.motor_write(&VALUES);
                let sent: Vec<Transfer> = streams().filter_map(|(c, s)| hw.finish(c, s)).collect();
                assert_eq!(sent.len(), if bitbang { 2 } else { 4 });
                for (c, s) in streams() {
                    if bitbang {
                        let pins: Vec<(u8, u16)> =
                            (0..16).map(|p| (p, 0x123 + u16::from(p))).collect();
                        hw.receive(c, s, &samples(&pins, 20));
                    } else {
                        hw.receive(c, s, &edges(0x100 + u16::from(s), 700));
                    }
                }
                assert_eq!(hw.regs.faults(), []);
            }
            hw.set("bf_time", time + 500);
            hw.motor_write(&VALUES);
            for m in 0..4 {
                let [raw, read, invalid] = hw.telemetry(m);
                assert_eq!((read, invalid), (12, 0), "{chip:?} {bitbang}");
                let want = if bitbang { 0x123..0x133 } else { 0x100..0x108 };
                assert!(want.contains(&raw), "{raw:#x}");
            }
        }
    }
}

/// F-119: Bitbang ohne Telemetrie treibt die Leitungen beim Start auf high
#[test]
fn bitbang_starts_high() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let m = cfg.get_mut::<MotorConfig>();
    (
        m.dev_motorProtocol,
        m.dev_useDshotBitbang,
        m.dev_useDshotTelemetry,
    ) = (7, 1, 0);
    let mut hw = Hw::new(Chip::F405, 168_000_000);
    hw.config(&cfg);
    hw.motor_init(4);
    assert_eq!(
        (
            hw.regs.read(0x4002_0014) & 0xC,
            hw.regs.read(0x4002_0414) & 3
        ),
        (0xC, 3)
    );
    hw.motor_post_init();
    assert_eq!(
        (
            hw.regs.read(0x4002_0014) & 0xC,
            hw.regs.read(0x4002_0414) & 3
        ),
        (0, 0)
    );
}

#[test]
fn streams_of_the_pins() {
    let hw = start(Chip::F405, false, false, false);
    let t = hw.timer(0x20).expect("PB0");
    assert_eq!((t.tim, t.channel, t.af, t.clock_hz), (3, 8, 2, 84_000_000));
    assert_eq!(hw.channel_stream(0x20), Some((1, 7, 5)));
    assert_eq!(hw.update_stream(0x20), Some((1, 2, 5)));
    assert_eq!(hw.timer(0x4F), None);
}

#[test]
fn strip_servos_and_edges() {
    let mut hw = start(Chip::F405, false, false, false);
    assert_eq!(hw.decode_edges(&edges(0x3A7, 500)), 0x3A7);
    assert_eq!(
        (
            hw.encode(false, 0xA5A5).len(),
            hw.encode(true, 0xA5A5).len()
        ),
        (18, 6)
    );
    hw.servo_init(&[0x25, 0, 0, 0, 0, 0, 0, 0], 1500, 50); // PB5, TIM3 CH2
    hw.servo_write(0, 1234.0);
    assert_eq!(hw.regs.read(0x4000_0438), 1234);
    assert!(hw.led_init(0x19, 0)); // PA9, TIM1 CH2
    hw.led_color(0, [255, 0, 1]);
    hw.led_start();
    let s = hw.channel_stream(0x19).expect("Strom");
    let t = hw.finish(s.0, s.1).expect("läuft");
    assert_eq!((t.to, t.words.len() as u32), (0x4001_0038, hw.led_size()));
    assert!(t.words[0] < t.words[8]);
    assert_eq!(hw.regs.faults(), []);
}
