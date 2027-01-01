// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/dshot_bitbang.c und
// src/platform/STM32/dshot_bitbang_stdperiph.c
//! T-1686: DShot über GPIO-Ports (Bitbang) gegen das C-Original. Register und
//! übertragene Wörter müssen nach jedem Schritt gleich sein, F405 und F411.
mod common;

use bf_drivers::dshot::packet;
use bf_drivers::dshot_bitbang::{Decoder, INVALID, NO_EDGE};
use bf_hal_stm32::dshot_port::{Buffers, DshotPort};
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::motor::{Mode, Protocol, Setup, Stream, MAX_MOTORS};
use common::*;

/// `DEBUG_DSHOT_TELEMETRY_COUNTS` in `build/debug.h`, damit C in `debug[2]` zählt
const DEBUG_DSHOT_TELEMETRY_COUNTS: u8 = 84;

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
/// liegen und darf keine beliebige Heap-Referenz sein, die in einem anderen
/// 4-GiB-Bereich landet.
struct Puffer {
    buffers: Buffers,
    marke: u8,
}

/// Konfiguration, C-Seite und Registermodell vor `motor_init`, dazu die Aufteilung.
fn teile(chip: Chip, protocol: u8, bidir: bool) -> (Hw, Sim, Setup, Vec<Stream>) {
    let cfg = config(&pins(chip), |m| {
        m.dev_motorProtocol = protocol;
        m.dev_useDshotBitbang = 1;
        m.dev_useDshotTelemetry = bidir.into();
        m.dev_useBurstDshot = 0;
    });
    let hw = c_side(chip, &cfg);
    let sim = Sim::like(chip, &hw);
    let s = setup(
        chip,
        &hw,
        Mode::Port,
        Protocol::from_config(protocol).expect("Protokoll"),
        bidir,
    );
    let streams = streams(&s);
    (hw, sim, s, streams)
}

/// C-Seite einrichten (`motor_init`, `motor_post_init`, `motor_enable`) und den
/// Rust-Treiber daneben stellen (`hold_low`, `new`). Gibt den Treiber und die
/// Marke in seinem Speicherblock zurück.
fn prepare<'a>(
    hw: &mut Hw,
    sim: &'a Sim,
    s: &Setup,
    bidir: bool,
) -> (DshotPort<&'a Sim>, &'static u8) {
    if bidir {
        // Sonst steht die Uhr in C während der Wartezeit in `motor_write`
        hw.on_micros(1, None);
    }
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable();
    let geleakt: &'static mut Puffer = Box::leak(Box::new(Puffer {
        buffers: Buffers::default(),
        marke: 0,
    }));
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    DshotPort::hold_low(sim, s);
    let d = DshotPort::new(sim, s, buffers).expect("Treiber");
    (d, marke)
}

/// Ein sendender Strom läuft fertig: C und Rust, danach der Interrupt auf
/// beiden Seiten. Die übertragenen Wörter müssen gleich sein.
fn fertig<M: Mmio>(
    hw: &mut Hw,
    sim: &Sim,
    d: &mut DshotPort<M>,
    strom: Stream,
    marke: &'static u8,
    text: &str,
) {
    let c = hw.finish(strom.controller, strom.stream);
    let r = sim.complete(strom, marke);
    if r.is_some() {
        d.on_interrupt(strom);
    }
    match (c, r) {
        (Some(c), Some(r)) => {
            assert_eq!(c.to, r.to, "{text}: Ziel von {strom:?}");
            assert_eq!(c.words, r.words, "{text}: Wörter von {strom:?}");
        }
        (None, None) => {}
        (c, r) => panic!("{text}: Strom {strom:?} nur auf einer Seite: C={c:?} Rust={r:?}"),
    }
}

/// Abtastwerte eines Ports: Jeder Motor der Portgruppe meldet `wert`.
fn meldewerte(s: &Setup, strom: Stream, wert: u16) -> Vec<u32> {
    let mut pins: Vec<(u8, u16)> = Vec::new();
    if let Some(pacer) = s.pacers.iter().flatten().find(|p| p.stream == strom) {
        for line in s.lines.iter().flatten() {
            if line.pin.port == pacer.port {
                pins.push((line.pin.num, wert));
            }
        }
    }
    samples(&pins, 20)
}

