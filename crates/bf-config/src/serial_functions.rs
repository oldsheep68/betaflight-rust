// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_feature_map.c,
// src/main/io/serial.c, src/main/io/serial.h, src/main/telemetry/telemetry.c
//! Belegung der Schnittstellen aus der Konfiguration: welche Funktionen an
//! einer Schnittstelle laufen, mit welcher Baudrate, und ob das zusammenpasst.

use crate::gen_pg::{
    BlackboxConfig, EscSensorConfig, GpsConfig, MspConfig, OpticalflowConfig, OsdConfig,
    RangefinderConfig, RcdeviceConfig, RxConfig, TelemetryConfig, VtxSettingsConfig,
};
use crate::pg::Config;

/// C: serialPortFunction_e (src/main/io/serial.h:36-55)
pub mod function {
    pub const MSP: u32 = 1 << 0;
    pub const GPS: u32 = 1 << 1;
    pub const TELEMETRY_FRSKY_HUB: u32 = 1 << 2;
    pub const TELEMETRY_HOTT: u32 = 1 << 3;
    pub const TELEMETRY_LTM: u32 = 1 << 4;
    pub const TELEMETRY_SMARTPORT: u32 = 1 << 5;
    pub const RX_SERIAL: u32 = 1 << 6;
    pub const BLACKBOX: u32 = 1 << 7;
    pub const TELEMETRY_MAVLINK: u32 = 1 << 9;
    pub const ESC_SENSOR: u32 = 1 << 10;
    pub const VTX_SMARTAUDIO: u32 = 1 << 11;
    pub const TELEMETRY_IBUS: u32 = 1 << 12;
    pub const VTX_TRAMP: u32 = 1 << 13;
    pub const RCDEVICE: u32 = 1 << 14;
    pub const LIDAR: u32 = 1 << 15;
    pub const FRSKY_OSD: u32 = 1 << 16;
    pub const VTX_MSP: u32 = 1 << 17;
    pub const OSD_CUSTOM_TEXT: u32 = 1 << 19;
}

/// C: SERIAL_PORT_NONE, SERIAL_PORT_USB_VCP (src/main/io/serial.h:88-89)
pub const NONE: i8 = -1;
pub const USB: i8 = 20;

/// C: baudRates, Index wie in der Konfiguration (src/main/io/serial.h:81)
pub const BAUD_RATES: [u32; 16] = [
    0, 9600, 19200, 38400, 57600, 115200, 230400, 250000, 400000, 460800, 500000, 921600, 1000000,
    1500000, 2000000, 2470000,
];

/// C: serialBaudClass_e (src/main/io/serial_feature_map.h:93-99)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BaudClass {
    Msp = 0,
    Gps,
    Telemetry,
    Blackbox,
}

/// C: portSharing_e (src/main/io/serial.h:30-33)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    Unused,
    NotShared,
    Shared,
}

/// C: TELEMETRY_SHAREABLE_PORT_FUNCTIONS_MASK (src/main/io/serial.h:58)
const TELEMETRY_SHAREABLE_PORT_FUNCTIONS_MASK: u32 =
    function::TELEMETRY_FRSKY_HUB | function::TELEMETRY_LTM | function::TELEMETRY_MAVLINK;

/// C: TELEMETRY_PORT_FUNCTIONS_MASK (src/main/io/serial.h:59), ohne IBUS
const TELEMETRY_PORT_FUNCTIONS_MASK: u32 = TELEMETRY_SHAREABLE_PORT_FUNCTIONS_MASK
    | function::TELEMETRY_HOTT
    | function::TELEMETRY_SMARTPORT;

/// C: FUNCTION_MSP | ALL_FUNCTIONS_SHARABLE_WITH_MSP mit USE_TELEMETRY
/// (src/main/io/serial.c:418)
const SHARABLE_WITH_MSP: u32 =
    function::MSP | function::BLACKBOX | TELEMETRY_PORT_FUNCTIONS_MASK | function::VTX_MSP;

/// C: serialType(...) == SERIALTYPE_SOFTSERIAL, Kennungen 30 bis 39 (Vorgabe)
fn is_softserial(port: i8) -> bool {
    (30..=39).contains(&port)
}

/// Protokoll, Schnittstelle und Baudrate eines Telemetrie-Providers.
/// C: telemetryConfig()->providers[i] (MAX_TELEMETRY_PROVIDERS = 3)
fn provider(t: &TelemetryConfig, i: usize) -> (u8, i8, u8) {
    match i {
        0 => (
            t.providers_0_protocol,
            t.providers_0_uart,
            t.providers_0_baud,
        ),
        1 => (
            t.providers_1_protocol,
            t.providers_1_uart,
            t.providers_1_baud,
        ),
        _ => (
            t.providers_2_protocol,
            t.providers_2_uart,
            t.providers_2_baud,
        ),
    }
}

