// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den Renderer (`bf_io::osd::render`) mit dem C-Original: die Liste der
//! sichtbaren Elemente, die Reihenfolge beim Zeichnen, das Blinken, die Alarme und das
//! Bild nach jedem Schritt.
mod common;
use common::osd::*;

use bf_config::gen_pg::{OsdConfig, OsdElementConfig, PilotConfig, VtxSettingsConfig};
use bf_config::pg::Config;
use bf_io::data::{flight_mode, sensors, FlightData};
use bf_io::osd::{item, render::Renderer, Input, Screen, Values, VtxText};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::vtx_device;
use std::ffi::{c_char, c_void, CStr};

/// C: `FEATURE_ESC_SENSOR` (src/main/config/feature.h)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// Profilbits in der Lage. C: `OSD_PROFILE_BITS_POS` (src/main/osd/osd.h:67)
const PROFILE_BITS_POS: u16 = 11;

/// Lage wie `OSD_POS(x, y)` (src/main/osd/osd.h:89), dazu Profilbits und Darstellung.
fn pos(x: u8, y: u8, kind: u8, profile_bits: u8) -> u16 {
    (u16::from(x) & 31)
        | ((u16::from(x) << 5) & (1 << 10))
        | ((u16::from(y) & 31) << 5)
        | (u16::from(profile_bits & 7) << PROFILE_BITS_POS)
        | (u16::from(kind & 3) << 14)
}

/// Elemente ohne Gegenstück im C-Vergleichsbau: `CORE_TEMPERATURE` und die Rundenzeiten
/// fehlen dort (`USE_ADC_INTERNAL` und `USE_GPS_LAP_TIMER` sind aus), `LIDAR_DIST` und
/// `CUSTOM_SERIAL_TEXT` haben gar keine Zeichenfunktion. Im Vergleich bleiben sie
/// unsichtbar, damit beide Seiten dieselbe Liste zeichnen; [`active_list`] prüft ihre
/// Aufnahme in die Liste ohne C.
const OHNE_C: &[u8] = &[
    item::CORE_TEMPERATURE,
    item::GPS_LAP_TIME_CURRENT,
    item::GPS_LAP_TIME_PREVIOUS,
    item::GPS_LAP_TIME_BEST3,
    item::LIDAR_DIST,
    item::CUSTOM_SERIAL_TEXT,
];

/// Anzeigewerte des Videosenders, wie der Kopf von `osdElementVtxChannel` sie in C bestimmt.
struct VtxNames {
    band_letter: u8,
    channel: Vec<u8>,
    power: Vec<u8>,
    pit_mode: bool,
    locked: bool,
}

/// Liest Band, Kanal, Leistung und Status des Videosenders so aus C, wie der Kopf von
/// `osdElementVtxChannel` (src/main/osd/osd_elements.c:1996) sie bestimmt.
fn vtx_names(fc: &Fc, cfg: &Config) -> VtxNames {
    let s = cfg.get::<VtxSettingsConfig>();
    let dev = vtx_device(fc);
    let (mut band, mut channel, mut power) = (s.band, s.channel, s.power);
    let mut status = 0u32;
    type Text = extern "C" fn(*mut c_void, i32) -> *const c_char;
    // SAFETY: Signaturen aus drivers/vtx_common.h; die Texte zeigt C auf statischen Speicher,
    // der Test kopiert sie sofort.
    unsafe {
        if band == 0 {
            // Direkte Frequenzeingabe
            fc.func::<extern "C" fn(*mut c_void, u16, *mut u8, *mut u8)>("vtxCommonLookupBandChan")(
                dev,
                s.freq,
                &mut band,
                &mut channel,
            );
        }
        let band_letter = fc
            .func::<extern "C" fn(*mut c_void, i32) -> u8>("vtxCommonLookupBandLetter")(
            dev,
            i32::from(band),
        );
        let channel_name = CStr::from_ptr(fc.func::<Text>("vtxCommonLookupChannelName")(
            dev,
            i32::from(channel),
        ))
        .to_bytes()
        .to_vec();
        if !dev.is_null() {
            fc.func::<extern "C" fn(*mut c_void, *mut u32) -> bool>("vtxCommonGetStatus")(
                dev,
                &mut status,
            );
            if s.lowPowerDisarm != 0 {
                fc.func::<extern "C" fn(*mut c_void, *mut u8) -> bool>("vtxCommonGetPowerIndex")(
                    dev, &mut power,
                );
            }
        }
        let power_name = CStr::from_ptr(fc.func::<Text>("vtxCommonLookupPowerName")(
            dev,
            i32::from(power),
        ))
        .to_bytes()
        .to_vec();
        VtxNames {
            band_letter,
            channel: channel_name,
            power: power_name,
            // C: VTX_STATUS_PIT_MODE = 1 << 0, VTX_STATUS_LOCKED = 1 << 1 (drivers/vtx_common.h:89)
            pit_mode: status & 1 != 0,
            locked: status & 2 != 0,
        }
    }
}

