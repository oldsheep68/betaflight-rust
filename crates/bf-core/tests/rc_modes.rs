// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc_modes.c
//! T-900: Betriebsarten aus den Schalterstellungen gegen den C-Code, bitgleich.

use bf_config::gen_pg::ModeActivationConditions;
use bf_core::rc_modes::{
    is_linked, is_present, range_active, remove, Conditions, Modes, MODELOGIC_AND, MODELOGIC_OR,
};
use bf_flight::shared::BOX_COUNT;
use bf_flight::shared::{feature, mode_step_to_norm, Shared};
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
    fn bit(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

fn zero_mac() -> ModeActivationConditions {
    ModeActivationConditions {
        modeId: 0,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 0,
        modeLogic: 0,
        linkedTo: 0,
    }
}

fn encode(c: &Conditions) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(120);
    for mac in c.iter() {
        bytes.push(mac.modeId);
        bytes.push(mac.auxChannelIndex);
        bytes.push(mac.range_startStep);
        bytes.push(mac.range_endStep);
        bytes.push(mac.modeLogic);
        bytes.push(mac.linkedTo);
    }
    bytes
}

fn make_conditions(rng: &mut Rng) -> Conditions {
    let mut cond = [zero_mac(); 20];
    for i in 0..20 {
        // Duplikate: gelegentlich eine frühere Zeile kopieren.
        let duplicate = if i > 0 && rng.byte() < 40 {
            cond.get(i - rng.range(1, i as u32) as usize).copied()
        } else {
            None
        };
        let Some(mac) = cond.get_mut(i) else {
            continue;
        };
        if let Some(prev) = duplicate {
            *mac = prev;
            continue;
        }
        mac.modeId = rng.range(0, 50) as u8;
        mac.auxChannelIndex = rng.range(0, 13) as u8;
        mac.range_startStep = rng.range(0, 48) as u8;
        mac.range_endStep = rng.range(0, 48) as u8;
        mac.modeLogic = rng.range(0, 1) as u8;
        if rng.byte() < 30 {
            // Verknüpfung auf eine gültige Betriebsart (0 = ARM, also nie verknüpft).
            mac.linkedTo = rng.range(1, 50) as u8;
        }
    }
    // Sticky-Betriebsarten gelegentlich erzwingen: PARALYZE (35), BLACKBOXERASE (27).
    if rng.bit() {
        if let Some(mac) = cond.get_mut(0) {
            mac.modeId = 35;
        }
    }
    if rng.bit() {
        if let Some(mac) = cond.get_mut(1) {
            mac.modeId = 27;
        }
    }
    cond
}

fn channel_value(rng: &mut Rng) -> f32 {
    // Oft exakt auf einer Schrittgrenze, sonst zufällig in -1..1.
    if rng.byte() < 50 {
        mode_step_to_norm(rng.range(0, 48) as u8)
    } else {
        -1.0 + (self_f32(rng) * 2.0)
    }
}

fn self_f32(rng: &mut Rng) -> f32 {
    rng.next() as f32 / 18446744073709551616.0
}

/// 3000 Zuordnungen, je 20 Kanalstellungen: `rcModeActivationMask` und
/// `airmodeEnabled` gegen den C-Code.
#[test]
fn update_matches_c() {
    let mut rng = Rng(0x900);
    for trial in 0..3000 {
        let cond = make_conditions(&mut rng);
        let fc = Fc::new();
        fc.boot(&test_config());
        assert!(
            fc.set_pg(41, &encode(&cond)),
            "Trial {trial}: Zuordnung setzen"
        );
        fc.call("analyzeModeActivationConditions");
        let mut modes = Modes::new(&cond);
        let mut sh = Shared::new();
        let mut features = fc.read::<u32>("runtimeFeatureMask");
        if rng.bit() {
            features ^= feature::AIRMODE;
            fc.write("runtimeFeatureMask", features);
        }
        sh.features = features;
        for step in 0..20 {
            let now_us = (step * 300_000) as u32;
            fc.set_time(u64::from(now_us));
            let rc_data: [f32; 18] = std::array::from_fn(|_| channel_value(&mut rng));
            fc.write("rcData", rc_data);
            fc.call("updateActivatedModes");
            sh.rc_data = rc_data;
            modes.update(now_us, &mut sh, &cond);
            let c_mask = fc.read::<u64>("rcModeActivationMask");
            assert_eq!(
                c_mask, sh.boxes.0,
                "Trial {trial}, Stellung {step}: rcModeActivationMask"
            );
            // SAFETY: Signatur aus fc/rc_modes.c:98.
            let c_airmode = unsafe { fc.func::<extern "C" fn() -> bool>("isAirmodeEnabled")() };
            assert_eq!(
                c_airmode, sh.airmode,
                "Trial {trial}, Stellung {step}: airmodeEnabled"
            );
        }
    }
}

