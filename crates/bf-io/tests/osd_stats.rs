// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Statistik nach dem Flug (`bf_io::osd::stats`) mit dem C-Original:
//! die Höchst- und Tiefstwerte über den Flug und die Zeilen, die daraus entstehen.
mod common;
use common::osd::*;

use bf_config::gen_pg::OsdConfig;
use bf_io::data::{state_flag, FlightData};
use bf_io::osd::stats::{line, Line, Stats};
use bf_io::osd::{stat, Clock, Input, LapTimer, Totals, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};

/// Zeile, in der C die Statistik zum Vergleich zeichnet.
const ROW: u8 = 5;

/// C: `statistic_t` (src/main/osd/osd.h:435). Die Felder sind in C schmaler als in [`Stats`];
/// die Zufallsszenen bleiben in den C-Grenzen, die Überläufe sind eigene Tests (F-078, F-081).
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

// Wie in C gelegen (osd.h:435); `max_distance` bei Byte 20, wie tests/c_side.rs liest.
const _: () = assert!(core::mem::offset_of!(CStats, max_altitude) == 16);
const _: () = assert!(core::mem::offset_of!(CStats, max_distance) == 20);
const _: () = assert!(core::mem::offset_of!(CStats, max_g_force) == 24);
const _: () = assert!(core::mem::size_of::<CStats>() == 44);

/// Zeichen des C-Bildschirms; `bf_screen_cells` hält 2 mal 32 mal 64 Byte bereit (platform.c).
type Cells = *const [[[u8; 64]; 32]; 2];

fn screen_cells(fc: &Fc) -> Cells {
    // SAFETY: Signatur aus platform.c.
    unsafe { fc.func::<extern "C" fn() -> Cells>("bf_screen_cells")() }
}

/// Die 53 Zeichen der Zeile `y` des C-Bildschirms.
fn c_row(cells: Cells, y: usize) -> [u8; 53] {
    // SAFETY: `cells` zeigt auf den statischen Bildschirm desselben Fc; `y` ist hier 5.
    unsafe { (&(*cells)[0][y])[..53].try_into().expect("53 Spalten") }
}

/// Erwarteter Inhalt der Zeile für eine [`Line`]: Beschriftung ab Spalte 13, `:` in Spalte 31,
/// Wert ab Spalte 33; das Datum allein ab Spalte 13 (midCol = 53/2 = 26). Wie `dString` in
/// platform.c schneidet der Bildschirm am Spaltenende ab, und spätere Schreibzugriffe
/// überschreiben frühere wie in `osdDisplayStatisticLabel`.
fn expected_row(line: &Line, date: bool) -> [u8; 53] {
    let mut row = [b' '; 53];
    let mut put = |at: usize, text: &[u8]| {
        for (i, &b) in text.iter().enumerate() {
            if let Some(cell) = row.get_mut(at + i) {
                *cell = b;
            }
        }
    };
    if date {
        put(13, line.value.as_bytes());
    } else {
        put(13, line.label.as_bytes());
        put(31, b":");
        put(33, line.value.as_bytes());
    }
    row
}

/// Vergleicht die Zeile `s` zwischen C (`osdDisplayStat`) und Rust ([`line`]); zurück
/// kommt, ob die Zeile gezeigt wird.
fn compare_line(
    fc: &Fc,
    cells: Cells,
    s: u8,
    stats: &Stats,
    input: &Input,
    totals: &Totals,
    what: &str,
) -> bool {
    let rust = line(s, stats, input, totals);
    fc.call("bf_screen_clear");
    // SAFETY: `static bool osdDisplayStat(int, uint8_t)` (osd.c:839).
    let shown = unsafe {
        fc.func::<extern "C" fn(i32, u8) -> bool>("osd.c:osdDisplayStat")(i32::from(s), ROW)
    };
    assert_eq!(shown, rust.is_some(), "{what}: Stat {s} wird angezeigt");
    if let Some(l) = rust {
        assert_eq!(
            c_row(cells, usize::from(ROW)),
            expected_row(&l, s == stat::RTC_DATE_TIME),
            "{what}: Stat {s}"
        );
    }
    rust.is_some()
}

/// Zeilen, die der C-Vergleichsbau nicht zeichnet (siehe `osd_statistics` in c_side.rs);
/// eigene Tests: `blackbox_fixed`, `lap_times_fixed`.
fn without_c(s: u8) -> bool {
    matches!(
        s,
        stat::BLACKBOX | stat::BLACKBOX_NUMBER | stat::BEST_3_CONSEC_LAPS | stat::BEST_LAP
    )
}

