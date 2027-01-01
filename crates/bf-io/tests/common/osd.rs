// SPDX-License-Identifier: GPL-3.0-or-later
//! OSD: gleiche Einstellungen und Eingaben für Rust und C, einzelne Elemente zeichnen.
#![allow(dead_code)]

use super::{apply, random_data, vtx_table, UART};
use bf_config::gen_pg::{
    FeatureConfig, OsdConfig, OsdElementConfig, PidProfiles, PilotConfig, VtxSettingsConfig,
    VtxTableConfig,
};
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::osd::{
    Cell, Display, DshotValues, Element, Input, LapTimer, Screen, Text, Totals, Values, VtxText,
};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const PG_OSD: u16 = 501; // C: PG_OSD_CONFIG
const PG_ELEMENTS: u16 = 2045; // C: PG_OSD_ELEMENT_CONFIG
const PG_PILOT: u16 = 47; // C: PG_PILOT_CONFIG

/// Startet C mit OSD auf einem Bildschirm von 53 x 20 Zeichen und einem Videosender (Tramp).
pub fn boot_osd(change: impl Fn(&mut Config)) -> (Fc, Config) {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 18; // FEATURE_OSD
    let v = cfg.get_mut::<VtxSettingsConfig>();
    (v.vtx_type, v.vtx_uart) = (4, UART);
    vtx_table(cfg.get_mut::<VtxTableConfig>(), [0; 5], [25, 200, 400, 600]);
    change(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    fc.screen_init(53, 20);
    (fc, cfg)
}

/// Neue Einstellungen in beide Seiten.
pub fn set_osd(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut OsdConfig)) {
    change(cfg.get_mut::<OsdConfig>());
    send(fc, cfg, PG_OSD);
}

/// Neue Lage der Elemente in beide Seiten.
pub fn set_elements(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut OsdElementConfig)) {
    change(cfg.get_mut::<OsdElementConfig>());
    send(fc, cfg, PG_ELEMENTS);
}

/// Neue Namen und Meldungen in beide Seiten.
pub fn set_pilot(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut PilotConfig)) {
    change(cfg.get_mut::<PilotConfig>());
    send(fc, cfg, PG_PILOT);
}

fn send(fc: &Fc, cfg: &Config, id: u16) {
    let i = bf_config::pg::find(id).expect("PG");
    assert!(fc.set_pg(id, cfg.bytes(i)));
}

/// Zufällige Grenzwerte und Darstellungen in den Bereichen, die die Einstellungen zulassen.
pub fn random_osd_config(rng: &mut Rng, c: &mut OsdConfig) {
    let mut r = |lo: i32, hi: i32| lo + (rng.next_u32() % (hi - lo + 1) as u32) as i32;
    c.units = r(0, 2) as u8;
    c.cap_alarm = if r(0, 3) == 0 { 0 } else { r(0, 20_000) as u16 };
    c.alt_alarm = r(0, 10_000) as u16;
    c.rssi_alarm = r(0, 100) as u8;
    c.link_quality_alarm = r(0, 100) as u16;
    c.rssi_dbm_alarm = r(-130, 0) as i16;
    c.rsnr_alarm = r(-30, 20) as i16;
    c.distance_alarm = r(0, 65_535) as u16;
    c.core_temp_alarm = r(0, 255) as u8;
    c.esc_temp_alarm = r(0, 150) as u8;
    c.esc_rpm_alarm = r(-1, 32_767) as i16;
    c.esc_current_alarm = r(-1, 300) as i16;
    // Quelle 0..4, Genauigkeit 0..2, Alarm in Minuten; über 71 Minuten siehe F-077
    c.timers = core::array::from_fn(|_| {
        (r(0, 4) | r(0, 2) << 4 | [0, 1, 10, 71][r(0, 3) as usize] << 8) as u16
    });
    c.enabledWarnings = r(0, 0xF_FFFF) as u32;
    (c.ahMaxPitch, c.ahMaxRoll) = (r(0, 90) as u8, r(0, 90) as u8);
    c.ahInvert = r(0, 1) as u8;
    c.osdProfileIndex = r(1, 3) as u8;
    c.overlay_radio_mode = r(1, 4) as u8;
    c.gps_sats_show_pdop = r(0, 1) as u8;
    c.rcChannels = core::array::from_fn(|_| r(-1, 17) as i8);
    (c.camera_frame_width, c.camera_frame_height) = (r(0, 255) as u8, r(0, 255) as u8);
    c.framerate_hz = r(1, 60) as u16;
    c.aux_symbol = r(1, 255) as u8;
    c.osd_craftname_msgs = r(0, 1) as u8;
}