/// Bildschirm, der zusätzlich jeden Schreibzugriff aufzeichnet (nur zur Fehlersuche).
struct Rec<'a> {
    inner: &'a mut TestScreen,
    log: Vec<(u8, u8, u8, Vec<u8>)>,
}

impl Screen for Rec<'_> {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        self.log.push((x, y, attr, text.to_vec()));
        self.inner.write(x, y, attr, text);
    }
    fn system(&mut self, x: u8, y: u8, system: u8) {
        self.inner.system(x, y, system);
    }
    fn device_blink(&self) -> bool {
        self.inner.device_blink()
    }
}

/// 300 Bilder mit neuen Einstellungen und neuen zufälligen Lagen. Vor jedem Bild bauen
/// beide Seiten die Liste der sichtbaren Elemente neu auf, synchronisieren das Blinken
/// und setzen die Alarme; dann zeichnen sie Schritt für Schritt, bis C fertig ist. Nach
/// jedem Schritt müssen die Rückgabewerte gleich sein, am Ende das ganze Bild.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1346);
    // Feste Namen: `osd_craftname_msgs` überschreibt den Modellnamen in C während des
    // Laufs, eine neue Vorgabe zwischendrin erreichte nur eine Seite.
    let (fc, mut cfg) = boot_osd(|cfg| {
        let p = cfg.get_mut::<PilotConfig>();
        p.craftName = *b"TESTCRAFT\0\0\0\0\0\0\0\0";
        p.pilotName = *b"PILOT\0\0\0\0\0\0\0\0\0\0\0\0";
    });
    // Beim Start zeichnet C nichts (die Standardlagen haben keine Profilbits); zur
    // Sicherheit starten beide Bildschirme leer. Der Renderer bleibt über alle Bilder
    // bestehen, wie die statischen Variablen in C.
    unsafe { fc.func::<extern "C" fn()>("bf_screen_clear")() };
    let mut raw = TestScreen::new();
    let mut screen = Rec {
        inner: &mut raw,
        log: Vec::new(),
    };
    // Der Filter der Effizienz beginnt damit auf beiden Seiten mit derselben Bildrate.
    unsafe { fc.func::<extern "C" fn(bool)>("osdElementsInit")(false) };
    let mut renderer = Renderer::new(cfg.get::<OsdConfig>().framerate_hz);
    let names = vtx_names(&fc, &cfg);
    let port = unsafe { fc.func::<extern "C" fn() -> *mut c_void>("bf_screen_port")() };
    fc.call("osdResetAlarms");
    renderer.reset_alarms();

    for round in 0..300u32 {
        let what = format!("Runde {round}");
        screen.log.clear();
        // Neue Einstellungen und neue zufällige Lagen in beide Seiten.
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let mut positions = [0u16; item::COUNT];
        for (i, p) in positions.iter_mut().enumerate() {
            let it = i as u8;
            if OHNE_C.contains(&it) {
                continue; // im Vergleichsbau unsichtbar, siehe OHNE_C
            }
            let x = (rng.next_u32() % 53) as u8;
            let y = (rng.next_u32() % 20) as u8;
            // Darstellung 3 der Koordinaten ist der Open Location Code, den Rust noch
            // nicht erzeugt (src/main/osd/osd_elements.c:394), darum 0..2.
            let kind = if matches!(it, item::GPS_LAT | item::GPS_LON) {
                (rng.next_u32() % 3) as u8
            } else if it == item::RTC_DATETIME {
                // Die lange Darstellung rechnet C ausserhalb von 2000 bis 2038 falsch, siehe osd_labels.rs.
                1 + (rng.next_u32() % 2) as u8
            } else {
                (rng.next_u32() % 4) as u8
            };
            *p = pos(x, y, kind, (rng.next_u32() % 8) as u8);
        }
        set_elements(&fc, &mut cfg, |e| e.item_pos = positions);
        // Das gewählte Profil muss in C auch global stehen (`osdProfile`), sonst benutzt
        // `osdElementVisible` dort den Stand vom Start. C: `setOsdProfile` (osd.c:304).
        let profile = cfg.get::<OsdConfig>().osdProfileIndex;
        unsafe { fc.func::<extern "C" fn(u8)>("osd.c:setOsdProfile")(profile) };

        let (mut d, v) = random_scene(&fc, &mut rng);
        // Der Vergleichsbau hat kein USE_CHIRP, siehe osd_labels.rs.
        d.flight_mode_flags &= !flight_mode::CHIRP;
        let input = Input {
            vtx: VtxText {
                band_letter: names.band_letter,
                channel: &names.channel,
                power: &names.power,
                pit_mode: names.pit_mode,
                locked: names.locked,
            },
            ..osd_input(&cfg, &d, &v)
        };
        let positions = &cfg.get::<OsdElementConfig>().item_pos;

        // C: Liste bauen, Blinken synchronisieren, Alarme setzen.
        fc.call("osdAddActiveElements");
        unsafe { fc.func::<extern "C" fn(u32)>("osdSyncBlink")(v.now_us) };
        fc.call("osdUpdateAlarms");
        // Rust ebenso.
        renderer.set_active(positions, &input);
        renderer.sync_blink(v.now_us);
        renderer.update_alarms(&input);

        // Die Liste der sichtbaren Elemente.
        let count: u32 = fc.read("osd_elements.c:activeOsdElementCount");
        let array: [u8; item::COUNT] = fc.read("osd_elements.c:activeOsdElementArray");
        assert!(
            count as usize <= item::COUNT,
            "{what}: C hat {count} aktive Elemente"
        );
        assert_eq!(
            renderer.active(),
            &array[..count as usize],
            "{what}: aktive Elemente"
        );

        // Das Blinken aller Elemente nach den Alarmen.
        for it in 0..item::COUNT as u8 {
            assert_eq!(
                renderer.blinks(it),
                c_blinks(&fc, it),
                "{what}: Blinken von Element {it} nach den Alarmen"
            );
        }

        // Schritt für Schritt zeichnen und ausgeben, bis C fertig ist.
        let mut step = 0u32;
        loop {
            step += 1;
            assert!(step <= 1000, "{what}: mehr als 1000 Schritte");
            let number: u8 = fc.read("osd_elements.c:activeElementNumber");
            let c_next = unsafe {
                fc.func::<extern "C" fn(*mut c_void) -> bool>("osdDrawNextActiveElement")(port)
            };
            if array[usize::from(number)] == item::UP_DOWN_REFERENCE {
                // F-094: C druckt das unterste Byte einer Adresse statt des Zeichens.
                let symbol: u8 = fc.read("osd_elements.c:elementBuff");
                if symbol != 0 {
                    let c = if d.attitude[1] > 0 { b'D' } else { b'U' };
                    fc.write("osd_elements.c:elementBuff", c);
                }
            }
            let r_next = renderer.draw_next(&mut screen, positions, &input);
            assert_eq!(
                c_next, r_next,
                "{what} Schritt {step}: osdDrawNextActiveElement"
            );
            let c_pending = unsafe { fc.func::<extern "C" fn() -> bool>("osdIsRenderPending")() };
            assert_eq!(
                c_pending,
                renderer.pending(),
                "{what} Schritt {step}: osdIsRenderPending"
            );
            let c_display =
                unsafe { fc.func::<extern "C" fn() -> bool>("osdDisplayActiveElement")() };
            let r_display = renderer.display(&mut screen);
            assert_eq!(
                c_display, r_display,
                "{what} Schritt {step}: osdDisplayActiveElement"
            );
            if !c_next && !c_display {
                break;
            }
        }

        // Das Blinken aller Elemente nach dem Bild.
        for it in 0..item::COUNT as u8 {
            assert_eq!(
                renderer.blinks(it),
                c_blinks(&fc, it),
                "{what}: Blinken von Element {it} nach dem Bild"
            );
        }

        // Das ganze Bild.
        let c = c_cells(&fc);
        if screen.inner.cells != c {
            let at = screen
                .inner
                .cells
                .iter()
                .zip(c.iter())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            eprintln!("{what}: aktive Elemente: {:?}", renderer.active());
            eprintln!("{what}: Lagen: {:?}", &positions[..]);
            for (n, (x, y, attr, text)) in screen.log.iter().enumerate() {
                if (*x as usize..*x as usize + text.len()).contains(&(at % 53))
                    && *y as usize == at / 53
                {
                    eprintln!("  Schreibzugriff {n}: ({x}, {y}) attr {attr:#04x} Text {text:02x?}");
                }
            }
            panic!(
                "{what}: Zelle {at} (x {}, y {}) weicht ab: Rust {:?}, C {:?}",
                at % 53,
                at / 53,
                screen.inner.cells[at],
                c[at]
            );
        }
    }
}