/// Vergleicht die Felder von `osd.c:stats` mit [`Stats`].
fn compare_stats(fc: &Fc, rust: &Stats, what: &str) {
    let c: CStats = fc.read("osd.c:stats");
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

/// C: `dateTime_t` (src/main/common/time.h) für den direkten Aufruf von `rtcGetDateTime`.
#[repr(C)]
#[derive(Default)]
struct DateTime {
    year: u16,
    month: u8,
    day: u8,
    hours: u8,
    minutes: u8,
    seconds: u8,
    _pad: u8,
    millis: u16,
}

/// Die UTC-Zeit, wie C sie sieht; `None`, wenn die Uhr nicht steht.
fn utc_now(fc: &Fc) -> Option<DateTime> {
    let mut dt = DateTime::default();
    // SAFETY: Signatur aus common/time.h; `DateTime` entspricht `dateTime_t`.
    let ok = unsafe { fc.func::<extern "C" fn(*mut DateTime) -> bool>("rtcGetDateTime")(&mut dt) };
    ok.then_some(dt)
}

/// C: `rtcIsDateTimeValid` (src/main/common/time.c:125)
fn valid_date(t: &DateTime) -> bool {
    t.year >= 2000
        && (1..=12).contains(&t.month)
        && (1..=31).contains(&t.day)
        && t.hours <= 23
        && t.minutes <= 59
        && t.seconds <= 59
        && t.millis <= 999
}

/// `true`, wenn C für das Datum in Darstellung 0 genau die Felder formatiert, die in
/// `Values.clock` stehen. C formatiert über `dateTimeFormatLocalShort` die UTC-Felder, in
/// `Values.clock` steht die Ortszeit nach `dateTimeUTCToLocal`; dessen 32-Bit-Rechnung läuft
/// ab 2038 über (C-Fund, siehe `clock_fixed_times` in osd_labels.rs). Außerhalb dieser Zone
/// ist die C-Ausgabe aus `Values.clock` nicht ableitbar; die Datumzeile wird dort nicht
/// gegen C verglichen, sondern im Test `date_fixed` geprüft (C-FIX(F-080)).
fn clock_zone(fc: &Fc, clock: &Clock) -> bool {
    let Some(utc) = utc_now(fc) else {
        // Uhr nicht gestellt: beide Seiten schreiben "NO RTC".
        return true;
    };
    valid_date(&utc)
        && utc.year == clock.year
        && utc.month == clock.month
        && utc.day == clock.day
        && utc.hours == clock.hours
        && utc.minutes == clock.minutes
        && utc.seconds == clock.seconds
}

/// Zufälliger Flugzustand in C und für Rust (wie [`random_scene`]), aber die Entfernung
/// bleibt unter 32768 m: Darüber läuft C mit `int16_t` über, dort gilt der Wert aus Rust
/// (C-FIX(F-078), Test `distance_beyond_c_limit`).
fn scene(fc: &Fc, rng: &mut Rng) -> (FlightData, Values) {
    let mut d = random_data(rng);
    d.gps.distance_to_home = d.gps.distance_to_home.min(32_767);
    apply(fc, &d);
    let v = random_values(fc, rng);
    (d, v)
}

/// 1000 Flüge mit je 20 Takten, also 20000 Zustände: `osdResetStats` und `osdUpdateStats`
/// gegen [`Stats::reset`] und [`Stats::update`], die Felder von `osd.c:stats` gegen [`Stats`]
/// und jede Zeile gegen `osdDisplayStat`.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1350);
    let (fc, mut cfg) = boot_osd(|_| {});
    // SAFETY: `uint8_t getMotorCount(void)`; muss zu `FlightData::motor_count` passen,
    // das `apply` auf vier Motoren festlegt.
    let motors = unsafe { fc.func::<extern "C" fn() -> u8>("getMotorCount")() };
    assert_eq!(
        motors, 4,
        "getMotorCount muss zu FlightData::motor_count passen"
    );
    let cells = screen_cells(&fc);
    let mut seen = [0u32; stat::COUNT];
    let mut date_compared = 0u32;
    let mut date_skipped = 0u32;
    const FLIGHTS: u32 = 1000;
    const TICKS: u32 = 20;
    for flight in 0..FLIGHTS {
        set_osd(&fc, &mut cfg, |c| {
            let mut r = Rng::new(flight);
            random_osd_config(&mut r, c);
            c.stat_show_cell_value = (r.next_u32() & 1) as u8;
        });
        // Die erste Szene stellt `linkQualitySource` für `osdResetStats`.
        let (_, v) = scene(&fc, &mut rng);
        fc.call("osd.c:osdResetStats");
        let mut stats = Stats::default();
        stats.reset(v.link_source);
        compare_stats(&fc, &stats, &format!("Flug {flight} nach Reset"));
        for tick in 0..TICKS {
            let (d, v) = scene(&fc, &mut rng);
            let totals = random_totals(&fc, &mut rng);
            let input = osd_input(&cfg, &d, &v);
            // Der Shim schreibt `armed_time` bei jedem Szenenwechsel in C; in Rust macht
            // das der Ablauf (T-1352), hier spiegelt der Test den Shim.
            stats.armed_time_us = v.armed_time_us;
            fc.call("osd.c:osdUpdateStats");
            stats.update(&input, &totals, v.g_force);
            // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`; das Datum
            // erscheint in Rust immer in Darstellung 0 (C-FIX(F-080)).
            unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(0) };
            let zone = clock_zone(&fc, &v.clock);
            let what = format!("Flug {flight}, Takt {tick}");
            for s in 0..(stat::COUNT as u8) {
                if without_c(s) {
                    continue;
                }
                if s == stat::RTC_DATE_TIME && !zone {
                    date_skipped += 1;
                    continue;
                }
                if s == stat::RTC_DATE_TIME {
                    date_compared += 1;
                }
                if compare_line(&fc, cells, s, &stats, &input, &totals, &what) {
                    seen[usize::from(s)] += 1;
                }
            }
        }
        compare_stats(&fc, &stats, &format!("Flug {flight} nach {TICKS} Takten"));
    }
    // Jede verglichene Zeile muss mindestens einmal erschienen sein, sonst vergleicht
    // der Test ins Leere; das Datum muss in beiden Zonen vorgekommen sein.
    for (s, &n) in seen.iter().enumerate() {
        if !without_c(s as u8) {
            assert!(n > 0, "Stat {s} wurde nie gezeigt");
        }
    }
    assert!(
        date_compared > 0 && date_skipped > 0,
        "Datum: {date_compared} verglichen, {date_skipped} ausgelassen"
    );
}

