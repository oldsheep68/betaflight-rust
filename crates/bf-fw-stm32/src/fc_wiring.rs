// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx.c (rxInit,
// serialRxInit), src/main/io/serial.c (serialInit, openSerialPort),
// src/main/scheduler/scheduler.c (gyroActiveDev) und die
// openSerialPort-Aufrufe der Empfängerprotokolle

//! Verdrahtung des Flugreglers ohne Hardwarezugriff: welche serielle
//! Schnittstelle der Empfänger bekommt, mit welcher Einstellung, und
//! was der Scheduler über den Gyro wissen muss. Beides ist am PC
//! prüfbar; das Öffnen der Schnittstelle selbst liegt in `fc_hw.rs`.

use bf_config::gen_pg::{FeatureConfig, RxConfig, SerialConfig, SerialPinConfig};
use bf_config::pg::Config;
use bf_core::sched::run::GyroSync;
use bf_drivers::gyro_read::ReadMode;
use bf_flight::shared::feature;

use crate::gyro_wiring::tag_to_pin;
use crate::hal::{has_pin, Settings};
use crate::uart::Options;

/// C: `SERIALRX_SPEKTRUM2048` (`rx/rx.h:61`).
const SERIALRX_SPEKTRUM2048: u8 = 1;
/// C: `SERIALRX_SBUS` (`rx/rx.h:62`).
const SERIALRX_SBUS: u8 = 2;
/// C: `SERIALRX_SUMD` (`rx/rx.h:63`).
const SERIALRX_SUMD: u8 = 3;
/// C: `SERIALRX_SUMH` (`rx/rx.h:64`).
const SERIALRX_SUMH: u8 = 4;
/// C: `SERIALRX_XBUS_MODE_B` (`rx/rx.h:65`).
const SERIALRX_XBUS_MODE_B: u8 = 5;
/// C: `SERIALRX_XBUS_MODE_B_RJ01` (`rx/rx.h:66`).
const SERIALRX_XBUS_MODE_B_RJ01: u8 = 6;
/// C: `SERIALRX_IBUS` (`rx/rx.h:67`).
const SERIALRX_IBUS: u8 = 7;
/// C: `SERIALRX_CRSF` (`rx/rx.h:69`).
const SERIALRX_CRSF: u8 = 9;
/// C: `SERIALRX_SRXL` (`rx/rx.h:70`).
const SERIALRX_SRXL: u8 = 10;
/// C: `SERIALRX_FPORT` (`rx/rx.h:72`).
const SERIALRX_FPORT: u8 = 12;
/// C: `SERIALRX_SRXL2` (`rx/rx.h:73`).
const SERIALRX_SRXL2: u8 = 13;
/// C: `SERIALRX_GHST` (`rx/rx.h:74`).
const SERIALRX_GHST: u8 = 14;
/// C: `SERIALRX_SPEKTRUM1024` (`rx/rx.h:75`).
const SERIALRX_SPEKTRUM1024: u8 = 15;

/// Kennung der ersten UART in `rx_uart`; UART1..6 tragen 51..56.
///
/// C: `serialPortIdentifiers` (`io/serial.c:72`) mit
/// `SERIAL_PORT_USART1 = 51` in dieser Firmware; die CLI-Tabelle
/// (`bf-cli`, `SERIAL_PORTS`) bildet dieselben Werte ab. VCP (20)
/// und SoftSerial (30..39) sind keine UARTs des Chips.
const PORT_UART_BASE: i8 = 50;

/// Einstellung eines Protokolls, wie die `openSerialPort`-Aufrufe
/// sie in C übergeben: Baudrate, Modus (`tx`: `MODE_RXTX`) und
/// Optionen (Stoppbits, Parität, Umkehrung, Eindraht, Gegentakt).
///
/// Die Werte stehen je Protokoll in dessen C-Datei; `bf-fw-stm32`
/// darf nicht von `bf-rx` abhängen, darum steht die Tabelle hier
/// und spiegelt `Receiver::settings` dort. Telemetry-Port-Sharing
/// (`portShared`, `srxlEnabled`) ist nicht im Umfang und fällt in
/// C auf `MODE_RX` ohne zusätzliches `SERIAL_BIDIR` zurück.
#[derive(Clone, Copy)]
struct ProtocolSettings {
    baud: u32,
    tx: bool,
    two_stop_bits: bool,
    even_parity: bool,
    inverted: bool,
    half_duplex: bool,
    push_pull: bool,
}

