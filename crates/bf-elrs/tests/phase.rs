// SPDX-License-Identifier: GPL-3.0-or-later
//! Timer und Takt des Senders gegen das C-Original: jeder Überlauf des Timers in
//! simulierten Funkstrecken, dazu die einzelnen Methoden von `Timer` und `Phase`.
mod common;
use common::*;

/// Ein Schritt der Funkstrecke: erst in C, bei `Step::Timer` derselbe in Rust.
/// Vergleicht Flanke, Befehle und den ganzen Zustand. Liefert, ob es ein Timer-Überlauf war.
fn step(w: &mut World) -> bool {
    let step = w.next();
    let tock_next = w.c.state().tock_next;
    let mut r = w.rust();
    let out = w.apply(step);
    if step != Step::Timer {
        return false;
    }
    let edge = r.on_timer();
    assert!(
        (edge == Edge::Tock) == (tock_next == 1),
        "Flanke: Rust {edge:?}, C tock_next {tock_next}"
    );
    assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
    same(&r, &w.c, "Timer");
    true
}

#[test]
fn timer_matches_c() {
    for v4 in [false, true] {
        for rate in 0..6u8 {
            for seed in 1..=3u32 {
                let mut w = World::new(v4, rate, seed);
                let mut overflows = 0;
                for _ in 0..20_000 {
                    overflows += u32::from(step(&mut w));
                }
                assert!(
                    overflows > 0,
                    "kein Timer-Überlauf bei v4={v4} rate={rate} seed={seed}"
                );
            }
        }
    }
}

#[test]
fn timer_matches_c_with_jitter() {
    // Wie timer_matches_c, mit starker Schwankung der Paketzeit. Das Telemetrie-Verhältnis
    // steht auf 4 (1:16) statt auf der Voreinstellung 5 (1:8): Bei 1:8 pausiert der Sender
    // genau in den Runden, in denen das C-Original die Frequenzkorrektur ansetzen würde
    // (nonceRX % 8 == 0); dann fehlt das Paket und damit das EPR-Ereignis, der Rumpf von
    // updatePhaseLock läuft nicht, und offset_ticks kommt strukturell nie vom Fleck
    // (auch nicht in 200000 Schritten). Mit 1:16 ist die Korrektur erreichbar.
    let mut locked_with_offset = 0;
    for v4 in [false, true] {
        for rate in 0..6u8 {
            for seed in 1..=3u32 {
                let mut w = World::new(v4, rate, seed);
                w.jitter = 400;
                w.tx.ratio = 4;
                for _ in 0..20_000 {
                    step(&mut w);
                    let s = w.c.state();
                    if s.timer_state == 2 && s.offset_ticks != 0 {
                        locked_with_offset += 1;
                    }
                }
            }
        }
    }
    assert!(
        locked_with_offset > 0,
        "nie timer_state 2 mit offset_ticks ungleich 0"
    );
}

#[test]
fn interval_start_stop_shift() {
    let mut t = Timer::STOPPED;
    assert!(!t.running);
    assert_eq!(t.set_interval(6666), 3332);
    assert_eq!(t.interval_us, 6666);
    assert_eq!(t.start(), 3333);
    assert!(t.running);
    assert_eq!(t.next, Edge::Tock);
    t.shift(5000);
    assert_eq!(t.shift_us, 3333);
    t.shift(-5000);
    assert_eq!(t.shift_us, -3333);
    t.stop();
    assert!(!t.running);
}

#[test]
fn advance_takes_shift_only_at_tock() {
    let mut t = Timer::STOPPED;
    t.set_interval(6666);
    t.start();
    t.shift(100);
    // Erste Flanke ist Tock: der Nachladewert enthält shift_us, danach ist er 0.
    assert_eq!(t.advance(), (Edge::Tock, 3333 + 100 - 1));
    assert_eq!(t.shift_us, 0);
    assert_eq!(t.next, Edge::Tick);
    // Bei Tick bleibt shift_us stehen, offset_ticks geht in den Nachladewert.
    t.shift(100);
    t.offset_ticks = 5;
    assert_eq!(t.advance(), (Edge::Tick, 3333 + 5 - 1));
    assert_eq!(t.shift_us, 100);
    assert_eq!(t.next, Edge::Tock);
    // Der nächste Tock verbraucht shift_us wieder.
    assert_eq!(t.advance(), (Edge::Tock, 3333 + 100 + 5 - 1));
    assert_eq!(t.shift_us, 0);
}

#[test]
fn reset_clears_times_and_filters() {
    let mut p = Phase::new();
    p.internal = Some(100);
    p.external = Some(200);
    p.filter.fp = 12_345;
    p.filter.beta = 9;
    p.delta_filter.fp = -678;
    p.raw_us = 11;
    p.previous_raw_us = 22;
    p.offset_us = 33;
    p.delta_us = 44;
    p.reset();
    assert_eq!(p.internal, None);
    assert_eq!(p.external, None);
    assert_eq!(p.filter.fp, 0);
    assert_eq!(p.filter.beta, 2);
    assert_eq!(p.filter.fpShift, 5);
    assert_eq!(p.delta_filter.fp, 0);
    assert_eq!(p.delta_filter.beta, 4);
    assert_eq!(p.delta_filter.fpShift, 5);
    assert_eq!(p.raw_us, 11);
    assert_eq!(p.previous_raw_us, 22);
    assert_eq!(p.offset_us, 33);
    assert_eq!(p.delta_us, 44);
}