/// Flugschreiber-Zeilen ohne C: Der C-Vergleichsbau zeichnet sie nicht (siehe
/// `osd_statistics` in c_side.rs). C: src/main/osd/osd.c:917 (`OSD_STAT_BLACKBOX`)
#[test]
fn blackbox_fixed() {
    let cfg = test_config();
    let d = FlightData::default();
    let stats = Stats::default();
    let check =
        |totals: &Totals, values: &Values, s: u8, expected: Option<(&str, &[u8])>, what: &str| {
            let input = osd_input(&cfg, &d, values);
            match (line(s, &stats, &input, totals), expected) {
                (None, None) => {}
                (Some(got), Some((label, value))) => {
                    assert_eq!(got.label, label, "{what}: Beschriftung");
                    assert_eq!(got.value.as_bytes(), value, "{what}: Wert");
                }
                (got, expected) => panic!("{what}: {got:?} statt {expected:?}"),
            }
        };
    // Nur Gerät 1 (Flash) und 2 (SD-Karte) zeigen die Zeile, 0 und 3 (seriell) nicht.
    for device in [0u8, 3, 4] {
        let totals = Totals {
            log_device: device,
            log_used_percent: 42,
            ..Default::default()
        };
        check(
            &totals,
            &Values::default(),
            stat::BLACKBOX,
            None,
            "Gerät ohne Zeile",
        );
    }
    // "FAULT", wenn das Gerät nicht arbeitet, sonst der belegte Speicher in Prozent.
    let flash = Totals {
        log_device: 1,
        log_used_percent: 42,
        ..Default::default()
    };
    check(
        &flash,
        &Values::default(),
        stat::BLACKBOX,
        Some(("BLACKBOX", b"FAULT")),
        "Flugschreiber defekt",
    );
    let working = Values {
        log_working: 1,
        ..Default::default()
    };
    check(
        &flash,
        &working,
        stat::BLACKBOX,
        Some(("BLACKBOX", b"42%")),
        "Flugschreiber Prozent",
    );
    let sd = Totals {
        log_device: 2,
        log_used_percent: 7,
        ..Default::default()
    };
    check(
        &sd,
        &working,
        stat::BLACKBOX,
        Some(("BLACKBOX", b"7%")),
        "SD-Karte",
    );
    // Die Nummer erscheint nur, wenn sie bekannt ist (>= 0).
    let unknown = Values {
        log_number: -1,
        ..Default::default()
    };
    check(
        &sd,
        &unknown,
        stat::BLACKBOX_NUMBER,
        None,
        "Lognummer unbekannt",
    );
    for (number, text) in [(0, &b"0"[..]), (7, &b"7"[..]), (12345, &b"12345"[..])] {
        let values = Values {
            log_number: number,
            ..Default::default()
        };
        check(
            &sd,
            &values,
            stat::BLACKBOX_NUMBER,
            Some(("BB LOG NUM", text)),
            "Lognummer",
        );
    }
}