/// Zufälliger Name mit Klein- und Grossbuchstaben, in einem Drittel der Fälle leer.
pub fn random_name<const N: usize>(rng: &mut Rng) -> [u8; N] {
    let mut name = [0; N];
    if !rng.next_u32().is_multiple_of(3) {
        let len = 1 + rng.next_u32() as usize % (N - 1);
        for c in &mut name[..len] {
            *c = b"abcXYZ019 _-"[rng.next_u32() as usize % 12];
        }
    }
    name
}

/// Setzt zufällige Werte in C und liest sie so zurück, wie C sie sieht. Das ist die Eingabe für Rust.
/// Zuvor hat `apply(fc, d)` den Flugzustand gesetzt; [`random_scene`] macht beides.
pub fn random_values(fc: &Fc, rng: &mut Rng) -> Values {
    let (pid_name, rate_name, battery_name) =
        (random_name(rng), random_name(rng), random_name(rng));
    let mut r = |lo: i64, hi: i64| -> i64 {
        match rng.next_u32() % 8 {
            0 => lo,
            1 => hi,
            2 if lo <= 0 && hi >= 0 => 0,
            _ => lo + ((u64::from(rng.next_u32()) * (hi - lo + 1) as u64) >> 32) as i64,
        }
    };
    let us = |r: &mut dyn FnMut(i64, i64) -> i64| -> u32 {
        let hi = [10_000_000, 600_000_000, 4_294_967_295][r(0, 2) as usize];
        r(0, hi) as u32
    };
    let v = Values {
        fly_time_us: us(&mut r),
        launch_time_us: us(&mut r),
        armed_time_us: us(&mut r),
        distance_flown_cm: r(0, 100_000_000) as u32,
        total_flights: r(0, 100_000) as u32,
        g_force: r(0, 20_000) as f32 / 997.0,
        earth_up: core::array::from_fn(|_| r(-600, 600) as f32 / 600.0),
        motor: core::array::from_fn(|_| r(0, 2047) as f32),
        dshot: core::array::from_fn(|_| DshotValues {
            current: r(0, 255) as i32,
            erpm: r(0, 32_767) as i16,
            temperature: r(0, 255) as u8,
            active: r(0, 3).min(1) as u8,
            has_temperature: r(0, 1) as u8,
            ..Default::default()
        }),
        debug: core::array::from_fn(|_| r(-32_768, 32_767) as i16),
        pitch_trim: r(-300, 300) as i16,
        aux_value: r(0, 65_535) as u16,
        vbat_full_cell: r(300, 500) as u16,
        link_source: r(0, 3) as u8,
        dshot_enabled: r(0, 1) as u8,
        anti_gravity: r(0, 1) as u8,
        small_angle: [25, 180][r(0, 1) as usize],
        gps_healthy: r(0, 3).min(1) as u8,
        use_3d_speed: r(0, 1) as u8,
        launch_throttle: r(0, 90) as u8,
        used_mah: r(0, 1) as u8,
        visual_beeper: r(0, 1) as u8,
        chirp_finished: r(0, 1) as u8,
        chirp_series_finished: r(0, 1) as u8,
        chirp_repeat: r(0, 5) as u8,
        chirp_axis: r(0, 2) as u8,
        pid_name,
        rate_name,
        battery_name,
        ..Default::default()
    };
    let v = Values {
        chirp_current: r(0, v.chirp_repeat.into()) as u8,
        ..v
    };
    fc.set_time(us(&mut r).into());
    fc.write("battery.c:wattHoursDrawn", r(0, 200_000) as f32 / 1009.0);
    fc.write(
        "dshot.c:dshotRpm",
        core::array::from_fn::<f32, 8, _>(|_| r(0, 60_000) as f32 * 1.03),
    );
    fc.write("rx.c:rssiDbm", r(-130, 0) as i16);
    fc.write("rx.c:rsnr", r(-30, 20) as i16);
    let quality = if v.link_source == 0 { 1023 } else { 300 };
    fc.write("rx.c:linkQuality", r(0, quality) as u16);
    fc.write("rx.c:rfMode", r(0, 25) as u8);
    fc.write("rx.c:uplinkTxPwrMw", r(0, 2000) as u16);
    fc.write("rx.c:activeAntenna", r(0, 1) as i8);
    fc.write("core.c:crashFlipModeActive", r(0, 3) == 0);
    fc.write("core.c:tryingToArm", if r(0, 5) == 0 { 1i32 } else { 0 });
    fc.write("core.c:launchControlState", (r(0, 5) == 0) as u8);
    fc.write("rc_adjustments.c:adjustmentRangeNameIndex", r(0, 24) as i32);
    fc.write("rc_adjustments.c:adjustmentRangeValue", r(-1, 2000) as i32);
    // Uhr: nicht gestellt oder irgendwann zwischen 2016 und 2099, in Millisekunden
    let clock = if r(0, 3) == 0 {
        0
    } else {
        r(1_460_000_000, 4_070_000_000) * 1000
    };
    fc.write("time.c:started", clock);
    for flag in [
        "gpsRescueIsAvailable",
        "gpsRescueIsHeadingOK",
        "gpsRescueIsOK",
    ] {
        set_flag(fc, "rescueState", 256, flag, r(0, 1) != 0);
    }
    // SAFETY: Aufbau und Grösse sind geprüft, siehe `values`.
    unsafe { fc.func::<extern "C" fn(*const Values)>("bf_osd_apply")(&v) };
    values(fc)
}

