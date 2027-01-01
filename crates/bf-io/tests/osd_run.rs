// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den OSD-Ablauf (`bf_io::osd::run`) mit dem C-Original:
//! `osdUpdateCheck` und `osdUpdate` (osd.c:1403-1691) mit dem Zustand
//! `osdState`, der Zeitvorgabe `taskNextStateTime` und den Scheduler-Merkern
//! `ignoreCurrentTaskExecRate` und `ignoreCurrentTaskExecTime`.
mod common;
use common::osd::*;

use bf_config::gen_pg::{
    ControlRateProfiles, MixerConfig, MotorConfig, OsdConfig, OsdElementConfig, PidProfiles,
};
use bf_config::pg::Config;
use bf_io::data::{arming_flag, flight_mode, FlightData};
use bf_io::osd::prearm::Limits;
use bf_io::osd::run::{Frame, Osd, Plan, State};
use bf_io::osd::{item, Totals, Values};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, random_data};
use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

/// C: `FEATURE_ESC_SENSOR` (src/main/config/feature.h). Bleibt in den Szenen aus,
/// denn ohne `bf_osd_apply` wäre `osdEscDataCombined` in C NULL.
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// Schalter. C: src/main/fc/rc_modes.h (`boxId_e`)
const BOX_OSD: u8 = 18;

/// Elemente ohne vergleichbares Gegenstück im C-Vergleichsbau; wie `OHNE_C` in
/// osd_render.rs bleiben sie unsichtbar, damit beide Seiten dieselbe aktive
/// Liste zeichnen: `CORE_TEMPERATURE` und die Rundenzeiten fehlen dort
/// (`USE_ADC_INTERNAL` und `USE_GPS_LAP_TIMER` sind aus), `LIDAR_DIST` und
/// `CUSTOM_SERIAL_TEXT` haben in Rust keine Zeichenfunktion, und den
/// Videosenderkanal füllt der Test nicht (`Input.vtx` bleibt leer).
const OHNE_C: &[u8] = &[
    item::CORE_TEMPERATURE,
    item::GPS_LAP_TIME_CURRENT,
    item::GPS_LAP_TIME_PREVIOUS,
    item::GPS_LAP_TIME_BEST3,
    item::LIDAR_DIST,
    item::CUSTOM_SERIAL_TEXT,
    item::VTX_CHANNEL,
];

const PG_MOTOR: u16 = 6; // C: PG_MOTOR_CONFIG
const PG_RATE: u16 = 12; // C: PG_CONTROL_RATE_PROFILES
const PG_PID: u16 = 14; // C: PG_PID_PROFILES
const PG_MIXER: u16 = 20; // C: PG_MIXER_CONFIG

/// Lage wie `OSD_POS(x, y)` (src/main/osd/osd.h:89), dazu Profilbits und Darstellung.
fn pos(x: u8, y: u8, kind: u8, profile_bits: u8) -> u16 {
    (u16::from(x) & 31)
        | ((u16::from(x) << 5) & (1 << 10))
        | ((u16::from(y) & 31) << 5)
        | (u16::from(profile_bits & 7) << 11)
        | (u16::from(kind & 3) << 14)
}

/// C: `osdState` (osd.c:1397), als u8 gelesen (-fshort-enums).
fn c_state(fc: &Fc) -> u8 {
    fc.read("osdState")
}

/// C: `taskNextStateTime` (scheduler.c:401).
fn c_next_state_time(fc: &Fc) -> i32 {
    fc.read("scheduler.c:taskNextStateTime")
}

/// C: `ignoreCurrentTaskExecRate` (scheduler.c:90).
fn c_ignore_rate(fc: &Fc) -> bool {
    fc.read("scheduler.c:ignoreCurrentTaskExecRate")
}

/// C: `ignoreCurrentTaskExecTime` (scheduler.c:91).
fn c_ignore_time(fc: &Fc) -> bool {
    fc.read("scheduler.c:ignoreCurrentTaskExecTime")
}

/// Setzt die Scheduler-Merkmale auf den Stand vor einem Task-Aufruf.
/// C: schedulerExecuteTask (scheduler.c:419-421)
fn reset_scheduler(fc: &Fc) {
    fc.write("scheduler.c:ignoreCurrentTaskExecRate", false);
    fc.write("scheduler.c:ignoreCurrentTaskExecTime", false);
    fc.write("scheduler.c:taskNextStateTime", -1i32);
}

