// SPDX-License-Identifier: GPL-3.0-or-later
//! Rust-Treiber und C-Treiber gegen dasselbe Registermodell.
#![allow(dead_code, unused_imports)]
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{MotorConfig, TimerIOConfig};
use bf_config::pg::Config;
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::motor::*;
pub use bf_oracle_hw::{edges, high, samples, Chip, Hw, Regs, Transfer};
use std::cell::RefCell;

/// Register für den Rust-Treiber
pub struct Sim(pub RefCell<Regs>);

impl Mmio for Sim {
    fn read(&self, addr: u32) -> u32 {
        self.0.borrow().read(addr)
    }
    fn write(&self, addr: u32, value: u32) {
        self.0.borrow_mut().write(addr, value);
    }
    fn read8(&self, _: u32) -> u8 {
        panic!("nur ganze Wörter")
    }
    fn write8(&self, _: u32, _: u8) {
        panic!("nur ganze Wörter")
    }
}

const RCC_ENABLE: [u32; 3] = [0x4002_3830, 0x4002_3840, 0x4002_3844];

impl Sim {
    /// Dieselben Register wie C vor der Einrichtung der Motoren, aber alle Takte aus: Der Treiber schaltet sie ein
    pub fn like(chip: Chip, hw: &Hw) -> Self {
        let mut regs = Regs::new(chip);
        for addr in (0x4000_0000..0x4008_0000).step_by(4) {
            let v = hw.regs.read(addr);
            if v != regs.read(addr) && !RCC_ENABLE.contains(&addr) {
                regs.poke(addr, v);
            }
        }
        Self(RefCell::new(regs))
    }

    /// Regelverstösse am DMA, muss leer sein
    pub fn check(&self) {
        assert_eq!(
            self.0.borrow_mut().faults(),
            [],
            "DMA-Strom im Lauf geändert oder mit alten Merkern gestartet"
        );
    }

    /// Ein sendender Strom läuft fertig. `buffer`: irgendein Teil der Puffer des Treibers
    pub fn complete<T: ?Sized>(&self, s: Stream, buffer: &T) -> Option<Transfer> {
        self.0
            .borrow_mut()
            .complete(s.controller, s.stream, high(buffer))
    }

    /// Ein lesender Strom bekommt Werte. `Some(true)`: Er ist voll und löst seinen Interrupt aus
    pub fn receive<T: ?Sized>(&self, s: Stream, buffer: &T, input: &[u32]) -> Option<bool> {
        self.0
            .borrow_mut()
            .receive(s.controller, s.stream, high(buffer), input)
    }

    /// Der Takt von GPIO-Port, Timer und DMA dieser Leitungen ist an
    pub fn clocks_on(&self, setup: &Setup) {
        let (ahb1, apb1, apb2) = (
            self.read(RCC_ENABLE[0]),
            self.read(RCC_ENABLE[1]),
            self.read(RCC_ENABLE[2]),
        );
        for l in setup.lines.iter().flatten() {
            assert_eq!(ahb1 >> l.pin.port & 1, 1, "Takt GPIO {}", l.pin.port);
            if setup.mode != Mode::Port {
                timer_clock_on(l.tim, apb1, apb2);
                let s = if setup.mode == Mode::Burst {
                    l.update
                } else {
                    l.stream
                }
                .expect("Strom");
                assert_eq!(
                    ahb1 >> (20 + s.controller) & 1,
                    1,
                    "Takt DMA{}",
                    s.controller
                );
            }
        }
        for p in setup.pacers.iter().flatten() {
            timer_clock_on(p.tim, apb1, apb2);
            assert_eq!(ahb1 >> (20 + p.stream.controller) & 1, 1, "Takt DMA");
        }
    }
}

fn timer_clock_on(tim: u8, apb1: u32, apb2: u32) {
    let on = match tim {
        1 => apb2 & 1,
        8 => apb2 >> 1 & 1,
        9..=11 => apb2 >> (tim + 7) & 1,
        12..=14 => apb1 >> (tim - 6) & 1,
        _ => apb1 >> (tim - 2) & 1,
    };
    assert_eq!(on, 1, "Takt TIM{tim}");
}

/// Alle Register von Timern, DMA und GPIO gleich, ausser den Speicheradressen der Puffer (M0AR)
pub fn same(rust: &Sim, c: &Hw, text: &str) {
    let mut out = String::new();
    let mut check = |addr: u32, name: String| {
        let (r, c) = (rust.read(addr), c.regs.read(addr));
        if r != c {
            out += &format!("{name}: Rust {r:#010x} C {c:#010x}\n");
        }
    };
    const TIM: [&str; 20] = [
        "CR1", "CR2", "SMCR", "DIER", "SR", "EGR", "CCMR1", "CCMR2", "CCER", "CNT", "PSC", "ARR",
        "RCR", "CCR1", "CCR2", "CCR3", "CCR4", "BDTR", "DCR", "DMAR",
    ];
    for tim in 1..=14 {
        for (i, name) in TIM.iter().enumerate().take(19) {
            // BDTR gibt es nur bei TIM1 und TIM8, C schreibt es überall
            if i == 17 && tim != 1 && tim != 8 {
                continue;
            }
            check(timer_base(tim) + 4 * i as u32, format!("TIM{tim} {name}"));
        }
    }
    for controller in 1..=2 {
        for stream in 0..8 {
            let s = Stream {
                controller,
                stream,
                channel: 0,
            };
            for (off, name) in [(0, "CR"), (4, "NDTR"), (8, "PAR"), (20, "FCR")] {
                check(
                    s.registers() + off,
                    format!("DMA{controller} Strom {stream} {name}"),
                );
            }
            if stream % 4 == 0 {
                check(
                    s.status(),
                    format!("DMA{controller} Merker ab Strom {stream}"),
                );
            }
        }
    }
    const GPIO: [(u32, &str); 7] = [
        (0, "MODER"),
        (4, "OTYPER"),
        (8, "OSPEEDR"),
        (12, "PUPDR"),
        (20, "ODR"),
        (32, "AFRL"),
        (36, "AFRH"),
    ];
    for port in 0..5u32 {
        for (off, name) in GPIO {
            check(
                0x4002_0000 + port * 0x400 + off,
                format!("GPIO{} {name}", (b'A' + port as u8) as char),
            );
        }
    }
    assert!(out.is_empty(), "{text}\n{out}");
}