/// Antwort des Reglers für einen Strom einspeisen und den Empfang auf beiden
/// Seiten abschliessen.
fn empfange<M: Mmio>(
    hw: &mut Hw,
    sim: &Sim,
    d: &mut DshotPort<M>,
    strom: Stream,
    marke: &'static u8,
    werte: &[u32],
    text: &str,
) {
    assert!(
        hw.receive(strom.controller, strom.stream, werte).is_some(),
        "{text}: Empfang C {strom:?}"
    );
    let done = sim.receive(strom, marke, werte);
    assert_eq!(done, Some(true), "{text}: Empfang Rust {strom:?}");
    if done == Some(true) {
        d.on_interrupt(strom);
    }
}

/// 30 Runden im Abstand von 500 µs mit zufälligen Werten gegen das C-Original
fn laeuft(chip: Chip, protocol: u8, bidir: bool) {
    let (mut hw, sim, s, streams) = teile(chip, protocol, bidir);
    let (mut d, marke) = prepare(&mut hw, &sim, &s, bidir);
    let text = format!("{chip:?} P{protocol} bidir={bidir}");
    same(&sim, &hw, &format!("{text}: Einrichtung"));
    sim.check();
    sim.clocks_on(&s);
    let mut rng =
        Rng(0x9E37_79B9 ^ u32::from(protocol) ^ u32::from(chip == Chip::F411) ^ u32::from(bidir));
    let mut decoder = Decoder::default();
    let mut roh = [0u32; MAX_MOTORS];
    let mut gelesen = 0u32;
    let mut ungueltig = 0u32;
    for runde in 0..30u32 {
        let t = 1000 + runde * 500;
        let text = format!("{text} Runde {runde}");
        // Meldewerte der Regler für diese Runde
        let mut antwort = [0u16; MAX_MOTORS];
        for slot in antwort.iter_mut().take(4) {
            *slot = rng.bereich(0, 0x1000) as u16;
        }
        if runde > 0 {
            // Ausgabe des vorigen Pakets abschliessen; mit Telemetrie schaltet
            // der Interrupt danach auf Empfang.
            for &strom in &streams {
                fertig(&mut hw, &sim, &mut d, strom, marke, &text);
            }
            same(&sim, &hw, &format!("{text}: Ausgabe fertig"));
            sim.check();
            assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
            if bidir {
                // Antwort des Reglers je Port einspeisen
                for &strom in &streams {
                    let Some(pacer) = s.pacers.iter().flatten().find(|p| p.stream == strom) else {
                        continue;
                    };
                    let mut pins: Vec<(u8, u16)> = Vec::new();
                    for (i, line) in s.lines.iter().enumerate() {
                        if let Some(l) = line {
                            if l.pin.port == pacer.port {
                                pins.push((l.pin.num, antwort[i]));
                            }
                        }
                    }
                    let werte = samples(&pins, 20);
                    assert!(
                        hw.receive(strom.controller, strom.stream, &werte).is_some(),
                        "{text}: Empfang C {strom:?}"
                    );
                    let done = sim.receive(strom, marke, &werte);
                    assert_eq!(done, Some(true), "{text}: Empfang Rust {strom:?}");
                    if done == Some(true) {
                        d.on_interrupt(strom);
                    }
                }
                same(&sim, &hw, &format!("{text}: empfangen"));
                sim.check();
            }
        }
        // Werte und Pakete für diese Runde
        let mut values = [0.0f32; 8];
        let mut packets = [0u16; MAX_MOTORS];
        for (i, slot) in values.iter_mut().enumerate().take(4) {
            let v = rng.bereich(48, 2048) as u16;
            let req = bidir && rng.next() & 1 == 1;
            *slot = f32::from(v);
            if let Some(p) = packets.get_mut(i) {
                *p = packet(v, req, bidir);
            }
            if req {
                hw.request_telemetry(i as u8);
            }
        }
        hw.set("bf_time", t);
        hw.motor_write(&values);
        // Rust: warten, Antwort lesen, senden
        let mut waited = 0u32;
        while !d.ready(waited) {
            waited += 1;
            assert!(waited < 1000, "{text}: ready kommt nicht zur Ruhe");
        }
        assert_eq!(waited, 0, "{text}: unerwartete Wartezeit");
        if bidir {
            for (m, roh_slot) in roh.iter_mut().enumerate().take(4) {
                let Some((werte, bit)) = d.reply(m) else {
                    continue;
                };
                let v = decoder.decode(t, werte, bit);
                if v != NO_EDGE {
                    gelesen += 1;
                    if v == INVALID {
                        ungueltig += 1;
                    } else {
                        *roh_slot = v;
                    }
                }
            }
        }
        d.write(&packets, t);
        same(&sim, &hw, &format!("{text}: gesendet"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        if bidir {
            for m in 0..4u8 {
                let [roh_c, gelesen_c, ungueltig_c] = hw.telemetry(m);
                assert_eq!(roh_c, roh[m as usize], "{text}: Rohwert Motor {m}");
                assert_eq!(gelesen_c, gelesen, "{text}: gelesene Pakete");
                assert_eq!(ungueltig_c, ungueltig, "{text}: ungültige Pakete");
            }
        } else {
            for m in 0..4u8 {
                assert_eq!(hw.telemetry(m), [0, 0, 0], "{text}: keine Telemetrie");
            }
        }
    }
}

#[test]
fn matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in 5..=7u8 {
            for bidir in [false, true] {
                laeuft(chip, protocol, bidir);
            }
        }
    }
}

