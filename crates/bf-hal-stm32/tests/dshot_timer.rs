// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/pwm_output_dshot.c und
// src/platform/common/stm32/pwm_output_dshot_shared.c
//! T-1684: DShot über Timer gegen das C-Original. Register und übertragene Wörter
//! müssen nach jedem Schritt gleich sein, F405 und F411.
mod common;
use bf_drivers::dshot::packet;
use bf_drivers::dshot_edges::DSHOT_TELEMETRY_INVALID;
use bf_hal_stm32::dshot_timer::{Buffers, DshotTimer};
use bf_hal_stm32::motor::{timer_base, Mode, Protocol, Setup, Stream, MAX_MOTORS};
use common::*;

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

/// Puffer und Marke in einem geleakten Kasten. `Sim::complete` und `Sim::receive`
/// setzen die volle Pufferadresse aus `high(marke)` und M0AR zusammen; die Marke
/// muss deshalb im selben Speicherblock wie die Puffer liegen und darf keine
/// beliebige Heap-Referenz sein, die in einem anderen 4-GiB-Bereich landet.
struct Puffer {
    buffers: Buffers,
    marke: u8,
}

/// Zähler wie `dshotTelemetryState` auf der C-Seite
#[derive(Default)]
struct Zaehler {
    roh: [u32; MAX_MOTORS],
    gelesen: u32,
    ungueltig: u32,
}

impl Zaehler {
    /// Übernimmt die Antworten eines `replies`-Aufrufs
    fn nehmen(&mut self, out: &[Option<u32>; MAX_MOTORS]) {
        for (i, antwort) in out.iter().enumerate().take(4) {
            if let Some(v) = antwort {
                self.gelesen += 1;
                if *v == DSHOT_TELEMETRY_INVALID {
                    self.ungueltig += 1;
                } else {
                    self.roh[i] = *v;
                }
            }
        }
    }

    /// Vergleicht mit `hw.telemetry`
    fn prüfen(&self, hw: &Hw, text: &str) {
        for m in 0..4u8 {
            let [roh, gelesen, ungueltig] = hw.telemetry(m);
            assert_eq!(roh, self.roh[m as usize], "{text}: Rohwert Motor {m}");
            assert_eq!(gelesen, self.gelesen, "{text}: gelesene Pakete");
            assert_eq!(ungueltig, self.ungueltig, "{text}: ungültige Pakete");
        }
    }
}

/// Konfiguration, C-Seite und Registermodell vor `motor_init`, dazu die Aufteilung
/// und ein geleakter Kasten mit Puffern und Marke (siehe `Puffer`).
fn teile(
    chip: Chip,
    protocol: u8,
    mode: Mode,
    bidir: bool,
    inversion: bool,
) -> (Hw, Sim, Setup, Vec<Stream>, &'static mut Puffer) {
    let cfg = config(&pins(chip), |m| {
        m.dev_motorProtocol = protocol;
        m.dev_useBurstDshot = (mode == Mode::Burst).into();
        m.dev_useDshotTelemetry = bidir.into();
        m.dev_useDshotBitbang = (mode == Mode::Port).into();
        m.dev_motorInversion = inversion.into();
    });
    let hw = c_side(chip, &cfg);
    let sim = Sim::like(chip, &hw);
    let mut s = setup(
        chip,
        &hw,
        mode,
        Protocol::from_config(protocol).expect("Protokoll"),
        bidir,
    );
    if inversion {
        // C kehrt die Inversion in `dshotPwmDevInit` um
        for l in s.lines.iter_mut().flatten() {
            l.inverted = !l.inverted;
        }
    }
    let streams = streams(&s);
    let geleakt: &'static mut Puffer = Box::leak(Box::new(Puffer {
        buffers: Buffers::default(),
        marke: 0,
    }));
    (hw, sim, s, streams, geleakt)
}

/// Wie `teile`, aber mit eingerichtetem C-Treiber
fn prepare(
    chip: Chip,
    protocol: u8,
    mode: Mode,
    bidir: bool,
    inversion: bool,
) -> (Hw, Sim, Setup, Vec<Stream>, &'static mut Puffer) {
    let (mut hw, sim, s, streams, geleakt) = teile(chip, protocol, mode, bidir, inversion);
    hw.motor_init(4);
    hw.motor_post_init();
    hw.motor_enable();
    (hw, sim, s, streams, geleakt)
}

