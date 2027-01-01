// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Grundfarben der LED-Kette mit dem C-Original `applyLedFixedLayers`:
//! 3000 Durchgänge mit je 10 zufälligen Ketten, dazu gezielte Grenzfälle bei Satelliten,
//! Akku, Höhe, Hilfskanal und Betriebsarten.
mod common;

use common::led::*;

use bf_config::gen_pg::LedStripStatusModeConfig;
use bf_config::pg::Config;
use bf_io::data::{arming_flag, flight_mode, sensors, FlightData};
use bf_io::led::fixed::apply;
use bf_io::led::layout::Layout;
use bf_io::led::{function, overlay, Hsv, Strip, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// Alle Grundfunktionen. C: `ledBaseFunctionId_e`
const FUNCTIONS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

/// Setzt die 16 einstellbaren Farben aus `colors`. C: `ledStripStatusModeConfig()->colors`
fn set_colors(c: &mut LedStripStatusModeConfig, colors: &[Hsv; 16]) {
    macro_rules! set {
        ($i:expr, $h:ident, $s:ident, $v:ident) => {
            c.$h = colors[$i].h;
            c.$s = colors[$i].s;
            c.$v = colors[$i].v;
        };
    }
    set!(0, colors_0_h, colors_0_s, colors_0_v);
    set!(1, colors_1_h, colors_1_s, colors_1_v);
    set!(2, colors_2_h, colors_2_s, colors_2_v);
    set!(3, colors_3_h, colors_3_s, colors_3_v);
    set!(4, colors_4_h, colors_4_s, colors_4_v);
    set!(5, colors_5_h, colors_5_s, colors_5_v);
    set!(6, colors_6_h, colors_6_s, colors_6_v);
    set!(7, colors_7_h, colors_7_s, colors_7_v);
    set!(8, colors_8_h, colors_8_s, colors_8_v);
    set!(9, colors_9_h, colors_9_s, colors_9_v);
    set!(10, colors_10_h, colors_10_s, colors_10_v);
    set!(11, colors_11_h, colors_11_s, colors_11_v);
    set!(12, colors_12_h, colors_12_s, colors_12_v);
    set!(13, colors_13_h, colors_13_s, colors_13_v);
    set!(14, colors_14_h, colors_14_s, colors_14_v);
    set!(15, colors_15_h, colors_15_s, colors_15_v);
}

/// Festes, unterscheidbares Farbschema für die gezielten Tests: Farbe `i` hat eigene Werte,
/// Betriebsart `m` in Richtung `d` nutz Farbe `(6 * m + d) % 16`, Zustand `i` nutz Farbe `i`.
fn set_scheme(c: &mut LedStripStatusModeConfig) {
    let colors: [Hsv; 16] =
        core::array::from_fn(|i| Hsv::new((i as u16 * 22) % 360, i as u8, 255 - i as u8));
    set_colors(c, &colors);
    for (m, row) in [
        &mut c.modeColors_0_color,
        &mut c.modeColors_1_color,
        &mut c.modeColors_2_color,
        &mut c.modeColors_3_color,
        &mut c.modeColors_4_color,
        &mut c.modeColors_5_color,
    ]
    .into_iter()
    .enumerate()
    {
        *row = core::array::from_fn(|d| ((6 * m + d) % 16) as u8);
    }
    c.specialColors_color = core::array::from_fn(|i| i as u8);
}

/// Füllt beide Ketten mit demselben Zufallsmuster, lässt C und Rust laufen und vergleicht
/// alle 32 Farben, damit auch eine ausgelassene LED auffällt. Liefert die Zahl der LED,
/// die ihre Farbe geändert haben.
fn compare(
    fc: &Fc,
    cfg: &Config,
    d: &FlightData,
    extra: &Extra,
    fill: &Strip,
    what: &str,
) -> usize {
    set_c_strip(fc, fill);
    // SAFETY: `static void applyLedFixedLayers(void)` (src/main/io/ledstrip.c:611).
    unsafe { fc.func::<extern "C" fn()>("ledstrip.c:applyLedFixedLayers")() };
    let expected = c_strip(fc);
    let led_input = input(cfg, d, extra, None);
    let layout = Layout::new(led_input.cfg);
    let mut actual = *fill;
    apply(&mut actual, &layout, &led_input);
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
    changed
}

/// 3000 Durchgänge mit je 10 neuen Ketten: alle Grundfunktionen 0 bis 9, Zusatz THROTTLE,
/// zufällige Farben und Farbnummern, Hilfskanal 0 bis 17, bei jedem Durchgang neue Eingaben.
#[test]
fn matches_c_random_chains() {
    let mut rng = Rng::new(1314);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let mut changed = 0;
    for pass in 0..3000 {
        let (mut d, extra) = random_inputs(&mut rng);
        // Über 100 % rechnet der PC-Vergleichsbau anders als der Chip, s. `fade_beyond_full_stick`.
        for rc in &mut d.rc_data {
            *rc = rc.clamp(-1.0, 1.0);
        }
        apply_led(&fc, &d, &extra);
        for chain in 0..10 {
            let count = 1 + (rng.next_u32() as usize % MAX_LEDS);
            let leds = random_leds(&mut rng, count, FUNCTIONS, 1 << overlay::THROTTLE);
            let colors: [Hsv; 16] = core::array::from_fn(|_| {
                let r = rng.next_u32();
                Hsv::new((r % 360) as u16, (r >> 16) as u8, (r >> 24) as u8)
            });
            let rows: [[u8; 6]; 6] =
                core::array::from_fn(|_| core::array::from_fn(|_| (rng.next_u32() % 16) as u8));
            let specials: [u8; 11] = core::array::from_fn(|_| (rng.next_u32() % 16) as u8);
            let aux = (rng.next_u32() % 18) as u8;
            set_leds(&fc, &mut cfg, |c| {
                c.ledConfigs = leds;
                set_colors(c, &colors);
                c.modeColors_0_color = rows[0];
                c.modeColors_1_color = rows[1];
                c.modeColors_2_color = rows[2];
                c.modeColors_3_color = rows[3];
                c.modeColors_4_color = rows[4];
                c.modeColors_5_color = rows[5];
                c.specialColors_color = specials;
                c.ledstrip_aux_channel = aux;
            });
            let fill = random_strip(&mut rng);
            changed += compare(
                &fc,
                &cfg,
                &d,
                &extra,
                &fill,
                &format!("Durchgang {pass}, Kette {chain}"),
            );
        }
    }
    assert!(
        changed > 1000,
        "der Vergleich prüfte nur unveränderte LED ({changed})"
    );
}

/// Satelliten: 0, knapp unter und gleich dem Mindestwert, Mindestwert 0, kein GPS-Sensor,
/// mehr Satelliten als Balken-LED.
#[test]
fn matches_c_gps_bar() {
    let mut rng = Rng::new(1315);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let mut leds = [0; MAX_LEDS];
    for (i, l) in leds.iter_mut().enumerate().take(4) {
        *l = led(i as u32 + 1, 0, 0, 0, u32::from(function::GPS_BAR), 0);
    }
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        set_scheme(c);
    });
    // (Satelliten, Mindestwert, GPS-Sensor vorhanden)
    let cases = [
        (0, 4, true),
        (0, 4, false),
        (3, 4, true),
        (4, 4, true),
        (5, 4, true),
        (9, 0, true),
        (9, 0, false),
        (40, 4, true),
    ];
    for (num_sat, min_sats, gps) in cases {
        let (mut d, mut extra) = random_inputs(&mut rng);
        d.gps.num_sat = num_sat;
        extra.min_sats = min_sats;
        if gps {
            d.sensors |= sensors::GPS;
        } else {
            d.sensors &= !sensors::GPS;
        }
        apply_led(&fc, &d, &extra);
        let fill = random_strip(&mut rng);
        compare(
            &fc,
            &cfg,
            &d,
            &extra,
            &fill,
            &format!("GPS num_sat={num_sat} min_sats={min_sats} sensor={gps}"),
        );
    }
}

