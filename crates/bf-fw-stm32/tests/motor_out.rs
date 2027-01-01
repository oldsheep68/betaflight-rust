// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/motor.c,
// src/main/drivers/dshot_command.c, src/platform/common/stm32/pwm_output_dshot_shared.c,
// src/platform/STM32/pwm_output_dshot.c und src/platform/STM32/dshot_bitbang.c
//! T-1710: Motorausgabe über dem Treiber gegen das C-Original. Register,
//! übertragene Wörter und Telemetrie-Rohwerte müssen nach jedem Schritt gleich
//! sein, F405 und F411.

#[path = "../../bf-hal-stm32/tests/common/mod.rs"]
mod common;

use bf_drivers::dshot::packet;
use bf_drivers::dshot_command::DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE;
use bf_drivers::dshot_telemetry::DSHOT_TELEMETRY_TYPE_STATE_EVENTS;
use bf_fw_stm32::motor_out::{Buffers, Driver, MotorOut};
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::motor::{timer_base, Mode, Protocol, Setup, Stream};
use common::*;

/// Zykluszeit der Motor-Ausgabe in µs. C: `dshotCommandPidLoopTimeUs` steht im
/// Oracle auf der Voreinstellung 125, weil `dshotSetPidLoopTime` dort niemand
/// aufruft.
const PID_LOOP_US: u32 = 125;
/// Vergleichswert für ein 1-Bit. C: `MOTOR_BIT_1`
const BIT1: u32 = 14;
/// Zustandsereignis-Bit in `telemetryTypes`.
/// C: `1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS`
const STATE_EVENTS: u8 = 1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS;

/// Zufallswerte für die Tests (xorshift32)
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Gleichverteilt in `lo..hi`
    fn bereich(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.next() % (hi - lo)
    }
}

/// Puffer und Marke in einem geleakten Kasten. `Sim::complete` und
/// `Sim::receive` setzen die volle Pufferadresse aus `high(marke)` und M0AR
/// zusammen; die Marke muss deshalb im selben Speicherblock wie die Puffer
/// liegen.
struct Puffer {
    buffers: Buffers,
    marke: u8,
}

/// Beide Seiten eines Laufs: das C-Oracle, das Registermodell und der
/// Rust-Treiber davor.
struct Lauf<'a, M: Mmio> {
    hw: &'a mut Hw,
    sim: &'a Sim,
    mot: &'a mut MotorOut<Driver<M>>,
    marke: &'static u8,
}

/// Konfiguration, C-Seite und Registermodell vor `motor_init`, dazu die
/// Aufteilung, die Ströme und ein geleakter Kasten mit Puffern und Marke.
fn teile(
    chip: Chip,
    protocol: u8,
    mode: Mode,
    bidir: bool,
) -> (
    bf_config::pg::Config,
    Hw,
    Sim,
    Setup,
    Vec<Stream>,
    &'static mut Puffer,
) {
    let cfg = config(&pins(chip), |m| {
        m.dev_motorProtocol = protocol;
        m.dev_useBurstDshot = (mode == Mode::Burst).into();
        m.dev_useDshotTelemetry = bidir.into();
        m.dev_useDshotBitbang = (mode == Mode::Port).into();
    });
    let hw = c_side(chip, &cfg);
    let sim = Sim::like(chip, &hw);
    let s = setup(
        chip,
        &hw,
        mode,
        Protocol::from_config(protocol).expect("Protokoll"),
        bidir,
    );
    let streams = streams(&s);
    let geleakt: &'static mut Puffer = Box::leak(Box::new(Puffer {
        buffers: Buffers::default(),
        marke: 0,
    }));
    (cfg, hw, sim, s, streams, geleakt)
}

