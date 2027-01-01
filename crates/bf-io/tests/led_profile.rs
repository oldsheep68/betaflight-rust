// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den Ablauf der LED-Schichten mit dem C-Original: `applyStatusProfile`
//! (Betriebsart STATUS) und `applySimpleProfile` (RACE und BEACON) aus ledstrip.c.
mod common;

use common::led::*;

use bf_config::gen_pg::{
    LedStripConfig, LedStripStatusModeConfig, VtxSettingsConfig, VtxTableConfig,
};
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::led::layout::Layout;
use bf_io::led::profile::{SimpleInput, SimpleProfile, StatusProfile, Step};
use bf_io::led::{Hsv, Strip, MAX_LEDS};
use bf_io::vtx::table::VtxTable;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// Alle Grundfunktionen. C: `ledBaseFunctionId_e`
const FUNCTIONS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

/// C: `PG_LED_STRIP_CONFIG` (src/main/pg/pg_ids.h:49)
const PG_LED_STRIP: u16 = 27;
/// C: `PG_VTX_SETTINGS_CONFIG` (src/main/pg/pg_ids.h:97)
const PG_VTX_SETTINGS: u16 = 259;
/// C: `BOXBEEPERON` (src/main/fc/rc_modes.h:52), Bit 15 in `rcModeActivationMask`
const BOX_BEEPERON: u64 = 1 << 15;

/// Die Rückgabe von C als Zahl. C: `ledProfileSequence_t` (src/main/io/ledstrip.c:221-225)
fn step_code(step: Step) -> i32 {
    match step {
        Step::Slow => 0,
        Step::Fast => 1,
        Step::Advance => 2,
    }
}

/// Schreibt die LED-Grundeinstellungen in beide Seiten. C: `ledStripConfig()`
fn set_strip_config(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut LedStripConfig)) {
    change(cfg.get_mut::<LedStripConfig>());
    let i = bf_config::pg::find(PG_LED_STRIP).expect("PG");
    assert!(fc.set_pg(PG_LED_STRIP, cfg.bytes(i)));
}

/// Schreibt die Videosendereinstellungen in beide Seiten. C: `vtxSettingsConfig()`
fn set_vtx_settings(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut VtxSettingsConfig)) {
    change(cfg.get_mut::<VtxSettingsConfig>());
    let i = bf_config::pg::find(PG_VTX_SETTINGS).expect("PG");
    assert!(fc.set_pg(PG_VTX_SETTINGS, cfg.bytes(i)));
}

/// STATUS: 60 Ketten aus `random_leds` mit allen Funktionen und Zusätzen, je 3000
/// Durchgänge im Abstand von 1 bis 20 ms gegen `ledstrip.c:applyStatusProfile`, mit
/// neu gestartetem C je Kette. Eingaben alle 50 Durchgänge neu. Die Uhr steht während
/// des Aufrufs, `expired` liefert also false; die Hälfte der Ketten läuft über
/// u32::MAX hinweg, und mitten in jeder Kette pausiert die Zeit um mehr als 5 s.
#[test]
fn status_matches_c() {
    let mut rng = Rng::new(1320);
    let (mut advances, mut slows, mut fasts, mut changes) = (0usize, 0usize, 0usize, 0usize);
    for chain in 0..60usize {
        // Je Kette andere Grundeinstellungen, damit Regenbogen und Pieper variieren.
        let rainbow_freq = (rng.next_u32() % 60) as u16;
        let rainbow_delta = (rng.next_u32() % 360) as u16;
        let beeper_color = (rng.next_u32() % 14) as u8;
        let (fc, mut cfg) = boot_led(true, |cfg| {
            let s = cfg.get_mut::<LedStripConfig>();
            s.ledstrip_rainbow_freq = rainbow_freq;
            s.ledstrip_rainbow_delta = rainbow_delta;
            s.ledstrip_visual_beeper_color = beeper_color;
        });
        let count = 1 + rng.next_u32() as usize % MAX_LEDS;
        let leds = random_leds(&mut rng, count, FUNCTIONS, 0x7F);
        set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
        let layout = Layout::new(cfg.get::<LedStripStatusModeConfig>());

        let mut profile = StatusProfile::new();
        let (mut d, mut extra) = random_inputs(&mut rng);
        apply_led(&fc, &d, &extra);
        // Der Sender meldet sich während der Kette nicht, sein Zustand bleibt gleich.
        let mut vtx = c_vtx_state(&fc);
        let mut strip = c_strip(&fc); // beide Ketten starten gleich

        // Die Hälfte der Ketten beginnt kurz vor dem Überlauf von u32::MAX.
        let mut now = if chain % 2 == 0 {
            100_000u64
        } else {
            u64::from(u32::MAX) - 20_000_000
        };
        for pass in 0..3000usize {
            if pass % 50 == 0 {
                (d, extra) = random_inputs(&mut rng);
                apply_led(&fc, &d, &extra);
                vtx = c_vtx_state(&fc);
            }
            // 1 bis 20 ms weiter; in der Mitte eine Pause von mehr als 5 s.
            now += 1_000 + u64::from(rng.next_u32() % 19_001);
            if pass == 1500 {
                now += 6_000_000;
            }
            fc.set_time(now);
            let now_us = now as u32;

            // SAFETY: `static ledProfileSequence_t applyStatusProfile(timeUs_t)` (ledstrip.c:1251)
            let c_ret = unsafe {
                fc.func::<extern "C" fn(u32) -> i32>("ledstrip.c:applyStatusProfile")(now_us)
            };
            let expected = c_strip(&fc);

            let before = strip;
            let led_input = input(&cfg, &d, &extra, vtx);
            let step = profile.apply(now_us, &mut strip, &layout, &led_input, &mut || false);
            let what = format!("Kette {chain}, Durchgang {pass}");
            assert_eq!(step_code(step), c_ret, "{what}: Rückgabe");
            assert_eq!(strip, expected, "{what}: Farben");
            match step {
                Step::Slow => slows += 1,
                Step::Advance => advances += 1,
                Step::Fast => fasts += 1,
            }
            if strip != before {
                changes += 1;
            }
        }
    }
    // Der Vergleich darf nicht leer laufen: beide Rückgaben und Farbwechsel kommen vor.
    assert!(advances > 1000, "nur {advances} mal weitergeschaltet");
    assert!(slows > 1000, "nur {slows} mal unverändert");
    assert_eq!(fasts, 0, "die stehende Uhr lässt C nie Fast liefern");
    assert!(changes > 1000, "nur {changes} mal änderte sich eine Farbe");
}

