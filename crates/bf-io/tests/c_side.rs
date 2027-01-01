// SPDX-License-Identifier: GPL-3.0-or-later
//! Zeigt für jedes Modul, wie der C-Code im Test läuft und dass er antwortet. Vorlage für die Vergleichstests.
mod common;

use bf_config::gen_pg::{BlackboxConfig, RxConfig, TelemetryConfig};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::*;

fn data() -> bf_io::data::FlightData {
    let mut d = random_data(&mut Rng::new(7));
    (d.sensors, d.state_flags, d.throttle_low, d.rc_data[3]) = (0x3F, 7, 0, 0.0);
    (d.battery.voltage_configured, d.battery.amperage_configured) = (1, 1);
    (d.boxes, d.gps.num_sat) = (0, 12);
    d
}

/// Ruft einen Handler der Form `void f(timeUs_t)` auf.
fn at(fc: &Fc, name: &str, us: u32) {
    fc.set_time(us.into());
    unsafe { fc.func::<extern "C" fn(u32)>(name)(us) }
}

#[test]
fn frsky_hub() {
    let (fc, _) = boot_telemetry(1, |_| {});
    apply(&fc, &data());
    let mut sent = Vec::new();
    for n in 0..80 {
        at(&fc, "handleFrSkyHubTelemetry", 6_000_000 + n * 125_000);
        sent.extend(fc.serial_tx(PORT));
    }
    // Spannung, Position und Zeit kommen vor
    for id in [0x06, 0x13, 0x17] {
        assert!(sent.windows(2).any(|w| w == [0x5E, id]), "{id:02x}");
    }
}

#[test]
fn hott() {
    let (fc, _) = boot_telemetry(2, |_| {});
    apply(&fc, &data());
    for (address, start) in [(0x8E, [0x7C, 0x8E]), (0x8A, [0x7C, 0x8A])] {
        let mut sent = Vec::new();
        for n in 0..400u32 {
            if n == 10 {
                fc.serial_rx(PORT, &[0x80, address]);
            }
            at(&fc, "handleHoTTTelemetry", 1_000_000 + n * 1000);
            sent.extend(fc.serial_tx(PORT));
        }
        assert_eq!(sent.len(), 45, "44 Byte und Prüfsumme");
        assert_eq!(sent[..2], start);
        let sum = sent[..44].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        assert_eq!(sent[44], sum);
    }
}

#[test]
fn smartport() {
    let (fc, _) = boot_telemetry(4, |cfg| {
        cfg.get_mut::<TelemetryConfig>().disabledSensors = 0;
    });
    apply(&fc, &data());
    let mut sent = Vec::new();
    for n in 0..100u32 {
        fc.serial_rx(PORT, &[0x7E, 0x1B]);
        fc.set_time(1_000_000 + u64::from(n) * 12_000);
        fc.call("handleSmartPortTelemetry");
        let frame = fc.serial_tx(PORT);
        assert!(frame.is_empty() || frame[0] == 0x10, "{frame:02x?}");
        sent.extend(frame);
    }
    assert!(sent.len() > 500, "{}", sent.len());
}

#[test]
fn ibus() {
    let (fc, _) = boot_telemetry(6, |_| {});
    apply(&fc, &data());
    for command in [0x81u8, 0x91, 0xA1, 0xA2, 0xA3] {
        let sum = 0xFFFFu16 - 4 - u16::from(command);
        fc.serial_rx(PORT, &[4, command, sum as u8, (sum >> 8) as u8]);
        fc.call("handleIbusTelemetry");
        let answer = fc.serial_tx(PORT);
        assert_eq!(answer[1], command, "{answer:02x?}");
        // Die Leitung ist halbduplex: das eigene Echo überliest der Code
        fc.serial_rx(PORT, &answer);
        fc.call("handleIbusTelemetry");
        assert!(fc.serial_tx(PORT).is_empty());
    }
}

/// Startet C neu mit den Sensoren aus `d`: CRSF und Ghost legen den Sendeplan nur beim Start fest.
fn init_rx_telemetry(fc: &Fc, d: &bf_io::data::FlightData, init: &str) {
    apply(fc, d);
    fc.call(init);
}

#[test]
fn crsf() {
    let fc = Fc::full();
    fc.boot(&test_config());
    let mut d = data();
    init_rx_telemetry(&fc, &d, "initCrsfTelemetry");
    let mut kinds = Vec::new();
    for n in 0..40 {
        // Neue GPS-Lösung alle fünf Durchgänge; der Empfänger meldet jede Sendegelegenheit
        d.gps.time = n / 5 + 1;
        apply(&fc, &d);
        fc.call("crsfScheduleTelemetryResponse");
        at(&fc, "handleCrsfTelemetry", 1_000_000 + n * 20_000);
        let frame = take_rx_telemetry(&fc, "crsf.c");
        if !frame.is_empty() {
            assert_eq!((frame[0], usize::from(frame[1])), (0xC8, frame.len() - 2));
            kinds.push(frame[2]);
        }
    }
    // GPS, Vario, Akku, Barometer, Höhe, Lage, Flugmodus, Magnetometer
    for kind in [0x02, 0x07, 0x08, 0x09, 0x11, 0x12, 0x1E, 0x21] {
        assert!(kinds.contains(&kind), "{kind:02x} fehlt: {kinds:02x?}");
    }
}