/// `removeModeActivationCondition` gegen die Gruppenbytes.
#[test]
fn remove_matches_c() {
    let mut rng = Rng(0x900123);
    for trial in 0..200 {
        let mut cond = make_conditions(&mut rng);
        let id = rng.range(0, 50) as u8;
        let fc = Fc::new();
        fc.boot(&test_config());
        assert!(
            fc.set_pg(41, &encode(&cond)),
            "Trial {trial}: Zuordnung setzen"
        );
        // SAFETY: Signatur aus fc/rc_modes.c:232; `boxId_e` wird als `int` übergeben.
        let remove_c = unsafe { fc.func::<extern "C" fn(i32)>("removeModeActivationCondition") };
        remove_c(i32::from(id));
        remove(&mut cond, id);
        let c_pg = fc.pg(41).unwrap();
        assert_eq!(
            &c_pg,
            &encode(&cond),
            "Trial {trial}: Gruppenbytes nach Entfernen von {id}"
        );
        // Nach dem Entfernen darf keine Zeile mit dieser `modeId` mehr da sein.
        assert!(!is_present(&cond, id), "Trial {trial}: {id} noch vorhanden");
        assert!(!is_linked(&cond, id), "Trial {trial}: {id} noch verknüpft");
    }
}

fn single_row(mode_id: u8, start: u8, end: u8, logic: u8, aux: u8, linked: u8) -> Conditions {
    let mut c = [zero_mac(); 20];
    c[0] = ModeActivationConditions {
        modeId: mode_id,
        auxChannelIndex: aux,
        range_startStep: start,
        range_endStep: end,
        modeLogic: logic,
        linkedTo: linked,
    };
    c
}

fn step_compare(
    fc: &Fc,
    modes: &mut Modes,
    sh: &mut Shared,
    cond: &Conditions,
    now_us: u32,
    value: f32,
) {
    fc.set_time(u64::from(now_us));
    let rc_data = [value; 18];
    fc.write("rcData", rc_data);
    fc.call("updateActivatedModes");
    sh.rc_data = rc_data;
    sh.features = fc.read::<u32>("runtimeFeatureMask");
    modes.update(now_us, sh, cond);
    assert_eq!(
        fc.read::<u64>("rcModeActivationMask"),
        sh.boxes.0,
        "Maske bei {now_us} mit Wert {value}"
    );
    // SAFETY: Signatur aus fc/rc_modes.c:98.
    let c_airmode = unsafe { fc.func::<extern "C" fn() -> bool>("isAirmodeEnabled")() };
    assert_eq!(
        c_airmode, sh.airmode,
        "airmode bei {now_us} mit Wert {value}"
    );
}

fn boot_with(fc: &Fc, cond: &Conditions, modes: &mut Modes) {
    fc.boot(&test_config());
    assert!(fc.set_pg(41, &encode(cond)), "Zuordnung setzen");
    fc.call("analyzeModeActivationConditions");
    *modes = Modes::new(cond);
}

/// Genau `STICKY_MODE_BOOT_DELAY_US` (5.000.000), nicht Vielfache von 300.000 wie im Zufallstest.
#[test]
fn sticky_boot_delay_boundary_matches_c() {
    let cond = single_row(27, 24, 48, MODELOGIC_OR, 0, 0); // BlackboxErase, aktiv g.d.w. Wert >= 0
    let fc = Fc::new();
    let mut modes = Modes::new(&cond);
    boot_with(&fc, &cond, &mut modes);
    let mut sh = Shared::new();
    step_compare(&fc, &mut modes, &mut sh, &cond, 4_999_999, -1.0);
    step_compare(&fc, &mut modes, &mut sh, &cond, 4_999_999, 0.0);
    assert_eq!(
        sh.boxes.0, 0,
        "vor der Grenze darf die dauerhafte Zeile nicht wirken"
    );
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, -1.0);
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, 0.0);
    assert_eq!(
        sh.boxes.0,
        1 << 27,
        "nach der Grenze muss die Zeile normal wirken"
    );
}

