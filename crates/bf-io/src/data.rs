// SPDX-License-Identifier: GPL-3.0-or-later
//! Abbild des Flugzustands für Telemetrie, Anzeige und Flugschreiber. Der Aufrufer füllt es vor jedem Aufruf.
//!
//! In C lesen diese Module globale Variablen; der Name steht jeweils dabei. Der Aufbau (`repr(C)`) entspricht
//! `bfData_t` in `bf-oracle-fc/shim/data.c`, damit Tests beide Seiten mit denselben Werten füllen.

/// C: `armingFlags`
pub mod arming_flag {
    pub const ARMED: u8 = 1 << 0;
    pub const WAS_EVER_ARMED: u8 = 1 << 1;
}

/// C: src/main/fc/runtime_config.h (`flightModeFlags_e`)
pub mod flight_mode {
    pub const ANGLE: u16 = 1 << 0;
    pub const HORIZON: u16 = 1 << 1;
    pub const MAG: u16 = 1 << 2;
    pub const ALT_HOLD: u16 = 1 << 3;
    pub const POS_HOLD: u16 = 1 << 5;
    pub const HEADFREE: u16 = 1 << 6;
    pub const CHIRP: u16 = 1 << 7;
    pub const PASSTHRU: u16 = 1 << 8;
    pub const FAILSAFE: u16 = 1 << 10;
    pub const GPS_RESCUE: u16 = 1 << 11;
    pub const AUTOPILOT: u16 = 1 << 12;
    pub const LAUNCH: u16 = 1 << 13;
}

/// C: `stateFlags_t`
pub mod state_flag {
    pub const GPS_FIX_HOME: u8 = 1 << 0;
    pub const GPS_FIX: u8 = 1 << 1;
    pub const GPS_FIX_EVER: u8 = 1 << 2;
}

/// C: src/main/sensors/sensors.h (`sensors_e`)
pub mod sensors {
    pub const GYRO: u32 = 1 << 0;
    pub const ACC: u32 = 1 << 1;
    pub const BARO: u32 = 1 << 2;
    pub const MAG: u32 = 1 << 3;
    pub const RANGEFINDER: u32 = 1 << 4;
    pub const GPS: u32 = 1 << 5;
    pub const OPTICALFLOW: u32 = 1 << 7;
}

/// Vom Piloten eingeschaltete Funktionen. C: src/main/fc/rc_modes.h (`boxId_e`)
pub mod mode_box {
    pub const ANGLE: u8 = 1;
    pub const HORIZON: u8 = 2;
    pub const ALT_HOLD: u8 = 4;
    pub const FAILSAFE: u8 = 8;
    pub const POS_HOLD: u8 = 9;
    pub const GPS_RESCUE: u8 = 10;
    pub const AUTOPILOT: u8 = 11;
    pub const BEEPER_ON: u8 = 15;
    pub const TELEMETRY: u8 = 19;
    pub const SERVO1: u8 = 20;
    pub const BEEP_GPS_COUNT: u8 = 33;
    pub const VTX_PIT_MODE: u8 = 34;
    pub const VTX_CONTROL_DISABLE: u8 = 42;
    pub const BEEPER_MUTE: u8 = 46;
}

/// C: `gpsSol`, `GPS_home_llh`, `GPS_distanceToHome`, `GPS_directionToHome`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpsData {
    /// Grad mal 10^7
    pub lat: i32,
    pub lon: i32,
    pub alt_cm: i32,
    pub home_lat: i32,
    pub home_lon: i32,
    pub home_alt_cm: i32,
    /// Genauigkeit in mm, mm/s
    pub h_acc: u32,
    pub v_acc: u32,
    pub s_acc: u32,
    /// Grad mal 10^5
    pub head_acc: u32,
    /// Zeitstempel der Lösung; ändert sich mit jeder neuen Lösung. C: `gpsSol.time`
    pub time: u32,
    /// mal 100
    pub pdop: u16,
    pub hdop: u16,
    pub vdop: u16,
    /// cm/s nach Norden, Osten, unten
    pub velocity: [i16; 3],
    pub speed_3d: u16,
    /// cm/s
    pub ground_speed: u16,
    /// 0,1 Grad
    pub ground_course: u16,
    /// m
    pub distance_to_home: u16,
    /// 0,1 Grad
    pub direction_to_home: i16,
    pub year: u16,
    pub millis: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub min: u8,
    pub sec: u8,
    /// 0 oder 1. C: `gpsSol.dateTime.valid`
    pub date_valid: u8,
    pub num_sat: u8,
    pub _pad: u8,
}