#[test]
fn ghst() {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 14;
    let fc = Fc::full();
    fc.boot(&cfg);
    init_rx_telemetry(&fc, &data(), "initGhstTelemetry");
    unsafe { fc.func::<extern "C" fn(bool)>("setGhstTelemetryState")(true) };
    let mut kinds = Vec::new();
    for n in 0..8 {
        at(&fc, "handleGhstTelemetry", 1_000_000 + n * 50_000);
        kinds.push(take_rx_telemetry(&fc, "ghst.c")[2]);
    }
    assert_eq!(kinds, [0x23, 0x25, 0x26, 0x27, 0x23, 0x25, 0x26, 0x27]);
}

#[test]
fn smartaudio() {
    let (fc, _) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
    vtx_process(&fc, 1_000_000);
    let request = fc.serial_tx(PORT);
    assert_eq!(request, [0xAA, 0x55, 0x03, 0x00, 0x9F]);
    // Antwort eines Geräts der Version 2.1 aus der Protokollbeschreibung von TBS
    let mut answer = vec![
        0x11, 0x0C, 0x00, 0x01, 0x00, 0x16, 0xE9, 0x14, 0x03, 0x00, 0x0E, 0x14, 0x1A, 0x01,
    ];
    let crc = answer.iter().fold(0u8, |c, b| {
        (0..8).fold(
            c ^ b,
            |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 },
        )
    });
    answer.push(crc);
    fc.serial_rx(PORT, &[0xAA, 0x55]);
    fc.serial_rx(PORT, &answer);
    vtx_process(&fc, 1_050_000);
    assert_eq!(fc.read::<i8>("saDevice"), 3, "Version");
}

#[test]
fn tramp() {
    let (fc, _) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    vtx_process(&fc, 1_000_000);
    let request = fc.serial_tx(PORT);
    assert_eq!((request.len(), request[0], request[1]), (16, 0x0F, b'r'));
}

#[test]
fn blackbox_encoding() {
    let mut cfg = test_config();
    let b = cfg.get_mut::<BlackboxConfig>();
    (b.device, b.blackbox_uart) = (3, UART);
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("blackboxDeviceOpen")() });
    fc.serial_tx(PORT);
    unsafe { fc.func::<extern "C" fn(i32)>("blackboxWriteSignedVB")(-300) };
    assert_eq!(fc.serial_tx(PORT), [0xD7, 0x04]);
}

#[test]
fn crsf_single_frames() {
    let fc = Fc::full();
    fc.boot(&test_config());
    apply(&fc, &data());
    for (name, kind, len) in [
        ("crsfFrameGps", 0x02, 19),
        ("crsfFrameGpsTime", 0x03, 13),
        ("crsfFrameGpsExtended", 0x06, 24),
        ("crsfFrameVarioSensor", 0x07, 6),
        ("crsfFrameBatterySensor", 0x08, 12),
        ("crsfFrameAltitude", 0x09, 7),
        ("crsfFrameHeartbeat", 0x0B, 6),
        ("crsfFrameBaro", 0x11, 12),
        ("crsfFrameMag", 0x12, 10),
        ("crsfFrameAttitude", 0x1E, 10),
        ("crsfFrameFlightMode", 0x21, 0),
        ("crsfFrameDeviceInfo", 0x29, 0),
    ] {
        let frame = c_crsf_frame(&fc, name);
        assert_eq!((frame[0], frame[2]), (0xC8, kind), "{name}");
        assert_eq!(usize::from(frame[1]), frame.len() - 2, "{name}");
        assert!(len == 0 || frame.len() == len, "{name}: {}", frame.len());
    }
}

#[test]
fn gps_nmea() {
    let (fc, _) = boot_gps(0, |_| {});
    let mut solutions = 0;
    for body in [
        "GNGSA,A,3,01,02,03,04,05,06,07,08,09,10,11,12,1.50,0.80,1.20",
        "GNRMC,120001.20,A,4703.12345,N,00718.54321,E,19.4,84.4,301226,,,A",
        "GNGGA,120001.20,4703.12345,N,00718.54321,E,1,12,0.8,545.4,M,46.9,M,,",
    ] {
        for b in nmea_sentence(body).bytes() {
            solutions += u32::from(gps_byte(&fc, b));
        }
    }
    let s = gps_state(&fc);
    assert_eq!(solutions, 1);
    assert_eq!((s.data.lat, s.data.lon), (470_520_566, 73_090_533));
    assert_eq!((s.data.alt_cm, s.data.num_sat, s.fix), (54_540, 12, true));
    assert_eq!((s.data.pdop, s.data.ground_course), (150, 844));
    assert_eq!((s.data.ground_speed, s.last_nav_ts), (997, 1200));
}

