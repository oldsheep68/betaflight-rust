// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für Rahmen, Seitenleisten und Knüppel
//! (`bf_io::osd::overlay`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::gen_pg::OsdConfig;
use bf_io::data::FlightData;
use bf_io::osd::{item, overlay::Overlay, Element, Input, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};

/// Vordergrund-Elemente der Gruppe.
const FRONT: [u8; 3] = [
    item::STICK_OVERLAY_LEFT,
    item::STICK_OVERLAY_RIGHT,
    item::RC_CHANNELS,
];

/// Hintergrund-Elemente der Gruppe.
const BACK: [u8; 4] = [
    item::CAMERA_FRAME,
    item::HORIZON_SIDEBARS,
    item::STICK_OVERLAY_LEFT,
    item::STICK_OVERLAY_RIGHT,
];

/// Zeichnet `it` an der Lage `pos` = (Darstellung, x, y) so oft in C und in Rust,
/// bis `rendered` zweimal gesetzt war (höchstens 40 Aufrufe), und vergleicht jedes
/// Bild. Danach stehen beide Seiten wieder am Anfang eines Bildes; die Einstellung
/// darf erst dann wechseln.
fn compare(
    fc: &Fc,
    overlay: &mut Overlay,
    input: &Input,
    it: u8,
    background: bool,
    pos: (u8, u8, u8),
    what: &str,
) {
    let (kind, x, y) = pos;
    let mut rendered = 0;
    for call in 0..40 {
        let c = c_element(fc, it, background, kind, x, y).expect("C hat das Element");
        let mut e = Element::new(it, kind, x, y);
        if background {
            overlay.background(&mut e, input);
        } else {
            overlay.draw(&mut e, input);
        }
        assert_eq!(e, c, "{what}: Element {it} Aufruf {call}");
        rendered += u32::from(e.rendered);
        if rendered == 2 {
            return;
        }
    }
    panic!("{what}: Element {it} nach 40 Aufrufen nicht fertig");
}

/// Bringt die statischen Variablen in C an den Anfang eines Bildes: aufrufen, bis
/// `rendered` gesetzt ist; danach beginnt C von vorn, wie `Overlay::new()`.
fn sync(fc: &Fc) {
    for (it, background) in [
        (item::CAMERA_FRAME, true),
        (item::HORIZON_SIDEBARS, true),
        (item::STICK_OVERLAY_LEFT, true),
        (item::RC_CHANNELS, false),
    ] {
        let mut done = false;
        for _ in 0..40 {
            let e = c_element(fc, it, background, 0, 20, 10).expect("C hat das Element");
            if e.rendered {
                done = true;
                break;
            }
        }
        assert!(done, "Element {it} in C nach 40 Aufrufen nicht fertig");
    }
}

/// Setzt den Flugzustand in C, würfelt die übrigen Werte und liest sie so zurück, wie C sie sieht.
fn scene(fc: &Fc, rng: &mut Rng, d: &FlightData) -> Values {
    apply(fc, d);
    random_values(fc, rng)
}

/// 500 zufällige Einstellungen, jedes Element der Gruppe so oft, bis `rendered`
/// zweimal gesetzt war; die Lage wechselt mit, damit Stellen überlaufen.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1338);
    let (fc, mut cfg) = boot_osd(|_| {});
    sync(&fc);
    let mut overlay = Overlay::new();
    // Lage auch 0 und 60, damit Stellen überlaufen
    let positions = [(20u8, 10u8), (0, 0), (60, 60), (0, 60), (60, 0)];
    for round in 0..500u32 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let (d, v) = random_scene(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        let (x, y) = positions[round as usize % positions.len()];
        let pos = ((round % 4) as u8, x, y);
        let what = format!("Runde {round}");
        for it in FRONT {
            compare(&fc, &mut overlay, &input, it, false, pos, &what);
        }
        for it in BACK {
            compare(&fc, &mut overlay, &input, it, true, pos, &what);
        }
    }
}

