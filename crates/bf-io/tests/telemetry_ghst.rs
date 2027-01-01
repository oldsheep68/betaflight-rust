// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{RxConfig, TelemetryConfig};
use bf_io::telemetry::ghst::Ghst;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, assert_bytes, random_data, take_rx_telemetry};
use std::collections::BTreeSet;

/// Ruft `handleGhstTelemetry` zur Zeit `us` auf. C: telemetry/ghst.c:342
fn at(fc: &Fc, us: u32) {
    fc.set_time(u64::from(us));
    // SAFETY: Signatur aus telemetry/ghst.h.
    unsafe { fc.func::<extern "C" fn(u32)>("handleGhstTelemetry")(us) }
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut wrapped = false;
    let mut empty_plan = false;
    let mut cell_voltage = [false; 2];
    let mut kinds = BTreeSet::new();
    for run in 0..150u32 {
        // Sensoren, Features, abgeschaltete Messwerte und Akkukonfiguration: je Lauf
        // zufällig und fest, denn C legt den Sendeplan nur beim Start fest.
        // Lauf 0 schaltet alle Messwerte ab: leerer Sendeplan (C-FIX(F-043)).
        let (sensors, features, disabled, voltage_cfg, amperage_cfg) = if run == 0 {
            (0x3F, 0x0FFF_FFFF & !(1 << 12), 0x1F_FFFF, 1, 1)
        } else {
            (
                rng.next_u32() & 0x3F,
                // FEATURE_3D (Bit 12) bleibt aus: Es ändert C' calculateThrottleStatus,
                // das random_data nicht modelliert und `apply` abgleicht.
                rng.next_u32() & 0x0FFF_FFFF & !(1 << 12),
                rng.next_u32() & 0x1F_FFFF,
                (rng.next_u32() & 1) as u8,
                (rng.next_u32() & 1) as u8,
            )
        };
        // report_cell_voltage abwechselnd 0 und 1
        let report_cell_voltage = (run & 1) as u8;
        if let Some(slot) = cell_voltage.get_mut(report_cell_voltage as usize) {
            *slot = true;
        }

        // Start wie `ghst` in c_side.rs: Ghost-Empfänger an UART1, kein Telemetrie-UART.
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 14; // SERIALRX_GHST
        {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.disabledSensors = disabled;
            t.report_cell_voltage = report_cell_voltage;
        }
        let fc = Fc::full();
        fc.boot(&cfg);

        let mut d = random_data(&mut rng);
        (d.sensors, d.features) = (sensors, features);
        (d.battery.voltage_configured, d.battery.amperage_configured) = (voltage_cfg, amperage_cfg);
        apply(&fc, &d);
        fc.call("initGhstTelemetry");
        // SAFETY: Signatur aus telemetry/ghst.h.
        unsafe { fc.func::<extern "C" fn(bool)>("setGhstTelemetryState")(true) };

        let telemetry = *cfg.get::<TelemetryConfig>();
        let mut rust = Ghst::new(&d, &telemetry);

        // C teilt durch die Zahl der Planeinträge; ohne Einträge bricht der PC ab
        // (C-FIX(F-043)). Dort läuft nur Rust und darf nichts senden.
        let count: u8 = fc.read("ghstScheduleCount");
        empty_plan |= count == 0;

        // Jeder zehnte Lauf beginnt kurz vor dem Überlauf der µs-Uhr.
        let mut now = if run % 10 == 0 {
            u32::MAX - 500_000 - rng.next_u32() % 500_000
        } else {
            rng.next_u32() % 1_000_000
        };
        for pass in 0..300u32 {
            let prev = now;
            now = now.wrapping_add(rng.next_u32() % 60_001); // Abstand 0 bis 60 ms
            wrapped |= now < prev;
            if pass % 10 == 0 && pass != 0 {
                // Übriger Flugzustand alle 10 Durchgänge neu; die festen Werte bleiben.
                d = random_data(&mut rng);
                (d.sensors, d.features) = (sensors, features);
                (d.battery.voltage_configured, d.battery.amperage_configured) =
                    (voltage_cfg, amperage_cfg);
            }
            let frame = rust.process(now, &d, &telemetry);
            if count == 0 {
                assert!(
                    frame.is_none(),
                    "Lauf {run} Durchgang {pass}: Rust sendet bei leerem Sendeplan"
                );
                continue;
            }
            apply(&fc, &d);
            at(&fc, now);
            let c = take_rx_telemetry(&fc, "ghst.c");
            match (&frame, c.is_empty()) {
                (Some(f), false) => {
                    assert_bytes(
                        f.as_slice(),
                        &c,
                        &format!("Lauf {run} Durchgang {pass} bei {now} µs"),
                    );
                    if let Some(&kind) = c.get(2) {
                        kinds.insert(kind);
                    }
                }
                (None, true) => {}
                _ => panic!("Lauf {run} Durchgang {pass} bei {now} µs: Rust {frame:?}, C {c:02x?}"),
            }
        }
    }
    assert!(wrapped, "kein Lauf über den Überlauf der µs-Uhr");
    assert!(empty_plan, "kein Lauf ohne Einträge im Sendeplan");
    assert_eq!(
        cell_voltage,
        [true, true],
        "report_cell_voltage nur 0 oder nur 1"
    );
    // Akku, GPS primär und sekundär, Mag/Baro
    for kind in [0x23u8, 0x25, 0x26, 0x27] {
        assert!(kinds.contains(&kind), "{kind:02x} fehlt: {kinds:02x?}");
    }
}
