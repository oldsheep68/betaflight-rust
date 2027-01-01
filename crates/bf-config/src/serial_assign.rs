// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_feature_map.c
//! Ändern der Schnittstellen-Belegung: eine Funktion an eine Schnittstelle
//! binden, Baudraten setzen und unmögliche Belegungen aufräumen. Das Gegenstück
//! zu [`crate::serial_functions`], das die Belegung nur liest.

use crate::gen_pg::{
    BlackboxConfig, EscSensorConfig, GpsConfig, MspConfig, OpticalflowConfig, OsdConfig,
    RangefinderConfig, RcdeviceConfig, RxConfig, TelemetryConfig, VtxSettingsConfig,
};
use crate::pg::Config;
use crate::serial_functions::{self as sf, function, BaudClass, NONE};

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

/// Dieselben Felder zum Schreiben.
fn provider_mut(t: &mut TelemetryConfig, i: usize) -> (&mut u8, &mut i8, &mut u8) {
    match i {
        0 => (
            &mut t.providers_0_protocol,
            &mut t.providers_0_uart,
            &mut t.providers_0_baud,
        ),
        1 => (
            &mut t.providers_1_protocol,
            &mut t.providers_1_uart,
            &mut t.providers_1_baud,
        ),
        _ => (
            &mut t.providers_2_protocol,
            &mut t.providers_2_uart,
            &mut t.providers_2_baud,
        ),
    }
}

/// Alle Ansprüche an `port` löschen, damit die Apply-Phase sauber neu
/// vergeben kann. Gekippte Auswahlfelder (rangefinder_hardware,
/// displayPortDevice, vtx_type) bleiben stehen: eine Schnittstelle zu
/// entfernen heisst nicht, die gewählte Hardware oder das Protokoll zu
/// ändern. `keep_msp` spart eine MSP-Belegung auf dem Port, damit das
/// Auflösen eines Konflikts nicht die Verbindung wegnimmt, über die das
/// Board gerade konfiguriert wird.
/// C: clearClaimsOnPort (src/main/io/serial_feature_map.c:335)
fn clear_claims(cfg: &mut Config, port: i8, keep_msp: bool) {
    if !keep_msp {
        let msp = cfg.get_mut::<MspConfig>();
        for slot in &mut msp.msp_uart {
            if *slot == port {
                *slot = NONE;
            }
        }
    }
    {
        let gps = cfg.get_mut::<GpsConfig>();
        if gps.gps_uart == port {
            gps.gps_uart = NONE;
        }
    }
    {
        let rx = cfg.get_mut::<RxConfig>();
        if rx.rx_uart == port {
            rx.rx_uart = NONE;
        }
    }
    {
        let blackbox = cfg.get_mut::<BlackboxConfig>();
        if blackbox.blackbox_uart == port {
            blackbox.blackbox_uart = NONE;
        }
    }
    {
        let esc = cfg.get_mut::<EscSensorConfig>();
        if esc.esc_sensor_uart == port {
            esc.esc_sensor_uart = NONE;
        }
    }
    {
        let rcdevice = cfg.get_mut::<RcdeviceConfig>();
        if rcdevice.rcdevice_uart == port {
            rcdevice.rcdevice_uart = NONE;
        }
    }
    // USE_GIMBAL entfällt nach Vorgabe.
    {
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        if vtx.vtx_uart == port {
            vtx.vtx_uart = NONE;
        }
    }
    {
        let rangefinder = cfg.get_mut::<RangefinderConfig>();
        if rangefinder.rangefinder_uart == port {
            rangefinder.rangefinder_uart = NONE;
        }
    }
    {
        let opticalflow = cfg.get_mut::<OpticalflowConfig>();
        if opticalflow.opticalflow_uart == port {
            opticalflow.opticalflow_uart = NONE;
        }
    }
    {
        let osd = cfg.get_mut::<OsdConfig>();
        if osd.osd_uart == port {
            osd.osd_uart = NONE;
        }
        if osd.osd_custom_text_uart == port {
            osd.osd_custom_text_uart = NONE;
        }
    }
    {
        let telemetry = cfg.get_mut::<TelemetryConfig>();
        for i in 0..3 {
            let (protocol, uart, _) = provider_mut(telemetry, i);
            if *uart == port {
                *protocol = 0; // TELEMETRY_PROTOCOL_NONE
                *uart = NONE;
            }
        }
    }
}