/// Paralyze bleibt dauerhaft an, sobald sie einmal an war.
#[test]
fn paralyze_latch_forever_matches_c() {
    let cond = single_row(35, 24, 48, MODELOGIC_OR, 0, 0); // Paralyze
    let fc = Fc::new();
    let mut modes = Modes::new(&cond);
    boot_with(&fc, &cond, &mut modes);
    let mut sh = Shared::new();
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, -1.0);
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, 0.0);
    assert_eq!(
        sh.boxes.0,
        1 << 35,
        "Paralyze muss nach der Freigabe an sein"
    );
    step_compare(&fc, &mut modes, &mut sh, &cond, 6_000_000, -1.0);
    assert_eq!(
        sh.boxes.0,
        1 << 35,
        "Paralyze muss trotz inaktivem Bereich an bleiben"
    );
}

/// `analyze` darf `stickyModesEverDisabled` nicht zurücksetzen.
#[test]
fn analyze_preserves_sticky_state_matches_c() {
    let cond = single_row(27, 24, 48, MODELOGIC_OR, 0, 0);
    let fc = Fc::new();
    let mut modes = Modes::new(&cond);
    boot_with(&fc, &cond, &mut modes);
    let mut sh = Shared::new();
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, -1.0);
    fc.call("analyzeModeActivationConditions");
    modes.analyze(&cond);
    step_compare(&fc, &mut modes, &mut sh, &cond, 5_000_000, 0.0);
    assert_eq!(
        sh.boxes.0,
        1 << 27,
        "Freigabe muss über erneutes analyze erhalten bleiben"
    );
}

/// Ohne erneutes `analyze` gilt die alte Einteilung, auch wenn die Gruppe schon geändert ist.
#[test]
fn update_uses_cached_analysis_matches_c() {
    let linked = single_row(1, 24, 48, MODELOGIC_OR, 0, 2);
    let normal = single_row(1, 24, 48, MODELOGIC_OR, 0, 0);
    let fc = Fc::new();
    let mut modes = Modes::new(&linked);
    boot_with(&fc, &linked, &mut modes);
    let mut sh = Shared::new();
    step_compare(&fc, &mut modes, &mut sh, &linked, 0, 0.0);
    assert_eq!(sh.boxes.0, 0, "verknüpfte Zeile ohne aktives Ziel");
    assert!(
        fc.set_pg(41, &encode(&normal)),
        "Gruppe ohne erneutes analyze ändern"
    );
    // C liest die neue Zeile, aber die alte Einteilung; Rust muss dasselbe tun.
    step_compare(&fc, &mut modes, &mut sh, &normal, 0, 0.0);
    assert_eq!(
        sh.boxes.0, 0,
        "alte Einteilung (verknüpft) muss erhalten bleiben"
    );
    fc.call("analyzeModeActivationConditions");
    modes.analyze(&normal);
    step_compare(&fc, &mut modes, &mut sh, &normal, 0, 0.0);
    assert_eq!(
        sh.boxes.0,
        1 << 1,
        "nach analyze muss die normale Zeile wirken"
    );
}

fn make_conditions_wide(rng: &mut Rng) -> Conditions {
    let mut c = [zero_mac(); 20];
    for item in &mut c {
        *item = ModeActivationConditions {
            modeId: rng.range(0, 50) as u8,
            auxChannelIndex: rng.range(0, 13) as u8,
            range_startStep: rng.range(0, 255) as u8,
            range_endStep: rng.range(0, 255) as u8,
            modeLogic: rng.range(0, 255) as u8,
            linkedTo: if rng.byte() < 30 {
                rng.range(1, 50) as u8
            } else {
                0
            },
        };
    }
    c[0].modeId = if rng.bit() { 35 } else { 27 };
    c[1].modeId = if rng.bit() { 35 } else { 27 };
    c
}

