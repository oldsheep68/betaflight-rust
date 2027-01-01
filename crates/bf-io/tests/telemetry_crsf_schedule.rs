// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{GpsRescueConfig, SystemConfig, TelemetryConfig};
use bf_config::pg::Config;
use bf_io::telemetry::crsf_schedule::{CrsfTelemetry, Link};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::*;

/// Ruft `handleCrsfTelemetry` zur Zeit `us` auf. C: telemetry/crsf.c:1337
fn at(fc: &Fc, us: u32) {
    fc.set_time(u64::from(us));
    // SAFETY: Signatur aus telemetry/crsf.h.
    unsafe { fc.func::<extern "C" fn(u32)>("handleCrsfTelemetry")(us) }
}

/// Rahmen, der in C auf den nächsten Sendezeitpunkt wartet, ohne den Puffer zu leeren.
/// `take_rx_telemetry` würde ihn verwerfen; so bleibt er stehen, und der nächste
/// Durchgang holt ihn wie C mit `crsfRxSendTelemetryData` ab.
fn waiting(fc: &Fc) -> Vec<u8> {
    let len: u8 = fc.read("crsf.c:telemetryBufLen");
    let buf: [u8; 64] = fc.read("crsf.c:telemetryBuf");
    buf[..len.into()].to_vec()
}

/// Bildschirm des CRSF-Displayports. C: io/displayport_crsf.h (`crsfDisplayPortScreen_t`)
#[repr(C)]
#[derive(Clone, Copy)]
struct CrsfScreen {
    buffer: [u8; 288],
    updated: bool,
    rows: u8,
    cols: u8,
    reset: bool,
}

/// Schaltet den Displayport aus: Der Clear-Rahmen nach `initCrsfTelemetry` und alle
/// weiteren Displayport-Rahmen folgen später und sind hier nicht zu vergleichen.
fn displayport_off(fc: &Fc) {
    let mut screen: CrsfScreen = fc.read("crsfScreen");
    (screen.updated, screen.reset) = (false, false);
    fc.write("crsfScreen", screen);
}

/// Boardkennung wie `SystemConfig::boardIdentifier`, ohne Nullen (C: `%s` endet am ersten).
fn board_id(cfg: &Config) -> Vec<u8> {
    let id = cfg.get::<SystemConfig>().boardIdentifier;
    let end = id.iter().position(|&b| b == 0).unwrap_or(id.len());
    id[..end].to_vec()
}

/// `rescue_min_sats` für [`Link`]: C entscheidet mit `gpsRescueIsConfigured`, ob
/// GPS-Rettung eingerichtet ist; der Wert kommt aus der Konfiguration.
fn rescue_min_sats(fc: &Fc, cfg: &Config) -> Option<u8> {
    // SAFETY: Signatur aus flight/gps_rescue_multirotor.c.
    if unsafe { fc.func::<extern "C" fn() -> bool>("gpsRescueIsConfigured")() } {
        Some(cfg.get::<GpsRescueConfig>().minSats)
    } else {
        None
    }
}