/// Belegung der Boards: (Tag, Eintrag, DMA-Wahl) je Motor
pub fn pins(chip: Chip) -> [(u8, u8, i8); 4] {
    match chip {
        Chip::F405 => [(0x20, 2, 0), (0x21, 2, 0), (0x13, 1, 1), (0x12, 1, 0)], // JHEF405PRO
        Chip::F411 => [(0x18, 1, 1), (0x19, 1, 1), (0x1A, 1, 1), (0x20, 2, 0)], // JHEF411, Black Pill
    }
}

/// Konfiguration mit diesen Motorpins
pub fn config(pins: &[(u8, u8, i8)], edit: impl FnOnce(&mut MotorConfig)) -> Config {
    let mut cfg = Config::with_board(&JHEF405PRO);
    for i in 0..cfg.count::<TimerIOConfig>() {
        let (tag, index, dmaopt) = pins.get(i).copied().unwrap_or((0, 0, -1));
        *cfg.get_at_mut::<TimerIOConfig>(i) = TimerIOConfig {
            ioTag: tag,
            index,
            dmaopt,
        };
    }
    let m = cfg.get_mut::<MotorConfig>();
    m.dev_ioTags = std::array::from_fn(|i| pins.get(i).map_or(0, |p| p.0));
    edit(m);
    cfg
}

/// Systemtakt in Hz
pub fn clock(chip: Chip) -> u32 {
    match chip {
        Chip::F405 => 168_000_000,
        Chip::F411 => 96_000_000,
    }
}

/// C-Treiber mit dieser Konfiguration, die Motoren noch nicht eingerichtet
pub fn c_side(chip: Chip, cfg: &Config) -> Hw {
    let mut hw = Hw::new(chip, clock(chip));
    hw.config(cfg);
    hw.set("bf_time", 1000u32);
    hw
}

/// Anschluss eines Pins, wie ihn C sieht
pub fn line(hw: &Hw, tag: u8) -> Line {
    let t = hw.timer(tag).expect("Timer");
    let stream = |s: Option<(u8, u8, u8)>| {
        s.map(|(controller, stream, channel)| Stream {
            controller,
            stream,
            channel,
        })
    };
    Line {
        pin: Pin {
            port: (tag >> 4) - 1,
            num: tag & 15,
        },
        tim: t.tim,
        channel: t.channel / 4,
        complementary: t.output & 2 != 0,
        inverted: t.output & 1 != 0,
        af: t.af,
        clock_hz: t.clock_hz,
        stream: stream(hw.channel_stream(tag)),
        update: stream(hw.update_stream(tag)),
    }
}

/// Aufteilung für vier Motoren, wie sie C bildet
pub fn setup(chip: Chip, hw: &Hw, mode: Mode, protocol: Protocol, bidirectional: bool) -> Setup {
    let pins = pins(chip);
    let lines = std::array::from_fn(|i| pins.get(i).map(|p| line(hw, p.0)));
    let mut pacers = [None; MAX_PORTS];
    if mode == Mode::Port {
        // C nimmt die ersten freien Kanäle: F405 TIM8 CH1 und CH2, F411 TIM1 CH1 und CH2
        let first: Vec<u8> = match chip {
            Chip::F405 => vec![1, 0],
            Chip::F411 => vec![0, 1],
        };
        for (i, port) in first.into_iter().enumerate() {
            let (tim, stream, channel) = match (chip, i) {
                (Chip::F405, 0) => (8, 2, 7),
                (Chip::F405, _) => (8, 3, 7),
                (Chip::F411, 0) => (1, 1, 6),
                (Chip::F411, _) => (1, 2, 6),
            };
            pacers[i] = Some(Pacer {
                port,
                tim,
                channel: i as u8,
                clock_hz: clock(chip),
                stream: Stream {
                    controller: 2,
                    stream,
                    channel,
                },
            });
        }
    }
    Setup {
        lines,
        mode,
        protocol,
        bidirectional,
        pacers,
    }
}

/// Ströme eines Aufbaus, jeder einmal
pub fn streams(setup: &Setup) -> Vec<Stream> {
    let mut out: Vec<Stream> = Vec::new();
    let all = setup.pacers.iter().flatten().map(|p| p.stream);
    let lines = setup
        .lines
        .iter()
        .flatten()
        .filter_map(|l| match setup.mode {
            Mode::Channels => l.stream,
            Mode::Burst => l.update,
            Mode::Port => None,
        });
    for s in all.chain(lines) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}