/// C: `voltageMeter`, `currentMeter` und die Funktionen in sensors/battery.c
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BatteryData {
    /// 0,01 A. C: `getAmperage`
    pub amperage: i32,
    /// C: `getMAhDrawn`
    pub mah_drawn: i32,
    /// 0,01 V. C: `getBatteryVoltage`
    pub voltage: u16,
    /// 0,01 V, ungefiltert. C: `getBatteryVoltageLatest`
    pub voltage_latest: u16,
    /// mAh, 0 = nicht eingestellt. C: `currentBatteryProfile->batteryCapacity`
    pub capacity: u16,
    /// 0 = kein Akku. C: `getBatteryCellCount`
    pub cell_count: u8,
    /// 0 gut, 1 Warnung, 2 kritisch, 3 nicht vorhanden, 4 Anfang. C: `getBatteryState`
    pub state: u8,
    pub voltage_state: u8,
    pub consumption_state: u8,
    /// 0 oder 1. C: `isBatteryVoltageConfigured`
    pub voltage_configured: u8,
    /// 0 oder 1. C: `isAmperageConfigured`
    pub amperage_configured: u8,
    /// 0,01 V. C: `currentBatteryProfile->vbatmincellvoltage`, `vbatmaxcellvoltage`
    pub vbat_min_cell: u16,
    pub vbat_max_cell: u16,
}

impl BatteryData {
    /// 0,1 V. C: `getLegacyBatteryVoltage`
    pub fn legacy_voltage(&self) -> u16 {
        ((u32::from(self.voltage) + 5) / 10) as u16
    }

    /// 0,01 V. C: `getBatteryAverageCellVoltage`
    pub fn average_cell_voltage(&self) -> u16 {
        self.voltage
            .checked_div(self.cell_count.into())
            .unwrap_or(0)
    }

    /// C: src/main/sensors/battery.c:562 (`calculateBatteryPercentageRemaining`)
    pub fn percentage_remaining(&self) -> u8 {
        if self.cell_count == 0 {
            return 0;
        }
        let limit = |v: f32| v.clamp(0.0, 100.0) as u8;
        if self.capacity > 0 {
            let capacity = f32::from(self.capacity);
            limit((capacity - self.mah_drawn as f32) * 100.0 / capacity)
        } else {
            let voltage = u32::from(self.voltage);
            let min = u32::from(self.vbat_min_cell) * u32::from(self.cell_count);
            let max = u32::from(self.vbat_max_cell) * u32::from(self.cell_count);
            if voltage <= min {
                0
            } else if voltage >= max {
                100
            } else {
                ((voltage - min) * 100 / (max - min)) as u8
            }
        }
    }
}

/// Messwerte eines Reglers. C: `escSensorData_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EscReading {
    /// 0,01 A
    pub current: i32,
    /// mAh
    pub consumption: i32,
    /// 0,01 V
    pub voltage: u16,
    /// 100 elektrische Umdrehungen je Minute, siehe [`EscData::rpm`]
    pub rpm: i16,
    /// °C
    pub temperature: u8,
    /// [`EscReading::INVALID`]: keine gültigen Daten
    pub data_age: u8,
    pub _pad: [u8; 2],
}

impl EscReading {
    /// C: `ESC_DATA_INVALID`
    pub const INVALID: u8 = 255;
}

/// C: `getEscSensorData`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EscData {
    /// C: `getEscSensorData(ESC_SENSOR_COMBINED)`
    pub combined: EscReading,
    /// Gültig bis `motor_count`. C: `getEscSensorData(i)`
    pub motors: [EscReading; 8],
    /// 0 oder 1: Funktion `ESC_SENSOR` eingeschaltet; sonst liefert C `NULL`
    pub enabled: u8,
    pub motor_poles: u8,
    pub _pad: [u8; 2],
}

