// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Schnittstellen-Änderungen aus `serial_assign` gegen C:
//! 20000 zufällige Konfigurationen mit zufälligen Masken für `apply` (dazu
//! die alte MSP+VTX_MSP-Zeile bei vollen MSP-Plätzen), `set_baud` für alle
//! Klassen sowie `drop_conflicts` und `reset` nach zufälligen Belegungen.
//! Nach jeder Änderung werden alle beteiligten Gruppen gegen den C-Stand
//! verglichen. Feste Erwartungen decken ab, was der Vergleichsbuild nicht
//! prüft: RC-Gerät, Abstands- und Flusssensor sowie USB in der Portliste.
//!
//! Abweichungen vom Aufgabenwortlaut, empirisch am Vergleichsbuild festgestellt
//! (bf_full.so, über die Fc-API ausgelesen), wie schon in T-1370:
//! - `serialPortIdentifiers` des Builds ist [51..58] (UART1 bis UART8),
//!   **ohne** USB (20); die SITL-Zielvorgabe hat `undef USE_VCP`. C iteriert
//!   in `serialDropConflictingAssignments` und `serialResetFeatureAssignments`
//!   über diese Liste, der Vergleich übergibt sie deshalb auch in Rust (zur
//!   Laufzeit über `findSerialPortIndexByIdentifier` ausgelesen). Die
//!   Aufgabenliste [20, 51..58] steht in den festen Erwartungen.

use bf_config::gen_pg::{
    BlackboxConfig, EscSensorConfig, GpsConfig, MspConfig, OpticalflowConfig, OsdConfig,
    RangefinderConfig, RcdeviceConfig, RxConfig, TelemetryConfig, VtxSettingsConfig,
};
use bf_config::pg::{find, Config};
use bf_config::serial_assign as sa;
use bf_config::serial_functions::{function, BaudClass};
use bf_config::view::PgView;
use bf_oracle_fc::{flight::test_config, Fc};

/// Alle Funktionsbits (Vorgabe für Zufallsmasken).
const ALLOWED_BITS: [u32; 18] = [
    function::RCDEVICE,
    function::LIDAR,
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
    function::FRSKY_OSD,
    function::VTX_MSP,
    function::OSD_CUSTOM_TEXT,
];

const CLASSES: [BaudClass; 4] = [
    BaudClass::Msp,
    BaudClass::Gps,
    BaudClass::Telemetry,
    BaudClass::Blackbox,
];

