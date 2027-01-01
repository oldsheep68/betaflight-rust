// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::TelemetryConfig;
use bf_io::data::{state_flag, FlightData};
use bf_io::date_time::DateTime;
use bf_io::telemetry::srxl::{srxl2_frame, srxl_frame, Srxl, SrxlInput, SrxlVtx};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::srxl::{CSrxl, SRXL, SRXL2};
use common::{apply, assert_bytes, random_data, vtx_device};
use std::ffi::c_void;

/// Liest, was der Videosender in C meldet, so wie `collectVtxTmData` es sähe:
/// Gerätetyp, Band, Kanal, Leistungsstufe, Pit-Modus und der Lookup der Leistung in mW.
fn read_vtx(fc: &Fc) -> SrxlVtx {
    // SAFETY: Signaturen aus drivers/vtx_common.h. Ohne Gerät (NULL) ruft C die
    // Getter wegen des Kurzschlusses in collectVtxTmData nicht auf; das bildet hier
    // der frühe Zweig ab.
    unsafe {
        let dev = vtx_device(fc);
        let kind = fc.func::<extern "C" fn(*mut c_void) -> u8>("vtxCommonGetDeviceType")(dev);
        if dev.is_null() {
            return SrxlVtx {
                kind,
                state: None,
                power_value: 0,
            };
        }
        let mut band = 0u8;
        let mut channel = 0u8;
        let ok_bc = fc.func::<extern "C" fn(*mut c_void, *mut u8, *mut u8) -> bool>(
            "vtxCommonGetBandAndChannel",
        )(dev, &mut band, &mut channel);
        let mut status = 0u32;
        let ok_st = fc.func::<extern "C" fn(*mut c_void, *mut u32) -> bool>("vtxCommonGetStatus")(
            dev,
            &mut status,
        );
        let mut power = 0u8;
        let ok_pi = fc
            .func::<extern "C" fn(*mut c_void, *mut u8) -> bool>("vtxCommonGetPowerIndex")(
            dev, &mut power,
        );
        let ok = ok_bc && ok_st && ok_pi;
        let mut power_value = 0u16;
        let ok_pv =
            fc.func::<extern "C" fn(*mut c_void, i32, *mut u16) -> bool>(
                "vtxCommonLookupPowerValue",
            )(dev, i32::from(if ok { power } else { 0 }), &mut power_value);
        SrxlVtx {
            kind,
            state: ok.then_some((band, channel, power, status & 1 != 0)),
            power_value: if ok && ok_pv { power_value } else { 0 },
        }
    }
}

fn input<'a>(
    us: u32,
    d: &'a FlightData,
    report_cell_voltage: bool,
    dshot_rpm: Option<f32>,
    clock: Option<DateTime>,
    vtx: SrxlVtx,
    menu: bool,
) -> SrxlInput<'a> {
    SrxlInput {
        now_us: us,
        data: d,
        report_cell_voltage,
        core_temperature: None, // C misst keine Kerntemperatur
        dshot_rpm,
        clock,
        vtx,
        menu,
    }
}

/// Gleicht den Textpuffer an: C räumt bei der Displayport-Registrierung mit
/// `srxlClearScreen` auf (grabCount 0, also mit Hilfstexte); Rust startet leer.
fn align_text(c: &CSrxl, rust: &mut Srxl) {
    c.clear(false);
    rust.clear(false);
}

/// Vergleicht einen SRXL-Rahmen (Nutzdaten ab Byte 3) mit dem Rust-Ergebnis.
fn compare_srxl(c: &Option<Vec<u8>>, rust: Option<&[u8; 16]>, what: &str) -> Option<u8> {
    match (c, rust) {
        (Some(f), Some(p)) => {
            assert_bytes(p, &f[3..19], what);
            assert_bytes(&srxl_frame(p), f, what);
            Some(p[0])
        }
        (None, None) => None,
        (c, r) => panic!(
            "{what}: C sendet {}, Rust sendet {}",
            c.is_some(),
            r.is_some()
        ),
    }
}