#[test]
fn gps_ubx() {
    let (fc, _) = boot_gps(1, |_| {});
    let mut p = [0u8; 92]; // NAV-PVT
    p[0..4].copy_from_slice(&100_000u32.to_le_bytes());
    p[4..6].copy_from_slice(&2026u16.to_le_bytes());
    (p[6], p[7], p[8], p[9], p[10], p[11]) = (12, 30, 12, 0, 0, 3);
    p[16..20].copy_from_slice(&(-200_000_000i32).to_le_bytes());
    (p[20], p[21], p[23]) = (3, 1, 14);
    p[28..32].copy_from_slice(&470_520_575i32.to_le_bytes());
    let message = ubx_message(1, 7, &p);
    let new: Vec<bool> = message.iter().map(|b| gps_byte(&fc, *b)).collect();
    assert_eq!(new.iter().position(|n| *n), Some(message.len() - 1));
    let d = gps_state(&fc).data;
    assert_eq!((d.lat, d.num_sat), (470_520_575, 14));
    // Die Nanosekunden sind negativ: eine Sekunde zurück, über Mitternacht zählt der Tag mit
    assert_eq!((d.hour, d.min, d.sec, d.millis), (11, 59, 59, 800));
}

#[test]
fn gps_connection() {
    let (fc, _) = boot_gps(1, |_| {});
    let start = (fc.time() / 1000) as u32;
    assert_eq!(gps_link(&fc).0, 1); // GPS_STATE_DETECT_BAUD
    let poll = gps_task(&fc, start + 10, &[]);
    assert_eq!(poll, ubx_message(0x0A, 0x04, &[])); // MON-VER
    let mut version = [0u8; 40];
    version[30..38].copy_from_slice(b"000A0000");
    let baud = gps_task(&fc, start + 20, &ubx_message(0x0A, 0x04, &version));
    assert!(baud.starts_with(b"$PUBX,41,1,0003,0001,"));
    assert_eq!(gps_link(&fc), (3, 0, 0, 6)); // GPS_STATE_CHANGE_BAUD, M10
}

#[test]
fn vtx_msp() {
    let (fc, _) = boot_vtx_msp(|v| (v.band, v.channel, v.power) = (5, 1, 3));
    // Eine Änderung meldet C beim nächsten Durchgang, frühestens nach 200 ms
    unsafe {
        fc.func::<extern "C" fn(*mut std::ffi::c_void, u8)>("vtxCommonSetPitMode")(
            vtx_device(&fc),
            1,
        )
    };
    vtx_process(&fc, 1_000_000);
    let sent = fc.serial_tx(PORT);
    assert_eq!(sent[..8], [b'$', b'X', b'>', 0, 88, 0, 15, 0]); // MSP_VTX_CONFIG
    assert_eq!(sent[8..13], [5, 5, 1, 3, 1]);
}

#[test]
fn vtx_stick_command_has_no_limit() {
    let (fc, _) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    // `band` ist das erste Byte von `vtxSettingsConfig_t`
    let band = || fc.read::<u8>("vtxSettingsConfig_System");
    fc.write("vtxSettingsConfig_System", 5u8);
    unsafe { fc.func::<extern "C" fn()>("vtxIncrementBand")() };
    assert_eq!(band(), 6); // F-071: die Tabelle hat nur fünf Bänder
    fc.write("vtxSettingsConfig_System", 0u8);
    unsafe { fc.func::<extern "C" fn()>("vtxDecrementBand")() };
    assert_eq!(band(), 255);
}

