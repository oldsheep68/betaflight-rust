// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c

use bf_common::sbuf::Writer;
use bf_config::pg::{self, Config};

/// C: src/main/msp/msp_protocol.h:173 (`MSP_RAW_IMU`)
pub const MSP_RAW_IMU: u16 = 102;

/// C: src/main/msp/msp_protocol.h:175 (`MSP_MOTOR`)
pub const MSP_MOTOR: u16 = 104;
/// C: src/main/msp/msp_protocol.h:206 (`MSP_MOTOR_TELEMETRY`)
pub const MSP_MOTOR_TELEMETRY: u16 = 139;

/// C: src/main/msp/msp_protocol.h:176 (`MSP_RC`)
pub const MSP_RC: u16 = 105;

/// C: src/main/msp/msp_protocol.h:179 (`MSP_ATTITUDE`)
pub const MSP_ATTITUDE: u16 = 108;

/// C: src/main/msp/msp_protocol.h:181 (`MSP_ANALOG`)
pub const MSP_ANALOG: u16 = 110;

/// C: src/main/msp/msp_protocol.h:197 (`MSP_BATTERY_STATE`)
pub const MSP_BATTERY_STATE: u16 = 130;

/// C: src/main/msp/msp_protocol.h (`MSP_ATTITUDE_QUATERNION`)
pub const MSP_ATTITUDE_QUATERNION: u16 = 167;

// PGNs der in dieser Datei benutzten Parametergruppen.
// C: `PG_*` in den jeweiligen `pg`/`PG_DECLARE` Fundstellen.
const PG_BATTERY_PROFILES: u16 = 561;
const PG_SYSTEM_CONFIG: u16 = 18;

/// Meldung eines Motorreglers, wie `MSP_MOTOR_TELEMETRY` sie überträgt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EscView {
    /// C: `lrintf(getDshotRpm(i))`
    pub rpm: u32,
    /// Ungültige Antworten in 0,01 %; schweigt der Regler, 10000
    pub invalid_percent: u16,
    /// Grad Celsius
    pub temperature: u8,
    pub voltage: u16,
    pub current: u16,
}

/// Momentaufnahme der Flugdaten, vom Aufrufer gefüllt.
/// C: die globalen Variablen, die `mspFcProcessOutCommand` liest
/// (`attitude.values`, `rcData`, `motor[]`, `acc.accADC`, `gyro.gyroADCf`,
/// `voltageMeter`, `currentMeter`, `rssi`, `batteryCellCount`,
/// `flightModeFlags`, `rcModeActivationMask`, `armingFlags`).
#[derive(Clone, Debug, Default)]
pub struct FlightView {
    /// C: `getMotorCount()`
    pub motor_count: u8,
    /// Meldungen der Motorregler, ohne Telemetrie alles 0
    pub esc: [EscView; 8],
    /// C: `attitude.values` — Roll, Nick, Gier in 0,1°
    pub attitude: [i16; 3],
    /// C: `imuAttitudeQuaternion` als w, x, y, z
    pub quaternion: [f32; 4],
    /// C: `rcNormToUs(rcGetChannel(i))` für i in 0..`channels`
    pub rc_us: [u16; 18],
    /// C: `rxRuntimeState.channelCount`
    pub channels: u8,
    /// C: `motorConvertToExternal(motor[i])` für i in 0..8
    pub motors: [u16; 8],
    /// C: `acc.accADC.v` (roh, vor `lrintf`)
    pub acc: [f32; 3],
    /// C: `gyroRateDps(i)` für i in 0..3
    pub gyro_dps: [i16; 3],
    /// C: `getBatteryCellCount()`
    pub cells: u8,
    /// C: `getBatteryVoltage()` (`voltageMeter.displayFiltered`, 0,01 V)
    pub vbat: u16,
    /// C: `getAmperage()` (0,01 A)
    pub amperage: i32,
    /// C: `getMAhDrawn()` (mAh)
    pub mah: i32,
    /// C: `getRssi()`
    pub rssi: u16,
    /// C: `getBatteryState()` (`batteryState_e`)
    pub battery_state: u8,
    /// C: `flightModeFlags`
    pub flight_modes: u16,
    /// C: `rcModeActivationMask` — Bit i gesetzt, wenn Box-ID i aktiv ist
    pub boxes: u64,
    /// C: `ARMING_FLAG(ARMED)`
    pub armed: bool,
    /// C: `getArmingDisableFlags()`
    pub arming_disable: u32,
}

/// C: src/main/msp/msp.c:990
/// `u16` little-endian aus einer Parametergruppe.
fn pg_u16(cfg: &Config, pgn: u16, off: usize) -> u16 {
    match pg::find(pgn) {
        Some(idx) => cfg.u16_at(idx, off),
        None => 0,
    }
}

/// C: src/main/msp/msp.c:990
/// `u8` aus einer Parametergruppe.
fn pg_u8(cfg: &Config, pgn: u16, off: usize) -> u8 {
    match pg::find(pgn) {
        Some(idx) => cfg.u8_at(idx, off),
        None => 0,
    }
}