/// Vergleicht einen SRXL2-Rahmen (Nutzdaten ab Byte 4, Gerät 0xFF) mit dem Rust-Ergebnis.
fn compare_srxl2(c: &Option<Vec<u8>>, rust: Option<&[u8; 16]>, what: &str) -> Option<u8> {
    match (c, rust) {
        (Some(f), Some(p)) => {
            assert_bytes(p, &f[4..20], what);
            assert_bytes(&srxl2_frame(0xFF, p), f, what);
            Some(p[0])
        }
        (None, None) => None,
        (c, r) => panic!(
            "{what}: C sendet {}, Rust sendet {}",
            c.is_some(),
            r.is_some()
        ),
    }
}

/// 20000 Aufrufe mit zufälligem Flugzustand gegen das C-Original.
#[test]
fn matches_c() {
    // SRXL ohne und mit Zellspannung sowie SRXL2, je mit eigenem Rust-Zustand.
    let c1 = CSrxl::new(SRXL, 5, |_| {});
    let c2 = CSrxl::new(SRXL, 5, |cfg| {
        cfg.get_mut::<TelemetryConfig>().report_cell_voltage = 1;
    });
    let c3 = CSrxl::new(SRXL2, 5, |_| {});
    let cs = [&c1, &c2, &c3];
    let (mut r1, mut r2, mut r3) = (Srxl::default(), Srxl::default(), Srxl::default());
    align_text(&c1, &mut r1);
    align_text(&c2, &mut r2);
    align_text(&c3, &mut r3);
    let mut rng = Rng::new(1);
    let mut kinds = [0u32; 256];
    let mut d = random_data(&mut rng);
    let mut us = 1_000_000u32;
    let mut dshot_rpm: Option<f32> = None;
    let mut menu = false;
    let mut menu_left = 0u32;
    for n in 0..20_000u32 {
        // Schrittweite 1 bis 40 ms, selten 3 s
        us = us.wrapping_add(if rng.next_u32().is_multiple_of(64) {
            3_000_000
        } else {
            1_000 + rng.next_u32() % 40_000
        });
        if n.is_multiple_of(5) {
            // Flugzustand nur in jedem fünften Aufruf neu, damit gleiche Werte vorkommen
            d = random_data(&mut rng);
            // F-105: nur Bereiche, in denen C und die Korrektur übereinstimmen
            d.gps.alt_cm = d.gps.alt_cm.clamp(0, 655_350);
            d.gps.lon = d.gps.lon.clamp(-999_999_999, 1_800_000_000);
            for c in cs {
                apply(&c.fc, &d);
            }
            dshot_rpm = rng
                .next_u32()
                .is_multiple_of(2)
                .then(|| rng.f32_range(-5_000.0, 30_000.0));
            for c in cs {
                c.fc.write("useDshotTelemetry", dshot_rpm.is_some());
                if let Some(rpm) = dshot_rpm {
                    c.fc.write("dshot.c:dshotRpmAverage", rpm);
                }
            }
        }
        // Videosender (MSP): Kanal mit Periode 254, teilerfremd zu 15. So ändert sich
        // der gesendete Zustand an jeder VTX-Auswertung sicher; das memcmp in C
        // vergleicht sonst auch ein ungeinitialisiertes Padding-Byte (C-FUND).
        let band = ((n / 254) % 6) as u8;
        let channel = (1 + n % 254) as u8;
        let power = ((n / 7) % 5) as u8;
        let pit = (n / 11).is_multiple_of(2);
        for c in cs {
            c.vtx(band, channel, power, pit);
        }
        let vtx = read_vtx(&c1.fc);
        // Menü auf und zu, höchstens 20 Aufrufe am Stück
        if menu_left == 0 && rng.next_u32().is_multiple_of(64) {
            menu_left = 1 + rng.next_u32() % 20;
        }
        let new_menu = menu_left > 0;
        menu_left = menu_left.saturating_sub(1);
        if new_menu != menu {
            menu = new_menu;
            for c in cs {
                c.menu(menu);
            }
        }
        // Dazwischen zufällig Zeichen schreiben (auch Spalte 12, 13, Zeile 9) und löschen
        match rng.next_u32() % 8 {
            0 => {
                let col = (rng.next_u32() % 16) as u8;
                let row = (rng.next_u32() % 12) as u8;
                let ch = rng.next_u32() as u8;
                for c in cs {
                    c.put(col, row, ch);
                }
                r1.put(col, row, ch);
                r2.put(col, row, ch);
                r3.put(col, row, ch);
            }
            1 => {
                let grabbed = rng.next_u32().is_multiple_of(2);
                for c in cs {
                    c.clear(grabbed);
                }
                r1.clear(grabbed);
                r2.clear(grabbed);
                r3.clear(grabbed);
            }
            _ => {}
        }
        let what = format!("Aufruf {n}");
        if let Some(kind) = compare_srxl(
            &c1.frame(us),
            r1.next(&input(us, &d, false, dshot_rpm, None, vtx, menu))
                .as_ref(),
            &what,
        ) {
            kinds[kind as usize] += 1;
        }
        compare_srxl(
            &c2.frame(us),
            r2.next(&input(us, &d, true, dshot_rpm, None, vtx, menu))
                .as_ref(),
            &what,
        );
        compare_srxl2(
            &c3.frame2(us),
            r3.next(&input(us, &d, false, dshot_rpm, None, vtx, menu))
                .as_ref(),
            &what,
        );
    }
    for (kind, name) in [
        (0x7Fu8, "QOS"),
        (0x7E, "RPM"),
        (0x34, "Strom"),
        (0x17, "GPS-Status"),
        (0x16, "GPS-Position"),
        (0x0D, "Videosender"),
        (0x0C, "Text"),
    ] {
        assert!(
            kinds[kind as usize] >= 100,
            "{name} nur {} mal gesendet",
            kinds[kind as usize]
        );
    }
}