#[test]
fn led_strip() {
    use bf_config::gen_pg::LedStripStatusModeConfig;
    use bf_io::led::{self, palette, Hsv, Led};
    use common::led::*;
    let mut rng = Rng::new(3);
    let (fc, mut cfg) = boot_led(true, |_| {});
    let c_palette: [Hsv; 14] = fc.read("hsv");
    for (i, c) in c_palette.iter().enumerate() {
        assert_eq!(palette::get(i as u8), *c);
    }
    // Farben, Betriebsarten, Zustände: jede Nummer einmal anders
    let leds = random_leds(&mut rng, 32, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], 0x7F);
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = leds;
        c.colors_15_h = 77;
        c.modeColors_4_color = [1, 3, 5, 7, 9, 11];
        c.specialColors_color = [2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7];
    });
    let c = cfg.get::<LedStripStatusModeConfig>();
    assert_eq!((led::color(c, 15).h, led::color(c, 2)), (77, palette::RED));
    assert_eq!(led::mode_color(c, 4, 2), palette::LIME_GREEN);
    assert_eq!(led::special_color(c, led::special::ARMED), palette::YELLOW);
    assert_eq!(fc.read::<[u8; 4]>("ledCounts")[0], 32);
    let l = Led(led(3, 9, 7, 0b10_0110, 8, 0b100_0010));
    assert_eq!(
        (l.x(), l.y(), l.color(), l.directions(), l.function()),
        (3, 9, 7, 0b10_0110, 8)
    );
    assert!(l.has(6) && l.has(1) && !l.has(0));

    // RSSI in Prozent für jeden Wert
    let (mut d, extra) = random_inputs(&mut rng);
    for rssi in 0..=1023 {
        d.rssi = rssi;
        fc.write("rx.c:rssi", rssi);
        let c = unsafe { fc.func::<extern "C" fn() -> u8>("getRssiPercent")() };
        assert_eq!(input(&cfg, &d, &extra, None).rssi_percent(), c);
    }
    apply_led(&fc, &d, &extra);

    // Eine Schicht läuft und stellt ihren Zeitpunkt weiter
    let before = random_strip(&mut rng);
    set_c_strip(&fc, &before);
    assert_eq!(c_layer(&fc, "applyRainbowLayer", true, 1000), 1000 + 16_666);
    let after = c_strip(&fc);
    for (i, led) in leds.iter().enumerate() {
        assert_eq!(after[i] != before[i], Led(*led).has(1), "LED {i}");
    }
    assert!(c_vtx_state(&fc).is_some());
    assert!(c_vtx_state(&boot_led(false, |_| {}).0).is_none());
}

/// F-074: Der Versatz des Regenbogens läuft in C nach Stunden über, die Farbe wird ungültig und die LED zeigt die
/// zuletzt berechnete Farbe.
#[test]
fn led_rainbow_offset_overflows() {
    use bf_io::led::Hsv;
    use common::led::*;
    let (fc, mut cfg) = boot_led(false, |_| {});
    set_leds(&fc, &mut cfg, |c| {
        c.ledConfigs = [0; 32];
        c.ledConfigs[0] = led(0, 0, 0, 0, 0, 1 << 1);
    });
    let rgb = |h: u16| {
        let c = Hsv::new(h, 0, 255);
        // SAFETY: `rgbColor24bpp_t *hsvToRgb24(const hsvColor_t *)`
        unsafe { *fc.func::<extern "C" fn(*const Hsv) -> *const [u8; 3]>("hsvToRgb24")(&c) }
    };
    c_layer(&fc, "applyRainbowLayer", true, 0);
    assert_eq!(c_strip(&fc)[0].h, 2); // 120 / 60
    fc.write("ledstrip.c:offset", i32::MAX - 60);
    c_layer(&fc, "applyRainbowLayer", true, 0);
    let hue = c_strip(&fc)[0].h;
    assert!(hue > 359, "{hue}");
    assert_eq!(rgb(120), [0, 255, 0]);
    assert_eq!(rgb(hue), [0, 255, 0], "der vorige Wert bleibt stehen");
}

/// Ruft in C die Antwort auf eine Anfrage des Jeti-Empfängers auf: gesendeter Rahmen und nächster Messwert.
fn jeti_answer(fc: &Fc, packet: u8, item: u8) -> (Vec<u8>, u8) {
    // SAFETY: `static uint8_t sendJetiExBusTelemetry(uint8_t packetID, uint8_t item)`
    let next =
        unsafe { fc.func::<extern "C" fn(u8, u8) -> u8>("sendJetiExBusTelemetry")(packet, item) };
    (fc.serial_tx(0), next)
}

#[test]
fn jeti() {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 8;
    let fc = Fc::full();
    fc.boot(&cfg);
    init_rx_telemetry(&fc, &data(), "initJetiExBusTelemetry");
    fc.serial_tx(0);
    let mut item = 0;
    let mut names = Vec::new();
    for n in 0..300u32 {
        let (frame, next) = jeti_answer(&fc, n as u8, item);
        item = next;
        assert_eq!(
            (frame[0], frame[1], frame[4]),
            (0x3B, 1, 0x3A),
            "{frame:02x?}"
        );
        assert_eq!((usize::from(frame[2]), frame[3]), (frame.len(), n as u8));
        if frame[7] & 0xC0 == 0 {
            let len = usize::from(frame[14] >> 3);
            names.push(String::from_utf8_lossy(&frame[15..15 + len]).into_owned());
        }
    }
    assert!(
        names.len() == 255 && names.iter().any(|n| n == "Voltage"),
        "{names:?}"
    );
}