/// Setzt das Byte in `symbol`, das die C-Funktion `getter` liefert.
fn set_flag(fc: &Fc, symbol: &str, size: usize, getter: &str, value: bool) {
    let base = fc.addr(symbol).cast::<u8>();
    // SAFETY: `symbol` hat mindestens `size` Bytes; jedes veränderte Byte wird zurückgesetzt.
    unsafe {
        let get = fc.func::<extern "C" fn() -> bool>(getter);
        for i in 0..size {
            let at = base.add(i);
            let old = at.read();
            if old > 1 {
                continue;
            }
            at.write(old ^ 1);
            let changed = get() == (old == 0);
            at.write(old);
            if changed && get() == (old != 0) {
                at.write(value.into());
                return;
            }
        }
    }
    panic!("{getter} liest nicht aus {symbol}");
}

/// Alle Werte, wie C sie sieht. `core_temperature` hat der C-Vergleichsbau nicht, sie ist 0.
pub fn values(fc: &Fc) -> Values {
    let mut v = Values::default();
    // SAFETY: Signaturen aus shim/osd.c; die Grösse wird geprüft.
    unsafe {
        let size = fc.func::<extern "C" fn() -> u32>("bf_osd_values_size")();
        assert_eq!(size as usize, size_of::<Values>());
        fc.func::<extern "C" fn(*mut Values)>("bf_osd_read")(&mut v);
    }
    v
}

/// Zufälliger Flugzustand und zufällige Werte in C; zurück kommen beide für Rust.
pub fn random_scene(fc: &Fc, rng: &mut Rng) -> (FlightData, Values) {
    let d = random_data(rng);
    apply(fc, &d);
    let v = random_values(fc, rng);
    (d, v)
}

/// Eingaben für Rust. Rundenzeiten und Videosender setzt der Test selbst.
pub fn osd_input<'a>(cfg: &'a Config, d: &'a FlightData, v: &'a Values) -> Input<'a> {
    let p = &cfg.get::<PidProfiles>();
    let row = |a: [u8; 4], f: u16| [a[0].into(), a[1].into(), a[2].into(), a[3].into(), f];
    Input {
        data: d,
        cfg: cfg.get::<OsdConfig>(),
        pilot: cfg.get::<PilotConfig>(),
        values: v,
        lap: LapTimer::default(),
        vtx: VtxText::default(),
        pid: [
            row([p.pid_0_P, p.pid_0_I, p.pid_0_D, p.d_max[0]], p.pid_0_F),
            row([p.pid_1_P, p.pid_1_I, p.pid_1_D, p.d_max[1]], p.pid_1_F),
            row([p.pid_2_P, p.pid_2_I, p.pid_2_D, p.d_max[2]], p.pid_2_F),
        ],
    }
}

