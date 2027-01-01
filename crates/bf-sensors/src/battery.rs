// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/battery.c

//! Akku-Erkennung, Zellenzahl, Warnungen und Leistungsgrenze.
//!
//! Der Aufrufer besitzt die Messwerte (`VoltageMeter`, mAh) und reicht sie
//! herein; `Battery` hält den Zustand, den das C-Original in Modulvariablen
//! und funktionslokalen `static`-Variablen führt. Pieptöne der Warnungen
//! macht der Aufrufer (`batteryUpdateAlarms` ist nicht Teil dieser Schnittstelle).

use bf_config::gen_pg::{BatteryConfig, BatteryProfiles};

use crate::voltage::VoltageMeter;

/// C: src/main/sensors/battery.c:71
/// #define LVC_AFFECT_TIME 10000000 // 10 secs for the LVC to slowly kick in
const LVC_AFFECT_TIME: i32 = 10_000_000;

/// C: src/main/sensors/battery.h:41
/// #define MAX_AUTO_DETECT_CELL_COUNT 8
const MAX_AUTO_DETECT_CELL_COUNT: u32 = 8;

/// C: src/main/sensors/battery.h:102 (batteryState_e)
///
/// Die Reihenfolge entspricht den C-Werten 0..4; `state` ist das grössere
/// aus Spannungs- und Verbrauchszustand (`MAX(voltageState, consumptionState)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum BatteryState {
    /// C: BATTERY_OK = 0
    Ok = 0,
    /// C: BATTERY_WARNING = 1
    Warning = 1,
    /// C: BATTERY_CRITICAL = 2
    Critical = 2,
    /// C: BATTERY_NOT_PRESENT = 3
    NotPresent = 3,
    /// C: BATTERY_INIT = 4
    Init = 4,
}

/// C: src/main/sensors/battery.c:74-87 (Modulvariablen) sowie die `static`-Variablen
/// in `batteryUpdateVoltageState` (:283) und `batteryUpdateWhDrawn` (:275).
///
/// Entspricht dem Zustand nach `batteryInit` (src/main/sensors/battery.c:434);
/// die Meter selbst (`voltageMeterReset`, `currentMeterReset`) resetet der Aufrufer.
pub struct Battery {
    /// C: batteryCellCount — 0, wenn kein Akku erkannt ist
    pub cell_count: u8,
    /// C: batteryState — MAX(voltageState, consumptionState)
    pub state: BatteryState,
    /// C: voltageState
    pub voltage_state: BatteryState,
    /// C: consumptionState
    pub consumption_state: BatteryState,
    /// C: lowVoltageCutoff — `Some(Prozent)`, solange `enabled` ist; bleibt bis
    /// zum Neustart bestehen, nur die Prozentzahl geht beim Anstecken auf 100.
    pub cutoff: Option<u8>,
    /// C: wattHoursDrawn
    pub watt_hours: f32,
    /// C: batteryWarningVoltage
    warning_voltage: u16,
    /// C: batteryCriticalVoltage
    critical_voltage: u16,
    /// C: batteryWarningHysteresisVoltage
    warning_hysteresis_voltage: u16,
    /// C: batteryCriticalHysteresisVoltage
    critical_hysteresis_voltage: u16,
    /// C: lowVoltageCutoff.startTime
    cutoff_start_us: u32,
    /// C: static uint32_t lastVoltageChangeMs in batteryUpdateVoltageState, Start 0
    last_voltage_change_ms: u32,
    /// C: static int32_t mAhDrawnPrev in batteryUpdateWhDrawn, Start 0
    mah_drawn_prev: i32,
}

impl Default for Battery {
    fn default() -> Self {
        Self::new()
    }
}

impl Battery {
    /// C: src/main/sensors/battery.c:434 (batteryInit, nur die Batterie-Variablen)
    pub fn new() -> Self {
        Self {
            cell_count: 0,
            state: BatteryState::Init,
            voltage_state: BatteryState::Init,
            consumption_state: BatteryState::Ok,
            cutoff: None,
            watt_hours: 0.0,
            warning_voltage: 0,
            critical_voltage: 0,
            warning_hysteresis_voltage: 0,
            critical_hysteresis_voltage: 0,
            cutoff_start_us: 0,
            last_voltage_change_ms: 0,
            mah_drawn_prev: 0,
        }
    }

