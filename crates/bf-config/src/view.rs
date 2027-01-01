// SPDX-License-Identifier: GPL-3.0-or-later
//! Typisierter Zugriff auf die Parametergruppen: `cfg.get::<RxConfig>()` statt Bytes und Offsets.
//!
//! C: `rxConfig()` und `rxConfigMutable()`, `pidProfiles(i)` heisst `cfg.get_at::<PidProfiles>(i)`.
#![allow(unsafe_code)]

use crate::gen_pg::*;
use crate::pg::{find, Config};

/// Ein Element einer Parametergruppe.
///
/// # Safety
/// `Self` ist `#[repr(C)]`, enthält nur Ganzzahlen und `f32` (auch als Feld), keine impliziten Füllbytes,
/// verlangt höchstens 4 Byte Ausrichtung und ist so gross wie ein Element der Gruppe `PGN`.
pub unsafe trait PgView: Copy {
    const PGN: u16;
}

macro_rules! views {
    ($($pgn:literal $name:ident,)*) => {
        $(
            // SAFETY: gen_pg.rs erzeugt nur solche Strukturen; Grösse und Ausrichtung prüft `const _`.
            unsafe impl PgView for $name { const PGN: u16 = $pgn; }
            const _: () = assert!(align_of::<$name>() <= 4 && size_of::<$name>() == elem_size($pgn));
        )*
    };
}

const fn elem_size(pgn: u16) -> usize {
    let mut i = 0;
    while i < PG_META.len() {
        if PG_META[i].pgn == pgn {
            return PG_META[i].elem_size as usize;
        }
        i += 1;
    }
    0
}

views! {
    1 FailsafeConfig,
    2 BoardAlignment,
    3 GimbalConfig,
    4 CustomMotorMixer,
    5 BlackboxConfig,
    6 MotorConfig,
    10 GyroConfig,
    11 BatteryConfig,
    12 ControlRateProfiles,
    13 SerialConfig,
    14 PidProfiles,
    16 ArmingConfig,
    17 TransponderConfig,
    18 SystemConfig,
    19 FeatureConfig,
    20 MixerConfig,
    21 CustomServoMixers,
    22 ImuConfig,
    24 RxConfig,
    25 RcControlsConfig,
    26 Flight3DConfig,
    27 LedStripConfig,
    30 GpsConfig,
    31 TelemetryConfig,
    35 AccelerometerConfig,
    37 AdjustmentRanges,
    38 BarometerConfig,
    39 ThrottleCorrectionConfig,
    40 CompassConfig,
    41 ModeActivationConditions,
    42 ServoParams,
    43 RxFailsafeChannelConfigs,
    44 RxChannelRangeConfigs,
    47 PilotConfig,
    52 ServoConfig,
    55 GpsRescueConfig,
    56 PositionConfig,
    57 VtxIOConfig,
    59 AltHoldConfig,
    60 AutopilotConfig,
    61 PosHoldConfig,
    256 CurrentSensorADCConfig,
    257 CurrentSensorVirtualConfig,
    258 VoltageSensorADCConfig,
    259 VtxSettingsConfig,
    501 OsdConfig,
    502 BeeperConfig,
    503 BeeperDevConfig,
    504 PidConfig,
    505 StatusLedConfig,
    506 FlashConfig,
    507 PpmConfig,
    508 PwmConfig,
    509 SerialPinConfig,
    510 AdcConfig,
    511 SdcardConfig,
    512 DisplayPortProfileMsp,
    513 DisplayPortProfileMax7456,
    514 VcdProfile,
    515 VtxConfig,
    516 SonarConfig,
    517 EscSensorConfig,
    518 I2cConfig,
    519 DashboardConfig,
    520 SpiPinConfig,
    521 EscSerialConfig,
    523 RxCc2500SpiConfig,
    524 Max7456Config,
    525 FlySkyConfig,
    526 TimeConfig,
    527 RangefinderConfig,
    528 TricopterMixerConfig,
    529 PinioConfig,
    530 PinioBoxConfig,
    531 UsbDevConfig,
    534 TimerIOConfig,
    537 RxSpiConfig,
    538 BoardConfig,
    539 RcdeviceConfig,
    540 GyroDeviceConfig,
    541 McoConfig,
    542 SpektrumConfig,
    543 SerialUartConfig,
    544 RpmFilterConfig,
    545 LedStripStatusModeConfig,
    546 VtxTableConfig,
    547 StatsConfig,
    551 PinPullupConfig,
    552 PinPulldownConfig,
    553 ModeActivationConfig,
    554 DynNotchConfig,
    555 RxExpressLrsSpiConfig,
    556 SchedulerConfig,
    557 MspConfig,
    560 OpticalflowConfig,
    561 BatteryProfiles,
    2044 OsdCustomTextConfig,
    2045 OsdElementConfig,
}

fn range<T: PgView>(cfg: &Config, element: usize) -> (usize, usize) {
    let idx = find(T::PGN).unwrap_or(usize::MAX);
    let count = cfg.bytes(idx).len() / size_of::<T>();
    // Ausserhalb: das letzte Element, damit der Zugriff nie fehlschlägt.
    (idx, element.min(count.saturating_sub(1)) * size_of::<T>())
}

impl Config {
    /// Gruppe mit einem Element, z. B. `cfg.get::<RxConfig>()`.
    pub fn get<T: PgView>(&self) -> &T {
        self.get_at(0)
    }

    pub fn get_mut<T: PgView>(&mut self) -> &mut T {
        self.get_at_mut(0)
    }

    /// Element `element` einer Gruppe. Zu grosse Nummern liefern das letzte Element.
    pub fn get_at<T: PgView>(&self, element: usize) -> &T {
        let (idx, start) = range::<T>(self, element);
        let bytes = &self.bytes(idx)[start..start + size_of::<T>()];
        // SAFETY: Länge stimmt durch den Ausschnitt; `PgRam` ist auf 4 ausgerichtet, alle Gruppen und
        // Elemente ebenso (`views` prüft, Test `aligned`). Jedes Bitmuster ist gültig (`PgView`).
        unsafe { &*bytes.as_ptr().cast::<T>() }
    }

    pub fn get_at_mut<T: PgView>(&mut self, element: usize) -> &mut T {
        let (idx, start) = range::<T>(self, element);
        let bytes = &mut self.bytes_mut(idx)[start..start + size_of::<T>()];
        // SAFETY: wie bei `get_at`; die veränderliche Ausleihe ist einzig.
        unsafe { &mut *bytes.as_mut_ptr().cast::<T>() }
    }

    /// Anzahl Elemente der Gruppe.
    pub fn count<T: PgView>(&self) -> usize {
        find(T::PGN).map_or(0, |idx| self.bytes(idx).len() / size_of::<T>())
    }

    /// Standardwert von Element `element` samt Boardvorgaben. `None`, wenn er nicht bekannt ist.
    pub fn default_at<T: PgView>(&self, element: usize) -> Option<T> {
        let idx = find(T::PGN)?;
        let mut buf = [0u8; 1024];
        if !self.default_bytes(idx, &mut buf) {
            return None;
        }
        let start = element.checked_mul(size_of::<T>())?;
        let end = start.checked_add(size_of::<T>())?;
        if end > self.bytes(idx).len() {
            return None;
        }
        // SAFETY: Länge stimmt durch den Ausschnitt, `read_unaligned` verlangt keine Ausrichtung,
        // jedes Bitmuster ist gültig (`PgView`).
        Some(unsafe { buf.get(start..end)?.as_ptr().cast::<T>().read_unaligned() })
    }
}