/// F-075: Ohne einen einzigen Messwert nimmt C die Länge aus fremdem Speicher hinter der Tabelle.
#[test]
fn jeti_without_sensors_reads_past_table() {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 8;
    let fc = Fc::full();
    fc.boot(&cfg);
    let mut d = data();
    (d.sensors, d.features) = (0, 0);
    (d.battery.voltage_configured, d.battery.amperage_configured) = (0, 0);
    fc.write("exSensorEnabled", 0u32);
    init_rx_telemetry(&fc, &d, "initJetiExBusTelemetry");
    fc.serial_tx(0);
    assert_eq!(fc.read::<u32>("exSensorEnabled"), 0);
    assert_eq!(fc.read::<u8>("firstActiveSensor"), 0);
    let mut item = 0;
    for _ in 0..255 {
        item = jeti_answer(&fc, 1, item).1;
    }
    // Eintrag 0 ist die Gerätebezeichnung mit Art 255; `exDataTypeLen` hat 10 Einträge
    assert_eq!(item, 0);
    // Der Messwert nach der Beschreibung greift auf `exDataTypeLen[255]` zu
    let (frame, _) = jeti_answer(&fc, 1, 0);
    assert_eq!(frame[13], 0xFF, "Art 255");
}

/// OSD: Werte kommen in C an, alle Elemente mit Vorder- oder Hintergrund lassen sich zeichnen.
#[test]
fn osd_elements() {
    use bf_io::osd::{item, severity};
    use common::osd::*;
    let mut rng = Rng::new(9);
    let (fc, mut cfg) = boot_osd(|_| {});
    let (mut seen_front, mut seen_back) = (0, 0);
    for round in 0..400 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let (d, v) = random_scene(&fc, &mut rng);
        assert_eq!(v, values(&fc));
        for i in 0..item::COUNT as u8 {
            for kind in 0..4 {
                let front = c_element(&fc, i, false, kind, 20, 10);
                let back = c_element(&fc, i, true, kind, 20, 10);
                seen_front += u32::from(front.is_some());
                seen_back += u32::from(back.is_some());
            }
        }
        let input = osd_input(&cfg, &d, &v);
        let e = c_element(&fc, item::RSSI_VALUE, false, 0, 1, 1).expect("RSSI");
        assert_eq!(
            e.attr == severity::CRITICAL,
            input.rssi_percent() < input.cfg.rssi_alarm
        );
        let e = c_element(&fc, item::MAH_DRAWN, false, 0, 1, 1).expect("mAh");
        let alarm = input.capacity_alarm();
        assert_eq!(
            e.attr == severity::CRITICAL,
            alarm > 0 && d.battery.mah_drawn >= alarm.into()
        );
    }
    assert_eq!((seen_front / 1600, seen_back / 1600), (80, 6));
}

/// F-076: Acht Motoren mit Temperatur ergeben 34 Zeichen und die 0, der Puffer des Originals hat 32 Bytes.
#[test]
fn osd_esc_temperature_overflows() {
    use bf_io::osd::item;
    use common::osd::*;
    let (fc, _) = boot_osd(|_| {});
    fc.write("mixerRuntime", 8u8); // motorCount
    let d = c_drawn(&fc, item::ESC_TMP, false, 0, 1, 1).expect("ESC_TMP");
    assert_eq!(d.text.iter().position(|c| *c == 0), Some(34));
}

/// F-077: Ein Alarm nach 72 Minuten schlägt in C schon nach 26 Sekunden an.
#[test]
fn osd_timer_alarm_wraps() {
    use bf_io::osd::{item, severity};
    use common::osd::*;
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut attr = |minutes: u16, seconds: u64| {
        set_osd(&fc, &mut cfg, |c| c.timers = [minutes << 8, 1]);
        fc.set_time(seconds * 1_000_000);
        c_element(&fc, item::ITEM_TIMER_1, false, 0, 1, 1).map(|e| e.attr)
    };
    assert_eq!(attr(71, 4259), Some(severity::NORMAL));
    assert_eq!(attr(71, 4260), Some(severity::CRITICAL));
    assert_eq!(attr(72, 25), Some(severity::NORMAL));
    assert_eq!(attr(72, 26), Some(severity::CRITICAL));
}

/// F-078: Ab 32768 m folgt die grösste Entfernung in C der aktuellen und sinkt wieder.
#[test]
fn osd_max_distance_shrinks() {
    use common::osd::*;
    let (fc, _) = boot_osd(|_| {});
    let mut d = common::random_data(&mut Rng::new(1));
    d.state_flags = 7;
    d.features &= !(1 << 27); // ESC_SENSOR zeigt erst nach osdUpdate auf gültige Daten
    let mut max = |distance: u16| {
        d.gps.distance_to_home = distance;
        common::apply(&fc, &d);
        fc.call("osd.c:osdUpdateStats");
        // SAFETY: Feld nach max_altitude, siehe osd.h.
        unsafe { fc.addr("osd.c:stats").cast::<i16>().add(10).read() }
    };
    assert_eq!((max(30_000), max(20_000)), (30_000, 30_000));
    assert_eq!(
        (max(40_000), max(35_000)),
        (40_000u16 as i16, 35_000u16 as i16)
    );
}