/// Gezielte Grenzfälle, jeweils gegen C.
#[test]
fn edge_cases() {
    let (fc, mut cfg) = boot_osd(|_| {});
    sync(&fc);
    let mut overlay = Overlay::new();
    let mut rng = Rng::new(1339);
    let mut d = random_data(&mut rng);
    let pos = (0u8, 20u8, 10u8);

    // Alle vier Knüppelbelegungen; Knüppel genau in Mitte, an beiden Enden und
    // darüber hinaus. Vier verschiedene Kanäle, damit sich waagerecht und
    // senkrecht unterscheiden.
    for mode in 1..=4u8 {
        set_osd(&fc, &mut cfg, |c| c.overlay_radio_mode = mode);
        for v in [-2.0f32, -1.1, -1.0, -0.5, 0.0, 0.5, 1.0, 1.1, 2.0] {
            d.rc_data[0] = v;
            d.rc_data[1] = -v;
            d.rc_data[2] = v / 2.0;
            d.rc_data[3] = -v / 2.0;
            d.throttle_low = u8::from(d.rc_data[3] < -0.9); // mincheck 1050
            let values = scene(&fc, &mut rng, &d);
            let input = osd_input(&cfg, &d, &values);
            let what = format!("Modus {mode}, Knüppel {v}");
            for it in [item::STICK_OVERLAY_LEFT, item::STICK_OVERLAY_RIGHT] {
                compare(&fc, &mut overlay, &input, it, false, pos, &what);
            }
        }
    }

    // Rahmen 0x0, 2x2, 30x16, 255x255; constrain auf 2..30 und 2..16.
    for (w, h) in [(0u8, 0u8), (2, 2), (30, 16), (255, 255)] {
        set_osd(&fc, &mut cfg, |c| {
            (c.camera_frame_width, c.camera_frame_height) = (w, h);
        });
        let values = scene(&fc, &mut rng, &d);
        let input = osd_input(&cfg, &d, &values);
        compare(
            &fc,
            &mut overlay,
            &input,
            item::CAMERA_FRAME,
            true,
            pos,
            &format!("Rahmen {w}x{h}"),
        );
    }

    // RC_CHANNELS mit -1: kein Text, der Versatz bleibt auf 0.
    set_osd(&fc, &mut cfg, |c| c.rcChannels = [-1, -1, -1, -1]);
    let values = scene(&fc, &mut rng, &d);
    let input = osd_input(&cfg, &d, &values);
    compare(
        &fc,
        &mut overlay,
        &input,
        item::RC_CHANNELS,
        false,
        pos,
        "rcChannels -1",
    );

    // RC_CHANNELS mit gemischten Kanälen, auch jenseits der vier Knüppel.
    set_osd(&fc, &mut cfg, |c| c.rcChannels = [0, 5, -1, 17]);
    let values = scene(&fc, &mut rng, &d);
    let input = osd_input(&cfg, &d, &values);
    compare(
        &fc,
        &mut overlay,
        &input,
        item::RC_CHANNELS,
        false,
        pos,
        "rcChannels gemischt",
    );
}

/// Höhe mitten im Bild von 16 auf 5 verkleinern: C zählt in dem Fall bis 255
/// weiter (`++i == height` wird nie mehr wahr), Rust beendet die Phase bei `>=`.
/// Das Bild ist nach höchstens 40 Aufrufen fertig; ohne C-Vergleich.
#[test]
fn frame_height_shrinks_mid_image() {
    let mut cfg = test_config();
    let mut rng = Rng::new(1340);
    let d = random_data(&mut rng);
    let v = Values::default();
    {
        let c = cfg.get_mut::<OsdConfig>();
        (c.camera_frame_width, c.camera_frame_height) = (10, 16);
    }
    let mut overlay = Overlay::new();
    let mut calls = 0;
    {
        let input = osd_input(&cfg, &d, &v);
        // Obere Kante, dann sechs Mittelzüge (i = 1 .. 6); danach steht i auf 7.
        for _ in 0..7 {
            let mut e = Element::new(item::CAMERA_FRAME, 0, 20, 10);
            overlay.background(&mut e, &input);
            calls += 1;
            assert!(!e.rendered, "Aufruf {calls} schon fertig");
        }
    }
    // Höhe mitten im Bild verkleinern, jetzt ist i schon über der neuen Höhe.
    cfg.get_mut::<OsdConfig>().camera_frame_height = 5;
    let input = osd_input(&cfg, &d, &v);
    loop {
        let mut e = Element::new(item::CAMERA_FRAME, 0, 20, 10);
        overlay.background(&mut e, &input);
        calls += 1;
        if e.rendered {
            // Untere Kante mit der neuen Höhe und voller Breite
            assert_eq!(e.dy, 4, "Versatz der unteren Kante");
            assert_eq!(e.text.len(), 10, "Breite der unteren Kante");
            break;
        }
        assert!(calls < 40, "Bild nach {calls} Aufrufen nicht fertig");
    }
    assert!(calls <= 40, "Bild erst nach {calls} Aufrufen fertig");
}