    /// C: src/main/sensors/battery.c:205 (autoDetectCellCount)
    ///
    /// `vbatmaxcellvoltage == 0` kommt nur in beschädigter Konfiguration vor:
    /// Wie die Division auf dem Cortex-M ist der Quotient 0, also 1 Zelle.
    fn auto_detect_cell_count(v: &VoltageMeter, p: &BatteryProfiles) -> u8 {
        let cells = u32::from(v.display)
            .checked_div(u32::from(p.vbatmaxcellvoltage))
            .unwrap_or(0)
            + 1;
        if cells > MAX_AUTO_DETECT_CELL_COUNT {
            MAX_AUTO_DETECT_CELL_COUNT as u8
        } else {
            cells as u8
        }
    }

    /// C: src/main/sensors/battery.c:215 (recalculateBatteryThresholds)
    fn recalculate_thresholds(&mut self, cfg: &BatteryConfig, p: &BatteryProfiles) {
        // C: uint8_t * uint16_t wird in int gerechnet und auf uint16_t abgeschnitten.
        self.warning_voltage =
            (u32::from(self.cell_count) * u32::from(p.vbatwarningcellvoltage)) as u16;
        self.critical_voltage =
            (u32::from(self.cell_count) * u32::from(p.vbatmincellvoltage)) as u16;
        let hysteresis = u32::from(cfg.vbathysteresis);
        self.warning_hysteresis_voltage = if u32::from(self.warning_voltage) > hysteresis {
            (u32::from(self.warning_voltage) - hysteresis) as u16
        } else {
            0
        };
        self.critical_hysteresis_voltage = if u32::from(self.critical_voltage) > hysteresis {
            (u32::from(self.critical_voltage) - hysteresis) as u16
        } else {
            0
        };
    }

    /// C: src/main/sensors/battery.c:223 (isVoltageFromBattery)
    ///
    /// Die C-Prüfung `!currentBatteryProfile` entfällt: Der Aufrufer reicht
    /// immer ein Profil herein.
    fn is_voltage_from_battery(
        &self,
        v: &VoltageMeter,
        cfg: &BatteryConfig,
        p: &BatteryProfiles,
    ) -> bool {
        // We want to disable battery getting detected around USB voltage or 0V
        (u32::from(v.display) >= u32::from(cfg.vbatnotpresentcellvoltage)
            && u32::from(v.display) <= u32::from(p.vbatmaxcellvoltage))
            || u32::from(v.display) > u32::from(cfg.vbatnotpresentcellvoltage) * 2
    }

    /// C: src/main/sensors/battery.c:236 (batteryUpdatePresence)
    ///
    /// Nur entschärft aufrufen (C: taskBatteryAlerts ruft sie nur ohne ARMED auf).
    /// `Some(zellen)`: Akku wurde eben erkannt; der Aufrufer wählt das PID-Profil
    /// (C: `changePidProfileFromCellCount`, nur bei automatischer Erkennung und
    /// nur unscharf) und setzt den Drehzahlbegrenzer zurück (C: `mixerResetRpmLimiter`).
    pub fn update_presence(
        &mut self,
        v: &VoltageMeter,
        cfg: &BatteryConfig,
        p: &BatteryProfiles,
    ) -> Option<u8> {
        if (self.voltage_state == BatteryState::NotPresent
            || self.voltage_state == BatteryState::Init)
            && self.is_voltage_from_battery(v, cfg, p)
            && v.is_stable()
        {
            // Battery has just been connected - calculate cells, warning voltages and reset state
            self.consumption_state = BatteryState::Ok;
            self.voltage_state = BatteryState::Ok;
            if p.forceBatteryCellCount != 0 {
                self.cell_count = p.forceBatteryCellCount;
            } else {
                self.cell_count = Self::auto_detect_cell_count(v, p);
            }
            self.recalculate_thresholds(cfg, p);
            // C setzt percentage = 100 und startTime = 0 auch ohne enabled; der
            // Prozentwert ist dann nicht sichtbar, deshalb nur bei Some.
            if self.cutoff.is_some() {
                self.cutoff = Some(100);
            }
            self.cutoff_start_us = 0;
            Some(self.cell_count)
        } else if self.voltage_state != BatteryState::NotPresent
            && v.is_stable()
            && !self.is_voltage_from_battery(v, cfg, p)
        {
            // battery has been disconnected - can take a while for filter cap to disharge
            // so we use a threshold of batteryConfig()->vbatnotpresentcellvoltage
            self.consumption_state = BatteryState::NotPresent;
            self.voltage_state = BatteryState::NotPresent;
            self.cell_count = 0;
            self.warning_voltage = 0;
            self.critical_voltage = 0;
            self.warning_hysteresis_voltage = 0;
            self.critical_hysteresis_voltage = 0;
            self.watt_hours = 0.0;
            None
        } else {
            None
        }
    }