/// Timer, an denen ein Takt DMA-Anforderungen auslöst.
fn tims(s: &Setup) -> Vec<u8> {
    let roh: Vec<u8> = match s.mode {
        Mode::Port => s.pacers.iter().flatten().map(|p| p.tim).collect(),
        _ => s.lines.iter().flatten().map(|l| l.tim).collect(),
    };
    let mut out = Vec::new();
    for t in roh {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Ob nach einem Takt DMA-Anforderungen an einem Timer anliegen, also gesendet
/// wurde. Auf einem ausgelassenen Takt bleibt DIER auf beiden Seiten 0, weil
/// der Interrupt des letzten Pakets die Anforderungen bereits ausgenommen hat.
fn dier_aktiv(read: impl Fn(u32) -> u32, s: &Setup) -> bool {
    tims(s)
        .iter()
        .any(|&tim| read(timer_base(tim) + bf_hal_stm32::timer::DIER) & 0x1F00 != 0)
}

/// C und Rust schreiben einen Takt. Beim Port-Treiber wartet der Aufrufer vor
/// `write` mit `ready`, wie es `bbTelemetryWait` in C tut. Rückgabe: die
/// gewartete Zeit in µs.
fn schreibe<M: Mmio>(lauf: &mut Lauf<M>, mode: Mode, values: &[f32; 8], t: u32, text: &str) -> u32 {
    lauf.hw.set("bf_time", t);
    lauf.hw.motor_write(values);
    let mut waited = 0u32;
    if mode == Mode::Port {
        while !lauf.mot.ready(waited) {
            waited += 1;
            assert!(waited < 2000, "{text}: ready kommt nicht zur Ruhe");
        }
    }
    lauf.mot.write(values, t);
    waited
}

/// Sendende Ströme abschliessen, danach der Interrupt auf beiden Seiten. Die
/// übertragenen Wörter müssen gleich sein.
fn fertig<M: Mmio>(lauf: &mut Lauf<M>, streams: &[Stream], t: u32, text: &str) {
    for &strom in streams {
        let c = lauf.hw.finish(strom.controller, strom.stream);
        let r = lauf.sim.complete(strom, lauf.marke);
        lauf.mot.on_interrupt(strom, t);
        match (c, r) {
            (Some(c), Some(r)) => {
                assert_eq!(c.to, r.to, "{text}: Ziel von {strom:?}");
                assert_eq!(c.words, r.words, "{text}: Wörter von {strom:?}");
            }
            (None, None) => {}
            (c, r) => panic!("{text}: Strom {strom:?} nur auf einer Seite: C={c:?} Rust={r:?}"),
        }
    }
}

/// Rohwerte der Telemetrie gegen `hw.telemetry` prüfen.
fn rohwerte_gleich<M: Mmio>(lauf: &mut Lauf<M>, text: &str) {
    let c_roh: Vec<u32> = (0..4u8).map(|m| lauf.hw.telemetry(m)[0]).collect();
    let tel = lauf.mot.telemetry().expect("Telemetrie vorhanden");
    for (m, c) in c_roh.iter().enumerate() {
        let r = u32::from(tel.motors[m].raw);
        assert_eq!(r, *c, "{text}: Rohwert Motor {m}");
    }
}

/// Antworten des Reglers für den Timer-Treiber einspeisen: gültig, verfälscht
/// oder fehlend. C: Flanken, die der Empfangsstrom aufnimmt.
fn antwort_timer<M: Mmio>(rng: &mut Rng, lauf: &mut Lauf<M>, s: &Setup, text: &str) {
    for i in 0..4usize {
        let Some(line) = s.lines[i] else { continue };
        let Some(strom) = line.stream else { continue };
        let e = match rng.next() % 3 {
            0 => edges(rng.bereich(0, 0x1000) as u16, 700),
            1 => {
                let mut e = edges(rng.bereich(0, 0x1000) as u16, 700);
                if e.len() > 8 && rng.next() & 1 == 1 {
                    // Abgeschnittene Flanken
                    let n = rng.bereich(8, e.len() as u32) as usize;
                    e.truncate(n);
                } else {
                    // Rampe mit Abstand 1: dekodiert nie
                    e = (0..22u32).map(|i| 100 + i).collect();
                }
                e
            }
            _ => continue, // Keine Antwort
        };
        assert!(
            lauf.hw
                .receive(strom.controller, strom.stream, &e)
                .is_some(),
            "{text}: Empfang C Motor {i}"
        );
        assert!(
            lauf.sim.receive(strom, lauf.marke, &e).is_some(),
            "{text}: Empfang Rust Motor {i}"
        );
    }
}

/// Antworten des Reglers für den Port-Treiber einspeisen, je Portgruppe ein
/// Strom. `mischen`: je Motor gültig, verfälscht (Bits in der Frame-Mitte
/// gekippt) oder fehlend (Pin unbelegt); gelegentlich antwortet eine ganze
/// Portgruppe nicht, dann läuft der Empfang in den nächsten Takt hinein.
fn antwort_port<M: Mmio>(
    rng: &mut Rng,
    lauf: &mut Lauf<M>,
    s: &Setup,
    streams: &[Stream],
    t: u32,
    text: &str,
    mischen: bool,
) {
    for &strom in streams {
        let Some(pacer) = s.pacers.iter().flatten().find(|p| p.stream == strom) else {
            continue;
        };
        if mischen && rng.next() % 4 == 3 {
            continue; // Keine Antwort der ganzen Portgruppe
        }
        let mut pins: Vec<(u8, u16)> = Vec::new();
        let mut kippen: Vec<u8> = Vec::new();
        for line in s.lines.iter().flatten() {
            if line.pin.port != pacer.port {
                continue;
            }
            let wert = rng.bereich(0, 0x1000) as u16;
            let fall = if mischen { rng.next() % 3 } else { 0 };
            match fall {
                0 => pins.push((line.pin.num, wert)),
                1 => {
                    pins.push((line.pin.num, wert));
                    kippen.push(line.pin.num);
                }
                _ => {} // Fehlende Antwort: Pin bleibt unbelegt
            }
        }
        let mut werte = samples(&pins, 20);
        for &pin in &kippen {
            // Erst hinter dem Start der Antwort kippen, damit der Startabstand
            // für alle Motoren gleich bleibt.
            for w in werte.iter_mut().skip(30).take(12) {
                *w ^= 1u32 << pin;
            }
        }
        assert!(
            lauf.hw
                .receive(strom.controller, strom.stream, &werte)
                .is_some(),
            "{text}: Empfang C {strom:?}"
        );
        let done = lauf.sim.receive(strom, lauf.marke, &werte);
        assert_eq!(done, Some(true), "{text}: Empfang Rust {strom:?}");
        if done == Some(true) {
            lauf.mot.on_interrupt(strom, t);
        }
    }
}

/// Registervergleich wie `common::same`, aber ohne CR und NDTR der DMA-Ströme.
/// Benannt für ausgelassene Takte im Kanal-Betrieb: C beschreibt dort in
/// `pwmWriteDshotInt` die Puffer und schaltet die Ströme schon ein, bevor
/// `pwmCompleteDshotMotorUpdate` den Takt wegen eines Befehls auslässt; Rust
/// überspringt den Treiberaufruf ganz. Der Unterschied besteht nur in CR.EN und
/// NDTR; auf der Leitung wird nichts übertragen, und der nächste gesendete Takt
/// muss wieder ganz gleich sein (das prüft `same`).
fn same_ausgelassen(rust: &Sim, c: &Hw, text: &str) {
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
            for (off, name) in [(8, "PAR"), (20, "FCR")] {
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

/// 40 Takte im Abstand von 500 µs mit zufälligen Werten gegen das C-Original.
fn laeuft_werte(chip: Chip, protocol: u8, mode: Mode, bidir: bool) {
    let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, protocol, mode, bidir);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    if bidir && mode == Mode::Port {
        // Sonst steht die Uhr in C während der Wartezeit in `motor_write`
        hw.on_micros(1, None);
    }
    hw.set("bf_time", 1000u32);
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable();
    let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
    mot.enable(1);
    let mut lauf = Lauf {
        hw: &mut hw,
        sim: &sim,
        mot: &mut mot,
        marke,
    };
    let text = format!("{chip:?} P{protocol} {mode:?} bidir={bidir}");
    same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
    lauf.sim.check();
    lauf.sim.clocks_on(&s);
    let mut rng =
        Rng(0x9E37_79B9 ^ u32::from(protocol) ^ u32::from(chip == Chip::F411) ^ u32::from(bidir));
    for runde in 0..40u32 {
        let t = 1000 + runde * 500;
        let text = format!("{text} Runde {runde}");
        // Werte: 0, ganze Zahl oder Zahl mit .5 im Bereich 48 bis 2047
        let mut values = [0.0f32; 8];
        for slot in values.iter_mut().take(4) {
            *slot = match rng.next() % 3 {
                0 => 0.0,
                1 => f32::from(rng.bereich(48, 2048) as u16),
                _ => f32::from(rng.bereich(48, 2047) as u16) + 0.5,
            };
        }
        let waited = schreibe(&mut lauf, mode, &values, t, &text);
        if mode == Mode::Port {
            assert_eq!(waited, 0, "{text}: unerwartete Wartezeit");
        }
        same(lauf.sim, lauf.hw, &format!("{text}: gesendet"));
        lauf.sim.check();
        assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        if bidir {
            rohwerte_gleich(&mut lauf, &text);
        }
        fertig(&mut lauf, &streams, t, &text);
        same(lauf.sim, lauf.hw, &format!("{text}: fertig"));
        lauf.sim.check();
        assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        if bidir {
            // Gültige Antworten für den nächsten Takt
            if mode == Mode::Port {
                antwort_port(&mut rng, &mut lauf, &s, &streams, t, &text, false);
            } else {
                antwort_timer(&mut rng, &mut lauf, &s, &text);
            }
            same(lauf.sim, lauf.hw, &format!("{text}: empfangen"));
            lauf.sim.check();
        }
    }
}

#[test]
fn values_match_c() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in 5..=7u8 {
            for (mode, bidir) in [
                (Mode::Channels, false),
                (Mode::Channels, true),
                (Mode::Burst, false),
                (Mode::Port, false),
                (Mode::Port, true),
            ] {
                laeuft_werte(chip, protocol, mode, bidir);
            }
        }
    }
}

/// Ein Befehlslauf: Befehl auslösen, dann 200 Takte mit Wert 0. Gesendete und
/// ausgelassene Takte sowie die übertragenen Wörter müssen auf beiden Seiten
/// gleich sein.
fn befehl(chip: Chip, mode: Mode, cmd: u8, target: u8, spinning: bool) {
    let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, mode, false);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    hw.set("bf_time", 1_000_000u32);
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable(); // ms 1000
    let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
    mot.enable(1000);
    let mut lauf = Lauf {
        hw: &mut hw,
        sim: &sim,
        mot: &mut mot,
        marke,
    };
    let text = format!("{chip:?} {mode:?} Befehl {cmd} an {target} drehend={spinning}");
    same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
    lauf.sim.check();
    let mut t = 1_000_000u32;
    if spinning {
        // Erst drehende Motoren, damit der Befehl auf Ruhe warten muss
        for k in 0..4 {
            t += PID_LOOP_US;
            let values = [100.0f32; 8];
            schreibe(&mut lauf, mode, &values, t, &text);
            assert!(
                dier_aktiv(|a| lauf.sim.read(a), &s) && dier_aktiv(|a| lauf.hw.regs.read(a), &s),
                "{text}: Vorlauf {k} muss senden"
            );
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Vorlauf {k}"));
            lauf.sim.check();
        }
    }
    // Befehl auslösen: ms 4001, also 3001 ms nach dem Einschalten
    t = 4_001_000;
    lauf.hw.set("bf_time", t);
    lauf.hw.command(target, 4, cmd, 0);
    assert!(
        lauf.mot.command(target, cmd, 4001),
        "{text}: Befehl angenommen"
    );
    for k in 0..200 {
        t += PID_LOOP_US;
        let values = [0.0f32; 8];
        schreibe(&mut lauf, mode, &values, t, &text);
        let r = dier_aktiv(|a| lauf.sim.read(a), &s);
        let c = dier_aktiv(|a| lauf.hw.regs.read(a), &s);
        assert_eq!(r, c, "{text}: Takt {k}: gesendet oder ausgelassen");
        if r {
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {k} gesendet"));
        } else if mode == Mode::Channels {
            same_ausgelassen(lauf.sim, lauf.hw, &format!("{text}: Takt {k} ausgelassen"));
        } else {
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {k} ausgelassen"));
        }
        lauf.sim.check();
        assert!(
            lauf.hw.regs.faults().is_empty(),
            "{text}: Takt {k}: C-Fehler am DMA"
        );
    }
}

