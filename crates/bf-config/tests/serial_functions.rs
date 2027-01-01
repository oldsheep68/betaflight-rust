// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Schnittstellen-Abfragen aus `serial_functions` gegen C:
//! 20000 zufällige Belegungen, je Runde alle Kennungen -1, 20, 30, 40, 51 bis 58
//! für `functions`, `baud` (alle Klassen), `sharing` (jedes Bit), `conflict` und
//! `rx_and_telemetry_share`, dazu `implied_msp_ports` und `is_valid`, sowie
//! `from_legacy` über alle einzelnen Bits und 1000 Zufallswerte.
//!
//! Abweichungen vom Aufgabenwortlaut, empirisch am Vergleichsbuild festgestellt
//! (bf_full.so, über die Fc-API ausgelesen):
//! - `serialPortIdentifiers` des Builds ist [51..58] (UART1 bis UART8), **ohne**
//!   USB (20). `isSerialConfigValid` prüft die VCP-Regel damit nie. Der
//!   Vergleich ruft `is_valid` deshalb mit der Liste des Builds auf; die
//!   VCP-Regel und `conflict` auf USB prüfen die festen Erwartungen mit der
//!   Board-Liste [20, 51..58].
//! - `USE_SOFTSERIAL` ist im Build aus (conflict(30) mit MSP ist false in C).
//!   Die Softserial-Regel ist nach Vorgabe implementiert und steht in den
//!   festen Erwartungen; im Zufallsvergleich kommt keine Belegung 30..39 vor.

use bf_config::gen_pg::{
    BlackboxConfig, EscSensorConfig, GpsConfig, MspConfig, OpticalflowConfig, OsdConfig,
    RangefinderConfig, RcdeviceConfig, RxConfig, TelemetryConfig, VtxSettingsConfig,
};
use bf_config::pg::Config;
use bf_config::serial_functions as sf;
use bf_config::serial_functions::function;
use bf_config::view::PgView;
use bf_oracle_fc::{flight::test_config, Fc};

/// Alle Abfrage-Kennungen je Runde: -1, 20, 30, 40, 51 bis 58.
const QUERY_PORTS: [i8; 12] = [-1, 20, 30, 40, 51, 52, 53, 54, 55, 56, 57, 58];
/// Schnittstellen des Vergleichsbuilds (C: serialPortIdentifiers, UART1 bis UART8).
const C_PORTS: [i8; 8] = [51, 52, 53, 54, 55, 56, 57, 58];
/// Board-Liste mit USB für die festen Erwartungen zur VCP-Regel.
const BOARD_PORTS: [i8; 9] = [20, 51, 52, 53, 54, 55, 56, 57, 58];
/// Alle Funktionsbits aus `function`.
const ALL_BITS: [u32; 18] = [
    function::MSP,
    function::GPS,
    function::TELEMETRY_FRSKY_HUB,
    function::TELEMETRY_HOTT,
    function::TELEMETRY_LTM,
    function::TELEMETRY_SMARTPORT,
    function::RX_SERIAL,
    function::BLACKBOX,
    function::TELEMETRY_MAVLINK,
    function::ESC_SENSOR,
    function::VTX_SMARTAUDIO,
    function::TELEMETRY_IBUS,
    function::VTX_TRAMP,
    function::RCDEVICE,
    function::LIDAR,
    function::FRSKY_OSD,
    function::VTX_MSP,
    function::OSD_CUSTOM_TEXT,
];
const CLASSES: [sf::BaudClass; 4] = [
    sf::BaudClass::Msp,
    sf::BaudClass::Gps,
    sf::BaudClass::Telemetry,
    sf::BaudClass::Blackbox,
];

/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }
}

/// Belegung aus -1, 20, 51, 52, 53, 54, damit Belegungen oft zusammenfallen.
fn pick_uart(rng: &mut Rng) -> i8 {
    match rng.below(6) {
        0 => -1,
        1 => 20,
        2 => 51,
        3 => 52,
        4 => 53,
        _ => 54,
    }
}

/// Eine belegte Schnittstelle (ohne -1) für Runden mit wenigen Funktionen.
fn pick_port(rng: &mut Rng) -> i8 {
    match rng.below(5) {
        0 => 20,
        1 => 51,
        2 => 52,
        3 => 53,
        _ => 54,
    }
}

