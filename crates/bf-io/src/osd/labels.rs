// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Namen, Betriebsart und einfache Texte: Elemente, die nur einen Zustand oder
//! einen Namen zeigen. Wie in C hängt jede Funktion ihren Text an [`Element::text`]
//! an, ohne ihn vorher zu leeren.

use super::{format, item, symbol, Clock, Element, Input, Text};
use crate::data::flight_mode;
use bf_common::printf::Arg;

/// Schalter-Nummern aus `boxId_e`. C: src/main/fc/rc_modes.h:31
/// C: `BOXBLACKBOX`
const BOXBLACKBOX: u8 = 23;
/// C: `BOXACROTRAINER`
const BOXACROTRAINER: u8 = 41;
/// C: `BOXREADY`
const BOXREADY: u8 = 47;

/// C: src/main/pg/pilot.h:26 (`MAX_NAME_LENGTH`)
const MAX_NAME_LENGTH: usize = 16;
/// C: src/main/flight/pid.h:215 (`MAX_PROFILE_NAME_LENGTH`)
const MAX_PROFILE_NAME_LENGTH: usize = 8;
/// C: src/main/sensors/battery.h:50 (`MAX_BATTERY_PROFILE_NAME_LENGTH`)
const MAX_BATTERY_PROFILE_NAME_LENGTH: usize = 8;
/// C: src/main/osd/osd.h:37 (`OSD_PROFILE_NAME_LENGTH`)
const OSD_PROFILE_NAME_LENGTH: usize = 16;
/// C: src/main/pg/pilot.h:27 (`OSD_CUSTOM_MSG_COUNT`)
const OSD_CUSTOM_MSG_COUNT: usize = 4;
/// Bytes je Name in den hintereinanderliegenden Feldern (`…_LENGTH + 1`).
const NAME_STRIDE: usize = 17;

/// Das Stück `index` aus einem hintereinanderliegenden Namensfeld; ein Index ausserhalb
/// gibt ein leeres Stück. C liest dort hinter das Feld, das ist undefiniert.
fn piece(field: &[u8], index: usize) -> &[u8] {
    field
        .get(index * NAME_STRIDE..index * NAME_STRIDE + NAME_STRIDE)
        .unwrap_or(&[])
}

/// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
/// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
pub fn draw(e: &mut Element, input: &Input) {
    match e.item {
        item::CUSTOM_MSG0..=item::CUSTOM_MSG3 => custom_msg(e, input),
        item::ADJUSTMENT_RANGE => adjustment_range(e, input),
        item::BATTERY_PROFILE_NAME => battery_profile_name(e, input),
        item::TOTAL_FLIGHTS => total_flights(e, input),
        item::RATE_PROFILE_NAME => rate_profile_name(e, input),
        item::PID_PROFILE_NAME => pid_profile_name(e, input),
        item::PROFILE_NAME => osd_profile_name(e, input),
        item::DEBUG => debug(e, input),
        item::DEBUG2 => debug2(e, input),
        item::DISARMED => disarmed(e, input),
        item::FLYMODE => flymode(e, input),
        item::READY_MODE => ready_mode(e, input),
        item::POS_HOLD_READY => pos_hold_ready(e, input),
        item::LOG_STATUS => log_status(e, input),
        item::PIDRATE_PROFILE => pidrate_profile(e, input),
        item::ROLL_PIDS => pids(e, input, 0, "ROL"),
        item::PITCH_PIDS => pids(e, input, 1, "PIT"),
        item::YAW_PIDS => pids(e, input, 2, "YAW"),
        item::THROTTLE_POS => throttle_pos(e, input),
        item::AUX_VALUE => aux_value(e, input),
        item::CORE_TEMPERATURE => core_temperature(e, input),
        item::RTC_DATETIME => {
            clock(&mut e.text, &input.values.clock, e.kind);
        }
        _ => {}
    }
}

/// Hintergrund: `CRAFT_NAME`, `PILOT_NAME`.
/// C: src/main/osd/osd_elements.c:2401 (`osdElementBackgroundFunction`)
pub fn background(e: &mut Element, input: &Input) {
    match e.item {
        item::CRAFT_NAME => craft_name(e, input),
        item::PILOT_NAME => pilot_name(e, input),
        _ => {}
    }
}