/// `Fast`: ohne C. `expired` liefert bei jedem Aufruf true; zehn Aufrufe, die je eine
/// Schicht anwenden, ergeben dieselbe Kette wie ein Aufruf ohne Unterbrechung. Der
/// elfte Aufruf schliesst ab, ohne eine Schicht aufzurufen.
#[test]
fn fast_same_as_uninterrupted() {
    let mut rng = Rng::new(1322);
    let mut cfg = test_config();
    let leds = random_leds(&mut rng, 32, FUNCTIONS, 0x7F);
    cfg.get_mut::<LedStripStatusModeConfig>().ledConfigs = leds;
    let (d, extra) = random_inputs(&mut rng);
    let led_input = input(&cfg, &d, &extra, None);
    let layout = Layout::new(led_input.cfg);

    // Gegen frische Zeitpunkte (alle 0) muss delta >= 0 sein, damit überhaupt eine
    // Schicht anläuft; 12_345_678 und 2_000_000_000 treffen zusätzlich die 5-s-Grenze.
    for now_us in [1_000_000u32, 12_345_678, 2_000_000_000] {
        let start = random_strip(&mut rng);
        let mut interrupted = StatusProfile::new();
        let mut strip_a = start;
        for call in 0..10 {
            let step = interrupted.apply(now_us, &mut strip_a, &layout, &led_input, &mut || true);
            assert_eq!(step, Step::Fast, "now_us {now_us}, Aufruf {call}");
        }
        let before = strip_a;
        let step = interrupted.apply(now_us, &mut strip_a, &layout, &led_input, &mut || true);
        assert_eq!(step, Step::Advance, "now_us {now_us}, elfter Aufruf");
        assert_eq!(
            strip_a, before,
            "now_us {now_us}: elfter Aufruf verändert die Kette"
        );

        let mut whole = StatusProfile::new();
        let mut strip_b = start;
        let step = whole.apply(now_us, &mut strip_b, &layout, &led_input, &mut || false);
        assert_eq!(step, Step::Advance, "now_us {now_us}, ununterbrochen");
        assert_eq!(
            strip_a, strip_b,
            "now_us {now_us}: Kette nach zehn Aufrufen"
        );
    }
}

