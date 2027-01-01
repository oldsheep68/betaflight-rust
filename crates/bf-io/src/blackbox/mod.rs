// SPDX-License-Identifier: GPL-3.0-or-later
//! Flugschreiber.
//!
//! Gemeinsame Typen; der Aufrufer füllt [`MainState`], [`SlowState`] und die GPS-Daten.
//! Flügelflugzeuge (`USE_WING`) und Staurohr (`USE_PITOT`) gibt es in der Portierung nicht.

pub mod device;
pub mod download;
pub mod encoding;
pub mod fields;
pub mod frames;
pub mod header;
pub mod recorder;
pub mod schedule;
pub mod sdcard;
pub mod sysinfo;

/// Abwählbare Feldgruppen, Bits von `BlackboxConfig::fields_disabled_mask`. C: `flightLogFieldSelect_e`
pub mod field {
    pub const PID: u8 = 0;
    pub const RC_COMMANDS: u8 = 1;
    pub const SETPOINT: u8 = 2;
    pub const BATTERY: u8 = 3;
    pub const MAG: u8 = 4;
    pub const ALTITUDE: u8 = 5;
    pub const RSSI: u8 = 6;
    pub const GYRO: u8 = 7;
    pub const ATTITUDE: u8 = 8;
    pub const ACC: u8 = 9;
    pub const DEBUG_LOG: u8 = 10;
    pub const MOTOR: u8 = 11;
    pub const GPS: u8 = 12;
    pub const RPM: u8 = 13;
    pub const GYROUNFILT: u8 = 14;
    pub const SERVO: u8 = 15;
}

/// Bedingungen, unter denen ein Feld aufgezeichnet wird. C: `flightLogFieldCondition_e`
pub mod condition {
    pub const ALWAYS: u8 = 0;
    /// Mindestens 1 Motor, bis `AT_LEAST_MOTORS_1 + 7`: mindestens 8
    pub const AT_LEAST_MOTORS_1: u8 = 1;
    pub const TRICOPTER: u8 = 9;
    /// Motor 1 meldet die Drehzahl, bis `MOTOR_1_HAS_RPM + 7`
    pub const MOTOR_1_HAS_RPM: u8 = 10;
    pub const SERVOS: u8 = 18;
    pub const MAG: u8 = 19;
    pub const BARO: u8 = 20;
    pub const VBAT: u8 = 21;
    pub const AMPERAGE_ADC: u8 = 22;
    pub const RANGEFINDER: u8 = 23;
    pub const RSSI: u8 = 24;
    pub const PID: u8 = 25;
    /// D-Anteil der Achse 0 ist nicht 0, bis `NONZERO_PID_D_0 + 2`
    pub const NONZERO_PID_D_0: u8 = 26;
    pub const RC_COMMANDS: u8 = 29;
    pub const SETPOINT: u8 = 30;
    pub const NOT_LOGGING_EVERY_FRAME: u8 = 31;
    pub const GYRO: u8 = 32;
    pub const GYROUNFILT: u8 = 33;
    pub const ACC: u8 = 34;
    pub const DEBUG_LOG: u8 = 35;
    pub const ATTITUDE: u8 = 36;
    pub const PITOT: u8 = 37;
    pub const NEVER: u8 = 38;
}

/// Erfüllte Bedingungen, ein Bit je [`condition`]. Sie ändern sich während einer Aufzeichnung nicht.
/// C: `blackboxConditionCache`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conditions(pub u64);

impl Conditions {
    /// C: `testBlackboxCondition`
    pub fn has(self, condition: u8) -> bool {
        self.0 >> (condition & 63) & 1 != 0
    }
}