/// Ersten freien Telemetrie-Platz mit `protocol` auf `port` belegen. Die
/// Platzprüfung hat can_apply schon vorab gemacht, ein Überlauf wird hier
/// still verworfen statt gemeldet.
/// C: assignTelemetrySlot (src/main/io/serial_feature_map.c:412)
fn assign_telemetry_slot(cfg: &mut Config, port: i8, protocol: u8) {
    let telemetry = cfg.get_mut::<TelemetryConfig>();
    for i in 0..3 {
        let (slot_protocol, uart, _) = provider_mut(telemetry, i);
        if *slot_protocol == 0 {
            // TELEMETRY_PROTOCOL_NONE
            *slot_protocol = protocol;
            *uart = port;
            return;
        }
    }
}

/// Zahl der Telemetrie-Bits in `mask`.
/// C: countTelemetryBits (src/main/io/serial_feature_map.c:423)
fn count_telemetry_bits(mask: u32) -> usize {
    const BITS: [u32; 6] = [
        function::TELEMETRY_FRSKY_HUB,
        function::TELEMETRY_HOTT,
        function::TELEMETRY_LTM,
        function::TELEMETRY_SMARTPORT,
        function::TELEMETRY_MAVLINK,
        function::TELEMETRY_IBUS,
    ];
    BITS.iter().filter(|&&bit| mask & bit != 0).count()
}

/// Ob die reine MSP+VTX_MSP-Zeile über osd_uart doch noch angewendet werden
/// darf, obwohl alle MSP-Plätze belegt sind: osd_uart öffnet den Port als
/// MSP von allein. Nur die nackte MSP+VTX_MSP-Maske geht diesen Weg; alles
/// andere auf der Leitung verträgt sich entweder nicht mit MSP oder hindert
/// den Port am Öffnen als MSP.
/// C: osdTakesLegacyMspVtxPort (src/main/io/serial_feature_map.c:454)
fn osd_takes_legacy_msp_vtx_port(cfg: &Config, port: i8, mask: u32) -> bool {
    mask == (function::MSP | function::VTX_MSP) && {
        let osd = cfg.get::<OsdConfig>();
        osd.osd_uart == NONE || osd.osd_uart == port
    }
}

/// Ob `mask` auf `port` geschrieben werden kann, ohne halbe Belegungen in
/// den Gruppen zu hinterlassen. Plätze, die der Port schon hält, zählen als
/// frei, weil apply seine eigenen Ansprüche zuerst löscht. Ändert nichts.
/// C: canApplyFunctionMask (src/main/io/serial_feature_map.c:469)
fn can_apply(cfg: &Config, port: i8, mask: u32) -> bool {
    // Höchstens ein VTX-Protokoll pro Schnittstelle.
    let vtx_bits = [
        function::VTX_SMARTAUDIO,
        function::VTX_TRAMP,
        function::VTX_MSP,
    ]
    .iter()
    .filter(|&&bit| mask & bit != 0)
    .count();
    if vtx_bits > 1 {
        return false;
    }

    if mask & function::MSP != 0 {
        let msp = cfg.get::<MspConfig>();
        let available = msp
            .msp_uart
            .iter()
            .filter(|&&uart| uart == NONE || uart == port)
            .count();
        if available < 1 && !osd_takes_legacy_msp_vtx_port(cfg, port, mask) {
            return false;
        }
    }

    let needed = count_telemetry_bits(mask);
    if needed > 0 {
        let telemetry = cfg.get::<TelemetryConfig>();
        let available = (0..3)
            .filter(|&i| {
                let (protocol, uart, _) = provider(telemetry, i);
                protocol == 0 || uart == port
            })
            .count();
        if available < needed {
            return false;
        }
    }

    true
}