impl EscData {
    /// Wellendrehzahl je Minute. C: src/main/drivers/dshot.c:393 (`erpmToRpm`)
    pub fn rpm(&self, reading: &EscReading) -> f32 {
        let erpm_to_hz = 100.0f32 / 60.0 / (f32::from(self.motor_poles) / 2.0);
        // C wandelt `int16_t` in `uint32_t`: negative Werte werden riesig
        i32::from(reading.rpm) as u32 as f32 * erpm_to_hz * 60.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlightData {
    /// Ein Bit je [`mode_box`]. C: `rcModeActivationMask`
    pub boxes: u64,
    /// C: `featureIsEnabled`, Bits wie `FEATURE_…` in `bf_config::validate_rx`
    pub features: u32,
    /// [`sensors`]. C: `sensors()`
    pub sensors: u32,
    /// C: `getArmingDisableFlags`
    pub arming_disable_flags: u32,
    /// C: `getEstimatedAltitudeCm`
    pub altitude_cm: i32,
    pub baro_pressure: i32,
    /// 0,01 °C. C: `baro.temperature`
    pub baro_temperature: i32,
    /// cm. C: `baro.altitude`
    pub baro_altitude: f32,
    /// C: `acc.accADC`, umgerechnet mit [`FlightData::acc_1g_rec`]
    pub acc_adc: [f32; 3],
    /// C: `acc.dev.acc_1G_rec`
    pub acc_1g_rec: f32,
    /// C: `mag.magADC`
    pub mag_adc: [f32; 3],
    /// -1..1 je Kanal, Reihenfolge Roll, Pitch, Yaw, Gas, AUX1… C: `rcData`
    pub rc_data: [f32; 18],
    /// C: `rcCommand`
    pub rc_command: [f32; 4],
    pub gps: GpsData,
    pub battery: BatteryData,
    pub esc: EscData,
    /// Rollen, Nicken, Gieren in 0,1 Grad. C: `attitude.raw`
    pub attitude: [i16; 3],
    /// cm/s. C: `getEstimatedVario`
    pub vario: i16,
    /// 0..1023. C: `getRssi`
    pub rssi: u16,
    /// [`flight_mode`]. C: `flightModeFlags`
    pub flight_mode_flags: u16,
    /// °C. C: `gyroGetTemperature`
    pub gyro_temperature: i16,
    /// [`arming_flag`]
    pub arming_flags: u8,
    /// [`state_flag`]. C: `stateFlags`
    pub state_flags: u8,
    /// 0 oder 1. C: `failsafeIsActive`
    pub failsafe_active: u8,
    /// 0 oder 1. C: `calculateThrottleStatus() == THROTTLE_LOW`
    pub throttle_low: u8,
    /// 0 oder 1. C: `isAirmodeEnabled`
    pub airmode: u8,
    /// 0 oder 1. C: `posHoldFailure`
    pub pos_hold_failure: u8,
    /// C: `getMotorCount`
    pub motor_count: u8,
    /// C: `rxRuntimeState.channelCount`
    pub channel_count: u8,
    pub _pad: [u8; 4],
}

impl FlightData {
    pub fn armed(&self) -> bool {
        self.arming_flags & arming_flag::ARMED != 0
    }

    /// Eine der Betriebsarten in `mask` ist aktiv. C: `FLIGHT_MODE(mask)`
    pub fn mode(&self, mask: u16) -> bool {
        self.flight_mode_flags & mask != 0
    }

    /// Der Pilot hat die Funktion `id` aus [`mode_box`] eingeschaltet. C: `IS_RC_MODE_ACTIVE(id)`
    pub fn active(&self, id: u8) -> bool {
        self.boxes >> (id & 63) & 1 != 0
    }

    /// C: `STATE(mask)`
    pub fn state(&self, mask: u8) -> bool {
        self.state_flags & mask != 0
    }

    /// Einer der Sensoren in `mask` ist vorhanden. C: `sensors(mask)`
    pub fn has(&self, mask: u32) -> bool {
        self.sensors & mask != 0
    }

    /// C: `featureIsEnabled(mask)`
    pub fn feature(&self, mask: u32) -> bool {
        self.features & mask != 0
    }
}
