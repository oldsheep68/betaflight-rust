// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs_common.c

use crate::{Crc, Hopper, Quality, Rate, Version, FREQUENCIES, SEQUENCE};

/// C: `ELRS_BINDING_RATE_24`
pub const BINDING_RATE: u8 = 5;

/// C: `SX1280_XTAL_FREQ / 262144.0`, `FREQ_HZ_TO_REG_VAL_24(2400400000)`
const FREQ_START: u32 = 12_100_970;
/// C: `FREQ_HZ_TO_REG_VAL_24(2479400000)`
const FREQ_STOP: u32 = 12_499_227;
/// C: `(freqStop - freqStart) * ELRS_FREQ_SPREAD_SCALE / (freqCount - 1)`
const FREQ_SPREAD: u32 = (FREQ_STOP - FREQ_START) * FREQ_SPREAD_SCALE / (FREQUENCIES - 1) as u32;
/// C: `ELRS_FREQ_SPREAD_SCALE`
const FREQ_SPREAD_SCALE: u32 = 256;
const _: () = assert!(FREQ_SPREAD == 1_290_554);
/// C: `ELRS_CRC14_POLY`
const CRC14_POLY: u16 = 0x2E57;
/// C: `ELRS_LQ_DEPTH`
const LQ_DEPTH: u32 = 4;

/// C: `src/main/rx/expresslrs_common.c:53` (`airRateConfig`, SX1280) und
/// `src/main/rx/expresslrs_common.c:77` (`rfPerfConfig`, SX1280).
/// Spaltenreihenfolge in C: Nummer, Radio-Typ, `enumRate`, `v4Rate`, `bw`, `sf`,
/// `cr`, Intervall, `tlmInterval` (weggelassen), `fhssHopInterval`,
/// `preambleLen`; `rfPerfConfig`: Nummer, `enumRate`, Sensitivität, `toa`,
/// `disconnectTimeoutMs`, `rxLockTimeoutMs`, zwei weitere (weggelassen).
pub const RATES: [Rate; 6] = [
    Rate {
        modulation: crate::Modulation {
            flrc: true,
            bw: 0x86,
            sf: 0x10,
            cr: 0x00,
        },
        v3: 13,
        v4: 33,
        hz: 1000,
        interval: 1000,
        hop: 2,
        preamble: 32,
        sensitivity: -104,
        disconnect_ms: 2500,
        lock_ms: 2500,
    },
    Rate {
        modulation: crate::Modulation {
            flrc: true,
            bw: 0x86,
            sf: 0x10,
            cr: 0x00,
        },
        v3: 12,
        v4: 32,
        hz: 500,
        interval: 2000,
        hop: 2,
        preamble: 32,
        sensitivity: -104,
        disconnect_ms: 2500,
        lock_ms: 2500,
    },
    Rate {
        modulation: crate::Modulation {
            flrc: false,
            bw: 0x18,
            sf: 0x50,
            cr: 0x06,
        },
        v3: 9,
        v4: 29,
        hz: 500,
        interval: 2000,
        hop: 4,
        preamble: 12,
        sensitivity: -105,
        disconnect_ms: 2500,
        lock_ms: 2500,
    },
    Rate {
        modulation: crate::Modulation {
            flrc: false,
            bw: 0x18,
            sf: 0x60,
            cr: 0x07,
        },
        v3: 7,
        v4: 27,
        hz: 250,
        interval: 4000,
        hop: 4,
        preamble: 14,
        sensitivity: -108,
        disconnect_ms: 3000,
        lock_ms: 2500,
    },
    Rate {
        modulation: crate::Modulation {
            flrc: false,
            bw: 0x18,
            sf: 0x70,
            cr: 0x07,
        },
        v3: 5,
        v4: 24,
        hz: 150,
        interval: 6666,
        hop: 4,
        preamble: 12,
        sensitivity: -112,
        disconnect_ms: 3500,
        lock_ms: 2500,
    },
    Rate {
        modulation: crate::Modulation {
            flrc: false,
            bw: 0x18,
            sf: 0x80,
            cr: 0x07,
        },
        v3: 2,
        v4: 21,
        hz: 50,
        interval: 20000,
        hop: 2,
        preamble: 12,
        sensitivity: -115,
        disconnect_ms: 4000,
        lock_ms: 2500,
    },
];

