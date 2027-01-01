// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den OSD-Ablauf (`bf_io::osd::session`) mit dem C-Original: Startbild,
//! `ARMED` beim Scharfschalten, die Statistik nach dem Flug und die Zeiten, die
//! einige Elemente anzeigen.
mod common;
use common::osd::*;

use bf_config::gen_pg::{OsdConfig, OsdElementConfig};
use bf_config::pg::Config;
use bf_io::data::{arming_flag, FlightData};
use bf_io::osd::session::Session;
use bf_io::osd::{item, stat, Totals, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};
use std::ffi::c_void;

/// C: `FEATURE_ESC_SENSOR` (src/main/config/feature.h). Bleibt in den Szenen aus,
/// denn ohne `bf_osd_apply` wäre `osdEscDataCombined` in C NULL und `osdUpdateStats`
/// würde darauf zugreifen.
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// Schalter. C: src/main/fc/rc_modes.h (`boxId_e`)
const BOX_OSD: u8 = 18;
const BOX_CRASHFLIP: u8 = 31;

/// Statistik-Zeilen, die der C-Vergleichsbau nicht zeichnet (`USE_BLACKBOX` und
/// `USE_GPS_LAP_TIMER` sind dort aus, siehe `osd_statistics` in c_side.rs). Rust
/// zeigt sie (T-1350), darum bleiben ihre Bits in `enabled_stats` aus.
const OHNE_C: u32 = (1 << stat::BLACKBOX)
    | (1 << stat::BLACKBOX_NUMBER)
    | (1 << stat::BEST_3_CONSEC_LAPS)
    | (1 << stat::BEST_LAP);

/// C: `statistic_t` (src/main/osd/osd.h:435). Die Felder sind in C schmaler als in
/// `Stats`; die Szenen bleiben in den C-Grenzen (Strom unter 327 A, Entfernung unter
/// 32768 m), darum stimmen die Werte überein.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CStats {
    armed_time: u32,
    max_speed: i16,
    min_voltage: i16,
    end_voltage: u16,
    max_current: i16,
    min_rssi: u8,
    max_altitude: i32,
    max_distance: i16,
    max_g_force: f32,
    max_esc_temp_ix: i16,
    max_esc_temp: i16,
    max_esc_rpm: i32,
    min_link_quality: u16,
    min_rssi_dbm: i16,
    min_rsnr: i16,
}

const _: () = assert!(core::mem::size_of::<CStats>() == 44);

/// Zeichen des C-Bildschirms; `bf_screen_cells` hält 2 mal 32 mal 64 Byte bereit (platform.c).
type Cells = *const [[[u8; 64]; 32]; 2];

fn screen_cells(fc: &Fc) -> Cells {
    // SAFETY: Signatur aus platform.c.
    unsafe { fc.func::<extern "C" fn() -> Cells>("bf_screen_cells")() }
}

/// Lage wie `OSD_POS(x, y)` (src/main/osd/osd.h:89), dazu Profilbits und Darstellung.
fn pos(x: u8, y: u8, kind: u8, profile_bits: u8) -> u16 {
    (u16::from(x) & 31)
        | ((u16::from(x) << 5) & (1 << 10))
        | ((u16::from(y) & 31) << 5)
        | (u16::from(profile_bits & 7) << 11)
        | (u16::from(kind & 3) << 14)
}

/// Das gewählte Profil muss in C auch global stehen (`osdProfile`), sonst benutzt
/// `osdElementVisible` dort den Stand vom Start. C: `setOsdProfile` (osd.c:304)
fn set_profile(fc: &Fc, cfg: &Config) {
    let profile = cfg.get::<OsdConfig>().osdProfileIndex;
    // SAFETY: `static void setOsdProfile(uint8_t)` (osd.c:304).
    unsafe { fc.func::<extern "C" fn(u8)>("osd.c:setOsdProfile")(profile) };
}

/// C: `resumeRefreshAt` (osd.c:152), 0 = keine Pause.
fn c_resume(fc: &Fc) -> u32 {
    fc.read("resumeRefreshAt")
}

/// Zahl der Statistik-Zeilen in C. C: `osdStatsRenderingState` (osd.c:1108)
fn c_row_count(fc: &Fc) -> u8 {
    let state: [u8; 3] = fc.read("osd.c:osdStatsRenderingState");
    state[2]
}