/// Zeichnet ein Element in C. `None`: Es hat keine Funktion für Vorder- oder Hintergrund.
/// Die Verzögerung über mehrere Aufrufe steckt in statischen Variablen, also immer beide Seiten gleich oft aufrufen.
pub fn c_element(fc: &Fc, item: u8, background: bool, kind: u8, x: u8, y: u8) -> Option<Element> {
    let drawn = c_drawn(fc, item, background, kind, x, y)?;
    let mut e = Element::new(item, kind, x, y);
    e.text = text(&drawn);
    (e.dx, e.dy) = (drawn.dx, drawn.dy);
    (e.draw, e.rendered, e.attr) = (drawn.draw != 0, drawn.rendered != 0, drawn.attr);
    assert!(drawn.cell_count <= 2);
    for (to, from) in e
        .cells
        .iter_mut()
        .zip(drawn.cells)
        .take(drawn.cell_count.into())
    {
        *to = Some(Cell {
            x: from[0],
            y: from[1],
            c: from[2],
        });
    }
    Some(e)
}

/// Rohes Ergebnis aus C; `text` fasst mehr als der Puffer des Originals.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Drawn {
    pub text: [u8; 96],
    pub dx: u8,
    pub dy: u8,
    pub draw: u8,
    pub rendered: u8,
    pub attr: u8,
    pub cell_count: u8,
    pub cells: [[u8; 3]; 4],
}

pub fn c_drawn(fc: &Fc, item: u8, background: bool, kind: u8, x: u8, y: u8) -> Option<Drawn> {
    let mut out = Drawn {
        text: [0; 96],
        dx: 0,
        dy: 0,
        draw: 0,
        rendered: 0,
        attr: 0,
        cell_count: 0,
        cells: [[0; 3]; 4],
    };
    // SAFETY: Signatur und Aufbau aus shim/osd.c.
    let found = unsafe {
        fc.func::<extern "C" fn(u8, bool, u8, u8, u8, *mut Drawn) -> bool>("bf_osd_draw")(
            item, background, kind, x, y, &mut out,
        )
    };
    found.then_some(out)
}

fn text(d: &Drawn) -> Text {
    let mut t = Text::new();
    t.push_bytes(&d.text);
    t
}

/// C-Funktion, die einen Text nach `char *` schreibt, etwa `osdFormatTime`.
pub fn c_text(call: impl FnOnce(*mut u8)) -> Text {
    let mut buf = [0u8; 96];
    call(buf.as_mut_ptr());
    let mut t = Text::new();
    t.push_bytes(&buf);
    t
}

/// Das Element blinkt. C: `blinkBits`
pub fn c_blinks(fc: &Fc, item: u8) -> bool {
    let bits: [u32; 3] = fc.read("osd_elements.c:blinkBits");
    bits[usize::from(item) / 32] >> (item % 32) & 1 != 0
}

/// Zufällige Werte für die Statistik nach dem Flug; zurück kommt, was C sieht.
pub fn random_totals(fc: &Fc, rng: &mut Rng) -> Totals {
    let mut r = |n: u32| match rng.next_u32() % 6 {
        0 => 0,
        1 => n,
        _ => ((u64::from(rng.next_u32()) * (u64::from(n) + 1)) >> 32) as u32,
    };
    let set = Totals {
        time_s: r(40_000_000),
        distance_m: r(400_000_000),
        acc_magnitude: r(16_000) as f32 / 997.0,
        esc_max_temp: core::array::from_fn(|_| r(255) as u8),
        ..Default::default()
    };
    fc.write("fullThrottleTimeUs", r(u32::MAX));
    fc.write("fullThrottleCounter", r(100_000));
    fc.write("counter", 1 + r(100_000));
    fc.write("totalTrottleNumber", r(100_000));
    fc.write("dshot.c:dshotRpmAverage", r(60_000) as f32 * 1.03);
    set_max_fft(fc, r(600) as i32);
    let mut v = Totals::default();
    // SAFETY: Signatur und Aufbau aus shim/osd.c.
    unsafe {
        fc.func::<extern "C" fn(*const Totals, *mut Totals)>("bf_osd_totals")(&set, &mut v);
    }
    v
}

