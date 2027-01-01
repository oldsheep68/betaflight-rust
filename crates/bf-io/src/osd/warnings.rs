// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_warnings.c und src/main/osd/osd_elements.c
//! Warnungen: wählt die wichtigste anstehende Meldung aus und schreibt Text, Stufe und Blinken
//! in das Element. Die Reihenfolge der Abfragen ist die Rangfolge. Wegpunkte (`ENABLE_FLIGHT_PLAN`),
//! Flächenmodelle (`USE_WING`) und die Positionshalte-Meldung entfallen; der Aufruf von
//! `flightPlanNavIsRescueDescentActive()` ist im Original falsch eingebaut und entfällt ebenso.
//! Kerntemperatur und Chirp hat der C-Vergleichsbau nicht, sie sind trotzdem portiert.

use super::{format, severity, symbol, warning, Element, Input, Text};
use crate::data::{arming_flag, flight_mode, sensors, EscReading};
use bf_common::printf::Arg;

/// C: src/main/fc/rc_modes.h:31 (`BOXARM`)
const BOX_ARM: u8 = 0;
/// C: src/main/fc/rc_modes.h:68 (`BOXCRASHFLIP`)
const BOX_CRASH_FLIP: u8 = 31;
/// C: src/main/config/feature.h:71 (`FEATURE_ESC_SENSOR`)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;
/// C: src/main/fc/runtime_config.h:54 (`ARMING_DISABLED_LOAD`)
const ARMING_DISABLED_LOAD: u32 = 1 << 11;
/// C: src/main/fc/runtime_config.h:72 (`ARMING_DISABLED_ARM_SWITCH`)
const ARMING_DISABLED_ARM_SWITCH: u32 = 1 << 29;
/// C: src/main/io/beeper.h:29 (`DSHOT_BEACON_GUARD_DELAY_US`)
const DSHOT_BEACON_GUARD_DELAY_US: i32 = 1_200_000;
/// C: src/main/osd/osd_warnings.h:23 (`OSD_WARNINGS_MAX_SIZE`)
const WARNINGS_MAX_SIZE: usize = 31;
/// C: src/main/osd/osd_warnings.h:24 (`OSD_WARNINGS_PREFFERED_SIZE`)
const WARNINGS_PREFFERED_SIZE: usize = 12;
/// C: src/main/osd/osd.h:366 (`OSD_GPS_RESCUE_DISABLED_WARNING_DURATION_US`)
const GPS_RESCUE_DISABLED_WARNING_DURATION_US: u32 = 5_000_000;
/// C: src/main/osd/osd.h:362 (`ESC_RPM_ALARM_OFF`)
const ESC_RPM_ALARM_OFF: i16 = -1;
/// C: src/main/osd/osd.h:364 (`ESC_CURRENT_ALARM_OFF`)
const ESC_CURRENT_ALARM_OFF: i16 = -1;
/// C: src/main/osd/osd.h:363 (`ESC_TEMP_ALARM_OFF`)
const ESC_TEMP_ALARM_OFF: u8 = 0;
/// C: src/main/sensors/battery.h:103 (`BATTERY_OK`)
const BATTERY_OK: u8 = 0;
/// C: src/main/sensors/battery.h:104 (`BATTERY_WARNING`)
const BATTERY_WARNING: u8 = 1;
/// C: src/main/sensors/battery.h:105 (`BATTERY_CRITICAL`)
const BATTERY_CRITICAL: u8 = 2;
/// C: src/main/rx/rx.h:245 (`LINK_QUALITY_MAX_VALUE`)
const LINK_QUALITY_MAX_VALUE: u16 = 1023;
/// C: src/main/rx/rx.h:211 (`LQ_SOURCE_RX_PROTOCOL_CRSF`)
const LQ_SOURCE_RX_PROTOCOL_CRSF: u8 = 1;
/// C: src/main/rx/rx.h:212 (`LQ_SOURCE_RX_PROTOCOL_GHST`)
const LQ_SOURCE_RX_PROTOCOL_GHST: u8 = 2;
/// C: src/main/common/axis.h:36 (`FD_PITCH`)
const FD_PITCH: usize = 1;

