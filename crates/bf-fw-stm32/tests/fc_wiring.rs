// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx.c (rxInit,
// serialRxInit), src/main/io/serial.c (serialInit, openSerialPort)
// und die openSerialPort-Aufrufe der Empfängerprotokolle
// (crsf.c, sbus.c, ibus.c, sumd.c, sumh.c, spektrum.c, xbus.c,
// fport.c, srxl2.c, ghst.c)

//! Wahl der Empfänger-Schnittstelle und ihrer Einstellung
//! (`receiver_port`) sowie die Gyro-Information für den Scheduler
//! (`gyro_sync`), beides am PC gegen die C-Zahlen geprüft.

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{FeatureConfig, RxConfig, SerialConfig, SerialPinConfig};
use bf_config::pg::Config;
use bf_drivers::gyro_read::ReadMode;
use bf_flight::shared::feature;
use bf_fw_stm32::fc_wiring::{gyro_sync, receiver_port, serial_period_us};
use bf_fw_stm32::uart::Options;
use bf_hal_stm32::uart::Settings;

/// C: `SERIALRX_…` in `src/main/rx/rx.h:61-75`.
const SERIALRX_SBUS: u8 = 2;
const SERIALRX_SUMD: u8 = 3;
const SERIALRX_SUMH: u8 = 4;
const SERIALRX_IBUS: u8 = 7;
const SERIALRX_CRSF: u8 = 9;
const SERIALRX_SRXL2: u8 = 13;
const SERIALRX_GHST: u8 = 14;

/// C: `SERIAL_PORT_…` in `src/main/io/serial.h:86-121`.
const PORT_NONE: i8 = -1;
const PORT_ALL: i8 = -2;
const PORT_VCP: i8 = 20;
const PORT_SOFTSERIAL1: i8 = 30;
const PORT_UART1: i8 = 51;
const PORT_UART2: i8 = 52;
const PORT_UART3: i8 = 53;
const PORT_UART4: i8 = 54;
const PORT_UART5: i8 = 55;
const PORT_UART6: i8 = 56;
const PORT_UART7: i8 = 57;

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

/// Board-Konfiguration mit `FEATURE_RX_SERIAL`, Provider und
/// Schnittstelle gesetzt; alles andere bleibt am Board-Standard.
fn rx_cfg(provider: u8, uart: i8) -> Config {
    let mut cfg = board_cfg();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::RX_SERIAL;
    let rx = cfg.get_mut::<RxConfig>();
    rx.serialrx_provider = provider;
    rx.rx_uart = uart;
    cfg
}

/// Erwartete `Options`: 8 Datenbits, RX immer an, keine Pull- oder
/// TX-Besonderheiten (kein RX-Protokoll setzt sie in C).
fn options(
    baud: u32,
    tx: bool,
    two_stop_bits: bool,
    even_parity: bool,
    half_duplex: bool,
    inverted: bool,
    push_pull: bool,
) -> Options {
    Options {
        line: Settings {
            baud,
            rx: true,
            tx,
            two_stop_bits,
            even_parity,
            half_duplex,
        },
        inverted,
        push_pull,
        no_pull: false,
        smart_audio: false,
        check_tx: false,
    }
}

#[test]
fn without_rx_serial_no_port() {
    // Provider und Schnittstelle stehen, aber das Feature ist aus:
    // C wählt in `rxInit` (rx.c:333) dann einen anderen Provider.
    // Der Standard der Gruppe trägt RX_SERIAL (Template 0x10400008),
    // darum wird das Bit hier ausdrücklich gelöscht.
    let mut cfg = board_cfg();
    cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature::RX_SERIAL;
    let rx = cfg.get_mut::<RxConfig>();
    rx.serialrx_provider = SERIALRX_CRSF;
    rx.rx_uart = PORT_UART1;
    assert_eq!(receiver_port(&cfg), None);

    // Feature an, aber kein Provider, der einen Port öffnet
    // (C: `default`-Zweig in `serialRxInit`, rx.c:241).
    for provider in [0, 8, 11, 16, 255] {
        assert_eq!(receiver_port(&rx_cfg(provider, PORT_UART1)), None);
    }
}

#[test]
fn crsf_uses_420k_8n1_rxtx() {
    // C: crsf.c:684-690 (`CRSF_BAUDRATE` 420000, `CRSF_PORT_MODE`
    // MODE_RXTX, `CRSF_PORT_OPTIONS` 8N1, kein SERIAL_BIDIR).
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_CRSF, PORT_UART1)),
        Some((1, options(420_000, true, false, false, false, false, false)))
    );
}