/// Belegt `port` neu; `false`: geht nicht, dann bleibt alles unverändert.
/// C: serialApplyFunctionMask (src/main/io/serial_feature_map.c:558)
pub fn apply(cfg: &mut Config, port: i8, functions: u32) -> bool {
    if port == NONE {
        return functions == 0;
    }

    if !can_apply(cfg, port, functions) {
        return false;
    }

    clear_claims(cfg, port, false);

    let mut msp_slot_taken = false;
    if functions & function::MSP != 0 {
        let msp = cfg.get_mut::<MspConfig>();
        for slot in &mut msp.msp_uart {
            if *slot == NONE {
                *slot = port;
                msp_slot_taken = true;
                break;
            }
        }
    }
    // Ohne freien Platz angenommen (can_apply lässt das nur für eine alte
    // MSP+VTX_MSP-Zeile zu): der Port öffnet als MSP allein über osd_uart
    // mit MSP-DisplayPort, also wird der hier gewählt. Ein Diff setzt
    // displayPortDevice nach seinen seriellen Zeilen, stünde an dieser
    // Stelle also noch auf dem Standard. Der Port hat keinen msp_baud-
    // Eintrag, öffnet also mit der Standard-MSP-Baudrate (115200); die
    // MSP-Baudrate auf der alten Zeile wirkt nicht.
    if functions & function::MSP != 0 && !msp_slot_taken {
        // OSD_DISPLAYPORT_DEVICE_MSP
        cfg.get_mut::<OsdConfig>().displayPortDevice = 3;
    }
    if functions & function::GPS != 0 {
        cfg.get_mut::<GpsConfig>().gps_uart = port;
    }
    if functions & function::RX_SERIAL != 0 {
        cfg.get_mut::<RxConfig>().rx_uart = port;
    }
    if functions & function::BLACKBOX != 0 {
        cfg.get_mut::<BlackboxConfig>().blackbox_uart = port;
    }
    if functions & function::ESC_SENSOR != 0 {
        cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = port;
    }
    if functions & function::RCDEVICE != 0 {
        cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = port;
    }
    // USE_GIMBAL entfällt nach Vorgabe.
    // Die VTX-Bitzahl ist vorab auf höchstens eins geprüft, also feuert
    // höchstens einer dieser Zweige und das genannte Protokoll bedient
    // den Port.
    if functions & function::VTX_SMARTAUDIO != 0 {
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.vtx_uart = port;
        vtx.vtx_type = 3; // VTXDEV_SMARTAUDIO
    }
    if functions & function::VTX_TRAMP != 0 {
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.vtx_uart = port;
        vtx.vtx_type = 4; // VTXDEV_TRAMP
    }
    if functions & function::VTX_MSP != 0 {
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.vtx_uart = port;
        vtx.vtx_type = 5; // VTXDEV_MSP
    }
    // Das alte Bit sagt nur "ein serieller Abstands- oder Flusssensor sitzt
    // hier"; welcher Treiber antwortet, bleibt rangefinder_hardware.
    if functions & function::LIDAR != 0 {
        cfg.get_mut::<RangefinderConfig>().rangefinder_uart = port;
    }
    if functions & function::FRSKY_OSD != 0 {
        let osd = cfg.get_mut::<OsdConfig>();
        osd.osd_uart = port;
        osd.displayPortDevice = 4; // OSD_DISPLAYPORT_DEVICE_FRSKYOSD
    }
    if functions & function::OSD_CUSTOM_TEXT != 0 {
        cfg.get_mut::<OsdConfig>().osd_custom_text_uart = port;
    }
    // Das alte VTX_MSP-Bit bedeutete vor 2026.12 "Brille, die das OSD über
    // MSP auf diesem Port zeichnet" (DJI, HDZero, Walksnail). Builds ohne
    // die VTX-Option werfen das Bit oben weg, also nimmt das OSD den Port
    // hier, sofern es nicht schon einen hat. Liest osd_uart, nachdem die
    // Zeilen davor es schon gesetzt haben können.
    if functions & function::VTX_MSP != 0 && cfg.get::<OsdConfig>().osd_uart == NONE {
        cfg.get_mut::<OsdConfig>().osd_uart = port;
    }
    if functions & function::TELEMETRY_FRSKY_HUB != 0 {
        assign_telemetry_slot(cfg, port, 1); // TELEMETRY_PROTOCOL_FRSKY_HUB
    }
    if functions & function::TELEMETRY_HOTT != 0 {
        assign_telemetry_slot(cfg, port, 2); // TELEMETRY_PROTOCOL_HOTT
    }
    if functions & function::TELEMETRY_LTM != 0 {
        assign_telemetry_slot(cfg, port, 3); // TELEMETRY_PROTOCOL_LTM
    }
    if functions & function::TELEMETRY_SMARTPORT != 0 {
        assign_telemetry_slot(cfg, port, 4); // TELEMETRY_PROTOCOL_SMARTPORT
    }
    if functions & function::TELEMETRY_MAVLINK != 0 {
        assign_telemetry_slot(cfg, port, 5); // TELEMETRY_PROTOCOL_MAVLINK
    }
    if functions & function::TELEMETRY_IBUS != 0 {
        assign_telemetry_slot(cfg, port, 6); // TELEMETRY_PROTOCOL_IBUS
    }

    true
}