/// C: vtxFunctionMask (src/main/io/serial_feature_map.c:73-93)
fn vtx_function_mask(vtx_type: u8) -> u32 {
    match vtx_type {
        // VTXDEV_SMARTAUDIO
        3 => function::VTX_SMARTAUDIO,
        // VTXDEV_TRAMP
        4 => function::VTX_TRAMP,
        // VTXDEV_MSP: ein MSP-Videosender spricht MSP auf eigener UART und
        // bringt das MSP-Bit mit; FUNCTION_VTX_MSP allein wäre ein Konflikt.
        5 => function::VTX_MSP | function::MSP,
        _ => 0,
    }
}

/// C: osdFunctionMask (src/main/io/serial_feature_map.c:97-109)
fn osd_function_mask(display_port_device: u8) -> u32 {
    match display_port_device {
        // OSD_DISPLAYPORT_DEVICE_FRSKYOSD
        4 => function::FRSKY_OSD,
        // OSD_DISPLAYPORT_DEVICE_MSP
        3 => function::MSP,
        _ => 0,
    }
}

/// C: telemetryProviderFunctionMask (src/main/io/serial_feature_map.c:113-143)
fn telemetry_provider_function_mask(protocol: u8) -> u32 {
    match protocol {
        1 => function::TELEMETRY_FRSKY_HUB,
        2 => function::TELEMETRY_HOTT,
        3 => function::TELEMETRY_LTM,
        4 => function::TELEMETRY_SMARTPORT,
        5 => function::TELEMETRY_MAVLINK,
        6 => function::TELEMETRY_IBUS,
        _ => 0,
    }
}

/// Bits aus [`function`] an einer Schnittstelle. C: serialSynthesizeFunctionMask
/// (src/main/io/serial_feature_map.c:146-225)
pub fn functions(cfg: &Config, port: i8) -> u32 {
    if port == NONE {
        return 0;
    }

    let mut mask = 0u32;

    let msp = cfg.get::<MspConfig>();
    if msp.msp_uart.contains(&port) {
        mask |= function::MSP;
    }
    if cfg.get::<GpsConfig>().gps_uart == port {
        mask |= function::GPS;
    }
    if cfg.get::<RxConfig>().rx_uart == port {
        mask |= function::RX_SERIAL;
    }
    if cfg.get::<BlackboxConfig>().blackbox_uart == port {
        mask |= function::BLACKBOX;
    }
    if cfg.get::<EscSensorConfig>().esc_sensor_uart == port {
        mask |= function::ESC_SENSOR;
    }
    if cfg.get::<RcdeviceConfig>().rcdevice_uart == port {
        mask |= function::RCDEVICE;
    }
    // USE_GIMBAL entfällt nach Vorgabe.
    let vtx = cfg.get::<VtxSettingsConfig>();
    if vtx.vtx_uart == port {
        mask |= vtx_function_mask(vtx.vtx_type);
    }
    if cfg.get::<RangefinderConfig>().rangefinder_uart == port {
        mask |= function::LIDAR;
    }
    // Ein Modul kann als beide Sensoren antworten, deshalb ist das Bit geteilt
    // statt pro Feature gehalten; zweimal ODERn für eine Schnittstelle ist
    // dasselbe wie einmal.
    if cfg.get::<OpticalflowConfig>().opticalflow_uart == port {
        mask |= function::LIDAR;
    }
    let osd = cfg.get::<OsdConfig>();
    if osd.osd_uart == port {
        mask |= osd_function_mask(osd.displayPortDevice);
    }
    if osd.osd_custom_text_uart == port {
        mask |= function::OSD_CUSTOM_TEXT;
    }
    let telemetry = cfg.get::<TelemetryConfig>();
    for i in 0..3 {
        let (protocol, uart, _) = provider(telemetry, i);
        if uart == port {
            mask |= telemetry_provider_function_mask(protocol);
        }
    }

    mask
}

/// C: serialDefaultPortBaud (src/main/io/serial_feature_map.c:788-801)
pub fn default_baud(class: BaudClass) -> u8 {
    match class {
        // BAUD_115200
        BaudClass::Msp => 5,
        // BAUD_57600
        BaudClass::Gps => 4,
        // BAUD_AUTO
        BaudClass::Telemetry => 0,
        // BAUD_115200
        BaudClass::Blackbox => 5,
    }
}