#[test]
fn commands_match_c() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Burst, Mode::Port] {
            for cmd in [7u8, 13, 20] {
                for target in [2u8, 255] {
                    for spinning in [false, true] {
                        befehl(chip, mode, cmd, target, spinning);
                    }
                }
            }
        }
    }
}

#[test]
fn command_refused_before_3s() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Channels, false);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        hw.set("bf_time", 1_000_000u32);
        hw.motor_init(4);
        hw.motor_post_init();
        hw.motor_enable(); // ms 1000
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        mot.enable(1000);
        let mut lauf = Lauf {
            hw: &mut hw,
            sim: &sim,
            mot: &mut mot,
            marke,
        };
        let text = format!("{chip:?} 3s-Sperre");
        same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));

        // 3000 ms nach dem Einschalten: nein (C: cmpTimeMs > 3000, nicht >=)
        lauf.hw.set("bf_time", 4_000_000u32); // ms 4000
        lauf.hw.command(2, 4, 7, 0);
        assert!(!lauf.mot.command(2, 7, 4000), "{text}: 3000 ms ablehnen");
        assert!(
            !lauf.mot.commands_ready(4000),
            "{text}: commands_ready 3000 ms"
        );
        // Verhaltensprobe: C hat auch abgelehnt, also senden alle Takte
        let mut t = 4_000_000u32;
        for k in 0..10 {
            t += PID_LOOP_US;
            let values = [0.0f32; 8];
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            assert!(
                dier_aktiv(|a| lauf.sim.read(a), &s),
                "{text}: Rust Takt {k} sendet"
            );
            assert!(
                dier_aktiv(|a| lauf.hw.regs.read(a), &s),
                "{text}: C Takt {k} sendet"
            );
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {k}"));
            lauf.sim.check();
        }
        // Ab 3001 ms: ja
        lauf.hw.set("bf_time", 4_001_000u32); // ms 4001
        lauf.hw.command(2, 4, 7, 0);
        assert!(lauf.mot.command(2, 7, 4001), "{text}: 3001 ms annehmen");
        assert!(
            lauf.mot.commands_ready(4001),
            "{text}: commands_ready 3001 ms"
        );
        // Verhaltensprobe: der angenommene Befehl lässt Takte aus, auf beiden
        // Seiten gleich (StartDelay von 80 Takten bei 125 µs Zyklus)
        let mut ausgelassen = 0;
        for k in 0..10 {
            t += PID_LOOP_US;
            let values = [0.0f32; 8];
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            let r = dier_aktiv(|a| lauf.sim.read(a), &s);
            let c = dier_aktiv(|a| lauf.hw.regs.read(a), &s);
            assert_eq!(r, c, "{text}: Takt {k} nach Befehl");
            if r {
                fertig(&mut lauf, &streams, t, &text);
                same(lauf.sim, lauf.hw, &format!("{text}: Takt {k} gesendet"));
            } else {
                ausgelassen += 1;
                same_ausgelassen(lauf.sim, lauf.hw, &format!("{text}: Takt {k} ausgelassen"));
            }
            lauf.sim.check();
            assert!(
                lauf.hw.regs.faults().is_empty(),
                "{text}: Takt {k}: C-Fehler"
            );
        }
        assert!(ausgelassen > 0, "{text}: Befehl muss Takte auslassen");
        // Nach disable: nein
        lauf.hw.motor_disable();
        lauf.mot.disable();
        lauf.hw.set("bf_time", 8_000_000u32); // ms 8000
        lauf.hw.command(2, 4, 7, 0);
        assert!(
            !lauf.mot.command(2, 7, 8000),
            "{text}: nach disable ablehnen"
        );
        assert!(
            !lauf.mot.commands_ready(8000),
            "{text}: commands_ready nach disable"
        );
    }
}