/// Bildschirm und Aufrufprotokoll mit C vergleichen.
fn compare_screen(fc: &Fc, cells: Cells, screen: &mut TestScreen, what: &str) {
    // SAFETY: `cells` zeigt auf den statischen Bildschirm desselben Fc.
    let c = unsafe { &*cells };
    for (y, (row0, row1)) in c[0].iter().zip(c[1].iter()).enumerate().take(20) {
        for (x, (&ch0, &ch1)) in row0.iter().zip(row1.iter()).enumerate().take(53) {
            let at = y * 53 + x;
            assert_eq!(screen.cells[at], (ch0, ch1), "{what}: Zelle {x},{y}");
        }
    }
    assert_eq!(screen.take_calls(), take_calls(fc), "{what}: Aufrufe");
}

/// Die fünf Werte aus `export` gegen `bf_osd_read` vergleichen.
fn compare_export(fc: &Fc, session: &Session, what: &str) {
    let mut e = Values::default();
    session.export(&mut e);
    let v = values(fc);
    assert_eq!(e.fly_time_us, v.fly_time_us, "{what}: fly_time_us");
    assert_eq!(e.launch_time_us, v.launch_time_us, "{what}: launch_time_us");
    assert_eq!(e.armed_time_us, v.armed_time_us, "{what}: armed_time_us");
    assert_eq!(e.g_force.to_bits(), v.g_force.to_bits(), "{what}: g_force");
    assert_eq!(e.aux_value, v.aux_value, "{what}: aux_value");
}

/// Die Felder von `osd.c:stats` gegen `Stats` vergleichen.
fn compare_stats(fc: &Fc, session: &Session, what: &str) {
    let c: CStats = fc.read("osd.c:stats");
    let rust = session.stats();
    assert_eq!(c.armed_time, rust.armed_time_us, "{what}: armed_time");
    assert_eq!(i32::from(c.max_speed), rust.max_speed, "{what}: max_speed");
    assert_eq!(
        i32::from(c.min_voltage),
        rust.min_voltage,
        "{what}: min_voltage"
    );
    assert_eq!(c.end_voltage, rust.end_voltage, "{what}: end_voltage");
    assert_eq!(
        i32::from(c.max_current),
        rust.max_current,
        "{what}: max_current"
    );
    assert_eq!(c.min_rssi, rust.min_rssi, "{what}: min_rssi");
    assert_eq!(c.max_altitude, rust.max_altitude, "{what}: max_altitude");
    assert_eq!(
        i32::from(c.max_distance),
        i32::from(rust.max_distance),
        "{what}: max_distance"
    );
    assert_eq!(
        c.max_g_force.to_bits(),
        rust.max_g_force.to_bits(),
        "{what}: max_g_force"
    );
    assert_eq!(
        c.max_esc_temp_ix, rust.max_esc_temp_ix,
        "{what}: max_esc_temp_ix"
    );
    assert_eq!(c.max_esc_temp, rust.max_esc_temp, "{what}: max_esc_temp");
    assert_eq!(c.max_esc_rpm, rust.max_esc_rpm, "{what}: max_esc_rpm");
    assert_eq!(
        c.min_link_quality, rust.min_link_quality,
        "{what}: min_link_quality"
    );
    assert_eq!(c.min_rssi_dbm, rust.min_rssi_dbm, "{what}: min_rssi_dbm");
    assert_eq!(c.min_rsnr, rust.min_rsnr, "{what}: min_rsnr");
}

/// Bildschirm in C leeren und das Aufrufprotokoll leeren; zurück kommt ein
/// frischer, leerer Bildschirm für Rust.
fn fresh_screen(fc: &Fc) -> TestScreen {
    // SAFETY: `void bf_screen_clear(void)` (platform.c).
    unsafe { fc.func::<extern "C" fn()>("bf_screen_clear")() };
    let _ = take_calls(fc);
    TestScreen::new()
}

fn screen_port(fc: &Fc) -> *mut c_void {
    // SAFETY: Signatur aus platform.c.
    unsafe { fc.func::<extern "C" fn() -> *mut c_void>("bf_screen_port")() }
}

