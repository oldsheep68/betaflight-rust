// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/tasks.c (checkUsbLinkLost),
// src/main/flight/mixer_init.c (mixerResetDisarmedMotors),
// src/main/drivers/motor.c (motorConvertFromExternal),
// src/main/msp/msp.c (MSP_SET_MOTOR) und src/main/cli/cli.c (cliMotor,
// parseOutputIndex)
//! Motorwerte von aussen: Die App (MSP) und die Befehlszeile schreiben über
//! [`MotorOverride`] die Werte, die der Mischer im unscharfen Zustand
//! ausgibt (`motor_disarmed`); [`UsbLink`] setzt sie bei USB-Verlust auf
//! Aus zurück. Die Hauptschleife (`Fc::task_serial`) holt die Aufträge über
//! `FcHw::motor_override` ab und rechnet sie wie `motorConvertFromExternal`
//! um.

use bf_config::gen_pg::{CustomMotorMixer, MixerConfig};
use bf_config::gen_tables::MIXERS;
use bf_config::pg::Config;
use bf_flight::mixer_init::MAX_SUPPORTED_MOTORS;
use bf_flight::motor_range::dshot_from_external;

/// C: `MIXER_CUSTOM`, `MIXER_CUSTOM_AIRPLANE`, `MIXER_CUSTOM_TRI`
/// (`src/main/flight/mixer.h`): Mixer, die die eigenen `customMotorMixer`-Zeilen
/// benutzen. Wie in `commands.rs` stehen die Werte hier noch einmal, weil
/// `bf-flight` sie nicht herausgibt.
const MIXER_CUSTOM: u8 = 23;
const MIXER_CUSTOM_AIRPLANE: u8 = 24;
const MIXER_CUSTOM_TRI: u8 = 25;

/// Auftrag von App und Befehlszeile an die Motoren des Mischers.
/// C: die Zugriffe auf `motor_disarmed` (`src/main/flight/mixer.c:89`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotorOverride {
    /// Werte 1000..2000 von aussen; `None`: dieser Motor bleibt, wie er ist
    Set([Option<u16>; 8]),
    /// Alle auf Aus. C: `mixerResetDisarmedMotors`
    Reset,
}

/// C: `checkUsbLinkLost` (`src/main/fc/tasks.c:143`): meldet den Wechsel von
/// verbunden zu getrennt genau einmal.
#[derive(Default)]
pub struct UsbLink {
    /// C: `static bool usbWasActive`
    was_active: bool,
}

impl UsbLink {
    /// C: `checkUsbLinkLost` (`src/main/fc/tasks.c:143`) ohne das Verwerfen
    /// der Eingangsdaten; das erledigt `Fc::task_serial` am wartenden
    /// Auftrag, damit ein noch wartender Befehl die Motoren nach dem
    /// Abriss nicht wieder startet.
    pub fn lost(&mut self, connected: bool) -> bool {
        let lost = self.was_active && !connected;
        self.was_active = connected;
        lost
    }
}

/// Trägt einen neuen Auftrag in den wartenden ein. Vor dem Abholen können
/// mehrere Aufträge zusammenkommen (C schreibt dann direkt in
/// `motor_disarmed`, die Reihenfolge der Zugriffe ist dieselbe): Je Motor
/// gilt der letzte, ein `Reset` löscht alle früheren. Ein `Set` nach einem
/// `Reset` ersetzt dieses; über `Port` ist das nicht erreichbar, weil
/// `exit` die Befehlszeile beendet und MSP je Aufruf nur einen Rahmen
/// verarbeitet.
///
/// C: die Schreibzugriffe auf `motor_disarmed` in `msp.c:3373` und
/// `cli.c:4967`/cli.c:4974 sowie `mixerResetDisarmedMotors`
/// (`mixer_init.c:503`).
pub fn merge(pending: &mut Option<MotorOverride>, order: MotorOverride) {
    match (pending.take(), order) {
        (Some(MotorOverride::Set(mut old)), MotorOverride::Set(new)) => {
            for (alt, neu) in old.iter_mut().zip(new.iter()) {
                if neu.is_some() {
                    *alt = *neu;
                }
            }
            *pending = Some(MotorOverride::Set(old));
        }
        (_, order) => *pending = Some(order),
    }
}

/// C: `getMotorCount()` (`src/main/flight/mixer.h`): Zahl der Motoren des
/// Mischers. Der App-Kontext besitzt keinen `MixerRuntime`; er rechnet die
/// Zahl wie `mixerConfigureOutput` (`mixer_init.c:428`) aus der
/// Konfiguration.
pub fn motor_count(cfg: &Config) -> usize {
    let mode = cfg.get::<MixerConfig>().mixerMode;
    if matches!(
        mode,
        MIXER_CUSTOM | MIXER_CUSTOM_AIRPLANE | MIXER_CUSTOM_TRI
    ) {
        let mut count = 0;
        for i in 0..MAX_SUPPORTED_MOTORS {
            if cfg.get_at::<CustomMotorMixer>(i).throttle == 0.0 {
                break;
            }
            count += 1;
        }
        count
    } else {
        MIXERS.get(usize::from(mode)).map_or(0, |mixer| {
            usize::from(mixer.motor_count).min(MAX_SUPPORTED_MOTORS)
        })
    }
}

/// C: `motorConvertFromExternal` (`src/main/drivers/motor.c:265`): DShot
/// über `dshotConvertFromExternal` (`dshot.c:83`), PWM über
/// `pwmConvertFromExternal` (`pwm_output_hw.c:225`), das den Wert
/// unverändert durchreicht.
pub fn from_external(us: u16, dshot: bool, f3d: bool) -> f32 {
    if dshot {
        dshot_from_external(us, f3d)
    } else {
        f32::from(us)
    }
}