/// Akku: 0, 1, 99 und 100 Prozent mit Balken aus 1 bis 10 LED, dazu Batterie-LED mit und
/// ohne THROTTLE-Zusatz. Kapazität 1000 und `mah_drawn = 1000 - 10 * p` ergeben genau `p` %.
#[test]
fn matches_c_battery() {
    let mut rng = Rng::new(1316);
    let (fc, mut cfg) = boot_led(false, |_| {});
    for percent in [0u8, 1, 99, 100] {
        for bar in 1..=10usize {
            let mut leds = [0; MAX_LEDS];
            for (i, l) in leds.iter_mut().enumerate().take(bar) {
                *l = led(i as u32 + 1, 1, 0, 0, u32::from(function::BATTERY_BAR), 0);
            }
            leds[bar] = led(1, 2, 5, 0, u32::from(function::BATTERY), 0);
            leds[bar + 1] = led(
                2,
                2,
                6,
                0,
                u32::from(function::BATTERY),
                1 << overlay::THROTTLE,
            );
            set_leds(&fc, &mut cfg, |c| {
                c.ledConfigs = leds;
                set_scheme(c);
                c.ledstrip_aux_channel = 7;
            });
            let (mut d, extra) = random_inputs(&mut rng);
            d.battery.cell_count = 1;
            d.battery.capacity = 1000;
            d.battery.mah_drawn = 1000 - 10 * i32::from(percent);
            apply_led(&fc, &d, &extra);
            let fill = random_strip(&mut rng);
            compare(
                &fc,
                &cfg,
                &d,
                &extra,
                &fill,
                &format!("Akku {percent} %, Balken aus {bar} LED"),
            );
        }
    }
}