/// Ein Messpunkt, Reihenfolge wie in C. C: `blackboxMainState_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MainState {
    /// µs
    pub time: u32,
    pub pid_p: [i32; 3],
    pub pid_i: [i32; 3],
    pub pid_d: [i32; 3],
    pub pid_f: [i32; 3],
    /// Nur für Flügelflugzeuge, immer 0
    pub pid_s: [i32; 3],
    pub rc_command: [i16; 4],
    pub setpoint: [i16; 4],
    pub gyro: [i16; 3],
    pub gyro_unfiltered: [i16; 3],
    pub acc: [i16; 3],
    /// x, y, z; w ist immer positiv
    pub quaternion: [i16; 3],
    pub debug: [i16; 8],
    pub motor: [i16; 8],
    pub servo: [i16; 8],
    pub erpm: [i16; 8],
    pub vbat: u16,
    pub amperage: i32,
    pub baro_alt: i32,
    pub mag: [i16; 3],
    /// Abstandssensor, cm. C: `surfaceRaw`
    pub surface: i32,
    pub rssi: u16,
}

/// Selten geänderte Werte. C: `blackboxSlowState_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlowState {
    /// Untere 32 Bit der Betriebsarten. C: `rcModeActivationMask`
    pub flight_mode_flags: u32,
    pub state_flags: u8,
    /// C: `failsafePhase`
    pub failsafe_phase: u8,
    pub rx_signal: bool,
    pub rx_channels_valid: bool,
}

/// Ziel der Aufzeichnung: serielle Schnittstelle, Flash oder Speicherkarte. C: blackbox/blackbox_io.c
pub trait Device: encoding::Sink {
    /// `false`: Aufzeichnung ist nicht möglich. C: `blackboxDeviceOpen`
    fn open(&mut self) -> bool;
    /// `true`: bereit für die Kopfzeilen. C: `blackboxDeviceBeginLog`
    fn begin_log(&mut self) -> bool;
    /// Beendet die Aufzeichnung; `retain`: es wurde etwas aufgezeichnet. `true`: fertig. C: `blackboxDeviceEndLog`
    fn end_log(&mut self, retain: bool) -> bool;
    /// C: `blackboxDeviceClose`
    fn close(&mut self);
    /// C: `blackboxDeviceFlush`
    fn flush(&mut self);
    /// `true`: alles geschrieben. C: `blackboxDeviceFlushForce`
    fn flush_force(&mut self) -> bool;
    /// C: `blackboxDeviceFlushForceComplete`
    fn flush_complete(&mut self) -> bool {
        self.flush_force()
    }
    /// C: `isBlackboxDeviceFull`
    fn is_full(&self) -> bool;
    /// Freie Bytes im Sendepuffer
    fn free_space(&mut self) -> i32;
    /// Kopfzeilen: so viele Bytes darf jeder Takt zusätzlich schreiben. C: `blackboxMaxHeaderBytesPerIteration`
    fn header_bytes_per_iteration(&self) -> u8;
    /// Löscht alle Aufzeichnungen, nur Flash. C: `blackboxEraseAll`
    fn erase_all(&mut self) {}
    /// C: `isBlackboxErased`
    fn is_erased(&mut self) -> bool {
        true
    }
}

/// Bytes, die die Kopfzeilen in diesem Takt noch schreiben dürfen. C: `blackboxHeaderBudget`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Budget(pub i32);

impl Budget {
    /// C: `BLACKBOX_TARGET_HEADER_BUDGET_PER_ITERATION`
    pub const PER_ITERATION: i32 = 64;
    /// C: `BLACKBOX_MAX_ACCUMULATED_HEADER_BUDGET`
    pub const MAX: i32 = 256;

    /// Einmal je Takt. C: src/main/blackbox/blackbox_io.c:725 (`blackboxReplenishHeaderBudget`)
    pub fn replenish(&mut self, device: &mut impl Device) {
        let more = self.0 + i32::from(device.header_bytes_per_iteration());
        self.0 = device.free_space().min(more).min(Self::MAX);
    }

    /// Passen `bytes` noch? Zieht nichts ab. C: src/main/blackbox/blackbox_io.c:772 (`blackboxDeviceReserveBufferSpace`)
    pub fn reserve(&self, device: &mut impl Device, bytes: i32) -> bool {
        if bytes <= self.0 {
            return true;
        }
        if bytes > device.free_space() {
            // C ruft das nur beim Flash auf; an der seriellen Schnittstelle bewirkt es nichts
            device.flush_force();
        }
        false
    }
}