/// Uhrzeit in der Darstellung `kind`; `false` und kein Text, wenn die Uhr nicht steht.
/// Die Werte in `clock` sind schon Ortszeit. C: src/main/osd/osd_elements.c:515
/// (`osdFormatRtcDateTime`), aufgerufen aus `osdElementRtcTime` (1877)
///
/// C-FIX(F-095): Für `kind` 0 und 3 rechnet C die Ortszeit ein zweites Mal aus, in 32 Bit, und liegt ab 2038 falsch.
pub fn clock(t: &mut Text, clock: &Clock, kind: u8) -> bool {
    if clock.valid == 0 {
        return false;
    }
    match kind {
        // OSD_ELEMENT_TYPE_3: nur die Zeit
        2 => t.print(
            "%02d:%02d:%02d",
            &[
                Arg::I(i32::from(clock.hours)),
                Arg::I(i32::from(clock.minutes)),
                Arg::I(i32::from(clock.seconds)),
            ],
        ),
        // OSD_ELEMENT_TYPE_2: Monat, Tag und Zeit
        1 => t.print(
            "%02d.%02d %02d:%02d",
            &[
                Arg::I(i32::from(clock.month)),
                Arg::I(i32::from(clock.day)),
                Arg::I(i32::from(clock.hours)),
                Arg::I(i32::from(clock.minutes)),
            ],
        ),
        // OSD_ELEMENT_TYPE_1 und default: `dateTimeFormatLocalShort`
        _ => t.print(
            "%04u-%02u-%02u %02u:%02u:%02u",
            &[
                Arg::U(u32::from(clock.year)),
                Arg::U(u32::from(clock.month)),
                Arg::U(u32::from(clock.day)),
                Arg::U(u32::from(clock.hours)),
                Arg::U(u32::from(clock.minutes)),
                Arg::U(u32::from(clock.seconds)),
            ],
        ),
    }
    true
}

/// C: src/main/osd/osd_elements.c:925 (`osdElementCustomMsg`)
fn custom_msg(e: &mut Element, input: &Input) {
    let msg_index = usize::from(e.item.saturating_sub(item::CUSTOM_MSG0));
    let message = piece(&input.pilot.message, msg_index);
    if msg_index < OSD_CUSTOM_MSG_COUNT && message.first().is_some_and(|c| *c != 0) {
        // C: strncpy mit MAX_NAME_LENGTH, dann Abschluss bei MAX_NAME_LENGTH
        e.text
            .push_bytes(message.get(..MAX_NAME_LENGTH).unwrap_or(message));
    } else {
        e.text
            .print("CUSTOM_MSG%d", &[Arg::I(msg_index as i32 + 1)]);
    }
}

/// C: src/main/osd/osd_elements.c:783 (`osdElementAdjustmentRange`)
fn adjustment_range(e: &mut Element, input: &Input) {
    // `getAdjustmentsRangeName() == NULL` ist ein leeres `adjustment_name`
    let name = &input.values.adjustment_name;
    if name.first().is_some_and(|c| *c != 0) {
        e.text.push_bytes(name);
        e.text
            .print(": %3d", &[Arg::I(input.values.adjustment_value)]);
    }
}

/// C: src/main/osd/osd_elements.c:772 (`osdElementBatteryProfileName`)
fn battery_profile_name(e: &mut Element, input: &Input) {
    let name = &input.values.battery_name;
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..MAX_BATTERY_PROFILE_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text.print(
            "BAT%d",
            &[Arg::I(i32::from(input.values.battery_profile) + 1)],
        );
    }
}

/// C: src/main/osd/osd_elements.c:1093 (`osdElementTotalFlights`)
fn total_flights(e: &mut Element, input: &Input) {
    // C weist den uint32_t einem int32_t zu
    e.text
        .print("#%d", &[Arg::I(input.values.total_flights as i32)]);
}

/// C: src/main/osd/osd_elements.c:1101 (`osdElementRateProfileName`)
fn rate_profile_name(e: &mut Element, input: &Input) {
    let name = &input.values.rate_name;
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..MAX_PROFILE_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text.print(
            "RATE_%u",
            &[Arg::U(u32::from(input.values.rate_profile) + 1)],
        );
    }
}

/// C: src/main/osd/osd_elements.c:1110 (`osdElementPidProfileName`)
fn pid_profile_name(e: &mut Element, input: &Input) {
    let name = &input.values.pid_name;
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..MAX_PROFILE_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text
            .print("PID_%u", &[Arg::U(u32::from(input.values.pid_profile) + 1)]);
    }
}

