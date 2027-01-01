// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des MSP-Bildschirms (`MspDisplay`) mit dem C-Original.
//!
//! Die C-Seite bootet mit `boot_vtx_msp` (MSP an UART3), setzt dann
//! `displayPortMspSetSerial(UART)` und holt mit `displayPortMspInit()` den
//! Display-Port; aufgerufen werden die Wrapper aus `drivers/display.c`
//! (`displayWrite`, `displaySys`, `displayGrab`, …). Die Rust-Seite führt
//! dieselben Aktionen an `MspDisplay` aus. Nach jedem Aufruf müssen die
//! gesendeten Bytes und der bleibenede Zustand (`cols`, `rows`, `grabCount`,
//! `useDeviceBlink`) übereinstimmen.
//!
//! Startzustand: Der Boot initialisiert in C den MSP-Display-Port bereits
//! (OSD-Start mit `DEFAULT_OSD_DISPLAYPORT_DEVICE` MSP); das ist nicht Teil
//! des Ports. Zustand und Profil der Rust-Seite werden deshalb aus dem
//! C-Zustand nach dem Boot übernommen, damit beide Seiten gleich starten.

mod common;

use std::ffi::{c_char, c_void};

use bf_config::gen_pg::{DisplayPortProfileMsp, OsdConfig, VcdProfile};
use bf_io::osd::msp_display::{canvas, MspDisplay, MspDisplayState};
use bf_io::osd::{Display, Screen};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{assert_bytes, boot_vtx_msp, Pipe, PORT, UART};

/// C: `videoSystem_e` (src/main/drivers/osd.h:42)
const VIDEO_SYSTEM_AUTO: u8 = 0;
const VIDEO_SYSTEM_PAL: u8 = 1;
const VIDEO_SYSTEM_NTSC: u8 = 2;
const VIDEO_SYSTEM_HD: u8 = 3;

/// Spiegel von `displayPort_t` (src/main/drivers/display.h:105) mit
/// -fshort-enums; gelesen werden nur `rows`, `cols`, `grabCount` und
/// `useDeviceBlink`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
struct DisplayPortC {
    vtable: *mut c_void,
    device: *mut c_void,
    rows: u8,
    cols: u8,
    use_fullscreen: bool,
    cleared: bool,
    cursor_row: i8,
    grab_count: i8,
    use_device_blink: bool,
    device_type: u8,
}

const _: () = assert!(core::mem::size_of::<DisplayPortC>() == 24);

/// C-Seite: der MSP-Display-Port an einem gebooteten Flugcode.
struct CSide<'a> {
    fc: &'a Fc,
    disp: *mut c_void,
    init: extern "C" fn() -> *mut c_void,
    write: extern "C" fn(*mut c_void, u8, u8, u8, *const c_char) -> i32,
    sys: extern "C" fn(*mut c_void, u8, u8, u32) -> i32,
    grab: extern "C" fn(*mut c_void),
    release: extern "C" fn(*mut c_void),
    release_all: extern "C" fn(*mut c_void),
    is_grabbed: extern "C" fn(*const c_void) -> bool,
    clear: extern "C" fn(*mut c_void, u32),
    draw: extern "C" fn(*mut c_void) -> bool,
    screen_size: extern "C" fn(*const c_void) -> i32,
    redraw: extern "C" fn(*mut c_void),
    heartbeat: extern "C" fn(*mut c_void) -> bool,
    busy: extern "C" fn(*const c_void) -> bool,
    check_ready: extern "C" fn(*mut c_void, bool) -> bool,
    begin: extern "C" fn(*mut c_void, u32),
    commit: extern "C" fn(*mut c_void),
    logo: extern "C" fn(*mut c_void, u16, u16, u8, u8) -> bool,
}

