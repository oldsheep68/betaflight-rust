// SPDX-License-Identifier: GPL-3.0-or-later
//! Freigabe des Motortests: Sperrung, Grenzen, Zeitgrenze und Ablehnung
//! (T-1712, REQ-MOT-002).

use bf_fw_stm32::motor_test::{MotorTest, MAX_MS, MAX_VALUE};

const ZERO: [f32; 8] = [0.0; 8];

#[test]
fn locked_after_new() {
    let mut test = MotorTest::new();
    assert!(!test.active());
    assert_eq!(test.values(0), ZERO);
    assert_eq!(test.values(100_000), ZERO);
}

#[test]
fn rejects_bad_motor_and_value() {
    let mut test = MotorTest::new();
    for (motor, value) in [
        (0u8, 100u16),
        (5, 100),
        (1, 47),
        (1, 201),
        (1, 0),
        (1, MAX_VALUE + 1),
        (u8::MAX, 100),
    ] {
        assert!(!test.start(motor, value, 0), "Motor {motor}, Wert {value}");
        assert!(!test.active());
        assert_eq!(test.values(0), ZERO);
    }
}

#[test]
fn rejected_start_stops_running_test() {
    let mut test = MotorTest::new();
    assert!(test.start(2, 100, 0));
    assert!(test.active());
    assert_eq!(test.values(0)[1], 100.0);
    // Wert 47 während des Laufs: abgelehnt und gestoppt
    assert!(!test.start(2, 47, 10));
    assert!(!test.active());
    assert_eq!(test.values(10), ZERO);
    // Auch Motor 5 stoppt den Lauf
    assert!(test.start(1, 100, 20));
    assert!(!test.start(5, 100, 30));
    assert!(!test.active());
    assert_eq!(test.values(30), ZERO);
}

#[test]
fn only_chosen_motor_has_value() {
    let mut test = MotorTest::new();
    assert!(test.start(3, 150, 100));
    let values = test.values(100);
    assert_eq!(values[2], 150.0);
    for (index, value) in values.iter().enumerate() {
        if index != 2 {
            assert_eq!(*value, 0.0, "Index {index}");
        }
    }
    // Wechsel auf einen anderen Motor
    assert!(test.start(1, 48, 200));
    let values = test.values(200);
    assert_eq!(values[0], 48.0);
    assert_eq!(values[2], 0.0);
    // Grenzwerte
    assert!(test.start(4, MAX_VALUE, 300));
    assert_eq!(test.values(300)[3], f32::from(MAX_VALUE));
}

#[test]
fn active_at_max_ms_and_expired_after() {
    let mut test = MotorTest::new();
    assert!(test.start(1, 100, 1000));
    // Bei genau 2000 ms noch aktiv
    let values = test.values(1000 + MAX_MS);
    assert_eq!(values[0], 100.0);
    assert!(test.active());
    // Bei 2001 ms 0 und gesperrt
    assert_eq!(test.values(1000 + MAX_MS + 1), ZERO);
    assert!(!test.active());
    // Bleibt 0, auch weit danach und über den Überlauf hinweg
    assert_eq!(test.values(1000 + MAX_MS + 60_000), ZERO);
    assert_eq!(test.values(5), ZERO);
    assert!(!test.active());
}

#[test]
fn expires_across_now_ms_wraparound() {
    let mut test = MotorTest::new();
    let start = u32::MAX - 1000;
    assert!(test.start(2, 75, start));
    // 2000 ms später (now_ms ist übergelaufen): noch aktiv
    let values = test.values(start.wrapping_add(MAX_MS));
    assert_eq!(values[1], 75.0);
    assert!(test.active());
    // 2001 ms später: abgelaufen
    assert_eq!(test.values(start.wrapping_add(MAX_MS + 1)), ZERO);
    assert!(!test.active());
    // Ein späterer Überlauf lässt den Test nicht wieder aufleben
    assert_eq!(
        test.values(start.wrapping_add(MAX_MS + 1).wrapping_add(u32::MAX)),
        ZERO
    );
}

#[test]
fn new_command_extends_running_test() {
    let mut test = MotorTest::new();
    assert!(test.start(1, 100, 0));
    // 1500 ms später ein neuer Befehl mit anderem Wert
    assert!(test.start(1, 120, 1500));
    // 2000 ms nach dem ersten, aber nur 500 ms nach dem zweiten: aktiv
    assert_eq!(test.values(2000)[0], 120.0);
    assert!(test.active());
    // 2001 ms nach dem zweiten Befehl: abgelaufen
    assert_eq!(test.values(1500 + MAX_MS + 1), ZERO);
    assert!(!test.active());
}

#[test]
fn stop_clears_immediately() {
    let mut test = MotorTest::new();
    assert!(test.start(4, 200, 0));
    assert_eq!(test.values(0)[3], 200.0);
    test.stop();
    assert!(!test.active());
    assert_eq!(test.values(0), ZERO);
    assert_eq!(test.values(100), ZERO);
    // Ein neuer Auftrag nach `stop` läuft wieder
    assert!(test.start(4, 200, 200));
    assert!(test.active());
    assert_eq!(test.values(200)[3], 200.0);
}

#[test]
fn new_start_after_expiry_revives() {
    // Vertrag: nach Ablauf dauerhaft 0, bis `start` neu kommt.
    let mut test = MotorTest::new();
    assert!(test.start(1, 100, 0));
    assert_eq!(test.values(MAX_MS + 1), ZERO);
    assert!(!test.active());
    assert!(test.start(2, 60, MAX_MS + 2));
    assert!(test.active());
    assert_eq!(test.values(MAX_MS + 2)[1], 60.0);
}

#[test]
fn constants_match_contract() {
    assert_eq!(MAX_VALUE, 200);
    assert_eq!(MAX_MS, 2000);
}
