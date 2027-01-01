// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc_modes.c
//! Betriebsarten aus den Schalterstellungen: Zuordnung von Schaltern zu
//! Betriebsarten mit UND, ODER und Verknüpfungen.

use bf_config::gen_pg::ModeActivationConditions;
use bf_flight::shared::{
    feature, mode_step_to_norm, BoxId, BoxMask, Shared, BOX_COUNT, NON_AUX_CHANNEL_COUNT,
    RC_CHANNELS,
};

/// C: `MAX_MODE_ACTIVATION_CONDITION_COUNT` (`src/main/fc/rc_modes.h:99`)
pub const MAX_MODE_ACTIVATION_CONDITION_COUNT: usize = 20;

/// C: `STICKY_MODE_BOOT_DELAY_US` (`src/main/fc/rc_modes.h:101`)
pub const STICKY_MODE_BOOT_DELAY_US: u32 = 5 * 1000 * 1000;

/// C: `MODELOGIC_OR` / `MODELOGIC_AND` (`src/main/fc/rc_modes.h:92`)
pub const MODELOGIC_OR: u8 = 0;
pub const MODELOGIC_AND: u8 = 1;

/// C: `MIN_MODE_RANGE_STEP` / `MAX_MODE_RANGE_STEP` (`src/main/fc/rc_modes.h:110`)
pub const MIN_MODE_RANGE_STEP: u8 = 0;
pub const MAX_MODE_RANGE_STEP: u8 = 48;

/// C: `modeActivationCondition_t` als feste Reihe (`src/main/fc/rc_modes.h:130`)
pub type Conditions = [ModeActivationConditions; MAX_MODE_ACTIVATION_CONDITION_COUNT];

/// C: `stickyModesEverDisabled`, `activeMacCount`/`activeMacArray`,
/// `activeLinkedMacCount`/`activeLinkedMacArray` (`src/main/fc/rc_modes.c:50-62`)
pub struct Modes {
    sticky_modes_ever_disabled: BoxMask,
    active: [u8; MAX_MODE_ACTIVATION_CONDITION_COUNT],
    active_count: usize,
    linked: [u8; MAX_MODE_ACTIVATION_CONDITION_COUNT],
    linked_count: usize,
}

impl Modes {
    /// C: `analyzeModeActivationConditions` (`src/main/fc/rc_modes.c:267`)
    pub fn new(c: &Conditions) -> Self {
        let mut modes = Self {
            sticky_modes_ever_disabled: BoxMask(0),
            active: [0; MAX_MODE_ACTIVATION_CONDITION_COUNT],
            active_count: 0,
            linked: [0; MAX_MODE_ACTIVATION_CONDITION_COUNT],
            linked_count: 0,
        };
        modes.analyze(c);
        modes
    }

    /// C: `analyzeModeActivationConditions` (`src/main/fc/rc_modes.c:267`)
    /// Nach jeder Änderung der Zuordnung aufrufen.
    pub fn analyze(&mut self, c: &Conditions) {
        self.active_count = 0;
        self.linked_count = 0;
        for (i, mac) in c.iter().enumerate() {
            if mac.linkedTo != 0 {
                if let Some(slot) = self.linked.get_mut(self.linked_count) {
                    *slot = i as u8;
                    self.linked_count += 1;
                }
            } else if is_configured(mac) {
                if let Some(slot) = self.active.get_mut(self.active_count) {
                    *slot = i as u8;
                    self.active_count += 1;
                }
            }
        }
    }

    /// C: `updateActivatedModes` (`src/main/fc/rc_modes.c:161`)
    /// Schreibt `sh.boxes` (`rcModeActivationMask`) und `sh.airmode` (`airmodeEnabled`).
    /// Die MAVLink-Übersteuerung entfällt.
    pub fn update(&mut self, now_us: u32, sh: &mut Shared, c: &Conditions) {
        let mut new_mask = BoxMask(0);
        let mut and_mask = BoxMask(0);
        let mut sticky_modes = BoxMask(0);
        let mut latch_modes = BoxMask(0);
        sticky_modes.set(BoxId::Paralyze as u8, true);
        sticky_modes.set(BoxId::BlackboxErase as u8, true);
        latch_modes.set(BoxId::Paralyze as u8, true);

        for n in 0..self.active_count {
            let Some(idx) = self.active.get(n) else {
                continue;
            };
            let Some(mac) = c.get(usize::from(*idx)) else {
                continue;
            };
            if sticky_modes.get(mac.modeId) {
                self.update_masks_for_sticky_modes(
                    mac,
                    &mut and_mask,
                    &mut new_mask,
                    latch_modes.get(mac.modeId),
                    now_us,
                    sh,
                );
            } else if mac.modeId < BOX_COUNT {
                let b_active = range_active(sh, mac);
                update_masks_for_mac(mac, &mut and_mask, &mut new_mask, b_active);
            }
        }

        for n in 0..self.linked_count {
            let Some(idx) = self.linked.get(n) else {
                continue;
            };
            let Some(mac) = c.get(usize::from(*idx)) else {
                continue;
            };
            // `modeId` und `linkedTo` ab `BOX_COUNT` greifen in C in
            // `bitArrayGet` ausserhalb; hier Zeile überspringen.
            if mac.modeId >= BOX_COUNT || mac.linkedTo >= BOX_COUNT {
                continue;
            }
            let b_active = and_mask.get(mac.linkedTo) != new_mask.get(mac.linkedTo);
            update_masks_for_mac(mac, &mut and_mask, &mut new_mask, b_active);
        }

        // C: `bitArrayXor(&newMask, sizeof(newMask), &newMask, &andMask)` (Zeile 198)
        sh.boxes = BoxMask(new_mask.0 ^ and_mask.0);
        // C: `airmodeEnabled = featureIsEnabled(FEATURE_AIRMODE) || IS_RC_MODE_ACTIVE(BOXAIRMODE)` (Zeile 203)
        sh.airmode = sh.has_feature(feature::AIRMODE) || sh.box_active(BoxId::Airmode);
    }