impl<'a> CSide<'a> {
    /// `displayPortMspSetSerial(UART)` und `displayPortMspInit()`; die Bytes
    /// dieses Initialiserens verwirft der Aufruf, der Vergleich beginnt erst
    /// mit dem ersten gemeinsamen Aufruf.
    fn new(fc: &'a Fc) -> Self {
        // SAFETY: Signaturen aus src/main/io/displayport_msp.h und
        // src/main/drivers/display.h. Die Enumerationen sind mit
        // -fshort-enums klein; die Übergabe als i32/u32 setzt dasselbe
        // Register und damit dasselbe Byte wie die C-Deklaration.
        unsafe {
            fc.func::<extern "C" fn(i32)>("displayPortMspSetSerial")(i32::from(UART));
            let init = fc.func::<extern "C" fn() -> *mut c_void>("displayPortMspInit");
            let disp = init();
            assert!(!disp.is_null(), "displayPortMspInit liefert NULL");
            fc.serial_tx(PORT); // Bytes des Initialiserens verwerfen
            Self {
                fc,
                disp,
                init,
                write: fc.func("displayWrite"),
                sys: fc.func("displaySys"),
                grab: fc.func("displayGrab"),
                release: fc.func("displayRelease"),
                release_all: fc.func("displayReleaseAll"),
                is_grabbed: fc.func("displayIsGrabbed"),
                clear: fc.func("displayClearScreen"),
                draw: fc.func("displayDrawScreen"),
                screen_size: fc.func("displayScreenSize"),
                redraw: fc.func("displayRedraw"),
                heartbeat: fc.func("displayHeartbeat"),
                busy: fc.func("displayIsTransferInProgress"),
                check_ready: fc.func("displayCheckReady"),
                begin: fc.func("displayBeginTransaction"),
                commit: fc.func("displayCommitTransaction"),
                logo: fc.func("displayWriteLogo"),
            }
        }
    }

    /// Zustand des C-Display-Ports.
    fn state(&self) -> DisplayPortC {
        // SAFETY: `disp` zeigt auf das statische `mspDisplayPort`
        // (src/main/io/displayport_msp.c:44), Aufbau wie in `DisplayPortC`.
        unsafe { self.disp.cast::<DisplayPortC>().read_unaligned() }
    }

    /// Bytes, die C seit dem letzten Aufruf gesendet hat.
    fn tx(&self) -> Vec<u8> {
        self.fc.serial_tx(PORT)
    }

    /// C: `displayPortMspInit` (src/main/io/displayport_msp.h)
    fn init(&self) {
        (self.init)();
    }

    /// C: `displayWrite` (src/main/drivers/display.h); `text` wird mit 0
    /// beendet und lebt bis nach dem Aufruf.
    fn write(&self, x: u8, y: u8, attr: u8, text: &[u8]) {
        let mut z = Vec::with_capacity(text.len() + 1);
        z.extend_from_slice(text);
        z.push(0);
        (self.write)(self.disp, x, y, attr, z.as_ptr().cast());
    }

    /// C: `displaySys` (src/main/drivers/display.h)
    fn system(&self, x: u8, y: u8, element: u8) {
        (self.sys)(self.disp, x, y, u32::from(element));
    }

    /// C: `displayGrab` (src/main/drivers/display.h)
    fn grab(&self) {
        (self.grab)(self.disp);
    }

    /// C: `displayRelease` (src/main/drivers/display.h)
    fn release(&self) {
        (self.release)(self.disp);
    }

    /// C: `displayReleaseAll` (src/main/drivers/display.h)
    fn release_all(&self) {
        (self.release_all)(self.disp);
    }

    /// C: `displayIsGrabbed` (src/main/drivers/display.h)
    fn is_grabbed(&self) -> bool {
        (self.is_grabbed)(self.disp)
    }

    /// C: `displayClearScreen` (src/main/drivers/display.h);
    /// `wait` wird zu `DISPLAY_CLEAR_WAIT` = 1.
    fn clear(&self, wait: bool) {
        (self.clear)(self.disp, u32::from(wait));
    }

    /// C: `displayDrawScreen` (src/main/drivers/display.h)
    fn draw(&self) -> bool {
        (self.draw)(self.disp)
    }

    /// C: `displayScreenSize` (src/main/drivers/display.h)
    fn screen_size(&self) -> i32 {
        (self.screen_size)(self.disp)
    }