/// 30 Runden im Abstand von 500 µs mit zufälligen Werten gegen das C-Original
fn laeuft(chip: Chip, protocol: u8, mode: Mode, bidir: bool, inversion: bool) {
    let (mut hw, sim, s, streams, geleakt) = prepare(chip, protocol, mode, bidir, inversion);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    let mut d = DshotTimer::new(&sim, &s, buffers).expect("Treiber");
    let text = format!("{chip:?} P{protocol} {mode:?} bidir={bidir} inv={inversion}");
    same(&sim, &hw, &format!("{text}: Einrichtung"));
    sim.check();
    sim.clocks_on(&s);
    let mut rng = Rng(0x9E37_79B9 ^ u32::from(protocol) ^ u32::from(chip == Chip::F411));
    let mut out = [None; MAX_MOTORS];
    let mut z = Zaehler::default();
    for runde in 0..30u32 {
        let t = 1000 + runde * 500;
        let text = format!("{text} Runde {runde}");
        let mut values = [0.0f32; 8];
        let mut packets = [0u16; MAX_MOTORS];
        for (i, slot) in values.iter_mut().enumerate().take(4) {
            let v = rng.bereich(48, 2048) as u16;
            *slot = f32::from(v);
            let req = bidir && rng.next() & 1 == 1;
            packets[i] = packet(v, req, bidir);
            if req {
                hw.request_telemetry(i as u8);
            }
        }
        hw.set("bf_time", t);
        hw.motor_write(&values);
        assert!(d.replies(t, &mut out), "{text}: replies");
        z.nehmen(&out);
        assert!(d.write(&packets, t), "{text}: write");
        same(&sim, &hw, &format!("{text}: gesendet"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        // Ströme fertig laufen lassen, danach der Interrupt auf beiden Seiten
        for &strom in &streams {
            let c = hw.finish(strom.controller, strom.stream);
            let r = sim.complete(strom, marke);
            d.on_interrupt(strom, t);
            match (c, r) {
                (Some(c), Some(r)) => {
                    assert_eq!(c.to, r.to, "{text}: Ziel von {strom:?}");
                    assert_eq!(c.words, r.words, "{text}: Wörter von {strom:?}");
                }
                (None, None) => {}
                (c, r) => panic!("{text}: Strom {strom:?} nur auf einer Seite: C={c:?} Rust={r:?}"),
            }
        }
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
        assert!(hw.regs.faults().is_empty(), "{text}: C-Fehler am DMA");
        if !bidir {
            for m in 0..4u8 {
                assert_eq!(hw.telemetry(m), [0, 0, 0], "{text}: keine Telemetrie");
            }
            continue;
        }
        // Antworten des Reglers einspeisen: gültig, verfälscht oder keine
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
                hw.receive(strom.controller, strom.stream, &e).is_some(),
                "{text}: Empfang C Motor {i}"
            );
            assert!(
                sim.receive(strom, marke, &e).is_some(),
                "{text}: Empfang Rust Motor {i}"
            );
        }
        same(&sim, &hw, &format!("{text}: empfangen"));
        sim.check();
        z.prüfen(&hw, &text);
    }
    // Letzte Antworten noch auswerten
    if bidir {
        let t = 1000 + 30 * 500;
        let text = format!("{text} Abschluss");
        hw.set("bf_time", t);
        hw.motor_write(&[0.0; 8]);
        assert!(d.replies(t, &mut out), "{text}: replies");
        z.nehmen(&out);
        z.prüfen(&hw, &text);
    }
}

#[test]
fn matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in 5..=8u8 {
            // C setzt `useBurstDshot` nur für DShot150/300/600, nicht für Proshot
            let mut faelle = vec![(Mode::Channels, false)];
            if protocol != 8 {
                faelle.push((Mode::Burst, false));
                faelle.push((Mode::Channels, true));
            }
            for (mode, bidir) in faelle {
                laeuft(chip, protocol, mode, bidir, false);
            }
        }
        // Einmal mit invertierten Motorleitungen
        laeuft(chip, 7, Mode::Channels, false, true);
    }
}

/// F-120: DShot150 mit Telemetrie, Totzeit 35 + 106 = 141 µs
#[test]
fn totzeit_f120() {
    let (_hw, sim, s, streams, geleakt) = teile(Chip::F405, 5, Mode::Channels, true, false);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    let mut d = DshotTimer::new(&sim, &s, buffers).expect("Treiber");
    let mut out = [None; MAX_MOTORS];
    let packets = [packet(100, true, true); MAX_MOTORS];
    let t0 = 1000u32;
    assert!(d.replies(t0, &mut out));
    assert!(d.write(&packets, t0));
    for &strom in &streams {
        assert!(sim.complete(strom, marke).is_some());
        d.on_interrupt(strom, t0);
    }
    sim.check();
    // 125 µs nach dem Umschalten auf Empfang läuft die Totzeit noch
    let _ = sim.0.borrow_mut().log();
    assert!(!d.replies(t0 + 125, &mut out), "replies muss warten");
    assert!(!d.write(&packets, t0 + 125), "write muss warten");
    assert!(
        sim.0.borrow_mut().log().is_empty(),
        "Register wurden verändert"
    );
    sim.check();
    // 250 µs nach dem Umschalten sendet der nächste Aufruf wieder
    assert!(d.replies(t0 + 250, &mut out));
    assert!(d.write(&packets, t0 + 250));
    sim.check();
    for &strom in &streams {
        assert!(
            sim.complete(strom, marke).is_some(),
            "Strom {strom:?} läuft"
        );
    }
}