/// Videosender 0, 3, 4, 5 mit allen Bändern 0 bis 5, Kanälen 1 bis 8, Stufen 0 bis 4,
/// Pit an und aus. Frisch gestartete Instanzen: der erste VTX-Rahmen wird auf beiden
/// Seiten sicher gesendet (Region 0xFF gegen den Ruhezustand 0).
#[test]
fn vtx_matrix() {
    let mut rng = Rng::new(5);
    let mut d = random_data(&mut rng);
    d.gps.alt_cm = d.gps.alt_cm.clamp(0, 655_350);
    d.gps.lon = d.gps.lon.clamp(-999_999_999, 1_800_000_000);
    for vtx_type in [0u8, 3, 4, 5] {
        for band in 0..=5u8 {
            for channel in 1..=8u8 {
                for power in 0..=4u8 {
                    for pit in [false, true] {
                        let what = format!(
                            "Typ {vtx_type} Band {band} Kanal {channel} Stufe {power} Pit {pit}"
                        );
                        let c = CSrxl::new(SRXL, vtx_type, |_| {});
                        if vtx_type != 0 {
                            c.vtx(band, channel, power, pit);
                        }
                        let vtx = read_vtx(&c.fc);
                        apply(&c.fc, &d);
                        let mut rust = Srxl::default();
                        align_text(&c, &mut rust);
                        let mut us = 1_000_000u32;
                        // VTX-Platz beim zwölften, Text-Platz beim fünfzehnten Aufruf
                        for n in 0..15 {
                            us += 10_000;
                            compare_srxl(
                                &c.frame(us),
                                rust.next(&input(us, &d, false, None, None, vtx, false))
                                    .as_ref(),
                                &format!("{what} Aufruf {n}"),
                            );
                        }
                    }
                }
            }
        }
    }
    // Nicht bereite Geräte: die Sammlung schlägt fehl, alle Werte werden 0 (Kanal 255)
    for vtx_type in [3u8, 4, 5] {
        let c = CSrxl::new(SRXL, vtx_type, |_| {});
        c.vtx(2, 3, 2, false);
        match vtx_type {
            3 => {
                let mut sa: [u8; 4] = c.fc.read("saDevice");
                sa[0] = 0; // Version 0: nicht bereit
                c.fc.write("saDevice", sa);
            }
            4 => c.fc.write("vtx_tramp.c:trampStatus", 0u8),
            _ => c.fc.write("mspVtxStatus", 0u32),
        }
        let vtx = read_vtx(&c.fc);
        assert!(
            vtx.state.is_none(),
            "Typ {vtx_type}: Sammlung sollte fehlschlagen"
        );
        apply(&c.fc, &d);
        let mut rust = Srxl::default();
        align_text(&c, &mut rust);
        let mut us = 1_000_000u32;
        for n in 0..15 {
            us += 10_000;
            compare_srxl(
                &c.frame(us),
                rust.next(&input(us, &d, false, None, None, vtx, false))
                    .as_ref(),
                &format!("Typ {vtx_type} nicht bereit, Aufruf {n}"),
            );
        }
    }
}