/// Rundenzeiten ohne C: Dem C-Vergleichsbau fehlt `USE_GPS_LAP_TIMER` (siehe
/// `osd_statistics` in c_side.rs). C: src/main/osd/osd.c:620 (`printLapTime`)
#[test]
fn lap_times_fixed() {
    let cfg = test_config();
    let d = FlightData::default();
    let v = Values::default();
    let stats = Stats::default();
    let totals = Totals::default();
    let check = |best3: u32, best: u32, s: u8, label: &str, value: &[u8], what: &str| {
        let mut input = osd_input(&cfg, &d, &v);
        input.lap = LapTimer {
            best3,
            best_lap: best,
            previous_lap: 1_000,
            ..Default::default()
        };
        let got = line(s, &stats, &input, &totals).expect("Zeile");
        assert_eq!(got.label, label, "{what}: Beschriftung");
        assert_eq!(got.value.as_bytes(), value, "{what}: Wert");
    };
    // Ohne Wert zeigt C "  -.--".
    check(
        0,
        0,
        stat::BEST_3_CONSEC_LAPS,
        "BEST 3 CON",
        b"  -.--",
        "ohne Wert",
    );
    check(
        0,
        0,
        stat::BEST_LAP,
        "BEST LAP",
        b"  -.--",
        "beste Runde ohne Wert",
    );
    // C rundet mit +5 ms und zeigt "%3u.%02u".
    check(
        12_345,
        0,
        stat::BEST_3_CONSEC_LAPS,
        "BEST 3 CON",
        b" 12.35",
        "12,345 s",
    );
    check(
        5,
        0,
        stat::BEST_3_CONSEC_LAPS,
        "BEST 3 CON",
        b"  0.01",
        "5 ms",
    );
    check(
        99_999,
        0,
        stat::BEST_3_CONSEC_LAPS,
        "BEST 3 CON",
        b"100.00",
        "Rundung",
    );
    check(
        0,
        61_234,
        stat::BEST_LAP,
        "BEST LAP",
        b" 61.23",
        "beste Runde",
    );
}

