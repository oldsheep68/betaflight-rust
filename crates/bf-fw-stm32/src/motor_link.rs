// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c (tryArm, disarm, setMotorSpinDirection)
// und src/main/io/beeper.c (beeperUpdate)
//! Zwischen Flugregler und Motorausgabe: reine Logik ohne Chip, am PC testbar.

use bf_core::arm::ArmEvent;
use bf_core::flight::Order;
use bf_drivers::dshot_command::{
    DSHOT_CMD_BEACON1, DSHOT_CMD_BEACON5, DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE,
    DSHOT_CMD_SPIN_DIRECTION_NORMAL, DSHOT_CMD_SPIN_DIRECTION_REVERSED,
};

/// Zahl der Werte je Takt. C: `MAX_SUPPORTED_MOTORS`
const VALUES: usize = 8;

/// Was ein Auftrag des Flugreglers an der Motorausgabe bewirkt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotorAction {
    /// Befehl an alle Motoren. C: `dshotCommandWrite(ALL_MOTORS, …, DSHOT_CMD_TYPE_INLINE)`
    Command(u8),
    /// C: `dshotCleanTelemetryData`
    CleanTelemetry,
}

/// `None`: Der Auftrag betrifft die Motoren nicht. Die Bedingungen (DShot, 3D, Telemetrie) hat der Flugregler geprüft.
pub fn action(order: &Order) -> Option<MotorAction> {
    Some(match order {
        // C: src/main/fc/core.c:288 (setMotorSpinDirection)
        Order::Arm(ArmEvent::SpinDirection { reversed: false }) => {
            MotorAction::Command(DSHOT_CMD_SPIN_DIRECTION_NORMAL)
        }
        Order::Arm(ArmEvent::SpinDirection { reversed: true }) => {
            MotorAction::Command(DSHOT_CMD_SPIN_DIRECTION_REVERSED)
        }
        // C: src/main/fc/core.c:676
        Order::Arm(ArmEvent::EnableEdt) => {
            MotorAction::Command(DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE)
        }
        // C: src/main/fc/core.c:674
        Order::Arm(ArmEvent::CleanTelemetry) => MotorAction::CleanTelemetry,
        // C: src/main/io/beeper.c:478; die CLI lässt 1 bis 5 zu, andere Werte wären fremde Befehle
        Order::DshotBeacon { tone } if (DSHOT_CMD_BEACON1..=DSHOT_CMD_BEACON5).contains(tone) => {
            MotorAction::Command(*tone)
        }
        _ => return None,
    })
}

/// Werte für die Motoren: die des Flugreglers. Der Motortest gilt nur, solange der Regler alle Motoren stillstehen
/// lässt; sobald einer laufen soll, scharf oder über die App, hat der Regler Vorrang.
pub fn select(fc: &[f32; VALUES], test: Option<&[f32; VALUES]>) -> [f32; VALUES] {
    match test {
        Some(test) if fc.iter().all(|v| *v == 0.0) => *test,
        _ => *fc,
    }
}