/// Namen der Startsperren in der Reihenfolge der Bits. C: src/main/fc/runtime_config.c:38
/// (`armingDisableFlagNames`)
#[rustfmt::skip]
pub(crate) const ARMING_DISABLE_FLAG_NAMES: [&str; 30] = [
    "NOGYRO", "FAILSAFE", "RXLOSS", "NOT_DISARMED", "BOXFAILSAFE", "RUNAWAY", "CRASH",
    "THROTTLE", "ANGLE", "BOOTGRACE", "NOPREARM", "LOAD", "CALIB", "CLI", "CMS", "BST", "MSP",
    "PARALYZE", "GPS", "RESCUE_SW", "DSHOT_TELEM", "REBOOT_REQD", "DSHOT_BBANG", "NO_ACC_CAL",
    "MOTOR_PROTO", "FLIP_SWITCH", "ALT_HOLD_SW", "POS_HOLD_SW", "AUTOPILOT_SW", "ARM_SWITCH",
];

/// Name eines Startsperren-Grunds; bei mehreren Bits der des niedrigsten. C: src/main/fc/runtime_config.c:96
/// (`getArmingDisableFlagName`)
fn arming_disable_flag_name(flag: u32) -> &'static str {
    if flag == 0 {
        return "NONE";
    }
    let lsb = flag & flag.wrapping_neg();
    let index = lsb.trailing_zeros() as usize;
    ARMING_DISABLE_FLAG_NAMES
        .get(index)
        .copied()
        .unwrap_or("UNKNOWN")
}

/// Messwerte eines Reglers für die Alarmprüfung. C: `escSensorData_t` (src/main/sensors/esc_sensor.h:37)
#[derive(Clone, Copy)]
struct EscAlarmData {
    /// 100 elektrische Umdrehungen je Minute. C: `rpm` (int16_t)
    rpm: i16,
    /// 0,01 A. C: `current` (int32_t)
    current: i32,
    /// °C. C: `temperature` (uint8_t)
    temperature: u8,
}

/// Wellendrehzahl je Minute aus dem Rohwert. C: src/main/drivers/dshot.c:393 (`erpmToRpm`),
/// dieselbe Rechnung wie [`crate::data::EscData::rpm`]
fn erpm_to_rpm(input: &Input, erpm: i16) -> f32 {
    input.data.esc.rpm(&EscReading {
        rpm: erpm,
        ..EscReading::default()
    })
}

/// C: src/main/osd/osd_warnings.c:83 (`isMotorActive`)
fn is_motor_active(input: &Input, motor: usize) -> bool {
    input.values.motor.get(motor).copied().unwrap_or(0.0) > input.values.motor_disarmed
}

/// Alarmbuchstaben eines Reglers in der Reihenfolge RPM, Strom, Temperatur.
/// C: src/main/osd/osd_warnings.c:87 (`checkEscAlarmConditions`)
fn esc_alarm_chars(input: &Input, data: &EscAlarmData, motor: usize) -> ([u8; 3], usize) {
    let cfg = input.cfg;
    let mut alarms = [0u8; 3];
    let mut pos = 0usize;
    // Drehzahlar alarm nur bei laufendem Motor
    if is_motor_active(input, motor)
        && data.rpm != 0
        && cfg.esc_rpm_alarm != ESC_RPM_ALARM_OFF
        && erpm_to_rpm(input, data.rpm) <= f32::from(cfg.esc_rpm_alarm)
    {
        alarms[pos] = b'R';
        pos += 1;
    }
    // Stromalarm unabhängig vom Drehzustand
    if data.current != 0
        && cfg.esc_current_alarm != ESC_CURRENT_ALARM_OFF
        && data.current >= i32::from(cfg.esc_current_alarm)
    {
        alarms[pos] = b'C';
        pos += 1;
    }
    // Temperaturalarm unabhängig vom Drehzustand
    if data.temperature != 0
        && cfg.esc_temp_alarm != ESC_TEMP_ALARM_OFF
        && data.temperature >= cfg.esc_temp_alarm
    {
        alarms[pos] = b'T';
        pos += 1;
    }
    (alarms, pos)
}

