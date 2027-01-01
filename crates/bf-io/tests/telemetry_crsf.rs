// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{
    FailsafeConfig, FeatureConfig, GpsConfig, GpsRescueConfig, SystemConfig, TelemetryConfig,
};
use bf_config::pg::Config;
use bf_config::validate_rx::FEATURE_GPS;
use bf_io::data::{arming_flag, flight_mode, mode_box, state_flag, FlightData};
use bf_io::telemetry::crsf;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, assert_bytes, c_crsf_frame, random_data};

/// Startet C mit der Testkonfiguration, `change` ändert sie vorher.
fn boot(change: impl Fn(&mut Config)) -> (Fc, Config) {
    let mut cfg = test_config();
    change(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    (fc, cfg)
}

/// Ruhiger Flugzustand für die einzelnen Fälle, abgeleitet aus [`random_data`].
fn data() -> FlightData {
    let mut d = random_data(&mut Rng::new(7));
    (d.sensors, d.state_flags, d.throttle_low, d.rc_data[3]) = (0x3F, 7, 0, 0.0);
    (d.battery.voltage_configured, d.battery.amperage_configured) = (1, 1);
    (d.boxes, d.gps.num_sat) = (0, 12);
    d
}

/// Wie [`apply`], gleicht zusätzlich `pos_hold_failure` mit C ab: `apply` überträgt das Feld
/// nicht nach C (dort entsteht es aus eigenem Zustand), der Test stellt gleiche Ausgangslage her.
fn apply_all(fc: &Fc, d: &mut FlightData) {
    apply(fc, d);
    // SAFETY: Signatur aus shim/data.c.
    d.pos_hold_failure =
        u8::from(unsafe { fc.func::<extern "C" fn() -> bool>("bf_pos_hold_failure")() });
}

/// `rescue_min_sats` für [`crsf::flight_mode`]: C entscheidet mit `gpsRescueIsConfigured`,
/// ob GPS-Rettung eingerichtet ist; der Wert kommt aus der Konfiguration.
fn rescue_min_sats(fc: &Fc, cfg: &Config) -> Option<u8> {
    // SAFETY: Signatur aus flight/gps_rescue_multirotor.c.
    if unsafe { fc.func::<extern "C" fn() -> bool>("gpsRescueIsConfigured")() } {
        Some(cfg.get::<GpsRescueConfig>().minSats)
    } else {
        None
    }
}

/// Boardkennung wie `SystemConfig::boardIdentifier`, ohne Nullen (C: `%s` endet am ersten).
fn board_id(cfg: &Config) -> Vec<u8> {
    let id = cfg.get::<SystemConfig>().boardIdentifier;
    let end = id.iter().position(|&b| b == 0).unwrap_or(id.len());
    id[..end].to_vec()
}

/// Vergleicht den Flugmodus-Rahmen mit C und liefert den C-Rahmen für Inhaltsprüfungen.
fn check_flight_mode(fc: &Fc, d: &mut FlightData, rescue: Option<u8>, what: &str) -> Vec<u8> {
    apply_all(fc, d);
    let c = c_crsf_frame(fc, "crsfFrameFlightMode");
    assert_bytes(crsf::flight_mode(d, rescue).as_slice(), &c, what);
    c
}

#[test]
fn frames_match_c() {
    let (fc, cfg) = boot(|_| {});
    assert_eq!(cfg.get::<TelemetryConfig>().report_cell_voltage, 0);
    let rescue = rescue_min_sats(&fc, &cfg);
    let board = board_id(&cfg);
    let telemetry = cfg.get::<TelemetryConfig>();
    let mut rng = Rng::new(1);
    for n in 0..5000 {
        let mut d = random_data(&mut rng);
        apply_all(&fc, &mut d);
        let what = format!("Aufruf {n}, {d:?}");
        assert_bytes(
            crsf::gps(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGps"),
            &what,
        );
        assert_bytes(
            crsf::gps_time(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGpsTime"),
            &what,
        );
        assert_bytes(
            crsf::gps_extended(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGpsExtended"),
            &what,
        );
        assert_bytes(
            crsf::vario(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameVarioSensor"),
            &what,
        );
        assert_bytes(
            crsf::baro(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameBaro"),
            &what,
        );
        assert_bytes(
            crsf::mag(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameMag"),
            &what,
        );
        assert_bytes(
            crsf::battery(&d, telemetry).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameBatterySensor"),
            &what,
        );
        assert_bytes(
            crsf::altitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAltitude"),
            &what,
        );
        assert_bytes(
            crsf::heartbeat().as_slice(),
            &c_crsf_frame(&fc, "crsfFrameHeartbeat"),
            &what,
        );
        assert_bytes(
            crsf::attitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAttitude"),
            &what,
        );
        assert_bytes(
            crsf::flight_mode(&d, rescue).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameFlightMode"),
            &what,
        );
        assert_bytes(
            crsf::device_info(&board).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameDeviceInfo"),
            &what,
        );
    }
}

#[test]
fn battery_report_cell_voltage() {
    // report_cell_voltage = 1: durchschnittliche Zellspannung statt Legacy-Gesamtspannung
    let (fc, cfg) = boot(|cfg| {
        cfg.get_mut::<TelemetryConfig>().report_cell_voltage = 1;
    });
    let telemetry = cfg.get::<TelemetryConfig>();
    assert_eq!(telemetry.report_cell_voltage, 1);
    let mut rng = Rng::new(2);
    for n in 0..5000 {
        let mut d = random_data(&mut rng);
        apply_all(&fc, &mut d);
        assert_bytes(
            crsf::battery(&d, telemetry).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameBatterySensor"),
            &format!("Aufruf {n}, {d:?}"),
        );
    }
}

#[test]
fn altitude_vario_sweep() {
    let (fc, _) = boot(|_| {});
    let mut d = data();
    // Grenzefälle der Höhenpackung: unter dem Offset, Offset selbst, Umschlag auf Meter,
    // OpenTX-Grenze 0xFFFE; die zufälligen Daten erreichen den Meter-Zweig nicht.
    for baro_altitude in [
        -100_000_000.0,
        -100_015.0,
        -100_005.0,
        -99_995.0,
        0.0,
        227_670.0,
        227_680.0,
        52_428_550.0,
        100_000_000.0,
    ] {
        d.baro_altitude = baro_altitude;
        d.vario = 0;
        apply(&fc, &d);
        assert_bytes(
            crsf::altitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAltitude"),
            &format!("Höhe {baro_altitude}"),
        );
    }
    // Steigrate: alle 65536 Werte von vario
    d.baro_altitude = 1234.5;
    for raw in 0..=u16::MAX {
        d.vario = raw as i16;
        apply(&fc, &d);
        assert_bytes(
            crsf::altitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAltitude"),
            &format!("vario {raw}"),
        );
    }
}

#[test]
fn flight_mode_modes() {
    let (fc, cfg) = boot(|_| {});
    let rescue = rescue_min_sats(&fc, &cfg);
    assert_eq!(
        rescue, None,
        "im Standard-Boot ist GPS-Rettung nicht eingerichtet"
    );
    let mut base = data();
    (
        base.arming_flags,
        base.arming_disable_flags,
        base.state_flags,
    ) = (0, 0, 0);
    (base.boxes, base.airmode, base.flight_mode_flags) = (0, 0, 0);
    // jede Betriebsart einzeln, scharf und nicht scharf
    for (flag, mode) in [
        (flight_mode::FAILSAFE, &b"!FS!"[..]),
        (flight_mode::GPS_RESCUE, &b"RTH"[..]),
        (flight_mode::PASSTHRU, &b"PASS"[..]),
        (flight_mode::POS_HOLD, &b"PHFL"[..]),
        (flight_mode::ALT_HOLD, &b"ALTH"[..]),
        (flight_mode::ANGLE, &b"ANGL"[..]),
        (flight_mode::HORIZON, &b"HOR"[..]),
        (flight_mode::CHIRP, &b"CHIR"[..]),
        // diese Modi unterscheidet der Rahmen nicht, es bleibt bei ACRO
        (flight_mode::MAG, &b"ACRO"[..]),
        (flight_mode::HEADFREE, &b"ACRO"[..]),
        (flight_mode::AUTOPILOT, &b"ACRO"[..]),
        (flight_mode::LAUNCH, &b"ACRO"[..]),
    ] {
        for armed in [false, true] {
            let mut d = base;
            d.flight_mode_flags = flag;
            d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            let frame = check_flight_mode(
                &fc,
                &mut d,
                rescue,
                &format!("Modus {flag:#x}, scharf={armed}"),
            );
            // Nutzdaten zwischen Art und Prüfsumme: Modus, Zeichenvorrat, Null
            let payload = &frame[3..frame.len() - 1];
            assert_eq!(&payload[..mode.len()], mode, "Modus {flag:#x}");
            // das Zeichen steht nur, wenn nicht scharf und nicht Failsafe-Modus
            let tail: &[u8] = if armed || flag == flight_mode::FAILSAFE {
                b"\0"
            } else {
                b"*\0"
            };
            assert_eq!(&payload[mode.len()..], tail, "Zeichen bei {flag:#x}");
        }
    }
    // Schalter Failsafe (Bit 8) und GPS-Rettung (Bit 10), scharf und nicht scharf
    for (bit, mode) in [
        (mode_box::FAILSAFE, &b"!FS!"[..]),
        (mode_box::GPS_RESCUE, &b"RTH"[..]),
    ] {
        for armed in [false, true] {
            let mut d = base;
            d.boxes = 1u64 << bit;
            d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            let frame =
                check_flight_mode(&fc, &mut d, rescue, &format!("Box {bit}, scharf={armed}"));
            assert_eq!(&frame[3..3 + mode.len()], mode, "Box {bit}");
        }
    }
    // Airmode und Standard-Betriebsart
    for (airmode, mode) in [(0u8, &b"ACRO"[..]), (1, &b"AIR"[..])] {
        for armed in [false, true] {
            let mut d = base;
            d.airmode = airmode;
            d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
            let frame = check_flight_mode(
                &fc,
                &mut d,
                rescue,
                &format!("Airmode {airmode}, scharf={armed}"),
            );
            assert_eq!(&frame[3..3 + mode.len()], mode, "Airmode {airmode}");
        }
    }
}

#[test]
fn flight_mode_gps_rescue_configured() {
    // Start mit FailsafeConfig::failsafe_procedure = 2 (FAILSAFE_PROCEDURE_GPS_RESCUE).
    // FEATURE_GPS muss in der Startkonfiguration eingerichtet sein, sonst setzt C die
    // Prozedur beim Laden zurück (config.c:407, validateAndFixConfig). Dafür braucht C
    // auch einen GPS-UART: ohne Port deaktiviert es FEATURE_GPS vorher (config.c:275).
    // UART2 (Kennung 52) ist frei, UART1 ist der Empfänger.
    let (fc, cfg) = boot(|cfg| {
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = 2;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
        cfg.get_mut::<GpsConfig>().gps_uart = 52;
    });
    let rescue = rescue_min_sats(&fc, &cfg);
    assert_eq!(rescue, Some(cfg.get::<GpsRescueConfig>().minSats));
    let min_sats = rescue.unwrap_or(0);
    let mut base = data();
    (
        base.arming_flags,
        base.arming_disable_flags,
        base.state_flags,
    ) = (0, 0, 0);
    (base.boxes, base.airmode, base.flight_mode_flags) = (0, 0, 0);
    base.features |= FEATURE_GPS;
    // zu wenig Satelliten ohne Fix: GPS-Rettung gesperrt ('?')
    let mut d = base;
    d.gps.num_sat = min_sats.saturating_sub(1);
    let frame = check_flight_mode(&fc, &mut d, rescue, "wenig Satelliten");
    assert_eq!(&frame[3..frame.len() - 1], b"ACRO?\0");
    // genug Satelliten oder Fix vorhanden: bereit ('*')
    for (num_sat, state_flags) in [(min_sats, 0u8), (0, state_flag::GPS_FIX)] {
        let mut d = base;
        (d.gps.num_sat, d.state_flags) = (num_sat, state_flags);
        let frame = check_flight_mode(
            &fc,
            &mut d,
            rescue,
            &format!("Sat {num_sat}, State {state_flags}"),
        );
        assert_eq!(&frame[3..frame.len() - 1], b"ACRO*\0");
    }
    // Scharfschalten gesperrt hat Vorrang ('!')
    let mut d = base;
    (d.gps.num_sat, d.arming_disable_flags) = (0, 1);
    let frame = check_flight_mode(&fc, &mut d, rescue, "Scharfschalten gesperrt");
    assert_eq!(&frame[3..frame.len() - 1], b"ACRO!\0");
    // zufällige Flugzustände mit eingerichteter GPS-Rettung
    let mut rng = Rng::new(5);
    for n in 0..5000 {
        let mut d = random_data(&mut rng);
        apply_all(&fc, &mut d);
        assert_bytes(
            crsf::flight_mode(&d, rescue).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameFlightMode"),
            &format!("Aufruf {n}, {d:?}"),
        );
    }
}

#[test]
fn probe_rescue_boot() {
    let (fc, cfg) = boot(|cfg| {
        cfg.get_mut::<FailsafeConfig>().failsafe_procedure = 2;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_GPS;
        cfg.get_mut::<GpsConfig>().gps_uart = 52;
    });
    println!(
        "cfg procedure = {}",
        cfg.get::<FailsafeConfig>().failsafe_procedure
    );
    println!(
        "cfg features = {:#x}",
        cfg.get::<FeatureConfig>().enabledFeatures
    );
    println!("C failsafe pg = {:02x?}", fc.pg(1));
    println!("C feature pg = {:02x?}", fc.pg(19));
    println!("C mixer pg = {:02x?}", fc.pg(20));
    // SAFETY: Signatur aus flight/gps_rescue_multirotor.c.
    println!("gpsRescueIsConfigured = {}", unsafe {
        fc.func::<extern "C" fn() -> bool>("gpsRescueIsConfigured")()
    });
}

#[test]
fn probe_features() {
    let fc = Fc::full();
    fc.boot(&test_config());
    println!(
        "featuresSupportedByBuild = {:#x}",
        fc.read::<u32>("featuresSupportedByBuild")
    );
    println!("FEATURE_GPS = {:#x}", 1u32 << 7);
}

#[test]
fn mag_boundaries() {
    let (fc, _) = boot(|_| {});
    let mut d = data();
    // Innerhalb des int16-Bereichs von magADC * 3 stimmen beide Seiten, auch mit Nachkommastellen;
    // die Zufallsdaten erzeugen nur ganze Zahlen bis betragsmässig 8000
    for x in [0.5f32, -0.5, 1000.5, -1000.5, 10922.0, -10922.0] {
        d.mag_adc = [x, -x, x / 2.0];
        apply(&fc, &d);
        assert_bytes(
            crsf::mag(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameMag"),
            &format!("mag {x}"),
        );
    }
    // Ausserhalb des Bereichs ist der Cast (int16_t)(magADC * 3.0f) in C undefiniert
    // (crsf.c:437): x86-gcc wrappt, Rust sättigt wie für float→int-Casts festgelegt.
    // Siehe spec/evidence/review/T-1275.md; hier ist das Rust-Verhalten festgenagelt.
    for (x, expected) in [
        (10922.9f32, [0x7F, 0xFF]),
        (10923.0, [0x7F, 0xFF]),
        (11000.0, [0x7F, 0xFF]),
        (20000.0, [0x7F, 0xFF]),
        (32767.0, [0x7F, 0xFF]),
        (-10922.9, [0x80, 0x00]),
        (-10923.0, [0x80, 0x00]),
        (-20000.0, [0x80, 0x00]),
        (-32768.0, [0x80, 0x00]),
    ] {
        d.mag_adc = [x, x, x];
        let frame = crsf::mag(&d);
        let payload = &frame.as_slice()[3..frame.as_slice().len() - 1];
        assert_eq!(
            payload,
            &[
                expected[0],
                expected[1],
                expected[0],
                expected[1],
                expected[0],
                expected[1]
            ],
            "mag {x}"
        );
    }
}

#[test]
fn altitude_extremes() {
    let (fc, _) = boot(|_| {});
    let mut d = data();
    d.vario = 100;
    // Ausserhalb des int32-Bereichs von (baro.altitude + 5) / 10 ist die Umwandlung in C
    // undefiniert (crsf.c:527); hier liefern beide Seiten zufällig dasselbe (0 bzw. 0xFFFE)
    for alt in [
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e30f32,
        -1e30,
        3e10,
        -3e10,
        2.1e10,
        21474836480.0,
        21474816000.0,
        1e9,
    ] {
        d.baro_altitude = alt;
        apply(&fc, &d);
        assert_bytes(
            crsf::altitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAltitude"),
            &format!("Höhe {alt}"),
        );
    }
    // NaN: die Umwandlung NaN→int32 ist in C undefiniert (x86: INT32_MIN, also 0x0000);
    // Rust bildet NaN auf 0 ab, daraus wird 10000 dm mit Offset = 0x2710.
    // Siehe spec/evidence/review/T-1275.md; hier ist das Rust-Verhalten festgenagelt.
    d.baro_altitude = f32::NAN;
    let frame = crsf::altitude(&d);
    assert_eq!(&frame.as_slice()[3..5], &[0x27, 0x10]);
}

#[test]
fn attitude_sweep() {
    let (fc, _) = boot(|_| {});
    let mut d = data();
    // Alle 65536 Winkel auf allen drei Achsen; die Zufallsdaten erreichen nur -1800..3599
    for raw in 0..=u16::MAX {
        let v = raw as i16;
        d.attitude = [v, v, v];
        apply(&fc, &d);
        assert_bytes(
            crsf::attitude(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameAttitude"),
            &format!("Winkel {raw}"),
        );
    }
}

#[test]
fn gps_boundaries() {
    let (fc, _) = boot(|_| {});
    let mut d = data();
    // Höhenbegrenzung 0..5000 m an beiden Rändern und darüber/darunter
    for alt_cm in [
        i32::MIN,
        -100_001,
        -100_000,
        -99_999,
        400_000,
        400_099,
        400_100,
        i32::MAX,
    ] {
        d.gps.alt_cm = alt_cm;
        apply(&fc, &d);
        assert_bytes(
            crsf::gps(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGps"),
            &format!("altCm {alt_cm}"),
        );
        assert_bytes(
            crsf::gps_extended(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGpsExtended"),
            &format!("altCm {alt_cm} ext"),
        );
    }
    // Geschwindigkeit und Kurs an den u16-Grenzen (Kurs * 10 läuft über)
    d.gps.alt_cm = 0;
    for (ground_speed, ground_course) in [(u16::MAX, u16::MAX), (0, 0)] {
        (d.gps.ground_speed, d.gps.ground_course) = (ground_speed, ground_course);
        apply(&fc, &d);
        assert_bytes(
            crsf::gps(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGps"),
            &format!("speed {ground_speed} course {ground_course}"),
        );
    }
    // velD == INT16_MIN: C klemmt auf INT16_MAX (crsf.c:367), die Zufallsdaten erreichen das nie
    for vel_d in [i16::MIN, i16::MIN + 1, i16::MAX] {
        d.gps.velocity = [i16::MIN, i16::MAX, vel_d];
        apply(&fc, &d);
        assert_bytes(
            crsf::gps_extended(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGpsExtended"),
            &format!("velD {vel_d}"),
        );
    }
    // Genauigkeiten und DOP an den u32/u16-Grenzen, Fix-Art an der Satellitengrenze (4)
    d.gps.velocity = [0, 0, 0];
    (d.gps.h_acc, d.gps.v_acc, d.gps.s_acc, d.gps.head_acc) =
        (u32::MAX, u32::MAX, u32::MAX, u32::MAX);
    (d.gps.hdop, d.gps.vdop) = (u16::MAX, u16::MAX);
    for (num_sat, fix) in [
        (3u8, false),
        (4, false),
        (3, true),
        (4, true),
        (5, true),
        (u8::MAX, true),
    ] {
        d.gps.num_sat = num_sat;
        d.state_flags = if fix { state_flag::GPS_FIX } else { 0 };
        apply(&fc, &d);
        assert_bytes(
            crsf::gps_extended(&d).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameGpsExtended"),
            &format!("sat {num_sat} fix {fix}"),
        );
    }
    // Datum und Uhrzeit an den Typengrenzen
    (d.gps.year, d.gps.millis) = (u16::MAX, u16::MAX);
    (d.gps.month, d.gps.day, d.gps.hour, d.gps.min, d.gps.sec) =
        (u8::MAX, u8::MAX, u8::MAX, u8::MAX, u8::MAX);
    apply(&fc, &d);
    assert_bytes(
        crsf::gps_time(&d).as_slice(),
        &c_crsf_frame(&fc, "crsfFrameGpsTime"),
        "Datum/Zeit Maximum",
    );
}

#[test]
fn battery_boundaries() {
    let (fc, cfg) = boot(|_| {});
    let telemetry = cfg.get::<TelemetryConfig>();
    let mut d = data();
    // Strom und Verbrauch mit Vorzeichen und an den int32-Grenzen;
    // die Zufallsdaten erzeugen nur nichtnegative mah_drawn
    for (amperage, mah_drawn) in [(i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (-1, -1), (0, 0)] {
        (d.battery.amperage, d.battery.mah_drawn) = (amperage, mah_drawn);
        apply(&fc, &d);
        assert_bytes(
            crsf::battery(&d, telemetry).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameBatterySensor"),
            &format!("A {amperage} mAh {mah_drawn}"),
        );
    }
    // Spannung an der u16-Grenze, keine Zellen, keine Kapazität
    for (voltage, cell_count, capacity) in [
        (u16::MAX, 8u8, 1000u16),
        (u16::MAX, 0, 1000),
        (3300, 3, 0),
        (0, 0, 0),
    ] {
        (d.battery.voltage, d.battery.cell_count, d.battery.capacity) =
            (voltage, cell_count, capacity);
        apply(&fc, &d);
        assert_bytes(
            crsf::battery(&d, telemetry).as_slice(),
            &c_crsf_frame(&fc, "crsfFrameBatterySensor"),
            &format!("V {voltage} Zellen {cell_count} Kap {capacity}"),
        );
    }
}