/// Höhe: negativ, um die 5-m-Grenze und weit darüber, mit und ohne THROTTLE-Zusatz.
#[test]
fn matches_c_altitude() {
    let mut rng = Rng::new(1317);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let mut leds = [0; MAX_LEDS];
    for (i, l) in leds.iter_mut().enumerate().take(4) {
        let overlays = if i == 3 { 1 << overlay::THROTTLE } else { 0 };
        *l = led(
            i as u32 + 1,
            3,
            i as u32,
            0,
            u32::from(function::ALTITUDE),
            overlays,
        );
    }
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        set_scheme(c);
        c.ledstrip_aux_channel = 7;
    });
    for altitude_cm in [-100_000, -501, -1, 0, 1, 499, 500, 501, 5_000, 1_000_000] {
        let (mut d, extra) = random_inputs(&mut rng);
        d.altitude_cm = altitude_cm;
        apply_led(&fc, &d, &extra);
        let fill = random_strip(&mut rng);
        compare(
            &fc,
            &cfg,
            &d,
            &extra,
            &fill,
            &format!("Höhe {altitude_cm} cm"),
        );
    }
}

/// Hilfskanal: -1, 0 und 1 genau, dazu knapp darunter und darüber; Fade bei COLOR,
/// Farbton-Versatz bei den anderen Funktionen.
#[test]
fn matches_c_aux_channel() {
    let mut rng = Rng::new(1318);
    let (fc, mut cfg) = boot_led(false, |_| {});
    const AUX: usize = 7;
    let mut leds = [0; MAX_LEDS];
    leds[0] = led(
        1,
        4,
        3,
        0,
        u32::from(function::COLOR),
        1 << overlay::THROTTLE,
    );
    leds[1] = led(
        2,
        4,
        4,
        0,
        u32::from(function::COLOR),
        1 << overlay::THROTTLE,
    );
    leds[2] = led(
        3,
        4,
        5,
        0,
        u32::from(function::BATTERY),
        1 << overlay::THROTTLE,
    );
    leds[3] = led(
        4,
        4,
        0,
        0,
        u32::from(function::RSSI),
        1 << overlay::THROTTLE,
    );
    leds[4] = led(
        5,
        4,
        0,
        0b000001,
        u32::from(function::FLIGHT_MODE),
        1 << overlay::THROTTLE,
    );
    leds[5] = led(6, 4, 6, 0, u32::from(function::COLOR), 0);
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        set_scheme(c);
        c.ledstrip_aux_channel = AUX as u8;
    });
    for aux in [-1.1f32, -1.0, -0.5, 0.0, 0.5, 1.0, 1.1] {
        // Der Farbton-Versatz der anderen Funktionen gilt auch über 100 %; der Verlauf bei COLOR
        // wird dort negativ, das rechnet der PC anders als der Chip.
        let mut chain = leds;
        if aux.abs() > 1.0 {
            chain[0] = leds[5];
            chain[1] = leds[5];
        }
        set_leds(&fc, &mut cfg, |c| c.ledConfigs = chain);
        let (mut d, extra) = random_inputs(&mut rng);
        d.rc_data[AUX] = aux;
        // apply() prüft, dass throttle_low zu rc_data[3] passt
        d.throttle_low = u8::from(d.rc_data[3] < -0.9);
        apply_led(&fc, &d, &extra);
        let fill = random_strip(&mut rng);
        compare(&fc, &cfg, &d, &extra, &fill, &format!("Hilfskanal {aux}"));
    }
}