/// Reglerdaten je Motor aus der gewählten Quelle; `None`: C liefert keine Daten (`NULL`).
/// Über Draht liest C `getEscSensorData` (src/main/sensors/esc_sensor.c:160), sonst
/// `getDshotSensorData` (src/main/drivers/dshot.c:366). Dort ist die Temperatur nur gültig,
/// wenn das Temperatur-Bit in `telemetryTypes` steht; das Bild der Werte hält das über
/// `has_temperature` fest.
fn esc_data(input: &Input, motor: usize, is_dshot: bool) -> Option<EscAlarmData> {
    if is_dshot {
        let d = input.values.dshot.get(motor).copied().unwrap_or_default();
        (d.active != 0).then_some(EscAlarmData {
            rpm: d.erpm,
            current: d.current,
            temperature: if d.has_temperature != 0 {
                d.temperature
            } else {
                0
            },
        })
    } else {
        // Das Feature prüft der Aufrufer wie in C vor `buildEscWarningMessage`.
        input.data.esc.motors.get(motor).map(|r| EscAlarmData {
            rpm: r.rpm,
            current: r.current,
            temperature: r.temperature,
        })
    }
}

/// Baut die Regler-Warnung „ESC …“ auf; `true`: es gibt Alarme. C: src/main/osd/osd_warnings.c:114
/// (`buildEscWarningMessage`). Die Meldung entsteht in einem eigenen [`Text`], damit bei
/// Misserfolg keine Reste hinter der Länge stehen bleiben (C: `warningText[0] = '\0'`).
fn build_esc_warning_message(text: &mut Text, input: &Input, is_dshot: bool) -> bool {
    let mut msg = Text::new();
    msg.push_bytes(b"ESC");
    let mut esc_warning = false;
    for motor in 0..usize::from(input.data.motor_count) {
        let Some(data) = esc_data(input, motor, is_dshot) else {
            continue;
        };
        // Nur Motoren mit Alarmen erscheinen (problems only approach)
        let (alarms, alarm_len) = esc_alarm_chars(input, &data, motor);
        if alarm_len == 0 {
            continue;
        }
        // Platzbedarf: " " + Stellen der Motorennummer + Alarmbuchstaben
        let digits = if motor + 1 >= 10 { 2 } else { 1 };
        let needed = 1 + digits + alarm_len;
        if msg.len() + needed >= WARNINGS_MAX_SIZE {
            // '+' anzuhängen, wenn noch Platz ist
            if msg.len() < WARNINGS_MAX_SIZE - 1 {
                msg.push(b'+');
            }
            esc_warning = true;
            break;
        }
        let alarm_text = core::str::from_utf8(&alarms[..alarm_len]).unwrap_or("");
        msg.print(" %d%s", &[Arg::I((motor + 1) as i32), Arg::S(alarm_text)]);
        esc_warning = true;
    }
    if !esc_warning {
        text.clear();
        return false;
    }
    // Kurze Meldungen zentrieren
    let msg_len = msg.len();
    if msg_len < WARNINGS_PREFFERED_SIZE - 1 {
        let offset = (WARNINGS_PREFFERED_SIZE - msg_len) / 2;
        let old = msg;
        msg.clear();
        for _ in 0..offset {
            msg.push(b' ');
        }
        msg.push_bytes(old.as_bytes());
    }
    *text = msg;
    true
}

/// C: statische Variablen von `renderOsdWarning`
#[derive(Default)]
pub struct Warnings {
    /// C: `static timeUs_t armingDisabledUpdateTimeUs`
    arming_disabled_update_time_us: u32,
    /// C: `static armingDisableFlags_e armingDisabledDisplayFlag`
    arming_disabled_display_flag: u32,
}