/// Einstellung des konfigurierten seriellen Providers.
///
/// C: `serialRxInit` (`rx.c:241`) mit den `openSerialPort`-Aufrufen
/// der `…RxInit`-Funktionen; Provider ohne Aufruf (0, 8, 11, 16,
/// andere) fallen in C in den `default`-Zweig und öffnen keinen Port.
/// `serialrx_inverted` schaltet die Umkehrung ein, bei SBUS
/// umgekehrt aus (sbus.c:207); `halfDuplex` schaltet Eindraht ein,
/// ausser bei SUMH und CRSF (dort steht kein `SERIAL_BIDIR`) und
/// bei SRXL2/GHST, die immer Eindraht sind.
fn protocol_settings(cfg: &RxConfig) -> Option<ProtocolSettings> {
    // C: z. B. `crsf.c:690` (`serialrx_inverted ? SERIAL_INVERTED : 0`).
    let inverted = cfg.serialrx_inverted != 0;
    // C: z. B. `ibus.c:228` (`rxConfig->halfDuplex ? SERIAL_BIDIR : 0`).
    let half = cfg.halfDuplex != 0;
    Some(match cfg.serialrx_provider {
        // C: `spektrum.c:391` (`SPEKTRUM_BAUDRATE` 115200, MODE_RX,
        // `(srxlEnabled || halfDuplex) ? SERIAL_BIDIR : 0`; srxlEnabled
        // braucht Telemetry, nicht im Umfang).
        SERIALRX_SPEKTRUM2048 | SERIALRX_SRXL | SERIALRX_SPEKTRUM1024 => ProtocolSettings {
            baud: 115_200,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `sbus.c:182-209` (`SBUS_BAUDRATE` 100000, fast 200000,
        // MODE_RX, `SERIAL_STOPBITS_2 | SERIAL_PARITY_EVEN`,
        // `serialrx_inverted ? SERIAL_NOT_INVERTED : SERIAL_INVERTED`).
        SERIALRX_SBUS => ProtocolSettings {
            baud: if cfg.sbus_baud_fast != 0 {
                200_000
            } else {
                100_000
            },
            tx: false,
            two_stop_bits: true,
            even_parity: true,
            inverted: !inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `sumd.c:204` (`SUMD_BAUDRATE` 115200, MODE_RX).
        SERIALRX_SUMD => ProtocolSettings {
            baud: 115_200,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `sumh.c:140` (`SUMH_BAUDRATE` 115200, MODE_RX, kein BIDIR).
        SERIALRX_SUMH => ProtocolSettings {
            baud: 115_200,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: false,
            push_pull: false,
        },
        // C: `xbus.c:309` (`XBUS_BAUDRATE` 115200, RJ01 250000, MODE_RX).
        SERIALRX_XBUS_MODE_B | SERIALRX_XBUS_MODE_B_RJ01 => ProtocolSettings {
            baud: if cfg.serialrx_provider == SERIALRX_XBUS_MODE_B_RJ01 {
                250_000
            } else {
                115_200
            },
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `ibus.c:222` (`IBUS_BAUDRATE` 115200, MODE_RX).
        SERIALRX_IBUS => ProtocolSettings {
            baud: 115_200,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `crsf.c:684` (`CRSF_BAUDRATE` 420000, `CRSF_PORT_MODE`
        // MODE_RXTX, `CRSF_PORT_OPTIONS` 8N1, kein BIDIR).
        SERIALRX_CRSF => ProtocolSettings {
            baud: 420_000,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: false,
            push_pull: false,
        },
        // C: `fport.c:400` (`FPORT_BAUDRATE` 115200, MODE_RXTX, 8N1).
        SERIALRX_FPORT => ProtocolSettings {
            baud: 115_200,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: half,
            push_pull: false,
        },
        // C: `srxl2.c:507` (115200, MODE_RXTX, `SERIAL_BIDIR` immer).
        SERIALRX_SRXL2 => ProtocolSettings {
            baud: 115_200,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: true,
            push_pull: false,
        },
        // C: `ghst.c:434` (`GHST_RX_BAUDRATE` 420000, MODE_RXTX,
        // `SERIAL_BIDIR | SERIAL_BIDIR_PP` immer).
        SERIALRX_GHST => ProtocolSettings {
            baud: 420_000,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted,
            half_duplex: true,
            push_pull: true,
        },
        _ => return None,
    })
}

/// Schnittstelle (1..=6) und Einstellung des seriellen Empfängers aus
/// serialConfig und rxConfig.
///
/// C: `rxInit` (`rx.c:321`) wählt bei `FEATURE_RX_SERIAL` den
/// Provider, dessen `…RxInit` den Port aus `rxConfig->rx_uart` mit
/// den Protokoll-Optionen öffnet (z. B. `crsf.c:684`, `sbus.c:209`,
/// `ibus.c:222`). `None`, wenn
/// - `FEATURE_RX_SERIAL` aus ist,
/// - `rx_uart` keine UART des Chips nennt (NONE, VCP, SoftSerial),
/// - der Provider keinen Port öffnet oder
/// - die Schnittstelle keinen Pin hat, den der Chip kann
///   (C: `serialInit` `io/serial.c:610` streicht Ports ohne Pins;
///   `has_pin` prüft hier gegen den Chip des Builds, die
///   Board-Freigabe prüft `uart_wiring` beim Öffnen).
pub fn receiver_port(cfg: &Config) -> Option<(u8, Options)> {
    // C: `featureIsEnabled(FEATURE_RX_SERIAL)` in `rxInit` (rx.c:333).
    if cfg.get::<FeatureConfig>().enabledFeatures & feature::RX_SERIAL == 0 {
        return None;
    }
    let rx = cfg.get::<RxConfig>();
    // C: `rxConfig->rx_uart` als `serialPortIdentifier_e`; nur
    // 51..56 (UART1..6) sind serielle Schnittstellen des Chips.
    let id = u8::try_from(rx.rx_uart.checked_sub(PORT_UART_BASE)?).ok()?;
    if !(1..=6).contains(&id) {
        return None;
    }
    let protocol = protocol_settings(rx)?;
    // C: `serialInit` (`io/serial.c:610`): ohne Pin existiert die
    // Schnittstelle nicht. `has_pin` gegen den Chip des Builds.
    let pins = cfg.get::<SerialPinConfig>();
    let index = usize::from(id - 1);
    let usable = |tags: &[u8; 6], tx: bool| {
        tags.get(index)
            .and_then(|tag| tag_to_pin(*tag))
            .is_some_and(|pin| has_pin(id, pin, tx))
    };
    if !usable(&pins.ioTagTx, true) && !usable(&pins.ioTagRx, false) {
        return None;
    }
    Some((
        id,
        Options {
            line: Settings {
                baud: protocol.baud,
                rx: true,
                tx: protocol.tx,
                two_stop_bits: protocol.two_stop_bits,
                even_parity: protocol.even_parity,
                half_duplex: protocol.half_duplex,
            },
            inverted: protocol.inverted,
            push_pull: protocol.push_pull,
            // C: kein RX-Protokoll setzt SERIAL_PULL_NONE,
            // SERIAL_PULL_SMARTAUDIO oder SERIAL_CHECK_TX.
            no_pull: false,
            smart_audio: false,
            check_tx: false,
        },
    ))
}

/// Umrechnung der Gyro-Statistik in das, was der Scheduler braucht.
///
/// C: `gyroActiveDev()` mit den Feldlesungen in `scheduler()`
/// (`scheduler.c:641-697`): `gyroModeSPI != GYRO_EXTI_NO_INT`,
/// `detectedEXTI`, `gyroSyncEXTI` und `gyroShortPeriod != 0`.
/// `mode` ist der Lesemodus des `GyroReader` (`gyroModeSPI`),
/// `detected_exti` die EXTI-Zählung (`ReadStats.exti`),
/// `sync_exti_cycles` der Sync-Zeitpunkt (`GyroReader::sync_cycles`)
/// und `short_period_us` die kurze Periode des Sensors
/// (`ImuInfo.short_period_us`).
pub fn gyro_sync(
    mode: ReadMode,
    detected_exti: u32,
    sync_exti_cycles: u32,
    short_period_us: u32,
) -> GyroSync {
    GyroSync {
        // C: `gyro->gyroModeSPI != GYRO_EXTI_NO_INT` (scheduler.c:641);
        // INIT zählt wie in C mit, nur NO_INT nicht.
        has_exti: !matches!(mode, ReadMode::NoInt),
        detected_exti,
        sync_exti_cycles,
        // C: `gyro->gyroShortPeriod != 0` (scheduler.c:680).
        short_period: short_period_us != 0,
    }
}

/// Periode des SERIAL-Tasks aus `serial_update_rate_hz`. 0 (nur mit beschädigten Einstellungen
/// möglich, die Befehlszeile verlangt 100 bis 2000) zählt wie der Standard 100.
///
/// C: `tasksInit` (tasks.c:580)
pub fn serial_period_us(cfg: &Config) -> i32 {
    let hz = match cfg.get::<SerialConfig>().serial_update_rate_hz {
        0 => 100,
        hz => i32::from(hz),
    };
    1_000_000 / hz
}