    /// C: `updateMasksForStickyModes` (`src/main/fc/rc_modes.c:142`)
    fn update_masks_for_sticky_modes(
        &mut self,
        mac: &ModeActivationConditions,
        and_mask: &mut BoxMask,
        new_mask: &mut BoxMask,
        latch_forever: bool,
        now_us: u32,
        sh: &Shared,
    ) {
        if latch_forever && sh.boxes.get(mac.modeId) {
            and_mask.set(mac.modeId, false);
            new_mask.set(mac.modeId, true);
            return;
        }
        let b_active = range_active(sh, mac);
        if self.sticky_modes_ever_disabled.get(mac.modeId) {
            update_masks_for_mac(mac, and_mask, new_mask, b_active);
        } else if now_us >= STICKY_MODE_BOOT_DELAY_US && !b_active {
            self.sticky_modes_ever_disabled.set(mac.modeId, true);
        }
    }
}

/// C: `updateMasksForMac` (`src/main/fc/rc_modes.c:123`)
fn update_masks_for_mac(
    mac: &ModeActivationConditions,
    and_mask: &mut BoxMask,
    new_mask: &mut BoxMask,
    b_active: bool,
) {
    if and_mask.get(mac.modeId) || !new_mask.get(mac.modeId) {
        if mac.modeLogic == MODELOGIC_AND {
            and_mask.set(mac.modeId, true);
            if !b_active {
                new_mask.set(mac.modeId, true);
            }
        } else {
            // `MODELOGIC_OR` (und jeder andere Wert): C prüft nur `== MODELOGIC_AND`.
            if b_active {
                and_mask.set(mac.modeId, false);
                new_mask.set(mac.modeId, true);
            }
        }
    }
}

/// C: `isRangeActive` (`src/main/fc/rc_modes.c:101`)
/// `auxChannelIndex + 4` über 17: Bereich nicht aktiv (in C wäre der
/// Zugriff ausserhalb von `rcData`).
pub fn range_active(sh: &Shared, c: &ModeActivationConditions) -> bool {
    if c.range_startStep >= c.range_endStep {
        // C: `IS_RANGE_USABLE` (`src/main/fc/rc_modes.h:148`)
        return false;
    }
    let index = usize::from(c.auxChannelIndex) + NON_AUX_CHANNEL_COUNT;
    let Some(value) = sh.rc_data.get(index) else {
        return false;
    };
    if index >= RC_CHANNELS {
        return false;
    }
    (c.range_startStep == MIN_MODE_RANGE_STEP || *value >= mode_step_to_norm(c.range_startStep))
        && (c.range_endStep == MAX_MODE_RANGE_STEP || *value < mode_step_to_norm(c.range_endStep))
}

/// C: `isModeActivationConditionPresent` (`src/main/fc/rc_modes.c:206`)
pub fn is_present(c: &Conditions, id: u8) -> bool {
    c.iter().any(|mac| {
        mac.modeId == id && (mac.range_startStep < mac.range_endStep || mac.linkedTo != 0)
    })
}

/// C: `isModeActivationConditionLinked` (`src/main/fc/rc_modes.c:219`)
pub fn is_linked(c: &Conditions, id: u8) -> bool {
    c.iter().any(|mac| mac.modeId == id && mac.linkedTo != 0)
}

/// C: `removeModeActivationCondition` (`src/main/fc/rc_modes.c:232`)
/// Entfernt alle Zeilen mit `modeId == id` und schiebt die übrigen nach vorn.
/// Die freigewordenen Zeilen werden null gesetzt.
pub fn remove(c: &mut Conditions, id: u8) {
    let mut offset: usize = 0;
    for i in 0..MAX_MODE_ACTIVATION_CONDITION_COUNT {
        if let Some(mac) = c.get(i) {
            if mac.modeId == id && offset == 0 {
                offset += 1;
            }
        }
        if offset != 0 {
            while i + offset < MAX_MODE_ACTIVATION_CONDITION_COUNT
                && c.get(i + offset).is_some_and(|m| m.modeId == id)
            {
                offset += 1;
            }
            if i + offset < MAX_MODE_ACTIVATION_CONDITION_COUNT {
                if let Some(src) = c.get(i + offset).copied() {
                    if let Some(slot) = c.get_mut(i) {
                        *slot = src;
                    }
                }
            } else if let Some(slot) = c.get_mut(i) {
                *slot = ModeActivationConditions {
                    modeId: 0,
                    auxChannelIndex: 0,
                    range_startStep: 0,
                    range_endStep: 0,
                    modeLogic: 0,
                    linkedTo: 0,
                };
            }
        }
    }
}

/// C: `isModeActivationConditionConfigured` (`src/main/fc/rc_modes.c:256`)
/// `memcmp` gegen eine null gesetzte Zeile: irgendein Feld ungleich 0.
fn is_configured(mac: &ModeActivationConditions) -> bool {
    mac.modeId != 0
        || mac.auxChannelIndex != 0
        || mac.range_startStep != 0
        || mac.range_endStep != 0
        || mac.modeLogic != 0
        || mac.linkedTo != 0
}
