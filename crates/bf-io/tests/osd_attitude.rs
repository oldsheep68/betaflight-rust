// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für Horizont und Lage (`bf_io::osd::attitude`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_io::data::{arming_flag, sensors, FlightData};
use bf_io::osd::{attitude::Attitude, item, Element, Input, Values};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, random_data};

/// Die Elemente der Gruppe ohne den Horizont, der neun Aufrufe für ein Bild braucht.
const GROUP: [u8; 7] = [
    item::PITCH_ANGLE,
    item::ROLL_ANGLE,
    item::UP_DOWN_REFERENCE,
    item::FLIP_ARROW,
    item::G_FORCE,
    item::CROSSHAIRS,
    item::ANTI_GRAVITY,
];

/// Zeichnet `it` mit `kind` in C und in Rust und vergleicht beide Ergebnisse.
fn compare(fc: &Fc, att: &mut Attitude, input: &Input, it: u8, kind: u8, what: &str) {
    if it == item::UP_DOWN_REFERENCE {
        return compare_up_down(fc, att, input, kind, what);
    }
    let c = c_element(fc, it, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(it, kind, 20, 10);
    att.draw(&mut e, input);
    assert_eq!(e, c, "{what}: Element {it} Kind {kind}");
}

/// UP_DOWN_REFERENCE Sondervergleich: C übergibt `symbol[direction]` als `char *` an `%c`
/// und gibt so das niederwertige Byte der String-Adresse aus statt 'U'/'D' (C-Fund aus
/// T-1336, siehe `up_down_reference_symbol`). Verglichen wird alles, was nicht von der
/// Build-Adresse abhängt; der Text wird gegen das beabsichtigte Zeichen geprüft.
fn compare_up_down(fc: &Fc, att: &mut Attitude, input: &Input, kind: u8, what: &str) {
    let c = c_element(fc, item::UP_DOWN_REFERENCE, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(item::UP_DOWN_REFERENCE, kind, 20, 10);
    att.draw(&mut e, input);
    assert_eq!(e.dx, c.dx, "{what}: dx UP_DOWN_REFERENCE Kind {kind}");
    assert_eq!(e.dy, c.dy, "{what}: dy UP_DOWN_REFERENCE Kind {kind}");
    assert_eq!(e.draw, c.draw, "{what}: draw UP_DOWN_REFERENCE Kind {kind}");
    assert_eq!(
        e.rendered, c.rendered,
        "{what}: rendered UP_DOWN_REFERENCE Kind {kind}"
    );
    assert_eq!(e.attr, c.attr, "{what}: attr UP_DOWN_REFERENCE Kind {kind}");
    assert_eq!(
        e.cells, c.cells,
        "{what}: cells UP_DOWN_REFERENCE Kind {kind}"
    );
    if c.text.is_empty() {
        // Keine Referenz sichtbar: beide Seiten bleiben leer.
        assert_eq!(e.text, c.text, "{what}: Text UP_DOWN_REFERENCE Kind {kind}");
    } else {
        // Referenz sichtbar: C gibt ein Adressbyte aus, Rust das beabsichtigte Zeichen.
        let expected = if input.data.attitude[1] > 0 { "D" } else { "U" };
        assert_eq!(
            e.text.as_bytes(),
            expected.as_bytes(),
            "{what}: Text UP_DOWN_REFERENCE Kind {kind}"
        );
    }
}

/// Den Horizont neunmal hintereinander vergleichen. Stehen beide Seiten vor dem Block auf
/// derselben Spalte, stehen sie danach wieder gleich (nach Spalte 4 beginnt C wieder bei -4).
fn compare_horizon(fc: &Fc, att: &mut Attitude, input: &Input, kind: u8, what: &str) {
    for _ in 0..9 {
        compare(fc, att, input, item::ARTIFICIAL_HORIZON, kind, what);
    }
}

/// Bringt die Spalte des Horizonts in C auf -4: aufrufen, bis `rendered` ein fertiges Bild
/// meldet; das ist der Aufruf auf Spalte 4, danach beginnt C wieder bei -4.
fn sync_horizon(fc: &Fc) {
    for _ in 0..9 {
        let e = c_element(fc, item::ARTIFICIAL_HORIZON, false, 0, 20, 10).expect("Horizont");
        if e.rendered {
            return;
        }
    }
    panic!("Horizont nach neun Aufrufen nicht fertig");
}

/// Setzt den Flugzustand in C, würfelt die übrigen Werte und liest sie so zurück, wie C sie sieht.
fn scene(fc: &Fc, rng: &mut Rng, d: &FlightData) -> Values {
    apply(fc, d);
    random_values(fc, rng)
}

/// 3000 zufällige Zustände, jedes Element der Gruppe mit jeder Darstellung 0 bis 3;
/// den Horizont je neunmal hintereinander.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1336);
    let (fc, mut cfg) = boot_osd(|_| {});
    sync_horizon(&fc);
    let mut att = Attitude::new();
    for round in 0..3000u32 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let (d, v) = random_scene(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Runde {round}");
        for it in GROUP {
            for kind in 0..4u8 {
                compare(&fc, &mut att, &input, it, kind, &what);
            }
        }
        for kind in 0..4u8 {
            compare_horizon(&fc, &mut att, &input, kind, &what);
        }
    }
}

/// Gezielte Grenzfälle, jeweils gegen C.
#[test]
fn edge_cases() {
    let (fc, mut cfg) = boot_osd(|_| {});
    sync_horizon(&fc);
    let mut att = Attitude::new();
    let mut rng = Rng::new(1337);
    let mut d = random_data(&mut rng);
    set_osd(&fc, &mut cfg, |c| {
        (c.ahMaxPitch, c.ahMaxRoll, c.ahInvert) = (20, 40, 0);
    });

    // Roll und Pitch in Schritten von 10 Grad über den ganzen Bereich, mit Pfeil und Horizont.
    // Damit der Pfeil in jeder Lage erscheint: Beschleunigungssensor an, Lage nicht established
    // (also nicht aufrecht) und nicht scharf; dann hängt die Bedingung nur an Roll und Pitch.
    d.sensors |= sensors::ACC;
    d.arming_flags &= !arming_flag::ARMED;
    for roll in (-1800i16..=1800).step_by(100) {
        for pitch in (-900i16..=900).step_by(100) {
            d.attitude = [roll, pitch, 0];
            apply(&fc, &d);
            fc.write("attitudeIsEstablished", false);
            let v = random_values(&fc, &mut rng);
            let input = osd_input(&cfg, &d, &v);
            let what = format!("Roll {roll}, Pitch {pitch}");
            for kind in 0..4u8 {
                compare(&fc, &mut att, &input, item::FLIP_ARROW, kind, &what);
                compare(&fc, &mut att, &input, item::PITCH_ANGLE, kind, &what);
                compare(&fc, &mut att, &input, item::ROLL_ANGLE, kind, &what);
            }
            compare_horizon(&fc, &mut att, &input, 0, &what);
        }
    }

    // ahMaxPitch 0: die Pitch-Skalierung entfällt, der Ausgleich bleibt.
    set_osd(&fc, &mut cfg, |c| c.ahMaxPitch = 0);
    for (roll, pitch) in [
        (0i16, 0i16),
        (100, 500),
        (-100, -500),
        (450, 900),
        (-450, -900),
        (1800, 900),
    ] {
        d.attitude = [roll, pitch, 0];
        let v = scene(&fc, &mut rng, &d);
        let input = osd_input(&cfg, &d, &v);
        compare_horizon(
            &fc,
            &mut att,
            &input,
            0,
            &format!("ahMaxPitch 0, Roll {roll}, Pitch {pitch}"),
        );
    }

    // Umgekehrter Horizont.
    set_osd(&fc, &mut cfg, |c| {
        (c.ahMaxPitch, c.ahMaxRoll, c.ahInvert) = (20, 40, 1);
    });
    for roll in [-1800i16, -450, 0, 450, 1800] {
        for pitch in [-900i16, 0, 900] {
            d.attitude = [roll, pitch, 0];
            let v = scene(&fc, &mut rng, &d);
            let input = osd_input(&cfg, &d, &v);
            compare_horizon(
                &fc,
                &mut att,
                &input,
                0,
                &format!("invertiert, Roll {roll}, Pitch {pitch}"),
            );
        }
    }

    // Winkel -1, 0 und 1 Zehntelgrad: Vorzeichen und Formatgrenze.
    set_osd(&fc, &mut cfg, |c| c.ahInvert = 0);
    for roll in [-1i16, 0, 1] {
        for pitch in [-1i16, 0, 1] {
            d.attitude = [roll, pitch, 0];
            let v = scene(&fc, &mut rng, &d);
            let input = osd_input(&cfg, &d, &v);
            let what = format!("Winkel Roll {roll}, Pitch {pitch}");
            for kind in 0..4u8 {
                compare(&fc, &mut att, &input, item::PITCH_ANGLE, kind, &what);
                compare(&fc, &mut att, &input, item::ROLL_ANGLE, kind, &what);
            }
        }
    }

    // earth_up um die Grenze SINE_25_DEG (0,4226): Zenit und Nadir erscheinen oder nicht.
    // Die Erde-Oben-Zeile von rMat ist Zeile NWU_U = 2; `values` liest sie zurück.
    for (y, z) in [
        (0.0f32, 0.0f32),
        (0.4, 0.4),
        (-0.4, -0.4),
        (0.42, -0.42),
        (0.4226, 0.0),
        (0.4227, 0.0),
        // Genau der C-Wert SINE_25_DEG (0.422618261740699f, gekürzt bitgleich)
        (0.422_618_27, 0.0),
        (-0.4227, 0.0),
        (0.0, 0.4226),
        (0.0, 0.4227),
        (0.0, -0.4227),
        (0.4226, 0.4226),
        (0.4227, 0.4227),
    ] {
        for pitch in [100i16, -100] {
            d.attitude = [0, pitch, 0];
            apply(&fc, &d);
            fc.set_field("rMat.m[2][0]", 0.0);
            fc.set_field("rMat.m[2][1]", f64::from(y));
            fc.set_field("rMat.m[2][2]", f64::from(z));
            let v = values(&fc);
            let input = osd_input(&cfg, &d, &v);
            compare(
                &fc,
                &mut att,
                &input,
                item::UP_DOWN_REFERENCE,
                0,
                &format!("earth_up y {y:?}, z {z:?}, Pitch {pitch}"),
            );
        }
    }

    // Beschleunigung mit Vorzeichen; der Zufall erzeugt nur positive Werte.
    for g in [-3.25f32, -0.04, 0.0, 0.05, 2.5, 19.99] {
        scene(&fc, &mut rng, &d);
        fc.write("osdGForce", g);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        compare(&fc, &mut att, &input, item::G_FORCE, 0, &format!("G {g:?}"));
    }
}

/// F-094: `osdElementUpDownReference` ruft
/// `tfp_sprintf(element->buff, "%c", symbol[direction])` mit `symbol` als `char *[2]` auf.
/// `%c` liest einen `int`, also gibt C das niederwertige Byte der String-Adresse aus
/// (im PC-Vergleichsbau 0x95 für "U", 0x84 für "D" — je nach Build auch anders) statt des
/// Zeichens. Rust zeigt das beabsichtigte 'U'/'D'; ausserhalb der 25-Grad-Grenze ist der
/// Text auf beiden Seiten leer und stimmt mit C überein.
#[test]
fn up_down_reference_symbol() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut att = Attitude::new();
    let mut rng = Rng::new(1338);
    let mut d = random_data(&mut rng);

    // Referenz sichtbar: earth_up innerhalb der Grenze, Nase unten, oben und waagerecht.
    for (pitch, expected) in [(100i16, "D"), (-100, "U"), (0, "U")] {
        d.attitude = [0, pitch, 0];
        apply(&fc, &d);
        fc.set_field("rMat.m[2][0]", 0.0);
        fc.set_field("rMat.m[2][1]", 0.3);
        fc.set_field("rMat.m[2][2]", -0.3);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let mut e = Element::new(item::UP_DOWN_REFERENCE, 0, 20, 10);
        att.draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), expected.as_bytes(), "Pitch {pitch}");
    }

    // Ausserhalb der Grenze bleibt der Text leer; dann stimmt das ganze Element mit C überein.
    d.attitude = [0, 100, 0];
    apply(&fc, &d);
    fc.set_field("rMat.m[2][1]", 0.5);
    fc.set_field("rMat.m[2][2]", 0.0);
    let v = values(&fc);
    let input = osd_input(&cfg, &d, &v);
    compare(
        &fc,
        &mut att,
        &input,
        item::UP_DOWN_REFERENCE,
        0,
        "ausserhalb der Grenze",
    );
}