/// C: `displayGrab` (src/main/drivers/display.c:52) — löscht den Bildschirm mit
/// WAIT; das spiegelt der Test auf der Rust-Seite, damit beide gleich bleiben.
fn grab(fc: &Fc, screen: &mut TestScreen) {
    // SAFETY: `void displayGrab(displayPort_t *)` (display.c:52).
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("displayGrab")(screen_port(fc)) };
    screen.grabbed = true;
    screen.cells.fill((b' ', 0));
    screen.calls.push('w');
}

/// C: `displayRelease` (src/main/drivers/display.c:59)
fn release(fc: &Fc, screen: &mut TestScreen) {
    // SAFETY: `void displayRelease(displayPort_t *)` (display.c:59).
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("displayRelease")(screen_port(fc)) };
    screen.grabbed = false;
}

/// Startbild beider Seiten zeichnen und vergleichen. `session` muss zu dem
/// Zustand passen, den C beim Initialisieren hat (`armState = ARMING_FLAG(ARMED)`).
fn draw_start_screen(
    fc: &Fc,
    cfg: &Config,
    screen: &mut TestScreen,
    session: &mut Session,
    d: &FlightData,
    now_us: u32,
    what: &str,
) {
    fc.set_time(u64::from(now_us));
    apply(fc, d);
    let v = values(fc);
    let input = osd_input(cfg, d, &v);
    // C: die Darstellung 0 für das Datum (F-080), dann initialisieren
    // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`.
    unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(0) };
    fc.call("osd.c:osdCompleteInitialization");
    session.start_screen(screen, &input, "2026.12.2", now_us);
    compare_screen(fc, screen_cells(fc), screen, what);
    assert_eq!(
        c_resume(fc),
        now_us.wrapping_add(4_000_000),
        "{what}: Pause nach dem Startbild"
    );
    assert!(session.paused(), "{what}: Pause nach dem Startbild");
}

/// Startbild: Logo, Version, Hilfe und Datum wie in C, danach 4 s Pause.
#[test]
fn start_screen() {
    let (fc, mut cfg) = boot_osd(|_| {});
    set_osd(&fc, &mut cfg, |c| c.osdProfileIndex = 1);
    set_profile(&fc, &cfg);
    let mut screen = fresh_screen(&fc);
    let mut rng = Rng::new(1352);
    let mut d = random_data(&mut rng);
    d.arming_flags = 0; // unscharf beim Start
    let mut session = Session::new(d.armed());
    // Uhr gestellt auf einen Tag vor 2038 (sichere Zone, siehe F-095)
    fc.write("time.c:started", 1_582_934_400_000i64); // 2020-02-29 12:00:00 UTC
    draw_start_screen(
        &fc,
        &cfg,
        &mut screen,
        &mut session,
        &d,
        1_500_000_000,
        "Startbild",
    );

    // Die Version aus C steht in Zeile 10 (Mitte). C rechnet die Spalte als
    // midCol + 12 - (Länge mit NUL) = 26 + 12 - 11 = 27; die Aufgabe nennt 26,
    // gemessen an C steht sie ab Spalte 27.
    let row: Vec<u8> = (0..53).map(|x| fc.screen_cell(x, 10).0).collect();
    let text = String::from_utf8_lossy(&row);
    let col = text.find("V2026.12.2").expect("Version in Zeile 10");
    assert_eq!(col, 27, "Spalte der Version: {text}");
}