/// Statistik: jede Zeile lässt sich in C zeichnen; F-080 (Datum), F-081 (Strom), F-083 (Gas im 3D-Betrieb).
#[test]
fn osd_statistics() {
    use bf_io::osd::stat;
    use common::osd::*;
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(3);
    let line = |s: u8| {
        fc.call("bf_screen_clear");
        // SAFETY: `static bool osdDisplayStat(int, uint8_t)`
        let shown = unsafe {
            fc.func::<extern "C" fn(i32, u8) -> bool>("osd.c:osdDisplayStat")(s.into(), 5)
        };
        let row: Vec<u8> = c_cells(&fc)[5 * 53..6 * 53].iter().map(|c| c.0).collect();
        (shown, String::from_utf8_lossy(&row).trim().to_string())
    };
    let mut seen = [0; stat::COUNT];
    for round in 0..200 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        random_scene(&fc, &mut rng);
        let t = random_totals(&fc, &mut rng);
        fc.call("osd.c:osdUpdateStats");
        for s in stat::ORDER {
            if s != stat::BLACKBOX {
                seen[usize::from(s)] += u32::from(line(s).0);
            }
        }
        if t.max_fft > 0 && t.notch_active != 0 {
            assert!(line(stat::MAX_FFT).1.contains(&format!("{}HZ", t.max_fft)));
        }
    }
    // Rundenzeiten, Speicher und Nummer des Flugschreibers fehlen im C-Vergleichsbau
    let missing: Vec<usize> = (0..stat::COUNT).filter(|s| seen[*s] == 0).collect();
    assert_eq!(missing, [12, 13, 26, 27], "{seen:?}");

    // F-080: Die Darstellung des zuletzt gezeichneten Elements bestimmt das Datum
    fc.write("time.c:started", 1_800_000_000_000i64);
    let date = |kind: i32| {
        // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`
        unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(kind) };
        line(stat::RTC_DATE_TIME).1.len()
    };
    assert_eq!((date(0), date(1), date(2)), (19, 11, 8));

    // F-081: Über 327,67 A läuft der Höchstwert über und bleibt stehen
    fc.call("osd.c:osdResetStats");
    let mut d = common::random_data(&mut Rng::new(1));
    d.features &= !(1 << 27);
    d.battery.amperage_configured = 1;
    for ampere in [100, 400] {
        d.battery.amperage = ampere * 100;
        common::apply(&fc, &d);
        fc.call("osd.c:osdUpdateStats");
    }
    assert!(line(stat::MAX_CURRENT).1.contains("100.00"));

    // F-083: Negatives Gas im 3D-Betrieb
    fc.write("counter", 100u32);
    fc.write("totalTrottleNumber", (-5000i32) as u32);
    // SAFETY: `int8_t RcStatsGetAverageThrottle(void)`
    let average = unsafe { fc.func::<extern "C" fn() -> i8>("RcStatsGetAverageThrottle")() };
    assert_ne!(average, -50);
}

/// F-082: Läuft die Uhr zwischen zwei Bildern über, bleibt der Wert des AUX-Kanals 71 Minuten stehen.
#[test]
fn osd_aux_value_freezes() {
    use bf_io::osd::item;
    use common::osd::*;
    let (fc, mut cfg) = boot_osd(|_| {});
    set_elements(&fc, &mut cfg, |c| {
        c.item_pos[usize::from(item::AUX_VALUE)] = 0x0800
    });
    set_osd(&fc, &mut cfg, |c| (c.aux_channel, c.aux_scale) = (1, 200));
    let mut d = common::random_data(&mut Rng::new(1));
    d.features &= !(1 << 27);
    let mut at = |us: u32, aux: f32| {
        d.rc_data[4] = aux;
        common::apply(&fc, &d);
        // SAFETY: `bool osdProcessStats1(timeUs_t)`
        unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(us) };
        fc.read::<u16>("osdAuxValue")
    };
    assert_eq!(at(1_000_000, -1.0), 0);
    assert_eq!(at(2_500_000, 1.0), 200);
    assert_eq!(at(u32::MAX - 1_010_000, 0.0), 100);
    assert_eq!(at(50_000, 1.0), 100);
    assert_eq!(at(4_000_000_000, -1.0), 100);
}

