// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/piniobox.c und den Aufrufen von beeper() in src/main/fc

//! Summer und Schaltausgänge: sammelt die Töne, die Flugregler und Knüppel auslösen, und bestimmt die Pegel. Die
//! Tonfolgen selbst stehen in `bf_io::beeper`, die Pins bedient die Hardware unter [`crate::fc::FcHw`].
//!
//! Noch ohne Quelle im Port: Akkuwarnungen, GPS-Töne, ACC-Kalibrierung, Profilwechsel, Blackbox und Kamera.

use bf_config::gen_pg::PinioBoxConfig;
use bf_config::gen_tables::BOXES;
use bf_config::pg::Config;
use bf_config::validate_rx::is_mode_activation_condition_present;
use bf_flight::shared::Shared;
use bf_msp::flight::box_state;

use crate::arm::ArmEvent;
use crate::flight::Order;
use crate::rc_controls::StickCommand;

/// C: src/main/io/beeper.h:39 (`BEEPER_GYRO_CALIBRATED`)
pub const BEEPER_GYRO_CALIBRATED: u8 = 1;
/// C: src/main/io/beeper.h:54 (`BEEPER_DISARM_REPEAT`)
pub const BEEPER_DISARM_REPEAT: u8 = 15;
/// C: src/main/io/beeper.h:56 (`BEEPER_SYSTEM_INIT`)
pub const BEEPER_SYSTEM_INIT: u8 = 17;
/// C: src/main/io/beeper.h:57 (`BEEPER_USB`)
pub const BEEPER_USB: u8 = 18;
/// C: `PINIO_COUNT`
pub const PINIO_COUNT: usize = 4;

/// Ein Ton, der noch an den Summer geht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// C: `beeperSilence()`
    Silence,
    /// C: `beeper(mode)`
    Mode(u8),
    /// C: `beeperWarningBeeps(count)`
    Warning(u8),
    /// C: `beeperConfirmationBeeps(count)`
    Confirmation(u8),
}

impl Sound {
    /// Der Ton zu einem Auftrag des Flugreglers.
    pub fn from_order(order: &Order) -> Option<Self> {
        match order {
            Order::BeeperSilence => Some(Self::Silence),
            Order::Arm(ArmEvent::Beep(mode)) => Some(Self::Mode(*mode)),
            Order::Arm(ArmEvent::WarningBeeps(count)) => Some(Self::Warning(*count)),
            Order::Stick(StickCommand::DisarmRepeatBeep) => Some(Self::Mode(BEEPER_DISARM_REPEAT)),
            Order::ConfirmationBeeps(count) => Some(Self::Confirmation(*count)),
            _ => None,
        }
    }
}

/// Töne eines Schritts in der Reihenfolge ihrer Entstehung.
#[derive(Default)]
pub struct SoundQueue {
    slots: [Option<Sound>; 4],
}

impl SoundQueue {
    /// Ist kein Platz mehr frei, entfällt der Ton.
    pub fn push(&mut self, sound: Sound) {
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(sound);
        }
    }

    pub fn take(&mut self) -> [Option<Sound>; 4] {
        core::mem::take(&mut self.slots)
    }
}

/// Box je Schaltausgang, `None` ohne Zuordnung.
///
/// C: src/main/io/piniobox.c:47 (`pinioBoxInit`)
pub fn pinio_boxes(cfg: &Config) -> [Option<u8>; PINIO_COUNT] {
    cfg.get::<PinioBoxConfig>()
        .permanentId
        .map(|id| BOXES.iter().find(|b| b.permanent_id == id).map(|b| b.id))
}

/// Der Task läuft nur, wenn mindestens eine zugeordnete Box auf einem Schalter liegt.
///
/// C: src/main/io/piniobox.c:69 (`pinioBoxTaskControl`)
pub fn pinio_used(cfg: &Config) -> bool {
    pinio_boxes(cfg)
        .into_iter()
        .flatten()
        .any(|id| is_mode_activation_condition_present(cfg, id))
}

/// Gewünschter Zustand je Ausgang, `None`: nicht anfassen.
///
/// C: src/main/io/piniobox.c:58 (`pinioBoxUpdate`)
pub fn pinio_states(boxes: &[Option<u8>; PINIO_COUNT], sh: &Shared) -> [Option<bool>; PINIO_COUNT] {
    boxes.map(|id| id.map(|id| box_state(sh.armed(), sh.flight_mode, sh.boxes.0, id)))
}
