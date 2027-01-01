// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::GpsConfig;
use bf_io::gps::ubx::Ubx;
use bf_io::gps::ubx_config::*;
use bf_io::gps::GpsState;
use bf_oracle_fc::Fc;
use common::{assert_bytes, boot_gps, gps_byte, ubx_message, PORT};

/// Die Baureihen mit ihren Fähigkeiten. C: `ubloxM7orAbove`, `ubloxM8orAbove`,
/// `ubloxM9orAbove` in `gpsData` (src/main/io/gps.h:318).
const SERIES: [(&str, Module); 4] = [
    (
        "M6",
        Module {
            m7: false,
            m8: false,
            m9: false,
        },
    ),
    (
        "M7",
        Module {
            m7: true,
            m8: false,
            m9: false,
        },
    ),
    (
        "M8",
        Module {
            m7: true,
            m8: true,
            m9: false,
        },
    ),
    (
        "M9",
        Module {
            m7: true,
            m8: true,
            m9: true,
        },
    ),
];

/// Setzt die Baureihe in C: die drei Flags stehen in `gpsData`, Bytes 34 bis 36.
fn set_module(fc: &Fc, m: Module) {
    let mut b: [u8; 48] = fc.read("gpsData");
    b[34] = u8::from(m.m7);
    b[35] = u8::from(m.m8);
    b[36] = u8::from(m.m9);
    fc.write("gpsData", b);
}

/// Vergleicht eine Rust-Meldung mit dem, was C nach `call` sendet: die Bytes, dann
/// `ackWaitingMsgId` (Byte 31 von `gpsData`) und `ackState` (Byte 32: 1 wartet,
/// 2 erhalten) gegen `id` und `skip_ack`.
fn check(fc: &Fc, rust: &Message, call: impl FnOnce(), what: &str) {
    fc.serial_tx(PORT); // Sendepuffer leeren
    call();
    let sent = fc.serial_tx(PORT);
    assert_bytes(rust.bytes(), &sent, what);
    let b: [u8; 48] = fc.read("gpsData");
    assert_eq!(rust.id(), b[31], "{what}: ackWaitingMsgId");
    assert!(
        b[32] == 1 || b[32] == 2,
        "{what}: ackState {} ist weder wartend noch erhalten",
        b[32]
    );
    assert_eq!(
        !rust.skip_ack(),
        b[32] == 1,
        "{what}: ackState {} zu skip_ack {}",
        b[32],
        rust.skip_ack()
    );
}

/// MON-VER und CFG-GNSS abfragen: C: `ubloxSendClassMessage` (src/main/io/gps.c:594)
/// und `ubloxSendPollMessage` (src/main/io/gps.c:615).
#[test]
fn poll_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    check(
        &fc,
        &poll_version(),
        || unsafe {
            fc.func::<extern "C" fn(u8, u8, u16)>("gps.c:ubloxSendClassMessage")(
                CLASS_MON,
                MSG_MON_VER,
                0,
            )
        },
        "MON-VER",
    );
    check(
        &fc,
        &poll_gnss(),
        || unsafe { fc.func::<extern "C" fn(u8)>("gps.c:ubloxSendPollMessage")(MSG_CFG_GNSS) },
        "CFG-GNSS abfragen",
    );
}

/// Flugmodell für alle Modelle 0 bis 7, UTC-Standard 0 bis 4 und jede Baureihe.
/// C: `ubloxSendNAV5Message` (src/main/io/gps.c:626).
#[test]
fn flight_model_gegen_c() {
    for utc in 0..=4u8 {
        let (fc, cfg) = boot_gps(1, |g| g.gps_ublox_utc_standard = utc);
        for (name, m) in SERIES {
            set_module(&fc, m);
            for model in 0..=7u8 {
                let what = format!("Flugmodell {model}, UTC {utc}, {name}");
                let rust = flight_model(m, model, cfg.get::<GpsConfig>());
                check(
                    &fc,
                    &rust,
                    || unsafe { fc.func::<extern "C" fn(u8)>("gps.c:ubloxSendNAV5Message")(model) },
                    &what,
                );
            }
        }
    }
}

/// AssistNow für jede Baureihe. C: `ubloxAssistNowAutonomous` (src/main/io/gps.c:715).
#[test]
fn assist_now_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for (name, m) in SERIES {
        set_module(&fc, m);
        check(
            &fc,
            &assist_now(m),
            || unsafe { fc.func::<extern "C" fn()>("gps.c:ubloxAssistNowAutonomous")() },
            &format!("AssistNow {name}"),
        );
    }
}