#[test]
fn sbus_uses_100k_8e2_inverted() {
    // C: sbus.c:182-209 (`SBUS_BAUDRATE` 100000, MODE_RX,
    // `SERIAL_STOPBITS_2 | SERIAL_PARITY_EVEN`, Umkehrung ist bei
    // SBUS der Standard: `serialrx_inverted ? SERIAL_NOT_INVERTED :
    // SERIAL_INVERTED`).
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_SBUS, PORT_UART1)),
        Some((1, options(100_000, false, true, true, false, true, false)))
    );
    // `sbus_baud_fast` schaltet auf 200000 (sbus.c:186).
    let mut cfg = rx_cfg(SERIALRX_SBUS, PORT_UART1);
    cfg.get_mut::<RxConfig>().sbus_baud_fast = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(200_000, false, true, true, false, true, false)))
    );
    // `serialrx_inverted` kehrt die Umkehrung um (sbus.c:207).
    let mut cfg = rx_cfg(SERIALRX_SBUS, PORT_UART1);
    cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(100_000, false, true, true, false, false, false)))
    );
}

#[test]
fn ibus_uses_115k_8n1() {
    // C: ibus.c:222-228 (`IBUS_BAUDRATE` 115200, MODE_RX, 8N1).
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_IBUS, PORT_UART1)),
        Some((
            1,
            options(115_200, false, false, false, false, false, false)
        ))
    );
}

#[test]
fn further_protocols_match_their_c_files() {
    // C: sumd.c:204 (115200, MODE_RX), sumh.c:140 (115200, MODE_RX,
    // kein SERIAL_BIDIR), srxl2.c:507 (115200, MODE_RXTX, SERIAL_BIDIR
    // immer), ghst.c:434 (420000, MODE_RXTX, SERIAL_BIDIR |
    // SERIAL_BIDIR_PP immer).
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_SUMD, PORT_UART1)),
        Some((
            1,
            options(115_200, false, false, false, false, false, false)
        ))
    );
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_SUMH, PORT_UART1)),
        Some((
            1,
            options(115_200, false, false, false, false, false, false)
        ))
    );
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_SRXL2, PORT_UART1)),
        Some((1, options(115_200, true, false, false, true, false, false)))
    );
    assert_eq!(
        receiver_port(&rx_cfg(SERIALRX_GHST, PORT_UART1)),
        Some((1, options(420_000, true, false, false, true, false, true)))
    );
}

#[test]
fn two_interfaces_pick_the_one_named_in_rx_uart() {
    // Das Board trägt Pins für UART1..4 und UART6; C öffnet genau
    // die Schnittstelle, die `rxConfig->rx_uart` nennt
    // (`openSerialPort(rxConfig->rx_uart, …)`, z. B. crsf.c:673),
    // nicht die erste mit Pins. Mit `rx_uart = UART1` ist das die
    // erste der beiden.
    for (uart, id) in [
        (PORT_UART1, 1),
        (PORT_UART2, 2),
        (PORT_UART3, 3),
        (PORT_UART4, 4),
        (PORT_UART6, 6),
    ] {
        let (got_id, _) = receiver_port(&rx_cfg(SERIALRX_CRSF, uart))
            .unwrap_or_else(|| panic!("UART{id} muss gewählt werden"));
        assert_eq!(got_id, id);
    }
}

#[test]
fn port_the_chip_lacks_is_none() {
    // UART5 hat am Board keine Pins; C streicht Ports ohne Pins in
    // `serialInit` (io/serial.c:610).
    assert_eq!(receiver_port(&rx_cfg(SERIALRX_CRSF, PORT_UART5)), None);
    // Kennungen, die keine UART des Chips sind (VCP, SoftSerial,
    // UART7, NONE, ALL): C findet keinen Usage-Eintrag
    // (`findSerialPortUsageByIdentifier`) oder keinen UART-Typ.
    for uart in [PORT_VCP, PORT_SOFTSERIAL1, PORT_UART7, PORT_NONE, PORT_ALL] {
        assert_eq!(receiver_port(&rx_cfg(SERIALRX_CRSF, uart)), None);
    }
    // Ein Pin, den die Schnittstelle am Chip nicht kann: PB6 ist
    // kein UART5-TX (`has_pin`, txPins in serial_uart.c).
    let mut cfg = rx_cfg(SERIALRX_CRSF, PORT_UART5);
    cfg.get_mut::<SerialPinConfig>().ioTagTx[4] = 0x26; // PB6
    assert_eq!(receiver_port(&cfg), None);
    // Gegenprobe: PC12 kann UART5-TX, dann existiert der Port.
    let mut cfg = rx_cfg(SERIALRX_CRSF, PORT_UART5);
    cfg.get_mut::<SerialPinConfig>().ioTagTx[4] = 0x3C; // PC12
    assert_eq!(
        receiver_port(&cfg),
        Some((5, options(420_000, true, false, false, false, false, false)))
    );
}