/// C: src/main/config/config.c:154 (`getCurrentBatteryProfileIndex`)
fn current_battery_profile_index(cfg: &Config) -> u8 {
    pg_u8(cfg, PG_SYSTEM_CONFIG, 16)
}

/// C: src/main/sensors/battery.c:607 (`getLegacyBatteryVoltage`)
/// `(vbat + 5) / 10`, in C als `uint16_t` zurückgegeben.
fn legacy_battery_voltage(vbat: u16) -> u16 {
    ((vbat as i32 + 5) / 10) as u16
}

/// C: src/main/msp/msp.c:850 (`MSP_ANALOG`).
fn analog_reply(v: &FlightView, w: &mut Writer) {
    // `(uint8_t)constrain(getLegacyBatteryVoltage(), 0, 255)`
    w.u8((legacy_battery_voltage(v.vbat) as i32).clamp(0, 255) as u8);
    // `(uint16_t)constrain(getMAhDrawn(), 0, 0xFFFF)`
    w.u16(v.mah.clamp(0, 0xFFFF) as u16);
    // `getRssi()`
    w.u16(v.rssi);
    // `(int16_t)constrain(getAmperage(), -0x8000, 0x7FFF)`
    w.u16(v.amperage.clamp(-0x8000, 0x7FFF) as i16 as u16);
    // `getBatteryVoltage()`
    w.u16(v.vbat);
}

/// C: src/main/msp/msp.c:882 (`MSP_BATTERY_STATE`).
fn battery_state_reply(v: &FlightView, cfg: &Config, w: &mut Writer) {
    // `(uint8_t)constrain(getBatteryCellCount(), 0, 255)`
    w.u8(v.cells);
    // `currentBatteryProfile->batteryCapacity`
    let profile = current_battery_profile_index(cfg) as usize;
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, profile * 22 + 8));
    // `(uint8_t)constrain(getLegacyBatteryVoltage(), 0, 255)`
    w.u8((legacy_battery_voltage(v.vbat) as i32).clamp(0, 255) as u8);
    // `(uint16_t)constrain(getMAhDrawn(), 0, 0xFFFF)`
    w.u16(v.mah.clamp(0, 0xFFFF) as u16);
    // `(int16_t)constrain(getAmperage(), -0x8000, 0x7FFF)`
    w.u16(v.amperage.clamp(-0x8000, 0x7FFF) as i16 as u16);
    // `(uint8_t)getBatteryState()`
    w.u8(v.battery_state);
    // `getBatteryVoltage()`
    w.u16(v.vbat);
}

/// C: src/main/msp/msp.c:1250 (`MSP_RAW_IMU`).
/// Magnetwerte sind 0 (`USE_MAG` ist im Port nicht definiert).
fn raw_imu_reply(v: &FlightView, w: &mut Writer) {
    for i in 0..3 {
        // `sbufWriteU16(dst, lrintf(acc.accADC.v[i]))` mit `USE_ACC`.
        // `lrintf` rundet zur geraden Zahl; das Ergebnis wird zu `u16`
        // abgeschnitten wie die implizite Konvertierung in C.
        let acc = libm::rintf(v.acc[i]) as i32;
        w.u16(acc as u16);
    }
    for i in 0..3 {
        // `sbufWriteU16(dst, gyroRateDps(i))` — `gyro_dps` hält den
        // bereits von `gyroRateDps` gerundeten Wert.
        w.u16(v.gyro_dps[i] as u16);
    }
    for _ in 0..3 {
        // `USE_MAG` nicht definiert: `sbufWriteU16(dst, 0)`.
        w.u16(0);
    }
}

/// C: src/main/msp/msp.c:1303 (`MSP_MOTOR`).
/// Der Aufrufer trägt 0 ein, wo C `!motorIsEnabled()` oder
/// `!motorIsMotorEnabled(i)` melden würde.
fn motor_reply(v: &FlightView, w: &mut Writer) {
    for i in 0..8 {
        w.u16(v.motors[i]);
    }
}

/// C: src/main/msp/msp.c:1319 (`MSP_MOTOR_TELEMETRY`) ohne `ESC_SENSOR`: Der
/// Verbrauch kommt in C nur von dort und bleibt 0.
fn motor_telemetry_reply(v: &FlightView, w: &mut Writer) {
    w.u8(v.motor_count);
    for esc in v.esc.iter().take(usize::from(v.motor_count)) {
        w.u32(esc.rpm);
        w.u16(esc.invalid_percent);
        w.u8(esc.temperature);
        w.u16(esc.voltage);
        w.u16(esc.current);
        w.u16(0);
    }
}

/// C: src/main/msp/msp.c:1422 (`MSP_RC`).
fn rc_reply(v: &FlightView, w: &mut Writer) {
    for i in 0..v.channels as usize {
        if let Some(us) = v.rc_us.get(i) {
            w.u16(*us);
        }
    }
}