/// Energiesparmodus für jede Baureihe; unter M8 sendet C nichts.
/// C: `ubloxSendPowerMode` (src/main/io/gps.c:743).
#[test]
fn power_mode_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for (name, m) in SERIES {
        set_module(&fc, m);
        let what = format!("PowerMode {name}");
        match power_mode(m) {
            Some(rust) => check(
                &fc,
                &rust,
                || unsafe { fc.func::<extern "C" fn()>("gps.c:ubloxSendPowerMode")() },
                &what,
            ),
            None => {
                // M7 und älter kennen den Modus nicht (src/main/io/gps.c:756)
                fc.serial_tx(PORT);
                unsafe { fc.func::<extern "C" fn()>("gps.c:ubloxSendPowerMode")() };
                assert!(fc.serial_tx(PORT).is_empty(), "{what}: C sendet dennoch");
            }
        }
    }
}

/// Meldungsraten als CFG-MSG. C: `ubloxSetMessageRate` (src/main/io/gps.c:760).
#[test]
fn message_rate_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for (class, id, rate) in [
        (CLASS_NAV, MSG_NAV_PVT, 1u8),
        (CLASS_NAV, MSG_NAV_SAT, 5),
        (CLASS_NAV, MSG_NAV_SVINFO, 0),
        (CLASS_NAV, MSG_NAV_SOL, 1),
        (CLASS_NMEA_STD, MSG_NMEA_GGA, 0),
        (CLASS_NMEA_STD, MSG_NMEA_VTG, 1),
        (0xFF, 0xEE, 255),
    ] {
        let what = format!("MessageRate {class:#04x}/{id:#04x}, Rate {rate}");
        check(
            &fc,
            &message_rate(class, id, rate),
            || unsafe {
                fc.func::<extern "C" fn(u8, u8, u8)>("gps.c:ubloxSetMessageRate")(class, id, rate)
            },
            &what,
        );
    }
}

/// Meldungsraten als VALSET über die Schlüssel, die C selbst benutzt.
/// C: `ubloxSetMessageRateValSet` (src/main/io/gps.c:769).
#[test]
fn message_rate_valset_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for key in [
        CFG_MSGOUT_UBX_NAV_PVT_UART1,
        CFG_MSGOUT_UBX_NAV_DOP_UART1,
        CFG_MSGOUT_UBX_NAV_SAT_UART1,
        CFG_MSGOUT_NMEA_ID_GGA_UART1,
    ] {
        for rate in [0u8, 1, 5, 255] {
            let what = format!("MessageRateValSet {key:#010x}, Rate {rate}");
            check(
                &fc,
                &message_rate_valset(key, rate),
                || unsafe {
                    fc.func::<extern "C" fn(u32, u8)>("gps.c:ubloxSetMessageRateValSet")(key, rate)
                },
                &what,
            );
        }
    }
}

/// NMEA abschalten. C: `ubloxDisableNMEAValSet` (src/main/io/gps.c:781).
#[test]
fn disable_nmea_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    check(
        &fc,
        &disable_nmea(),
        || unsafe { fc.func::<extern "C" fn()>("gps.c:ubloxDisableNMEAValSet")() },
        "NMEA abschalten",
    );
}

/// Navigationsrate 1 bis 25 Hz für jede Baureihe.
/// C: `ubloxSetNavRate(rate, 1, 1)` (src/main/io/gps.c:817).
#[test]
fn nav_rate_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for (name, m) in SERIES {
        set_module(&fc, m);
        for hz in 1..=25u16 {
            let what = format!("NavRate {hz} Hz, {name}");
            check(
                &fc,
                &nav_rate(m, hz),
                || unsafe {
                    fc.func::<extern "C" fn(u16, u16, u8)>("gps.c:ubloxSetNavRate")(hz, 1, 1)
                },
                &what,
            );
        }
    }
}

/// SBAS für alle Modi 0 bis 5, Integrität ein und aus, jede Baureihe.
/// C: `ubloxSetSbas` (src/main/io/gps.c:848).
#[test]
fn sbas_gegen_c() {
    for mode in 0..=5u8 {
        for integrity in 0..=1u8 {
            let (fc, cfg) = boot_gps(1, |g| {
                g.sbasMode = mode;
                g.sbas_integrity = integrity;
            });
            for (name, m) in SERIES {
                set_module(&fc, m);
                let what = format!("SBAS {mode}, Integrität {integrity}, {name}");
                let rust = sbas(m, cfg.get::<GpsConfig>());
                check(
                    &fc,
                    &rust,
                    || unsafe { fc.func::<extern "C" fn()>("gps.c:ubloxSetSbas")() },
                    &what,
                );
            }
        }
    }
}

/// Rate der Satelliteninformation für jede Baureihe.
/// C: `setSatInfoMessageRate` (src/main/io/gps.c:936).
#[test]
fn sat_info_rate_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    for (name, m) in SERIES {
        set_module(&fc, m);
        for divisor in [0u8, 1, 5, 255] {
            let what = format!("SatInfo {divisor}, {name}");
            check(
                &fc,
                &sat_info_rate(m, divisor),
                || unsafe { fc.func::<extern "C" fn(u8)>("gps.c:setSatInfoMessageRate")(divisor) },
                &what,
            );
        }
    }
}