impl Warnings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Text, Stufe und Blinken (`e.blink` ist immer `Some`). C: renderOsdWarning und SET_BLINK in
    /// osdElementWarnings. `true`: Der Aufrufer schaltet den sichtbaren Pieper aus.
    /// C: osdSetVisualBeeperState(false)
    pub fn draw(&mut self, e: &mut Element, input: &Input) -> bool {
        e.text.clear();
        let (attr, blinking, beeper_off) = self.render(&mut e.text, input);
        e.attr = attr;
        e.blink = Some(blinking);
        beeper_off
    }

    /// C: src/main/osd/osd_warnings.c:174 (`renderOsdWarning`).
    /// Liefert Stufe, Blinken und ob der sichtbare Pieper auszuschalten ist.
    fn render(&mut self, text: &mut Text, input: &Input) -> (u8, bool, bool) {
        let d = input.data;
        let v = input.values;
        let cfg = input.cfg;
        let now = v.now_us;

        // Rettung fehlgeschlagen; hat Vorrang vor RXLOSS, das sonst während der Rettung stünde
        if input.warns(warning::GPS_RESCUE_UNAVAILABLE)
            && d.mode(flight_mode::GPS_RESCUE)
            && v.rescue_ok == 0
        {
            text.push_bytes(b"RESCUE FAIL");
            return (severity::WARNING, true, false);
        }

        // Startsperre: die Gründe der Reihe nach durchgehen
        if input.warns(warning::ARMING_DISABLE) {
            if d.active(BOX_ARM) && d.arming_disable_flags != 0 {
                let mut flags = d.arming_disable_flags;
                // Den ARMSWITCH-Grund ausnehmen, solange ein anderer vorliegt
                if flags != ARMING_DISABLED_ARM_SWITCH {
                    flags &= !ARMING_DISABLED_ARM_SWITCH;
                }
                // Nach 0,5 s oder wenn der angezeigte Grund weg ist, zum nächsten wechseln
                if now.wrapping_sub(self.arming_disabled_update_time_us) as i32 > 500_000
                    || flags & self.arming_disabled_display_flag == 0
                {
                    self.arming_disabled_update_time_us = now;
                    let mut flag = self.arming_disabled_display_flag << 1;
                    let remaining = flags & !flag.wrapping_sub(1);
                    flag = remaining & remaining.wrapping_neg();
                    if flag == 0 {
                        // Kein Bit über dem bisherigen, von vorn beginnen
                        flag = flags & flags.wrapping_neg();
                    }
                    self.arming_disabled_display_flag = flag;
                }
                text.print(
                    "%s",
                    &[Arg::S(arming_disable_flag_name(
                        self.arming_disabled_display_flag,
                    ))],
                );
                return (severity::WARNING, false, false);
            }
            // Beim nächsten Mal wieder vom niedrigsten Bit beginnen
            self.arming_disabled_display_flag = 0;
        }

        // DShot-Beacon: Sperrzeit bis zum Scharfschalten
        if v.trying_to_arm != 0 && !d.armed() {
            let beacon_guard = now.wrapping_sub(v.beacon_time_us) as i32;
            // Verbleibende Zeit bis zum Ende der Sperre in Zehnteln einer Sekunde
            let arming_delay = DSHOT_BEACON_GUARD_DELAY_US
                .wrapping_sub(beacon_guard)
                .max(0)
                / 100_000;
            if beacon_guard < 500_000 {
                text.push_bytes(b" BEACON ON");
            } else {
                text.print(
                    "ARM IN %d.%d",
                    &[Arg::I(arming_delay / 10), Arg::I(arming_delay % 10)],
                );
            }
            return (severity::INFO, false, false);
        }

        if input.warns(warning::FAIL_SAFE) && d.failsafe_active != 0 {
            text.push_bytes(b"FAIL SAFE");
            return (severity::CRITICAL, true, false);
        }

        // Regler: Warnung bei verlorenem Motorausgang, Überhitzung oder zu hohem Strom
        if d.feature(FEATURE_ESC_SENSOR)
            && input.warns(warning::ESC_FAIL)
            && d.armed()
            && build_esc_warning_message(text, input, false)
        {
            return (severity::WARNING, true, false);
        }
        if v.dshot_enabled != 0
            && input.warns(warning::ESC_FAIL)
            && d.armed()
            && build_esc_warning_message(text, input, true)
        {
            return (severity::WARNING, true, false);
        }

        // Warnung im Flip-over-after-crash-Modus
        if input.warns(warning::CRASHFLIP) && d.active(BOX_CRASH_FLIP) {
            if v.crash_flip != 0 {
                // C: `CRASHFLIP_WARNING`
                text.push_bytes(b">CRASH FLIP<");
                return (severity::WARNING, false, false);
            }
            if !d.armed() {
                text.push_bytes(b"CRASHFLIP SW");
                return (severity::INFO, false, false);
            }
        }

        // Warnung im Startkontroll-Modus
        if input.warns(warning::LAUNCH_CONTROL) && v.launch_control != 0 {
            if d.has(sensors::ACC) {
                let pitch = (i32::from(d.attitude[FD_PITCH]) - i32::from(v.pitch_trim)) / 10;
                text.print("LAUNCH %d", &[Arg::I(pitch.clamp(-90, 90))]);
            } else {
                text.push_bytes(b"LAUNCH");
            }
            // Blinken, wenn der Gashebel nahe an der Startgas-Einstellung ist
            let blinking =
                i32::from(v.throttle_percent) >= (i32::from(v.launch_throttle) - 10).max(0);
            return (severity::INFO, blinking, false);
        }

        if input.warns(warning::RSSI) && input.rssi_percent() < cfg.rssi_alarm {
            text.push_bytes(b"RSSI LOW");
            return (severity::CRITICAL, true, false);
        }
        if input.warns(warning::RSSI_DBM) && v.rssi_dbm < cfg.rssi_dbm_alarm {
            text.push_bytes(b"RSSI DBM");
            return (severity::CRITICAL, true, false);
        }
        if input.warns(warning::RSNR) && v.rsnr < cfg.rsnr_alarm {
            text.push_bytes(b"RSNR LOW");
            return (severity::CRITICAL, true, false);
        }
        if input.warns(warning::LINK_QUALITY) && v.link_quality_percent < cfg.link_quality_alarm {
            text.push_bytes(b"LINK QUALITY");
            return (severity::CRITICAL, true, false);
        }

        if input.warns(warning::BATTERY_CRITICAL) && d.battery.state == BATTERY_CRITICAL {
            text.push_bytes(b" LAND NOW");
            return (severity::CRITICAL, true, false);
        }

        if input.warns(warning::LOAD) && d.arming_disable_flags & ARMING_DISABLED_LOAD != 0 {
            text.push_bytes(b"CPU OVERLOAD");
            return (severity::CRITICAL, true, false);
        }

        // Rettung ist konfiguriert, aber nicht verfügbar; Meldung nach 5 s wieder entfernen
        if input.warns(warning::GPS_RESCUE_UNAVAILABLE)
            && d.armed()
            && v.rescue_configured != 0
            && v.rescue_available == 0
            && (v
                .armed_time_us
                .wrapping_sub(GPS_RESCUE_DISABLED_WARNING_DURATION_US) as i32)
                < 0
        {
            text.push_bytes(b"RESCUE N/A");
            return (severity::WARNING, true, false);
        }
        if input.warns(warning::GPS_RESCUE_FAILING)
            && d.armed()
            && v.rescue_configured != 0
            && v.rescue_heading_ok == 0
        {
            text.push_bytes(b"HEADING N/A");
            return (severity::WARNING, true, false);
        }

        if d.mode(flight_mode::HEADFREE) {
            text.push_bytes(b"HEADFREE");
            return (severity::WARNING, true, false);
        }

        if input.warns(warning::CORE_TEMPERATURE)
            && i32::from(v.core_temperature) >= i32::from(cfg.core_temp_alarm)
        {
            text.print(
                "CORE %c: %3d%c",
                &[
                    Arg::C(symbol::TEMPERATURE),
                    Arg::I(format::temperature(input, i32::from(v.core_temperature))),
                    Arg::C(format::temperature_symbol(input)),
                ],
            );
            return (severity::WARNING, true, false);
        }

        if input.warns(warning::BATTERY_WARNING) && d.battery.state == BATTERY_WARNING {
            text.push_bytes(b"LOW BATTERY");
            return (severity::WARNING, true, false);
        }

        // Warnung, wenn die verbrauchten mAh über dem eingestellten Limit liegen
        let capacity_alarm = input.capacity_alarm();
        if input.warns(warning::OVER_CAP)
            && d.armed()
            && capacity_alarm > 0
            && d.battery.mah_drawn >= i32::from(capacity_alarm)
        {
            text.push_bytes(b"OVER CAP");
            return (severity::WARNING, true, false);
        }

        // Akku ist nicht mehr frisch und Battery-Continue ist aktiv. C: `hasUsedMAh`,
        // src/main/sensors/battery.c:659; die Werte tragen das Ergebnis bereits.
        if v.used_mah != 0 {
            text.push_bytes(b"BATTERY CONT");
            return (severity::INFO, false, false);
        }

        // Warnung, wenn der Akku nicht mehr frisch ist
        if input.warns(warning::BATTERY_NOT_FULL)
            && d.arming_flags & (arming_flag::ARMED | arming_flag::WAS_EVER_ARMED) == 0
            && d.battery.state == BATTERY_OK
            && d.battery.average_cell_voltage() < v.vbat_full_cell
        {
            text.push_bytes(b"BATT < FULL");
            return (severity::WARNING, false, false);
        }

        // Sichtbarer Pieper
        if input.warns(warning::VISUAL_BEEPER) && v.visual_beeper != 0 {
            text.push_bytes(b"  * * * *");
            return (severity::INFO, false, true);
        }

        // Sichtbare Meldung, dass die Chirp-Anregung fertig ist
        if v.chirp_repeat <= 1 {
            if v.chirp_finished != 0 {
                text.push_bytes(b"CHIRP EXC FINISHED");
                return (severity::INFO, true, false);
            }
        } else {
            if v.chirp_series_finished != 0 {
                text.print(
                    "CHIRP %u/%u FINISHED",
                    &[
                        Arg::U(u32::from(v.chirp_current)),
                        Arg::U(u32::from(v.chirp_repeat)),
                    ],
                );
                return (severity::INFO, true, false);
            }
            if v.chirp_finished != 0 {
                let axis = b"RPY"
                    .get(usize::from(v.chirp_axis))
                    .copied()
                    .unwrap_or(b'?');
                let just_done = v.chirp_current.wrapping_sub(1);
                text.print(
                    "CHIRP %c %u/%u DONE",
                    &[
                        Arg::C(axis),
                        Arg::U(u32::from(just_done)),
                        Arg::U(u32::from(v.chirp_repeat)),
                    ],
                );
                return (severity::INFO, false, false);
            }
        }

        (severity::NORMAL, false, false)
    }
}

