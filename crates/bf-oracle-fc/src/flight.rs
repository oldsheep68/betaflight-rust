// SPDX-License-Identifier: GPL-3.0-or-later
//! Fertige Flugkonfiguration und Empfängerrahmen, damit alle Vergleichstests dieselbe Ausgangslage haben.

use crate::Fc;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{AccelerometerConfig, ModeActivationConditions, RxConfig, SystemConfig};
use bf_config::pg::Config;

/// AUX1 schaltet scharf (1700..2100), AUX2 wählt ANGLE (1700..2100) oder HORIZON (1300..1700),
/// AUX3 AIRMODE, AUX4 Failsafe-Schalter, AUX5 CRASHFLIP, AUX6 PREARM bleibt frei. CRSF an UART1.
pub fn test_config() -> Config {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let rx = cfg.get_mut::<RxConfig>();
    rx.serialrx_provider = 9; // SERIALRX_CRSF
    rx.rx_uart = 51; // UART1
    cfg.get_mut::<AccelerometerConfig>()
        .accZero_values_calibrationCompleted = 1;
    cfg.get_mut::<SystemConfig>().configurationState = 1; // CONFIGURATION_STATE_CONFIGURED
    let step = |us: u16| ((us - 900) / 25) as u8;
    for (i, (mode, aux, from, to)) in [
        (0, 0, 1700, 2100),
        (1, 1, 1700, 2100),
        (2, 1, 1300, 1700),
        (24, 2, 1700, 2100),
        (8, 3, 1700, 2100),
        (31, 4, 1700, 2100),
    ]
    .into_iter()
    .enumerate()
    {
        let m = cfg.get_at_mut::<ModeActivationConditions>(i);
        (
            m.modeId,
            m.auxChannelIndex,
            m.range_startStep,
            m.range_endStep,
        ) = (mode, aux, step(from), step(to));
    }
    cfg
}

/// CRSF-Rahmen `RC_CHANNELS_PACKED` aus 16 Kanälen in µs (988..2012), Reihenfolge A E T R AUX1 ….
pub fn crsf_rc_frame(us: &[u16; 16]) -> [u8; 26] {
    let mut f = [0u8; 26];
    (f[0], f[1], f[2]) = (0xC8, 24, 0x16);
    let (mut acc, mut bits, mut at) = (0u32, 0, 3);
    for &v in us {
        let raw = ((f32::from(v) - 881.0) / 0.62477).round() as u32; // Umkehrung von crsfReadRawRC
        acc |= (raw & 0x7ff) << bits;
        bits += 11;
        while bits >= 8 {
            f[at] = acc as u8;
            acc >>= 8;
            bits -= 8;
            at += 1;
        }
    }
    f[25] = f[2..25].iter().fold(0u8, |mut c, &b| {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 {
                (c << 1) ^ 0xD5
            } else {
                c << 1
            };
        }
        c
    });
    f
}

/// Kanäle mit Knüppeln in Mittelstellung, Gas unten, alle Schalter aus.
pub const IDLE: [u16; 16] = {
    let mut c = [1000; 16];
    (c[0], c[1], c[3]) = (1500, 1500, 1500);
    c
};

impl Fc {
    /// Lässt den C-Code `ms` Millisekunden laufen: Gyro 8 kHz, Beschleunigung 1 kHz, Lage 100 Hz, alle 4 ms ein
    /// CRSF-Rahmen (250 Hz) aus `channels`, oder keiner. `sensors(us)` liefert Gyro und Beschleunigung.
    pub fn fly(
        &self,
        ms: u32,
        channels: Option<&[u16; 16]>,
        mut sensors: impl FnMut(u64) -> ([i16; 3], [i16; 3]),
    ) {
        for n in 0..ms * 8 {
            let (gyro, acc) = sensors(self.time());
            self.set_sensors(gyro, acc);
            if n % 32 == 0 {
                if let Some(ch) = channels {
                    self.serial_rx(0, &crsf_rc_frame(ch));
                }
            }
            self.gyro_cycle(125);
            if n % 8 == 0 {
                self.task("ACC");
                self.rx_cycle();
            }
            if n % 80 == 0 {
                self.call("failsafeCheckDataFailurePeriod"); // im Scheduler alle 10 ms
                self.call("failsafeUpdateState");
                self.task("ATTITUDE");
            }
        }
    }
}

/// Ein serieller Empfänger des C-Codes an UART1, ohne Kanalaufbereitung: Bytes hinein, Status und Rohwerte heraus.
pub struct CReceiver {
    pub fc: Fc,
}

impl CReceiver {
    /// `provider` = `SERIALRX_*` aus rx/rx.h; `edit` ändert die Konfiguration vor dem Start.
    pub fn new(provider: u8, edit: impl FnOnce(&mut Config)) -> Self {
        Self::with(Fc::new(), provider, edit)
    }

    /// Wie `new`, mit `Fc::full`: dazu MAVLink, SRXL-Telemetrie und Videosteuerung über Spektrum.
    pub fn full(provider: u8, edit: impl FnOnce(&mut Config)) -> Self {
        Self::with(Fc::full(), provider, edit)
    }

    fn with(fc: Fc, provider: u8, edit: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = provider;
        edit(&mut cfg);
        fc.boot(&cfg);
        fc.serial_tx(0);
        assert!(
            fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some(),
            "UART1 nicht offen"
        );
        Self { fc }
    }

    /// Ein Byte trifft zur Zeit `now_us` ein.
    pub fn byte(&self, now_us: u64, byte: u8) {
        self.fc.set_time(now_us);
        self.fc.serial_rx(0, &[byte]);
    }

    /// `rxFrameState_e` als Bits: 1 fertig, 2 Failsafe, 4 Nachbearbeitung nötig, 8 verworfen.
    pub fn status(&self) -> u8 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u8>("bf_rx_status")() }
    }

    /// Nachbearbeitung nach Status-Bit 4 (`rcProcessFrameFn`).
    pub fn process(&self) -> bool {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> bool>("bf_rx_process")() }
    }

    pub fn channel_count(&self) -> u8 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u8>("bf_rx_channels")() }
    }

    /// Kanalwert in µs (`rcReadRawFn`), noch ohne Zuordnung, Bereiche und Grenzen.
    pub fn raw(&self, ch: u8) -> f32 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn(u8) -> f32>("bf_rx_raw")(ch) }
    }

    /// `lastRcFrameTimeUs`
    pub fn frame_time(&self) -> u32 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u32>("bf_rx_frame_time")() }
    }
}