/// C: src/main/osd/osd_elements.c:1121 (`osdElementOsdProfileName`)
fn osd_profile_name(e: &mut Element, input: &Input) {
    let profile_index = input.values.osd_profile;
    // C liest `profile[profileIndex - 1]`; Index 0 oder über dem Feld ist dort undefiniert,
    // hier bleibt das Stück leer und es erscheint der Ersatzname.
    let name = piece(
        &input.cfg.profile,
        usize::from(profile_index.wrapping_sub(1)),
    );
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..OSD_PROFILE_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text.print("OSD_%u", &[Arg::U(u32::from(profile_index))]);
    }
}

/// C: src/main/osd/osd_elements.c:1066 (`osdElementDebug`)
fn debug(e: &mut Element, input: &Input) {
    let d = &input.values.debug;
    e.text.print(
        "DBG %5d %5d %5d %5d",
        &[
            Arg::I(i32::from(d[0])),
            Arg::I(i32::from(d[1])),
            Arg::I(i32::from(d[2])),
            Arg::I(i32::from(d[3])),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:1071 (`osdElementDebug2`)
fn debug2(e: &mut Element, input: &Input) {
    let d = &input.values.debug;
    e.text.print(
        "D2  %5d %5d %5d %5d",
        &[
            Arg::I(i32::from(d[4])),
            Arg::I(i32::from(d[5])),
            Arg::I(i32::from(d[6])),
            Arg::I(i32::from(d[7])),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:1076 (`osdElementDisarmed`)
fn disarmed(e: &mut Element, input: &Input) {
    if !input.data.armed() {
        e.text.push_bytes(b"DISARMED");
    }
}

/// C: src/main/osd/osd_elements.c:1173 (`osdElementFlymode`), ohne `ENABLE_RESCUE_PLAN`.
/// Der Chirp-Zweig (`USE_CHIRP`) bleibt erhalten; der C-Vergleichsbau hat ihn nicht.
fn flymode(e: &mut Element, input: &Input) {
    let d = input.data;
    // Note that flight mode display has precedence in what to display, FS first, ACRO last
    if d.mode(flight_mode::FAILSAFE) {
        e.text.push_bytes(b"!FS!");
    } else if d.mode(flight_mode::GPS_RESCUE) {
        e.text.push_bytes(b"RESC");
    } else if d.mode(flight_mode::HEADFREE) {
        e.text.push_bytes(b"HEAD");
    } else if d.mode(flight_mode::PASSTHRU) {
        e.text.push_bytes(b"PASS");
    } else if d.mode(flight_mode::POS_HOLD) {
        e.text.push_bytes(b"POSH");
    } else if d.mode(flight_mode::ALT_HOLD) {
        e.text.push_bytes(b"ALTH");
    } else if d.mode(flight_mode::CHIRP) {
        chirp(e, input);
    } else if d.mode(flight_mode::ANGLE) {
        e.text.push_bytes(b"ANGL");
    } else if d.mode(flight_mode::HORIZON) {
        e.text.push_bytes(b"HOR ");
    } else if d.active(BOXACROTRAINER) {
        e.text.push_bytes(b"ATRN");
    } else if d.airmode != 0 {
        e.text.push_bytes(b"AIR ");
    } else {
        e.text.push_bytes(b"ACRO");
    }
}

/// Chirp-Zweig von `osdElementFlymode`. C: src/main/osd/osd_elements.c:1194 (`USE_CHIRP`)
fn chirp(e: &mut Element, input: &Input) {
    // C: static const char axisChar[] = "RPY"; ein Achsenwert darüber liest in C
    // hinter das Feld, das ist undefiniert.
    let axis = b"RPY"
        .get(usize::from(input.values.chirp_axis))
        .copied()
        .unwrap_or(b'?');
    let v = input.values;
    if v.chirp_repeat <= 1 {
        // Der zusätzliche Check auf `pidChirpIsFinished()` gibt sichtbare Rückmeldung
        // für Nutzer, die keine Warnungen in ihrer Brille haben
        if v.chirp_finished == 0 {
            e.text.push_bytes(b"CHIR");
        } else {
            e.text.print("%cFIN", &[Arg::C(axis)]);
        }
    } else if v.chirp_series_finished != 0 {
        e.text.print("%cFIN", &[Arg::C(axis)]);
    } else {
        e.text.print(
            "%c%u/%u",
            &[
                Arg::C(axis),
                Arg::U(u32::from(v.chirp_current)),
                Arg::U(u32::from(v.chirp_repeat)),
            ],
        );
    }
}

/// C: src/main/osd/osd_elements.c:1229 (`osdElementReadyMode`)
fn ready_mode(e: &mut Element, input: &Input) {
    if input.data.active(BOXREADY) && !input.data.armed() {
        e.text.push_bytes(b"READY");
    }
}

/// C: src/main/osd/osd_elements.c:1237 (`osdElementPosHoldReady`)
fn pos_hold_ready(e: &mut Element, input: &Input) {
    if input.values.pos_hold_ready != 0 {
        e.text.push_bytes(b"POSH RDY");
    }
}

/// C: src/main/osd/osd_elements.c:1581 (`osdElementLogStatus`)
fn log_status(e: &mut Element, input: &Input) {
    if !input.data.active(BOXBLACKBOX) {
        return;
    }
    let v = input.values;
    if v.log_working == 0 {
        e.text.print("%c!", &[Arg::C(symbol::BBLOG)]);
    } else if v.log_full != 0 {
        e.text.print("%c>", &[Arg::C(symbol::BBLOG)]);
    } else if v.log_number >= 0 {
        e.text
            .print("%c%d", &[Arg::C(symbol::BBLOG), Arg::I(v.log_number)]);
    } else {
        e.text.print("%c", &[Arg::C(symbol::BBLOG)]);
    }
}

/// C: src/main/osd/osd_elements.c:1796 (`osdElementPidRateProfile`)
fn pidrate_profile(e: &mut Element, input: &Input) {
    e.text.print(
        "%d-%d",
        &[
            Arg::I(i32::from(input.values.pid_profile) + 1),
            Arg::I(i32::from(input.values.rate_profile) + 1),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:504 (`osdFormatPID`); die Aufrufer `osdElementPidsRoll`
/// (1806), `osdElementPidsPitch` (1801) und `osdElementPidsYaw` (1811) übergeben die Achse
/// Roll, Pitch, Yaw mit der Bezeichnung "ROL", "PIT", "YAW".
fn pids(e: &mut Element, input: &Input, axis: usize, label: &str) {
    let Some(row) = input.pid.get(axis) else {
        // C liest hier ausserhalb des Feldes, das ist undefiniert
        return;
    };
    e.text.print(
        "%s %3d %3d %3d %3d %3d",
        &[
            Arg::S(label),
            Arg::I(i32::from(row[0])),
            Arg::I(i32::from(row[1])),
            Arg::I(i32::from(row[2])),
            Arg::I(i32::from(row[3])),
            Arg::I(i32::from(row[4])),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:1976 (`osdElementThrottlePosition`)
fn throttle_pos(e: &mut Element, input: &Input) {
    e.text.print(
        "%c%3d",
        &[
            Arg::C(symbol::THR),
            Arg::I(i32::from(input.values.throttle_percent)),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:2043 (`osdElementAuxValue`)
fn aux_value(e: &mut Element, input: &Input) {
    e.text.print(
        "%c%d",
        &[
            Arg::C(input.cfg.aux_symbol),
            Arg::I(i32::from(input.values.aux_value)),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:937 (`osdElementCoreTemperature`); der C-Vergleichsbau
/// hat das Element nicht (`USE_ADC_INTERNAL` ist dort aus).
fn core_temperature(e: &mut Element, input: &Input) {
    e.text.print(
        "C%c%3d%c",
        &[
            Arg::C(symbol::TEMPERATURE),
            Arg::I(format::temperature(
                input,
                i32::from(input.values.core_temperature),
            )),
            Arg::C(format::temperature_symbol(input)),
        ],
    );
}

/// C: src/main/osd/osd_elements.c:994 (`osdBackgroundCraftName`)
fn craft_name(e: &mut Element, input: &Input) {
    let name = &input.pilot.craftName;
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..MAX_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text.push_bytes(b"CRAFT_NAME");
    }
}

/// C: src/main/osd/osd_elements.c:1083 (`osdBackgroundPilotName`)
fn pilot_name(e: &mut Element, input: &Input) {
    let name = &input.pilot.pilotName;
    if name.first().is_some_and(|c| *c != 0) {
        e.text
            .push_upper(name.get(..MAX_NAME_LENGTH).unwrap_or(name));
    } else {
        e.text.push_bytes(b"PILOT_NAME");
    }
}
