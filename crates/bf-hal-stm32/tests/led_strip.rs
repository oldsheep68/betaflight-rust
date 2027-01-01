// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/light_ws2811strip_stdperiph.c und
// src/platform/common/stm32/ledstrip_ws2811_stm32.c
//! T-1688: LED-Streifen über Timer und DMA gegen das C-Original. Register und übertragene
//! Wörter müssen nach jedem Schritt gleich sein, F405 und F411, drei Farbreihenfolgen.
mod common;
use bf_hal_stm32::led_strip::{Format, LedStrip, WORDS};
use bf_hal_stm32::motor::{Line, Stream};
use bf_hal_stm32::timer::FLAGS;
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

    fn farbe(&mut self) -> [u8; 3] {
        [self.next() as u8, self.next() as u8, self.next() as u8]
    }
}

/// Puffer und Marke aus ein und derselben Allocation. `Regs::complete` setzt die
/// Pufferadresse aus den oberen 32 Bit der Marke und M0AR zusammen; lägen beide in
/// verschiedenen Speicherbereichen (etwa brk-Heap und Thread-Arena), entstünde ein
/// wilder Zeiger.
fn puffer_und_marke() -> (&'static mut [u32; WORDS], &'static u32) {
    let raw: &'static mut [u32; WORDS + 1] = Box::leak(Box::new([0u32; WORDS + 1]));
    let (kopf, rest) = raw.split_at_mut(1);
    let marke: &'static u32 = &kopf[0];
    let buffer: &'static mut [u32; WORDS] = rest.try_into().expect("Wortzahl");
    (buffer, marke)
}

/// C-Seite und Registermodell für PA9; der C-Treiber ist schon eingerichtet.
/// Beide entstehen vor `led_init`, wie die übrigen Tests es vor `motor_init` tun.
fn vorbereiten(chip: Chip, format: u8) -> (Hw, Sim, Line, Stream) {
    let cfg = config(&[(0x19, 1, 1)], |_| {});
    let mut hw = c_side(chip, &cfg);
    let sim = Sim::like(chip, &hw);
    let l = line(&hw, 0x19);
    let strom = l.stream.expect("Strom");
    assert!(
        hw.led_init(0x19, format),
        "{chip:?} Format {format}: C led_init"
    );
    (hw, sim, l, strom)
}

/// Eine Runde: auf beiden Seiten starten, den Strom fertig laufen lassen und den
/// Interrupt auslösen. Gibt die übertragenen Wörter beider Seiten zurück.
fn runde(
    hw: &mut Hw,
    sim: &Sim,
    strip: &mut LedStrip<&Sim>,
    strom: Stream,
    marke: &'static u32,
    text: &str,
) -> (Vec<u32>, Vec<u32>) {
    hw.led_start();
    assert!(strip.start(), "{text}: start");
    same(sim, hw, &format!("{text}: gestartet"));
    sim.check();
    let c = hw.finish(strom.controller, strom.stream);
    let r = sim.complete(strom, marke);
    strip.on_interrupt();
    // C löscht im Interrupt nur TCIF, Rust alle Merker: auf der C-Seite nachziehen
    hw.regs.write(strom.status() + 8, FLAGS << strom.shift());
    let (c, r) = match (c, r) {
        (Some(c), Some(r)) => (c, r),
        (c, r) => panic!("{text}: Strom läuft nur auf einer Seite: C={c:?} Rust={r:?}"),
    };
    assert_eq!(c.to, r.to, "{text}: Ziel des Stroms");
    assert_eq!(
        c.words.len(),
        hw.led_size() as usize,
        "{text}: Länge gegen WS2811_DMA_BUFFER_SIZE"
    );
    assert_eq!(c.words, r.words, "{text}: übertragene Wörter");
    same(sim, hw, &format!("{text}: fertig"));
    sim.check();
    (c.words, r.words)
}