/// F-119: Alle Motorpins sind nach `hold_low` Ausgang und low, mit und ohne Telemetrie
#[test]
fn hold_low_setzt_ausgaenge() {
    for chip in [Chip::F405, Chip::F411] {
        for bidir in [false, true] {
            let (_hw, sim, s, _) = teile(chip, 7, bidir);
            DshotPort::hold_low(&sim, &s);
            for line in s.lines.iter().flatten() {
                let base = 0x4002_0000 + u32::from(line.pin.port) * 0x400;
                let moder = sim.0.borrow().read(base);
                assert_eq!(
                    moder >> (2 * u32::from(line.pin.num)) & 3,
                    1,
                    "{chip:?} bidir={bidir}: Pin {}.{} ist nicht Ausgang",
                    line.pin.port,
                    line.pin.num
                );
                let odr = sim.0.borrow().read(base + 0x14);
                assert_eq!(
                    odr >> u32::from(line.pin.num) & 1,
                    0,
                    "{chip:?} bidir={bidir}: Pin {}.{} ist nicht low",
                    line.pin.port,
                    line.pin.num
                );
            }
        }
    }
}

/// Hängendes Paket: Ein Strom läuft nicht fertig; das nächste `write` nach
/// Ablauf der Zeit lädt ihn neu und sendet. Genau eine Portgruppe scheitert,
/// damit `failures()` und C `debug[2]` eins zählen.
#[test]
fn haengendes_paket() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, s, streams) = teile(chip, 7, true);
        let (mut d, marke) = prepare(&mut hw, &sim, &s, true);
        hw.set("debugMode", DEBUG_DSHOT_TELEMETRY_COUNTS);
        let text = format!("{chip:?} hängendes Paket");
        let packets = [packet(100, false, true); MAX_MOTORS];
        let values = [100.0f32; 8];
        let fertig_strom = streams.get(1).copied().expect("zweiter Strom");
        // Runde 0: senden. Der erste Strom bleibt laufen, der zweite läuft
        // fertig und empfängt eine Antwort, damit genau eine Portgruppe hängt.
        let t0 = 1000u32;
        hw.set("bf_time", t0);
        hw.motor_write(&values);
        assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
        d.write(&packets, t0);
        same(&sim, &hw, &format!("{text}: gesendet"));
        sim.check();
        fertig(&mut hw, &sim, &mut d, fertig_strom, marke, &text);
        empfange(
            &mut hw,
            &sim,
            &mut d,
            fertig_strom,
            marke,
            &meldewerte(&s, fertig_strom, 0x123),
            &text,
        );
        same(&sim, &hw, &format!("{text}: empfangen"));
        sim.check();
        // Runde 1 nach Ablauf der Zeit (DShot600: 56 µs): der hängende Strom
        // wird neu geladen und sendet.
        let t1 = t0 + 56 + 100;
        hw.set("bf_time", t1);
        hw.motor_write(&values);
        assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
        d.write(&packets, t1);
        assert_eq!(d.failures(), 1, "{text}: Rust failures");
        let dbg: [i16; 4] = hw.get("debug");
        assert_eq!(dbg[2], 1, "{text}: C debug[2]");
        same(&sim, &hw, &format!("{text}: neu geladen"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        // Das Paket geht hinaus
        for &strom in &streams {
            fertig(&mut hw, &sim, &mut d, strom, marke, &text);
        }
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
    }
}