/// Sucht `maxCenterFreq` in `dynNotch` und setzt es.
fn set_max_fft(fc: &Fc, value: i32) {
    // SAFETY: `resetMaxFFT` und `getMaxFFT` ohne Argumente; `dynNotch` ist deutlich grösser als 64 Bytes.
    unsafe {
        let get = fc.func::<extern "C" fn() -> i32>("getMaxFFT");
        let base = fc.addr("dyn_notch_filter.c:dynNotch").cast::<i32>();
        for i in 0..16 {
            let at = base.add(i);
            let old = at.read();
            at.write(0x5A5A);
            if get() == 0x5A5A {
                at.write(value);
                return;
            }
            at.write(old);
        }
    }
    panic!("maxCenterFreq nicht gefunden");
}

/// Antworten des C-Bildschirms, ein Bit je Frage: 0 Übertragung läuft, 1 nicht bereit, 2 `heartbeat` meldet
/// Arbeit, 3 `drawScreen` ist nicht fertig.
pub fn set_answers(fc: &Fc, answers: u8) {
    fc.write("bf_screen_answers", answers);
}

/// Aufrufe an den C-Bildschirm seit der letzten Abfrage, je ein Zeichen: `c` löschen, `w` löschen und warten,
/// `b` Beginn und `e` Ende einer Übertragung, `r` neu zeichnen, `d` übertragen.
pub fn take_calls(fc: &Fc) -> String {
    let n: u32 = fc.read("bf_screen_call_count");
    let calls: [u8; 256] = fc.read("bf_screen_calls");
    fc.write("bf_screen_call_count", 0u32);
    assert!(n < 256, "zu viele Aufrufe zwischen zwei Abfragen");
    calls[..n as usize].iter().map(|c| char::from(*c)).collect()
}

/// Alle Zeichen und Attribute des C-Bildschirms (53 x 20).
pub fn c_cells(fc: &Fc) -> Vec<(u8, u8)> {
    (0..20)
        .flat_map(|y| (0..53).map(move |x| (x, y)))
        .map(|(x, y)| fc.screen_cell(x, y))
        .collect()
}

/// Bildschirm für Rust, der sich wie der C-Bildschirm verhält: 53 x 20 Zeichen, gleiche Aufzeichnung.
pub struct TestScreen {
    /// Zeichen und Attribut, Zeile für Zeile; zum Vergleich mit [`c_cells`]
    pub cells: Vec<(u8, u8)>,
    /// wie [`take_calls`]
    pub calls: String,
    /// wie [`set_answers`]
    pub answers: u8,
    pub grabbed: bool,
    /// Zeit in µs, die jeder Zugriff kostet, und die Uhr dazu. C: `bf_screen_cost`
    pub cost: u32,
    pub now: std::rc::Rc<std::cell::Cell<u32>>,
}

impl TestScreen {
    pub fn new() -> Self {
        Self {
            cells: vec![(b' ', 0); 53 * 20],
            calls: String::new(),
            answers: 0,
            grabbed: false,
            cost: 0,
            now: Default::default(),
        }
    }
    fn tick(&self) {
        self.now.set(self.now.get().wrapping_add(self.cost));
    }
    fn log(&mut self, c: char) {
        self.tick();
        self.calls.push(c);
    }
    pub fn take_calls(&mut self) -> String {
        std::mem::take(&mut self.calls)
    }
}

impl Screen for TestScreen {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        self.tick();
        for (x, c) in (usize::from(x)..53).zip(text) {
            if y < 20 {
                self.cells[usize::from(y) * 53 + x] = (*c, attr);
            }
        }
    }
    fn system(&mut self, _: u8, _: u8, _: u8) {}
    fn device_blink(&self) -> bool {
        false
    }
}

impl Display for TestScreen {
    fn size(&self) -> (u8, u8) {
        (53, 20)
    }
    fn clear(&mut self, wait: bool) {
        self.log(if wait { 'w' } else { 'c' });
        self.cells.fill((b' ', 0));
    }
    fn begin(&mut self) {
        self.log('b');
    }
    fn commit(&mut self) {
        self.log('e');
    }
    fn redraw(&mut self) {
        self.log('r');
    }
    fn draw(&mut self) -> bool {
        self.log('d');
        self.answers >> 3 & 1 != 0
    }
    fn busy(&self) -> bool {
        self.answers & 1 != 0
    }
    fn ready(&mut self) -> bool {
        self.answers >> 1 & 1 == 0
    }
    fn heartbeat(&mut self) -> bool {
        self.answers >> 2 & 1 != 0
    }
    fn grabbed(&self) -> bool {
        self.grabbed
    }
}
