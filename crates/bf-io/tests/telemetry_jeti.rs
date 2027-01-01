// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::RxConfig;
use bf_config::validate_rx::FEATURE_GPS;
use bf_io::data::{sensors, FlightData};
use bf_io::telemetry::jeti::JetiTelemetry;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, assert_bytes, random_data};

/// Startet C mit den Sensoren aus `d` und initialisiert die Telemetrie. Wie `jeti()` in `c_side.rs`.
fn init_rx_telemetry(fc: &Fc, d: &FlightData, init: &str) {
    apply(fc, d);
    fc.call(init);
}

/// Ruft in C die Antwort auf eine Anfrage des Jeti-Empfängers auf: gesendeter Rahmen und nächster Messwert.
fn jeti_answer(fc: &Fc, packet: u8, item: u8) -> (Vec<u8>, u8) {
    // SAFETY: `static uint8_t sendJetiExBusTelemetry(uint8_t packetID, uint8_t item)`
    let next =
        unsafe { fc.func::<extern "C" fn(u8, u8) -> u8>("sendJetiExBusTelemetry")(packet, item) };
    (fc.serial_tx(0), next)
}

/// Zufällige Debug-Werte. C: `debug[8]` in `build/debug.c`.
fn random_debug(rng: &mut Rng) -> [i16; 8] {
    core::array::from_fn(|_| rng.next_u32() as i16)
}

/// 200 Flugzustände, je mit neu gestartetem C (sonst stimmen die statischen Variablen
/// nicht) und 600 Anfragen. Gesendete Rahmen müssen gleich sein.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    for state in 0..200u32 {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 8;
        let fc = Fc::full();
        fc.boot(&cfg);

        // Der erste Flugzustand legt die eingeschalteten Sensoren fest. GPS ist
        // eingeschaltet (damit ist immer mindestens ein Messwert aktiv), der
        // Empfänger meldet es aber zunächst nicht.
        let mut d = random_data(&mut rng);
        d.features |= FEATURE_GPS;
        let base_sensors = d.sensors & !sensors::GPS;
        d.sensors = base_sensors;
        let debug_on = state % 2 == 0;
        let mut debug = [0i16; 8];
        if debug_on {
            fc.write("debugMode", 1u8);
            debug = random_debug(&mut rng);
            fc.write("debug", debug);
        }
        init_rx_telemetry(&fc, &d, "initJetiExBusTelemetry");
        fc.serial_tx(0);
        let mut rust = JetiTelemetry::new(&d, debug_on);

        let mut item = 0u8;
        for n in 0..600u32 {
            if n > 0 && n % 20 == 0 {
                // Neuer Flugzustand; die Einschaltung der Sensoren bleibt.
                let mut next = random_data(&mut rng);
                next.sensors = base_sensors;
                next.features = d.features;
                next.battery.voltage_configured = d.battery.voltage_configured;
                next.battery.amperage_configured = d.battery.amperage_configured;
                next.esc.enabled = d.esc.enabled;
                next.esc.motor_poles = d.esc.motor_poles;
                next.motor_count = d.motor_count;
                d = next;
                // Ab der Hälfte der Anfragen ist der GPS-Empfänger erkannt.
                if n >= 300 {
                    d.sensors |= sensors::GPS;
                }
                apply(&fc, &d);
                if debug_on {
                    debug = random_debug(&mut rng);
                    fc.write("debug", debug);
                }
            }
            let (c_frame, next) = jeti_answer(&fc, n as u8, item);
            item = next;
            let frame = rust.answer(n as u8, &d, &debug);
            assert_bytes(
                frame.as_slice(),
                &c_frame,
                &format!("Zustand {state}, Anfrage {n}"),
            );
        }
    }
}

/// Sondierung: C und Rust müssen Rahmen für Rahmen gleich sein.
fn drive_compare(fc: &Fc, d: &FlightData, debug: &[i16; 8], count: u32) {
    init_rx_telemetry(fc, d, "initJetiExBusTelemetry");
    fc.serial_tx(0);
    let mut rust = JetiTelemetry::new(d, false);
    let mut item = 0u8;
    for n in 0..count {
        let (c_frame, next) = jeti_answer(fc, n as u8, item);
        item = next;
        let frame = rust.answer(n as u8, d, debug);
        assert_bytes(frame.as_slice(), &c_frame, &format!("Anfrage {n}"));
    }
}

#[test]
fn gps_int_min_and_negative_direction() {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 8;
    let fc = Fc::full();
    fc.boot(&cfg);
    let mut d = FlightData {
        motor_count: 4,
        features: FEATURE_GPS,
        ..Default::default()
    };
    d.gps.lat = i32::MIN;
    d.gps.lon = i32::MIN;
    d.gps.direction_to_home = -3599;
    drive_compare(&fc, &d, &[0i16; 8], 400);
}

#[test]
fn power_overflow_wraps_like_c() {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 8;
    let fc = Fc::full();
    fc.boot(&cfg);
    let mut d = FlightData {
        motor_count: 4,
        ..Default::default()
    };
    d.battery.voltage_configured = 1;
    d.battery.amperage_configured = 1;
    d.battery.voltage = 4000;
    d.battery.amperage = 1_000_000;
    drive_compare(&fc, &d, &[0i16; 8], 400);
}

/// F-075 nur in Rust: Ohne Messwerte folgen auf die Bezeichnungen weitere
/// Bezeichnungen; alle Rahmen sind Bezeichnungen und höchstens 34 Bytes lang.
#[test]
fn without_sensors_only_descriptions() {
    let mut rng = Rng::new(2);
    let mut d = random_data(&mut rng);
    d.sensors = 0;
    d.features = 0;
    d.battery.voltage_configured = 0;
    d.battery.amperage_configured = 0;
    d.esc.enabled = 0;
    let mut rust = JetiTelemetry::new(&d, false);
    let debug = [0i16; 8];
    for n in 0..1000u32 {
        let frame = rust.answer(n as u8, &d, &debug);
        let bytes = frame.as_slice();
        assert!(bytes.len() <= 34, "{bytes:02x?}");
        assert_eq!(
            (bytes[0], bytes[1], bytes[4]),
            (0x3B, 1, 0x3A),
            "{bytes:02x?}"
        );
        assert_eq!(usize::from(bytes[2]), bytes.len(), "{bytes:02x?}");
        // Bezeichnungsrahmen: Art/Länge ohne das Datenbit 0x40
        assert_eq!(bytes[7] & 0xC0, 0, "{bytes:02x?}");
    }
}