    /// C: `displayRedraw` (src/main/drivers/display.h)
    fn redraw(&self) {
        (self.redraw)(self.disp);
    }

    /// C: `displayHeartbeat` (src/main/drivers/display.h)
    fn heartbeat(&self) -> bool {
        (self.heartbeat)(self.disp)
    }

    /// C: `displayIsTransferInProgress` (src/main/drivers/display.h)
    fn busy(&self) -> bool {
        (self.busy)(self.disp)
    }

    /// C: `displayCheckReady` (src/main/drivers/display.h)
    fn check_ready(&self, rescan: bool) -> bool {
        (self.check_ready)(self.disp, rescan)
    }

    /// C: `displayBeginTransaction` (src/main/drivers/display.h)
    fn begin(&self, opts: u32) {
        (self.begin)(self.disp, opts);
    }

    /// C: `displayCommitTransaction` (src/main/drivers/display.h)
    fn commit(&self) {
        (self.commit)(self.disp);
    }

    /// C: `displayWriteLogo` (src/main/drivers/display.h)
    fn logo(&self) -> bool {
        (self.logo)(self.disp, 0, 64, 4, 4)
    }
}

/// Rust-Seite: Zustand, Profil und Senke.
struct RustSide {
    state: MspDisplayState,
    profile: DisplayPortProfileMsp,
    pipe: Pipe,
}

impl RustSide {
    fn display(&mut self) -> MspDisplay<'_> {
        MspDisplay::new(&mut self.state, &self.profile, &mut self.pipe)
    }
}

/// Rust-Seite passend zum C-Zustand nach dem Boot: Zustand, Profil,
/// Videosystem und Leinwand aus C übernommen.
fn rust_side(fc: &Fc, c: &CSide) -> (RustSide, OsdConfig, VcdProfile) {
    let cs = c.state();
    let state = MspDisplayState {
        cols: cs.cols,
        rows: cs.rows,
        grab_count: cs.grab_count,
        device_blink: cs.use_device_blink,
    };
    (
        RustSide {
            state,
            profile: fc.read("displayPortProfileMsp_System"),
            pipe: Pipe::default(),
        },
        fc.read("osdConfig_System"),
        fc.read("vcdProfile_System"),
    )
}

/// Überträgt Videosystem, Leinwand und Profil auf die C-Seite.
fn set_profiles(fc: &Fc, vcd: &VcdProfile, osd: &OsdConfig, profile: &DisplayPortProfileMsp) {
    fc.write("vcdProfile_System", *vcd);
    fc.write("osdConfig_System", *osd);
    fc.write("displayPortProfileMsp_System", *profile);
}

/// Vergleicht nach einem Aufruf auf beiden Seiten die gesendeten Bytes und
/// den gebliebenen Zustand; Rückgabe: Zahl der verglichenen Bytes.
fn compare(rust: &mut RustSide, c: &CSide, what: &str) -> usize {
    let r = std::mem::take(&mut rust.pipe.tx);
    let c_bytes = c.tx();
    let n = r.len() + c_bytes.len();
    assert_bytes(&r, &c_bytes, what);
    let cs = c.state();
    assert_eq!(rust.state.cols, cs.cols, "{what}: cols");
    assert_eq!(rust.state.rows, cs.rows, "{what}: rows");
    assert_eq!(rust.state.grab_count, cs.grab_count, "{what}: grabCount");
    assert_eq!(
        rust.state.device_blink, cs.use_device_blink,
        "{what}: useDeviceBlink"
    );
    n
}

