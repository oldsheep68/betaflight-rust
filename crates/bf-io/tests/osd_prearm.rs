// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Seite vor dem Start (`bf_io::osd::prearm::Prearm`) und das
//! Zurechtrücken der Elementlagen (`fit`) mit dem C-Original: `osdDrawSpec`
//! (osd_elements.c:2662) und `osdInit` (osd.c:572).
mod common;
use common::osd::*;

use bf_config::gen_pg::{ControlRateProfiles, MixerConfig, MotorConfig, OsdConfig, PidProfiles};
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::osd::prearm::{fit, Limits, Prearm};
use bf_io::osd::{item, Values};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use std::ffi::c_void;

const PG_MOTOR: u16 = 6; // C: PG_MOTOR_CONFIG
const PG_RATE: u16 = 12; // C: PG_CONTROL_RATE_PROFILES
const PG_PID: u16 = 14; // C: PG_PID_PROFILES
const PG_MIXER: u16 = 20; // C: PG_MIXER_CONFIG
const PG_ELEMENTS: u16 = 2045; // C: PG_OSD_ELEMENT_CONFIG

/// Gruppe in C setzen, wie `send` in common/osd.rs.
fn send(fc: &Fc, cfg: &Config, id: u16) {
    let i = bf_config::pg::find(id).expect("PG");
    assert!(fc.set_pg(id, cfg.bytes(i)));
}

/// Zeiger auf den C-Bildschirm. C: `bf_screen_port` (platform.c)
fn screen_port(fc: &Fc) -> *mut c_void {
    // SAFETY: Signatur aus platform.c.
    unsafe { fc.func::<extern "C" fn() -> *mut c_void>("bf_screen_port")() }
}

/// C: `bool osdDrawSpec(displayPort_t *)` (osd_elements.c:2662)
fn c_draw_spec(fc: &Fc, port: *mut c_void) -> bool {
    // SAFETY: Signatur aus osd_elements.h; `port` ist der Bildschirm desselben Fc.
    unsafe { fc.func::<extern "C" fn(*mut c_void) -> bool>("osdDrawSpec")(port) }
}

/// C: `bool isMotorProtocolBidirDshot(void)` (drivers/motor.c:292)
fn c_bidir_dshot(fc: &Fc) -> bool {
    // SAFETY: Signatur aus drivers/motor.h.
    unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolBidirDshot")() }
}

/// Bildschirm in C leeren und das Aufrufprotokoll leeren; zurück kommt ein
/// frischer, leerer Bildschirm für Rust.
fn fresh_screen(fc: &Fc) -> TestScreen {
    // SAFETY: `void bf_screen_clear(void)` (platform.c).
    unsafe { fc.func::<extern "C" fn()>("bf_screen_clear")() };
    let _ = take_calls(fc);
    TestScreen::new()
}

/// Bildschirm und Aufrufprotokoll mit C vergleichen; bei einem Unterschied
/// steht die erste abweichende Zelle in der Meldung.
fn compare_screen(fc: &Fc, screen: &mut TestScreen, what: &str) {
    for (i, (&rust, &c)) in screen.cells.iter().zip(c_cells(fc).iter()).enumerate() {
        assert_eq!(rust, c, "{what}: Zelle {},{}", i % 53, i / 53);
    }
    assert_eq!(screen.take_calls(), take_calls(fc), "{what}: Aufrufe");
}

/// Zufällige Grenzwerte für die Seite in Mischer, Motor, Raten- und PID-Profilen.
/// `throttle_limit_type` bleibt in 0..=2, sonst liest C ausserhalb seiner Tabelle.
fn random_limits(rng: &mut Rng, cfg: &mut Config) {
    let mut r = |lo: u32, hi: u32| lo + rng.next_u32() % (hi - lo + 1);
    let m = cfg.get_mut::<MixerConfig>();
    // Mal aus, mal an, damit beide Zweige von `rpm_limit > 0` vorkommen
    m.rpm_limit = if r(0, 2) == 0 { 0 } else { r(1, 255) as u8 };
    m.rpm_limit_value = r(0, 65_535) as u16;
    m.rpm_limit_p = r(0, 65_535) as u16;
    m.rpm_limit_i = r(0, 65_535) as u16;
    m.rpm_limit_d = r(0, 65_535) as u16;
    let m = cfg.get_mut::<MotorConfig>();
    m.kv = r(0, 65_535) as u16;
    m.motorPoleCount = r(0, 255) as u8;
    for i in 0..cfg.count::<ControlRateProfiles>() {
        let p = cfg.get_at_mut::<ControlRateProfiles>(i);
        p.throttle_limit_type = r(0, 2) as u8;
        p.throttle_limit_percent = r(0, 255) as u8;
    }
    for i in 0..cfg.count::<PidProfiles>() {
        cfg.get_at_mut::<PidProfiles>(i).motor_output_limit = r(0, 255) as u8;
    }
}