/// Uhrzeit: C mit `rtcSet` stellen, danach vergleichen. `c.frame` setzt dieselbe Zeit
/// erneut, daher bleibt `millis()` zwischen Stellen und Rahmenbau gleich.
#[test]
fn clock() {
    let c = CSrxl::new(SRXL, 0, |_| {});
    let mut rng = Rng::new(3);
    let mut d = random_data(&mut rng);
    d.state_flags |= state_flag::GPS_FIX;
    d.gps.num_sat = 10;
    d.gps.alt_cm = d.gps.alt_cm.clamp(0, 655_350);
    d.gps.lon = d.gps.lon.clamp(-999_999_999, 1_800_000_000);
    apply(&c.fc, &d);
    let vtx = read_vtx(&c.fc);
    let mut rust = Srxl::default();
    align_text(&c, &mut rust);
    let mut us = 1_000_000u32;
    let mut t: i64 = 1_700_000_000_000;
    let mut seen = 0;
    for n in 0..300 {
        us += 10_000;
        t += 12_345;
        c.fc.set_time(u64::from(us));
        // SAFETY: Signatur aus common/time.h.
        unsafe { c.fc.func::<extern "C" fn(*const i64) -> bool>("rtcSet")(&t) };
        let what = format!("Uhr Aufruf {n}");
        if let Some(kind) = compare_srxl(
            &c.frame(us),
            rust.next(&input(
                us,
                &d,
                false,
                None,
                Some(DateTime::from_rtc(t)),
                vtx,
                false,
            ))
            .as_ref(),
            &what,
        ) {
            if kind == 0x17 {
                seen += 1;
            }
        }
    }
    assert!(seen >= 10, "GPS-Status mit Uhr nur {seen} mal");
}

/// Ruft `next`, bis ein Rahmen der Art `kind` kommt.
fn drive_until(rust: &mut Srxl, input: &SrxlInput, kind: u8) -> [u8; 16] {
    for _ in 0..20 {
        if let Some(p) = rust.next(input) {
            if p[0] == kind {
                return p;
            }
        }
    }
    panic!("kein Rahmen {kind:#04x} in 20 Aufrufen");
}