/// Start: Bytes und Grösse für alle vier Videosysteme mit Anpassungen
/// -5, 0 und 5 und Leinwänden 53x20, 60x22 und 30x16.
#[test]
fn start_canvas_and_bytes() {
    let (fc, _cfg) = boot_vtx_msp(|_| {});
    let c = CSide::new(&fc);
    let (mut rust, mut osd, mut vcd) = rust_side(&fc, &c);

    // Zuerst zeigen, dass C überhaupt sendet: Init schickt Löschen und
    // Zeichnen als MSP V1, Befehl 182 (MSP_DISPLAYPORT).
    set_profiles(&fc, &vcd, &osd, &rust.profile);
    c.init();
    rust.display().init(&vcd, &osd);
    let expected: &[u8] = &[
        b'$', b'M', b'>', 1, 182, 2, 0xb5, // MSP_DP_CLEAR_SCREEN
        b'$', b'M', b'>', 1, 182, 4, 0xb3, // MSP_DP_DRAW_SCREEN
    ];
    assert_bytes(&rust.pipe.tx, expected, "Init: Rahmenformat");
    assert_bytes(&rust.pipe.tx, &c.tx(), "Init: C sendet");
    std::mem::take(&mut rust.pipe.tx);

    for video_system in [
        VIDEO_SYSTEM_AUTO,
        VIDEO_SYSTEM_PAL,
        VIDEO_SYSTEM_NTSC,
        VIDEO_SYSTEM_HD,
    ] {
        for adjust in [-5i8, 0, 5] {
            for (cols, rows) in [(53u8, 20u8), (60, 22), (30, 16)] {
                vcd.video_system = video_system;
                osd.canvas_cols = cols;
                osd.canvas_rows = rows;
                rust.profile.colAdjust = adjust;
                rust.profile.rowAdjust = adjust;
                set_profiles(&fc, &vcd, &osd, &rust.profile);
                let what = format!("Start vs={video_system} adj={adjust} canvas={cols}x{rows}");
                c.init();
                rust.display().init(&vcd, &osd);
                compare(&mut rust, &c, &what);
                let cs = c.state();
                assert_eq!(
                    canvas(&vcd, &osd, &rust.profile),
                    (cs.cols, cs.rows),
                    "{what}: canvas"
                );
                assert_eq!(rust.display().size(), (cs.cols, cs.rows), "{what}: size");
                assert_eq!(
                    c.screen_size(),
                    i32::from(cs.cols) * i32::from(cs.rows),
                    "{what}: screenSize"
                );
            }
        }
    }
}

/// `write` mit Längen 0, 1, 29, 30, 31 und 60, alle Stufen, mit und ohne
/// Blinken, zufällige `fontSelection` 0..=255; dazu Texte mit Zeichen 0.
#[test]
fn write_lengths_and_attributes() {
    let (fc, _cfg) = boot_vtx_msp(|_| {});
    let c = CSide::new(&fc);
    let (mut rust, osd, vcd) = rust_side(&fc, &c);
    set_profiles(&fc, &vcd, &osd, &rust.profile);
    c.init();
    rust.display().init(&vcd, &osd);
    compare(&mut rust, &c, "Init");

    let mut rng = Rng::new(1);
    for len in [0usize, 1, 29, 30, 31, 60] {
        for severity in 0..4u8 {
            for blink in [false, true] {
                rng.bytes(&mut rust.profile.fontSelection);
                set_profiles(&fc, &vcd, &osd, &rust.profile);
                let x = rng.next_u32() as u8;
                let y = rng.next_u32() as u8;
                let attr = severity | if blink { 0x80 } else { 0 };
                let text: Vec<u8> = (0..len).map(|i| b'A' + (i as u8) % 26).collect();
                let what = format!(
                    "write len={len} attr={attr:#04x} font={:02x?}",
                    rust.profile.fontSelection
                );
                c.write(x, y, attr, &text);
                rust.display().write(x, y, attr, &text);
                compare(&mut rust, &c, &what);
            }
        }
    }

    // Ein Zeichen 0 beendet den Text wie `strlen` in C.
    for text in [&b"AB\0CD"[..], &b"\0ABC"[..], &b"ABC\0"[..], &b"\0"[..]] {
        rng.bytes(&mut rust.profile.fontSelection);
        set_profiles(&fc, &vcd, &osd, &rust.profile);
        let x = rng.next_u32() as u8;
        let y = rng.next_u32() as u8;
        let attr = rng.next_u32() as u8;
        let what = format!("write mit 0: {text:02x?}");
        c.write(x, y, attr, text);
        rust.display().write(x, y, attr, text);
        compare(&mut rust, &c, &what);
    }
}