/// Hängender Empfang: Nur eine Portgruppe bekommt eine Antwort; bei der
/// anderen läuft der Empfang nicht fertig. `ready` wird nach der Wartezeit
/// wahr, `reply` ist für die hängende Gruppe `None`, das nächste Paket geht
/// hinaus.
#[test]
fn haengender_empfang() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, s, streams) = teile(chip, 7, true);
        let (mut d, marke) = prepare(&mut hw, &sim, &s, true);
        hw.set("debugMode", DEBUG_DSHOT_TELEMETRY_COUNTS);
        let text = format!("{chip:?} hängender Empfang");
        let packets = [packet(100, false, true); MAX_MOTORS];
        let values = [100.0f32; 8];
        let antwortet = streams.get(1).copied().expect("zweiter Strom");
        // Runde 0: senden und abschliessen, damit beide Ports auf Empfang
        // schalten. Nur der zweite Strom bekommt eine Antwort; der erste
        // Empfang bleibt hängen. Motor 0 liegt an der Portgruppe des ersten
        // Stroms.
        let t0 = 1000u32;
        hw.set("bf_time", t0);
        hw.motor_write(&values);
        assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
        d.write(&packets, t0);
        for &strom in &streams {
            fertig(&mut hw, &sim, &mut d, strom, marke, &text);
        }
        empfange(
            &mut hw,
            &sim,
            &mut d,
            antwortet,
            marke,
            &meldewerte(&s, antwortet, 0x123),
            &text,
        );
        same(&sim, &hw, &format!("{text}: Empfang läuft"));
        sim.check();
        // Runde 1: keine Antwort für die erste Portgruppe, der Empfang hängt
        let t1 = t0 + 500;
        hw.set("bf_time", t1);
        hw.motor_write(&values);
        let mut waited = 0u32;
        while !d.ready(waited) {
            waited += 1;
            assert!(waited < 1000, "{text}: ready kommt nicht zur Ruhe");
        }
        // DShot600: (140 * 1000000 / 2250000) * 5 / 4 = 77 µs Wartezeit
        assert_eq!(waited, 78, "{text}: Wartezeit");
        assert!(d.reply(0).is_none(), "{text}: reply nach Abbruch");
        d.write(&packets, t1);
        assert_eq!(d.failures(), 1, "{text}: Rust failures");
        let dbg: [i16; 4] = hw.get("debug");
        assert_eq!(dbg[2], 1, "{text}: C debug[2]");
        same(&sim, &hw, &format!("{text}: neu geladen"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        // Das nächste Paket geht hinaus
        for &strom in &streams {
            fertig(&mut hw, &sim, &mut d, strom, marke, &text);
        }
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
    }
}

/// DMA-Fehler: TEIF bei einem Strom ins Statusregister setzen, Interrupt
/// auslösen; das nächste `write` lädt diesen Strom neu und sendet wieder.
/// Nur eine Portgruppe scheitert, damit `failures()` und C `debug[2]` eins
/// zählen.
#[test]
fn dma_fehler() {
    for chip in [Chip::F405, Chip::F411] {
        for bidir in [false, true] {
            let (mut hw, sim, s, streams) = teile(chip, 7, bidir);
            let (mut d, marke) = prepare(&mut hw, &sim, &s, bidir);
            hw.set("debugMode", DEBUG_DSHOT_TELEMETRY_COUNTS);
            let text = format!("{chip:?} DMA-Fehler bidir={bidir}");
            let packets = [packet(100, false, bidir); MAX_MOTORS];
            let values = [100.0f32; 8];
            let strom = streams.first().copied().expect("Strom");
            let t0 = 1000u32;
            hw.set("bf_time", t0);
            hw.motor_write(&values);
            assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
            d.write(&packets, t0);
            same(&sim, &hw, &format!("{text}: gesendet"));
            sim.check();
            // TEIF nur bei einem Strom setzen und den Interrupt auslösen
            let status = strom.status();
            let teif = 0x8u32 << strom.shift();
            let alt = sim.0.borrow().read(status);
            sim.0.borrow_mut().poke(status, alt | teif);
            let alt = hw.regs.read(status);
            hw.regs.poke(status, alt | teif);
            d.on_interrupt(strom);
            hw.irq(strom.controller, strom.stream);
            same(&sim, &hw, &format!("{text}: nach TEIF"));
            sim.check();
            // Nächstes Paket innerhalb der Stall-Zeit: nur der Fehler zählt
            let t1 = t0 + 30;
            hw.set("bf_time", t1);
            hw.motor_write(&values);
            assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
            d.write(&packets, t1);
            assert_eq!(d.failures(), 1, "{text}: Rust failures");
            let dbg: [i16; 4] = hw.get("debug");
            assert_eq!(dbg[2], 1, "{text}: C debug[2]");
            same(&sim, &hw, &format!("{text}: neu geladen"));
            sim.check();
            assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
            // Das Paket geht hinaus
            for &s2 in &streams {
                fertig(&mut hw, &sim, &mut d, s2, marke, &text);
            }
            same(&sim, &hw, &format!("{text}: fertig"));
            sim.check();
        }
    }
}