/// 40 Takte mit zufällig gültigen, verfälschten und fehlenden Antworten; die
/// Rohwerte der Telemetrie müssen nach jedem Takt gleich sein.
fn laeuft_telemetrie(chip: Chip, mode: Mode) {
    let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, mode, true);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    if mode == Mode::Port {
        hw.on_micros(1, None);
    }
    hw.set("bf_time", 1000u32);
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable();
    let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
    mot.enable(1);
    let mut lauf = Lauf {
        hw: &mut hw,
        sim: &sim,
        mot: &mut mot,
        marke,
    };
    let text = format!("{chip:?} {mode:?} Telemetrie");
    same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
    lauf.sim.check();
    lauf.sim.clocks_on(&s);
    let mut rng = Rng(0x9E37_79B9 ^ u32::from(chip == Chip::F411) ^ 0x5EED);
    for runde in 0..40u32 {
        let t = 1000 + runde * 500;
        let text = format!("{text} Runde {runde}");
        let mut values = [0.0f32; 8];
        for slot in values.iter_mut().take(4) {
            *slot = f32::from(rng.bereich(48, 2048) as u16);
        }
        // Wartezeit darf vorkommen: eine Portgruppe kann hängen
        schreibe(&mut lauf, mode, &values, t, &text);
        same(lauf.sim, lauf.hw, &format!("{text}: gesendet"));
        lauf.sim.check();
        assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        rohwerte_gleich(&mut lauf, &text);
        fertig(&mut lauf, &streams, t, &text);
        same(lauf.sim, lauf.hw, &format!("{text}: fertig"));
        lauf.sim.check();
        assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        if mode == Mode::Port {
            antwort_port(&mut rng, &mut lauf, &s, &streams, t, &text, true);
        } else {
            antwort_timer(&mut rng, &mut lauf, &s, &text);
        }
        same(lauf.sim, lauf.hw, &format!("{text}: empfangen"));
        lauf.sim.check();
        rohwerte_gleich(&mut lauf, &text);
    }
}

#[test]
fn telemetry_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Port] {
            laeuft_telemetrie(chip, mode);
        }
    }
}

/// Paket aus den übertragenen Wörtern eines Kanals rekonstruieren (MSB zuerst).
fn paket_aus_woorden(wörter: &[u32]) -> u16 {
    let mut p = 0u16;
    for (j, w) in wörter.iter().take(16).enumerate() {
        if *w == BIT1 {
            p |= 1 << (15 - j);
        }
    }
    p
}

#[test]
fn telemetry_request_lasts_one_packet() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Channels, false);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        hw.set("bf_time", 1000u32);
        hw.motor_init(4);
        hw.motor_post_init();
        hw.motor_enable();
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        mot.enable(1);
        let mut lauf = Lauf {
            hw: &mut hw,
            sim: &sim,
            mot: &mut mot,
            marke,
        };
        let text = format!("{chip:?} Telemetrieanforderung");
        let values = [100.0f32; 8];
        let mut t = 1000u32;

        // Drei Takte: ohne Anforderung, mit Anforderung an Motor 0, wieder ohne
        let mut takte: Vec<[u16; 4]> = Vec::new();
        for schritt in 0..3u32 {
            t += 500;
            if schritt == 1 {
                lauf.hw.request_telemetry(0);
                lauf.mot.request_telemetry(0);
            }
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            let mut pakete = [0u16; 4];
            for (i, line) in s.lines.iter().enumerate().take(4) {
                let strom = line.expect("Leitung").stream.expect("Strom");
                let c = lauf
                    .hw
                    .finish(strom.controller, strom.stream)
                    .expect("C sendet");
                let r = lauf.sim.complete(strom, lauf.marke).expect("Rust sendet");
                lauf.mot.on_interrupt(strom, t);
                assert_eq!(c.words, r.words, "{text}: Wörter Motor {i}");
                pakete[i] = paket_aus_woorden(&r.words);
            }
            takte.push(pakete);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {schritt}"));
            lauf.sim.check();
        }
        // Takt 0: keine Anforderung, Takt 1: Motor 0 angefordert, Takt 2: wieder keine
        for (i, p) in takte[0].iter().enumerate() {
            assert_eq!(p >> 5, 100, "{text}: Takt 0 Wert Motor {i}");
            assert_eq!((p >> 4) & 1, 0, "{text}: Takt 0 Telemetriebit Motor {i}");
        }
        assert_eq!(takte[1][0] >> 5, 100, "{text}: Takt 1 Wert Motor 0");
        assert_eq!(
            (takte[1][0] >> 4) & 1,
            1,
            "{text}: Takt 1 Telemetriebit Motor 0"
        );
        for (i, p) in takte[1].iter().enumerate().take(4).skip(1) {
            assert_eq!((p >> 4) & 1, 0, "{text}: Takt 1 Telemetriebit Motor {i}");
        }
        for (i, p) in takte[2].iter().enumerate() {
            assert_eq!((p >> 4) & 1, 0, "{text}: Takt 2 Telemetriebit Motor {i}");
        }
        // Die Prüfsumme muss zum Paket passen (C-Rechnung nachgerechnet)
        for pakete in &takte {
            for &p in pakete {
                assert_eq!(
                    p,
                    packet(p >> 5, (p >> 4) & 1 == 1, false),
                    "{text}: Prüfsumme"
                );
            }
        }
        let _ = streams;
    }
}