/// `system` 0 bis 10, `clear` mit und ohne Warten, `draw`, `redraw`,
/// `heartbeat` und die Abfragen ohne Bytes.
#[test]
fn system_clear_draw_and_queries() {
    let (fc, _cfg) = boot_vtx_msp(|_| {});
    let c = CSide::new(&fc);
    let (mut rust, osd, vcd) = rust_side(&fc, &c);
    set_profiles(&fc, &vcd, &osd, &rust.profile);
    c.init();
    rust.display().init(&vcd, &osd);
    compare(&mut rust, &c, "Init");

    let mut rng = Rng::new(2);
    for element in 0..=10u8 {
        let x = rng.next_u32() as u8;
        let y = rng.next_u32() as u8;
        c.system(x, y, element);
        rust.display().system(x, y, element);
        compare(&mut rust, &c, &format!("system {element}"));
    }

    for wait in [false, true] {
        c.clear(wait);
        rust.display().clear(wait);
        compare(&mut rust, &c, &format!("clear wait={wait}"));
    }

    let c_draw = c.draw();
    let r_draw = rust.display().draw();
    assert_eq!(r_draw, c_draw, "draw: Rückgabe");
    assert!(!r_draw, "draw muss false liefern");
    compare(&mut rust, &c, "draw");

    c.redraw();
    rust.display().redraw();
    compare(&mut rust, &c, "redraw");

    let c_hb = c.heartbeat();
    let r_hb = rust.display().heartbeat();
    assert_eq!(r_hb, c_hb, "heartbeat: Rückgabe");
    assert!(!r_hb, "heartbeat muss false liefern");
    compare(&mut rust, &c, "heartbeat");

    // Abfragen ohne Bytes: busy false, ready true, logo false.
    assert_eq!(rust.display().busy(), c.busy(), "busy");
    assert!(!rust.display().busy(), "busy muss false sein");
    assert_eq!(rust.display().ready(), c.check_ready(false), "ready");
    assert!(rust.display().ready(), "ready muss true sein");
    assert_eq!(rust.display().ready(), c.check_ready(true), "ready rescan");
    assert_eq!(rust.display().logo(), c.logo(), "logo");
    assert!(!rust.display().logo(), "logo muss false sein");
    assert_eq!(rust.display().grabbed(), c.is_grabbed(), "grabbed");
    compare(&mut rust, &c, "Abfragen");

    // begin und commit tun nichts (DISPLAY_TRANSACTION_OPT_RESET_DRAWING = 2).
    c.begin(2);
    rust.display().begin();
    c.commit();
    rust.display().commit();
    compare(&mut rust, &c, "begin/commit");
}

/// `grab`, `release`, `release_all` verschachtelt; `grabbed` wie
/// `displayIsGrabbed`, auch bei negativem `grabCount`.
#[test]
fn grab_release_nested() {
    #[derive(Debug)]
    enum Op {
        Grab,
        Release,
        ReleaseAll,
    }

    let (fc, _cfg) = boot_vtx_msp(|_| {});
    let c = CSide::new(&fc);
    let (mut rust, osd, vcd) = rust_side(&fc, &c);
    set_profiles(&fc, &vcd, &osd, &rust.profile);
    c.init();
    rust.display().init(&vcd, &osd);
    compare(&mut rust, &c, "Init");

    use Op::*;
    let ops = [
        Grab, Grab, Release, Grab, Release, Release, Release, // grabCount wird negativ
        Grab, ReleaseAll, Release, Grab, Grab, ReleaseAll, ReleaseAll,
    ];
    for (i, op) in ops.iter().enumerate() {
        let what = format!("grab-Folge {i}: {op:?}");
        match op {
            Grab => {
                c.grab();
                rust.display().grab();
            }
            Release => {
                c.release();
                rust.display().release();
            }
            ReleaseAll => {
                c.release_all();
                rust.display().release_all();
            }
        }
        compare(&mut rust, &c, &what);
        assert_eq!(rust.display().grabbed(), c.is_grabbed(), "{what}: grabbed");
    }
}