impl Default for Crc {
    fn default() -> Self {
        Self::new()
    }
}

impl Crc {
    /// C: `src/main/rx/expresslrs_common.c:121` (`generateCrc14Table`)
    pub const fn new() -> Self {
        let mut table = [0u16; 256];
        let mut i = 0u16;
        while i < 256 {
            let mut crc = i << (14 - 8);
            let mut j = 0u8;
            while j < 8 {
                crc = (crc << 1) ^ if crc & 0x2000 != 0 { CRC14_POLY } else { 0 };
                j += 1;
            }
            table[i as usize] = crc;
            i += 1;
        }
        Self(table)
    }

    /// C: `src/main/rx/expresslrs_common.c:133` (`calcCrc14`)
    pub fn sum(&self, data: &[u8], init: u16) -> u16 {
        let mut crc = init;
        for byte in data {
            let idx = ((crc >> 6) ^ (*byte as u16)) & 0xFF;
            let entry = *self.0.get(idx as usize).unwrap_or(&0);
            crc = (crc << 8) ^ entry;
        }
        crc & 0x3FFF
    }
}

fn rng_n(seed: &mut u32, max: u8) -> u8 {
    // C: `src/main/rx/expresslrs_common.c:182` (`rngN`)
    // 32 Bit mit Überlauf, dann Modulo 2^31.
    *seed = 214013u32.wrapping_mul(*seed).wrapping_add(2531011) % 2147483648;
    ((*seed >> 16) % max as u32) as u8
}

impl Hopper {
    /// C: `src/main/rx/expresslrs_common.c:193` (`fhssGenSequence`)
    /// Neue Folge; `index` bleibt. Nur Band 2,4 GHz (`freqCount` 80).
    pub fn generate(&mut self, version: Version, seed: u32) {
        let mut rng_seed = seed;
        let sync_channel: u8 = match version {
            Version::V3 => (FREQUENCIES / 2) as u8 + 1,
            Version::V4 => (FREQUENCIES / 2) as u8,
        };
        for i in 0..SEQUENCE {
            let rem = i % FREQUENCIES;
            self.sequence[i] = if rem == 0 {
                sync_channel
            } else if rem == sync_channel as usize {
                0
            } else {
                rem as u8
            };
        }
        for i in 0..SEQUENCE {
            if i % FREQUENCIES != 0 {
                let offset = (i / FREQUENCIES) * FREQUENCIES;
                let rand = rng_n(&mut rng_seed, (FREQUENCIES - 1) as u8) + 1;
                self.sequence.swap(i, offset + rand as usize);
            }
        }
    }

    /// C: `src/main/rx/expresslrs_common.c:141` (`fhssGetInitialFreq`)
    /// Mit `freqCorrection` 0.
    pub fn initial(version: Version) -> u32 {
        let sync_channel: u32 = match version {
            Version::V3 => (FREQUENCIES / 2) as u32 + 1,
            Version::V4 => (FREQUENCIES / 2) as u32,
        };
        FREQ_START + (sync_channel * FREQ_SPREAD / FREQ_SPREAD_SCALE)
    }

    /// C: `src/main/rx/expresslrs_common.c:161` (`fhssGetNextFreq`)
    /// Mit `freqCorrection` 0.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u32 {
        self.index = ((self.index as u32 + 1) % SEQUENCE as u32) as u8;
        FREQ_START + (FREQ_SPREAD * self.sequence[self.index as usize] as u32 / FREQ_SPREAD_SCALE)
    }

    /// C: `src/main/rx/expresslrs_common.c:156` (`fhssSetCurrIndex`)
    pub fn set(&mut self, index: u8) {
        self.index = index % SEQUENCE as u8;
    }
}

impl Quality {
    /// C: `src/main/rx/expresslrs_common.c:330` (`lqReset`)
    pub fn reset(&mut self) {
        *self = Quality::EMPTY;
    }