/// Alle Gruppen, die die Änderungen anfassen können.
const INVOLVED: [u16; 11] = [
    MspConfig::PGN,
    GpsConfig::PGN,
    RxConfig::PGN,
    BlackboxConfig::PGN,
    EscSensorConfig::PGN,
    RcdeviceConfig::PGN,
    VtxSettingsConfig::PGN,
    RangefinderConfig::PGN,
    OpticalflowConfig::PGN,
    OsdConfig::PGN,
    TelemetryConfig::PGN,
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

/// Eine belegte Schnittstelle (ohne -1) für Runden mit vollen MSP-Plätzen.
fn pick_port(rng: &mut Rng) -> i8 {
    match rng.below(5) {
        0 => 20,
        1 => 51,
        2 => 52,
        3 => 53,
        _ => 54,
    }
}

/// Zufallsmaske aus 0 bis 3 Bits von [`ALLOWED_BITS`].
fn random_mask(rng: &mut Rng) -> u32 {
    let take = rng.below(4) as usize;
    let mut bits = ALLOWED_BITS;
    let mut mask = 0u32;
    for i in 0..take {
        let j = i + rng.below((bits.len() - i) as u32) as usize;
        bits.swap(i, j);
        mask |= bits[i];
    }
    mask
}

/// Alle für die Änderungen relevanten Felder auf "nicht belegt" stellen.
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

/// Schnittstellenliste des Vergleichsbuilds (C: serialPortIdentifiers), über
/// `findSerialPortIndexByIdentifier` ausgelesen: alle Kennungen, die der
/// Build kennt, in Listenreihenfolge.
fn c_port_list(fc: &Fc) -> Vec<i8> {
    // SAFETY: Signatur aus serial.c (serialPortIdentifier_e als i8 rein,
    // int raus).
    let find_index =
        unsafe { fc.func::<extern "C" fn(i8) -> i32>("findSerialPortIndexByIdentifier") };
    let mut candidates: Vec<i8> = vec![20];
    candidates.extend(30..=39); // Softserial
    candidates.extend(40..=49); // LPUART
    candidates.extend(50..=66); // UART0 bis UART15
    candidates.extend(70..=77); // PIOUART
    let mut found: Vec<(i32, i8)> = candidates
        .into_iter()
        .filter_map(|port| {
            let index = find_index(port);
            (index >= 0).then_some((index, port))
        })
        .collect();
    found.sort_by_key(|&(index, _)| index);
    found.into_iter().map(|(_, port)| port).collect()
}

/// Alle beteiligten Gruppen vergleichen, die der Build kennt: C-Stand gegen
/// die Rust-Bytes.
fn compare_groups(fc: &Fc, cfg: &Config, comparable: &[u16], what: &str) {
    for &pgn in comparable {
        let idx = find(pgn).unwrap_or(usize::MAX);
        if let Some(c_bytes) = fc.pg(pgn) {
            assert_eq!(
                c_bytes.as_slice(),
                cfg.bytes(idx),
                "{what}: Gruppe {pgn} weicht ab"
            );
        }
    }
}

#[test]
fn matches_c() {
    let fc = Fc::full();
    fc.boot(&test_config());

    // SAFETY: Signaturen aus den C-Quellen (serial_feature_map.c, serial.c):
    // serialPortIdentifier_e ist i8, serialBaudClass_e und baudIndex sind u8,
    // die Maske u32, Rückgaben bool bzw. void.
    let c_apply = unsafe { fc.func::<extern "C" fn(i8, u32) -> bool>("serialApplyFunctionMask") };
    let c_set_baud = unsafe { fc.func::<extern "C" fn(i8, u8, u8)>("serialApplyPortBaud") };
    let c_drop = unsafe { fc.func::<extern "C" fn()>("serialDropConflictingAssignments") };
    let c_reset = unsafe { fc.func::<extern "C" fn()>("serialResetFeatureAssignments") };

    // Welche der beteiligten Gruppen der Build kennt, steht nach dem ersten
    // Transfer fest; der Rest bleibt in den festen Erwartungen.
    let failed = fc.set_config(&cleared());
    let comparable: Vec<u16> = INVOLVED
        .iter()
        .copied()
        .filter(|pgn| !failed.contains(pgn) && fc.pg(*pgn).is_some())
        .collect();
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
        assert!(comparable.contains(&pgn), "PGN {pgn} überträgt nicht");
    }

    // Die Portliste des Builds treibt drop_conflicts und reset auf beiden
    // Seiten; empirisch UART1 bis UART8 ohne USB (siehe Kopf dieser Datei).
    let c_ports = c_port_list(&fc);
    assert_eq!(c_ports, [51, 52, 53, 54, 55, 56, 57, 58]);

    let mut rng = Rng::new(0x1372);
    let mut accepted = 0u32;
    let mut rejected = 0u32;

    // apply: 20000 zufällige Konfigurationen mal zufällige Masken, jede
    // fünfte Runde die alte MSP+VTX_MSP-Zeile bei vollen MSP-Plätzen.
    for round in 0..20_000u32 {
        let mut cfg = random_config(&mut rng);
        let (port, mask) = if round % 5 == 4 {
            // Volle MSP-Plätze: alle Slots auf andere Ports als den
            // Apply-Port, damit die alte Zeile den OSD-Weg nehmen muss.
            let port = pick_port(&mut rng);
            let mut slots = [-1i8; 3];
            let mut n = 0usize;
            for candidate in [20, 51, 52, 53, 54] {
                if candidate != port && n < 3 {
                    slots[n] = candidate;
                    n += 1;
                }
            }
            while n < 3 {
                slots[n] = port;
                n += 1;
            }
            cfg.get_mut::<MspConfig>().msp_uart = slots;
            (port, function::MSP | function::VTX_MSP)
        } else {
            (pick_uart(&mut rng), random_mask(&mut rng))
        };

        fc.set_config(&cfg);
        let c_result = c_apply(port, mask);
        let rust_result = sa::apply(&mut cfg, port, mask);
        assert_eq!(
            rust_result, c_result,
            "Runde {round} apply({port}, {mask:#x}) Rückgabe"
        );
        if rust_result {
            accepted += 1;
        } else {
            rejected += 1;
        }
        compare_groups(
            &fc,
            &cfg,
            &comparable,
            &format!("Runde {round} apply({port}, {mask:#x})"),
        );
    }

    assert!(accepted > 1000, "apply angenommen nur {accepted} mal");
    assert!(rejected > 1000, "apply abgelehnt nur {rejected} mal");

    // set_baud für alle Klassen nach zufälligen Belegungen.
    for round in 0..5000u32 {
        let mut cfg = random_config(&mut rng);
        fc.set_config(&cfg);
        for class in CLASSES {
            let port = pick_uart(&mut rng);
            let baud = rng.below(16) as u8;
            c_set_baud(port, class as u8, baud);
            sa::set_baud(&mut cfg, port, class, baud);
            compare_groups(
                &fc,
                &cfg,
                &comparable,
                &format!("Runde {round} set_baud({port}, {class:?}, {baud})"),
            );
        }
    }

    // drop_conflicts und reset nach zufälligen Belegungen, mit der
    // Portliste des Builds auf beiden Seiten.
    for round in 0..5000u32 {
        let mut cfg = random_config(&mut rng);
        fc.set_config(&cfg);
        c_drop();
        sa::drop_conflicts(&mut cfg, &c_ports);
        compare_groups(
            &fc,
            &cfg,
            &comparable,
            &format!("Runde {round} drop_conflicts"),
        );

        let mut cfg = random_config(&mut rng);
        fc.set_config(&cfg);
        c_reset();
        sa::reset(&mut cfg, &c_ports);
        compare_groups(&fc, &cfg, &comparable, &format!("Runde {round} reset"));
    }
}