/// 20000 zufällige Aufrufe in Folge; nach jedem Aufruf müssen die Bytes
/// und der Zustand gleich sein.
#[test]
fn random_calls() {
    let (fc, _cfg) = boot_vtx_msp(|_| {});
    let c = CSide::new(&fc);
    let (mut rust, mut osd, mut vcd) = rust_side(&fc, &c);
    let mut rng = Rng::new(0x5EED);
    let mut compared = 0usize;

    for i in 0..20_000 {
        let what = format!("Zufall {i}");
        // grabCount im sicheren Bereich halten: C rechnet in int8_t, ein
        // Überlauf wäre dort undefiniert.
        let guard = rust.state.grab_count;
        match rng.next_u32() % 15 {
            0..=3 => {
                // write mit zufälligem attr, Text und fontSelection
                rng.bytes(&mut rust.profile.fontSelection);
                set_profiles(&fc, &vcd, &osd, &rust.profile);
                let x = rng.next_u32() as u8;
                let y = rng.next_u32() as u8;
                let attr = rng.next_u32() as u8;
                let mut text = vec![0u8; (rng.next_u32() % 61) as usize];
                rng.bytes(&mut text);
                c.write(x, y, attr, &text);
                rust.display().write(x, y, attr, &text);
            }
            4 => {
                let x = rng.next_u32() as u8;
                let y = rng.next_u32() as u8;
                let element = rng.next_u32() as u8;
                c.system(x, y, element);
                rust.display().system(x, y, element);
            }
            5 => {
                let wait = rng.next_u32().is_multiple_of(2);
                c.clear(wait);
                rust.display().clear(wait);
            }
            6 => {
                let c_draw = c.draw();
                let r_draw = rust.display().draw();
                assert_eq!(r_draw, c_draw, "{what}: draw");
            }
            7 => {
                c.redraw();
                rust.display().redraw();
            }
            8 => {
                let c_hb = c.heartbeat();
                let r_hb = rust.display().heartbeat();
                assert_eq!(r_hb, c_hb, "{what}: heartbeat");
            }
            9 => {
                if guard > 100 {
                    c.release_all();
                    rust.display().release_all();
                } else {
                    c.grab();
                    rust.display().grab();
                }
            }
            10 => {
                if guard < -100 {
                    c.grab();
                    rust.display().grab();
                } else {
                    c.release();
                    rust.display().release();
                }
            }
            11 => {
                c.release_all();
                rust.display().release_all();
            }
            12 => {
                // init mit neuer zufälliger Konfiguration
                vcd.video_system = (rng.next_u32() % 4) as u8;
                osd.canvas_cols = rng.next_u32() as u8;
                osd.canvas_rows = rng.next_u32() as u8;
                rust.profile.colAdjust = rng.next_u32() as i8;
                rust.profile.rowAdjust = rng.next_u32() as i8;
                rust.profile.useDeviceBlink = (rng.next_u32() % 2) as u8;
                rng.bytes(&mut rust.profile.fontSelection);
                set_profiles(&fc, &vcd, &osd, &rust.profile);
                c.init();
                rust.display().init(&vcd, &osd);
            }
            13 => {
                c.begin(rng.next_u32() % 4);
                rust.display().begin();
                c.commit();
                rust.display().commit();
            }
            _ => {
                // Abfragen ohne Bytes
                assert_eq!(rust.display().busy(), c.busy(), "{what}: busy");
                assert_eq!(
                    rust.display().ready(),
                    c.check_ready(false),
                    "{what}: ready"
                );
                assert_eq!(rust.display().logo(), c.logo(), "{what}: logo");
                assert_eq!(rust.display().grabbed(), c.is_grabbed(), "{what}: grabbed");
                let cs = c.state();
                assert_eq!(rust.display().size(), (cs.cols, cs.rows), "{what}: size");
            }
        }
        compared += compare(&mut rust, &c, &what);
    }
    assert!(
        compared > 100_000,
        "zu wenige verglichene Bytes: {compared}"
    );
}