#[test]
fn matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for (fu, format) in [(0u8, Format::Grb), (1, Format::Rgb), (2, Format::Grbw)] {
            let (mut hw, sim, l, strom) = vorbereiten(chip, fu);
            let (buffer, marke) = puffer_und_marke();
            let mut strip = LedStrip::new(&sim, &l, format, buffer).expect("Treiber");
            let text = format!("{chip:?} {format:?}");
            same(&sim, &hw, &format!("{text}: Einrichtung"));
            sim.check();
            // Frisch ohne `set`: nur Nullbits, am Ende 42 Wörter 0
            let (c, r) = runde(
                &mut hw,
                &sim,
                &mut strip,
                strom,
                marke,
                &format!("{text}: frisch"),
            );
            assert_eq!(c, r, "{text}: frisch gleich");
            assert!(
                r[..32 * 32].iter().all(|&w| w == r[0]),
                "{text}: frisch sendet nur Nullbits"
            );
            assert!(
                r[32 * 32..].iter().all(|&w| w == 0),
                "{text}: frisch endet mit 42 Wörtern 0"
            );
            let mut rng = Rng(0x9E37_79B9 ^ u32::from(chip == Chip::F411) ^ u32::from(fu));
            for nr in 0..20 {
                let text = format!("{text} Runde {nr}");
                for i in 0..32usize {
                    let rgb = rng.farbe();
                    hw.led_color(i as u32, rgb);
                    strip.set(i, rgb);
                }
                // Ab 32 ohne Wirkung; C bekommt den Platz nie, der Vergleich der
                // übertragenen Wörter prüft deshalb mit, dass Rust ihn auch auslässt.
                strip.set(32, rng.farbe());
                same(&sim, &hw, &format!("{text}: Farben"));
                sim.check();
                runde(&mut hw, &sim, &mut strip, strom, marke, &text);
            }
        }
    }
}

/// `start` während der Übertragung: `false` und kein Registerzugriff; nach dem
/// Interrupt geht es wieder.
#[test]
fn start_waehrend_lauf() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, l, strom) = vorbereiten(chip, 0);
        let (buffer, marke) = puffer_und_marke();
        let mut strip = LedStrip::new(&sim, &l, Format::Grb, buffer).expect("Treiber");
        let text = format!("{chip:?}");
        hw.led_start();
        assert!(strip.start(), "{text}: erster Start");
        let _ = sim.0.borrow_mut().log();
        assert!(!strip.start(), "{text}: Start während der Übertragung");
        assert!(
            sim.0.borrow_mut().log().is_empty(),
            "{text}: Registerzugriff während der Übertragung"
        );
        sim.check();
        let c = hw.finish(strom.controller, strom.stream);
        let r = sim.complete(strom, marke);
        strip.on_interrupt();
        hw.regs.write(strom.status() + 8, FLAGS << strom.shift());
        assert_eq!(
            c.map(|t| t.words),
            r.map(|t| t.words),
            "{text}: Wörter nach dem Interrupt"
        );
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
        hw.led_start();
        assert!(strip.start(), "{text}: Start nach dem Interrupt");
        same(&sim, &hw, &format!("{text}: erneut gestartet"));
        sim.check();
    }
}

/// `set` ab Platz 32 ändert nichts, auch nicht in der Pause bei 32 Bit je LED.
#[test]
fn set_ab_32_ohne_wirkung() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, l, strom) = vorbereiten(chip, 2);
        let (buffer, marke) = puffer_und_marke();
        let mut strip = LedStrip::new(&sim, &l, Format::Grbw, buffer).expect("Treiber");
        let text = format!("{chip:?}");
        strip.set(32, [0xFF, 0xFF, 0xFF]);
        strip.set(100, [0xFF, 0xFF, 0xFF]);
        let (_, r) = runde(
            &mut hw,
            &sim,
            &mut strip,
            strom,
            marke,
            &format!("{text}: set(32)"),
        );
        assert!(
            r[..32 * 32].iter().all(|&w| w == r[0]),
            "{text}: set ab 32 verändert die Daten"
        );
        assert!(
            r[32 * 32..].iter().all(|&w| w == 0),
            "{text}: set ab 32 verändert die Pause"
        );
    }
}

/// `new` ohne Strom am Pin: `None`, ohne dass Register angefasst werden.
#[test]
fn new_ohne_strom() {
    for chip in [Chip::F405, Chip::F411] {
        let cfg = config(&[(0x19, 1, 1)], |_| {});
        let hw = c_side(chip, &cfg);
        let sim = Sim::like(chip, &hw);
        let mut l = line(&hw, 0x19);
        l.stream = None;
        let (buffer, _) = puffer_und_marke();
        let _ = sim.0.borrow_mut().log();
        assert!(
            LedStrip::new(&sim, &l, Format::Grb, buffer).is_none(),
            "{chip:?}: new ohne Strom muss None liefern"
        );
        assert!(
            sim.0.borrow_mut().log().is_empty(),
            "{chip:?}: new ohne Strom fasst Register an"
        );
    }
}