/// Mit `osd_craftname_msgs`: Inhalt für den Modellnamen. Ersetzt den Text in `e`, solange
/// `blink_on` gilt oder keine Warnung ansteht. C: zweiter Teil von osdElementWarnings
/// (src/main/osd/osd_elements.c:2048)
pub fn craft_name(e: &mut Element, input: &Input, blink_on: bool) -> Option<[u8; 15]> {
    if input.cfg.osd_craftname_msgs == 0 {
        return None;
    }
    let v = input.values;
    // Ist keine Warnung gesetzt oder ist das Blinken aus, zeigen LQ und RSSI stattdessen.
    // Der Text entsteht neu, damit keine Reste der Warnung hinter der Länge stehen bleiben.
    if blink_on || e.text.is_empty() {
        let mut text = Text::new();
        match v.link_source {
            LQ_SOURCE_RX_PROTOCOL_CRSF => {
                // 0-99
                text.print(
                    "LQ %2d:%03d %3d",
                    &[
                        Arg::I(i32::from(v.rf_mode)),
                        Arg::I(i32::from(v.link_quality)),
                        Arg::I(i32::from(v.rssi_dbm)),
                    ],
                );
            }
            LQ_SOURCE_RX_PROTOCOL_GHST => {
                // 0-100
                text.print(
                    "LQ %03d %3d",
                    &[
                        Arg::I(i32::from(v.link_quality)),
                        Arg::I(i32::from(v.rssi_dbm)),
                    ],
                );
            }
            // 0-9, C: `rxGetLinkQuality() * 10 / LINK_QUALITY_MAX_VALUE` in int
            _ => {
                let mut quality =
                    (u32::from(v.link_quality) * 10 / u32::from(LINK_QUALITY_MAX_VALUE)) as u16;
                if quality >= 10 {
                    quality = 9;
                }
                text.print("LQ %1d", &[Arg::I(i32::from(quality))]);
            }
        }
        e.text = text;
    }
    // C: `strncpy(pilotConfigMutable()->craftName, element->buff, MAX_NAME_LENGTH - 1)`,
    // src/main/pg/pilot.h:26 (`MAX_NAME_LENGTH` ist 16); der Rest wird mit 0 aufgefüllt
    let mut name = [0u8; 15];
    for (slot, byte) in name.iter_mut().zip(e.text.as_bytes()) {
        *slot = *byte;
    }
    Some(name)
}