/// Alle für die Abfragen relevanten Felder auf "nicht belegt" stellen.
fn cleared() -> Config {
    let mut cfg = test_config();
    {
        let m = cfg.get_mut::<MspConfig>();
        m.msp_uart = [-1, -1, -1];
        m.msp_baud = [0, 0, 0];
    }
    {
        let g = cfg.get_mut::<GpsConfig>();
        g.gps_uart = -1;
        g.gps_baud = 0;
    }
    {
        let r = cfg.get_mut::<RxConfig>();
        r.rx_uart = -1;
        r.serialrx_provider = 0;
    }
    {
        let b = cfg.get_mut::<BlackboxConfig>();
        b.blackbox_uart = -1;
        b.blackbox_baud = 0;
    }
    cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = -1;
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = -1;
    {
        let v = cfg.get_mut::<VtxSettingsConfig>();
        v.vtx_uart = -1;
        v.vtx_type = 0;
    }
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = -1;
    cfg.get_mut::<OpticalflowConfig>().opticalflow_uart = -1;
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.osd_uart = -1;
        o.displayPortDevice = 0;
        o.osd_custom_text_uart = -1;
        o.osd_custom_text_baud = 0;
    }
    {
        let t = cfg.get_mut::<TelemetryConfig>();
        t.providers_0_protocol = 0;
        t.providers_0_uart = -1;
        t.providers_0_baud = 0;
        t.providers_1_protocol = 0;
        t.providers_1_uart = -1;
        t.providers_1_baud = 0;
        t.providers_2_protocol = 0;
        t.providers_2_uart = -1;
        t.providers_2_baud = 0;
    }
    cfg
}

/// Volle Zufallsbelegung nach Aufgabenvorgabe.
fn random_config(rng: &mut Rng) -> Config {
    let mut cfg = cleared();
    {
        let m = cfg.get_mut::<MspConfig>();
        for slot in &mut m.msp_uart {
            *slot = pick_uart(rng);
        }
        for slot in &mut m.msp_baud {
            *slot = rng.below(16) as u8;
        }
    }
    {
        let g = cfg.get_mut::<GpsConfig>();
        g.gps_uart = pick_uart(rng);
        g.gps_baud = rng.below(16) as u8;
    }
    {
        let r = cfg.get_mut::<RxConfig>();
        r.rx_uart = pick_uart(rng);
        r.serialrx_provider = rng.below(17) as u8;
    }
    {
        let b = cfg.get_mut::<BlackboxConfig>();
        b.blackbox_uart = pick_uart(rng);
        b.blackbox_baud = rng.below(16) as u8;
    }
    cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = pick_uart(rng);
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = pick_uart(rng);
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = pick_uart(rng);
    cfg.get_mut::<OpticalflowConfig>().opticalflow_uart = pick_uart(rng);
    {
        let v = cfg.get_mut::<VtxSettingsConfig>();
        v.vtx_uart = pick_uart(rng);
        v.vtx_type = rng.below(6) as u8;
    }
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.osd_uart = pick_uart(rng);
        o.displayPortDevice = rng.below(6) as u8;
        o.osd_custom_text_uart = pick_uart(rng);
        o.osd_custom_text_baud = rng.below(16) as u8;
    }
    {
        let t = cfg.get_mut::<TelemetryConfig>();
        t.providers_0_protocol = rng.below(7) as u8;
        t.providers_0_uart = pick_uart(rng);
        t.providers_0_baud = rng.below(16) as u8;
        t.providers_1_protocol = rng.below(7) as u8;
        t.providers_1_uart = pick_uart(rng);
        t.providers_1_baud = rng.below(16) as u8;
        t.providers_2_protocol = rng.below(7) as u8;
        t.providers_2_uart = pick_uart(rng);
        t.providers_2_baud = rng.below(16) as u8;
    }
    cfg
}