    /// C: `src/main/rx/expresslrs_common.c:300` (`lqNewPeriod`)
    pub fn new_period(&mut self) {
        self.mask <<= 1;
        if self.mask == 0 {
            self.mask = 1 << 0;
            self.index = self.index.wrapping_add(1);
        }

        // At idx N / 32 and bit N % 32, wrap back to idx=0, bit=0
        if self.index == 3 && (self.mask & (1 << LQ_DEPTH)) != 0 {
            self.index = 0;
            self.mask = 1 << 0;
        }

        if let Some(slot) = self.array.get_mut(self.index as usize) {
            if (*slot & self.mask) != 0 {
                *slot &= !self.mask;
                self.value = self.value.wrapping_sub(1);
            }
        }
    }

    /// C: `src/main/rx/expresslrs_common.c:325` (`lqPeriodIsSet`)
    pub fn is_set(&self) -> bool {
        self.array.get(self.index as usize).copied().unwrap_or(0) & self.mask != 0
    }

    /// C: `src/main/rx/expresslrs_common.c:292` (`lqIncrease`)
    pub fn increase(&mut self) {
        if !self.is_set() {
            if let Some(slot) = self.array.get_mut(self.index as usize) {
                *slot |= self.mask;
            }
            self.value = self.value.wrapping_add(1);
        }
    }
}

/// C: `src/main/rx/expresslrs_common.c:275` (`elrsUidToSeed`)
pub fn seed(uid: &[u8; 6], version: Version) -> u32 {
    let version_id: u32 = match version {
        Version::V3 => 3,
        Version::V4 => 4,
    };
    ((uid[2] as u32) << 24)
        + ((uid[3] as u32) << 16)
        + ((uid[4] as u32) << 8)
        + ((uid[5] as u32) ^ version_id)
}

/// C: `src/main/rx/expresslrs_common.c:230` (`tlmRatioEnumToValue`)
/// `ratio`: C-Zahl von `elrsTlmRatio_e`, 1 bis 8.
pub fn telemetry_denominator(ratio: u8) -> u8 {
    if ratio == 1 {
        return 1;
    }
    // 1 << (8 + TLM_RATIO_NO_TLM - enumval); TLM_RATIO_NO_TLM ist 1.
    if ratio <= 9 {
        (1u16 << (9 - ratio)) as u8
    } else {
        1
    }
}

/// C: `src/main/rx/expresslrs_common.c:259` (`txPowerIndexToValue`)
pub fn tx_power_mw(index: u8) -> u16 {
    match index {
        0 => 0,
        1 => 10,
        2 => 25,
        3 => 100,
        4 => 500,
        5 => 1000,
        6 => 2000,
        7 => 250,
        8 => 50,
        _ => 0,
    }
}

/// C: `src/main/rx/expresslrs_common.c:336` (`convertSwitch1b`)
pub fn switch_1b(value: u16) -> u16 {
    if value != 0 {
        2000
    } else {
        1000
    }
}

/// C: `src/main/rx/expresslrs_common.c:342` (`convertSwitch3b`)
pub fn switch_3b(value: u16) -> u16 {
    match value {
        0 => 1000,
        1 => 1275,
        2 => 1425,
        3 => 1575,
        4 => 1725,
        5 => 2000,
        _ => 1500,
    }
}

/// C: `src/main/rx/expresslrs_common.c:355` (`convertSwitchNb`)
pub fn switch_nb(value: u16, max: u16) -> u16 {
    if value > max {
        1500
    } else {
        // C promoted `uint16_t` zu `int`; hier 32 Bit.
        ((value as u32 * 1000).checked_div(max as u32).unwrap_or(0) + 1000) as u16
    }
}

/// C: `src/main/rx/expresslrs_common.c:360` (`hybridWideNonceToSwitchIndex`)
pub fn wide_switch(nonce: u8) -> u8 {
    ((nonce & 0x07) + ((nonce >> 3) & 0x01)) % 8
}

/// C: `src/main/rx/expresslrs_common.c:397` (`airRateIndexToIndex24`)
pub fn rate_from_sync(version: Version, value: u8, current: u8) -> u8 {
    match version {
        Version::V3 => match value {
            0 => 0,
            1 => 1,
            2 => current,
            3 => current,
            4 => 2,
            5 => current,
            6 => 3,
            7 => 4,
            8 => current,
            9 => 5,
            _ => current,
        },
        Version::V4 => match value {
            33 => 0,
            32 => 1,
            29 => 2,
            27 => 3,
            24 => 4,
            21 => 5,
            _ => current,
        },
    }
}