/// C: `bool osdUpdateCheck(timeUs_t, timeDelta_t)` (osd.c:1403)
fn c_update_check(fc: &Fc, now_us: u32) -> bool {
    // SAFETY: Signatur aus osd.h.
    unsafe { fc.func::<extern "C" fn(u32, i32) -> bool>("osdUpdateCheck")(now_us, 0) }
}

/// C: `void osdUpdate(timeUs_t)` (osd.c:1435)
fn c_update(fc: &Fc, now_us: u32) {
    // SAFETY: Signatur aus osd.h.
    unsafe { fc.func::<extern "C" fn(u32)>("osdUpdate")(now_us) }
}

/// Zeiger auf den C-Bildschirm. C: `bf_screen_port` (platform.c)
fn screen_port(fc: &Fc) -> *mut c_void {
    // SAFETY: Signatur aus platform.c.
    unsafe { fc.func::<extern "C" fn() -> *mut c_void>("bf_screen_port")() }
}

/// C: `displayGrab` (display.c:52) — löscht den Bildschirm mit WAIT.
fn grab(fc: &Fc, screen: &mut TestScreen) {
    // SAFETY: `void displayGrab(displayPort_t *)` (display.c:52).
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("displayGrab")(screen_port(fc)) };
    screen.grabbed = true;
    screen.cells.fill((b' ', 0));
    screen.calls.push('w');
}

/// C: `displayRelease` (display.c:59)
fn release(fc: &Fc, screen: &mut TestScreen) {
    // SAFETY: `void displayRelease(displayPort_t *)` (display.c:59).
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("displayRelease")(screen_port(fc)) };
    screen.grabbed = false;
}

/// Bildschirm in C leeren und das Aufrufprotokoll leeren; zurück kommt ein
/// frischer, leerer Bildschirm für Rust.
fn fresh_screen(fc: &Fc) -> TestScreen {
    // SAFETY: `void bf_screen_clear(void)` (platform.c).
    unsafe { fc.func::<extern "C" fn()>("bf_screen_clear")() };
    let _ = take_calls(fc);
    TestScreen::new()
}

/// Bildschirm und Aufrufprotokoll mit C vergleichen.
fn compare_screen(fc: &Fc, screen: &mut TestScreen, what: &str) {
    for (i, (&rust, &c)) in screen.cells.iter().zip(c_cells(fc).iter()).enumerate() {
        assert_eq!(rust, c, "{what}: Zelle {},{}", i % 53, i / 53);
    }
    assert_eq!(screen.take_calls(), take_calls(fc), "{what}: Aufrufe");
}

/// C: `bool isMotorProtocolBidirDshot(void)` (drivers/motor.c:292)
fn c_bidir_dshot(fc: &Fc) -> bool {
    // SAFETY: Signatur aus drivers/motor.h.
    unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolBidirDshot")() }
}

/// Motorgruppe so, wie C sie für die Seite sieht (siehe osd_prearm.rs).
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

/// Gruppe in C setzen, wie `send` in common/osd.rs.
fn send(fc: &Fc, cfg: &Config, id: u16) {
    let i = bf_config::pg::find(id).expect("PG");
    assert!(fc.set_pg(id, cfg.bytes(i)));
}

/// Vergleicht den Plan mit den C-Werten. `next_us = None` entspricht in C
/// einem nicht gesetzten `taskNextStateTime` (dort auf -1 zurückgesetzt).
fn compare_plan(fc: &Fc, plan: &Plan, what: &str) {
    let c_next = c_next_state_time(fc);
    match plan.next_us {
        None => assert_eq!(c_next, -1, "{what}: next_us None, C hat {c_next}"),
        Some(v) => assert_eq!(c_next, v, "{what}: next_us"),
    }
    assert_eq!(plan.ignore_rate, c_ignore_rate(fc), "{what}: ignore_rate");
    assert_eq!(plan.ignore_time, c_ignore_time(fc), "{what}: ignore_time");
}

