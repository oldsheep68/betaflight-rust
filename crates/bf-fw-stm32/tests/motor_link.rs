// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c und src/main/io/beeper.c
//! Aufträge des Flugreglers an die Motorausgabe und Vorrang vor dem Motortest.

use bf_core::arm::ArmEvent;
use bf_core::flight::Order;
use bf_fw_stm32::motor_link::{action, select, MotorAction};
use bf_fw_stm32::motor_test::{MotorTest, MAX_MS};

/// Befehlsnummern aus src/main/drivers/dshot_command.h
#[test]
fn orders_become_commands() {
    for (order, want) in [
        (Order::Arm(ArmEvent::SpinDirection { reversed: false }), 20),
        (Order::Arm(ArmEvent::SpinDirection { reversed: true }), 21),
        (Order::Arm(ArmEvent::EnableEdt), 13),
        (Order::DshotBeacon { tone: 1 }, 1),
        (Order::DshotBeacon { tone: 5 }, 5),
    ] {
        assert_eq!(
            action(&order),
            Some(MotorAction::Command(want)),
            "{order:?}"
        );
    }
    assert_eq!(
        action(&Order::Arm(ArmEvent::CleanTelemetry)),
        Some(MotorAction::CleanTelemetry)
    );
}

/// 6 bis 47 sind Einstellbefehle wie Drehrichtung und Speichern; als Piepton dürfen sie nie hinausgehen.
#[test]
fn other_orders_stay_away_from_motors() {
    for tone in (6..=255).chain([0]) {
        assert_eq!(action(&Order::DshotBeacon { tone }), None, "{tone}");
    }
    for order in [
        Order::Arm(ArmEvent::Beep(1)),
        Order::Arm(ArmEvent::WarningBeeps(3)),
        Order::Arm(ArmEvent::HeadfreeOffset),
        Order::BeeperSilence,
        Order::GyroDynLpf(0.5),
        Order::ConfirmationBeeps(2),
    ] {
        assert_eq!(action(&order), None, "{order:?}");
    }
}

#[test]
fn flight_controller_wins_over_motor_test() {
    let rest = [0.0; 8];
    let mut test = MotorTest::new();
    assert!(test.start(2, 100, 0));
    let values = test.values(0);
    assert_eq!(select(&rest, None), rest);
    assert_eq!(
        select(&rest, Some(&values)),
        [0.0, 100.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
    for i in 0..8 {
        let mut fc = rest;
        fc[i] = 48.0;
        assert_eq!(select(&fc, Some(&values)), fc, "Motor {i}");
    }
    // nicht endliche Werte erreichen den Treiber, der dann alles stoppt (F-123)
    let mut bad = rest;
    bad[3] = f32::NAN;
    assert!(select(&bad, Some(&values))[3].is_nan());
    let _ = test.values(MAX_MS + 1);
    assert!(!test.active());
}