/// C: serialSynthesizePortBaud (src/main/io/serial_feature_map.c:803-856)
pub fn baud(cfg: &Config, port: i8, class: BaudClass) -> u8 {
    if port == NONE {
        return default_baud(class);
    }

    match class {
        BaudClass::Msp => {
            let msp = cfg.get::<MspConfig>();
            for (&uart, &rate) in msp.msp_uart.iter().zip(msp.msp_baud.iter()) {
                if uart == port {
                    return rate;
                }
            }
        }
        BaudClass::Gps => {
            let gps = cfg.get::<GpsConfig>();
            if gps.gps_uart == port {
                return gps.gps_baud;
            }
        }
        BaudClass::Blackbox => {
            let blackbox = cfg.get::<BlackboxConfig>();
            if blackbox.blackbox_uart == port {
                return blackbox.blackbox_baud;
            }
        }
        BaudClass::Telemetry => {
            let telemetry = cfg.get::<TelemetryConfig>();
            for i in 0..3 {
                let (_, uart, rate) = provider(telemetry, i);
                if uart == port {
                    return rate;
                }
            }
            // OSD custom text fuhr historisch auf der Telemetrie-Baudrate der
            // Schnittstelle und meldet sich deshalb weiter über diese Klasse.
            let osd = cfg.get::<OsdConfig>();
            if osd.osd_custom_text_uart == port {
                return osd.osd_custom_text_baud;
            }
        }
    }

    default_baud(class)
}

/// C: addImpliedMspPort (src/main/io/serial_feature_map.c:749-766)
fn add_implied_msp_port(out: &mut [Option<i8>; 2], count: &mut usize, identifier: i8) {
    if identifier == NONE || *count >= out.len() {
        return;
    }
    if out[..*count].contains(&Some(identifier)) {
        return;
    }
    out[*count] = Some(identifier);
    *count += 1;
}

/// Schnittstellen, die ohne eigenen Eintrag MSP sprechen: OSD, dann Videosender;
/// gleiche nur einmal. C: serialImpliedMspPorts
/// (src/main/io/serial_feature_map.c:766-786) mit maxPorts =
/// IMPLIED_MSP_PORT_COUNT = 2
pub fn implied_msp_ports(cfg: &Config) -> [Option<i8>; 2] {
    let mut out = [None; 2];
    let mut count = 0usize;

    let osd = cfg.get::<OsdConfig>();
    if osd.displayPortDevice == 3 {
        // OSD_DISPLAYPORT_DEVICE_MSP
        add_implied_msp_port(&mut out, &mut count, osd.osd_uart);
    }
    let vtx = cfg.get::<VtxSettingsConfig>();
    if vtx.vtx_type == 5 {
        // VTXDEV_MSP
        add_implied_msp_port(&mut out, &mut count, vtx.vtx_uart);
    }

    out
}

/// Bits eines alten `serial`-Befehls umrechnen. C: serialFunctionMaskFromLegacy
/// mit legacyFunctionMap (src/main/io/serial_feature_map.c:521-556)
pub fn from_legacy(mask: u32) -> u32 {
    // Das Legacy-Layout ist hier eingefroren, damit eine Umnummerierung von
    // serialPortFunction_e nicht ändert, was ein alter Diff bedeutet.
    // Bit 18 bildet C ohne #ifdef auf FUNCTION_GIMBAL ab, obwohl der
    // Gimbal-Zweig in [`functions`] nach Vorgabe entfällt.
    const GIMBAL: u32 = 1 << 18; // C: FUNCTION_GIMBAL
    const LEGACY_FUNCTION_MAP: &[(u32, u32)] = &[
        (1 << 0, function::MSP),
        (1 << 1, function::GPS),
        (1 << 2, function::TELEMETRY_FRSKY_HUB),
        (1 << 3, function::TELEMETRY_HOTT),
        (1 << 4, function::TELEMETRY_LTM),
        (1 << 5, function::TELEMETRY_SMARTPORT),
        (1 << 6, function::RX_SERIAL),
        (1 << 7, function::BLACKBOX),
        (1 << 9, function::TELEMETRY_MAVLINK),
        (1 << 10, function::ESC_SENSOR),
        (1 << 11, function::VTX_SMARTAUDIO),
        (1 << 12, function::TELEMETRY_IBUS),
        (1 << 13, function::VTX_TRAMP),
        (1 << 14, function::RCDEVICE),
        (1 << 15, function::LIDAR), // TF rangefinder
        (1 << 16, function::FRSKY_OSD),
        (1 << 17, function::VTX_MSP),
        (1 << 18, GIMBAL),
        (1 << 19, function::LIDAR), // Nooploop rangefinder
        (1 << 20, function::OSD_CUSTOM_TEXT),
    ];

    let mut out = 0u32;
    for &(legacy_bit, function) in LEGACY_FUNCTION_MAP {
        if mask & legacy_bit != 0 {
            out |= function;
        }
    }
    out
}