/// Steps über 48 und `modeLogic` über 1: C rechnet weiter, nur `MODELOGIC_AND` ist AND.
#[test]
fn wide_values_match_c() {
    let mut rng = Rng(0x900222);
    for trial in 0..300 {
        let cond = make_conditions_wide(&mut rng);
        let fc = Fc::new();
        fc.boot(&test_config());
        assert!(
            fc.set_pg(41, &encode(&cond)),
            "Trial {trial}: Zuordnung setzen"
        );
        fc.call("analyzeModeActivationConditions");
        let mut modes = Modes::new(&cond);
        let mut sh = Shared::new();
        sh.features = fc.read::<u32>("runtimeFeatureMask");
        for step in 0..10 {
            let now_us = (step * 600_000) as u32;
            fc.set_time(u64::from(now_us));
            let rc_data: [f32; 18] = std::array::from_fn(|_| channel_value(&mut rng));
            fc.write("rcData", rc_data);
            fc.call("updateActivatedModes");
            sh.rc_data = rc_data;
            modes.update(now_us, &mut sh, &cond);
            assert_eq!(
                fc.read::<u64>("rcModeActivationMask"),
                sh.boxes.0,
                "Trial {trial}, Stellung {step}"
            );
            // SAFETY: Signatur aus fc/rc_modes.c:98.
            let c_airmode = unsafe { fc.func::<extern "C" fn() -> bool>("isAirmodeEnabled")() };
            assert_eq!(
                c_airmode, sh.airmode,
                "Trial {trial}, Stellung {step}: airmode"
            );
        }
    }
}

/// `is_present`/`is_linked` für alle Ids, auch mit Steps über 48 und Logic über 1.
#[test]
fn is_present_and_linked_match_c() {
    let mut rng = Rng(0x900333);
    for trial in 0..200 {
        let mut cond = [zero_mac(); 20];
        for item in &mut cond {
            *item = ModeActivationConditions {
                modeId: rng.range(0, 63) as u8,
                auxChannelIndex: rng.range(0, 255) as u8,
                range_startStep: rng.range(0, 255) as u8,
                range_endStep: rng.range(0, 255) as u8,
                modeLogic: rng.range(0, 255) as u8,
                linkedTo: rng.range(0, 63) as u8,
            };
        }
        let fc = Fc::new();
        fc.boot(&test_config());
        assert!(
            fc.set_pg(41, &encode(&cond)),
            "Trial {trial}: Zuordnung setzen"
        );
        for id in 0..64 {
            // SAFETY: Signaturen aus fc/rc_modes.c:206, 219; `boxId_e` wird als `int` übergeben.
            let c_present = unsafe {
                fc.func::<extern "C" fn(i32) -> bool>("isModeActivationConditionPresent")(id)
            };
            let c_linked = unsafe {
                fc.func::<extern "C" fn(i32) -> bool>("isModeActivationConditionLinked")(id)
            };
            assert_eq!(
                is_present(&cond, id as u8),
                c_present,
                "Trial {trial}, Id {id}: present"
            );
            assert_eq!(
                is_linked(&cond, id as u8),
                c_linked,
                "Trial {trial}, Id {id}: linked"
            );
        }
    }
}

/// Deterministische `remove`-Muster: Läufe am Anfang, in der Mitte, am Ende, interleaved, Id 0, fehlende Id.
#[test]
fn remove_deterministic_patterns_match_c() {
    let patterns: &[(&[u8], u8)] = &[
        (&[5; 20], 5),
        (
            &[
                5, 5, 5, 1, 2, 3, 5, 5, 4, 5, 5, 5, 6, 7, 8, 9, 10, 11, 12, 13,
            ],
            5,
        ),
        (
            &[1, 2, 3, 4, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5],
            5,
        ),
        (
            &[5, 1, 5, 2, 5, 3, 5, 4, 5, 6, 5, 7, 5, 8, 5, 9, 5, 10, 5, 11],
            5,
        ),
        (
            &[0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 0, 9, 0],
            0,
        ),
        (
            &[
                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
            ],
            50,
        ),
    ];
    for (pattern, id) in patterns {
        let mut cond = [zero_mac(); 20];
        for (i, mode_id) in pattern.iter().enumerate() {
            cond[i] = ModeActivationConditions {
                modeId: *mode_id,
                auxChannelIndex: i as u8,
                range_startStep: 0,
                range_endStep: 48,
                modeLogic: MODELOGIC_OR,
                linkedTo: 0,
            };
        }
        let fc = Fc::new();
        fc.boot(&test_config());
        assert!(fc.set_pg(41, &encode(&cond)), "Muster setzen");
        // SAFETY: Signatur aus fc/rc_modes.c:232; `boxId_e` wird als `int` übergeben.
        let remove_c = unsafe { fc.func::<extern "C" fn(i32)>("removeModeActivationCondition") };
        for _ in 0..2 {
            remove_c(i32::from(*id));
            remove(&mut cond, *id);
            assert_eq!(
                fc.pg(41).unwrap(),
                encode(&cond),
                "Muster {pattern:?}, Id {id}"
            );
        }
    }
}