/// 500 Abläufe mit je 60 Schritten: scharf und unscharf, Zeitsprünge von 1 ms bis
/// 2 s, zufällige Schalter und Gas, `logo_on_arming` 0..2, Statistik mit
/// zufälligen `enabled_stats` (mal höchstens 18 Zeilen, mal mehr als 20). Nach
/// jedem Schritt werden Rückgabewerte, Zellen, Aufrufe, die Statistik und die
/// fünf Werte aus `export` gegen C verglichen.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1352);
    let (fc, mut cfg) = boot_osd(|_| {});
    // DShot-Telemetrie bleibt aus, wie die Vorgabe der Szenen.
    fc.write("useDshotTelemetry", false);
    let cells = screen_cells(&fc);
    let mut screen = fresh_screen(&fc);

    // Startbild einmal, wie beim Einschalten; danach läuft der Zustand weiter,
    // wie die statischen Variablen in C.
    set_osd(&fc, &mut cfg, |c| {
        c.osdProfileIndex = 1;
        c.enabled_stats = 0;
    });
    set_profile(&fc, &cfg);
    let mut d = random_data(&mut rng);
    d.arming_flags = 0;
    fc.write("time.c:started", 1_582_934_400_000i64);
    let mut session = Session::new(d.armed());
    draw_start_screen(
        &fc,
        &cfg,
        &mut screen,
        &mut session,
        &d,
        1_000_000,
        "Startbild",
    );

    const FLIGHTS: u32 = 500;
    const STEPS: u32 = 60;
    let mut label_seen = false;
    let mut full_seen = false;
    let mut now: u64;

    for flight in 0..FLIGHTS {
        // Neue Einstellungen: mal wenige, mal mehr als 20 Statistik-Zeilen
        set_osd(&fc, &mut cfg, |c| {
            let mut r = Rng::new(flight.wrapping_add(1));
            random_osd_config(&mut r, c);
            c.logo_on_arming = (r.next_u32() % 3) as u8;
            c.logo_on_arming_duration = (r.next_u32() % 40) as u8;
            c.arming_logo = (r.next_u32() % 4) as u8;
            let density = if flight % 2 == 0 { 25 } else { 100 };
            let mut bits = 0u32;
            for s in 0..stat::COUNT as u32 {
                if r.next_u32() % 100 < density {
                    bits |= 1 << s;
                }
            }
            c.enabled_stats = bits & !OHNE_C;
        });
        set_profile(&fc, &cfg);
        // Neue zufällige Lagen
        let mut positions = [0u16; item::COUNT];
        for p in positions.iter_mut() {
            *p = pos(
                (rng.next_u32() % 53) as u8,
                (rng.next_u32() % 20) as u8,
                (rng.next_u32() % 4) as u8,
                (rng.next_u32() % 8) as u8,
            );
        }
        set_elements(&fc, &mut cfg, |e| e.item_pos = positions);
        // Flugphase: scharf zwischen arm_start und arm_end; der erste Schritt
        // ist immer unscharf, damit die Uhr am Fluganfang zurückgestellt
        // werden kann, ohne dass eine negative Zeitdifferenz in die Flugzeit
        // läuft. Die Zeiten bleiben weit unter dem Überlauf.
        let arm_start = 1 + rng.next_u32() % STEPS;
        let arm_end = arm_start + rng.next_u32() % (STEPS - arm_start + 1);
        now = 10_000_000;

        for step in 0..STEPS {
            let what = format!("Flug {flight}, Schritt {step}");
            // Zeitsprung von 1 ms bis 2 s
            now += 1_000 + u64::from(rng.next_u32() % 1_999_000);
            let now_us = now as u32;
            fc.set_time(now);

            // Szene: Flugzustand in C und für Rust
            let mut d = random_data(&mut rng);
            d.features &= !FEATURE_ESC_SENSOR;
            d.esc.enabled = 0;
            // In den C-Grenzen bleiben: Entfernung unter 32768 m (F-078)
            d.gps.distance_to_home = d.gps.distance_to_home.min(32_767);
            let armed = step >= arm_start && step < arm_end;
            d.arming_flags = (d.arming_flags & !arming_flag::ARMED) | u8::from(armed);
            if armed {
                d.arming_flags |= arming_flag::WAS_EVER_ARMED;
            }
            // Schalter dazumischen
            if rng.next_u32().is_multiple_of(4) {
                d.boxes |= 1 << BOX_OSD;
            } else {
                d.boxes &= !(1 << BOX_OSD);
            }
            if rng.next_u32().is_multiple_of(4) {
                d.boxes |= 1 << BOX_CRASHFLIP;
            } else {
                d.boxes &= !(1 << BOX_CRASHFLIP);
            }
            apply(&fc, &d);

            // Übrige Eingaben, die nicht in `FlightData` stehen
            fc.write(
                "core.c:launchControlState",
                u8::from(rng.next_u32().is_multiple_of(4)),
            );
            fc.write(
                "core.c:crashFlipModeActive",
                rng.next_u32().is_multiple_of(4),
            );
            // Uhr: manchmal nicht gestellt, sonst in der sicheren Zone vor 2038
            let started: i64 = if rng.next_u32().is_multiple_of(4) {
                0
            } else {
                1_460_000_000_000 + i64::from(rng.next_u32() % 500_000_000) * 1000
            };
            fc.write("time.c:started", started);
            fc.write("GPS_distanceFlownInCm", rng.next_u32() % 100_000_000);
            fc.write("battery.c:wattHoursDrawn", rng.f32_range(0.0, 200.0));
            fc.write("rx.c:rssiDbm", (rng.next_u32() % 131) as i16 - 130);
            fc.write("rx.c:rsnr", (rng.next_u32() % 51) as i16 - 30);
            fc.write("rx.c:linkQuality", (rng.next_u32() % 1024) as u16);

            let totals = random_totals(&fc, &mut rng);
            let v = values(&fc);
            let input = osd_input(&cfg, &d, &v);
            let positions = &cfg.get::<OsdElementConfig>().item_pos;

            // Schritt 1
            // SAFETY: `bool osdProcessStats1(timeUs_t)` (osd.c:1261), im
            // Vergleichsbau global (STATIC_UNIT_TESTED).
            let c1 = unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(now_us) };
            let r1 = session.step1(&mut screen, positions, &input, &totals, now_us);
            assert_eq!(r1, c1, "{what}: Rückgabe von step1");
            compare_screen(&fc, cells, &mut screen, &what);
            compare_export(&fc, &session, &what);
            compare_stats(&fc, &session, &what);
            assert_eq!(
                session.paused(),
                c_resume(&fc) != 0,
                "{what}: Pause nach step1"
            );

            // Statistik zeichnen, so lange C nicht fertig ist
            if c1 {
                // C liest während des Zeichnens live; die Eingaben neu lesen
                let v = values(&fc);
                let input = osd_input(&cfg, &d, &v);
                // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`.
                unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(0) };
                let mut n = 0u32;
                loop {
                    n += 1;
                    assert!(n <= 100, "{what}: mehr als 100 refresh-Schritte");
                    // SAFETY: `static bool osdRefreshStats(void)` (osd.c:1180).
                    let c_done =
                        unsafe { fc.func::<extern "C" fn() -> bool>("osd.c:osdRefreshStats")() };
                    let r_done = session.refresh(&mut screen, &input, &totals);
                    assert_eq!(r_done, c_done, "{what}: Rückgabe von refresh {n}");
                    compare_screen(&fc, cells, &mut screen, &what);
                    if c_done {
                        break;
                    }
                }
                let rows = c_row_count(&fc);
                if rows > 0 && rows < 20 {
                    label_seen = true;
                }
                if rows == 20 {
                    full_seen = true;
                }
            }

            // Schritt 2
            let resume_before = c_resume(&fc);
            // SAFETY: `static void osdProcessStats2(timeUs_t)` (osd.c:1338).
            unsafe { fc.func::<extern "C" fn(u32)>("osd.c:osdProcessStats2")(now_us) };
            let r2 = session.step2(&mut screen, &input, now_us);
            let resume_after = c_resume(&fc);
            // `true` genau dann, wenn die Pause in diesem Schritt zu Ende ging
            assert_eq!(
                r2,
                resume_before != 0 && resume_after == 0,
                "{what}: Rückgabe von step2"
            );
            compare_screen(&fc, cells, &mut screen, &what);
            compare_export(&fc, &session, &what);
            assert_eq!(
                session.paused(),
                resume_after != 0,
                "{what}: Pause nach step2"
            );

            // Schritt 3
            fc.call("osd.c:osdProcessStats3");
            session.step3(positions, &input, &totals);
            compare_screen(&fc, cells, &mut screen, &what);
            compare_export(&fc, &session, &what);
            compare_stats(&fc, &session, &what);
        }
    }
    // Beide Arten der Statistik müssen vorgekommen sein: mit Überschrift und
    // zentriert (weniger Zeilen als Bildschirmzeilen) und randvoll ohne.
    assert!(label_seen, "nie eine Statistik mit Überschrift");
    assert!(full_seen, "nie eine randvolle Statistik ohne Überschrift");
}

