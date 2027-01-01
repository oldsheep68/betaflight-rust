// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot_command.c
// (Wertebereich der DShot-Ausgabe) und src/main/cli/cli.c (Diagnosebefehle)
//! Freigabe des Motortests: reine Logik ohne Chip, am PC testbar. Die
//! Befehlszeile legt den Auftrag in `App` ab, die Hauptschleife reicht ihn
//! hier ein und holt die Werte des Takts heraus. Ohne gültigen Auftrag und
//! nach Ablauf der Zeit bleiben alle Werte 0 (REQ-SAFE-001, REQ-MOT-002).

/// Freigabe eines Motortests: höchstens `MAX_VALUE`, höchstens `MAX_MS`
/// seit dem letzten Befehl.
///
/// DShot-Wert, 48 ist der kleinste Lauf; darunter liegen Befehle statt Gas
/// (C: `DSHOT_CMD_MOTOR_STOP` = 0 in `src/main/drivers/dshot_command.c`).
pub const MAX_VALUE: u16 = 200;
/// Höchstens so viele Millisekunden gilt ein Auftrag ohne neuen Befehl.
/// C: kein Vorbild; Schutz gegen einen hängen gebliebenen Test.
pub const MAX_MS: u32 = 2000;

/// Kleinster Laufwert; darunter sind DShot-Befehle statt Gas.
const MIN_VALUE: u16 = 48;
/// Grösste Motornummer des Befehls `motor_test <motor 1-4> <wert>`.
const MAX_MOTOR: u8 = 4;
/// Zahl der Werte je Takt. C: `MAX_SUPPORTED_MOTORS`
const VALUES: usize = 8;

/// Freigabe eines Motortests: welcher Motor mit welchem Wert, seit wann.
/// Entspricht den Modulvariablen eines CLI-Diagnosebefehls in C
/// (`src/main/cli/cli.c`); gesperrt ist der Zustand mit Motor 0.
#[derive(Default)]
pub struct MotorTest {
    /// Motor 1 bis 4, 0 = keiner
    motor: u8,
    /// DShot-Wert des Motors
    value: u16,
    /// `now_ms` des letzten angenommenen `start`
    since_ms: u32,
    /// Ob ein Auftrag läuft
    active: bool,
}

impl MotorTest {
    /// Gesperrt: kein Motor, alle Werte 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// Neuer Auftrag; verlängert einen laufenden. `false`: abgelehnt, Motor
    /// oder Wert liegt ausserhalb der Grenzen — ein laufender Test wird
    /// dabei gestoppt, ein gesperrter bleibt gesperrt.
    pub fn start(&mut self, motor: u8, value: u16, now_ms: u32) -> bool {
        if !(1..=MAX_MOTOR).contains(&motor) || !(MIN_VALUE..=MAX_VALUE).contains(&value) {
            self.stop();
            return false;
        }
        self.motor = motor;
        self.value = value;
        self.since_ms = now_ms;
        self.active = true;
        true
    }

    /// Sperren: alle Werte 0, bis ein neuer `start` kommt.
    pub fn stop(&mut self) {
        self.motor = 0;
        self.value = 0;
        self.active = false;
    }

    /// Werte dieses Takts; nach Ablauf dauerhaft 0, bis `start` neu kommt.
    /// Der Zeitvergleich mit `wrapping_sub` läuft auch über den Überlauf
    /// von `now_ms` korrekt; der Ablauf sperrt dauerhaft, damit ein
    /// späterer Überlauf den Test nicht wieder aufleben lässt.
    pub fn values(&mut self, now_ms: u32) -> [f32; VALUES] {
        let mut values = [0.0; VALUES];
        if !self.active {
            return values;
        }
        if now_ms.wrapping_sub(self.since_ms) > MAX_MS {
            self.stop();
            return values;
        }
        if let Some(slot) = values.get_mut(usize::from(self.motor.wrapping_sub(1))) {
            *slot = f32::from(self.value);
        }
        values
    }

    /// Ob ein Auftrag läuft. Ein abgelaufener Auftrag melden erst `values`
    /// als gesperrt, weil hier keine Zeit anliegt.
    pub fn active(&self) -> bool {
        self.active
    }
}