/// Die Liste der sichtbaren Elemente ohne C: `CORE_TEMPERATURE` und die Rundenzeiten
/// fehlen im Vergleichsbau, hier muss Rust sie an der Stelle einordnen, an der sie in C
/// stünden, wäre der Schalter gesetzt.
#[test]
fn active_list() {
    let mut cfg = test_config();
    cfg.get_mut::<OsdConfig>().osdProfileIndex = 1;
    let framerate = cfg.get::<OsdConfig>().framerate_hz;
    // Alle Elemente mit Profilbit 1, ausser DEBUG (nur Profil 2) und DEBUG2 (nie).
    let mut positions = [pos(1, 1, 0, 1); item::COUNT];
    positions[usize::from(item::DEBUG)] = pos(2, 2, 0, 2);
    positions[usize::from(item::DEBUG2)] = pos(3, 3, 0, 0);

    let d = FlightData {
        sensors: sensors::ACC | sensors::GPS,
        features: FEATURE_ESC_SENSOR,
        ..FlightData::default()
    };
    let v = Values {
        osd_profile: 1,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    let mut renderer = Renderer::new(framerate);
    renderer.set_active(&positions, &input);
    let active = renderer.active();

    // Vorne stehen Horizont, Beschleunigung und Zenit (Lagesensor).
    assert_eq!(
        &active[..3],
        &[
            item::ARTIFICIAL_HORIZON,
            item::G_FORCE,
            item::UP_DOWN_REFERENCE
        ]
    );
    // Kerntemperatur steht zwischen ADJUSTMENT_RANGE und LINK_QUALITY.
    let at = |it: u8| active.iter().position(|&x| x == it);
    assert_eq!(
        at(item::CORE_TEMPERATURE),
        at(item::ADJUSTMENT_RANGE).map(|i| i + 1)
    );
    assert_eq!(
        at(item::LINK_QUALITY),
        at(item::CORE_TEMPERATURE).map(|i| i + 1)
    );
    // Die Rundenzeiten stehen nach den Reglern, dann TOTAL_FLIGHTS am Ende.
    let n = active.len();
    assert_eq!(
        &active[n - 5..],
        &[
            item::ESC_RPM_FREQ,
            item::GPS_LAP_TIME_CURRENT,
            item::GPS_LAP_TIME_PREVIOUS,
            item::GPS_LAP_TIME_BEST3,
            item::TOTAL_FLIGHTS
        ]
    );
    // UP_DOWN_REFERENCE und TOTAL_FLIGHTS stehen in C zweimal in der Liste.
    assert_eq!(
        active
            .iter()
            .filter(|&&x| x == item::UP_DOWN_REFERENCE)
            .count(),
        2
    );
    assert_eq!(
        active.iter().filter(|&&x| x == item::TOTAL_FLIGHTS).count(),
        2
    );
    // 3 (Lagesensor) + 69 (Reihenfolge ohne DEBUG und DEBUG2) + 8 (GPS) + 3 (Regler)
    // + 3 (Rundenzeiten) + 1 (TOTAL_FLIGHTS).
    assert_eq!(n, 87, "aktive Elemente: {:?}", active);
    // Profilbits entscheiden: DEBUG nur mit Profil 2, DEBUG2 nie.
    assert!(!active.contains(&item::DEBUG));
    assert!(!active.contains(&item::DEBUG2));
    let v2 = Values {
        osd_profile: 2,
        ..Values::default()
    };
    let input2 = osd_input(&cfg, &d, &v2);
    renderer.set_active(&positions, &input2);
    assert_eq!(renderer.active(), &[item::DEBUG]);
}

/// Bildschirm, der das Blinken selbst macht. C: `useDeviceBlink` am Bildschirm, das Feld
/// ist im C-Vergleichsbau nicht erreichbar, darum nur Rust mit festen Erwartungen.
struct DeviceBlink(TestScreen);

impl Screen for DeviceBlink {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        self.0.write(x, y, attr, text);
    }
    fn system(&mut self, x: u8, y: u8, system: u8) {
        self.0.system(x, y, system);
    }
    fn device_blink(&self) -> bool {
        true
    }
}