/// Betriebsarten: jede einzeln und mehrere zugleich (die erste in `flightModeToLed` gewinnt),
/// Richtungen der LED (keine, eine, mehrere), dazu Scharfzustand und Empfang.
#[test]
fn matches_c_flight_mode() {
    let mut rng = Rng::new(1319);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let mut leds = [0; MAX_LEDS];
    // keine Richtung, Nord, Ost, unten, Nord+unten (Nord zählt), Süd+West
    let directions = [0u32, 0b000001, 0b000010, 0b100000, 0b100001, 0b001100];
    for (i, &dir) in directions.iter().enumerate() {
        leds[i] = led(i as u32 + 1, 5, 0, dir, u32::from(function::FLIGHT_MODE), 0);
    }
    leds[6] = led(7, 5, 0, 0, u32::from(function::ARM_STATE), 0);
    leds[7] = led(8, 5, 0, 0, u32::from(function::RSSI), 0);
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        set_scheme(c);
    });
    let mode_cases: &[(&str, u16)] = &[
        ("keine", 0),
        ("HEADFREE", flight_mode::HEADFREE),
        ("MAG", flight_mode::MAG),
        ("HORIZON", flight_mode::HORIZON),
        ("ANGLE", flight_mode::ANGLE),
        ("HEADFREE+ANGLE", flight_mode::HEADFREE | flight_mode::ANGLE),
        (
            "MAG+HORIZON+ANGLE",
            flight_mode::MAG | flight_mode::HORIZON | flight_mode::ANGLE,
        ),
        ("HORIZON+ANGLE", flight_mode::HORIZON | flight_mode::ANGLE),
        (
            "alle vier",
            flight_mode::HEADFREE | flight_mode::MAG | flight_mode::HORIZON | flight_mode::ANGLE,
        ),
    ];
    for (name, flags) in mode_cases {
        for armed in [false, true] {
            let (mut d, extra) = random_inputs(&mut rng);
            d.flight_mode_flags = *flags;
            d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            d.rssi = if armed { 0 } else { 1023 };
            apply_led(&fc, &d, &extra);
            let fill = random_strip(&mut rng);
            compare(
                &fc,
                &cfg,
                &d,
                &extra,
                &fill,
                &format!("Betriebsart {name}, armed={armed}"),
            );
        }
    }
}

/// Kanal über 100 % (CRSF reicht bis 2012 µs): Der Verlauf rechnet über die Nachbarfarbe hinaus. Wird ein
/// Wert dabei negativ, macht der Chip daraus 0 (`vcvt.u32.f32`); über 255 bleiben die niedrigen Bits.
#[test]
fn fade_beyond_full_stick() {
    let mut rng = Rng::new(1319);
    let (fc, mut cfg) = boot_led(false, |_| {});
    let mut colors = [Hsv::new(0, 0, 0); 16];
    colors[4] = Hsv::new(200, 200, 100);
    colors[5] = Hsv::new(0, 0, 250);
    let mut leds = [0; MAX_LEDS];
    leds[0] = led(
        1,
        4,
        4,
        0,
        u32::from(function::COLOR),
        1 << overlay::THROTTLE,
    );
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        set_colors(c, &colors);
        c.ledstrip_aux_channel = 7;
    });
    let (mut d, extra) = random_inputs(&mut rng);
    for (aux, want) in [
        (0.5f32, Hsv::new(100, 100, 175)),
        (1.0, Hsv::new(0, 0, 250)),
        (1.03125, Hsv::new(0, 0, 254)),
        (1.125, Hsv::new(0, 0, 12)),
    ] {
        d.rc_data[7] = aux;
        let led_input = input(&cfg, &d, &extra, None);
        let mut strip = random_strip(&mut rng);
        apply(&mut strip, &Layout::new(led_input.cfg), &led_input);
        assert_eq!(strip[0], want, "Kanal {aux}");
    }
}