/// Interrupt ohne Fertig-Merker: C prüft `DMA_GET_FLAG_STATUS` und tut dann nichts
/// (light_ws2811strip_stdperiph.c:57), Rust muss ebenso nichts tun. Ein zweiter
/// Interrupt nach dem Aufräumen ändert ebenfalls nichts.
#[test]
fn interrupt_ohne_fertigmerker() {
    for chip in [Chip::F405, Chip::F411] {
        let (mut hw, sim, l, strom) = vorbereiten(chip, 0);
        let (buffer, marke) = puffer_und_marke();
        let mut strip = LedStrip::new(&sim, &l, Format::Grb, buffer).expect("Treiber");
        let text = format!("{chip:?}");
        hw.led_start();
        assert!(strip.start(), "{text}: Start");
        same(&sim, &hw, &format!("{text}: gestartet"));
        // Der Strom läuft noch, kein Merker steht: beide Interrupt-Handler tun nichts.
        let _ = sim.0.borrow_mut().log();
        hw.irq(strom.controller, strom.stream);
        strip.on_interrupt();
        assert!(
            sim.0.borrow_mut().log().is_empty(),
            "{text}: Interrupt ohne Merker schreibt Register"
        );
        same(&sim, &hw, &format!("{text}: Interrupt ohne Merker"));
        sim.check();
        assert!(!strip.start(), "{text}: Übertragung läuft noch");
        // Jetzt läuft der Strom fertig, der Interrupt räumt auf.
        let c = hw.finish(strom.controller, strom.stream);
        let r = sim.complete(strom, marke);
        strip.on_interrupt();
        hw.regs.write(strom.status() + 8, FLAGS << strom.shift());
        assert_eq!(
            c.map(|t| t.words),
            r.map(|t| t.words),
            "{text}: Wörter nach dem Interrupt"
        );
        same(&sim, &hw, &format!("{text}: fertig"));
        sim.check();
        // Ein weiterer Interrupt ohne Merker ändert nichts mehr.
        let _ = sim.0.borrow_mut().log();
        hw.irq(strom.controller, strom.stream);
        strip.on_interrupt();
        assert!(
            sim.0.borrow_mut().log().is_empty(),
            "{text}: zweiter Interrupt schreibt Register"
        );
        same(&sim, &hw, &format!("{text}: zweiter Interrupt"));
        sim.check();
        hw.led_start();
        assert!(strip.start(), "{text}: Start nach dem Interrupt");
        same(&sim, &hw, &format!("{text}: erneut gestartet"));
        sim.check();
    }
}

/// `set` während der laufenden Übertragung: C schreibt nur den Puffer
/// (`ws2811LedStripUpdateTransferBuffer`), Rust ebenso. Die bei Abschluss
/// übertragenen Wörter müssen auf beiden Seiten gleich sein.
#[test]
fn set_waehrend_lauf() {
    for chip in [Chip::F405, Chip::F411] {
        for (fu, format) in [(0u8, Format::Grb), (1, Format::Rgb), (2, Format::Grbw)] {
            let (mut hw, sim, l, strom) = vorbereiten(chip, fu);
            let (buffer, marke) = puffer_und_marke();
            let mut strip = LedStrip::new(&sim, &l, format, buffer).expect("Treiber");
            let text = format!("{chip:?} {format:?}");
            let mut rng = Rng(0xC0FF_EE00 ^ u32::from(chip == Chip::F411) ^ u32::from(fu));
            for i in 0..32usize {
                let rgb = rng.farbe();
                hw.led_color(i as u32, rgb);
                strip.set(i, rgb);
            }
            hw.led_start();
            assert!(strip.start(), "{text}: Start");
            same(&sim, &hw, &format!("{text}: gestartet"));
            // Während der Übertragung umfärben, wie es C erlaubt.
            let _ = sim.0.borrow_mut().log();
            for i in 0..32usize {
                let rgb = rng.farbe();
                hw.led_color(i as u32, rgb);
                strip.set(i, rgb);
            }
            assert!(
                sim.0.borrow_mut().log().is_empty(),
                "{text}: set während der Übertragung schreibt Register"
            );
            same(
                &sim,
                &hw,
                &format!("{text}: während der Übertragung umgefärbt"),
            );
            sim.check();
            let c = hw.finish(strom.controller, strom.stream);
            let r = sim.complete(strom, marke);
            strip.on_interrupt();
            hw.regs.write(strom.status() + 8, FLAGS << strom.shift());
            let (c, r) = match (c, r) {
                (Some(c), Some(r)) => (c, r),
                (c, r) => panic!("{text}: Strom läuft nur auf einer Seite: C={c:?} Rust={r:?}"),
            };
            assert_eq!(
                c.words, r.words,
                "{text}: Wörter nach Umfärben während der Übertragung"
            );
            same(&sim, &hw, &format!("{text}: fertig"));
            sim.check();
        }
    }
}