#[test]
fn bad_value_stops_all() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Channels, false);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        // Die C-Seite bleibt unangetastet: C kennt den F-123-Fix nicht und
        // würde mit undefiniertem lrintf weiterrechnen.
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        mot.enable(1);
        let text = format!("{chip:?} schlechter Wert");
        let null = hw.encode(false, packet(0, false, false));
        let hundert = hw.encode(false, packet(100, false, false));
        let faelle: [(f32, usize); 4] = [(f32::NAN, 0), (f32::INFINITY, 1), (-1.0, 2), (2048.0, 3)];
        let mut t = 1000u32;
        for (schlechter, motor) in faelle {
            let mut values = [100.0f32; 8];
            values[motor] = schlechter;
            t += 500;
            mot.write(&values, t);
            for &strom in &streams {
                let r = sim.complete(strom, marke).expect("Strom läuft");
                mot.on_interrupt(strom, t);
                assert_eq!(
                    r.words, null,
                    "{text}: {schlechter:?} an Motor {motor}: Stopp"
                );
            }
            sim.check();
            // Der nächste gültige Takt sendet wieder normal
            t += 500;
            mot.write(&[100.0f32; 8], t);
            for &strom in &streams {
                let r = sim.complete(strom, marke).expect("Strom läuft");
                mot.on_interrupt(strom, t);
                assert_eq!(
                    r.words, hundert,
                    "{text}: {schlechter:?} an Motor {motor}: danach normal"
                );
            }
            sim.check();
        }
    }
}

#[test]
fn disabled_writes_nothing() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Port] {
            let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, mode, false);
            let marke: &'static u8 = &geleakt.marke;
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            hw.set("bf_time", 1000u32);
            hw.motor_init(4);
            hw.motor_post_init();
            let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
            let text = format!("{chip:?} {mode:?} ausgeschaltet");
            assert!(!mot.is_enabled(), "{text}: am Anfang aus");
            // Vor enable schreiben beide Seiten nichts
            let _ = hw.regs.log();
            let _ = sim.0.borrow_mut().log();
            hw.motor_write(&[100.0f32; 8]);
            mot.write(&[100.0f32; 8], 1000);
            assert!(hw.regs.log().is_empty(), "{text}: C vor enable");
            assert!(
                sim.0.borrow_mut().log().is_empty(),
                "{text}: Rust vor enable"
            );
            // Ein normaler Takt nach enable
            hw.motor_enable();
            mot.enable(1);
            assert!(mot.is_enabled(), "{text}: nach enable an");
            let t = 1500u32;
            let mut lauf = Lauf {
                hw: &mut hw,
                sim: &sim,
                mot: &mut mot,
                marke,
            };
            schreibe(&mut lauf, mode, &[100.0f32; 8], t, &text);
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt nach enable"));
            lauf.sim.check();
            // Nach disable schreiben beide Seiten wieder nichts
            lauf.hw.motor_disable();
            lauf.mot.disable();
            assert!(!lauf.mot.is_enabled(), "{text}: nach disable aus");
            let _ = lauf.hw.regs.log();
            let _ = lauf.sim.0.borrow_mut().log();
            lauf.hw.set("bf_time", 2000u32);
            lauf.hw.motor_write(&[100.0f32; 8]);
            lauf.mot.write(&[100.0f32; 8], 2000);
            assert!(lauf.hw.regs.log().is_empty(), "{text}: C nach disable");
            assert!(
                lauf.sim.0.borrow_mut().log().is_empty(),
                "{text}: Rust nach disable"
            );
        }
    }
}

/// Feste Antworten für den Timer-Treiber einspeisen: je Motor ein 12-Bit-Wert
/// oder `None` für keine Antwort. Wie `antwort_timer`, aber mit gegebenen Werten.
fn antwort_timer_fest<M: Mmio>(
    lauf: &mut Lauf<M>,
    s: &Setup,
    werte: &[Option<u16>; 4],
    text: &str,
) {
    for (i, wert) in werte.iter().enumerate() {
        let Some(wert) = wert else { continue };
        let Some(line) = s.lines.get(i).copied().flatten() else {
            continue;
        };
        let Some(strom) = line.stream else { continue };
        let e = edges(*wert, 700);
        assert!(
            lauf.hw
                .receive(strom.controller, strom.stream, &e)
                .is_some(),
            "{text}: Empfang C Motor {i}"
        );
        assert!(
            lauf.sim.receive(strom, lauf.marke, &e).is_some(),
            "{text}: Empfang Rust Motor {i}"
        );
    }
}

/// Feste Antworten für den Port-Treiber einspeisen, je Portgruppe ein Strom.
/// Wie `antwort_port`, aber mit gegebenen Werten je Motor.
fn antwort_port_fest<M: Mmio>(
    lauf: &mut Lauf<M>,
    s: &Setup,
    streams: &[Stream],
    werte: &[Option<u16>; 4],
    t: u32,
    text: &str,
) {
    for &strom in streams {
        let Some(pacer) = s.pacers.iter().flatten().find(|p| p.stream == strom) else {
            continue;
        };
        let mut pins: Vec<(u8, u16)> = Vec::new();
        for (i, line) in s.lines.iter().enumerate() {
            let Some(line) = line else { continue };
            if line.pin.port != pacer.port {
                continue;
            }
            if let Some(wert) = werte.get(i).copied().flatten() {
                pins.push((line.pin.num, wert));
            }
        }
        let abtast = samples(&pins, 20);
        assert!(
            lauf.hw
                .receive(strom.controller, strom.stream, &abtast)
                .is_some(),
            "{text}: Empfang C {strom:?}"
        );
        assert_eq!(
            lauf.sim.receive(strom, lauf.marke, &abtast),
            Some(true),
            "{text}: Empfang Rust {strom:?}"
        );
        lauf.mot.on_interrupt(strom, t);
    }
}

/// Antworten je nach Betriebsart einspeisen.
fn antworte<M: Mmio>(
    lauf: &mut Lauf<M>,
    mode: Mode,
    s: &Setup,
    streams: &[Stream],
    werte: &[Option<u16>; 4],
    t: u32,
    text: &str,
) {
    match mode {
        Mode::Port => antwort_port_fest(lauf, s, streams, werte, t, text),
        _ => antwort_timer_fest(lauf, s, werte, text),
    }
}