/// Schutz aus der Vorgabe: Kanal über 17 und Ids ab `BOX_COUNT` dürfen nicht paniken und werden übersprungen.
#[test]
fn out_of_range_rows_do_not_panic() {
    let mut sh = Shared::new();
    sh.rc_data = [1.0; 18];
    assert!(
        range_active(
            &sh,
            &single_row(1, 0, 48, MODELOGIC_OR, 13, 0)
                .into_iter()
                .next()
                .unwrap()
        ),
        "Kanal 17 muss aktiv sein"
    );
    assert!(
        !range_active(
            &sh,
            &single_row(1, 0, 48, MODELOGIC_OR, 14, 0)
                .into_iter()
                .next()
                .unwrap()
        ),
        "Kanal 18 muss inaktiv sein"
    );
    assert!(
        !range_active(
            &sh,
            &single_row(1, 0, 48, MODELOGIC_OR, 255, 0)
                .into_iter()
                .next()
                .unwrap()
        ),
        "Kanal 255 muss inaktiv sein"
    );
    let mut cond = [zero_mac(); 20];
    cond[0] = ModeActivationConditions {
        modeId: 51,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[1] = ModeActivationConditions {
        modeId: 200,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[2] = ModeActivationConditions {
        modeId: 1,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 51,
    };
    cond[3] = ModeActivationConditions {
        modeId: 200,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 200,
    };
    cond[4] = ModeActivationConditions {
        modeId: 35,
        auxChannelIndex: 255,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    let mut modes = Modes::new(&cond);
    modes.update(6_000_000, &mut sh, &cond);
    assert_eq!(sh.boxes.0, 0, "ausserhalb der Vorgabe übersprungene Zeilen");
}

/// Zwei OR-Zeilen für dieselbe Betriebsart: eine aktive genügt. AND würde
/// bei einer inaktiven Zeile abschalten. Die Konstanten selbst sind Vertrag
/// (`rc_modes.h:92`).
#[test]
fn or_logic_requires_any_active_row_matches_c() {
    assert_eq!(MODELOGIC_OR, 0, "MODELOGIC_OR muss 0 sein");
    assert_eq!(MODELOGIC_AND, 1, "MODELOGIC_AND muss 1 sein");
    let mut cond = [zero_mac(); 20];
    cond[0] = ModeActivationConditions {
        modeId: 1,
        auxChannelIndex: 0,
        range_startStep: 24,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[1] = ModeActivationConditions {
        modeId: 1,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 24,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    let fc = Fc::new();
    let mut modes = Modes::new(&cond);
    boot_with(&fc, &cond, &mut modes);
    let mut sh = Shared::new();
    // Wert 0.0: Zeile 0 aktiv, Zeile 1 inaktiv (0 < Schritt 24 falsch).
    step_compare(&fc, &mut modes, &mut sh, &cond, 0, 0.0);
    assert_eq!(sh.boxes.0, 1 << 1, "OR: eine aktive Zeile genügt");
    // Wert -1.0: Zeile 0 inaktiv, Zeile 1 aktiv.
    step_compare(&fc, &mut modes, &mut sh, &cond, 0, -1.0);
    assert_eq!(sh.boxes.0, 1 << 1, "OR: die andere Zeile genügt");
}

/// Zeile, deren einziges von null abweichendes Feld `range_endStep` ist:
/// sie ist konfiguriert (C: `memcmp` gegen null Zeile) und ihr Bereich
/// (Anfang 0 offen, Ende 48 offen) ist aktiv.
#[test]
fn end_step_only_row_is_configured_matches_c() {
    let cond = single_row(0, 0, 48, MODELOGIC_OR, 0, 0);
    let fc = Fc::new();
    let mut modes = Modes::new(&cond);
    boot_with(&fc, &cond, &mut modes);
    let mut sh = Shared::new();
    step_compare(&fc, &mut modes, &mut sh, &cond, 0, 0.0);
    assert_eq!(sh.boxes.0, 1, "Zeile nur mit Endschritt muss wirken");
    step_compare(&fc, &mut modes, &mut sh, &cond, 0, -1.0);
    assert_eq!(
        sh.boxes.0, 1,
        "Zeile nur mit Endschritt muss bei jedem Wert wirken"
    );
}

/// `is_present`: `startStep == endStep` ist nicht brauchbar (`<`, nicht `<=`),
/// eine Verknüpfung macht die Zeile trotzdem vorhanden.
#[test]
fn is_present_requires_start_before_end_matches_c() {
    let mut cond = [zero_mac(); 20];
    cond[0] = ModeActivationConditions {
        modeId: 5,
        auxChannelIndex: 0,
        range_startStep: 24,
        range_endStep: 24,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[1] = ModeActivationConditions {
        modeId: 6,
        auxChannelIndex: 0,
        range_startStep: 24,
        range_endStep: 24,
        modeLogic: MODELOGIC_OR,
        linkedTo: 2,
    };
    cond[2] = ModeActivationConditions {
        modeId: 7,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[3] = ModeActivationConditions {
        modeId: 8,
        auxChannelIndex: 0,
        range_startStep: 48,
        range_endStep: 0,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    let fc = Fc::new();
    fc.boot(&test_config());
    assert!(fc.set_pg(41, &encode(&cond)), "Zuordnung setzen");
    for id in [5, 6, 7, 8] {
        // SAFETY: Signaturen aus fc/rc_modes.c:206, 219; `boxId_e` wird als `int` übergeben.
        let c_present = unsafe {
            fc.func::<extern "C" fn(i32) -> bool>("isModeActivationConditionPresent")(i32::from(id))
        };
        let c_linked = unsafe {
            fc.func::<extern "C" fn(i32) -> bool>("isModeActivationConditionLinked")(i32::from(id))
        };
        assert_eq!(is_present(&cond, id), c_present, "Id {id}: present");
        assert_eq!(is_linked(&cond, id), c_linked, "Id {id}: linked");
    }
    assert!(
        !is_present(&cond, 5),
        "start == end ohne Verknüpfung ist nicht vorhanden"
    );
    assert!(
        is_present(&cond, 6),
        "start == end mit Verknüpfung ist vorhanden"
    );
    assert!(is_present(&cond, 7), "start < end ist vorhanden");
    assert!(!is_present(&cond, 8), "start > end ist nicht vorhanden");
}

/// Verknüpfte Zeile mit `modeId` ab `BOX_COUNT` oder `linkedTo` ab
/// `BOX_COUNT` wird übersprungen (`||`, nicht `&&`): erstere würde sonst
/// Bit 51 setzen, weil die Ziel-Betriebsart 1 aktiv ist.
#[test]
fn linked_out_of_range_guard_skips_row() {
    assert_eq!(BOX_COUNT, 51);
    let mut cond = [zero_mac(); 20];
    cond[0] = ModeActivationConditions {
        modeId: 1,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 0,
    };
    cond[1] = ModeActivationConditions {
        modeId: 51,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 1,
    };
    cond[2] = ModeActivationConditions {
        modeId: 1,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 48,
        modeLogic: MODELOGIC_OR,
        linkedTo: 51,
    };
    let mut sh = Shared::new();
    sh.rc_data = [1.0; 18];
    let mut modes = Modes::new(&cond);
    modes.update(0, &mut sh, &cond);
    assert_eq!(
        sh.boxes.0,
        1 << 1,
        "verknüpfte Zeilen ab BOX_COUNT müssen übersprungen werden"
    );
}