/// `scale_rangef` liefert an diesen Stellen genau `x.5`: `lrintf` und `rintf` muessen
/// beide auf den geraden Nachbarwert runden. Die Zufallswerte treffen solche Stellen nie.
#[test]
fn up_down_rounding_ties() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1336);
    let mut d = random_data(&mut rng);
    let mut att = Attitude::default();
    // Pitch positiv: psiB = earth_up[1], thetaB = earth_up[2]; negativ: beide negiert.
    for (y, z, pitch) in [
        (0.140_249_67, 0.049_087_39, 100i16),
        (0.196_349_55, 0.147_262_16, 100),
        (-0.196_349_55, -0.147_262_16, 100),
        (0.420_749_01, 0.245_436_92, 100),
        (-0.420_749_01, -0.343_611_69, 100),
        (-0.140_249_67, -0.049_087_39, -100),
        (0.196_349_55, 0.147_262_16, -100),
        (-0.196_349_55, -0.147_262_16, -100),
    ] {
        d.attitude[1] = pitch;
        apply(&fc, &d);
        fc.set_field("rMat.m[2][1]", y);
        fc.set_field("rMat.m[2][2]", z);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        compare_up_down(
            &fc,
            &mut att,
            &input,
            0,
            &format!("Grenzrundung y {y}, z {z}, Pitch {pitch}"),
        );
    }
}

/// `small_angle` um die Grenze 180: nur mit aufrechtem Kopter und aktivem CrashFlip
/// entscheidet der Wert, ob der Pfeil erscheint.
#[test]
fn crash_flip_small_angle_boundary() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1336);
    let mut d = random_data(&mut rng);
    let mut v = scene(&fc, &mut rng, &d);
    // Aufrecht: kein Beschleunigungssensor. CrashFlip aktiv, nicht scharf.
    d.sensors &= !sensors::ACC;
    d.arming_flags &= !arming_flag::ARMED;
    d.attitude = [900, 100, 0];
    for small in [179u8, 180, 181] {
        v.small_angle = small;
        // SAFETY: Aufbau und Groesse wie in `random_values` geprueft.
        unsafe { fc.func::<extern "C" fn(*const Values)>("bf_osd_apply")(&v) };
        apply(&fc, &d);
        fc.write("core.c:crashFlipModeActive", true);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let mut att = Attitude::default();
        compare(
            &fc,
            &mut att,
            &input,
            item::FLIP_ARROW,
            0,
            &format!("small_angle {small}, aufrecht"),
        );
    }
}