/// CFG-GNSS über den Empfangsweg: die Antwort des Empfängers einspielen; C sendet
/// die geänderte Konfiguration zurück, Rust baut sie aus `gnss_reply` und `gnss`.
/// C: Fall `CLSMSG(CLASS_CFG, MSG_CFG_GNSS)` in `UBLOX_parse_gps` (src/main/io/gps.c:2758).
#[test]
fn gnss_gegen_c() {
    for (sbas_mode, galileo) in [(SBAS_NONE, 1u8), (SBAS_AUTO, 0), (SBAS_WAAS, 1)] {
        let (fc, cfg) = boot_gps(1, |g| {
            g.sbasMode = sbas_mode;
            g.gps_ublox_use_galileo = galileo;
        });
        // Drei Blöcke: GPS bleibt unverändert, SBAS und Galileo werden umgestellt
        let mut p = [0u8; 4 + 8 * 3];
        p[1] = 32; // numTrkChHw
        p[2] = 16; // numTrkChUse
        p[3] = 3; // numConfigBlocks
        for (i, gnss_id) in [UBLOX_GNSS_GPS, UBLOX_GNSS_SBAS, UBLOX_GNSS_GALILEO]
            .iter()
            .enumerate()
        {
            let base = 4 + 8 * i;
            p[base] = *gnss_id;
            p[base + 1] = 8;
            p[base + 2] = 16;
            p[base + 4..base + 8].copy_from_slice(&UBLOX_GNSS_DEFAULT_SIGCFGMASK.to_le_bytes());
        }
        let message = ubx_message(CLASS_CFG, MSG_CFG_GNSS, &p);
        fc.serial_tx(PORT);
        let mut rust = Ubx::new();
        let mut gps = GpsState::new();
        for &b in &message {
            gps_byte(&fc, b);
            rust.push(b, &mut gps);
        }
        let sent = fc.serial_tx(PORT);
        let mut out = [0u8; 132];
        let len = rust.gnss_reply(cfg.get::<GpsConfig>(), &mut out);
        let what = format!("CFG-GNSS SBAS {sbas_mode}, Galileo {galileo}");
        let msg = gnss(&out[..len]);
        assert_bytes(msg.bytes(), &sent, &what);
        assert!(!msg.skip_ack(), "{what}: wartet auf eine Antwort");
        let b: [u8; 48] = fc.read("gpsData");
        assert_eq!(msg.id(), b[31], "{what}: ackWaitingMsgId");
        assert_eq!(b[32], 1, "{what}: ackState wartet");
    }
}

/// Überlange Nutzdaten, 0 Hz und UTC-Standard über 4: ohne Panic und mit der
/// festgelegten Ersatztinstellung. C läse oder schriebe dabei ausserhalb seiner
/// Puffer (siehe Bericht), darum prüft dieser Test nur Rust.
#[test]
fn grenzfaelle() {
    let (_fc, cfg) = boot_gps(1, |_| {});
    let cfg = *cfg.get::<GpsConfig>();

    // Nutzdaten über 132 Bytes werden abgeschnitten
    let msg = Message::new(CLASS_CFG, MSG_CFG_VALSET, &[0xAA; 200]);
    assert_eq!(msg.bytes().len(), 140, "Rahmen mit 132 Nutzdatenbytes");
    assert_eq!(&msg.bytes()[4..6], &132u16.to_le_bytes(), "Längenfeld");
    assert!(
        msg.bytes()[6..138].iter().all(|&b| b == 0xAA),
        "Nutzdaten abgeschnitten"
    );
    assert_eq!(
        gnss(&[0x55; 200]).bytes().len(),
        140,
        "CFG-GNSS abgeschnitten"
    );

    // 0 Hz gilt wie 1 Hz, keine Division durch 0
    for (name, m) in SERIES {
        assert_eq!(nav_rate(m, 0), nav_rate(m, 1), "0 Hz wie 1 Hz, {name}");
    }

    // UTC-Standard über 4 gilt wie 0
    let mut base = cfg;
    base.gps_ublox_utc_standard = 0;
    let mut above = cfg;
    above.gps_ublox_utc_standard = 5;
    let mut max = cfg;
    max.gps_ublox_utc_standard = 255;
    for (name, m) in SERIES {
        for model in 0..=7u8 {
            assert_eq!(
                flight_model(m, model, &above),
                flight_model(m, model, &base),
                "UTC 5 wie 0, {name}"
            );
            assert_eq!(
                flight_model(m, model, &max),
                flight_model(m, model, &base),
                "UTC 255 wie 0, {name}"
            );
        }
    }
}