/// 200 Szenen zu 100 Schritten: der Zustandsautomat über die Bilder, Schritt
/// für Schritt gegen C. Dazwischen läuft die Uhr um 1 µs bis 40 ms weiter,
/// in jedem fünften Schritt antworten die Bildschirme zufällig. Scharf und
/// unscharf, Menü offen, OSD-Schalter und die Seite vor dem Start kommen vor.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1356);
    let (fc, mut cfg) = boot_osd(|_| {});
    // DShot-Telemetrie bleibt aus, wie in osd_session.rs.
    fc.write("useDshotTelemetry", false);
    let mut screen = fresh_screen(&fc);
    let clock = Rc::new(Cell::new(0u32));
    screen.now = clock.clone();

    // Startbild: C initialisiert über osdUpdate im Zustand INIT.
    set_osd(&fc, &mut cfg, |c| {
        c.osdProfileIndex = 1;
        c.enabled_stats = 0;
        c.framerate_hz = 30;
    });
    let framerate_hz = cfg.get::<OsdConfig>().framerate_hz;

    let mut d = random_data(&mut rng);
    d.arming_flags = 0; // unscharf beim Start
    d.features &= !FEATURE_ESC_SENSOR;
    d.esc.enabled = 0;

    let mut osd = Osd::new(d.armed(), framerate_hz);
    let mut now: u64 = 1_000_000;

    const SCENES: u32 = 200;
    const STEPS: u32 = 100;
    let mut prearm_seen = false;
    let mut grabbed_seen = false;
    let mut osd_switch_seen = false;

    for scene in 0..SCENES {
        let what_scene = format!("Szene {scene}");
        // Neue Einstellungen in beide Seiten
        set_osd(&fc, &mut cfg, |c| {
            let mut r = Rng::new(scene.wrapping_add(1));
            random_osd_config(&mut r, c);
            // Fest: Wird der Rahmen mitten im Zeichnen kleiner, zählt C bis 255 weiter, Rust nicht (T-1338)
            c.camera_frame_height = 8;
            c.framerate_hz = 1 + (r.next_u32() % 60) as u16;
            // Seite vor dem Start in jedem vierten Szenario
            c.osd_show_spec_prearm = u8::from(scene % 4 == 0);
        });
        let framerate_hz = cfg.get::<OsdConfig>().framerate_hz;
        // Neue zufällige Lagen; Darstellung 3 und die Elemente aus OHNE_C bleiben aus
        let mut positions = [0u16; item::COUNT];
        for (i, p) in positions.iter_mut().enumerate() {
            if OHNE_C.contains(&(i as u8)) {
                continue;
            }
            *p = pos(
                (rng.next_u32() % 53) as u8,
                (rng.next_u32() % 20) as u8,
                (rng.next_u32() % 3) as u8, // Darstellung 0..2, nicht 3
                (rng.next_u32() % 8) as u8,
            );
        }
        set_elements(&fc, &mut cfg, |e| e.item_pos = positions);
        // Grenzwerte für die Seite vor dem Start
        {
            let m = cfg.get_mut::<MixerConfig>();
            m.rpm_limit = (rng.next_u32() % 256) as u8;
            m.rpm_limit_value = (rng.next_u32() % 65_536) as u16;
            let mo = cfg.get_mut::<MotorConfig>();
            mo.kv = (rng.next_u32() % 65_536) as u16;
            for i in 0..cfg.count::<ControlRateProfiles>() {
                let p = cfg.get_at_mut::<ControlRateProfiles>(i);
                p.throttle_limit_type = (rng.next_u32() % 3) as u8;
                p.throttle_limit_percent = (rng.next_u32() % 256) as u8;
            }
            for i in 0..cfg.count::<PidProfiles>() {
                cfg.get_at_mut::<PidProfiles>(i).motor_output_limit = (rng.next_u32() % 256) as u8;
            }
            send(&fc, &cfg, PG_MIXER);
            send(&fc, &cfg, PG_MOTOR);
            send(&fc, &cfg, PG_RATE);
            send(&fc, &cfg, PG_PID);
        }

        // Das gewählte Profil muss in C auch global stehen (`osdProfile`), sonst benutzt
        // `osdElementVisible` dort den Stand vom Start. C: `setOsdProfile` (osd.c:304).
        let profile = cfg.get::<OsdConfig>().osdProfileIndex;
        // SAFETY: `static void setOsdProfile(uint8_t)` (osd.c:304).
        unsafe { fc.func::<extern "C" fn(u8)>("osd.c:setOsdProfile")(profile) };

        // Flugphase: scharf in der Mitte der Schritte
        let arm_start = 10 + rng.next_u32() % 30;
        let arm_end = arm_start + 20 + rng.next_u32() % 40;
        // Menü offen in jedem fünften Szenario ab Schritt 50
        let grab_at = if scene % 5 == 0 { Some(50) } else { None };

        for step in 0..STEPS {
            let what = format!("{what_scene}, Schritt {step}");
            // Uhr um 1 µs bis 40 ms weiter
            now += 1 + u64::from(rng.next_u32() % 40_000);
            let now_us = now as u32;
            fc.set_time(now);
            clock.set(now_us);
            // Jeder Zugriff auf den Bildschirm kostet Zeit; daraus entstehen die Dauern
            let cost = match rng.next_u32() % 8 {
                0 => rng.next_u32() % 400,
                1..=4 => rng.next_u32() % 20,
                _ => 0,
            };
            fc.write("bf_screen_cost", cost);
            screen.cost = cost;

            // Szene: Flugzustand in C und für Rust
            let mut d = random_data(&mut rng);
            d.features &= !FEATURE_ESC_SENSOR;
            d.esc.enabled = 0;
            d.flight_mode_flags &= !flight_mode::CHIRP; // fehlt im C-Vergleichsbau, siehe osd_labels.rs
            let armed = step >= arm_start && step < arm_end;
            d.arming_flags = (d.arming_flags & !arming_flag::ARMED) | u8::from(armed);
            if armed {
                d.arming_flags |= arming_flag::WAS_EVER_ARMED;
            }
            // OSD-Schalter in jedem dritten Schritt zufällig
            if rng.next_u32().is_multiple_of(3) {
                d.boxes |= 1 << BOX_OSD;
                osd_switch_seen = true;
            } else {
                d.boxes &= !(1 << BOX_OSD);
            }
            apply(&fc, &d);

            // Antworten des Bildschirms in jedem fünften Schritt zufällig
            if step % 5 == 0 {
                let answers = (rng.next_u32() % 16) as u8;
                set_answers(&fc, answers);
                screen.answers = answers;
            }

            // Menü auf/zu
            if let Some(at) = grab_at {
                if step == at {
                    grab(&fc, &mut screen);
                    grabbed_seen = true;
                } else if step == at + 20 {
                    release(&fc, &mut screen);
                }
            }

            // Werte für Rust neu lesen, damit beide dasselbe sehen;
            // random_totals verändert den C-Zustand, darum zuerst aufrufen
            let totals = random_totals(&fc, &mut rng);
            let v = values(&fc);
            let input = osd_input(&cfg, &d, &v);
            let limits = read_limits(&fc, &cfg, &v);
            let positions_ref = &cfg.get::<OsdElementConfig>().item_pos;
            let frame = Frame {
                input: &input,
                totals: &totals,
                limits: &limits,
                positions: positions_ref,
                version: "2026.12.2",
            };

            // Scheduler-Merkmale zurücksetzen, wie vor einem Task-Aufruf
            reset_scheduler(&fc);
            fc.set_time(now); // das Öffnen des Menüs hat die Uhr in C weitergestellt

            // due: C und Rust
            let c_due = c_update_check(&fc, now_us);
            let r_due = osd.due(&screen, framerate_hz, now_us);
            assert_eq!(r_due, c_due, "{what}: due");
            if c_due {
                // update: C und Rust
                let micros = {
                    let clock = clock.clone();
                    move || clock.get()
                };
                c_update(&fc, now_us);
                let plan = osd.update(&mut screen, &frame, now_us, &micros);
                compare_plan(&fc, &plan, &what);
                assert_eq!(clock.get(), fc.time() as u32, "{what}: Zugriffe");
                if osd.state() == State::Prearm {
                    prearm_seen = true;
                }
            }

            // Zustand vergleichen
            let r_state = osd.state() as u8;
            let c_state_val = c_state(&fc);
            assert_eq!(
                r_state,
                c_state_val,
                "{what}: Zustand (Rust {:?}, C {})",
                osd.state(),
                c_state_val
            );
            compare_screen(&fc, &mut screen, &what);
        }
    }
    assert!(prearm_seen, "nie die Seite vor dem Start erreicht");
    assert!(grabbed_seen, "nie ein offenes Menü gehabt");
    assert!(osd_switch_seen, "nie den OSD-Schalter gehabt");
}

