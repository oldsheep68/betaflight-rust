// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die bewegten Muster der LED-Kette mit den C-Originalen: Regenbogen, Lauflicht,
//! Blinken, Richtungsanzeige und drehender Ring. Je Schicht laufen 200 Folgen zu 300
//! Durchgängen mit neu gestartetem C; dazu lange Folgen für das Lauflicht und 100000
//! Schritte des Regenbogens ohne C.
mod common;

use common::led::*;

use bf_config::gen_pg::{LedStripConfig, LedStripStatusModeConfig};
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::led::layout::Layout;
use bf_io::led::motion::{Blink, Indicator, Larson, Rainbow, Ring};
use bf_io::led::{overlay, LedInput, Strip, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// Alle Grundfunktionen. C: `ledBaseFunctionId_e`
const FUNCTIONS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
/// Grundfunktionen mit vielen Ringen. C: `LED_FUNCTION_THRUST_RING` ist 6
const RING_FUNCTIONS: &[u32] = &[6, 6, 6, 6, 0, 1, 2, 3];

/// Ein Durchgang einer Schicht: beide Ketten mit `fill` gefüllt, C und Rust laufen mit
/// denselben Eingaben, danach stimmen alle 32 Farben und der neue Zeitpunkt überein.
/// Liefert den neuen Zeitpunkt und die Zahl der LED, die ihre Farbe geändert haben.
#[allow(clippy::too_many_arguments)]
fn compare_pass<L>(
    fc: &Fc,
    cfg: &Config,
    state: &mut L,
    c_name: &str,
    apply: impl Fn(&mut L, bool, &mut u32, &mut Strip, &Layout, &LedInput),
    update: bool,
    timer: u32,
    d: &FlightData,
    extra: &Extra,
    fill: &Strip,
    what: &str,
) -> (u32, usize) {
    set_c_strip(fc, fill);
    let c_timer = c_layer(fc, c_name, update, timer);
    let expected = c_strip(fc);

    let led_input = input(cfg, d, extra, None);
    let layout = Layout::new(led_input.cfg);
    let mut actual = *fill;
    let mut rust_timer = timer;
    apply(
        state,
        update,
        &mut rust_timer,
        &mut actual,
        &layout,
        &led_input,
    );

    assert_eq!(rust_timer, c_timer, "{what}: Zeitpunkt");
    let mut changed = 0;
    for (i, ((&a, &e), &f)) in actual
        .iter()
        .zip(expected.iter())
        .zip(fill.iter())
        .enumerate()
    {
        assert_eq!(a, e, "{what}: LED {i}");
        if a != f {
            changed += 1;
        }
    }
    (c_timer, changed)
}

/// 200 Folgen zu 300 Durchgängen je Schicht, C je Folge neu gestartet, damit die
/// statischen Variablen auf beiden Seiten gleich beginnen. Je Durchgang: `update` meist
/// an, zufälliger Zeitpunkt, alle 5 Durchgänge neue Eingaben, alle 100 eine neue Kette;
/// vorher beide Ketten mit Zufallsfarben füllen, danach Farben und Zeitpunkt vergleichen.
#[allow(clippy::too_many_arguments)]
fn run_layer<L>(
    c_name: &str,
    functions: &[u32],
    overlays: u32,
    new_state: impl Fn() -> L,
    apply: impl Fn(&mut L, bool, &mut u32, &mut Strip, &Layout, &LedInput),
    start: impl Fn(&mut Config, usize),
    seed: u32,
) {
    let mut rng = Rng::new(seed);
    let mut changed = 0usize;
    for seq in 0..200usize {
        let (fc, mut cfg) = boot_led(false, |cfg| start(cfg, seq));
        let mut state = new_state();
        let (mut d, mut extra) = (FlightData::default(), Extra::default());
        for pass in 0..300usize {
            if pass % 5 == 0 {
                (d, extra) = random_inputs(&mut rng);
                apply_led(&fc, &d, &extra);
            }
            if pass % 100 == 0 {
                let count = 1 + (rng.next_u32() as usize % MAX_LEDS);
                let leds = random_leds(&mut rng, count, functions, overlays);
                set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
            }
            let update = !rng.next_u32().is_multiple_of(8);
            let timer = rng.next_u32();
            let fill = random_strip(&mut rng);
            changed += compare_pass(
                &fc,
                &cfg,
                &mut state,
                c_name,
                &apply,
                update,
                timer,
                &d,
                &extra,
                &fill,
                &format!("Folge {seq}, Durchgang {pass}"),
            )
            .1;
        }
    }
    assert!(
        changed > 1000,
        "{c_name}: der Vergleich prüfte nur unveränderte LED ({changed})"
    );
}

/// Regenbogen: 200 Folgen, je Folge ein anderes Paar der Grenzwerte 0, 359, 1, 2000
/// für `ledstrip_rainbow_delta` und `ledstrip_rainbow_freq` (16 Kombinationen).
#[test]
fn rainbow_matches_c() {
    const VALUES: [u16; 4] = [0, 359, 1, 2000];
    run_layer(
        "applyRainbowLayer",
        FUNCTIONS,
        1 << overlay::RAINBOW,
        Rainbow::default,
        Rainbow::apply,
        |cfg, seq| {
            let s = cfg.get_mut::<LedStripConfig>();
            s.ledstrip_rainbow_delta = VALUES[seq % 4];
            s.ledstrip_rainbow_freq = VALUES[(seq / 4) % 4];
        },
        1316,
    );
}

/// Lauflicht: 200 Folgen mit zufälligen Ketten und dem Zusatz `LARSON_SCANNER`.
#[test]
fn larson_matches_c() {
    run_layer(
        "applyLarsonScannerLayer",
        FUNCTIONS,
        1 << overlay::LARSON_SCANNER,
        Larson::new,
        Larson::apply,
        |_, _| {},
        1317,
    );
}

/// Lauflicht über 5000 Schritte mit genau 1, 2, 5 und 32 LED, alle mit dem Zusatz;
/// `update` ist immer an, damit der Scanner viele volle Zyklen durchläuft.
#[test]
fn larson_long_runs() {
    let mut rng = Rng::new(1318);
    for count in [1usize, 2, 5, 32] {
        let (fc, mut cfg) = boot_led(false, |_| {});
        let mut leds = [0; MAX_LEDS];
        for (i, l) in leds.iter_mut().enumerate().take(count) {
            *l = led(
                (i % 16) as u32,
                (i / 16) as u32,
                0,
                0,
                0,
                1 << overlay::LARSON_SCANNER,
            );
        }
        set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
        let (d, extra) = random_inputs(&mut rng);
        apply_led(&fc, &d, &extra);
        let mut state = Larson::new();
        let mut timer = rng.next_u32();
        let mut changed = 0usize;
        for step in 0..5000usize {
            let fill = random_strip(&mut rng);
            let (new_timer, n) = compare_pass(
                &fc,
                &cfg,
                &mut state,
                "applyLarsonScannerLayer",
                Larson::apply,
                true,
                timer,
                &d,
                &extra,
                &fill,
                &format!("{count} LED, Schritt {step}"),
            );
            timer = new_timer;
            changed += n;
        }
        assert!(
            changed > 1000,
            "{count} LED: der Vergleich prüfte nur unveränderte LED ({changed})"
        );
    }
}

/// Blinken: 200 Folgen mit zufälligen Ketten und dem Zusatz `BLINK`.
#[test]
fn blink_matches_c() {
    run_layer(
        "applyLedBlinkLayer",
        FUNCTIONS,
        1 << overlay::BLINK,
        Blink::default,
        Blink::apply,
        |_, _| {},
        1319,
    );
}

/// Richtungsanzeige: 200 Folgen mit zufälligen Ketten, Lagen und Knüppeln;
/// der Empfang ist in den zufälligen Eingaben meist da, manchmal nicht.
#[test]
fn indicator_matches_c() {
    run_layer(
        "applyLedIndicatorLayer",
        FUNCTIONS,
        1 << overlay::INDICATOR,
        Indicator::default,
        Indicator::apply,
        |_, _| {},
        1320,
    );
}

/// Drehender Ring: 200 Folgen mit zufälligen Ketten, in denen etwa jede zweite LED
/// die Grundfunktion `THRUST_RING` hat; scharf und unscharf wechseln die Eingaben.
#[test]
fn ring_matches_c() {
    run_layer(
        "applyLedThrustRingLayer",
        RING_FUNCTIONS,
        0,
        Ring::default,
        Ring::apply,
        |_, _| {},
        1321,
    );
}

/// F-074: 100000 Schritte des Regenbogens ohne C bei Delta und Frequenz 2000.
/// Der Versatz läuft modulo 360*60 über, der Farbton bleibt unter 360.
#[test]
fn rainbow_hue_stays_valid() {
    let mut rng = Rng::new(1322);
    let mut cfg = test_config();
    let mut leds = [0; MAX_LEDS];
    for (i, l) in leds.iter_mut().enumerate().take(32) {
        *l = led(
            (i % 16) as u32,
            (i / 16) as u32,
            0,
            0,
            0,
            1 << overlay::RAINBOW,
        );
    }
    cfg.get_mut::<LedStripStatusModeConfig>().ledConfigs = leds;
    {
        let s = cfg.get_mut::<LedStripConfig>();
        s.ledstrip_rainbow_delta = 2000;
        s.ledstrip_rainbow_freq = 2000;
    }
    let d = FlightData::default();
    let led_input = LedInput {
        data: &d,
        cfg: cfg.get::<LedStripStatusModeConfig>(),
        strip: cfg.get::<LedStripConfig>(),
        min_sats: 0,
        crash_flip: false,
        receiving: false,
        beeper_on: false,
        vtx: None,
    };
    let layout = Layout::new(led_input.cfg);
    let mut layer = Rainbow::default();
    let mut strip = random_strip(&mut rng);
    let mut timer = 0u32;
    for step in 0..100_000usize {
        layer.apply(true, &mut timer, &mut strip, &layout, &led_input);
        for (i, c) in strip.iter().enumerate() {
            assert!(c.h < 360, "Schritt {step}, LED {i}: Farbton {}", c.h);
        }
    }
}