/// Alle Motoren eines Timers senden gleichzeitig: je Timer genau ein Zugriff auf DIER
#[test]
fn gleichzeitig() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Burst] {
            let (_hw, sim, s, _, geleakt) = teile(chip, 7, mode, false, false);
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            let mut d = DshotTimer::new(&sim, &s, buffers).expect("Treiber");
            let mut out = [None; MAX_MOTORS];
            let packets = [packet(100, false, false); MAX_MOTORS];
            assert!(d.replies(1000, &mut out));
            let _ = sim.0.borrow_mut().log();
            assert!(d.write(&packets, 1000));
            let log = sim.0.borrow_mut().log();
            let mut used = [false; 15];
            for line in s.lines.iter().flatten() {
                used[usize::from(line.tim)] = true;
            }
            for (tim, used) in used.iter().enumerate() {
                if !used {
                    continue;
                }
                let addr = timer_base(tim as u8) + bf_hal_stm32::timer::DIER;
                // UDE und CC1 bis CC4 sind die Bits 8 bis 12
                let n = log
                    .iter()
                    .filter(|w| w.addr == addr && w.value & 0x1F00 != 0)
                    .count();
                assert_eq!(n, 1, "{chip:?} {mode:?} TIM{tim}: {log:?}");
            }
        }
    }
}

/// `new` lehnt unpassende Aufbauten ab
#[test]
fn new_lehrt_ab() {
    for chip in [Chip::F405, Chip::F411] {
        // Burst zusammen mit Telemetrie
        {
            let (_hw, sim, s, _, geleakt) = teile(chip, 7, Mode::Burst, true, false);
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            assert!(
                DshotTimer::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Burst mit Telemetrie"
            );
        }
        // Bitbang ist nicht dieser Treiber
        {
            let (_hw, sim, s, _, geleakt) = teile(chip, 7, Mode::Port, false, false);
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            assert!(
                DshotTimer::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Port"
            );
        }
        // Fehlender Strom des Kanals
        {
            let (_hw, sim, mut s, _, geleakt) = teile(chip, 7, Mode::Channels, false, false);
            if let Some(l) = s.lines[0].as_mut() {
                l.stream = None;
            }
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            assert!(
                DshotTimer::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Kanalstrom fehlt"
            );
        }
        // Fehlender Strom des Überlaufereignisses
        {
            let (_hw, sim, mut s, _, geleakt) = teile(chip, 7, Mode::Burst, false, false);
            if let Some(l) = s.lines[0].as_mut() {
                l.update = None;
            }
            let buffers: &'static mut Buffers = &mut geleakt.buffers;
            assert!(
                DshotTimer::new(&sim, &s, buffers).is_none(),
                "{chip:?}: Burststrom fehlt"
            );
        }
    }
}

/// Ecke beim Start: `replies` innerhalb der Totzeit, bevor je ein Kanal auf Empfang
/// geschaltet wurde (Stempel 0). C kommt in `pwmTelemetryDecode` dort mit `false`
/// zurück, weil `inputStampUs == 0` als Zeitpunkt 0 gilt — die Dekodierung schreibt
/// nichts, CCR bleibt 0xFFFF. Rust wartet nach T-1684 erst nach einem wirklichen
/// Umschalten auf Empfang und richtet die Kanäle schon um (CCR 0). Beweis der
/// Abweichung, Bewertung in spec/evidence/review/T-1684.md. Dasselbe Bild ergibt
/// sich nach Überlauf der Uhr, solange der Stempel 0 ist.
#[test]
fn start_ecke_vor_erstem_empfang() {
    let (mut hw, sim, s, streams, geleakt) = prepare(Chip::F405, 5, Mode::Channels, true, false);
    let marke: &'static u8 = &geleakt.marke;
    let buffers: &'static mut Buffers = &mut geleakt.buffers;
    let mut d = DshotTimer::new(&sim, &s, buffers).expect("Treiber");
    let mut out = [None; MAX_MOTORS];
    let packets = [packet(100, false, true); MAX_MOTORS];
    // 100 µs nach dem Start, innerhalb der Totzeit von 141 µs (DShot150)
    let t = 100u32;
    hw.set("bf_time", t);
    hw.motor_write(&[100.0; 8]);
    assert!(
        d.replies(t, &mut out),
        "ohne laufenden Empfang wird nicht gewartet"
    );
    assert!(d.write(&packets, t));
    let line = s.lines[0].expect("Leitung");
    let ccr = bf_hal_stm32::timer::ccr(line.tim, line.channel);
    assert_eq!(
        hw.regs.read(ccr),
        0xFFFF,
        "C: Die Dekodierung tat nichts, CCR bleibt 0xFFFF"
    );
    assert_eq!(
        sim.0.borrow().read(ccr),
        0,
        "Rust: replies richtete den Kanal bereits um"
    );
    // Das Senden selbst läuft auf beiden Seiten gleich
    for &strom in &streams {
        let c = hw.finish(strom.controller, strom.stream);
        let r = sim.complete(strom, marke);
        d.on_interrupt(strom, t);
        match (c, r) {
            (Some(c), Some(r)) => assert_eq!(c.words, r.words, "Wörter von {strom:?}"),
            (None, None) => {}
            (c, r) => panic!("Strom {strom:?} nur auf einer Seite: C={c:?} Rust={r:?}"),
        }
    }
    sim.check();
    assert!(hw.regs.faults().is_empty(), "C-Fehler am DMA");
}