    /// C: src/main/sensors/battery.c:282 (batteryUpdateVoltageState)
    fn update_voltage_state(&mut self, now_ms: u32, v: &VoltageMeter, cfg: &BatteryConfig) {
        // alerts are currently used by beeper, osd and other subsystems
        match self.voltage_state {
            BatteryState::Ok => {
                if v.display <= self.warning_hysteresis_voltage {
                    // C: cmp32(millis(), lastVoltageChangeMs) = (int32_t)(millis() - last)
                    if now_ms.wrapping_sub(self.last_voltage_change_ms) as i32
                        >= i32::from(cfg.vbatDurationForWarning) * 100
                    {
                        self.voltage_state = BatteryState::Warning;
                    }
                } else {
                    self.last_voltage_change_ms = now_ms;
                }
            }
            BatteryState::Warning => {
                if v.display <= self.critical_hysteresis_voltage {
                    if now_ms.wrapping_sub(self.last_voltage_change_ms) as i32
                        >= i32::from(cfg.vbatDurationForCritical) * 100
                    {
                        self.voltage_state = BatteryState::Critical;
                    }
                } else {
                    if v.display > self.warning_voltage {
                        self.voltage_state = BatteryState::Ok;
                    }
                    self.last_voltage_change_ms = now_ms;
                }
            }
            BatteryState::Critical if v.display > self.critical_voltage => {
                self.voltage_state = BatteryState::Warning;
                self.last_voltage_change_ms = now_ms;
            }
            _ => {}
        }
    }

    /// C: src/main/sensors/battery.c:343 (batteryUpdateConsumptionState)
    fn update_consumption_state(
        &mut self,
        v: &VoltageMeter,
        mah: i32,
        cfg: &BatteryConfig,
        p: &BatteryProfiles,
    ) {
        if cfg.useConsumptionAlerts != 0 && p.batteryCapacity > 0 && self.cell_count > 0 {
            let remaining = self.percent(v, mah, p);
            if remaining == 0 {
                self.consumption_state = BatteryState::Critical;
            } else if remaining <= p.consumptionWarningPercentage {
                self.consumption_state = BatteryState::Warning;
            } else {
                self.consumption_state = BatteryState::Ok;
            }
        }
    }

    /// C: src/main/sensors/battery.c:323 (batteryUpdateLVC)
    fn update_lvc(&mut self, now_us: u32, cfg: &BatteryConfig) {
        if cfg.lvcPercentage < 100 {
            if self.voltage_state == BatteryState::Critical && self.cutoff.is_none() {
                self.cutoff = Some(100);
                self.cutoff_start_us = now_us;
            }
            if self.cutoff.is_some() {
                // C: cmp32(currentTimeUs, startTime), Produkt und Quotient in int32_t
                let elapsed = now_us.wrapping_sub(self.cutoff_start_us) as i32;
                let percentage = if elapsed < LVC_AFFECT_TIME {
                    100 - (elapsed.wrapping_mul(100 - i32::from(cfg.lvcPercentage))
                        / LVC_AFFECT_TIME)
                } else {
                    i32::from(cfg.lvcPercentage)
                };
                // C: int auf uint8_t abgeschnitten
                self.cutoff = Some(percentage as u8);
            }
        }
    }

    /// C: src/main/sensors/battery.c:274 (batteryUpdateWhDrawn)
    ///
    /// `mah` ist `getMAhDrawn()`; ohne den `mAhDrawnOffset` von USE_BATTERY_CONTINUE
    /// ist das `currentMeter.mAhDrawn` (siehe offenen Punkt im Aufgabenbericht).
    /// Das Produkt rechnet C in int32_t, erst der Quotient in float.
    fn update_wh_drawn(&mut self, v: &VoltageMeter, mah: i32) {
        let drawn = i32::from(v.display).wrapping_mul(mah.wrapping_sub(self.mah_drawn_prev));
        self.watt_hours += drawn as f32 / 100000.0;
        self.mah_drawn_prev = mah;
    }