/// Gesperrter Bildschirm: `displayGrab` lässt C die Statistik abschalten und die
/// Pause beenden; nach `displayRelease` läuft alles normal weiter.
#[test]
fn grabbed_screen() {
    let mut rng = Rng::new(1353);
    let (fc, mut cfg) = boot_osd(|_| {});
    fc.write("useDshotTelemetry", false);
    set_osd(&fc, &mut cfg, |c| {
        c.osdProfileIndex = 1;
        c.enabled_stats = 1 << stat::MIN_RSSI;
        c.logo_on_arming = 0;
    });
    set_profile(&fc, &cfg);
    // Keine Elemente sichtbar, damit die Bedingungen eindeutig sind
    let positions = [0u16; item::COUNT];
    set_elements(&fc, &mut cfg, |e| e.item_pos = positions);
    let cells = screen_cells(&fc);
    let mut screen = fresh_screen(&fc);
    let mut now: u64 = 1_000_000;

    let mut d = random_data(&mut rng);
    d.arming_flags = 0;
    let mut session = Session::new(d.armed());
    draw_start_screen(
        &fc,
        &cfg,
        &mut screen,
        &mut session,
        &d,
        now as u32,
        "Startbild",
    );

    // Scharf schalten: `ARMED` erscheint, die Pause läuft
    now += 5_000_000;
    d.arming_flags = arming_flag::ARMED | arming_flag::WAS_EVER_ARMED;
    let totals = random_totals(&fc, &mut rng);
    {
        fc.set_time(now);
        apply(&fc, &d);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let positions = &cfg.get::<OsdElementConfig>().item_pos;
        // SAFETY: `bool osdProcessStats1(timeUs_t)` (osd.c:1261).
        let c1 = unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(now as u32) };
        let r1 = session.step1(&mut screen, positions, &input, &totals, now as u32);
        assert_eq!(r1, c1, "scharf: Rückgabe von step1");
        compare_screen(&fc, cells, &mut screen, "scharf");
        compare_export(&fc, &session, "scharf");
        assert!(session.paused(), "scharf: Pause läuft");
    }

    // Entschärfen: die Statistik wird eingeschaltet und gezeichnet
    now += 1_000_000;
    d.arming_flags = arming_flag::WAS_EVER_ARMED;
    {
        fc.set_time(now);
        apply(&fc, &d);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let positions = &cfg.get::<OsdElementConfig>().item_pos;
        // SAFETY: `bool osdProcessStats1(timeUs_t)` (osd.c:1261).
        let c1 = unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(now as u32) };
        let r1 = session.step1(&mut screen, positions, &input, &totals, now as u32);
        assert_eq!(r1, c1, "entschärft: Rückgabe von step1");
        assert!(c1, "entschärft: Statistik ist fällig");
        compare_screen(&fc, cells, &mut screen, "entschärft");
        // Die Statistik zeichnen
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`.
        unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(0) };
        loop {
            // SAFETY: `static bool osdRefreshStats(void)` (osd.c:1180).
            let c_done = unsafe { fc.func::<extern "C" fn() -> bool>("osd.c:osdRefreshStats")() };
            let r_done = session.refresh(&mut screen, &input, &totals);
            assert_eq!(r_done, c_done, "entschärft: Rückgabe von refresh");
            compare_screen(&fc, cells, &mut screen, "entschärft");
            if c_done {
                break;
            }
        }
        compare_export(&fc, &session, "entschärft");
        assert!(session.paused(), "entschärft: Pause läuft (60 s)");
    }

    // Bildschirm sperren; `displayGrab` löscht ihn mit WAIT
    grab(&fc, &mut screen);

    // Nächster Schritt: C sieht den gesperrten Bildschirm und schaltet ab
    now += 1_000_000;
    {
        fc.set_time(now);
        apply(&fc, &d);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let positions = &cfg.get::<OsdElementConfig>().item_pos;
        // SAFETY: `bool osdProcessStats1(timeUs_t)` (osd.c:1261).
        let c1 = unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(now as u32) };
        let r1 = session.step1(&mut screen, positions, &input, &totals, now as u32);
        assert_eq!(r1, c1, "gesperrt: Rückgabe von step1");
        assert!(!c1, "gesperrt: keine Statistik");
        compare_screen(&fc, cells, &mut screen, "gesperrt");
        compare_export(&fc, &session, "gesperrt");
        let mut e = Values::default();
        session.export(&mut e);
        assert_eq!(e.armed_time_us, 0, "gesperrt: armed_time ist 0");
        assert!(!session.paused(), "gesperrt: Pause ist beendet");
        assert_eq!(c_resume(&fc), 0, "gesperrt: Pause ist in C beendet");
    }

    // Freigeben und normal weiterlaufen
    release(&fc, &mut screen);
    now += 1_000_000;
    {
        fc.set_time(now);
        apply(&fc, &d);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let positions = &cfg.get::<OsdElementConfig>().item_pos;
        // SAFETY: `bool osdProcessStats1(timeUs_t)` (osd.c:1261).
        let c1 = unsafe { fc.func::<extern "C" fn(u32) -> bool>("osdProcessStats1")(now as u32) };
        let r1 = session.step1(&mut screen, positions, &input, &totals, now as u32);
        assert_eq!(r1, c1, "frei: Rückgabe von step1");
        compare_screen(&fc, cells, &mut screen, "frei");
        compare_export(&fc, &session, "frei");
        // SAFETY: `static void osdProcessStats2(timeUs_t)` (osd.c:1338).
        unsafe { fc.func::<extern "C" fn(u32)>("osd.c:osdProcessStats2")(now as u32) };
        let r2 = session.step2(&mut screen, &input, now as u32);
        assert!(!r2, "frei: keine Pause mehr");
        compare_screen(&fc, cells, &mut screen, "frei");
        fc.call("osd.c:osdProcessStats3");
        session.step3(positions, &input, &totals);
        compare_screen(&fc, cells, &mut screen, "frei");
        compare_export(&fc, &session, "frei");
    }
}

/// F-082: Nach dem Überlauf der Uhr dürfen der AUX-Wert und die Statistik nicht
/// stehen bleiben. Nur in Rust geprüft, denn C vergleicht dort ohne Vorzeichen
/// und friert bis zum nächsten Überlauf ein.
#[test]
fn overflow_f082() {
    let mut cfg = test_config();
    {
        let c = cfg.get_mut::<OsdConfig>();
        c.aux_channel = 1;
        c.aux_scale = 200;
        c.osdProfileIndex = 1;
    }
    let totals = Totals::default();
    let mut screen = TestScreen::new();
    let v = Values {
        osd_profile: 1,
        ..Default::default()
    };

    // AUX-Wert: Element sichtbar für Profil 1, Kanal 4 (aux_channel 1 + 3)
    let mut positions = [0u16; item::COUNT];
    positions[usize::from(item::AUX_VALUE)] = 1 << 11; // C: OSD_PROFILE_1_FLAG
    let mut d = FlightData::default();
    d.rc_data[4] = 0.5;
    let input = osd_input(&cfg, &d, &v);
    let mut session = Session::new(false);
    // Erster Aufruf nahe am Überlauf: immer fällig
    let t0 = u32::MAX - 2_000_000;
    session.step1(&mut screen, &positions, &input, &totals, t0);
    let mut e = Values::default();
    session.export(&mut e);
    // scaleRangef(0.5, -1, 1, 0, 200) = 150
    assert_eq!(e.aux_value, 150, "AUX-Wert vor dem Überlauf");

    // Nach dem Überlauf ist der nächste Termin wieder fällig; C bliebe stehen
    d.rc_data[4] = -0.5;
    let input = osd_input(&cfg, &d, &v);
    let t1 = t0.wrapping_add(3_000_000);
    session.step1(&mut screen, &positions, &input, &totals, t1);
    session.export(&mut e);
    // scaleRangef(-0.5, -1, 1, 0, 200) = 50
    assert_eq!(e.aux_value, 50, "AUX-Wert nach dem Überlauf");

    // Statistik: nach dem Überlauf wieder fällig
    cfg.get_mut::<OsdConfig>().enabled_stats = 1 << stat::MIN_RSSI;
    let d = FlightData::default(); // unscharf, keine Schalter
    let input = osd_input(&cfg, &d, &v);
    let positions = [0u16; item::COUNT]; // keine Elemente sichtbar
    let mut session = Session::new(true); // war scharf
    let r = session.step1(&mut screen, &positions, &input, &totals, t0);
    assert!(r, "Statistik beim Entschärfen fällig");
    let r = session.step1(&mut screen, &positions, &input, &totals, t1);
    assert!(r, "Statistik nach dem Überlauf wieder fällig");
}