/// EDT-Bestätigung bei stehendem Befehl «Extended Telemetry Enable» (13):
/// Antwortet der Regler mit 0x0E00, setzt C das Zustandsereignis-Bit, statt den
/// Rohwert zu speichern; bei jedem anderen Befehlsstand und bei jedem anderen
/// Wert wird der Rohwert gespeichert. Beides muss auf beiden Seiten gleich
/// sein, und `pending` muss nach dem Ablegen gesetzt sein.
///
/// C: `pwmTelemetryDecode` (pwm_output_dshot_shared.c:312) und
/// `bbDecodeTelemetry` (dshot_bitbang.c:614)
fn edt_antwort(chip: Chip, mode: Mode) {
    let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, mode, true);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    if mode == Mode::Port {
        // Sonst steht die Uhr in C während der Wartezeit in `motor_write`
        hw.on_micros(1, None);
    }
    hw.set("bf_time", 1_000_000u32); // ms 1000
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable();
    let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
    mot.enable(1000);
    let mut lauf = Lauf {
        hw: &mut hw,
        sim: &sim,
        mot: &mut mot,
        marke,
    };
    let text = format!("{chip:?} {mode:?} EDT");
    same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
    lauf.sim.check();
    lauf.sim.clocks_on(&s);
    let values = [100.0f32; 8];
    let mut t = 1_000_000u32;

    // Runde 1: senden, dann normale Antworten einspeisen
    t += 500;
    schreibe(&mut lauf, mode, &values, t, &text);
    same(lauf.sim, lauf.hw, &format!("{text}: Runde 1 gesendet"));
    fertig(&mut lauf, &streams, t, &text);
    antworte(
        &mut lauf,
        mode,
        &s,
        &streams,
        &[Some(0x123), Some(0x111), Some(0x222), Some(0x333)],
        t,
        &text,
    );
    same(lauf.sim, lauf.hw, &format!("{text}: Runde 1 empfangen"));
    lauf.sim.check();

    // Runde 2: dekodiert die Antworten aus Runde 1, noch ohne Befehl
    t += 500;
    schreibe(&mut lauf, mode, &values, t, &text);
    rohwerte_gleich(&mut lauf, &format!("{text}: Runde 2"));
    {
        let tel = lauf.mot.telemetry().expect("Telemetrie vorhanden");
        assert!(tel.pending, "{text}: pending nach dem Ablegen");
        for (m, w) in [0x123u16, 0x111, 0x222, 0x333].iter().enumerate() {
            assert_eq!(tel.motors[m].raw, *w, "{text}: Rohwert Motor {m}");
            assert_eq!(
                tel.motors[m].types & STATE_EVENTS,
                0,
                "{text}: Bit Motor {m}"
            );
        }
    }
    fertig(&mut lauf, &streams, t, &text);

    // Befehl 13 an Motor 1: 3001 ms nach dem Einschalten. Die Motoren drehen,
    // der Eintrag wartet also in IDLEWAIT, und `current(1)` bleibt 13.
    t = 4_001_000;
    lauf.hw.set("bf_time", t);
    lauf.hw
        .command(1, 4, DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE, 0);
    assert!(
        lauf.mot
            .command(1, DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE, 4001),
        "{text}: Befehl angenommen"
    );
    // 0x0E00 an Motor 1 (Befehl 13 steht an) und an Motor 2 (Befehl 0 steht an)
    antworte(
        &mut lauf,
        mode,
        &s,
        &streams,
        &[Some(0x456), Some(0x0E00), Some(0x0E00), Some(0x444)],
        t,
        &text,
    );

    // Runde 3: dekodiert mit stehendem Befehl
    t += 500;
    schreibe(&mut lauf, mode, &values, t, &text);
    rohwerte_gleich(&mut lauf, &format!("{text}: Runde 3"));
    {
        let tel = lauf.mot.telemetry().expect("Telemetrie vorhanden");
        assert!(tel.pending, "{text}: pending nach dem Ablegen");
        assert_eq!(tel.motors[1].raw, 0x111, "{text}: Rohwert Motor 1 bleibt");
        assert_eq!(
            tel.motors[1].types & STATE_EVENTS,
            STATE_EVENTS,
            "{text}: Zustandsereignis-Bit Motor 1"
        );
        assert_eq!(tel.motors[0].raw, 0x456, "{text}: Rohwert Motor 0");
        assert_eq!(
            tel.motors[2].raw, 0x0E00,
            "{text}: 0x0E00 ohne Befehl wird gespeichert"
        );
        assert_eq!(
            tel.motors[2].types & STATE_EVENTS,
            0,
            "{text}: kein Zustandsereignis-Bit Motor 2"
        );
    }
    same(lauf.sim, lauf.hw, &format!("{text}: Runde 3 gesendet"));
    fertig(&mut lauf, &streams, t, &text);
    // Normale Antwort an Motor 1, während Befehl 13 noch steht
    antworte(
        &mut lauf,
        mode,
        &s,
        &streams,
        &[Some(0x789), Some(0x0ABC), Some(0x555), Some(0x666)],
        t,
        &text,
    );

    // Runde 4: der normale Wert muss gespeichert werden, nicht das Bit
    t += 500;
    schreibe(&mut lauf, mode, &values, t, &text);
    rohwerte_gleich(&mut lauf, &format!("{text}: Runde 4"));
    {
        let tel = lauf.mot.telemetry().expect("Telemetrie vorhanden");
        assert_eq!(
            tel.motors[1].raw, 0x0ABC,
            "{text}: normaler Wert trotz stehendem Befehl"
        );
        assert_eq!(tel.motors[0].raw, 0x789, "{text}: Rohwert Motor 0");
        assert_eq!(tel.motors[2].raw, 0x555, "{text}: Rohwert Motor 2");
    }
    fertig(&mut lauf, &streams, t, &text);
    same(lauf.sim, lauf.hw, &format!("{text}: Ende"));
    lauf.sim.check();
    assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
}

#[test]
fn edt_reply_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Port] {
            edt_antwort(chip, mode);
        }
    }
}

/// Grenzwerte der Wertprüfung (C-FIX(F-123)): 2047.0 ist erlaubt und wird wie
/// in C gesendet, erst darüber stoppt der Takt. Werte ab Index `count` werden
/// von beiden Seiten nicht gelesen und dürfen daher auch ungültig sein.
#[test]
fn throttle_limit_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Channels, false);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        hw.set("bf_time", 1_000_000u32);
        hw.motor_init(4);
        hw.motor_post_init();
        hw.motor_enable();
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        mot.enable(1000);
        let mut lauf = Lauf {
            hw: &mut hw,
            sim: &sim,
            mot: &mut mot,
            marke,
        };
        let text = format!("{chip:?} Wertgrenze");
        same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
        lauf.sim.check();
        lauf.sim.clocks_on(&s);
        let mut t = 1_000_000u32;
        // Fall 0: 2047.0 an Motor 0 und 3, Rundungsgrenze 100.5, ungültige
        // Werte ab Index 4 (ausserhalb `count`, werden nicht gelesen)
        // Fall 1: 2047.0 an Motor 1, 2046.5 rundet zur geraden Zahl
        // Fall 2: alle vier Motoren am oberen Ende
        let faelle: [[f32; 8]; 3] = [
            [
                2047.0,
                0.0,
                100.5,
                2047.0,
                f32::NAN,
                f32::INFINITY,
                -1.0,
                2048.0,
            ],
            [0.0, 2047.0, 48.0, 2046.5, 0.0, 0.0, 0.0, 0.0],
            [2047.0, 2047.0, 2047.0, 2047.0, 0.0, 0.0, 0.0, 0.0],
        ];
        for (k, values) in faelle.iter().enumerate() {
            t += 500;
            let text = format!("{text} Fall {k}");
            schreibe(&mut lauf, Mode::Channels, values, t, &text);
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: gesendet"));
            lauf.sim.check();
            assert!(lauf.hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        }
    }
}