/// Motorgruppe so, wie C sie für die Seite sieht. `bf_data_apply`
/// (shim/data.c:135) überschreibt `motorPoleCount` mit `esc.motorPoles`
/// aus den Flugdaten; die Szene läuft vor dem Zeichnen, darum kommt die
/// Gruppe aus C zurück und nicht aus `cfg`.
fn c_motor_config(fc: &Fc) -> MotorConfig {
    let idx = bf_config::pg::find(PG_MOTOR).expect("PG Motor");
    let raw = fc.pg(PG_MOTOR).expect("Motorgruppe in C");
    let mut scratch = Config::default();
    assert!(
        scratch.load(idx, &raw, bf_config::gen_pg::PG_META[idx].version),
        "Motorgruppe aus C laden"
    );
    *scratch.get::<MotorConfig>()
}

/// Die Grenzwerte so, wie C sie für die Seite sieht. C: `mixerConfig()`,
/// `motorConfig()`, `currentControlRateProfile`, `currentPidProfile` und
/// `isMotorProtocolBidirDshot` in `osdDrawSpec` (osd_elements.c:2678-2724).
fn read_limits(fc: &Fc, cfg: &Config, v: &Values) -> Limits {
    let mixer = cfg.get::<MixerConfig>();
    let motor = c_motor_config(fc);
    let rate = cfg.get_at::<ControlRateProfiles>(usize::from(v.rate_profile));
    let pid = cfg.get_at::<PidProfiles>(usize::from(v.pid_profile));
    Limits {
        // C: `mixerConfig()->rpm_limit > 0 && isMotorProtocolBidirDshot()`
        rpm_active: mixer.rpm_limit > 0 && c_bidir_dshot(fc),
        rpm: mixer.rpm_limit_value,
        rpm_pid: [mixer.rpm_limit_p, mixer.rpm_limit_i, mixer.rpm_limit_d],
        kv: motor.kv,
        poles: motor.motorPoleCount,
        throttle_kind: rate.throttle_limit_type,
        throttle_percent: rate.throttle_limit_percent,
        motor_percent: pid.motor_output_limit,
    }
}

/// Die Version aus C übernehmen: eine Seite zu Ende zeichnen und die letzte
/// Zeile ablesen. C schreibt `FC_VERSION_STRING` mit `displayWrite` in die
/// Zeile vor `currentRow`; dahinter stehen Leerzeichen.
fn c_version(fc: &Fc, cfg: &mut Config, rng: &mut Rng) -> String {
    random_limits(rng, cfg);
    send(fc, cfg, PG_MIXER);
    send(fc, cfg, PG_MOTOR);
    send(fc, cfg, PG_RATE);
    send(fc, cfg, PG_PID);
    let (_d, _v) = random_scene(fc, rng);
    let port = screen_port(fc);
    let _screen = fresh_screen(fc);
    let mut steps = 0;
    loop {
        steps += 1;
        assert!(steps <= 7, "Probe-Seite: mehr als 7 Schritte");
        if c_draw_spec(fc, port) {
            break;
        }
    }
    // C: `static int currentRow` wurde in der VER-Zeile um 1 erhöht
    let row: i32 = fc.read("osd_elements.c:currentRow");
    let ver_row = usize::try_from(row - 1).expect("Versionszeile");
    let text: String = (0..53)
        .map(|x| char::from(fc.screen_cell(x, ver_row).0))
        .collect();
    let version = text.trim();
    assert!(
        !version.is_empty(),
        "Versionszeile {ver_row} ist leer: |{text}|"
    );
    version.to_string()
}

/// 500 Seiten mit zufälligen Grenzen, Schritt für Schritt gegen C.
/// Das Motor-Protokoll wirkt in C erst nach einem Neustart
/// (`motorProtocolDshot` ist eine statische Variable in motor.c), darum
/// beginnt jede Einstellung mit einem eigenen `boot_osd`.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1354);
    // Version einmal aus C ermitteln
    let (fc, mut cfg) = boot_osd(|_| {});
    let version = c_version(&fc, &mut cfg, &mut rng);

    const PAGES: u32 = 500;
    const PER_BOOT: u32 = 100;
    // 5..7 sind DShot (bidirektional möglich), 0 und 4 nicht
    let protocols = [5u8, 6, 7, 0, 4];
    let mut page = 0u32;
    let mut rpm_on_seen = false;
    let mut rpm_off_seen = false;

    for &protocol in &protocols {
        let (fc, mut cfg) = boot_osd(|cfg| {
            let m = cfg.get_mut::<MotorConfig>();
            m.dev_motorProtocol = protocol;
            m.dev_useDshotTelemetry = 1;
        });
        let port = screen_port(&fc);
        let mut screen = fresh_screen(&fc);
        // Wie die statischen Variablen in C über die Seiten hinaus bestehen
        let mut prearm = Prearm::default();

        for _ in 0..PER_BOOT {
            page += 1;
            let what = format!("Seite {page} (Protokoll {protocol})");
            // Neue Einstellungen in beide Seiten
            let mut osd = *cfg.get::<OsdConfig>();
            random_osd_config(&mut rng, &mut osd);
            set_osd(&fc, &mut cfg, |c| *c = osd);
            random_limits(&mut rng, &mut cfg);
            send(&fc, &cfg, PG_MIXER);
            send(&fc, &cfg, PG_MOTOR);
            send(&fc, &cfg, PG_RATE);
            send(&fc, &cfg, PG_PID);
            // Szene in C und für Rust
            let (d, v) = random_scene(&fc, &mut rng);
            let input = osd_input(&cfg, &d, &v);
            let limits = read_limits(&fc, &cfg, &v);
            rpm_on_seen |= limits.rpm_active;
            rpm_off_seen |= !limits.rpm_active;

            // Seite immer zu Ende zeichnen; `specState` bleibt dabei unangetastet
            let mut steps = 0;
            loop {
                steps += 1;
                assert!(steps <= 7, "{what}: mehr als 7 Schritte");
                let c_done = c_draw_spec(&fc, port);
                let r_done = prearm.draw(&mut screen, (53, 20), &input, &limits, &version);
                assert_eq!(r_done, c_done, "{what}: Rückgabe nach Schritt {steps}");
                compare_screen(&fc, &mut screen, &format!("{what}, Schritt {steps}"));
                if c_done {
                    break;
                }
            }
        }
    }
    assert_eq!(page, PAGES);
    // Beide Zweige der RPM-Zeile müssen vorgekommen sein
    assert!(rpm_on_seen, "nie RPM LIMIT ON gezeichnet");
    assert!(rpm_off_seen, "nie RPM LIMIT OFF gezeichnet");
}