/// F-084: Ohne Motoren steht im I-Rahmen ein Wert, den die Kopfzeilen nicht nennen.
#[test]
fn blackbox_without_motors() {
    for (motors, values) in [(4.0, 4), (0.0, 1)] {
        let (fc, _) = common::blackbox::boot(|_| {});
        fc.set_field("mixerRuntime.motorCount", motors);
        fc.call("blackbox.c:blackboxStart");
        let c: u64 = fc.read("blackbox.c:blackboxConditionCache");
        assert_eq!(c >> 1 & 0xFF != 0, motors > 0.0);
        // nur ALWAYS und die Motoren, damit der Rahmen kurz bleibt
        fc.write("blackbox.c:blackboxConditionCache", c & 0x1FF);
        fc.set_field("mixerRuntime.motorOutputLow", 0.0);
        fc.serial_tx(PORT);
        fc.call("blackbox.c:writeIntraframe");
        let frame = fc.serial_tx(PORT);
        // Kennung, Schleife, Zeit
        assert_eq!(frame.len() - 3, values);
    }
}

/// F-086: Bei Zeitzonen zwischen -1 und -59 Minuten fehlt das Minuszeichen.
#[test]
fn time_zone_sign() {
    let (fc, _) = boot_telemetry(1, |c| {
        c.get_mut::<bf_config::gen_pg::TimeConfig>()
            .tz_offsetMinutes = -30
    });
    // 2026-12-30 12:00:00.000 als `dateTime_t`: Jahr, vier Bytes, Sekunden, Füllbyte, Millisekunden
    let mut dt = [0xEA, 0x07, 12, 30, 12, 0, 0, 0, 0, 0u8];
    let mut buf = [0u8; 30];
    // SAFETY: `bool dateTimeFormatLocal(char *, dateTime_t *)`
    unsafe {
        fc.func::<extern "C" fn(*mut u8, *mut u8) -> bool>("dateTimeFormatLocal")(
            buf.as_mut_ptr(),
            dt.as_mut_ptr(),
        )
    };
    assert_eq!(&buf[..29], b"2026-12-30T11:30:00.000+00:30");
}

/// F-087: Läuft die Uhr über, während ein Regler nicht antwortet, fragt C 71 Minuten lang niemanden mehr ab.
#[test]
fn esc_sensor_hangs_when_the_clock_wraps() {
    let (fc, _) = boot_telemetry(1, |c| {
        c.get_mut::<bf_config::gen_pg::EscSensorConfig>()
            .esc_sensor_uart = 52
    });
    // SAFETY: `bool escSensorInit(void)`
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("escSensorInit")() });
    fc.call("motorEnable");
    let state = || fc.read::<u32>("esc_sensor.c:escSensorTriggerState");
    at(&fc, "escSensorProcess", 6_000_000);
    at(&fc, "escSensorProcess", 6_010_000);
    assert_eq!(state(), 2);
    // Ohne Überlauf endet das Warten nach 100 ms
    at(&fc, "escSensorProcess", 6_120_000);
    assert_eq!(state(), 1);
    at(&fc, "escSensorProcess", u32::MAX - 20_000);
    assert_eq!(state(), 2);
    for us in [100_000, 200_000, 60_000_000, 4_200_000_000] {
        at(&fc, "escSensorProcess", us);
        assert_eq!(state(), 2, "{us}");
    }
}

/// Kamera an UART2: gibt Bibliothek und die Zeit nach dem Start (us) zurück.
fn boot_camera() -> Fc {
    let (fc, _) = boot_telemetry(1, |cfg| {
        cfg.get_mut::<bf_config::gen_pg::RcdeviceConfig>()
            .rcdevice_uart = 52;
    });
    fc
}

/// Zeit weiterstellen und empfangen; gibt zurück, was die Kamera zu lesen bekommt.
fn camera(fc: &Fc, ms: u32, rx: &[u8]) -> Vec<u8> {
    fc.serial_rx(1, rx);
    at(fc, "rcdeviceReceive", ms * 1000);
    fc.serial_tx(1)
}

/// `recvRespLen` der wartenden Anfrage
fn received(fc: &Fc) -> u8 {
    fc.read::<[u8; 11]>("waitingResponseQueue")[10]
}

/// C-Fehler F-088: Ältere Kameras (RunCam Split bis 1.1.0) werden nie erkannt.
#[test]
fn old_cameras_are_never_ready() {
    let fc = boot_camera();
    let mut sent = Vec::new();
    for n in 0..100 {
        sent.extend(camera(&fc, 1000 + n * 200, &[]));
    }
    let old: Vec<_> = sent
        .windows(5)
        .filter(|w| w[0] == 0x55 && w[1] == 1)
        .collect();
    assert_eq!(
        old.len(),
        1,
        "einmal gefragt, ohne Wiederholung: {sent:02x?}"
    );
    // Die Antwort der alten Kamera ist gleich aufgebaut wie die Frage
    let answer = old[0].to_vec();
    camera(&fc, 21_100, &answer);
    let ready = std::mem::offset_of!(CDevice, ready);
    assert_eq!(fc.read::<[u8; 88]>("rcdevice_cam.c:runcamDevice")[ready], 0);
}