/// C: src/main/msp/msp.c:1426 (`MSP_ATTITUDE`).
/// Gier in ganzen Grad (`DECIDEGREES_TO_DEGREES` = `/ 10`),
/// Roll und Nick in 0,1°.
fn attitude_reply(v: &FlightView, w: &mut Writer) {
    w.u16(v.attitude[0] as u16);
    w.u16(v.attitude[1] as u16);
    // `DECIDEGREES_TO_DEGREES(attitude.values.yaw)`: ganzzahlige
    // Division durch 10, Ergebnis als `u16` abgeschnitten.
    w.u16((v.attitude[2] / 10) as u16);
}

/// C: src/main/msp/msp.c:850 (`MSP_ANALOG`) bis `src/main/msp/msp.c:1430`
/// (`MSP_ATTITUDE`). `false`, wenn der Befehl nicht in diesem Modul
/// beantwortet wird.
pub fn reply(cmd: u16, v: &FlightView, cfg: &Config, w: &mut Writer) -> bool {
    match cmd {
        MSP_RAW_IMU => raw_imu_reply(v, w),
        MSP_MOTOR => motor_reply(v, w),
        MSP_MOTOR_TELEMETRY => motor_telemetry_reply(v, w),
        MSP_RC => rc_reply(v, w),
        MSP_ATTITUDE => attitude_reply(v, w),
        // C: msp.c:2240
        MSP_ATTITUDE_QUATERNION => {
            for v in v.quaternion {
                w.u16(libm::rintf(v * 0x7FFF as f32) as i32 as i16 as u16);
            }
        }
        MSP_ANALOG => analog_reply(v, w),
        MSP_BATTERY_STATE => battery_state_reply(v, cfg, w),
        _ => return false,
    }
    true
}

/// C: src/main/fc/runtime_config.h:108 (`BOXID_TO_FLIGHT_MODE_MAP_INITIALIZER`).
/// Abbildung von Box-ID auf das Bit in `flightModeFlags` für die
/// Flugmodus-Boxen 1..=11. Index 0 (BOXARM) wird nicht benutzt.
const BOX_ID_TO_FLIGHT_MODE_MAP: [u8; 12] = [
    0,  // 0: BOXARM (separat behandelt)
    0,  // 1: BOXANGLE      -> ANGLE_MODE      (1 << 0)
    1,  // 2: BOXHORIZON    -> HORIZON_MODE    (1 << 1)
    2,  // 3: BOXMAG        -> MAG_MODE        (1 << 2)
    3,  // 4: BOXALTHOLD    -> ALT_HOLD_MODE   (1 << 3)
    6,  // 5: BOXHEADFREE   -> HEADFREE_MODE   (1 << 6)
    7,  // 6: BOXCHIRP      -> CHIRP_MODE      (1 << 7)
    8,  // 7: BOXPASSTHRU   -> PASSTHRU_MODE   (1 << 8)
    10, // 8: BOXFAILSAFE   -> FAILSAFE_MODE   (1 << 10)
    5,  // 9: BOXPOSHOLD    -> POS_HOLD_MODE   (1 << 5)
    11, // 10: BOXGPSRESCUE -> GPS_RESCUE_MODE (1 << 11)
    12, // 11: BOXAUTOPILOT -> AUTOPILOT_MODE  (1 << 12)
];

/// C: src/main/fc/rc_modes.h:44 (`BOXID_FLIGHTMODE_LAST` = BOXAUTOPILOT).
const BOX_ID_FLIGHTMODE_LAST: u8 = 11;

/// C: src/main/msp/msp_box.c:406 (`getBoxIdState`).
/// BOXARM (0) liest `ARMING_FLAG(ARMED)` aus `armingFlags`, die
/// Flugmodus-Boxen 1..=11 lesen `flightModeFlags` über die Abbildung
/// oben, alle anderen Box-IDs lesen `rcModeActivationMask`.
pub fn box_state(armed: bool, flight_modes: u16, boxes: u64, box_id: u8) -> bool {
    if box_id == 0 {
        armed
    } else if box_id <= BOX_ID_FLIGHTMODE_LAST {
        match BOX_ID_TO_FLIGHT_MODE_MAP.get(box_id as usize) {
            Some(&bit) => flight_modes & (1u16 << bit) != 0,
            None => false,
        }
    } else {
        boxes.checked_shr(u32::from(box_id)).unwrap_or(0) & 1 != 0
    }
}

/// C: src/main/msp/msp_box.c:428 (`packFlightModeFlags`).
/// Packt die Zustandsbits der aktiven Box-IDs in der Reihenfolge des
/// aktiven Sets: Bit `j` im Ergebnis ist gesetzt, wenn `getBoxIdState`
/// für die `j`-te aktive Box-ID `true` liefert. `active_ids` sind die
/// aktiven Box-IDs in aufsteigender Reihenfolge.
pub fn pack_modes(v: &FlightView, active_ids: &[u8]) -> u64 {
    let mut result = 0u64;
    for (idx, &box_id) in active_ids.iter().enumerate() {
        if idx >= 64 {
            break;
        }
        if box_state(v.armed, v.flight_modes, v.boxes, box_id) {
            result |= 1u64 << idx;
        }
    }
    result
}