#[test]
fn schedule_matches_c() {
    let mut rng = Rng::new(1);
    let mut wrapped = false;
    let mut heartbeat = false;
    let mut dates = [false; 2];
    for lauf in 0..150u32 {
        // Sensoren, Features und abgeschaltete Messwerte: je Lauf zufällig und fest,
        // denn C legt den Sendeplan nur beim Start fest. Lauf 2 schaltet alles ab.
        let (sensors, features, disabled) = if lauf == 2 {
            (0, 0, 0x1F_FFFF)
        } else {
            (
                rng.next_u32() & 0x3F,
                // FEATURE_3D (Bit 12) bleibt aus: Es ändert C' calculateThrottleStatus,
                // das random_data nicht modelliert und `apply` abgleicht.
                rng.next_u32() & 0x0FFF_FFFF & !(1 << 12),
                rng.next_u32() & 0x1F_FFFF,
            )
        };
        let mut cfg = test_config();
        {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.disabledSensors = disabled;
            t.crsf_tlm_accgyro = 0; // schnelle Bewegungsdaten folgen später, bleiben aus
        }
        let fc = Fc::full();
        fc.boot(&cfg);
        let (event_driven, v3) = (lauf & 1 != 0, lauf & 2 != 0);
        fc.write("eventDrivenTelemetry", event_driven);
        fc.write("isCrsfV3Running", v3);

        let mut d = random_data(&mut rng);
        (d.sensors, d.features) = (sensors, features);
        apply(&fc, &d);
        fc.call("initCrsfTelemetry");
        displayport_off(&fc);

        let board = board_id(&cfg);
        let rescue = rescue_min_sats(&fc, &cfg);
        let mut rust = CrsfTelemetry::new(&d, cfg.get::<TelemetryConfig>());

        // Jeder zehnte Lauf beginnt kurz vor dem Überlauf der µs-Uhr.
        let mut now = if lauf % 10 == 0 {
            u32::MAX - 500_000 - rng.next_u32() % 500_000
        } else {
            rng.next_u32() % 1_000_000
        };
        // Rahmen, der in C zwischen zwei Durchgängen auf das Abholen wartet.
        let mut wartend: Vec<u8> = Vec::new();
        for pass in 0..400u32 {
            let prev = now;
            now = now.wrapping_add(rng.next_u32() % 40_001); // Abstand 0 bis 40 ms
            wrapped |= now < prev;
            if lauf == 149 && pass == 200 {
                // 40 s Laufzeit in mindestens einem Lauf: GPS-Zeit nach 30 s erneut
                now = now.wrapping_add(40_000_000);
            }
            if pass % 20 == 0 && pass != 0 {
                // Übriger Flugzustand alle 20 Durchgänge neu; die festen Werte sowie
                // GPS-Zeit und Datum bleiben erhalten.
                let (time, valid) = (d.gps.time, d.gps.date_valid);
                d = random_data(&mut rng);
                (d.sensors, d.features) = (sensors, features);
                (d.gps.time, d.gps.date_valid) = (time, valid);
            }
            if pass % 5 == 0 {
                // Neue GPS-Lösung in jedem fünften Durchgang, Datum gültig und ungültig
                d.gps.time = d.gps.time.wrapping_add(1);
                d.gps.date_valid = (rng.next_u32() & 1) as u8;
                if let Some(slot) = dates.get_mut(d.gps.date_valid as usize) {
                    *slot = true;
                }
            }
            apply(&fc, &d);
            // `pos_hold_failure` entsteht in C aus eigenem Zustand und wird von `apply`
            // nicht übertragen; wie in tests/telemetry_crsf.rs gleichen wir ihn ab.
            // SAFETY: Signatur aus shim/data.c.
            d.pos_hold_failure =
                u8::from(unsafe { fc.func::<extern "C" fn() -> bool>("bf_pos_hold_failure")() });

            let busy = rng.next_u32().is_multiple_of(4);
            let offer = rng.next_u32() & 1 != 0;
            let info = rng.next_u32().is_multiple_of(32);
            let link = Link {
                busy,
                event_driven,
                v3,
                rescue_min_sats: rescue,
                board: &board,
            };
            if offer {
                rust.offer_slot();
                fc.call("crsfScheduleTelemetryResponse");
            }
            if info {
                rust.request_device_info();
                fc.call("crsfScheduleDeviceInfoResponse");
            }
            let frame = rust.process(now, &d, cfg.get::<TelemetryConfig>(), &link);

            // C-Seite: Bei `busy` meldet der Test keinen Empfangszeitpunkt, der
            // Telemetrie-Task läuft nicht und der wartende Rahmen bleibt im Puffer.
            // Geräteinfo hat Vorrang und läuft auch bei `busy`; C überschreibt dann
            // den wartenden Rahmen, den der Test deshalb vorher leert.
            if busy && !info {
                assert!(
                    frame.is_none(),
                    "Lauf {lauf} Durchgang {pass}: Rust sendet bei busy: {frame:?}"
                );
                continue;
            }
            assert_eq!(
                waiting(&fc),
                wartend,
                "Lauf {lauf} Durchgang {pass}: wartender Rahmen weicht ab"
            );
            if busy {
                fc.write("crsf.c:telemetryBufLen", 0u8);
            }
            at(&fc, now);
            let c = waiting(&fc);
            match (&frame, c.is_empty()) {
                (Some(f), false) => assert_bytes(
                    f.as_slice(),
                    &c,
                    &format!("Lauf {lauf} Durchgang {pass} bei {now} µs"),
                ),
                (None, true) => {}
                _ => {
                    panic!("Lauf {lauf} Durchgang {pass} bei {now} µs: Rust {frame:?}, C {c:02x?}")
                }
            }
            if c.get(2) == Some(&0x0B) {
                heartbeat = true;
            }
            wartend = c;
        }
    }
    assert!(wrapped, "kein Lauf über den Überlauf der µs-Uhr");
    assert_eq!(dates, [true, true], "Datum nur gültig oder nur ungültig");
    assert!(heartbeat, "Lebenszeichen 0x0B fehlt");
}
