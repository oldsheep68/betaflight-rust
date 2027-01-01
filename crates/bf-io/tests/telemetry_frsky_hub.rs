// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::TelemetryConfig;
use bf_io::data::{sensors, FlightData};
use bf_io::telemetry::frsky_hub::FrskyHub;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};
use std::collections::BTreeSet;

/// Kennungen, die C und Rust absichtlich verschieden senden: Beschleunigung (F-046)
/// und Spannung in 0,2-V-Auflösung (F-047).
const FIX_IDS: [u8; 5] = [0x24, 0x25, 0x26, 0x3A, 0x3B];

/// Ruft `handleFrSkyHubTelemetry(us)` mit gestellter Uhr.
fn at(fc: &Fc, us: u32) {
    fc.set_time(u64::from(us));
    // SAFETY: Signatur aus telemetry/frsky_hub.h.
    unsafe { fc.func::<extern "C" fn(u32)>("handleFrSkyHubTelemetry")(us) }
}

/// Zerlegt den Strom an `0x5E` in Rahmen (Kennung, entstopfte Datenbytes).
/// Der Abschluss `0x5E` ist kein Rahmen. Da nur die Datenbytes gestopft werden,
/// ist jedes `0x5E` im Strom eine Rahmengrenze.
fn frames(bytes: &[u8]) -> Vec<(u8, [u8; 2])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        assert_eq!(bytes[i], 0x5E, "Rahmenbeginn fehlt");
        i += 1;
        if i == bytes.len() || bytes[i] == 0x5E {
            continue; // Abschluss oder leerer Rahmen
        }
        let id = bytes[i];
        i += 1;
        let mut data = [0u8; 2];
        let mut n = 0;
        while i < bytes.len() && bytes[i] != 0x5E {
            let mut b = bytes[i];
            i += 1;
            if b == 0x5D {
                b = match bytes[i] {
                    0x3E => 0x5E,
                    0x3D => 0x5D,
                    e => panic!("ungültiges Stuffing 0x5D {e:02x}"),
                };
                i += 1;
            }
            assert!(n < 2, "Rahmen {id:02x} hat zu viele Datenbytes");
            data[n] = b;
            n += 1;
        }
        assert_eq!(n, 2, "Rahmen {id:02x} hat {n} Datenbytes");
        out.push((id, data));
    }
    out
}