/// `overlay_radio_mode` ausserhalb 1 bis 4 verhält sich wie Modus 2. C liest in
/// dem Fall ausserhalb der Tabelle `radioModes`, deshalb gibt es keinen
/// C-Vergleich.
/// Beide Knüppel im Hintergrund abwechselnd aufrufen: Sie teilen sich in C
/// den Zustand (`static` in `osdBackgroundStickOverlay`), also muss jede
/// Zwischenlage gegen C stimmen, nicht nur ein vollständiges Bild.
#[test]
fn stick_background_interleaved() {
    let (fc, cfg) = boot_osd(|_| {});
    sync(&fc);
    let mut overlay = Overlay::new();
    let mut rng = Rng::new(1342);
    let d = random_data(&mut rng);
    let values = scene(&fc, &mut rng, &d);
    let input = osd_input(&cfg, &d, &values);
    let mut rendered = 0;
    for call in 0..40 {
        let it = if call % 2 == 0 {
            item::STICK_OVERLAY_LEFT
        } else {
            item::STICK_OVERLAY_RIGHT
        };
        let c = c_element(&fc, it, true, 0, 20, 10).expect("C hat das Element");
        let mut e = Element::new(it, 0, 20, 10);
        overlay.background(&mut e, &input);
        assert_eq!(e, c, "Aufruf {call}, Element {it}");
        rendered += u32::from(e.rendered);
        if rendered == 2 {
            return;
        }
    }
    panic!("Knüppel nach 40 abwechselnden Aufrufen nicht zweimal fertig");
}

/// Höhe mitten im Bild von 5 auf 16 vergrössern: `++i == height` und `>=`
/// stimmen, weil `i` nur um 1 weiterzählt. Jede Lage gegen C.
#[test]
fn frame_height_increases_mid_image() {
    let (fc, mut cfg) = boot_osd(|_| {});
    set_osd(&fc, &mut cfg, |c| {
        (c.camera_frame_width, c.camera_frame_height) = (10, 5);
    });
    sync(&fc);
    let mut overlay = Overlay::new();
    let mut rng = Rng::new(1343);
    let d = random_data(&mut rng);
    let values = scene(&fc, &mut rng, &d);
    let mut input = osd_input(&cfg, &d, &values);
    let mut rendered = 0;
    for call in 0..40 {
        if call == 3 {
            // Obere Kante und zwei Mittelzüge (i = 1, 2) sind fertig, i steht auf 3.
            set_osd(&fc, &mut cfg, |c| c.camera_frame_height = 16);
            input = osd_input(&cfg, &d, &values);
        }
        let c = c_element(&fc, item::CAMERA_FRAME, true, 0, 20, 10).expect("C hat das Element");
        let mut e = Element::new(item::CAMERA_FRAME, 0, 20, 10);
        overlay.background(&mut e, &input);
        assert_eq!(e, c, "Aufruf {call}");
        rendered += u32::from(e.rendered);
        if rendered == 2 {
            return;
        }
    }
    panic!("Rahmen nach 40 Aufrufen nicht zweimal fertig");
}

#[test]
fn radio_mode_out_of_range() {
    let mut cfg = test_config();
    let mut rng = Rng::new(1341);
    let d = random_data(&mut rng);
    let v = Values::default();
    let mut overlay = Overlay::new();
    let mut draw = |mode: u8| {
        cfg.get_mut::<OsdConfig>().overlay_radio_mode = mode;
        let input = osd_input(&cfg, &d, &v);
        let mut e = Element::new(item::STICK_OVERLAY_LEFT, 0, 20, 10);
        overlay.draw(&mut e, &input);
        e
    };
    let mode2 = draw(2);
    for mode in [0u8, 5, 255] {
        assert_eq!(draw(mode), mode2, "Modus {mode} wie Modus 2");
    }
}
