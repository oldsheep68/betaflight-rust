// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die meldenden Schichten der LED-Kette mit den C-Originalen: Warnungen,
//! Videosender, GPS, Akku und Empfang. Je Schicht laufen 200 Folgen zu 300 Durchgängen
//! mit neu gestartetem C; dazu gezielte Folgen für die einzelnen Warnursachen, die
//! Zustände des Videosenders und die Satellitenzahlen des GPS.
mod common;

use common::led::*;

use bf_config::gen_pg::LedStripConfig;
use bf_config::pg::Config;
use bf_io::data::{arming_flag, sensors, state_flag, FlightData};
use bf_io::led::layout::Layout;
use bf_io::led::state::{Battery, Gps, Rssi, Vtx, Warning};
use bf_io::led::{function, overlay, LedInput, Strip, VtxState, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// Alle Grundfunktionen. C: `ledBaseFunctionId_e`
const FUNCTIONS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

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
    vtx: Option<VtxState>,
    fill: &Strip,
    what: &str,
) -> (u32, usize) {
    set_c_strip(fc, fill);
    let c_timer = c_layer(fc, c_name, update, timer);
    let expected = c_strip(fc);

    let led_input = input(cfg, d, extra, vtx);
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
fn run_layer<L>(
    c_name: &str,
    functions: &[u32],
    overlays: u32,
    new_state: impl Fn() -> L,
    apply: impl Fn(&mut L, bool, &mut u32, &mut Strip, &Layout, &LedInput),
    seed: u32,
) {
    let mut rng = Rng::new(seed);
    let mut changed = 0usize;
    for seq in 0..200usize {
        let (fc, mut cfg) = boot_led(false, |_| {});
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
                None,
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

/// Warnung: 200 Folgen mit zufälligen Ketten und dem Zusatz `WARNING`.
#[test]
fn warning_matches_c() {
    run_layer(
        "applyLedWarningLayer",
        FUNCTIONS,
        1 << overlay::WARNING,
        Warning::default,
        Warning::apply,
        1318,
    );
}

/// Akku: 200 Folgen, in denen etwa jede dritte LED die Grundfunktion `BATTERY` hat.
#[test]
fn battery_matches_c() {
    run_layer(
        "applyLedBatteryLayer",
        &[3, 3, 3, 0, 1, 2, 4, 5, 6, 7],
        0,
        Battery::default,
        Battery::apply,
        1319,
    );
}

/// Empfang: 200 Folgen, in denen etwa jede dritte LED die Grundfunktion `RSSI` hat.
#[test]
fn rssi_matches_c() {
    run_layer(
        "applyLedRssiLayer",
        &[4, 4, 4, 0, 1, 2, 3, 5, 6, 7],
        0,
        Rssi::default,
        Rssi::apply,
        1320,
    );
}

/// GPS: 200 Folgen, in denen etwa jede dritte LED die Grundfunktion `GPS` hat.
#[test]
fn gps_matches_c() {
    run_layer(
        "applyLedGpsLayer",
        &[5, 5, 5, 0, 1, 2, 3, 4, 6, 7],
        0,
        Gps::default,
        Gps::apply,
        1321,
    );
}

/// Setzt den Zustand des Tramp-Geräts in C direkt. `vtxTrampGetStatus` liest in dieser
/// Version `trampConfPitMode` und `trampCurControlMode`, nicht `trampCurPitMode`;
/// ohne `selectedBand` in `vtx_common.c` bleibt die Frequenz 0, weil der Tramp selbst
/// keine Bänder kennt und C dann über die Frequenz auf Band und Kanal schliesst.
fn set_tramp(fc: &Fc, rng: &mut Rng) {
    let r = rng.next_u32();
    // 0 Offline, 1 Init, 2..4 online (C: `trampStatus_e`)
    fc.write("vtx_tramp.c:trampStatus", (r % 5) as i32);
    // Eine Frequenz aus der Tabelle von `boot_led` oder danebener
    let freq = [5740u32, 5865, 5658, 5917, 5800, 0, 9999][(r >> 3) as usize % 7];
    fc.write("vtx_tramp.c:trampCurFreq", freq);
    fc.write("vtx_tramp.c:trampConfFreq", freq);
    fc.write("vtx_tramp.c:trampRFFreqMin", 5000u32);
    fc.write("vtx_tramp.c:trampRFFreqMax", 6000u32);
    // Eine der vier Tabellenstufen, 0 oder ein unbekannter Wert
    let power = [25u16, 200, 400, 600, 0, 123][(r >> 6) as usize % 6];
    fc.write("vtx_tramp.c:trampConfPower", power);
    fc.write("vtx_tramp.c:trampConfPitMode", (r >> 9 & 1) as u8);
    fc.write("vtx_tramp.c:trampCurPitMode", (r >> 10 & 1) as u8);
    fc.write("vtx_tramp.c:trampCurControlMode", (r >> 11 & 1) as u8);
    // Band und Kanal der Einstellungen; 0 heißt: nicht gewählt
    let band = [0u8, 0, 1, 4, 5][(r >> 12) as usize % 5];
    fc.write("vtx_common.c:selectedBand", band);
    fc.write(
        "vtx_common.c:selectedChannel",
        if band == 0 {
            0
        } else {
            1 + (r >> 15) as u8 % 8
        },
    );
}

/// Videosender: 200 Folgen zu 300 Durchgängen mit zufälligem Tramp-Zustand; `c_vtx_state`
/// geht nach jeder Änderung an Rust. Mindestens einmal muss die Frequenz ungleich 0 sein,
/// einmal der Pit-Modus an und einmal meldet der Sender nichts.
#[test]
fn vtx_matches_c() {
    let mut rng = Rng::new(1322);
    let mut changed = 0usize;
    let (mut saw_frequency, mut saw_pit, mut saw_none) = (false, false, false);
    for seq in 0..200usize {
        let (fc, mut cfg) = boot_led(true, |_| {});
        let mut state = Vtx::new();
        let (mut d, mut extra) = (FlightData::default(), Extra::default());
        for pass in 0..300usize {
            if pass % 5 == 0 {
                (d, extra) = random_inputs(&mut rng);
                apply_led(&fc, &d, &extra);
                set_tramp(&fc, &mut rng);
            }
            if pass % 100 == 0 {
                let count = 1 + (rng.next_u32() as usize % MAX_LEDS);
                let leds = random_leds(&mut rng, count, FUNCTIONS, 1 << overlay::VTX);
                set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
            }
            let vtx = c_vtx_state(&fc);
            if let Some(v) = vtx {
                saw_frequency |= v.frequency != 0;
                saw_pit |= v.status.is_some_and(|s| s & 1 != 0);
                saw_none |=
                    v.band_and_channel.is_none() && v.power_index.is_none() && v.status.is_none();
            }
            let update = !rng.next_u32().is_multiple_of(8);
            let timer = rng.next_u32();
            let fill = random_strip(&mut rng);
            changed += compare_pass(
                &fc,
                &cfg,
                &mut state,
                "applyLedVtxLayer",
                Vtx::apply,
                update,
                timer,
                &d,
                &extra,
                vtx,
                &fill,
                &format!("Folge {seq}, Durchgang {pass}"),
            )
            .1;
        }
    }
    assert!(saw_frequency, "nie eine Frequenz ungleich 0");
    assert!(saw_pit, "nie der Pit-Modus an");
    assert!(saw_none, "nie meldete der Sender nichts");
    assert!(
        changed > 1000,
        "der Vergleich prüfte nur unveränderte LED ({changed})"
    );
}

/// Warnung: jede Ursache einzeln und mehrere zugleich, je mit und ohne Pieper. Die
/// Eingaben bleiben 70 Durchgänge gleich, damit der Zähler (16 Schritte je Runde) jede
/// Warnung mehrmals durchläuft; die Kette trägt acht LED mit dem Zusatz `WARNING`.
#[test]
fn warning_causes() {
    let mut rng = Rng::new(1323);
    // Bit 0 Schärfen gesperrt, 1 Akku, 2 Failsafe, 3 Crashflip (C: `warningFlags_e`)
    for (causes, beeper) in [
        (0u8, false),
        (0, true),
        (1 << 0, false),
        (1 << 0, true),
        (1 << 1, false),
        (1 << 1, true),
        (1 << 2, false),
        (1 << 2, true),
        (1 << 3, false),
        (1 << 3, true),
        (0b0110, true),
        (0b1111, false),
        (0b1111, true),
    ] {
        let (fc, mut cfg) = boot_led(false, |cfg| {
            // Eine Pieperfarbe, die keine der Warnfarben ist
            cfg.get_mut::<LedStripConfig>().ledstrip_visual_beeper_color = 9;
        });
        let leds: [u32; MAX_LEDS] = core::array::from_fn(|i| {
            if i < 8 {
                led(i as u32, 0, i as u32, 0, 0, 1 << overlay::WARNING)
            } else {
                0
            }
        });
        set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
        let mut d = common::random_data(&mut rng);
        d.arming_flags &= !arming_flag::ARMED;
        d.arming_disable_flags = if causes & (1 << 0) != 0 { 1 << 5 } else { 0 };
        d.battery.voltage_configured = u8::from(causes & (1 << 1) != 0);
        d.battery.state = if causes & (1 << 1) != 0 { 1 } else { 0 };
        d.failsafe_active = u8::from(causes & (1 << 2) != 0);
        let extra = Extra {
            crash_flip: causes & (1 << 3) != 0,
            beeper_on: beeper,
            ..Extra::default()
        };
        apply_led(&fc, &d, &extra);
        let mut state = Warning::default();
        let mut timer = rng.next_u32();
        for pass in 0..70usize {
            let fill = random_strip(&mut rng);
            let (new_timer, _) = compare_pass(
                &fc,
                &cfg,
                &mut state,
                "applyLedWarningLayer",
                Warning::apply,
                true,
                timer,
                &d,
                &extra,
                None,
                &fill,
                &format!("Ursachen {causes:04b}, Pieper {beeper}, Durchgang {pass}"),
            );
            timer = new_timer;
        }
    }
}

/// Videosender: feste Zustände des Tramp der Reihe nach, je 40 Durchgänge mit `update`,
/// damit die Einstellungsanzeige (15 Zähler) je Wechsel abläuft. Die Kette trägt acht
/// LED mit dem Zusatz `VTX`, mehr als die sechs, die C höchstens beschriftet.
#[test]
fn vtx_device_states() {
    let mut rng = Rng::new(1324);
    let (fc, mut cfg) = boot_led(true, |_| {});
    let leds: [u32; MAX_LEDS] = core::array::from_fn(|i| {
        if i < 8 {
            led(i as u32, 0, i as u32, 0, 0, 1 << overlay::VTX)
        } else {
            0
        }
    });
    set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
    let (d, extra) = random_inputs(&mut rng);
    apply_led(&fc, &d, &extra);

    // (Status, CurFreq, ConfPower, ConfPitMode, ControlMode, selectedBand, selectedChannel)
    let states: &[(i32, u32, u16, u8, u8, u8, u8)] = &[
        (0, 5740, 200, 0, 0, 0, 0), // offline: meldet nichts
        (1, 5740, 200, 0, 0, 0, 0), // Init: meldet nichts
        (2, 5740, 200, 0, 0, 0, 0), // bereit, kein Band gewählt
        (2, 5740, 200, 0, 0, 4, 1), // bereit, Frequenz 5740 aus der Tabelle
        (2, 5740, 200, 1, 0, 4, 1), // Pit-Modus an
        (2, 5740, 123, 0, 0, 4, 1), // Leistung nicht in der Tabelle
        (2, 9999, 200, 0, 0, 4, 1), // Frequenz nicht in der Tabelle
        (2, 5740, 200, 0, 1, 4, 1), // gesperrt (Control-Mode)
        (0, 5740, 200, 0, 0, 4, 1), // wieder offline: power und status bleiben stehen
    ];
    let mut state = Vtx::new();
    let mut timer = rng.next_u32();
    let (mut saw_frequency, mut saw_pit, mut saw_none) = (false, false, false);
    for (status, freq, power, pit, control, band, channel) in states {
        fc.write("vtx_tramp.c:trampStatus", *status);
        fc.write("vtx_tramp.c:trampCurFreq", *freq);
        fc.write("vtx_tramp.c:trampConfFreq", *freq);
        fc.write("vtx_tramp.c:trampRFFreqMin", 5000u32);
        fc.write("vtx_tramp.c:trampRFFreqMax", 6000u32);
        fc.write("vtx_tramp.c:trampConfPower", *power);
        fc.write("vtx_tramp.c:trampConfPitMode", *pit);
        fc.write("vtx_tramp.c:trampCurPitMode", *pit);
        fc.write("vtx_tramp.c:trampCurControlMode", *control);
        fc.write("vtx_common.c:selectedBand", *band);
        fc.write("vtx_common.c:selectedChannel", *channel);
        let vtx = c_vtx_state(&fc);
        if let Some(v) = vtx {
            saw_frequency |= v.frequency != 0;
            saw_pit |= v.status.is_some_and(|s| s & 1 != 0);
            saw_none |=
                v.band_and_channel.is_none() && v.power_index.is_none() && v.status.is_none();
        }
        for pass in 0..40usize {
            let fill = random_strip(&mut rng);
            let (new_timer, _) = compare_pass(
                &fc,
                &cfg,
                &mut state,
                "applyLedVtxLayer",
                Vtx::apply,
                true,
                timer,
                &d,
                &extra,
                vtx,
                &fill,
                &format!("Status {status}, Durchgang {pass}"),
            );
            timer = new_timer;
        }
    }
    assert!(saw_frequency, "nie eine Frequenz ungleich 0");
    assert!(saw_pit, "nie der Pit-Modus an");
    assert!(saw_none, "nie meldete der Sender nichts");
}

/// Ohne Videosender geschieht nichts: weder C noch Rust verändern Kette oder Zeitpunkt.
#[test]
fn vtx_without_device() {
    let mut rng = Rng::new(1325);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let leds: [u32; MAX_LEDS] = core::array::from_fn(|i| {
        if i < 8 {
            led(i as u32, 0, i as u32, 0, 0, 1 << overlay::VTX)
        } else {
            0
        }
    });
    set_leds(&fc, &mut cfg, |c| c.ledConfigs = leds);
    let (d, extra) = random_inputs(&mut rng);
    apply_led(&fc, &d, &extra);
    assert!(
        c_vtx_state(&fc).is_none(),
        "C hat trotz fehlender Einrichtung einen Sender"
    );
    let mut state = Vtx::new();
    for pass in 0..64usize {
        let update = !rng.next_u32().is_multiple_of(8);
        let timer = rng.next_u32();
        let fill = random_strip(&mut rng);
        let (c_timer, changed) = compare_pass(
            &fc,
            &cfg,
            &mut state,
            "applyLedVtxLayer",
            Vtx::apply,
            update,
            timer,
            &d,
            &extra,
            None,
            &fill,
            &format!("Durchgang {pass}"),
        );
        assert_eq!(c_timer, timer, "Durchgang {pass}: Zeitpunkt weitergestellt");
        assert_eq!(changed, 0, "Durchgang {pass}: Kette verändert");
    }
}

/// GPS: 0 bis 20 Satelliten, mit und ohne Fix, mit und ohne Sensor; je Kombination 80
/// Durchgänge mit `update`, damit auch 20 Satelliten einen vollen Zyklus durchlaufen.
#[test]
fn gps_sat_counts() {
    let mut rng = Rng::new(1326);
    for num_sat in 0..=20u8 {
        for fix in [false, true] {
            for sensor in [false, true] {
                let (fc, mut cfg) = boot_led(false, |_| {});
                let leds: [u32; MAX_LEDS] = core::array::from_fn(|i| {
                    if i < 8 {
                        led(i as u32, 0, 0, 0, u32::from(function::GPS), 0)
                    } else {
                        0
                    }
                });
                set_leds(&fc, &mut cfg, |c| {
                    c.ledConfigs = leds;
                    // Die GPS-Farben und der Hintergrund auf verschiedene Nummern
                    c.specialColors_color = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
                });
                let mut d = common::random_data(&mut rng);
                d.gps.num_sat = num_sat;
                if fix {
                    d.state_flags |= state_flag::GPS_FIX;
                } else {
                    d.state_flags &= !state_flag::GPS_FIX;
                }
                if sensor {
                    d.sensors |= sensors::GPS;
                } else {
                    d.sensors &= !sensors::GPS;
                }
                let extra = Extra::default();
                apply_led(&fc, &d, &extra);
                let mut state = Gps::default();
                let mut timer = rng.next_u32();
                for pass in 0..80usize {
                    let fill = random_strip(&mut rng);
                    let (new_timer, _) = compare_pass(
                        &fc,
                        &cfg,
                        &mut state,
                        "applyLedGpsLayer",
                        Gps::apply,
                        true,
                        timer,
                        &d,
                        &extra,
                        None,
                        &fill,
                        &format!(
                            "{num_sat} Satelliten, Fix {fix}, Sensor {sensor}, Durchgang {pass}"
                        ),
                    );
                    timer = new_timer;
                }
            }
        }
    }
}