/// Die 3-s-Erkennungspause darf durch Aufrufe vor dem Einschalten nicht
/// verbraucht werden: C latched `firstCommand` nur, wenn die Einschaltzeit
/// ungleich 0 ist (`dshotStreamingCommandsAreEnabled`, dshot_command.c:150).
/// Grenze: genau 3000 ms nach `enable` nein, ab 3001 ms ja.
#[test]
fn streaming_ready_before_enable() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Channels, false);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        hw.set("bf_time", 1000u32);
        hw.motor_init(4);
        hw.motor_post_init();
        // C: Befehl vor dem Einschalten ablehnen (Einschaltzeit 0, kein Latch)
        hw.command(2, 4, 7, 0);
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        let text = format!("{chip:?} Bereitschaft vor enable");
        // Rust: Aufrufe vor dem Einschalten lehnen ab und dürfen nicht vormerken
        assert!(!mot.commands_ready(10_000), "{text}: vor enable bereit");
        assert!(!mot.command(2, 7, 10_000), "{text}: vor enable angenommen");
        // Einschalten bei ms 100
        hw.set("bf_time", 100_000u32);
        hw.motor_enable();
        mot.enable(100);
        let mut lauf = Lauf {
            hw: &mut hw,
            sim: &sim,
            mot: &mut mot,
            marke,
        };
        same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
        lauf.sim.check();
        lauf.sim.clocks_on(&s);
        let values = [0.0f32; 8];

        // 100 ms nach dem Einschalten: beide Seiten lehnen ab und senden weiter
        let mut t = 200_000u32;
        lauf.hw.set("bf_time", t);
        lauf.hw.command(2, 4, 7, 0);
        assert!(!lauf.mot.command(2, 7, 200), "{text}: 100 ms angenommen");
        assert!(!lauf.mot.commands_ready(200), "{text}: 100 ms bereit");
        for k in 0..5 {
            t += PID_LOOP_US;
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            assert!(
                dier_aktiv(|a| lauf.sim.read(a), &s),
                "{text}: Rust Takt {k} sendet"
            );
            assert!(
                dier_aktiv(|a| lauf.hw.regs.read(a), &s),
                "{text}: C Takt {k} sendet"
            );
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {k}"));
            lauf.sim.check();
        }

        // Genau 3000 ms nach dem Einschalten: nein (C: cmpTimeMs > 3000)
        t = 3_100_000;
        lauf.hw.set("bf_time", t);
        lauf.hw.command(2, 4, 7, 0);
        assert!(!lauf.mot.command(2, 7, 3100), "{text}: 3000 ms angenommen");
        assert!(!lauf.mot.commands_ready(3100), "{text}: 3000 ms bereit");
        for k in 0..5 {
            t += PID_LOOP_US;
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            assert!(
                dier_aktiv(|a| lauf.sim.read(a), &s),
                "{text}: Rust Takt {k} nach 3000 ms sendet"
            );
            assert!(
                dier_aktiv(|a| lauf.hw.regs.read(a), &s),
                "{text}: C Takt {k} nach 3000 ms sendet"
            );
            fertig(&mut lauf, &streams, t, &text);
            same(lauf.sim, lauf.hw, &format!("{text}: Takt {k} nach 3000 ms"));
            lauf.sim.check();
        }

        // Ab 3001 ms: ja, auf beiden Seiten
        t = 3_101_000;
        lauf.hw.set("bf_time", t);
        lauf.hw.command(2, 4, 7, 0);
        assert!(lauf.mot.command(2, 7, 3101), "{text}: 3001 ms abgelehnt");
        assert!(
            lauf.mot.commands_ready(3101),
            "{text}: 3001 ms nicht bereit"
        );
        // Verhaltensprobe: der Befehl lässt Takte aus, auf beiden Seiten gleich
        let mut ausgelassen = 0;
        for k in 0..10 {
            t += PID_LOOP_US;
            schreibe(&mut lauf, Mode::Channels, &values, t, &text);
            let r = dier_aktiv(|a| lauf.sim.read(a), &s);
            let c = dier_aktiv(|a| lauf.hw.regs.read(a), &s);
            assert_eq!(r, c, "{text}: Takt {k} nach Befehl");
            if r {
                fertig(&mut lauf, &streams, t, &text);
                same(lauf.sim, lauf.hw, &format!("{text}: Takt {k} gesendet"));
            } else {
                ausgelassen += 1;
                same_ausgelassen(lauf.sim, lauf.hw, &format!("{text}: Takt {k} ausgelassen"));
            }
            lauf.sim.check();
            assert!(
                lauf.hw.regs.faults().is_empty(),
                "{text}: Takt {k}: C-Fehler"
            );
        }
        assert!(ausgelassen > 0, "{text}: Befehl muss Takte auslassen");
    }
}

/// Register, an denen man sieht, ob ein Takt gesendet hat: Stromrichtung,
/// -länge und -quelle sowie die Periode des Taktgebers. M0AR fehlt wie in
/// `same`, weil die Puffer auf beiden Seiten verschiedene Adressen haben.
fn sende_spuren(read: impl Fn(u32) -> u32, s: &Setup, streams: &[Stream]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for &strom in streams {
        for off in [0u32, 4, 8] {
            out.push((strom.registers() + off, read(strom.registers() + off)));
        }
        out.push((strom.status(), read(strom.status())));
    }
    for pacer in s.pacers.iter().flatten() {
        let arr = timer_base(pacer.tim) + bf_hal_stm32::timer::ARR;
        out.push((arr, read(arr)));
    }
    out
}