/// Wenige Funktionen: alles frei, MSP auf USB, höchstens ein weiteres Feature.
fn sparse_config(rng: &mut Rng) -> Config {
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart[0] = 20;
    match rng.below(8) {
        0 => cfg.get_mut::<GpsConfig>().gps_uart = pick_port(rng),
        1 => cfg.get_mut::<RxConfig>().rx_uart = pick_port(rng),
        2 => cfg.get_mut::<BlackboxConfig>().blackbox_uart = pick_port(rng),
        3 => cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = pick_port(rng),
        4 => {
            let v = cfg.get_mut::<VtxSettingsConfig>();
            v.vtx_uart = pick_port(rng);
            v.vtx_type = rng.below(6) as u8;
        }
        5 => {
            let o = cfg.get_mut::<OsdConfig>();
            o.osd_uart = pick_port(rng);
            o.displayPortDevice = rng.below(6) as u8;
        }
        6 => {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.providers_0_protocol = rng.below(7) as u8;
            t.providers_0_uart = pick_port(rng);
        }
        _ => {}
    }
    cfg
}

/// `portSharing_e` als Zahl wie in C (UNUSED=0, NOT_SHARED=1, SHARED=2).
fn sharing_u8(s: sf::Sharing) -> u8 {
    match s {
        sf::Sharing::Unused => 0,
        sf::Sharing::NotShared => 1,
        sf::Sharing::Shared => 2,
    }
}

#[test]
fn matches_c() {
    let fc = Fc::full();
    fc.boot(&test_config());

    // SAFETY: Signaturen aus den C-Quellen (serial_feature_map.c, serial.c,
    // telemetry.c): serialPortIdentifier_e ist i8, serialBaudClass_e und
    // SerialRXType sind u8, portSharing_e als Rückgabe u8, serialPortFunction_e
    // als Parameter u32.
    let c_functions =
        unsafe { fc.func::<extern "C" fn(i8) -> u32>("serialSynthesizeFunctionMask") };
    let c_baud = unsafe { fc.func::<extern "C" fn(i8, u8) -> u8>("serialSynthesizePortBaud") };
    let c_default_baud = unsafe { fc.func::<extern "C" fn(u8) -> u8>("serialDefaultPortBaud") };
    let c_sharing = unsafe { fc.func::<extern "C" fn(i8, u32) -> u8>("determinePortSharing") };
    let c_conflict = unsafe { fc.func::<extern "C" fn(i8) -> bool>("serialPortFunctionsConflict") };
    let c_valid = unsafe { fc.func::<extern "C" fn() -> bool>("isSerialConfigValid") };
    let c_implied =
        unsafe { fc.func::<extern "C" fn(*mut i8, u32) -> u32>("serialImpliedMspPorts") };
    let c_rx_tel =
        unsafe { fc.func::<extern "C" fn(i8, u8) -> bool>("telemetryCheckRxPortShared") };

    // Die Gruppen, die die Abfragen lesen, müssen zum C-Build übertragen
    // werden.
    let failed = fc.set_config(&cleared());
    for pgn in [
        MspConfig::PGN,
        GpsConfig::PGN,
        RxConfig::PGN,
        BlackboxConfig::PGN,
        EscSensorConfig::PGN,
        RcdeviceConfig::PGN,
        VtxSettingsConfig::PGN,
        OsdConfig::PGN,
        TelemetryConfig::PGN,
        RangefinderConfig::PGN,
        OpticalflowConfig::PGN,
    ] {
        assert!(!failed.contains(&pgn), "PGN {pgn} überträgt nicht");
    }

    for class in CLASSES {
        assert_eq!(
            sf::default_baud(class),
            c_default_baud(class as u8),
            "Standard-Baudrate {class:?}"
        );
    }

    let mut rng = Rng::new(0x1370);
    let mut conflict_true = 0u32;
    let mut conflict_false = 0u32;
    let mut valid_true = 0u32;
    let mut valid_false = 0u32;

    for round in 0..20_000u32 {
        // In jeder zweiten Runde wenige Funktionen und MSP auf USB, damit
        // conflict und is_valid beide Ausgänge häufig zeigen.
        let cfg = if round % 2 == 0 {
            sparse_config(&mut rng)
        } else {
            random_config(&mut rng)
        };
        fc.set_config(&cfg);
        let provider = cfg.get::<RxConfig>().serialrx_provider;

        for &port in &QUERY_PORTS {
            assert_eq!(
                sf::functions(&cfg, port),
                c_functions(port),
                "Runde {round} functions({port})"
            );
            for class in CLASSES {
                assert_eq!(
                    sf::baud(&cfg, port, class),
                    c_baud(port, class as u8),
                    "Runde {round} baud({port}, {class:?})"
                );
            }
            for &bit in &ALL_BITS {
                assert_eq!(
                    sharing_u8(sf::sharing(&cfg, port, bit)),
                    c_sharing(port, bit),
                    "Runde {round} sharing({port}, {bit:#x})"
                );
            }
            let rust_conflict = sf::conflict(&cfg, port);
            assert_eq!(
                rust_conflict,
                c_conflict(port),
                "Runde {round} conflict({port})"
            );
            if rust_conflict {
                conflict_true += 1;
            } else {
                conflict_false += 1;
            }
            assert_eq!(
                sf::rx_and_telemetry_share(&cfg, port),
                c_rx_tel(port, provider),
                "Runde {round} rx_and_telemetry_share({port})"
            );
        }

        // Implizite MSP-Schnittstellen, maxPorts = 2 wie die Rust-Rückgabe.
        let mut buf = [i8::MAX; 2];
        let n = c_implied(buf.as_mut_ptr(), 2);
        assert!(n <= 2, "Runde {round} implied_msp_ports liefert {n}");
        let c_implied_ports = [(n > 0).then_some(buf[0]), (n > 1).then_some(buf[1])];
        assert_eq!(
            sf::implied_msp_ports(&cfg),
            c_implied_ports,
            "Runde {round} implied_msp_ports"
        );

        // isSerialConfigValid gegen die Schnittstellenliste des
        // Vergleichsbuilds (UART1 bis UART8; USB kennt der Build nicht, die
        // VCP-Regel steht in den festen Erwartungen).
        let rust_valid = sf::is_valid(&cfg, &C_PORTS);
        assert_eq!(rust_valid, c_valid(), "Runde {round} is_valid");
        if rust_valid {
            valid_true += 1;
        } else {
            valid_false += 1;
        }
    }

    assert!(conflict_true > 100, "conflict wahr nur {conflict_true} mal");
    assert!(
        conflict_false > 100,
        "conflict falsch nur {conflict_false} mal"
    );
    assert!(valid_true > 100, "is_valid wahr nur {valid_true} mal");
    assert!(valid_false > 100, "is_valid falsch nur {valid_false} mal");
}