fn gps_data(lat: i32, lon: i32, alt_cm: i32) -> FlightData {
    FlightData {
        features: 1 << 7, // FEATURE_GPS
        state_flags: state_flag::GPS_FIX,
        gps: bf_io::data::GpsData {
            lat,
            lon,
            alt_cm,
            num_sat: 10,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Ohne C: die F-105-Korrektur und die Temperaturumrechnung.
#[test]
fn ohne_c() {
    // Länge -122,5°: Kennung über 99 Grad aus dem Betrag (C-FIX(F-105)), nicht Ost
    let d = gps_data(50_000_000, -1_225_000_000, 0);
    let mut rust = Srxl::default();
    let loc = drive_until(
        &mut rust,
        &input(1000, &d, false, None, None, SrxlVtx::default(), false),
        0x16,
    );
    let flags = loc[15];
    assert!(
        flags & 0x04 != 0,
        "Bit 2 (über 99 Grad) fehlt: {flags:#04x}"
    );
    assert!(flags & 0x02 == 0, "Bit 1 (Ost) gesetzt: {flags:#04x}");
    assert!(flags & 0x01 != 0, "Bit 0 (Nord) fehlt: {flags:#04x}");

    // 7000 m: unten (700000 / 10) % 10000 = 0, oben 700000 / 100000 = 7 (C-FIX(F-105))
    let d = gps_data(0, 0, 700_000);
    let mut rust = Srxl::default();
    let loc = drive_until(
        &mut rust,
        &input(1000, &d, false, None, None, SrxlVtx::default(), false),
        0x16,
    );
    assert_eq!(
        u16::from_le_bytes([loc[2], loc[3]]),
        0,
        "Höhe unten bei 7000 m"
    );
    let mut rust = Srxl::default();
    let stat = drive_until(
        &mut rust,
        &input(1000, &d, false, None, None, SrxlVtx::default(), false),
        0x17,
    );
    assert_eq!(stat[9], 7, "Höhe oben bei 7000 m");

    // -50 m: Negativ-Kennung, unten |−5000| / 10 = 500, oben 0
    let d = gps_data(0, 0, -5_000);
    let mut rust = Srxl::default();
    let loc = drive_until(
        &mut rust,
        &input(1000, &d, false, None, None, SrxlVtx::default(), false),
        0x16,
    );
    assert_eq!(
        u16::from_le_bytes([loc[2], loc[3]]),
        0x500,
        "Höhe unten bei -50 m"
    );
    assert!(loc[15] & 0x80 != 0, "Negativ-Kennung fehlt");
    let mut rust = Srxl::default();
    let stat = drive_until(
        &mut rust,
        &input(1000, &d, false, None, None, SrxlVtx::default(), false),
        0x17,
    );
    assert_eq!(stat[9], 0, "Höhe oben bei -50 m");

    // Kerntemperatur: 25 °C ergibt 77 °F, -10 °C ergibt 14 °F, ohne Messung 0x7FFF.
    // Der zweite Aufruf ist der RPM-Rahmen.
    for (celsius, expected) in [(Some(25i16), 77u16), (Some(-10), 14), (None, 0x7FFF)] {
        let d = FlightData::default();
        let mut rust = Srxl::default();
        let mut inp = input(1000, &d, false, None, None, SrxlVtx::default(), false);
        inp.core_temperature = celsius;
        assert_eq!(
            rust.next(&inp).map(|p| p[0]),
            Some(0x7F),
            "erster Rahmen QOS"
        );
        let rpm = rust.next(&inp).expect("RPM-Rahmen");
        assert_eq!(rpm[0], 0x7E);
        assert_eq!(
            u16::from_be_bytes([rpm[6], rpm[7]]),
            expected,
            "Temperatur bei {celsius:?} °C"
        );
    }

    // Videosender-Rahmen: Inhalt, Pause bei unverändertem Zustand, Keepalive nach 2 s.
    // Gegen C ist die Pause nicht prüfbar, weil dessen memcmp auch ein
    // ungeinitialisiertes Padding-Byte vergleicht (C-FUND, siehe srxl.rs).
    let d = FlightData::default();
    let vtx = SrxlVtx {
        kind: 3,
        state: Some((2, 3, 2, false)),
        power_value: 100,
    };
    let inp = |us: u32| input(us, &d, false, None, None, vtx, false);
    let mut rust = Srxl::default();
    let mut us = 1_000u32;
    let mut first = None;
    for _ in 0..12 {
        us += 10;
        if let Some(p) = rust.next(&inp(us)) {
            if p[0] == 0x0D {
                first = Some(p);
            }
        }
    }
    let first = first.expect("erster VTX-Rahmen beim zwölften Aufruf");
    assert_eq!(&first[2..9], &[3, 2, 0, 4, 0x64, 0x00, 0xFF], "VTX-Inhalt");
    // 14 Aufrufe dazwischen, der fünfzehnte ist der nächste VTX-Platz
    for _ in 0..14 {
        us += 10;
        rust.next(&inp(us));
    }
    us += 10;
    assert!(
        rust.next(&inp(us)).is_none(),
        "unveränderter Videosender muss pausieren"
    );
    // Keepalive: nach über 2 s kommt derselbe Rahmen wieder
    for _ in 0..14 {
        us += 10;
        rust.next(&inp(us));
    }
    us += 3_000_000;
    let again = rust.next(&inp(us)).expect("Keepalive-Rahmen");
    assert_eq!(again, first, "Keepalive-Rahmen");
}