    /// C: src/main/sensors/battery.c:358 (batteryUpdateStates)
    ///
    /// `now_us` ist `currentTimeUs`, `now_ms` der Stand von `millis()` zur selben
    /// Uhrzeit; `mah` ist `getMAhDrawn()`.
    pub fn update_states(
        &mut self,
        now_us: u32,
        now_ms: u32,
        v: &VoltageMeter,
        mah: i32,
        cfg: &BatteryConfig,
        p: &BatteryProfiles,
    ) {
        self.update_voltage_state(now_ms, v, cfg);
        self.update_consumption_state(v, mah, cfg, p);
        self.update_lvc(now_us, cfg);
        // C: batteryState = MAX(voltageState, consumptionState)
        self.state = if self.voltage_state > self.consumption_state {
            self.voltage_state
        } else {
            self.consumption_state
        };
        self.update_wh_drawn(v, mah);
    }

    /// C: src/main/sensors/battery.c:407 (changeBatteryProfile)
    ///
    /// `old` ist das bisher aktive Profil (C: `currentBatteryProfile` vor
    /// `loadBatteryProfile`), `new` das neu aktive. Die Wahl des Profilindex
    /// und das Laden (C: `systemConfig()->activeBatteryProfile`, `loadBatteryProfile`)
    /// macht der Aufrufer.
    pub fn change_profile(
        &mut self,
        v: &VoltageMeter,
        cfg: &BatteryConfig,
        old: &BatteryProfiles,
        new: &BatteryProfiles,
    ) {
        let was_forced = old.forceBatteryCellCount != 0;
        // Only update cell count and thresholds when a battery is actually present
        let present = self.voltage_state != BatteryState::NotPresent
            && self.voltage_state != BatteryState::Init;
        // Recalculate cell count if forceBatteryCellCount changed
        if present && new.forceBatteryCellCount != 0 {
            self.cell_count = new.forceBatteryCellCount;
        } else if present
            && self.voltage_state == BatteryState::Ok
            && (self.cell_count == 0 || was_forced)
        {
            // Re-detect cell count when switching to auto-detect or if count was lost
            self.cell_count = Self::auto_detect_cell_count(v, new);
        }
        // Recalculate warning/critical thresholds for the new profile
        if present && self.cell_count > 0 {
            self.recalculate_thresholds(cfg, new);
        }
    }

    /// C: src/main/sensors/battery.c:562 (calculateBatteryPercentageRemaining)
    ///
    /// `mah` ist `currentMeter.mAhDrawn`.
    pub fn percent(&self, v: &VoltageMeter, mah: i32, p: &BatteryProfiles) -> u8 {
        let mut percentage = 0u8;
        if self.cell_count > 0 {
            let capacity = p.batteryCapacity;
            if capacity > 0 {
                // C: constrain(((float)batteryCapacity - mAhDrawn) * 100 / batteryCapacity, 0, 100)
                // constrain ist die int-Version (common/maths.h:175): Der float-Wert
                // wird schon am Parameter nach int abgeschnitten, dann begrenzt.
                let raw = ((f32::from(capacity) - mah as f32) * 100.0) / f32::from(capacity);
                percentage = (raw as i32).clamp(0, 100) as u8;
            } else {
                let voltage = u32::from(v.display);
                let voltage_min = u32::from(p.vbatmincellvoltage) * u32::from(self.cell_count);
                let voltage_max = u32::from(p.vbatmaxcellvoltage) * u32::from(self.cell_count);
                if voltage <= voltage_min {
                    percentage = 0;
                } else if voltage >= voltage_max {
                    percentage = 100;
                } else if voltage_max > voltage_min {
                    percentage =
                        ((voltage - voltage_min) * 100 / (voltage_max - voltage_min)) as u8;
                } else {
                    percentage = 0;
                }
            }
        }
        percentage
    }

    /// C: src/main/sensors/battery.c:622 (getBatteryAverageCellVoltage)
    pub fn average_cell(&self, v: &VoltageMeter) -> u16 {
        if self.cell_count != 0 {
            v.display / u16::from(self.cell_count)
        } else {
            0
        }
    }

    /// C: src/main/sensors/battery.c:628 (getBatterySagCellVoltage)
    pub fn sag_cell(&self, v: &VoltageMeter) -> u16 {
        if self.cell_count != 0 {
            v.sag / u16::from(self.cell_count)
        } else {
            0
        }
    }
}