/// Ein Durchgang der einfachen Betriebsart: C und Rust laufen mit denselben Eingaben
/// zur gleichen Zeit; Rückgabe und alle Farben müssen übereinstimmen. Die Kette bleibt
/// zwischen den Durchgängen stehen, wie C's `ledColorBuffer`. Zählt in `updates`,
/// wenn beide Seiten die Farbe übertragen haben (C: `LED_PROFILE_ADVANCE`).
#[allow(clippy::too_many_arguments)]
fn compare_simple(
    fc: &Fc,
    cfg: &Config,
    state: &mut SimpleProfile,
    strip: &mut Strip,
    updates: &mut usize,
    count: usize,
    d: &FlightData,
    extra: &Extra,
    with_vtx: bool,
    t: u64,
    what: &str,
) {
    fc.set_time(t);
    let now_us = t as u32;
    // C: millis() = (uint32_t)(bf_now / 1000)
    let now_ms = (t / 1000) as u32;
    // SAFETY: `static ledProfileSequence_t applySimpleProfile(timeUs_t)` (ledstrip.c:1411)
    let c_ret =
        unsafe { fc.func::<extern "C" fn(u32) -> i32>("ledstrip.c:applySimpleProfile")(now_us) };
    let expected = c_strip(fc);

    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let s = SimpleInput {
        now_us,
        now_ms,
        table: with_vtx.then_some(&table),
        vtx: cfg.get::<VtxSettingsConfig>(),
        beeper_switch: d.boxes & BOX_BEEPERON != 0,
    };
    let led_input = input(cfg, d, extra, None);
    let got = state.apply(&s, &led_input);
    if let Some(color) = got {
        // C: setStripColor schreibt `usedLedCount` = `ledCounts.count` LED.
        for slot in strip.iter_mut().take(count) {
            *slot = color;
        }
    }
    let code = if got.is_some() { 2 } else { 0 }; // C: ADVANCE bzw. SLOW
    assert_eq!(code, c_ret, "{what}: Rückgabe");
    assert_eq!(*strip, expected, "{what}: Farben");
    if got.is_some() {
        *updates += 1;
    }
}

/// RACE und BEACON gegen C: jede Rennfarbe 0 bis 13, mit und ohne Videosender, Band und
/// Kanal 0 mit freier Frequenz, Failsafe, Pieper und der Schalter BEEPERON (Bit 15 in
/// `rcModeActivationMask`); dazu die Betriebsart STATUS, die schwarz liefert, und ein
/// Sprung der Zeit über u32::MAX hinweg.
#[test]
fn simple_matches_c() {
    let mut rng = Rng::new(1321);
    let mut updates = 0usize;
    for with_vtx in [false, true] {
        let (fc, mut cfg) = boot_led(with_vtx, |_| {});
        // Vier LED, damit `usedLedCount` grösser als 0 ist (C: setStripColor).
        // Der Eintrag muss ungleich 0 sein, sonst endet die Kette dort (C: updateLedCount).
        let leds: [u32; MAX_LEDS] = core::array::from_fn(|i| {
            if i < 4 {
                led(i as u32, 1, 0, 0, 0, 0)
            } else {
                0
            }
        });
        set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
        let layout = Layout::new(cfg.get::<LedStripStatusModeConfig>());
        let count = layout.count;
        assert!(count > 0, "die Kette muss LED haben");
        assert_eq!(
            fc.read::<u32>("light_ws2811strip.c:usedLedCount") as usize,
            count,
            "C: usedLedCount"
        );
        let mut state = SimpleProfile::new();
        let mut strip = c_strip(&fc);
        let (mut d, mut extra) = random_inputs(&mut rng);
        let mut t = 1_000_000u64;

        // RACE: jede Farbe, mehrere Band-/Kanal-/Frequenz-Kombinationen, dazu
        // Failsafe, Pieper und Schalter in allen Kombinationen.
        for race_color in 0..=13u8 {
            set_strip_config(&fc, &mut cfg, |s| {
                s.ledstrip_profile = 0; // C: LED_PROFILE_RACE
                s.ledstrip_race_color = race_color;
                s.ledstrip_visual_beeper = 1;
                s.ledstrip_visual_beeper_color = 1; // C: COLOR_WHITE
            });
            for (band, channel, freq) in [
                (0u8, 0u8, 5740u16),
                (0, 0, 0),
                (0, 0, 4999),
                (4, 1, 0),
                (5, 8, 0),
                (0, 3, 5917),
                (2, 0, 5800),
            ] {
                set_vtx_settings(&fc, &mut cfg, |v| {
                    (v.band, v.channel, v.freq) = (band, channel, freq);
                });
                for failsafe in [false, true] {
                    for beeper_on in [false, true] {
                        for switch in [false, true] {
                            d.failsafe_active = u8::from(failsafe);
                            extra.beeper_on = beeper_on;
                            d.boxes = if switch { BOX_BEEPERON } else { 0 };
                            apply_led(&fc, &d, &extra);
                            t += 7_000;
                            compare_simple(
                                &fc,
                                &cfg,
                                &mut state,
                                &mut strip,
                                &mut updates,
                                count,
                                &d,
                                &extra,
                                with_vtx,
                                t,
                                &format!(
                                    "RACE Farbe {race_color}, VTX {with_vtx}, Band {band} Kanal {channel} freq {freq}, Failsafe {failsafe}, Pieper {beeper_on}, Schalter {switch}"
                                ),
                            );
                        }
                    }
                }
            }
        }

        // BEACON: jede Farbe, mehrere Perioden und Tastgrade. Die Periode bleibt über
        // 0, denn C dividiert durch sie; Periode 0 prüft der Test ohne C.
        for beacon_color in 0..=13u8 {
            for (period_ms, percent) in [
                (250u16, 50u8),
                (100, 0),
                (100, 100),
                (7, 30),
                (1000, 25),
                (3, 33),
                (65535, 99),
            ] {
                set_strip_config(&fc, &mut cfg, |s| {
                    s.ledstrip_profile = 1; // C: LED_PROFILE_BEACON
                    s.ledstrip_beacon_color = beacon_color;
                    s.ledstrip_beacon_period_ms = period_ms;
                    s.ledstrip_beacon_percent = percent;
                });
                d.failsafe_active = 0;
                extra.beeper_on = false;
                d.boxes = 0;
                apply_led(&fc, &d, &extra);
                for _ in 0..50 {
                    t += 1_000 + u64::from(rng.next_u32() % 39_000);
                    compare_simple(
                        &fc,
                        &cfg,
                        &mut state,
                        &mut strip,
                        &mut updates,
                        count,
                        &d,
                        &extra,
                        with_vtx,
                        t,
                        &format!(
                            "BEACON Farbe {beacon_color}, Periode {period_ms} ms, {percent} %"
                        ),
                    );
                }
            }
        }

        // STATUS und unbekannte Nummern: die Farbe bleibt schwarz.
        for profile in [2u8, 7] {
            set_strip_config(&fc, &mut cfg, |s| s.ledstrip_profile = profile);
            for _ in 0..10 {
                t += 123_000;
                compare_simple(
                    &fc,
                    &cfg,
                    &mut state,
                    &mut strip,
                    &mut updates,
                    count,
                    &d,
                    &extra,
                    with_vtx,
                    t,
                    &format!("Profil {profile}"),
                );
            }
        }

        // Ein Sprung über u32::MAX hinweg: die Zeitpunkte vergleichen sich mit
        // wrappendem cmpTimeUs. Die einzelnen Zeitpunkte bleiben im Bereich, in dem
        // C die float-Umwandlung für colorUpdateTimeUs definiert hat.
        set_strip_config(&fc, &mut cfg, |s| {
            s.ledstrip_profile = 0; // C: LED_PROFILE_RACE
            s.ledstrip_race_color = 5;
        });
        d.failsafe_active = 0;
        extra.beeper_on = false;
        d.boxes = 0;
        apply_led(&fc, &d, &extra);
        for jump in [
            4_290_000_000u64,
            4_294_967_296 + 500_000,
            4_294_967_296 + 2_500_000,
            4_294_967_296 + 9_000_000,
        ] {
            compare_simple(
                &fc,
                &cfg,
                &mut state,
                &mut strip,
                &mut updates,
                count,
                &d,
                &extra,
                with_vtx,
                jump,
                &format!("Sprung auf {jump}"),
            );
        }
    }
    // Der Vergleich darf nicht leer laufen: oft wurde die Farbe übertragen.
    assert!(updates > 500, "nur {updates} mal übertragen");
}