/// C: serialApplyPortBaud (src/main/io/serial_feature_map.c:695)
pub fn set_baud(cfg: &mut Config, port: i8, class: BaudClass, baud: u8) {
    if port == NONE {
        return;
    }

    match class {
        BaudClass::Msp => {
            let msp = cfg.get_mut::<MspConfig>();
            for (uart, rate) in msp.msp_uart.iter().zip(msp.msp_baud.iter_mut()) {
                if *uart == port {
                    *rate = baud;
                }
            }
        }
        BaudClass::Gps => {
            let gps = cfg.get_mut::<GpsConfig>();
            if gps.gps_uart == port {
                gps.gps_baud = baud;
            }
        }
        BaudClass::Telemetry => {
            {
                let telemetry = cfg.get_mut::<TelemetryConfig>();
                for i in 0..3 {
                    let (_, uart, rate) = provider_mut(telemetry, i);
                    if *uart == port {
                        *rate = baud;
                    }
                }
            }
            // OSD-Custom-Text fuhr historisch auf der Telemetrie-Baudrate
            // des Ports und meldet sich weiter über diese Klasse, also
            // nimmt er sie auf demselben Weg zurück.
            let osd = cfg.get_mut::<OsdConfig>();
            if osd.osd_custom_text_uart == port {
                osd.osd_custom_text_baud = baud;
            }
        }
        BaudClass::Blackbox => {
            let blackbox = cfg.get_mut::<BlackboxConfig>();
            if blackbox.blackbox_uart == port {
                blackbox.blackbox_baud = baud;
            }
        }
    }
}

/// Räumt Schnittstellen mit unmöglicher Belegung auf, MSP bleibt.
/// `ports`: Schnittstellen des Boards, C: serialPortIdentifiers.
/// C: serialDropConflictingAssignments (src/main/io/serial_feature_map.c:858)
pub fn drop_conflicts(cfg: &mut Config, ports: &[i8]) {
    for &port in ports {
        if sf::conflict(cfg, port) {
            clear_claims(cfg, port, true);
        }
    }
}

/// Alles frei, MSP an der ersten. `ports`: Schnittstellen des Boards,
/// C: serialPortIdentifiers.
/// C: serialResetFeatureAssignments (src/main/io/serial_feature_map.c:869)
pub fn reset(cfg: &mut Config, ports: &[i8]) {
    for &port in ports {
        clear_claims(cfg, port, false);
    }

    // Die erste Schnittstelle bleibt MSP, damit das Board nach einem Reset
    // erreichbar bleibt. Ihre Baudrate kommt auf den Klassen-Standard
    // zurück: die Rate der abgelehnten Konfiguration nützt auf einem Board
    // nichts, dessen erste Schnittstelle ein UART ist. Bei leerer Liste
    // bleibt MSP unverändert (C liest hier serialPortIdentifiers[0]).
    if let Some(&first) = ports.first() {
        let msp = cfg.get_mut::<MspConfig>();
        if let Some(slot) = msp.msp_uart.first_mut() {
            *slot = first;
        }
        if let Some(rate) = msp.msp_baud.first_mut() {
            *rate = sf::default_baud(BaudClass::Msp);
        }
    }
}