/// Entfernt die Rahmen mit den Kennungen aus `ids` aus dem Strom; der Rest
/// bleibt bytegleich, auch die Abschlüsse.
fn strip(bytes: &[u8], ids: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x5E && i + 1 < bytes.len() && bytes[i + 1] != 0x5E {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != 0x5E {
                j += 1;
            }
            if !ids.contains(&bytes[i + 1]) {
                out.extend_from_slice(bytes.get(i..j).unwrap_or(&[]));
            }
            i = j;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Vergleicht einen Durchgang: alles außer den F-046/F-047-Rahmen bytegleich,
/// diese einzeln gegen die jeweilige Formel (Rust: korrigiert, C: Original).
fn check(
    rust: &[u8],
    c: &[u8],
    d: &FlightData,
    cfg: &TelemetryConfig,
    n: usize,
    kinds: &mut BTreeSet<u8>,
) {
    assert_bytes(
        &strip(rust, &FIX_IDS),
        &strip(c, &FIX_IDS),
        &format!("Aufruf {n}"),
    );

    // Spannung in 0,2-V-Auflösung: Rust mit C-FIX(F-047), C mit `voltage *= 110 / 21`
    let cell_count = d.battery.cell_count;
    let legacy = d.battery.legacy_voltage();
    let mut rust_v = u32::from(legacy) * 110 / 21;
    let mut c_v = legacy.wrapping_mul(5); // C: Ganzzahldivision 110 / 21 = 5
    if cfg.report_cell_voltage != 0 && cell_count != 0 {
        rust_v /= u32::from(cell_count);
        c_v /= u16::from(cell_count);
    }
    let rust_vfas = [(rust_v / 100) as i16, (((rust_v % 100) + 5) / 10) as i16];
    let c_vfas = [(c_v / 100) as i16, (((c_v % 100) + 5) / 10) as i16];

    for (stream, vfas, fixed) in [(rust, rust_vfas, true), (c, c_vfas, false)] {
        for (id, data) in frames(stream) {
            kinds.insert(id);
            if !FIX_IDS.contains(&id) {
                continue;
            }
            let expected = match id {
                0x24..=0x26 => {
                    let g = d.acc_adc[usize::from(id - 0x24)] * d.acc_1g_rec;
                    if fixed {
                        (g * 1000.0) as i16 // C-FIX(F-046): erst mal 1000, dann nach i16
                    } else {
                        // C: `(int16_t)(acc * acc_1G_rec) * 1000`, cast vor dem Malnehmen
                        (g as i16 as i32).wrapping_mul(1000) as i16
                    }
                }
                0x3A => vfas[0],
                0x3B => vfas[1],
                _ => unreachable!(),
            };
            assert_eq!(
                data,
                expected.to_le_bytes(),
                "Aufruf {n}, Rahmen {id:02x} ({})",
                if fixed { "Rust" } else { "C" }
            );
        }
    }
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut kinds = BTreeSet::new();
    let mut n = 0;
    // 16 Konfigurationen mit je 1250 Aufrufen, zusammen 20000
    for coordinate_format in 0..2u8 {
        for unit in 0..2u8 {
            for vfas_precision in 0..2u8 {
                for report_cell_voltage in 0..2u8 {
                    let no_fix_lat = ((rng.next_u32() % 18001) as i32 - 9000) as i16;
                    let no_fix_lon = ((rng.next_u32() % 36001) as i32 - 18000) as i16;
                    let disabled = rng.next_u32();
                    let (fc, cfg) = boot_telemetry(1, |c| {
                        let t = c.get_mut::<TelemetryConfig>();
                        t.frsky_coordinate_format = coordinate_format;
                        t.frsky_unit = unit;
                        t.frsky_vfas_precision = vfas_precision;
                        t.report_cell_voltage = report_cell_voltage;
                        t.gpsNoFixLatitude = no_fix_lat;
                        t.gpsNoFixLongitude = no_fix_lon;
                        t.disabledSensors = disabled;
                    });
                    let cfg = cfg.get::<TelemetryConfig>();
                    let mut rust = FrskyHub::default();
                    let mut port = Pipe::default();
                    // Bei 0 beginnen, damit auch Zeiten unter 5 s vorkommen
                    let mut now_us = 0u32;
                    for _ in 0..1250 {
                        now_us = now_us.wrapping_add(rng.next_u32() % 200_001);
                        let d = random_data(&mut rng);
                        apply(&fc, &d);
                        at(&fc, now_us);
                        rust.process(now_us, now_us / 1000, &d, cfg, &mut port);
                        let rust_bytes = std::mem::take(&mut port.tx);
                        let c_bytes = fc.serial_tx(PORT);
                        check(&rust_bytes, &c_bytes, &d, cfg, n, &mut kinds);
                        n += 1;
                    }
                }
            }
        }
    }
    assert_eq!(n, 20_000);
    // Temperatur und Drehzahl kommen jede Sekunde, die Uhrzeit alle 5 s
    for id in [0x02, 0x03, 0x17, 0x18] {
        assert!(kinds.contains(&id), "{id:02x} fehlt: {kinds:02x?}");
    }
    // Die F-046/F-047-Rahmen müssen vorgekommen sein, damit der Einzelvergleich lief
    for id in FIX_IDS {
        assert!(kinds.contains(&id), "{id:02x} fehlt: {kinds:02x?}");
    }
}

/// C-FIX(F-046): Bruchteile von g dürfen nicht verloren gehen.
#[test]
fn f046_accel_keeps_fractions_of_g() {
    let mut cfg = test_config();
    cfg.get_mut::<TelemetryConfig>().disabledSensors = 0;
    let mut d = random_data(&mut Rng::new(2));
    d.sensors = sensors::GYRO | sensors::ACC;
    d.acc_adc = [1024.0, 3000.0, -1024.0];
    d.acc_1g_rec = 1.0 / 2048.0;
    let mut rust = FrskyHub::default();
    let mut port = Pipe::default();
    rust.process(125_000, 125, &d, cfg.get::<TelemetryConfig>(), &mut port);
    // 0,5 g ergibt 500, 1,4648 g ergibt 1464, -0,5 g ergibt -500
    // (C sendete hier 0, 1000 und 0, weil es vor dem Malnehmen abschnitt)
    assert_eq!(
        port.tx,
        [
            0x5E, 0x24, 0xF4, 0x01, // 500
            0x5E, 0x25, 0xB8, 0x05, // 1464
            0x5E, 0x26, 0x0C, 0xFE, // -500
            0x5E,
        ]
    );
}

/// C-FIX(F-047): 16,80 V ergeben mit `168 * 110 / 21 = 880` die Rahmen 8 und 8.
#[test]
fn f047_voltage_uses_exact_factor() {
    let mut cfg = test_config();
    {
        let t = cfg.get_mut::<TelemetryConfig>();
        t.disabledSensors = 0;
        t.frsky_vfas_precision = 0; // 0,2-V-Auflösung
        t.report_cell_voltage = 0;
    }
    let mut d = random_data(&mut Rng::new(3));
    d.sensors = sensors::GYRO;
    d.esc.enabled = 0;
    d.battery.voltage = 1680; // 16,80 V
    d.battery.voltage_configured = 1;
    d.battery.amperage_configured = 0;
    d.battery.cell_count = 4;
    let mut rust = FrskyHub::default();
    let mut port = Pipe::default();
    // Achter Durchgang: erst dann ist cycle_num % 8 == 0 und der Sekundenblock dran
    for k in 1..=8u32 {
        rust.process(
            k * 125_000,
            k * 125,
            &d,
            cfg.get::<TelemetryConfig>(),
            &mut port,
        );
    }
    let mut expected = vec![0x5E; 7]; // Durchgänge 1-7 senden nur den Abschluss
    expected.extend_from_slice(&[
        0x5E, 0x02, 0x00, 0x00, // Temperatur 1: kein ESC-Sensor, also 0
        0x5E, 0x03, 0x00, 0x00, // Drehzahl: kein ESC-Sensor, also 0
        0x5E, 0x06, 0x02, 0x08, // Zellspannung: (1680 * 100 + 4) / 8 = 21000
        0x5E, 0x3A, 0x08, 0x00, // 880 / 100 = 8
        0x5E, 0x3B, 0x08, 0x00, // (880 % 100 + 5) / 10 = 8
        0x5E,
    ]);
    assert_eq!(port.tx, expected);
}

/// Befund T-5255 (siehe spec/evidence/review/T-1255.md): negativer Regler-rpm.
/// C übergibt `int16_t rpm` an `erpmToRpm(uint32_t)`, negative Werte werden riesig
/// (esc_sensor.c:311 macht Rohwerte ab 0x8000 negativ), und `lrintf` liegt danach
/// ausserhalb des long-Bereichs: auf dem Ziel (32 Bit) unbestimmt, im PC-Orakel
/// (64 Bit long) wird der volle Wert auf int16_t abgeschnitten (hier 0xDC00).
/// Rust sättigt gemäss Übersetzungstabelle `lrintf` -> `rintf as i32` auf -1 und
/// entspricht damit dem typischen Verhalten auf der Ziel-Hardware. Bewusste
/// Abweichung zum Orakel, Rust bleibt unverändert (Fehler im C-Original).
#[test]
fn negative_esc_rpm_saturates() {
    let mut cfg = test_config();
    cfg.get_mut::<TelemetryConfig>().disabledSensors = 0;
    let mut d = random_data(&mut Rng::new(5));
    d.sensors = sensors::GYRO;
    d.esc.enabled = 1;
    d.esc.motor_poles = 14;
    d.esc.combined.data_age = 0;
    d.esc.combined.temperature = 25;
    d.esc.combined.rpm = -100;
    d.battery.voltage_configured = 0;
    d.battery.amperage_configured = 0;
    let mut rust = FrskyHub::default();
    let mut port = Pipe::default();
    for k in 1..=8u32 {
        rust.process(
            k * 125_000,
            k * 125,
            &d,
            cfg.get::<TelemetryConfig>(),
            &mut port,
        );
    }
    let mut expected = vec![0x5E; 7]; // Durchgänge 1-7 senden nur den Abschluss
    expected.extend_from_slice(&[
        0x5E, 0x02, 25, 0x00, // Temperatur 1: 25 °C vom Regler
        0x5E, 0x03, 0xFF, 0xFF, // Drehzahl: rintf ausserhalb i32 sättigt auf -1
        0x5E,
    ]);
    assert_eq!(port.tx, expected);
}