/// Nur Rust: `framerate_hz` 0 darf nicht abbrechen (wie 1).
#[test]
fn framerate_zero() {
    let cfg = bf_oracle_fc::flight::test_config();
    let d = FlightData::default();
    let v = Values::default();
    let input = osd_input(&cfg, &d, &v);
    let totals = Totals::default();
    let limits = Limits::default();
    let positions = [0u16; item::COUNT];
    let frame = Frame {
        input: &input,
        totals: &totals,
        limits: &limits,
        positions: &positions,
        version: "2026.12.2",
    };

    let mut screen = TestScreen::new();
    let clock = Rc::new(Cell::new(0u32));
    screen.now = clock.clone();
    let mut osd = Osd::new(false, 0);

    // Init abschliessen
    clock.set(1_000_000);
    let micros = {
        let clock = clock.clone();
        move || clock.get()
    };
    let _plan = osd.update(&mut screen, &frame, 1_000_000, &micros);
    assert_eq!(osd.state(), State::Commit, "Init muss zu Commit gehen");

    // Bis Idle durchlaufen
    for _ in 0..20 {
        let now = clock.get().wrapping_add(1000);
        clock.set(now);
        if osd.due(&screen, 0, now) {
            osd.update(&mut screen, &frame, now, &micros);
        }
        if osd.state() == State::Idle {
            break;
        }
    }
    assert_eq!(osd.state(), State::Idle, "muss Idle erreichen");

    // due mit framerate_hz 0 muss wie 1 arbeiten (Intervall 1 s)
    let now = clock.get().wrapping_add(2_000_000);
    clock.set(now);
    assert!(osd.due(&screen, 0, now), "due mit framerate_hz 0 nach 2 s");
    assert_eq!(osd.state(), State::Check, "due muss zu Check wechseln");
}