/// BEACON mit Periode 0: In C wäre `millis() % flashPeriod` eine Division durch null.
/// Rust darf nicht anhalten; die Farbe gilt als aus (schwarz), nie die Beacon-Farbe.
#[test]
fn beacon_period_zero_is_off() {
    let mut cfg = test_config();
    cfg.get_mut::<LedStripStatusModeConfig>().ledConfigs[0] = led(0, 1, 0, 0, 0, 0);
    {
        let s = cfg.get_mut::<LedStripConfig>();
        s.ledstrip_profile = 1; // C: LED_PROFILE_BEACON
        s.ledstrip_beacon_period_ms = 0;
        s.ledstrip_beacon_percent = 50;
        s.ledstrip_beacon_color = 2; // C: COLOR_RED
    }
    let d = FlightData::default();
    let extra = Extra::default();
    let led_input = input(&cfg, &d, &extra, None);
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let vtx_cfg = cfg.get::<VtxSettingsConfig>();
    let mut state = SimpleProfile::new();
    for now_ms in [0u32, 1, 124, 125, 250, 100_000, u32::MAX] {
        let s = SimpleInput {
            now_us: now_ms.wrapping_mul(1000),
            now_ms,
            table: Some(&table),
            vtx: vtx_cfg,
            beeper_switch: false,
        };
        if let Some(color) = state.apply(&s, &led_input) {
            assert_eq!(
                color,
                Hsv::new(0, 0, 0),
                "now_ms {now_ms}: Farbe muss aus sein"
            );
        }
    }
}