/// C: `runcamDevice_t` (src/main/io/rcdevice.h)
#[repr(C)]
struct CDevice {
    port: *const u8,
    buffer: [u8; 64],
    version: u32,
    features: u16,
    ready: bool,
}

/// C-Fehler F-089: Nach einer falschen Prüfsumme schreibt C jedes weitere Byte hinter den Puffer von 64 Byte.
#[test]
fn camera_answer_overruns_the_buffer() {
    let fc = boot_camera();
    camera(&fc, 1000, &[]);
    camera(&fc, 1010, &[0xCC, 0, 0, 0, 0]);
    assert_eq!(received(&fc), 5, "falsche Prüfsumme");
    camera(&fc, 1020, &[0; 65]);
    assert_eq!(received(&fc), 70);
}

/// C-Fehler F-090: Nach einem unbekannten Befehl beantwortet C keine Lageanfrage mehr.
#[test]
fn camera_requests_stop_after_an_unknown_command() {
    let fc = boot_camera();
    // Die Suche nach der Kamera abwarten, sonst liest C die Anfragen als Antwort
    for n in 0..100 {
        camera(&fc, 1000 + n * 200, &[]);
    }
    let crc = [0xCC, 0x50]
        .iter()
        .fold(0u8, |c, b| bf_common::crc::crc8_dvb_s2_update(c, &[*b]));
    let request = [0xCC, 0x50, crc];
    let asked = |ms, rx: &[u8]| {
        camera(&fc, ms, rx);
        let done = unsafe { fc.func::<extern "C" fn() -> *const u8>("rcdeviceGetRequest")() };
        !done.is_null()
    };
    assert!(asked(30_000, &request));
    assert!(asked(30_300, &request));
    assert!(!asked(30_600, &[0xCC, 0x10, 0x00]));
    for n in 0..50 {
        assert!(!asked(31_000 + n * 300, &request), "{n}");
    }
}

/// Startet C mit einem Abstandssensor an [`common::UART`] und liefert die beim Start gesendeten Bytes.
/// `hardware`: `rangefinderType_e`.
fn boot_lidar(hardware: u8) -> (Fc, Vec<u8>) {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let range = cfg.get_mut::<bf_config::gen_pg::RangefinderConfig>();
    range.rangefinder_hardware = hardware;
    range.rangefinder_uart = common::UART;
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht geöffnet"
    );
    let sent = fc.serial_tx(PORT);
    (fc, sent)
}

/// Ein Durchlauf in C: Bytes ankommen lassen, auswerten, Messwert abholen. `file`: C-Datei, `prefix`: Namensanfang.
fn lidar_step(fc: &Fc, now_ms: u64, rx: &[u8], update: &str, read: &str) -> (i32, Vec<u8>) {
    fc.set_time(now_ms * 1000);
    if !rx.is_empty() {
        assert!(fc.serial_rx(PORT, rx));
    }
    // SAFETY: Beide Funktionen nehmen einen Zeiger, den sie nicht benutzen (UNUSED(dev)).
    let value = unsafe {
        fc.func::<extern "C" fn(*mut std::ffi::c_void)>(update)(std::ptr::null_mut());
        fc.func::<extern "C" fn(*mut std::ffi::c_void) -> i32>(read)(std::ptr::null_mut())
    };
    (value, fc.serial_tx(PORT))
}

#[test]
fn lidar_tf_answers() {
    let (update, read) = (
        "rangefinder_lidartf.c:lidarTFUpdate",
        "rangefinder_lidartf.c:lidarTFGetDistance",
    );
    let (fc, sent) = boot_lidar(2);
    assert_eq!(sent, [0x42, 0x57, 2, 0, 0, 0, 1, 6]);
    let mut frame = vec![0x59, 0x59, 100, 0, 50, 0, 7, 0];
    frame.push(frame.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
    let start = fc.time() / 1000;
    assert_eq!(lidar_step(&fc, start + 1, &frame, update, read).0, 87);
    // Der letzte Wert bleibt auch ohne neue Rahmen stehen.
    let (value, sent) = lidar_step(&fc, start + 1000, &[], update, read);
    assert_eq!((value, sent.len()), (87, 8));
}

#[test]
fn lidar_nooploop_answers() {
    let (update, read) = (
        "rangefinder_nooploop.c:nooploopUpdate",
        "rangefinder_nooploop.c:nooploopGetDistance",
    );
    let (fc, sent) = boot_lidar(9);
    assert!(sent.is_empty());
    let mut frame = vec![0x57, 0, 0, 0, 0, 0, 0, 0, 0xE8, 3, 0, 0, 0, 0, 0];
    frame.push(frame.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
    let start = fc.time() / 1000;
    assert_eq!(lidar_step(&fc, start + 1, &frame, update, read).0, 100);
    assert_eq!(lidar_step(&fc, start + 2, &[], update, read).0, -3);
    assert_eq!(lidar_step(&fc, start + 1000, &[], update, read).0, -2);
}