#[test]
fn from_legacy_matches_c() {
    let fc = Fc::full();
    fc.boot(&test_config());
    // SAFETY: Signatur aus serial_feature_map.c (uint32_t rein, uint32_t raus).
    let c_legacy = unsafe { fc.func::<extern "C" fn(u32) -> u32>("serialFunctionMaskFromLegacy") };

    for bit in 0..32 {
        let mask = 1u32 << bit;
        assert_eq!(sf::from_legacy(mask), c_legacy(mask), "Bit {bit}");
    }
    let mut rng = Rng::new(0x1370);
    for _ in 0..1000 {
        let mask = rng.next();
        assert_eq!(sf::from_legacy(mask), c_legacy(mask), "Maske {mask:#x}");
    }
}

/// Feste Erwartungen für das, was der Vergleichsbuild nicht prüft:
/// Rcdevice/Rangefinder/Opticalflow (im Vergleich auf -1), die Softserial-Regel
/// (im Build aus) und die VCP-Regel auf USB (im Build ohne USB ohne Wirkung).
#[test]
fn fixed_expectations() {
    // RC-Gerät
    let mut cfg = cleared();
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = 52;
    assert_eq!(sf::functions(&cfg, 52), function::RCDEVICE);
    assert_eq!(sf::functions(&cfg, 51), 0);

    // Abstandsensor
    let mut cfg = cleared();
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = 52;
    assert_eq!(sf::functions(&cfg, 52), function::LIDAR);

    // Flusssensor; beide Sensoren auf einer Schnittstelle zählen das geteilte
    // Bit nur einmal
    let mut cfg = cleared();
    cfg.get_mut::<OpticalflowConfig>().opticalflow_uart = 52;
    assert_eq!(sf::functions(&cfg, 52), function::LIDAR);
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = 52;
    assert_eq!(sf::functions(&cfg, 52), function::LIDAR);

    // Softserial (Kennungen 30 bis 39): MSP und serieller Empfänger verboten,
    // andere Funktionen erlaubt; außerhalb des Bereichs gilt die Regel nicht
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart[0] = 30;
    assert!(sf::conflict(&cfg, 30));
    let mut cfg = cleared();
    cfg.get_mut::<RxConfig>().rx_uart = 39;
    assert!(sf::conflict(&cfg, 39));
    let mut cfg = cleared();
    cfg.get_mut::<GpsConfig>().gps_uart = 30;
    assert!(!sf::conflict(&cfg, 30));
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart[0] = 40;
    assert!(!sf::conflict(&cfg, 40));

    // VCP-Regel mit der Board-Liste inklusive USB: USB braucht MSP, und auf
    // USB gilt die Konfliktprüfung wie auf jeder anderen Schnittstelle
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [51, -1, -1];
    assert!(!sf::is_valid(&cfg, &BOARD_PORTS));
    assert!(sf::is_valid(&cfg, &C_PORTS)); // C-Sicht ohne USB
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [20, -1, -1];
    assert!(sf::is_valid(&cfg, &BOARD_PORTS));
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [20, -1, -1];
    cfg.get_mut::<GpsConfig>().gps_uart = 20;
    assert!(!sf::is_valid(&cfg, &BOARD_PORTS));

    // find_shared: erste Schnittstelle der Liste, an der beides läuft
    let mut cfg = cleared();
    {
        let r = cfg.get_mut::<RxConfig>();
        r.rx_uart = 52;
        r.serialrx_provider = 2; // SBUS
    }
    {
        let t = cfg.get_mut::<TelemetryConfig>();
        t.providers_0_protocol = 3; // LTM
        t.providers_0_uart = 52;
        t.providers_1_protocol = 3; // LTM
        t.providers_1_uart = 53;
    }
    assert_eq!(
        sf::find_shared(
            &cfg,
            &[51, 52, 53],
            function::RX_SERIAL,
            function::TELEMETRY_LTM
        ),
        Some(52)
    );
    assert_eq!(
        sf::find_shared(
            &cfg,
            &[53, 52, 51],
            function::RX_SERIAL,
            function::TELEMETRY_LTM
        ),
        Some(52)
    );
    assert_eq!(
        sf::find_shared(
            &cfg,
            &[-1, 52],
            function::RX_SERIAL,
            function::TELEMETRY_LTM
        ),
        Some(52)
    );
    assert_eq!(
        sf::find_shared(
            &cfg,
            &[51, 53],
            function::RX_SERIAL,
            function::TELEMETRY_LTM
        ),
        None
    );
    assert_eq!(
        sf::find_shared(&cfg, &[52], function::GPS, function::TELEMETRY_LTM),
        None
    );
    // Listenreihenfolge entscheidet bei mehreren Treffern
    assert_eq!(
        sf::find_shared(
            &cfg,
            &[53, 52],
            function::TELEMETRY_LTM,
            function::TELEMETRY_LTM
        ),
        Some(53)
    );

    // implied_msp_ports: OSD vor Videosender, gleiche nur einmal, NONE fällt weg
    let mut cfg = cleared();
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.displayPortDevice = 3; // MSP
        o.osd_uart = 53;
    }
    {
        let v = cfg.get_mut::<VtxSettingsConfig>();
        v.vtx_type = 5; // MSP
        v.vtx_uart = 54;
    }
    assert_eq!(sf::implied_msp_ports(&cfg), [Some(53), Some(54)]);
    cfg.get_mut::<VtxSettingsConfig>().vtx_uart = 53;
    assert_eq!(sf::implied_msp_ports(&cfg), [Some(53), None]);
    cfg.get_mut::<OsdConfig>().osd_uart = -1;
    cfg.get_mut::<VtxSettingsConfig>().vtx_uart = 54;
    assert_eq!(sf::implied_msp_ports(&cfg), [Some(54), None]);
    cfg.get_mut::<OsdConfig>().displayPortDevice = 4; // FrSky OSD, kein MSP
    assert_eq!(sf::implied_msp_ports(&cfg), [Some(54), None]);
    cfg.get_mut::<VtxSettingsConfig>().vtx_type = 3; // SmartAudio, kein MSP
    assert_eq!(sf::implied_msp_ports(&cfg), [None, None]);
}