/// Lage wie `OSD_POS(x, y)` (src/main/osd/osd.h:89), dazu Profilbits und Darstellung.
fn pos(x: u8, y: u8, kind: u8, profile_bits: u8) -> u16 {
    (u16::from(x) & 31)
        | ((u16::from(x) << 5) & (1 << 10))
        | ((u16::from(y) & 31) << 5)
        | (u16::from(profile_bits & 7) << 11)
        | (u16::from(kind & 3) << 14)
}

/// `fit` gegen `osdInit`: zufällige Lagen setzen, Bildschirmgrösse in C
/// umstellen (`bf_screen_init` ruft `osdInit`) und die Lagen aus C zurücklesen.
#[test]
fn fit_matches_c() {
    let mut rng = Rng::new(1355);
    let (fc, mut cfg) = boot_osd(|_| {});
    // 0 in einer Richtung: C verändert nichts (`if (cols && rows)` in osdInit)
    let sizes = [(30u8, 16u8), (30, 13), (53, 20), (0, 16), (30, 0)];

    for (cols, rows) in sizes {
        for round in 0..100 {
            let what = format!("fit {cols}x{rows}, Runde {round}");
            // Zufällige Lagen über den ganzen Wertebereich, auch ausserhalb
            let mut positions = [0u16; item::COUNT];
            for p in positions.iter_mut() {
                *p = pos(
                    (rng.next_u32() % 64) as u8,
                    (rng.next_u32() % 32) as u8,
                    (rng.next_u32() % 4) as u8,
                    (rng.next_u32() % 8) as u8,
                );
            }
            set_elements(&fc, &mut cfg, |e| e.item_pos = positions);
            fc.screen_init(cols, rows);

            // Lagen aus C zurücklesen
            let back = fc.pg(PG_ELEMENTS).expect("Elemente in C");
            assert_eq!(back.len(), 2 * item::COUNT, "{what}: Länge der Gruppe");
            let mut c_positions = [0u16; item::COUNT];
            for (slot, chunk) in c_positions.iter_mut().zip(back.chunks_exact(2)) {
                *slot = u16::from_le_bytes([chunk[0], chunk[1]]);
            }

            let mut rust = positions;
            let changed = fit(&mut rust, cols, rows);
            assert_eq!(rust, c_positions, "{what}: Lagen");
            assert_eq!(changed, rust != positions, "{what}: Rückgabe von fit");
        }
    }
}

/// Vorgabe: eine unbekannte `throttle_kind` gilt wie 0 (OFF). C liest an
/// dieser Stelle ausserhalb seiner Tabelle, darum prüft dieser Test nur Rust.
#[test]
fn unknown_throttle_kind() {
    let cfg = test_config();
    let d = FlightData::default();
    let v = Values::default();
    let input = osd_input(&cfg, &d, &v);
    let mut screen = TestScreen::new();
    let mut prearm = Prearm::default();
    let limits = Limits {
        throttle_kind: 7,
        throttle_percent: 80,
        ..Default::default()
    };
    // RPM-Zeile (inaktiv), dann die THR-Zeile in Zeile 8
    assert!(!prearm.draw(&mut screen, (53, 20), &input, &limits, "2026.12.2"));
    assert!(!prearm.draw(&mut screen, (53, 20), &input, &limits, "2026.12.2"));
    let row: String = (0..53)
        .map(|x| char::from(screen.cells[8 * 53 + x].0))
        .collect();
    assert_eq!(row.trim(), "THR LIMIT OFF", "Zeile: |{row}|");
}