/// Nur Rust: Das nächste Bild ist erst nach dem Termin fällig, nicht genau dann, und verpasste
/// Termine werden übersprungen. C: `osdUpdateCheck`
#[test]
fn due_times() {
    let cfg = bf_oracle_fc::flight::test_config();
    let (d, v) = (FlightData::default(), Values::default());
    let input = osd_input(&cfg, &d, &v);
    let frame = Frame {
        input: &input,
        totals: &Totals::default(),
        limits: &Limits::default(),
        positions: &[0u16; item::COUNT],
        version: "2026.12.2",
    };
    let mut screen = TestScreen::new();
    let mut osd = Osd::new(false, 100);
    let mut idle_then_due = |now: u32| {
        while osd.state() != State::Idle {
            osd.update(&mut screen, &frame, now, &|| now);
        }
        osd.due(&screen, 100, now)
    };
    // Erster Termin sofort, der nächste 10 ms danach
    assert!(idle_then_due(1_000_000));
    assert!(!idle_then_due(1_010_000), "genau zum Termin noch nicht");
    assert!(idle_then_due(1_010_001));
    // Der Termin liegt jetzt bei 1_020_000; drei Bilder verpasst, weiter bei 1_050_000
    assert!(idle_then_due(1_050_000));
    assert!(!idle_then_due(1_050_000));
    assert!(idle_then_due(1_050_001));
    assert!(!idle_then_due(1_060_000));
}

/// Nur Rust: die Uhr über den Überlauf laufen lassen.
#[test]
fn clock_overflow() {
    let cfg = bf_oracle_fc::flight::test_config();
    let d = FlightData::default();
    let v = Values::default();
    let input = osd_input(&cfg, &d, &v);
    let totals = Totals::default();
    let limits = Limits::default();
    let positions = [0u16; item::COUNT];
    let frame = Frame {
        input: &input,
        totals: &totals,
        limits: &limits,
        positions: &positions,
        version: "2026.12.2",
    };

    let mut screen = TestScreen::new();
    let clock = Rc::new(Cell::new(0u32));
    screen.now = clock.clone();
    let mut osd = Osd::new(false, 30);
    let micros = {
        let clock = clock.clone();
        move || clock.get()
    };

    // Start nahe am Überlauf
    let start = u32::MAX - 500_000;
    clock.set(start);
    osd.update(&mut screen, &frame, start, &micros);

    // Über den Überlauf hinweg Schritte machen
    let mut now = start;
    for _ in 0..50 {
        now = now.wrapping_add(100_000);
        clock.set(now);
        if osd.due(&screen, 30, now) {
            osd.update(&mut screen, &frame, now, &micros);
        }
    }
    // Der Automat muss weiterlaufen, nicht einfrieren
    assert_ne!(osd.state(), State::Init, "nach Überlauf nicht mehr in Init");
}