/// F-078: Die Entfernung bleibt in Rust in `u16` erhalten, wo C mit `int16_t` überläuft
/// und negative Werte speichert. C: src/main/osd/osd.c:756 (`osdUpdateStats`)
#[test]
fn distance_beyond_c_limit() {
    let mut cfg = test_config();
    cfg.get_mut::<OsdConfig>().units = 1; // metrisch
    let mut d = FlightData::default();
    d.features |= 1 << 7; // FEATURE_GPS
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    d.gps.distance_to_home = 40_000; // über dem Bereich von C's int16_t
    let v = Values::default();
    let totals = Totals::default();
    let input = osd_input(&cfg, &d, &v);
    let mut stats = Stats::default();
    stats.reset(0);
    stats.update(&input, &totals, 0.0);
    assert_eq!(stats.max_distance, 40_000, "Entfernung über 32767 m");
    // Ohne GPS-Fix und Home bleibt die Entfernung unangetastet.
    let mut no_fix = d;
    no_fix.state_flags = 0;
    let input = osd_input(&cfg, &no_fix, &v);
    let mut stats = Stats::default();
    stats.reset(0);
    stats.update(&input, &totals, 0.0);
    assert_eq!(stats.max_distance, 0, "ohne GPS-Fix");
    // Die Zeile zeigt den vollen Wert statt des in C übergelaufenen.
    let stats = Stats {
        max_distance: 40_000,
        ..Default::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let got = line(stat::MAX_DISTANCE, &stats, &input, &totals).expect("Zeile");
    assert_eq!(got.label, "MAX DISTANCE", "Beschriftung");
    assert_eq!(got.value.as_bytes(), b"40.0\x7d", "40,0 km");
}

/// F-081: Der Strom bleibt in Rust in `i32` erhalten, wo C mit `int16_t` überläuft.
/// C: src/main/osd/osd.c:690 (`osdUpdateStats`)
#[test]
fn current_beyond_c_limit() {
    let cfg = test_config();
    let mut d = FlightData::default();
    d.battery.amperage = 40_000; // 400 A, über dem Bereich von C's int16_t
    d.battery.amperage_configured = 1;
    let v = Values::default();
    let totals = Totals::default();
    let input = osd_input(&cfg, &d, &v);
    let mut stats = Stats::default();
    stats.reset(0);
    stats.update(&input, &totals, 0.0);
    assert_eq!(stats.max_current, 40_000, "Strom über 327,67 A");
    // Die Zeile zeigt den vollen Wert statt des in C übergelaufenen.
    let got = line(stat::MAX_CURRENT, &stats, &input, &totals).expect("Zeile");
    assert_eq!(got.label, "MAX CURRENT", "Beschriftung");
    assert_eq!(got.value.as_bytes(), b"400.00\x9a", "400,00 A");
    // Ohne konfigurierten Strommesser entfällt die Zeile.
    let mut unconfigured = d;
    unconfigured.battery.amperage_configured = 0;
    let input = osd_input(&cfg, &unconfigured, &v);
    assert!(
        line(stat::MAX_CURRENT, &stats, &input, &totals).is_none(),
        "ohne Strommesser"
    );
}

/// F-080: Das Datum erscheint in Rust immer in Darstellung 0 und ohne Uhr als "NO RTC",
/// während C die Darstellung des zuletzt gezeichneten Elements übernimmt.
/// C: src/main/osd/osd.c:843 (`OSD_STAT_RTC_DATE_TIME`)
#[test]
fn date_fixed() {
    // Ohne C: Uhr nicht gestellt → "NO RTC", gestellt → Darstellung 0.
    let cfg = test_config();
    let d = FlightData::default();
    let stats = Stats::default();
    let totals = Totals::default();
    let no_clock = Values::default();
    let input = osd_input(&cfg, &d, &no_clock);
    let got = line(stat::RTC_DATE_TIME, &stats, &input, &totals).expect("Zeile");
    assert_eq!(got.label, "", "Beschriftung ist leer");
    assert_eq!(got.value.as_bytes(), b"NO RTC", "ohne Uhr");
    let v = Values {
        clock: Clock {
            valid: 1,
            year: 2020,
            month: 2,
            day: 29,
            hours: 12,
            minutes: 34,
            seconds: 56,
            _pad: 0,
        },
        ..Default::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let got = line(stat::RTC_DATE_TIME, &stats, &input, &totals).expect("Zeile");
    assert_eq!(
        got.value.as_bytes(),
        b"2020-02-29 12:34:56",
        "Darstellung 0"
    );

    // Gegen C mit fester Zeit vor 2038 (siehe `clock_zone`): Darstellung 0 gesetzt.
    let (fc, cfg) = boot_osd(|_| {});
    let cells = screen_cells(&fc);
    let d = random_data(&mut Rng::new(1351));
    for started_ms in [0i64, 1_582_934_400_000] {
        fc.set_time(0);
        fc.write("time.c:started", started_ms);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let stats = Stats::default();
        let totals = Totals::default();
        let rust = line(stat::RTC_DATE_TIME, &stats, &input, &totals).expect("Zeile");
        let what = format!("Datum {started_ms}");
        if v.clock.valid != 0 {
            let expected = format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                v.clock.year,
                v.clock.month,
                v.clock.day,
                v.clock.hours,
                v.clock.minutes,
                v.clock.seconds
            );
            assert_eq!(rust.value.as_bytes(), expected.as_bytes(), "{what}");
        } else {
            assert_eq!(rust.value.as_bytes(), b"NO RTC", "{what}");
        }
        // SAFETY: `void osdSetActiveElementTypeForTest(osdElementType_e)`
        unsafe { fc.func::<extern "C" fn(i32)>("osdSetActiveElementTypeForTest")(0) };
        compare_line(
            &fc,
            cells,
            stat::RTC_DATE_TIME,
            &stats,
            &input,
            &totals,
            &what,
        );
    }
}
