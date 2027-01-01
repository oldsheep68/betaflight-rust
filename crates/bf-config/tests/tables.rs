// SPDX-License-Identifier: GPL-3.0-or-later
//! Stichproben der erzeugten Tabellen gegen die CLI-Ausgabe des Originals auf demselben Board.
use bf_config::gen_tables::*;

#[test]
fn samples() {
    assert_eq!(FEATURE_NAMES[3], "RX_SERIAL");
    assert_eq!(MIXER_NAMES[2], "QUADX");
    let quad = MIXERS[3].motors;
    assert_eq!(quad.len(), 4);
    assert_eq!(
        quad[0],
        MotorMix {
            throttle: 1.0,
            roll: -1.0,
            pitch: 1.0,
            yaw: -1.0
        }
    );
    assert_eq!((BOXES[0].name, BOXES[0].permanent_id), ("ARM", 0));
    // timer B00 AF2: TIM3 CH3
    assert!(TIMER_HW
        .iter()
        .any(|t| (t.tag, t.tim, t.channel, t.af) == (0x20, 3, 8, 2)));
    assert_eq!(TIMER_HW.len(), 70);
    assert_eq!(RESOURCES.len(), 41);
}