/// Ein blinkendes Element trägt beim Schreiben immer 0x80. Ohne `device_blink` wird es
/// ausserdem nicht gezeichnet, solange `blinkState` wahr ist (erste Hälfte jeder halben
/// Sekunde); mit `device_blink` schon.
#[test]
fn device_blink() {
    let mut cfg = test_config();
    {
        let o = cfg.get_mut::<OsdConfig>();
        o.osdProfileIndex = 1;
        o.rssi_alarm = 100; // 0 % liegen darunter, RSSI_VALUE blinkt also immer
    }
    let framerate = cfg.get::<OsdConfig>().framerate_hz;
    let mut positions = [0u16; item::COUNT];
    positions[usize::from(item::RSSI_VALUE)] = pos(10, 5, 0, 1);
    let d = FlightData::default(); // rssi 0
    let v = Values {
        osd_profile: 1,
        ..Values::default()
    };
    let input = osd_input(&cfg, &d, &v);
    // RSSI-Text: Symbol 0x01, dann "%2d" der 0 Prozent; Stufe CRITICAL (3) plus Blinkbit.
    const TEXT: [(u8, u8); 3] = [(0x01, 3 | 0x80), (b' ', 3 | 0x80), (b'0', 3 | 0x80)];

    // Ohne Geräte-Blinken, erste Hälfte: nichts gezeichnet.
    let mut renderer = Renderer::new(framerate);
    renderer.set_active(&positions, &input);
    renderer.update_alarms(&input);
    assert!(renderer.blinks(item::RSSI_VALUE));
    renderer.sync_blink(0); // blinkState wahr
    let mut screen = TestScreen::new();
    assert!(!renderer.draw_next(&mut screen, &positions, &input));
    assert!(!renderer.display(&mut screen));
    assert!(screen.cells.iter().all(|&c| c == (b' ', 0)));

    // Ohne Geräte-Blinken, zweite Hälfte: gezeichnet, mit Blinkbit.
    let mut renderer = Renderer::new(framerate);
    renderer.set_active(&positions, &input);
    renderer.update_alarms(&input);
    renderer.sync_blink(300_000); // blinkState falsch
    let mut screen = TestScreen::new();
    assert!(!renderer.draw_next(&mut screen, &positions, &input));
    assert!(!renderer.display(&mut screen));
    for (i, expected) in TEXT.iter().enumerate() {
        assert_eq!(screen.cells[5 * 53 + 10 + i], *expected, "Zelle {}", 10 + i);
    }

    // Mit Geräte-Blinken wird auch in der ersten Hälfte gezeichnet.
    let mut renderer = Renderer::new(framerate);
    renderer.set_active(&positions, &input);
    renderer.update_alarms(&input);
    renderer.sync_blink(0); // blinkState wahr
    let mut screen = DeviceBlink(TestScreen::new());
    assert!(!renderer.draw_next(&mut screen, &positions, &input));
    assert!(!renderer.display(&mut screen));
    for (i, expected) in TEXT.iter().enumerate() {
        assert_eq!(
            screen.0.cells[5 * 53 + 10 + i],
            *expected,
            "Zelle {}",
            10 + i
        );
    }
}