#[test]
fn half_duplex_and_inversion_follow_the_protocol() {
    // Eindraht (`halfDuplex` -> SERIAL_BIDIR) gibt es nur, wo das
    // Protokoll es in C vorsieht: IBUS (ibus.c:228), SBUS
    // (sbus.c:208), SUMD (sumd.c:209), nicht bei CRSF (crsf.c:690)
    // und SUMH (sumh.c:140).
    let mut cfg = rx_cfg(SERIALRX_IBUS, PORT_UART1);
    cfg.get_mut::<RxConfig>().halfDuplex = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(115_200, false, false, false, true, false, false)))
    );
    let mut cfg = rx_cfg(SERIALRX_SBUS, PORT_UART1);
    cfg.get_mut::<RxConfig>().halfDuplex = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(100_000, false, true, true, true, true, false)))
    );
    let mut cfg = rx_cfg(SERIALRX_CRSF, PORT_UART1);
    cfg.get_mut::<RxConfig>().halfDuplex = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(420_000, true, false, false, false, false, false)))
    );
    let mut cfg = rx_cfg(SERIALRX_SUMH, PORT_UART1);
    cfg.get_mut::<RxConfig>().halfDuplex = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((
            1,
            options(115_200, false, false, false, false, false, false)
        ))
    );

    // `serialrx_inverted` kehrt die Leitung um, bei SBUS umgekehrt
    // herum (s. `sbus_uses_100k_8e2_inverted`).
    let mut cfg = rx_cfg(SERIALRX_CRSF, PORT_UART1);
    cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(420_000, true, false, false, false, true, false)))
    );
    let mut cfg = rx_cfg(SERIALRX_IBUS, PORT_UART1);
    cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
    assert_eq!(
        receiver_port(&cfg),
        Some((1, options(115_200, false, false, false, false, true, false)))
    );
}

#[test]
fn gyro_sync_with_interrupt() {
    // C: `gyroActiveDev()` in scheduler.c:641-697: EXTI aktiv, wenn
    // `gyroModeSPI != GYRO_EXTI_NO_INT`; `gyroShortPeriod != 0`.
    let sync = gyro_sync(ReadMode::IntDma, 100, 2400, 0);
    assert!(sync.has_exti);
    assert_eq!(sync.detected_exti, 100);
    assert_eq!(sync.sync_exti_cycles, 2400);
    assert!(!sync.short_period);

    let sync = gyro_sync(ReadMode::Int, 7, 0, 125);
    assert!(sync.has_exti);
    assert_eq!(sync.detected_exti, 7);
    assert_eq!(sync.sync_exti_cycles, 0);
    assert!(sync.short_period);

    // INIT zählt wie in C mit (gyroModeSPI ist dann GYRO_EXTI_INIT).
    let sync = gyro_sync(ReadMode::Init, 3, 100, 0);
    assert!(sync.has_exti);
    assert_eq!(sync.detected_exti, 3);
}

#[test]
fn gyro_sync_without_interrupt() {
    // C: `GYRO_EXTI_NO_INT` -> kein EXTI, kurze Periode bleibt aus.
    let sync = gyro_sync(ReadMode::NoInt, 0, 0, 0);
    assert!(!sync.has_exti);
    assert_eq!(sync.detected_exti, 0);
    assert_eq!(sync.sync_exti_cycles, 0);
    assert!(!sync.short_period);
}

#[test]
fn serial_task_follows_the_setting() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    assert_eq!(serial_period_us(&cfg), 10_000, "Standard 100 Hz");
    for (hz, us) in [(101, 9900), (300, 3333), (2000, 500), (0, 10_000)] {
        cfg.get_mut::<SerialConfig>().serial_update_rate_hz = hz;
        assert_eq!(serial_period_us(&cfg), us, "{hz} Hz");
    }
}

#[test]
fn uart_identifier_edges_are_rejected() {
    // Randwerte der Kennungsumrechnung in `receiver_port`:
    // i8::MIN läuft in `checked_sub` über (None statt Panic),
    // 50 ergibt id 0 und 127 id 77, beide außerhalb 1..=6.
    // F405/F411 haben keine weitere UART, daher ist None richtig.
    for uart in [i8::MIN, 50, 127] {
        assert_eq!(receiver_port(&rx_cfg(SERIALRX_CRSF, uart)), None);
    }
}