/// Bricht in einem ausgelassenen Takt (Befehlspause) der Empfang ab und läuft die verspätete
/// Antwort erst danach ein, dekodieren sie beide Seiten im nächsten Takt.
/// Gefunden in spec/evidence/review/T-1710.md.
#[test]
fn abbruch_in_ausgelassenem_takt() {
    for chip in [Chip::F405, Chip::F411] {
        let (cfg, mut hw, sim, s, streams, geleakt) = teile(chip, 7, Mode::Port, true);
        let marke: &'static u8 = &geleakt.marke;
        let buffers: &'static mut Buffers = &mut geleakt.buffers;
        // Sonst steht die Uhr in C während der Wartezeit in `motor_write`
        hw.on_micros(1, None);
        hw.set("bf_time", 1_000_000u32); // ms 1000
        hw.motor_init(4);
        hw.motor_post_init();
        hw.motor_enable();
        let mut mot = MotorOut::new(&sim, &s, 4, &cfg, PID_LOOP_US, buffers).expect("Treiber");
        mot.enable(1000);
        let mut lauf = Lauf {
            hw: &mut hw,
            sim: &sim,
            mot: &mut mot,
            marke,
        };
        let text = format!("{chip:?} Abbruch in Pause");
        same(lauf.sim, lauf.hw, &format!("{text}: Einrichtung"));
        lauf.sim.check();
        lauf.sim.clocks_on(&s);
        let values = [0.0f32; 8]; // Motoren ruhen
        let mut t = 1_000_000u32;

        // Takt 0: normal senden, dann Antworten einspeisen
        t += 500;
        schreibe(&mut lauf, Mode::Port, &values, t, &text);
        fertig(&mut lauf, &streams, t, &text);
        antwort_port_fest(
            &mut lauf,
            &s,
            &streams,
            &[Some(0x100), Some(0x200), Some(0x300), Some(0x400)],
            t,
            &text,
        );

        // Takt 1: dekodiert die Antworten aus Takt 0 und sendet normal.
        // Danach bleibt der Empfang offen: keine Antwort einspeisen.
        t += 500;
        schreibe(&mut lauf, Mode::Port, &values, t, &text);
        rohwerte_gleich(&mut lauf, &format!("{text}: Takt 1"));
        fertig(&mut lauf, &streams, t, &text);

        // Befehl 7 an Motor 0: die Motoren ruhen, also folgen 80 ausgelassene
        // Takte (STARTDELAY bei 125 µs Zyklus)
        t = 4_001_000;
        lauf.hw.set("bf_time", t);
        lauf.hw.command(0, 4, 7, 0);
        assert!(lauf.mot.command(0, 7, 4001), "{text}: Befehl angenommen");

        // Takt A (ausgelassen): der offene Empfang läuft in die Wartezeit und
        // wird auf beiden Seiten abgebrochen
        let vor_a_c = sende_spuren(|a| lauf.hw.regs.read(a), &s, &streams);
        t += PID_LOOP_US;
        let waited = schreibe(&mut lauf, Mode::Port, &values, t, &text);
        assert!(waited > 50, "{text}: Takt A musste auf den Empfang warten");
        // C ist in der Wartezeit um die Timeout-Spanne weitergerückt
        assert!(
            lauf.hw.get::<u32>("bf_time") > t + 50,
            "{text}: C-Wartezeit in Takt A"
        );
        // Kein Senden auf der C-Seite: Strom und Periode unverändert, der
        // Empfang läuft noch. Mit `same` gilt das dann auch für Rust.
        assert_eq!(
            sende_spuren(|a| lauf.hw.regs.read(a), &s, &streams),
            vor_a_c,
            "{text}: Takt A C hat gesendet"
        );
        same(lauf.sim, lauf.hw, &format!("{text}: Takt A"));
        lauf.sim.check();

        // Die verspätete gültige Antwort läuft jetzt ein (beide Portgruppen)
        antwort_port_fest(
            &mut lauf,
            &s,
            &streams,
            &[Some(0x111), Some(0x222), Some(0x333), Some(0x444)],
            t,
            &text,
        );

        // Takt B (ausgelassen): C dekodiert die verspätete Antwort, weil
        // `bbDecodeTelemetry` den Abbruchvermerk schon in Takt A aufgeräumt
        // hat; Rust ebenso.
        let vor_b_c = sende_spuren(|a| lauf.hw.regs.read(a), &s, &streams);
        t += PID_LOOP_US;
        let waited = schreibe(&mut lauf, Mode::Port, &values, t, &text);
        assert_eq!(waited, 0, "{text}: Takt B wartet nicht");
        assert_eq!(
            sende_spuren(|a| lauf.hw.regs.read(a), &s, &streams),
            vor_b_c,
            "{text}: Takt B C hat gesendet"
        );
        same(lauf.sim, lauf.hw, &format!("{text}: Takt B"));
        lauf.sim.check();

        // C räumt den Abbruchvermerk in jedem Takt auf (`bbDecodeTelemetry`, dshot_bitbang.c:639)
        // und dekodiert die verspätete Antwort jetzt; Rust ebenso (`DshotPort::skip`).
        let spaet = [0x111u16, 0x222, 0x333, 0x444];
        let tel = lauf.mot.telemetry().expect("Telemetrie vorhanden");
        for (m, &wert) in spaet.iter().enumerate() {
            assert_eq!(
                lauf.hw.telemetry(m as u8)[0],
                u32::from(wert),
                "{text}: Takt B C Motor {m} dekodiert die verspätete Antwort"
            );
            assert_eq!(
                tel.motors[m].raw, wert,
                "{text}: Takt B Rust Motor {m} ebenso"
            );
        }

        // Rest der Befehlspause bis zum ersten gesendeten Takt: beide Seiten
        // lassen weiter aus und bleiben registergleich.
        let mut gesendet = false;
        for k in 0..100 {
            let vor = sende_spuren(|a| lauf.sim.read(a), &s, &streams);
            t += PID_LOOP_US;
            schreibe(&mut lauf, Mode::Port, &values, t, &text);
            if sende_spuren(|a| lauf.sim.read(a), &s, &streams) != vor {
                gesendet = true;
                fertig(&mut lauf, &streams, t, &text);
                // Neue Antworten für den nächsten Takt
                antwort_port_fest(
                    &mut lauf,
                    &s,
                    &streams,
                    &[Some(0x555), Some(0x666), Some(0x777), Some(0x123)],
                    t,
                    &text,
                );
                break;
            }
            same(lauf.sim, lauf.hw, &format!("{text}: Pause {k}"));
            lauf.sim.check();
        }
        assert!(
            gesendet,
            "{text}: nach der Pause muss wieder gesendet werden"
        );

        // Erholung: seit dem gesendeten Takt ist der Vermerk aufgeräumt, beide
        // Seiten dekodieren die neuen Antworten wieder gleich.
        t += PID_LOOP_US;
        schreibe(&mut lauf, Mode::Port, &values, t, &text);
        rohwerte_gleich(&mut lauf, &format!("{text}: Erholung"));
    }
}