/// Feste Erwartungen für das, was der Vergleichsbuild nicht prüft:
/// RC-Gerät, Abstands- und Flusssensor (im Zufallsvergleich auf -1), die
/// Aufgaben-Portliste mit USB und die Sonderfälle von `apply`.
#[test]
fn fixed_expectations() {
    // apply auf der Kennung NONE: nur die leere Maske geht, nichts ändert sich
    let mut cfg = cleared();
    assert!(sa::apply(&mut cfg, -1, 0));
    assert!(!sa::apply(&mut cfg, -1, function::GPS));
    assert_eq!(cfg.get::<GpsConfig>().gps_uart, -1);

    // apply mit zwei VTX-Protokollen wird abgelehnt, alles bleibt unverändert
    let mut cfg = cleared();
    assert!(!sa::apply(
        &mut cfg,
        52,
        function::VTX_SMARTAUDIO | function::VTX_TRAMP
    ));
    assert_eq!(cfg.get::<VtxSettingsConfig>().vtx_uart, -1);
    assert_eq!(cfg.get::<VtxSettingsConfig>().vtx_type, 0);

    // RC-Gerät in apply, auch als Umzug von einem anderen Port
    let mut cfg = cleared();
    assert!(sa::apply(&mut cfg, 52, function::RCDEVICE));
    assert_eq!(cfg.get::<RcdeviceConfig>().rcdevice_uart, 52);
    let mut cfg = cleared();
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = 53;
    assert!(sa::apply(&mut cfg, 52, function::RCDEVICE));
    assert_eq!(cfg.get::<RcdeviceConfig>().rcdevice_uart, 52);

    // Abstandsensor über das geteilte LIDAR-Bit; der Flusssensor bleibt
    // unangetastet (C setzt nur rangefinder_uart, welches Modul antwortet,
    // bleibt rangefinder_hardware)
    let mut cfg = cleared();
    assert!(sa::apply(&mut cfg, 52, function::LIDAR));
    assert_eq!(cfg.get::<RangefinderConfig>().rangefinder_uart, 52);
    assert_eq!(cfg.get::<OpticalflowConfig>().opticalflow_uart, -1);

    // Volle MSP-Plätze, alte MSP+VTX_MSP-Zeile mit freiem osd_uart: angenommen
    // über den OSD-Weg, ohne dass ein MSP-Platz belegt wird
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [51, 53, 54];
    assert!(sa::apply(&mut cfg, 52, function::MSP | function::VTX_MSP));
    assert_eq!(cfg.get::<MspConfig>().msp_uart, [51, 53, 54]);
    assert_eq!(cfg.get::<OsdConfig>().displayPortDevice, 3); // MSP
    assert_eq!(cfg.get::<OsdConfig>().osd_uart, 52);
    assert_eq!(cfg.get::<VtxSettingsConfig>().vtx_uart, 52);
    assert_eq!(cfg.get::<VtxSettingsConfig>().vtx_type, 5); // MSP

    // Dieselbe Zeile mit osd_uart auf einem anderen Port: abgelehnt
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [51, 53, 54];
    cfg.get_mut::<OsdConfig>().osd_uart = 55;
    assert!(!sa::apply(&mut cfg, 52, function::MSP | function::VTX_MSP));
    assert_eq!(cfg.get::<OsdConfig>().osd_uart, 55);
    assert_eq!(cfg.get::<OsdConfig>().displayPortDevice, 0);

    // Volle MSP-Plätze mit anderer Maske als MSP+VTX_MSP: abgelehnt
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [51, 53, 54];
    assert!(!sa::apply(&mut cfg, 52, function::MSP | function::GPS));
    assert_eq!(cfg.get::<GpsConfig>().gps_uart, -1);

    // drop_conflicts: RC-Gerät, Abstands- und Flusssensor auf einer
    // widersprüchlichen Schnittstelle werden abgeräumt, MSP bleibt
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart[0] = 52;
    cfg.get_mut::<GpsConfig>().gps_uart = 52; // MSP + GPS: Konflikt
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = 52;
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = 52;
    cfg.get_mut::<OpticalflowConfig>().opticalflow_uart = 52;
    sa::drop_conflicts(&mut cfg, &[51, 52, 53]);
    assert_eq!(cfg.get::<MspConfig>().msp_uart, [52, -1, -1]); // MSP bleibt
    assert_eq!(cfg.get::<GpsConfig>().gps_uart, -1);
    assert_eq!(cfg.get::<RcdeviceConfig>().rcdevice_uart, -1);
    assert_eq!(cfg.get::<RangefinderConfig>().rangefinder_uart, -1);
    assert_eq!(cfg.get::<OpticalflowConfig>().opticalflow_uart, -1);

    // reset mit der Aufgaben-Portliste inklusive USB: alles frei, MSP an der
    // ersten Schnittstelle mit Standard-Baudrate
    let mut cfg = cleared();
    cfg.get_mut::<GpsConfig>().gps_uart = 52;
    cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = 52;
    cfg.get_mut::<RangefinderConfig>().rangefinder_uart = 53;
    cfg.get_mut::<OpticalflowConfig>().opticalflow_uart = 54;
    cfg.get_mut::<MspConfig>().msp_baud = [9, 9, 9];
    sa::reset(&mut cfg, &[20, 51, 52, 53, 54]);
    assert_eq!(cfg.get::<MspConfig>().msp_uart, [20, -1, -1]);
    assert_eq!(cfg.get::<MspConfig>().msp_baud, [5, 9, 9]);
    assert_eq!(cfg.get::<GpsConfig>().gps_uart, -1);
    assert_eq!(cfg.get::<RcdeviceConfig>().rcdevice_uart, -1);
    assert_eq!(cfg.get::<RangefinderConfig>().rangefinder_uart, -1);
    assert_eq!(cfg.get::<OpticalflowConfig>().opticalflow_uart, -1);

    // reset mit leerer Liste ändert nichts an MSP
    let mut cfg = cleared();
    {
        let msp = cfg.get_mut::<MspConfig>();
        msp.msp_uart = [52, -1, -1];
        msp.msp_baud = [7, 0, 0];
    }
    cfg.get_mut::<GpsConfig>().gps_uart = 52;
    sa::reset(&mut cfg, &[]);
    assert_eq!(cfg.get::<MspConfig>().msp_uart, [52, -1, -1]);
    assert_eq!(cfg.get::<MspConfig>().msp_baud, [7, 0, 0]);
    assert_eq!(cfg.get::<GpsConfig>().gps_uart, 52);

    // set_baud: MSP-Baudrate auf allen Plätzen der Schnittstelle, die
    // Telemetrie-Klasse erreicht auch den OSD-Custom-Text, NONE tut nichts
    let mut cfg = cleared();
    cfg.get_mut::<MspConfig>().msp_uart = [52, 52, 51];
    sa::set_baud(&mut cfg, 52, BaudClass::Msp, 12);
    assert_eq!(cfg.get::<MspConfig>().msp_baud, [12, 12, 0]);

    let mut cfg = cleared();
    cfg.get_mut::<OsdConfig>().osd_custom_text_uart = 52;
    sa::set_baud(&mut cfg, 52, BaudClass::Telemetry, 6);
    assert_eq!(cfg.get::<OsdConfig>().osd_custom_text_baud, 6);

    let mut cfg = cleared();
    sa::set_baud(&mut cfg, -1, BaudClass::Gps, 6);
    assert_eq!(cfg.get::<GpsConfig>().gps_baud, 0);
}