/// TEIF während des laufend Empfangs: `bbDMAServiceFlags` lässt
/// `telemetryPending` bewusst stehen (dshot_bitbang_impl.h), der Empfang läuft
/// also bis zur Wartezeit in `ready` weiter und wird dort abgebrochen. Das
/// nächste `write` zählt genau einen Fehler (abgebrochen und neu zu laden
/// zählen zusammen einmal) und lädt den Strom neu.
#[test]
fn teif_waehrend_empfang() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, s, streams) = teile(chip, 7, true);
        let (mut d, marke) = prepare(&mut hw, &sim, &s, true);
        hw.set("debugMode", DEBUG_DSHOT_TELEMETRY_COUNTS);
        let text = format!("{chip:?} TEIF während Empfang");
        let packets = [packet(100, false, true); MAX_MOTORS];
        let values = [100.0f32; 8];
        let stoerung = streams.first().copied().expect("erster Strom");
        let antwortet = streams.get(1).copied().expect("zweiter Strom");
        // Runde 0: senden, beide Ausgaben abschliessen, beide Ports auf Empfang.
        // Nur der zweite Strom bekommt eine Antwort, der erste Empfang läuft weiter.
        let t0 = 1000u32;
        hw.set("bf_time", t0);
        hw.motor_write(&values);
        assert!(d.ready(0), "{text}: keine Wartezeit erwartet");
        d.write(&packets, t0);
        for &strom in &streams {
            fertig(&mut hw, &sim, &mut d, strom, marke, &text);
        }
        empfange(
            &mut hw,
            &sim,
            &mut d,
            antwortet,
            marke,
            &meldewerte(&s, antwortet, 0x123),
            &text,
        );
        same(&sim, &hw, &format!("{text}: Empfang läuft"));
        sim.check();
        // TEIF beim laufend Empfang des ersten Stroms
        let status = stoerung.status();
        let teif = 0x8u32 << stoerung.shift();
        let alt = sim.0.borrow().read(status);
        sim.0.borrow_mut().poke(status, alt | teif);
        let alt = hw.regs.read(status);
        hw.regs.poke(status, alt | teif);
        d.on_interrupt(stoerung);
        hw.irq(stoerung.controller, stoerung.stream);
        same(&sim, &hw, &format!("{text}: nach TEIF"));
        sim.check();
        // Runde 1: der gestörte Empfang läuft bis zur Wartezeit weiter
        let t1 = t0 + 500;
        hw.set("bf_time", t1);
        hw.motor_write(&values);
        let mut waited = 0u32;
        while !d.ready(waited) {
            waited += 1;
            assert!(waited < 1000, "{text}: ready kommt nicht zur Ruhe");
        }
        // DShot600: (140 * 1000000 / 2250000) * 5 / 4 = 77 µs Wartezeit
        assert_eq!(waited, 78, "{text}: Wartezeit");
        assert!(d.reply(0).is_none(), "{text}: reply nach Abbruch");
        d.write(&packets, t1);
        assert_eq!(d.failures(), 1, "{text}: Rust failures");
        let dbg: [i16; 4] = hw.get("debug");
        assert_eq!(dbg[2], 1, "{text}: C debug[2]");
        same(&sim, &hw, &format!("{text}: neu geladen"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        // Das nächste Paket geht hinaus
        for &strom in &streams {
            fertig(&mut hw, &sim, &mut d, strom, marke, &text);
        }
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
    }
}

/// `new` lehnt unpassende Aufbauten ab
#[test]
fn new_lehrt_ab() {
    for chip in [Chip::F405, Chip::F411] {
        // Proshot
        {
            let (_hw, sim, s, _) = teile(chip, 8, false);
            let buffers: &'static mut Buffers = Box::leak(Box::default());
            assert!(
                DshotPort::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Proshot"
            );
        }
        // Falsche Betriebsart
        {
            let cfg = config(&pins(chip), |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotBitbang = 1;
                m.dev_useBurstDshot = 0;
            });
            let hw = c_side(chip, &cfg);
            let sim = Sim::like(chip, &hw);
            let s = setup(chip, &hw, Mode::Channels, Protocol::Dshot600, false);
            let buffers: &'static mut Buffers = Box::leak(Box::default());
            assert!(
                DshotPort::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Channels"
            );
        }
        // Motor an einem Port ohne Taktgeber
        {
            let (_hw, sim, mut s, _) = teile(chip, 7, false);
            if let Some(slot) = s.pacers.get_mut(0) {
                *slot = None;
            }
            let buffers: &'static mut Buffers = Box::leak(Box::default());
            assert!(
                DshotPort::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Port ohne Taktgeber"
            );
        }
    }
}