/// C: determinePortSharing (src/main/io/serial.c:372-382)
pub fn sharing(cfg: &Config, port: i8, function: u32) -> Sharing {
    if port == NONE {
        return Sharing::Unused;
    }
    let mask = functions(cfg, port);
    if mask & function == 0 {
        return Sharing::Unused;
    }
    // C vergleicht die ganze Maske mit dem einzelnen Funktionsbit.
    if mask == function {
        Sharing::NotShared
    } else {
        Sharing::Shared
    }
}

/// Erste Schnittstelle aus `ports`, an der beides läuft. C: findSharedSerialPort
/// ohne die Suche nach der offenen Schnittstelle, mit isSerialPortShared
/// (src/main/io/serial.c:384-407)
pub fn find_shared(cfg: &Config, ports: &[i8], mask: u32, with: u32) -> Option<i8> {
    for &port in ports {
        if port == NONE {
            continue;
        }
        let m = functions(cfg, port);
        if m & with != 0 && m & mask != 0 {
            return Some(port);
        }
    }
    None
}

/// Empfänger und Telemetrie dürfen sich die Schnittstelle teilen. C:
/// telemetryCheckRxPortShared (src/main/telemetry/telemetry.c:221-252)
pub fn rx_and_telemetry_share(cfg: &Config, port: i8) -> bool {
    let mask = functions(cfg, port);
    let provider = cfg.get::<RxConfig>().serialrx_provider;

    if mask & function::RX_SERIAL != 0
        && mask & TELEMETRY_SHAREABLE_PORT_FUNCTIONS_MASK != 0
        && matches!(provider, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 15 | 16)
    {
        // Spektrum2048, SBUS, SUMD, SUMH, XBUS B, XBUS B RJ01, IBUS,
        // Spektrum1024, MAVLink
        return true;
    }
    if mask & function::TELEMETRY_IBUS != 0 && mask & function::RX_SERIAL != 0 && provider == 7 {
        // IBUS serieller Empfänger & Telemetrie
        return true;
    }
    // USE_MSP_OVER_TELEMETRY und USE_VTX_MSP
    if mask & function::RX_SERIAL != 0 && mask & function::VTX_MSP != 0 {
        return true;
    }
    false
}

/// C: serialPortFunctionsConflict (src/main/io/serial.c:436-473)
pub fn conflict(cfg: &Config, port: i8) -> bool {
    let mask = functions(cfg, port);

    if is_softserial(port) && mask & (function::MSP | function::RX_SERIAL) != 0 {
        // MSP und serieller Empfänger können nicht auf einer Softserial-
        // Schnittstelle laufen
        return true;
    }

    let bit_count = mask.count_ones();

    if mask & function::VTX_MSP != 0 && bit_count == 1 {
        // VTX MSP muss mit RX oder MSP seriell geteilt werden
        return true;
    }

    if bit_count > 1 {
        // geteilt
        if mask & function::MSP != 0 && (mask & !SHARABLE_WITH_MSP) == 0 {
            // MSP & Telemetrie/Blackbox/VTX-MSP
        } else if rx_and_telemetry_share(cfg, port) {
            // serieller Empfänger & Telemetrie
        } else {
            // andere Kombination
            return true;
        }
    }

    false
}

/// `ports`: Schnittstellen des Boards, C: serialPortIdentifiers. C:
/// isSerialConfigValid (src/main/io/serial.c:475-506)
pub fn is_valid(cfg: &Config, ports: &[i8]) -> bool {
    // Mindestens ein MSP-Anschluss. Gezählt werden nur die Plätze, die der
    // Nutzer belegt hat: eine Schnittstelle, die ein Feature durch MSP-Sprechen
    // impliziert, stammt aus IMPLIED_MSP_PORT_COUNT und darf das Budget des
    // Konfigurators nicht aufbrauchen.
    let msp = cfg.get::<MspConfig>();
    let msp_port_count = msp.msp_uart.iter().filter(|&&u| u != NONE).count();

    for &port in ports {
        let mask = functions(cfg, port);

        if port == USB && mask & function::MSP == 0 {
            // MSP muss für die VCP-Schnittstelle aktiviert sein
            return false;
        }

        if conflict(cfg, port) {
            return false;
        }
    }

    msp_port_count != 0
}
